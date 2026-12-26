//! WorkBuddy HTTP 层：域名、路径、业务信封与错误映射。
//!
//! 协议见 `provider-info/workbuddy.md` §1–§2。上游一律用腾讯系信封
//! `{"code":<int>,"msg":"…","data":{…}}`，**HTTP 200 也可能是业务失败**
//! （例如轮询令牌时回 `11217` 表示「用户尚未完成登录」），故一律先解信封。

use crate::core::text::truncate_chars;
use serde::Deserialize;
use serde::de::DeserializeOwned;

/// 主 endpoint（中国版）。
pub const HOST: &str = "https://www.workbuddy.cn";

/// 登录平台标识（`platform` 参数）。
pub const PLATFORM: &str = "workbuddy";

/// 授权入口（`POST {HOST}/v2/plugin/auth/state`）。
pub const AUTH_STATE_PATH: &str = "/v2/plugin/auth/state";
/// 令牌轮询（`GET {HOST}/v2/plugin/auth/token`）。
pub const AUTH_TOKEN_PATH: &str = "/v2/plugin/auth/token";
/// 令牌续期（`POST {HOST}/v2/plugin/auth/token/refresh`）。
pub const AUTH_REFRESH_PATH: &str = "/v2/plugin/auth/token/refresh";
/// 账号信息（`GET {HOST}/v2/plugin/account`）。
pub const ACCOUNT_PATH: &str = "/v2/plugin/account";
/// 产品配置（`GET {HOST}/v3/config`）。
///
/// 桌面端 `ProductManager` 用的就是这个端点。
pub const CONFIG_PATH: &str = "/v3/config";
/// 个人模型目录（`GET {HOST}/v2/enterprises/personal/models`）。
///
/// **这是对话侧真正可用的目录**：`/v3/config` 里的 `data.models[]` 是桌面端
/// 自己的模型表（含图像/视频/补全模型），其中一部分模型在
/// `/v2/chat/completions` 上并**没有接入**（回 `code=11102`
/// `model [x] service info not found`）；而本端点返回的是 CLI agent 实际
/// 可用的模型清单，且带完整的 `reasoning.supportedEfforts` 声明。
pub const PERSONAL_MODELS_PATH: &str = "/v2/enterprises/personal/models";
/// 对话（`POST {HOST}/v2/chat/completions`）。
pub const CHAT_PATH: &str = "/v2/chat/completions";
/// 资源包汇总（个人余额，**无** `/v2` 前缀）。
pub const RESOURCE_SUMMARY_PATH: &str = "/billing/meter/get-user-resource-summary";
/// 企业用量（企业余额，**带** `/v2` 前缀）。
pub const ENTERPRISE_USAGE_PATH: &str = "/v2/billing/meter/get-enterprise-user-usage";
/// 签到活动状态。
pub const CHECKIN_STATUS_PATH: &str = "/v2/billing/meter/checkin-activity-status";
/// 每日签到。
pub const DAILY_CHECKIN_PATH: &str = "/v2/billing/meter/daily-checkin";

/// 登录轮询间隔（秒）。官方客户端固定 1s。
pub const POLL_INTERVAL_SECS: u64 = 1;
/// 登录轮询总超时（秒）。官方客户端固定 5 分钟。
pub const POLL_TIMEOUT_SECS: u64 = 300;

/// 业务码：令牌尚未就绪（用户还没在网页完成登录）。
pub const CODE_TOKEN_PENDING: i64 = 11217;
/// 业务码：账号尚未就绪。
pub const CODE_ACCOUNT_PENDING: i64 = 12151;

/// endpoint 主机名（官方 `enterpriseHeaders()` 在缺省时用它当 `X-Domain`）。
pub const DOMAIN: &str = "www.workbuddy.cn";

/// 客户端 UA。
///
/// **必需**：上游 `/v3/config` 会校验 UA，缺失或不是 WorkBuddy 品牌 UA 时
/// 回 `code=12403`（`check ua, get coding copilot version error`）。
/// 官方取值是 `WorkBuddy/<版本>`（来源: `main/connector-harness-marketplace.js`
/// @ `` `User-Agent`:`WorkBuddy/${ms.WORKBUDDY_CLIENT_VERSION}` ``，
/// 其中 `WORKBUDDY_CLIENT_VERSION` 取 `process.env.WORKBUDDY_APP_VERSION`，
/// 而 `WORKBUDDY_APP_VERSION` = `electron.app.getVersion()` = 桌面端 `package.json` 的 `version`）。
///
/// 易变：随客户端版本递增。当前按官方 Linux 包 `5.11.8` 实测。
pub const UA: &str = "WorkBuddy/5.11.8";

