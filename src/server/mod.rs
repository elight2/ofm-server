//! HTTP 服务：`/v1/chat/completions`、`/v1/models`、`/health`。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::Query;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::StreamExt;

pub mod auth;
pub mod codex_catalog;
pub mod openai;
pub mod prompt;
pub mod responses;

use std::path::PathBuf;

use crate::config::Config;
use crate::core::registry::Registry;
use crate::core::throttle::Throttle;
use crate::server::openai::{request as reqconv, translate, types};

#[derive(Clone)]
pub struct AppState {
    pub registry: Arc<Registry>,
    /// 运行目录，用于定位 `<root>/prompts/<供应商id>.md`。
    pub root: PathBuf,
    /// 每供应商一份对话请求节流器，见 [`crate::core::throttle`]。
    pub throttles: Arc<BTreeMap<&'static str, Throttle>>,
    /// 下游 api key 白名单（空 = 不校验），见 [`auth`]。
    pub api_keys: auth::ApiKeys,
}

impl AppState {
    /// 按配置为每个供应商建一份节流器（同一个 `min_interval`）。
    ///
    /// 各供应商独立计时：trae 的间隔不会拖慢 codearts。
    pub fn new(
        registry: Arc<Registry>,
        root: PathBuf,
        min_interval: Duration,
        max_in_flight: usize,
        api_keys: auth::ApiKeys,
    ) -> Self {
        let throttles = registry
            .all()
            .map(|p| (p.id(), Throttle::new(min_interval, max_in_flight)))
            .collect();
        Self {
            registry,
            root,
            throttles: Arc::new(throttles),
            api_keys,
        }
    }
}

/// 下游请求体上限：64 MiB。
///
/// axum 对 `String`/`Bytes`/`Json` 等提取器默认只接受 2 MiB，图片经 base64
/// 后体积膨胀约 4/3，稍大的截图就会在入口被 `413 Failed to buffer the request body`
/// 拒掉。这里放宽到 64 MiB；图片内容本身不做任何转码，原样透传给上游。
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

