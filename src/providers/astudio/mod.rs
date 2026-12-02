//! AStudio 供应商（讯飞 星辰 AStudio，id `astudio`）。
//!
//! 已实现：**微信扫码登录**（`auth`，终端二维码）、模型目录（`catalog`）、
//! 对话（`chat` + `stream`，OpenAI **Responses API**）、令牌刷新（`auth::refresh_model_bearer`）、
//! 余额（`balance`）、签到（`claim`，限时每日福利）。
//!
//! 协议实况见 `provider-info/astudio.md`。
//!
//! 部件：
//! * [`auth`]：扫码 → 轮询 → 换取模型 Bearer 令牌 → 落盘；含令牌刷新。
//! * [`qr`]：微信二维码 JPEG → 文本 → 终端方块图。
//! * [`credential`]：凭证结构与读写（`providers/astudio/credential.toml`）。
//! * [`api`]：HTTP 客户端、地址常量、身份头、信封解包。
//! * [`catalog`] / [`chat`] / [`stream`] / [`balance`] / [`claim`]：各功能。

pub mod api;
pub mod auth;
pub mod balance;
pub mod catalog;
pub mod chat;
pub mod claim;
pub mod credential;
pub mod qr;
pub mod stream;

use std::path::PathBuf;

use async_trait::async_trait;
use serde_json::Value;

use crate::core::events::EventStream;
use crate::core::provider::{ChatRequest, ClaimReport, ModelInfo, Provider, ProviderError};
use crate::core::text::truncate_chars;

use api::{ASTRON_CODE_API, MODELS_PATH, RESPONSES_PATH};
use credential::Credential;

/// 供应商 id，同时是模型名前缀与数据目录名。
pub const ID: &str = "astudio";

/// 账号网关 / 登录基址（反向代理到讯飞 SSO 与账号服务）。
pub(crate) const AUTH_BASE: &str = "https://agent.xfyun.cn/xingchen-studio/";

/// 微信扫码登录所用的 SSO 基址。
pub(crate) const SSO_BASE: &str = "https://sso.xfyun.cn/";

/// 客户端版本号（`studioVersion` 与 `clientVersion` 同值）。
///
/// 来源: 客户端 `package.json` `version = "3.7.1"`。上游若升级需同步，属易变项。
pub(crate) const STUDIO_VERSION: &str = "3.7.1";

pub struct AstudioProvider {
    root: PathBuf,
    client: reqwest::Client,
    /// 令牌续期串行化，避免并发刷新。
    refresh_lock: tokio::sync::Mutex<()>,
}

impl AstudioProvider {
    pub fn new(root: PathBuf) -> anyhow::Result<Self> {
        Ok(Self {
            root,
            client: api::client()?,
            refresh_lock: tokio::sync::Mutex::new(()),
        })
    }

    fn credential(&self) -> Result<Credential, ProviderError> {
        crate::core::credential::require(&self.root, ID)
    }

    /// 取可用凭证：模型 Bearer 快到期就先刷新并落盘。
    ///
    /// 模型 Bearer（HS256 JWT）有效期内一直可用；过期前用登录 Cookie 免费续期，
    /// 无需重新扫码。登录态本身（Cookie）若也失效，刷新会失败并提示重新登录。
    async fn valid_credential(&self) -> Result<Credential, ProviderError> {
        let cred = self.credential()?;
        if !cred.model_bearer_expired() {
            return Ok(cred);
        }
        let _guard = self.refresh_lock.lock().await;
        // 加锁后重读，可能已被别的任务刷新。
        let mut cred = self.credential()?;
        if !cred.model_bearer_expired() {
            return Ok(cred);
        }
        tracing::info!("[{ID}] 模型令牌即将到期，正在刷新");
        let (token, exp) = auth::refresh_model_bearer(&self.client, &cred)
            .await
            .map_err(|e| ProviderError::Unauthorized(e.to_string()))?;
        cred.model_bearer_token = token;
        cred.model_bearer_exp = Some(exp);
        cred.store(&self.root)
            .map_err(|e| ProviderError::Other(format!("保存刷新后的凭证失败: {e}")))?;
        Ok(cred)
    }

    /// 账号网关 Cookie（余额等 Cookie 鉴权接口用）。
    fn cookie(&self, cred: &Credential) -> String {
        auth::cookie_header(
            &cred.account_id,
            &cred.token,
            cred.sso_session_id.as_deref(),
        )
    }
}