/// 客户端桌面版本（对话 UA 拼接用，见 [`chat_user_agent`]）。
///
/// 来源：官方 Linux 安装包 `workbuddy-linux-x64-deb` 的
/// `resources/app.asar/package.json` @ `version = 5.11.8.45417984-2cb2a2cb`，
/// 且 MITM 抓包实测 chat UA 中桌面段为 `5.11.8`。
pub const CLIENT_VERSION: &str = "5.11.8";

/// 官方对话 CLI（内置 `@genie/agent-cli`）的版本。
///
/// 来源：官方 Linux 桌面端 `5.11.8` 内置
/// `resources/app.asar.unpacked/cli/package.json` @ `"version": "2.176.0"`，
/// 且 MITM 抓包实测每个 `/v2/chat/completions` 请求的 UA 为
/// `WorkBuddy/5.11.8 WorkBuddy/5.11.8 CLI/2.176.0`。
///
/// 注意：UA 中的桌面版本随客户端更新而变化；这里以抓包实测值为准，不要臆造
/// 更高版本（错误/超前的版本号本身也是画像异常信号）。
pub const CLI_VERSION: &str = "2.176.0";

/// 对话请求的 `User-Agent`（MITM 抓包实测，官方桌面端 5.11.8 / CLI 2.176.0）。
///
/// 官方格式为 `WorkBuddy/<桌面版> WorkBuddy/<桌面版> CLI/<CLI 版本>`（重复
/// 两段桌面 UA 是官方拦截器拼接的原样行为）。
pub fn chat_user_agent() -> String {
    format!("WorkBuddy/{CLIENT_VERSION} WorkBuddy/{CLIENT_VERSION} CLI/{CLI_VERSION}")
}

/// 对话侧请求头——**严格对齐 MITM 抓包到的官方真实请求**。
///
/// 2026-12-26 用 mitmproxy 解密官方 Linux 桌面端 `5.11.8` 的 22 个
/// `/v2/chat/completions`，每个请求有且仅有以下 8 个头（HTTP/2 伪头除外）：
///
/// ```text
/// Content-Type: application/json
/// X-Conversation-ID: <会话 UUID，同一对话稳定>
/// X-Request-ID: <32 位无连字符 hex，每轮新生成>
/// X-Conversation-Message-ID: <与 X-Request-ID 同值>
/// X-Conversation-Request-ID: <32 位无连字符 hex，每轮新生成，常等于 messageId>
/// Authorization: Bearer <acr=0 的正常会话令牌>
/// X-Domain: www.workbuddy.cn
/// User-Agent: WorkBuddy/5.11.8 WorkBuddy/5.11.8 CLI/2.176.0
/// ```
///
/// 官方**不发送** `X-Product` / `X-Auth-Method` / `X-Id-Source` / `X-UserInfo` /
/// `X-Client-*` / `X-Agent-*` / `X-Device-*` 等头（这些只出现在登录 state、
/// 设备上报等其它端点，或 Win/macOS 的图灵 SDK 注入）。此前实现把它们堆到
/// chat 上反而造成画像偏离；真正导致「约 20 次后整会话被吊销」的根因是
/// 登录后缺少一次 refresh 把 `acr=1` 令牌升级为 `acr=0`（见
/// [`crate::providers::workbuddy::auth::upgrade_session`]），已另行修复。
///
/// 参数：
/// * `request_id`：本轮的 32 位无连字符消息/请求 ID（同时用于
///   `X-Request-ID` 与 `X-Conversation-Message-ID`）。
/// * `conversation_id`：稳定的会话 ID；为空时退回本轮 `request_id`
///   （单轮无状态代理下每个请求自成一会话，仍符合 UUID 形态）。
pub fn chat_headers(
    access_token: &str,
    domain: &str,
    request_id: &str,
    conversation_id: &str,
) -> Vec<(&'static str, String)> {
    let domain = domain.trim();
    let conversation_id = if conversation_id.trim().is_empty() {
        request_id
    } else {
        conversation_id
    };
    vec![
        ("Content-Type", "application/json".to_string()),
        ("Authorization", format!("Bearer {access_token}")),
        (
            "X-Domain",
            if domain.is_empty() {
                DOMAIN.to_string()
            } else {
                domain.to_string()
            },
        ),
        ("User-Agent", chat_user_agent()),
        // 会话谱系头：同一对话内 conversation 稳定，消息/请求 ID 每轮更新。
        ("X-Conversation-ID", conversation_id.to_string()),
        ("X-Request-ID", request_id.to_string()),
        ("X-Conversation-Message-ID", request_id.to_string()),
        (
            "X-Conversation-Request-ID",
            crate::core::text::uuid_v4_simple(),
        ),
    ]
}