pub fn router(state: AppState) -> Router {
    // `/health` 不校验 key（探活用），其余出口接口受 `api_keys` 保护。
    // `DefaultBodyLimit` 必须挂在路由方法上或 Router 上，普通 `.layer()` 不生效。
    let guarded = Router::new()
        .route("/v1/models", get(list_models))
        .route(
            "/v1/chat/completions",
            post(chat_completions).layer(axum::extract::DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        // OpenAI Responses API：与 chat 共用同一套供应商实现（见 `responses` 模块）。
        .route(
            "/v1/responses",
            post(responses::create_response)
                .layer(axum::extract::DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::require_key,
        ));

    Router::new()
        .route("/health", get(health))
        .merge(guarded)
        .with_state(state)
}

async fn health() -> impl IntoResponse {
    axum::Json(serde_json::json!({"status": "ok"}))
}

/// 下游可见的模型 id：恒为 `供应商id/模型名`，不含 ` (x倍率)` 后缀。
///
/// 倍率（`ModelInfo::rate`）仍然完整保留在模型目录中，仅供 `ofm-server status`
/// 展示，**不下发给下游**：README 规定对外模型名不带倍率，以免模型名称随
/// 倍率变动而变（客户端侧配置的模型名因此保持稳定）。
fn downstream_model_id(provider_id: &str, model: &str) -> String {
    format!("{provider_id}/{model}")
}

/// `/v1/models` 的 query：`client_version` 非空 → 返回 Codex 目录形态。
#[derive(Debug, serde::Deserialize)]
struct ModelsQuery {
    #[serde(default)]
    client_version: Option<String>,
}

async fn list_models(State(app): State<AppState>, Query(q): Query<ModelsQuery>) -> Response {
    let created = crate::core::clock::now_secs() as u64;
    let mut data = Vec::new();
    let mut codex_models = Vec::new();
    for (provider_id, models) in app.registry.list_models().await {
        for m in models {
            let id = downstream_model_id(provider_id, &m.model);
            codex_models.push(codex_catalog::CodexModelInfo::new(
                id.clone(),
                m.display_name.clone(),
            ));
            data.push(types::ModelCard {
                id,
                object: "model",
                created,
                owned_by: provider_id.to_string(),
            });
        }
    }
    // Codex CLI 请求 /models 时必带 `client_version`，只认 `{"models":[...]}` 形态；
    // 其余客户端（含 /v1/chat/completions）返回 OpenAI 标准形态。
    if q.client_version.as_deref().is_some_and(|v| !v.is_empty()) {
        return axum::Json(codex_catalog::CodexModelsResponse {
            models: codex_models,
        })
        .into_response();
    }
    axum::Json(types::ModelList {
        object: "list",
        data,
    })
    .into_response()
}

async fn chat_completions(State(app): State<AppState>, body: String) -> Response {
    let req: types::ChatRequest = match serde_json::from_str(&body) {
        Ok(r) => r,
        Err(e) => {
            return openai::error_response(
                StatusCode::BAD_REQUEST,
                format!("请求体解析失败: {e}"),
                "invalid_request_error",
                None,
            );
        }
    };

    // 路由 `供应商id/模型名`。
    let (provider_id, model) = match Registry::route(&req.model) {
        Some(r) => (r.provider.to_string(), r.model.to_string()),
        None => {
            return openai::error_response(
                StatusCode::BAD_REQUEST,
                format!("模型名须为 `供应商id/模型名`，收到 `{}`", req.model),
                "invalid_request_error",
                Some("model_not_found".into()),
            );
        }
    };
    let Some(provider) = app.registry.get(&provider_id) else {
        return openai::error_response(
            StatusCode::BAD_REQUEST,
            format!("未知供应商 `{provider_id}`"),
            "invalid_request_error",
            Some("model_not_found".into()),
        );
    };

    let stream = req.stream;
    let include_usage = req.stream_options.map(|o| o.include_usage).unwrap_or(false);
    let requested_model = req.model.clone();

    let mut preq = match reqconv::to_provider_request(model, req) {
        Ok(p) => p,
        Err(e) => {
            return openai::error_response(
                StatusCode::BAD_REQUEST,
                e.to_string(),
                "invalid_request_error",
                None,
            );
        }
    };

    // 自定义系统提示词：追加在客户端自带 system 之后（README「配置信息」）。
    // 读文件失败/不存在都只是不注入，绝不阻断请求。
    if let Some(prompt) = prompt::load(&app.root, &provider_id) {
        prompt::apply(&mut preq, &prompt);
    }

    let ctx = translate::Ctx {
        id: gen_id(),
        created: crate::core::clock::now_secs() as u64,
        model: requested_model,
        include_usage,
    };

    // 节流：同一供应商两次请求的发出时刻至少相隔配置的间隔；同时受在途
    // 并发上限约束。permit 必须存活到整个响应流结束（见函数末尾）。
    let _throttle_permit = if let Some(throttle) = app.throttles.get(provider_id.as_str()) {
        throttle.acquire().await
    } else {
        crate::core::throttle::Permit::none()
    };

    // 拿流；供应商层整体失败（未进入事件流）时直接映射 HTTP 错误。
    let events = match provider.chat(preq).await {
        Ok(s) => s,
        Err(e) => {
            let status = StatusCode::from_u16(translate::provider_err_status(&e))
                .unwrap_or(StatusCode::BAD_GATEWAY);
            let body = translate::provider_err_body(e);
            return (status, axum::Json(body)).into_response();
        }
    };

    // peek 首帧：错误且在内容之前 → 仍可返回 HTTP 错误。
    let (first, rest) = {
        let mut s = events;
        let first = s.next().await;
        (first, s)
    };

    if let Some(ev) = &first
        && let Some((status, body)) = translate::classify_first(ev)
    {
        let code = status_from_u16(status);
        return (code, axum::Json(body)).into_response();
    }

    if !stream {
        return match translate::aggregate(ctx, first, rest).await {
            Ok(completion) => axum::Json(completion).into_response(),
            Err(body) => {
                let status = translate::status_for_error_type(&body.error.kind);
                (status, axum::Json(body)).into_response()
            }
        };
    }

    // 流式：SSE 编码。`[DONE]` 统一在流末尾发一次（含错误帧之后）。
    let out = translate::stream(ctx, first, rest);
    // 把并发槽 permit 挂到输出流上：流被消费到结束（或客户端断开导致流被
    // drop）时 permit 才 drop，槽位随之归还。
    let guarded = futures_util::stream::unfold(
        (out, Some(_throttle_permit)),
        |(mut out, permit)| async move { out.next().await.map(|item| (item, (out, permit))) },
    );
    let body = axum::body::Body::from_stream(frames_with_done(guarded));

    Response::builder()
        .status(StatusCode::OK)
        .header(axum::http::header::CONTENT_TYPE, "text/event-stream")
        .header(axum::http::header::CACHE_CONTROL, "no-cache")
        .header(axum::http::header::CONNECTION, "keep-alive")
        .body(body)
        .expect("SSE 响应构造失败")
}

fn status_from_u16(code: u16) -> StatusCode {
    StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_GATEWAY)
}

/// 在事件流末尾补一帧 `data: [DONE]`。
pub(crate) fn frames_with_done<S>(
    frames: S,
) -> impl futures_util::Stream<Item = Result<bytes::Bytes, std::io::Error>>
where
    S: futures_util::Stream<Item = Result<bytes::Bytes, std::io::Error>>,
{
    let tail = futures_util::stream::once(async {
        Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"data: [DONE]\n\n"))
    });
    frames.chain(tail)
}

/// 请求 id：`chatcmpl-` + 12 位十六进制随机串。
fn gen_id() -> String {
    let mut buf = [0u8; 6];
    let _ = getrandom::fill(&mut buf);
    let hex = crate::core::text::hex_lower(&buf);
    format!("chatcmpl-{hex}")
}

/// 启动服务并阻塞。自动签到任务由 `cli::serve` 负责编排。
pub async fn run(state: AppState, config: &Config) -> std::io::Result<()> {
    let addr = config.socket_addr();
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("监听 http://{addr}");
    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("收到退出信号，正在关闭");
}

#[cfg(test)]
mod tests {
    use super::downstream_model_id;

    #[test]
    fn 下游模型id不含倍率后缀() {
        assert_eq!(downstream_model_id("trae", "glm-5.2"), "trae/glm-5.2");
        assert_eq!(
            downstream_model_id("codearts", "claude-sonnet"),
            "codearts/claude-sonnet"
        );
    }

    #[test]
    fn 模型名自带的括号不被误改() {
        assert_eq!(
            downstream_model_id("trae", "model (beta)"),
            "trae/model (beta)"
        );
    }
}
