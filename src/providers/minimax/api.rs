//! MiniMax HTTP 层：域名、固定参数、PKCE、OAuth 表单请求。
//!
//! 协议见 `provider-info/minimax.md` §1。登录走 OAuth 2.0 设备码授权 + PKCE，
//! 认证域（`account.minimax.cn`）与 API 域（`agent.minimax.cn`）分离，
//! 且域名**写死预设**，不读模型目录下发的旧 `baseURL`（§0 出入 1）。

use crate::core::text::truncate_chars;
use serde::Deserialize;
use serde::de::DeserializeOwned;

/// 账号中心（OAuth 设备码、令牌、撤销）。
pub const ACCOUNT_HOST: &str = "https://account.minimax.cn";
/// API 域（模型目录、对话）。
///
/// 目录下发的 `options.baseURL` 是旧域名 `agent.minimaxi.com`，按 §0 出入 1 忽略。
pub const AGENT_HOST: &str = "https://agent.minimax.cn";
/// 设备码端点。
pub const DEVICE_CODE_PATH: &str = "/oauth2/device/code";
/// 令牌端点（设备码轮询与 refresh_token 续期共用）。
pub const TOKEN_PATH: &str = "/oauth2/token";
/// 模型目录路径。
///
/// 注意：**不能**从对话 baseURL 推导（源码会拼成 `…/llm/v1/models`），
/// 抓包的真实路径比它少一级 `llm/v1`（§4）。
pub const MODELS_PATH: &str = "/mavis/api/v1/models";
/// 模型目录的必需 query（§4）。
pub const MODELS_QUERY: &str = "region=cn&buildEnv=prod";

/// Code/desktop 域（`code.minimax.cn`）。
///
/// 官方客户端抓包里 signin/status、signin/claim、get_membership_info、user/info
/// 全走这个域，而非 `agent.minimax.cn`。签到**写路径**疑似按 host 门控落账
/// （见 `provider-info/minimax.md`），故签到/余额切到此域并补齐完整 query。
pub const CODE_HOST: &str = "https://code.minimax.cn";

/// user/info 端点 —— `user_id` 的来源（响应 `data.userInfo.realUserID`）。
pub const USER_INFO_PATH: &str = "/v1/api/user/info";

/// OAuth 固定参数。
pub const CLIENT_ID: &str = "mcode-public";
/// 授权范围。
pub const SCOPE: &str = "agent.default";
/// 令牌受众。
pub const AUDIENCE: &str = "agent-backend";

/// 设备码授权类型（设备码轮询用）。
pub const GRANT_DEVICE_CODE: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// `slow_down` 时轮询间隔的增量（秒），见 §1 轮询分支。
pub const SLOW_DOWN_INCREMENT_SECS: u64 = 5;

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("网络请求失败: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("上游 HTTP {status}: {body}")]
    Status { status: u16, body: String },
    #[error("响应解析失败: {0}")]
    Decode(String),
    /// OAuth 标准错误体：`{"error":"…","error_description":"…"}`。
    #[error("OAuth 错误({error}): {description}")]
    OAuth { error: String, description: String },
}

impl From<HttpError> for crate::core::provider::ProviderError {
    fn from(e: HttpError) -> Self {
        use crate::core::provider::ProviderError as P;
        match e {
            HttpError::Transport(err) => P::Transport(err),
            ref other @ HttpError::Status {
                status: 401 | 403, ..
            } => P::Unauthorized(other.to_string()),
            ref other @ HttpError::Decode(_) => P::Protocol(other.to_string()),
            ref other => P::Other(other.to_string()),
        }
    }
}

/// OAuth 端点用 UA。抓包里客户端侧请求不校验 UA，用简洁标识即可。
pub const UA: &str = "MiniMaxCode";

/// 模型目录用 UA。
///
/// 与对话接口不同：目录接口要**桌面浏览器完整 UA**（§4 抓包），
/// 对话接口用 `MiniMaxAgent`。
///
/// 易变：随客户端版本递增。`3.1.29` 的 `Chrome/148.0.7778.280` / `Electron/42.11.16`
/// 来自解包后的 `MiniMax Code.exe`（`strings` 读版本串）。
pub const MODELS_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) MiniMax/3.1.29 Chrome/148.0.7778.280 Electron/42.11.16 Safari/537.36";