/// 业务信封。
#[derive(Debug, Deserialize)]
#[serde(
    rename_all = "camelCase",
    bound(deserialize = "T: serde::de::DeserializeOwned")
)]
pub struct Envelope<T> {
    /// 业务码，`0` 为成功。
    #[serde(default)]
    pub code: Option<i64>,
    /// 错误文案（失败时）。
    #[serde(default)]
    pub msg: Option<String>,
    /// 双语文案（腾讯系特有）。
    #[serde(default)]
    pub display_msg: Option<serde_json::Value>,
    /// 业务数据。
    #[serde(default)]
    pub data: Option<T>,
}

impl<T> Envelope<T> {
    pub fn is_ok(&self) -> bool {
        self.code.unwrap_or(0) == 0
    }

    /// 错误描述：`msg` 优先，缺失时用 `displayMsg`。
    pub fn describe(&self) -> String {
        let base = self
            .msg
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| match &self.display_msg {
                Some(v) => display_msg_text(v).unwrap_or_else(|| "未知业务错误".to_string()),
                None => "未知业务错误".to_string(),
            });
        match self.code {
            Some(c) if c != 0 => format!("{c} {base}"),
            _ => base,
        }
    }
}

/// 取 `displayMsg` 里的文案（对象形态取 `zh`，否则取第一个字符串值）。
///
/// 找不到可用文案时返回 `None`（调用方据此回退到 `msg`）。
pub fn display_msg_text(v: &serde_json::Value) -> Option<String> {
    let text = match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Object(m) => m
            .get("zh")
            .and_then(|x| x.as_str())
            .or_else(|| m.values().find_map(|x| x.as_str()))
            .unwrap_or_default()
            .to_string(),
        other => other.to_string(),
    };
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("网络请求失败: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("上游 HTTP {status}: {body}")]
    Status { status: u16, body: String },
    #[error("响应解析失败: {0}")]
    Decode(String),
    /// 业务错误（信封 `code != 0`）。
    #[error("业务错误({code:?}): {message}")]
    Business { code: Option<i64>, message: String },
}

impl HttpError {
    /// 业务码（仅 `Business` 变体有）。对话阶段用于区分渠道/账号类错误。
    #[allow(dead_code)]
    pub fn business_code(&self) -> Option<i64> {
        match self {
            HttpError::Business { code, .. } => *code,
            _ => None,
        }
    }
}

impl From<HttpError> for crate::core::provider::ProviderError {
    fn from(e: HttpError) -> Self {
        use crate::core::provider::ProviderError as P;
        match e {
            HttpError::Transport(err) => P::Transport(err),
            ref other @ HttpError::Status {
                status: 401 | 403, ..
            } => P::Unauthorized(other.to_string()),
            HttpError::Business { code: Some(c), .. }
                if c == CODE_TOKEN_PENDING || c == CODE_ACCOUNT_PENDING =>
            {
                P::Other(e.to_string())
            }
            HttpError::Decode(_) => P::Protocol(e.to_string()),
            _ => P::Other(e.to_string()),
        }
    }
}

/// 构建 HTTP 客户端（登录 / 续期 / 目录 / 签到 / 余额等一次性请求）。
pub fn client() -> Result<reqwest::Client, reqwest::Error> {
    crate::core::http::client(crate::core::http::Spec::ua(UA).timeout(60))
}

/// 对话客户端：**不能设总超时**。
///
/// SSE 是可以持续数分钟的长连接，压缩或长回答整体耗时轻易超过 60s，
/// 总超时会在流中途掐断，表现为 `读取上游流失败: ... operation timed out`。
/// 只限连接建立与「两次数据到达的间隔」。
pub fn chat_client() -> Result<reqwest::Client, reqwest::Error> {
    crate::core::http::client(
        crate::core::http::Spec::ua(UA)
            .connect_timeout(20)
            .read_timeout(600),
    )
}