#[async_trait]
impl Provider for AstudioProvider {
    fn id(&self) -> &'static str {
        ID
    }

    /// 拉取模型目录（`GET /api/v1/model-manager/models`，Bearer 鉴权）。
    async fn fetch_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let cred = self.valid_credential().await?;
        let url = format!("{ASTRON_CODE_API}{MODELS_PATH}");
        let rb = api::identity(self.client.get(&url).bearer_auth(&cred.model_bearer_token));
        let resp = rb.send().await?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let v: Value = serde_json::from_str(&text).map_err(|e| {
            ProviderError::Protocol(format!("模型目录返回非 JSON(HTTP {status}): {e}"))
        })?;

        if !status.is_success() {
            return Err(map_gateway_error(status.as_u16(), &v));
        }
        // 目录是 `{code:0,...}` 信封；`code` 非 0 视为失败（可能是登录异常）。
        if let Some(code) = v.get("code").and_then(Value::as_i64)
            && code != 0
        {
            return Err(ProviderError::Unauthorized(
                api::message_of(&v).unwrap_or_else(|| format!("code {code}")),
            ));
        }
        let models = catalog::parse_models(&v);
        tracing::debug!("[{ID}] 模型目录共 {} 个可用模型", models.len());
        Ok(models)
    }

    /// 模型令牌到期时间（毫秒时间戳）。
    fn credential_expire_at(&self) -> Option<i64> {
        Credential::load(&self.root)
            .ok()
            .flatten()
            .and_then(|c| c.model_bearer_exp)
            .map(|secs| secs * 1000)
    }

    /// 对话（上游恒回 Responses SSE，非流式由下游聚合）。
    async fn chat(&self, req: ChatRequest) -> Result<EventStream, ProviderError> {
        let cred = self.valid_credential().await?;
        let body = chat::build_body(&req);
        let url = format!("{ASTRON_CODE_API}{RESPONSES_PATH}");

        // 自己序列化并 `.body()`：避免 `.json()` 追加第二个 content-type 头。
        let payload = serde_json::to_vec(&body)
            .map_err(|e| ProviderError::Other(format!("序列化请求体失败: {e}")))?;
        let rb = api::identity(
            self.client
                .post(&url)
                .bearer_auth(&cred.model_bearer_token)
                .header("Content-Type", "application/json")
                .body(payload),
        );
        let resp = rb.send().await?;

        if !resp.status().is_success() {
            let (status, text) = crate::core::http::error_body(resp, 500).await;
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if v.is_null() {
                return Err(ProviderError::Protocol(format!(
                    "上游 HTTP {status}: {}",
                    truncate_chars(&text, 300)
                )));
            }
            return Err(map_gateway_error(status, &v));
        }

        // 认证/业务错误有时是 HTTP 200 + JSON 信封（非 SSE）。此时 content-type
        // 不是 event-stream，SSE 解码器解不出帧，必须在此拦下。
        if let Some(ct) = resp.headers().get(reqwest::header::CONTENT_TYPE)
            && !ct.to_str().unwrap_or("").contains("event-stream")
        {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            let v: Value = serde_json::from_str(&text)
                .map_err(|e| ProviderError::Protocol(format!("上游返回未知响应: {e}")))?;
            return Err(map_gateway_error(status, &v));
        }

        let mut parser = stream::FrameParser::new();
        Ok(crate::core::stream::drive(resp.bytes_stream(), move |ev| {
            parser.parse(ev)
        }))
    }

    /// 主动刷新模型 Bearer 令牌（登录 Cookie 仍在时免费续期）。
    async fn refresh(&self) -> Result<String, ProviderError> {
        let _guard = self.refresh_lock.lock().await;
        let cred = self.credential()?;
        let (token, exp) = auth::refresh_model_bearer(&self.client, &cred)
            .await
            .map_err(|e| ProviderError::Unauthorized(e.to_string()))?;
        let mut updated = cred;
        updated.model_bearer_token = token;
        updated.model_bearer_exp = Some(exp);
        updated
            .store(&self.root)
            .map_err(|e| ProviderError::Other(format!("保存刷新后的凭证失败: {e}")))?;
        Ok(format!(
            "模型令牌已刷新，到期时间 {}",
            crate::core::fmt_secs(exp)
        ))
    }

    /// 余额（`points/balance` 的 `totalBalance`）。
    async fn balance(&self) -> Result<Option<f64>, ProviderError> {
        let cred = self.credential()?;
        let cookie = self.cookie(&cred);
        let b = balance::fetch(&self.client, &cookie)
            .await
            .map_err(ProviderError::Protocol)?;
        Ok(Some(b.main()))
    }

    /// 签到 = 限时每日福利：拉待领取弹窗 → complete 确认（服务端入账）→ 回读余额。
    async fn claim(&self) -> Result<ClaimReport, ProviderError> {
        let cred = self.credential()?;
        let cookie = self.cookie(&cred);
        claim::claim(&self.client, &cookie)
            .await
            .map_err(ProviderError::Protocol)
    }
}