/// code 域端点的 API UA（抓包：signin/membership/user/info 都用它）。
///
/// 注意是 `MiniMaxAgent ` 前缀（不是 `MiniMaxCode`），且**无** Electron 段。
pub const CODE_UA: &str = "MiniMaxAgent Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) MiniMax/3.1.29 Chrome/148.0.7778.280 Safari/537.36";

/// code 域的 origin / referer（同源检查；客户端两个都带）。
pub const CODE_ORIGIN: &str = "https://code.minimax.cn";
pub const CODE_REFERER: &str = "https://code.minimax.cn/";

/// desktop query 里的固定设备参数（抓包值，非强校验）。
const DESKTOP_UUID: &str = "fbff4064-1da5-475a-9066-b72aef8274e5";
const DESKTOP_DEVICE_ID: &str = "15693275";
const DESKTOP_SCREEN_W: &str = "2308";
const DESKTOP_SCREEN_H: &str = "1238";

/// 构建 HTTP 客户端（OAuth / 签到 / 余额等一次性请求）。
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

/// 构建模型目录用的 HTTP 客户端（UA 不同）。
pub fn models_client() -> Result<reqwest::Client, reqwest::Error> {
    crate::core::http::client(crate::core::http::Spec::ua(MODELS_UA).timeout(60))
}

/// 发 GET 并解 JSON。
///
/// 目录接口只带 `authorization: Bearer`，**不带** `x-api-key`、
/// `anthropic-version`、`x-mavis-*`（§4 抓包定论）。
pub async fn get_json<T: DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    token: &str,
) -> Result<T, HttpError> {
    let resp = client
        .get(url)
        .header("accept", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !(200..300).contains(&status.as_u16()) {
        // 目录接口无业务码信封，HTTP 非 200 即失败（§7.3）。
        return Err(HttpError::Status {
            status: status.as_u16(),
            body: truncate_chars(&text, 300),
        });
    }
    serde_json::from_str(&text)
        .map_err(|e| HttpError::Decode(format!("{e}; 原文: {}", truncate_chars(&text, 300))))
}

/// 拼完整 desktop query（与官方客户端抓包一致）。
///
/// `user_id` 由调用方给（[`fetch_user_id`] 的结果）；`unix` 为当前毫秒。
/// 其余参数（uuid/device_id/screen_* 等）为抓包固定值，非强校验。
/// `op_ticket=undefined` 照抄（客户端确实发这个字面量）。
pub fn code_query(user_id: &str) -> String {
    format!(
        "device_platform=web&biz_id=3&app_id=3001&version_code=22201&unix={unix}&timezone_offset=28800&is_desktop=1&desktop_version=3.1.29&sys_language=zh&lang=zh&uuid={DESKTOP_UUID}&device_id={DESKTOP_DEVICE_ID}&os_name=Windows&browser_name=Chrome&device_memory=4&cpu_core_num=6&browser_language=zh-CN&browser_platform=Win32&user_id={user_id}&op_ticket=undefined&screen_width={DESKTOP_SCREEN_W}&screen_height={DESKTOP_SCREEN_H}&client=desktop",
        unix = crate::core::clock::now_millis(),
    )
}

/// 取 `user_id`（`realUserID`），经 `user/info`。
///
/// credential 未持久化该字段，每次签到/余额时取一次（`user_id=0` 让服务端按
/// access token 认人；响应 `data.userInfo.realUserID` 即登录账号的 user_id）。
pub async fn fetch_user_id(
    client: &reqwest::Client,
    cred: &super::credential::Credential,
) -> Result<String, HttpError> {
    let url = format!("{CODE_HOST}{USER_INFO_PATH}?{}", code_query("0"));
    let resp = client
        .get(&url)
        .header("accept", "application/json")
        .header("origin", CODE_ORIGIN)
        .header("referer", CODE_REFERER)
        .header("user-agent", CODE_UA)
        .header("authorization", format!("Bearer {}", cred.access_token))
        .send()
        .await?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !(200..300).contains(&status.as_u16()) {
        return Err(HttpError::Status {
            status: status.as_u16(),
            body: truncate_chars(&text, 300),
        });
    }
    let parsed = serde_json::from_str::<UserInfoResp>(&text)
        .map_err(|e| HttpError::Decode(format!("{e}; 原文: {}", truncate_chars(&text, 300))))?;
    parsed
        .data
        .and_then(|d| d.user_info)
        .and_then(|u| u.real_user_id)
        .ok_or_else(|| HttpError::Decode("user/info 响应缺少 realUserID".into()))
}

/// `user/info` 响应（取 `realUserID`）。
#[derive(Debug, Deserialize)]
struct UserInfoResp {
    #[serde(default)]
    data: Option<UserInfoData>,
}

#[derive(Debug, Deserialize)]
struct UserInfoData {
    #[serde(rename = "userInfo", default)]
    user_info: Option<UserInfo>,
}

#[derive(Debug, Deserialize)]
struct UserInfo {
    #[serde(rename = "realUserID", default)]
    real_user_id: Option<String>,
}

/// 生成 PKCE `(code_verifier, code_challenge)`。
///
/// 32 字节随机 → base64url 无 padding（43 字符）作 verifier，
/// challenge = base64url(sha256(verifier))（同样 43 字符），见 §1 PKCE 行。
pub fn pkce_pair() -> (String, String) {
    use base64::Engine as _;

    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf).expect("获取随机数失败");
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let verifier = engine.encode(buf);
    let challenge = crate::core::text::s256_challenge(&verifier);
    (verifier, challenge)
}