/// 构造 `auth/state` / `auth/token` 用的「无身份」请求头。
///
/// 官方在这两个端点上显式声明不带身份（`X-No-*` 头），避免带上旧的
/// Authorization / 用户 id 被服务端误判成「已登录」而直接返回旧令牌。
pub fn anonymous_headers() -> Vec<(&'static str, String)> {
    vec![
        ("X-No-Authorization", "true".to_string()),
        ("X-No-User-Id", "true".to_string()),
        ("X-No-Enterprise-Id", "true".to_string()),
        ("X-No-Department-Info", "true".to_string()),
        ("Accept", "application/json".to_string()),
        ("Content-Type", "application/json".to_string()),
    ]
}

/// 构造带身份的请求头（`/account`、续期用）。
///
/// 官方 `enterpriseHeaders()` 还会带 `X-Domain`（租户域名，缺省用 endpoint 主机名）。
pub fn auth_headers(access_token: &str, domain: &str) -> Vec<(&'static str, String)> {
    let mut headers = vec![
        ("Authorization", format!("Bearer {access_token}")),
        ("Accept", "application/json".to_string()),
        ("Content-Type", "application/json".to_string()),
        ("User-Agent", UA.to_string()),
    ];
    let domain = domain.trim();
    headers.push((
        "X-Domain",
        if domain.is_empty() {
            DOMAIN.to_string()
        } else {
            domain.to_string()
        },
    ));
    headers
}

/// 发 POST 并解信封。
pub async fn post_envelope<B, R>(
    client: &reqwest::Client,
    url: &str,
    headers: &[(&str, String)],
    body: &B,
) -> Result<R, HttpError>
where
    B: serde::Serialize + ?Sized,
    R: DeserializeOwned,
{
    let payload = serde_json::to_vec(body).map_err(|e| HttpError::Decode(e.to_string()))?;
    let mut http = client.post(url).body(payload);
    for (k, v) in headers {
        http = http.header(*k, v);
    }
    let resp = http.send().await?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    parse_envelope::<R>(status.as_u16(), &text)
}

/// 发 GET 并解信封。
pub async fn get_envelope<R>(
    client: &reqwest::Client,
    url: &str,
    headers: &[(&str, String)],
) -> Result<R, HttpError>
where
    R: DeserializeOwned,
{
    let mut http = client.get(url);
    for (k, v) in headers {
        http = http.header(*k, v);
    }
    let resp = http.send().await?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    parse_envelope::<R>(status.as_u16(), &text)
}

/// 把 HTTP 状态 + 原文解析成 `data`。
///
/// 业务错误可能回非 2xx，故先按信封解析：能拿到业务码就报业务错（保留错误码）。
pub fn parse_envelope<R: DeserializeOwned>(status: u16, text: &str) -> Result<R, HttpError> {
    if let Ok(env) = serde_json::from_str::<Envelope<R>>(text)
        && !env.is_ok()
    {
        return Err(HttpError::Business {
            code: env.code,
            message: env.describe(),
        });
    }
    if !(200..300).contains(&status) {
        return Err(HttpError::Status {
            status,
            body: truncate_chars(text, 300),
        });
    }
    let env: Envelope<R> = serde_json::from_str(text)
        .map_err(|e| HttpError::Decode(format!("{e}; 原文: {}", truncate_chars(text, 300))))?;
    env.data
        .ok_or_else(|| HttpError::Decode("响应缺少 data".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_ok_when_code_zero() {
        let e: Envelope<serde_json::Value> =
            serde_json::from_str(r#"{"code":0,"data":{}}"#).unwrap();
        assert!(e.is_ok());
    }

    #[test]
    fn 业务错误保留码与文案() {
        let e: Envelope<serde_json::Value> =
            serde_json::from_str(r#"{"code":11217,"msg":"pending"}"#).unwrap();
        assert!(!e.is_ok());
        assert!(e.describe().contains("11217"));
        assert!(e.describe().contains("pending"));
    }

    #[test]
    fn display_msg_优先中文() {
        let e: Envelope<serde_json::Value> = serde_json::from_str(
            r#"{"code":11140,"displayMsg":{"zh":"账号异常","en":"abnormal"}}"#,
        )
        .unwrap();
        assert!(e.describe().contains("账号异常"), "{}", e.describe());
    }

    #[test]
    fn 缺码视为成功() {
        let e: Envelope<serde_json::Value> = serde_json::from_str(r#"{"data":1}"#).unwrap();
        assert!(e.is_ok());
    }
}
