//! 对话重试策略（`provider-info/trae.md` §7.2 第 3 条）。
//!
//! 上游有两类「瞬时」错误值得重发一次：
//!
//! * `4011` 限流：上游对账号的请求频率/并发有独立限制（**与余额无关**——
//!   实测配额余量 96% 时也会持续回 `4011`，见 §7.3）。官方客户端靠用户点
//!   「重试」，命令行无人可点，故由本实现代劳。
//! * `1001` 令牌失效：JWT 过期时上游回 `401 {"code":1001}`。本实现按 `exp`
//!   主动续期，但令牌可能在别处被换掉，故再兜底续期一次。
//!
//! 两条硬约束：
//!
//! * **已产出内容就不重试**——内容已发给下游，重发会造成内容重复。
//!   判定依据是「是否已产出内容帧」（正文/思考/工具调用），不是错误码。
//! * **不做无限重试**——每个码各只重试一次，等待间隔递增。
//!
//! 本模块只管「该不该重试、重试前做什么」；发请求本身由调用方用闭包注入，
//! 故这段策略可以脱离网络单测。

use std::future::Future;
use std::time::Duration;

use futures_util::{StreamExt, stream};

use crate::core::events::{Event, EventStream};
use crate::core::provider::ProviderError;

/// 上游限流码（HTTP 200 + SSE `event:error`）。
pub const CODE_RATE_LIMIT: &str = "4011";
/// 上游鉴权失效码（HTTP 401 `{"code":1001}`，或 SSE `event:error`）。
pub const CODE_AUTH: &str = "1001";

/// 退避基数（秒）：第 n 次重试等 `BASE << (n-1)` 秒。
pub const BACKOFF_BASE_SECS: u64 = 2;
/// 退避上限（秒）。
pub const BACKOFF_MAX_SECS: u64 = 30;

/// 一次对话尝试的结果。
///
/// 与 [`ProviderError`] 分开，是因为「HTTP 401」这一形态要在**决定是否重试**
/// 时用到状态码，而对外的错误类型仍归 [`ProviderError`] 管。
pub enum Attempt {
    /// 拿到了事件流（里面有没有内容由 [`peek`] 判定）。
    Stream(EventStream),
    /// 上游回了非 2xx。
    Status { status: u16, body: String },
    /// 网络/协议层失败：已是最终的 [`ProviderError`]。
    Fatal(ProviderError),
}

/// peek 到的开头该怎么处理。
pub enum Action {
    /// 原样返回（已有内容，或错误不可重试）。
    Return,
    /// 限流：退避后重发。
    Backoff,
    /// 鉴权失效：续期后重发。
    Renew,
}

/// 读事件流的开头，直到出现「内容」或「错误」为止。
///
/// 判定依据是**是否已产出内容帧**（`provider-info/trae.md` §7.2 第 1/2 条）：
/// 已有内容 → 不能重试；只有错误 → 才可能重试。
/// `usage` 既不是内容也不是错误，跳过继续读。
///
/// 返回 `(已读出的事件, 余下的流)`。调用方须把两者拼回去，**事件一个都不能丢**
/// （见 [`rechain`]）。
pub async fn peek(mut stream: EventStream) -> (Vec<Event>, EventStream) {
    let mut buf: Vec<Event> = Vec::new();
    while let Some(ev) = stream.next().await {
        let terminal = matches!(
            ev,
            Event::Text(_)
                | Event::Reasoning(_)
                | Event::ToolCall(_)
                | Event::Error(_)
                | Event::Finish(_)
        );
        buf.push(ev);
        if terminal {
            break;
        }
    }
    (buf, stream)
}

/// 判定 peek 到的开头该怎么处理。
pub fn classify(buf: &[Event]) -> Action {
    // 内容优先：只要已产出内容，任何错误都不能重试。
    if buf
        .iter()
        .any(|e| matches!(e, Event::Text(_) | Event::Reasoning(_) | Event::ToolCall(_)))
    {
        return Action::Return;
    }
    let Some(err) = buf.iter().find_map(|e| match e {
        Event::Error(e) => Some(e),
        _ => None,
    }) else {
        // 没有错误（正常结束或空流）：不重试。
        return Action::Return;
    };
    match err.code.as_deref() {
        Some(CODE_RATE_LIMIT) => Action::Backoff,
        Some(CODE_AUTH) => Action::Renew,
        _ => Action::Return,
    }
}