/// 发 `application/x-www-form-urlencoded` POST 并解 JSON。
///
/// 成功返回原文字节（调用方按端点自行反序列化），失败按 OAuth 错误体解析。
/// 注意：OAuth 端点**不带** cookie、不带 `origin`（§1）。
pub async fn post_form(
    client: &reqwest::Client,
    url: &str,
    form: &[(&str, &str)],
) -> Result<String, HttpError> {
    let resp = client
        .post(url)
        .header("accept", "application/json")
        .form(form)
        .send()
        .await?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if (200..300).contains(&status.as_u16()) {
        return Ok(text);
    }
    // OAuth 标准错误体优先；解析不出就报 HTTP 状态。
    if let Ok(OAuthErrorBody {
        error: Some(error),
        error_description,
    }) = serde_json::from_str::<OAuthErrorBody>(&text)
    {
        return Err(HttpError::OAuth {
            error,
            description: error_description.unwrap_or_default(),
        });
    }
    Err(HttpError::Status {
        status: status.as_u16(),
        body: truncate_chars(&text, 300),
    })
}

/// 发 form POST 并反序列化成功响应。
pub async fn post_form_json<T: DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    form: &[(&str, &str)],
) -> Result<T, HttpError> {
    let text = post_form(client, url, form).await?;
    serde_json::from_str(&text)
        .map_err(|e| HttpError::Decode(format!("{e}; 原文: {}", truncate_chars(&text, 300))))
}

/// OAuth 错误响应体（两种键名变体都要兼容，见 §7.1），仅用于解出错误码。
#[derive(Debug, serde::Deserialize)]
struct OAuthErrorBody {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// verifier 与 challenge 都是 43 字符 base64url，且互不相同。
    #[test]
    fn pkce_形状正确() {
        let (v, c) = pkce_pair();
        assert_eq!(v.len(), 43);
        assert_eq!(c.len(), 43);
        assert_ne!(v, c);
        let ok = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        };
        assert!(ok(&v) && ok(&c));
        assert_ne!(v, pkce_pair().0);
    }

    /// challenge 必须等于 sha256(verifier) 的 base64url。
    #[test]
    fn pkce_challenge_是_verifier_的_hash() {
        use base64::Engine;
        use sha2::{Digest, Sha256};
        let (v, c) = pkce_pair();
        let expect =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes()));
        assert_eq!(c, expect);
    }

    #[test]
    fn 截断保持_utf8_边界() {
        assert_eq!(truncate_chars("abc", 10), "abc");
        let s = "汉字";
        assert!(s.len() == 6);
        assert_eq!(truncate_chars(s, 4), "汉…");
    }
}