/// 网关错误（`{"error":{code,message,type}}` 或 `{code,flag,desc}` 信封）→ [`ProviderError`]。
fn map_gateway_error(status: u16, v: &Value) -> ProviderError {
    // 形态一：OpenAI 风格 `{"error":{...}}`。
    if let Some(err) = v.get("error") {
        let code = err
            .get("code")
            .map(|c| c.to_string().trim_matches('"').to_string())
            .filter(|s| !s.is_empty() && s != "null");
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| api::message_of(v))
            .unwrap_or_else(|| format!("HTTP {status}"));
        let ty = err.get("type").and_then(Value::as_str).unwrap_or("");
        let kind = match code.as_deref() {
            Some("invalid_prompt" | "invalid_request_error" | "model_not_found") => {
                ErrorClass::Invalid
            }
            Some("rate_limit_exceeded" | "insufficient_quota") => ErrorClass::Rate,
            Some("invalid_api_key" | "unauthorized") => ErrorClass::Auth,
            _ => match ty {
                "invalid_request_error" => ErrorClass::Invalid,
                "rate_limit_error" | "insufficient_quota" => ErrorClass::Rate,
                "authentication_error" => ErrorClass::Auth,
                _ => ErrorClass::plain(status),
            },
        };
        return kind.into_provider_error(format!("{}: {msg}", code.as_deref().unwrap_or(ty)));
    }

    // 形态二：`{flag:false,code:80000,desc:"登录异常"}` 登录异常信封。
    if let Some(code) = v.get("code").and_then(Value::as_i64)
        && code != 0
    {
        let msg = api::message_of(v).unwrap_or_else(|| format!("code {code}"));
        // 80000 是登录异常（凭证失效）。
        if code == 80000 {
            return ProviderError::Unauthorized(msg);
        }
        return ProviderError::Protocol(format!("{code}: {msg}"));
    }

    ProviderError::Protocol(format!(
        "上游 HTTP {status}: {}",
        truncate_chars(&v.to_string(), 300)
    ))
}

enum ErrorClass {
    Auth,
    Invalid,
    Rate,
    Status(u16),
}

impl ErrorClass {
    fn plain(status: u16) -> Self {
        ErrorClass::Status(status)
    }

    fn into_provider_error(self, msg: String) -> ProviderError {
        match self {
            ErrorClass::Auth => ProviderError::Unauthorized(msg),
            ErrorClass::Invalid => ProviderError::Protocol(format!("请求参数错误: {msg}")),
            ErrorClass::Rate => ProviderError::RateLimit(msg),
            ErrorClass::Status(s) => match s {
                401 | 403 => ProviderError::Unauthorized(msg),
                429 => ProviderError::RateLimit(msg),
                404 => ProviderError::Protocol(format!("模型不可用: {msg}")),
                _ => ProviderError::Protocol(format!("上游 HTTP {s}: {msg}")),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 网关错误_openai风格() {
        let v: Value =
            serde_json::from_str(r#"{"error":{"code":"invalid_prompt","message":"invalid request","type":"invalid_request_error"}}"#)
                .unwrap();
        let e = map_gateway_error(400, &v);
        assert!(
            matches!(&e, ProviderError::Protocol(m) if m.contains("请求参数错误")),
            "{e:?}"
        );
    }

    #[test]
    fn 网关错误_登录异常信封() {
        let v: Value =
            serde_json::from_str(r#"{"code":80000,"flag":false,"desc":"登录异常，请重新登录"}"#)
                .unwrap();
        let e = map_gateway_error(200, &v);
        assert!(
            matches!(&e, ProviderError::Unauthorized(m) if m.contains("登录异常")),
            "{e:?}"
        );
    }

    #[test]
    fn 网关错误_模型不存在() {
        let v: Value = serde_json::from_str(
            r#"{"error":{"code":"model_not_found","message":"glm-4.6 not supported"}}"#,
        )
        .unwrap();
        let e = map_gateway_error(404, &v);
        assert!(
            matches!(&e, ProviderError::Protocol(m) if m.contains("请求参数错误")),
            "{e:?}"
        );
    }

    #[test]
    fn 网关错误_限流() {
        let v: Value = serde_json::from_str(
            r#"{"error":{"code":"rate_limit_exceeded","message":"slow down"}}"#,
        )
        .unwrap();
        let e = map_gateway_error(429, &v);
        assert!(matches!(&e, ProviderError::RateLimit(_)), "{e:?}");
    }
}