/// 第 `n` 次重试（从 1 起）该等多久（秒）。
///
/// 间隔递增（指数退避）但有上限：再长也只等 [`BACKOFF_MAX_SECS`] 秒。
pub fn backoff_secs(n: u32) -> u64 {
    let shift = n.saturating_sub(1).min(16);
    BACKOFF_BASE_SECS
        .saturating_mul(1u64 << shift)
        .min(BACKOFF_MAX_SECS)
}

/// [`backoff_secs`] 的 [`Duration`] 形式。
pub fn backoff(n: u32) -> Duration {
    Duration::from_secs(backoff_secs(n))
}

/// 把已读出的事件与余下的流拼回去（一个都不能丢）。
pub fn rechain(buf: Vec<Event>, rest: EventStream) -> EventStream {
    if buf.is_empty() {
        return rest;
    }
    Box::pin(stream::iter(buf).chain(rest))
}

/// 对话重试循环。
///
/// 规则见 `provider-info/trae.md` §7.2 第 3 条：`4011` 与 `1001` **各重试一次**，
/// 间隔递增，不做无限重试；已产出内容的请求一律不重试。
///
/// * `attempt`：用当前令牌发出一次请求。
/// * `renew`：令牌失效时续期，入参是**失效的那个令牌**（调用方据此做双检锁，
///   避免并发请求重复轮换 refresh_token），返回新令牌。
/// * `backoff`：第 n 次重试的等待时长（生产用 [`backoff`]；
///   单测传 `|_| Duration::ZERO` 以免真的等）。
///
/// 续期失败（refresh_token 失效）直接把错误抛给调用方，不做无谓重试。
pub async fn chat_with_retry<A, R, FutA, FutR>(
    mut token: String,
    backoff: fn(u32) -> Duration,
    mut attempt: A,
    mut renew: R,
) -> Result<EventStream, ProviderError>
where
    A: FnMut(String) -> FutA,
    FutA: Future<Output = Attempt> + Send,
    R: FnMut(String) -> FutR,
    FutR: Future<Output = Result<String, ProviderError>> + Send,
{
    // 每个码各重试一次：分别计数，避免同一个码被反复重发。
    let mut retried_rate_limit = false;
    let mut retried_auth = false;
    // 退避序号（跨码累计）：保证间隔递增。
    let mut retry_no = 0u32;

    loop {
        match attempt(token.clone()).await {
            Attempt::Fatal(e) => return Err(e),
            // 401 → 令牌失效：上游对过期/无效 JWT 回 `401 {"code":1001}`。
            Attempt::Status { status: 401, body } => {
                if retried_auth {
                    return Err(crate::providers::trae::map_http_error(401, &body));
                }
                retried_auth = true;
                tracing::info!("[trae] 上游回 401（令牌失效），续期后重试");
                token = renew(token).await?;
            }
            Attempt::Status { status, body } => {
                return Err(crate::providers::trae::map_http_error(status, &body));
            }
            Attempt::Stream(stream) => {
                let (buf, rest) = peek(stream).await;
                match classify(&buf) {
                    Action::Return => return Ok(rechain(buf, rest)),
                    Action::Backoff => {
                        if retried_rate_limit {
                            // 已重试过一次：把上游的错误原样交给下游（→ 429）。
                            return Ok(rechain(buf, rest));
                        }
                        retried_rate_limit = true;
                        retry_no += 1;
                        let wait = backoff(retry_no);
                        tracing::info!(
                            "[trae] 上游限流（code={CODE_RATE_LIMIT}），{}s 后重试",
                            wait.as_secs()
                        );
                        tokio::time::sleep(wait).await;
                    }
                    Action::Renew => {
                        if retried_auth {
                            return Ok(rechain(buf, rest));
                        }
                        retried_auth = true;
                        tracing::info!("[trae] 上游回 code={CODE_AUTH}（令牌失效），续期后重试");
                        token = renew(token).await?;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::events::{ErrorKind, UpstreamError};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn err_event(code: &str) -> Event {
        Event::Error(UpstreamError {
            code: Some(code.to_string()),
            message: "boom".to_string(),
            kind: ErrorKind::RateLimit,
        })
    }

    fn stream_of(events: Vec<Event>) -> EventStream {
        Box::pin(stream::iter(events))
    }

    /// 把事件流收集成 `Vec<Event>`。
    async fn collect(s: EventStream) -> Vec<Event> {
        futures_util::StreamExt::collect::<Vec<_>>(s).await
    }

    // ------------------------------------------------------------ classify

    #[test]
    fn 限流码判为退避重试() {
        assert!(matches!(
            classify(&[err_event(CODE_RATE_LIMIT)]),
            Action::Backoff
        ));
    }

    #[test]
    fn 鉴权码判为续期重试() {
        assert!(matches!(classify(&[err_event(CODE_AUTH)]), Action::Renew));
    }

    #[test]
    fn 其它错误不重试() {
        assert!(matches!(classify(&[err_event("4001")]), Action::Return));
        assert!(matches!(classify(&[err_event("3003")]), Action::Return));
    }

    /// 已产出内容的请求一律不重试（内容已发给下游，重发会重复）。
    #[test]
    fn 有内容时不重试() {
        assert!(matches!(
            classify(&[Event::Text("已输出".into()), err_event(CODE_RATE_LIMIT)]),
            Action::Return
        ));
        assert!(matches!(
            classify(&[Event::Reasoning("思考".into()), err_event(CODE_AUTH)]),
            Action::Return
        ));
        assert!(matches!(
            classify(&[
                Event::ToolCall(crate::core::events::ToolCallDelta::default()),
                err_event(CODE_RATE_LIMIT)
            ]),
            Action::Return
        ));
    }

    /// `usage` 不是内容：它在前不影响「可重试」的判定。
    #[test]
    fn usage_在前仍可重试() {
        let usage = Event::Usage(crate::core::events::Usage::default());
        assert!(matches!(
            classify(&[usage, err_event(CODE_RATE_LIMIT)]),
            Action::Backoff
        ));
    }

    /// 没有错误时（正常结束/空流）不重试。
    #[test]
    fn 无错误不重试() {
        assert!(matches!(classify(&[]), Action::Return));
        assert!(matches!(
            classify(&[Event::Finish(crate::core::events::FinishReason::Stop)]),
            Action::Return
        ));
    }

    // ------------------------------------------------------------ backoff

    #[test]
    fn 退避间隔递增且有上限() {
        assert_eq!(backoff(1), Duration::from_secs(2));
        assert_eq!(backoff(2), Duration::from_secs(4));
        assert_eq!(backoff(3), Duration::from_secs(8));
        // 不会无限增长。
        assert_eq!(backoff(100), Duration::from_secs(BACKOFF_MAX_SECS));
    }

    // ------------------------------------------------------------ peek

    /// peek 只读到「内容或错误」为止，`usage` 被跳过但**不会丢**。
    #[tokio::test]
    async fn peek_跳过_usage_且不丢事件() {
        let usage = Event::Usage(crate::core::events::Usage::default());
        let (buf, rest) = peek(stream_of(vec![
            usage.clone(),
            err_event(CODE_RATE_LIMIT),
            Event::Text("后面的".into()),
        ]))
        .await;
        assert_eq!(buf.len(), 2);
        assert!(matches!(&buf[0], Event::Usage(_)));
        assert!(matches!(&buf[1], Event::Error(_)));
        // 余下的流仍带着后面的事件。
        let rest_events = collect(rest).await;
        assert_eq!(rest_events.len(), 1);
    }

    /// peek 读到的内容必须原样拼回去，一个都不能少。
    #[tokio::test]
    async fn rechain_拼回全部事件() {
        let (buf, rest) = peek(stream_of(vec![
            err_event(CODE_RATE_LIMIT),
            Event::Text("x".into()),
        ]))
        .await;
        let all = collect(rechain(buf, rest)).await;
        assert_eq!(all.len(), 2);
        assert!(matches!(&all[0], Event::Error(_)));
        assert!(matches!(&all[1], Event::Text(t) if t == "x"));
    }

    // ------------------------------------------------------- 重试循环

    /// 限流时退避重试一次，第二次成功 → 只发 2 次请求。
    #[tokio::test]
    async fn 限流重试一次后成功() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut attempt = move |_tok: String| {
            let n = seen.fetch_add(1, Ordering::SeqCst);
            async move {
                if n == 0 {
                    Attempt::Stream(stream_of(vec![err_event(CODE_RATE_LIMIT)]))
                } else {
                    Attempt::Stream(stream_of(vec![Event::Text("好了".into())]))
                }
            }
        };

        let s = chat_with_retry(
            "tok".into(),
            |_| Duration::ZERO,
            &mut attempt,
            |_stale: String| async { Ok("tok2".into()) },
        )
        .await
        .expect("重试后应成功");

        assert_eq!(calls.load(Ordering::SeqCst), 2, "应重试一次");
        let evs = collect(s).await;
        assert!(matches!(&evs[0], Event::Text(t) if t == "好了"));
    }

    /// 一直限流 → 只重试一次，然后把上游错误原样交出去（下游映射成 429）。
    #[tokio::test]
    async fn 持续限流只重试一次() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut attempt = move |_tok: String| {
            seen.fetch_add(1, Ordering::SeqCst);
            async move { Attempt::Stream(stream_of(vec![err_event(CODE_RATE_LIMIT)])) }
        };
        let renews = Arc::new(AtomicUsize::new(0));
        let r2 = renews.clone();
        let mut renew = move |_stale: String| {
            r2.fetch_add(1, Ordering::SeqCst);
            async { Ok("tok2".into()) }
        };

        let s = chat_with_retry("tok".into(), |_| Duration::ZERO, &mut attempt, &mut renew)
            .await
            .expect("应返回事件流（错误在流内）");

        assert_eq!(calls.load(Ordering::SeqCst), 2, "只重试一次");
        assert_eq!(renews.load(Ordering::SeqCst), 0, "限流不触发续期");
        let evs = collect(s).await;
        match &evs[0] {
            Event::Error(e) => assert_eq!(e.code.as_deref(), Some(CODE_RATE_LIMIT)),
            other => panic!("应透出上游错误: {other:?}"),
        }
    }

    /// 401 → 续期后重试一次。
    #[tokio::test]
    async fn 令牌失效续期后重试() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut attempt = move |tok: String| {
            let n = seen.fetch_add(1, Ordering::SeqCst);
            let tok = tok.clone();
            async move {
                if n == 0 {
                    Attempt::Status {
                        status: 401,
                        body: r#"{"code":1001}"#.into(),
                    }
                } else {
                    // 第二次必须拿到**续期后的**令牌。
                    assert_eq!(tok, "tok2");
                    Attempt::Stream(stream_of(vec![Event::Text("好了".into())]))
                }
            }
        };
        let renews = Arc::new(AtomicUsize::new(0));
        let r2 = renews.clone();
        let mut renew = move |_stale: String| {
            r2.fetch_add(1, Ordering::SeqCst);
            async { Ok("tok2".into()) }
        };

        let s = chat_with_retry("tok".into(), |_| Duration::ZERO, &mut attempt, &mut renew)
            .await
            .expect("续期后应成功");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(renews.load(Ordering::SeqCst), 1);
        let evs = collect(s).await;
        assert!(matches!(&evs[0], Event::Text(t) if t == "好了"));
    }

    /// 一直 401 → 只续期一次，然后报错。
    #[tokio::test]
    async fn 持续令牌失效只续期一次() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut attempt = move |_tok: String| {
            seen.fetch_add(1, Ordering::SeqCst);
            async move {
                Attempt::Status {
                    status: 401,
                    body: r#"{"code":1001}"#.into(),
                }
            }
        };
        let renews = Arc::new(AtomicUsize::new(0));
        let r2 = renews.clone();
        let mut renew = move |_stale: String| {
            r2.fetch_add(1, Ordering::SeqCst);
            async { Ok("tok2".into()) }
        };

        let err = match chat_with_retry("tok".into(), |_| Duration::ZERO, &mut attempt, &mut renew)
            .await
        {
            Ok(_) => panic!("应报错"),
            Err(e) => e,
        };
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(renews.load(Ordering::SeqCst), 1);
        assert!(matches!(err, ProviderError::Unauthorized(_)), "{err:?}");
    }

    /// 流内 `1001` 也要走续期重试。
    #[tokio::test]
    async fn 流内鉴权码续期重试() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut attempt = move |_tok: String| {
            let n = seen.fetch_add(1, Ordering::SeqCst);
            async move {
                if n == 0 {
                    Attempt::Stream(stream_of(vec![err_event(CODE_AUTH)]))
                } else {
                    Attempt::Stream(stream_of(vec![Event::Text("好了".into())]))
                }
            }
        };
        let renews = Arc::new(AtomicUsize::new(0));
        let r2 = renews.clone();
        let mut renew = move |_stale: String| {
            r2.fetch_add(1, Ordering::SeqCst);
            async { Ok("tok2".into()) }
        };

        let s = chat_with_retry("tok".into(), |_| Duration::ZERO, &mut attempt, &mut renew)
            .await
            .expect("续期后应成功");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(renews.load(Ordering::SeqCst), 1);
        let evs = collect(s).await;
        assert!(matches!(&evs[0], Event::Text(t) if t == "好了"));
    }

    /// 两个码各重试一次 → 最多 3 次请求，不会无限重试。
    #[tokio::test]
    async fn 两个码各重试一次() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut attempt = move |_tok: String| {
            let n = seen.fetch_add(1, Ordering::SeqCst);
            async move {
                match n {
                    0 => Attempt::Stream(stream_of(vec![err_event(CODE_RATE_LIMIT)])),
                    1 => Attempt::Stream(stream_of(vec![err_event(CODE_AUTH)])),
                    _ => Attempt::Stream(stream_of(vec![err_event(CODE_RATE_LIMIT)])),
                }
            }
        };
        let renews = Arc::new(AtomicUsize::new(0));
        let r2 = renews.clone();
        let mut renew = move |_stale: String| {
            r2.fetch_add(1, Ordering::SeqCst);
            async { Ok("tok2".into()) }
        };

        let _ = chat_with_retry("tok".into(), |_| Duration::ZERO, &mut attempt, &mut renew).await;
        assert_eq!(calls.load(Ordering::SeqCst), 3, "共 3 次：各码各重试一次");
        assert_eq!(renews.load(Ordering::SeqCst), 1);
    }

    /// 网络层失败不重试（重发也不会变好）。
    #[tokio::test]
    async fn 网络失败不重试() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut attempt = move |_tok: String| {
            seen.fetch_add(1, Ordering::SeqCst);
            async { Attempt::Fatal(ProviderError::Other("断了".into())) }
        };
        let err = match chat_with_retry(
            "tok".into(),
            |_| Duration::ZERO,
            &mut attempt,
            |_stale: String| async { Ok("tok2".into()) },
        )
        .await
        {
            Ok(_) => panic!("应报错"),
            Err(e) => e,
        };
        assert_eq!(calls.load(Ordering::SeqCst), 1, "不该重试");
        assert!(matches!(err, ProviderError::Other(_)), "{err:?}");
    }

    /// 续期闭包必须收到**失效的那个令牌**——调用方靠它做双检锁，
    /// 否则并发请求会重复轮换 refresh_token 互相作废。
    #[tokio::test]
    async fn 续期收到的是失效的令牌() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        let mut attempt = move |_tok: String| async {
            Attempt::Status {
                status: 401,
                body: r#"{"code":1001}"#.into(),
            }
        };
        let mut renew = move |stale: String| {
            s2.lock().unwrap().push(stale);
            async { Ok("tok2".into()) }
        };

        let _ = chat_with_retry(
            "stale-tok".into(),
            |_| Duration::ZERO,
            &mut attempt,
            &mut renew,
        )
        .await;
        assert_eq!(
            *seen.lock().unwrap(),
            vec!["stale-tok".to_string()],
            "续期应收到失效的令牌"
        );
    }

    /// 续期失败直接把错误抛出去，不做无谓的第二次尝试。
    #[tokio::test]
    async fn 续期失败即报错() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut attempt = move |_tok: String| {
            seen.fetch_add(1, Ordering::SeqCst);
            async {
                Attempt::Status {
                    status: 401,
                    body: "{}".into(),
                }
            }
        };
        let err = match chat_with_retry(
            "tok".into(),
            |_| Duration::ZERO,
            &mut attempt,
            |_stale: String| async {
                Err(ProviderError::Unauthorized("refresh_token 已失效".into()))
            },
        )
        .await
        {
            Ok(_) => panic!("应报错"),
            Err(e) => e,
        };
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(matches!(err, ProviderError::Unauthorized(_)), "{err:?}");
    }
}
