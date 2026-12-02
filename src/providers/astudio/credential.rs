//! AStudio 凭证。
//!
//! 文件：`providers/astudio/credential.toml`（0600，原子写入，由
//! [`crate::core::credential`] 负责）。字段对齐客户端 `astron-session.json` 的公开部分：
//!
//! ```toml
//! account_id = "1000000001"
//! uid = "user-uid"
//! token = "登录态 token（SSO 会话）"
//! sso_session_id = "SSO 会话 id"      # 可选
//! model_bearer_token = "eyJ...HS256"  # 模型 API 用的 Bearer（JWT）
//! model_bearer_exp = 1735689600       # model_bearer_token 的 exp（秒）
//! nickname = "昵称"                   # 可选
//! mobile = "138****"                  # 可选
//! login_method = "wechat"
//! logged_in_at = 1700000000000        # 毫秒时间戳
//! ```
//!
//! 模型 Bearer 是 HS256 JWT，`exp` 内嵌其中；对话/模型接口用它作 `Authorization`。

use std::path::Path;

use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::core::credential;

pub const PROVIDER: &str = "astudio";

/// 凭证。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Credential {
    /// 账号 id（`account_id`）。
    pub account_id: String,
    /// 账号 uid。
    pub uid: String,
    /// 登录态 token（SSO 会话）。账号网关的 `Cookie` 里用到。
    pub token: String,
    /// SSO 会话 id（部分登录方式提供）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sso_session_id: Option<String>,
    /// 模型 Bearer 令牌（HS256 JWT），对话/模型接口用。
    pub model_bearer_token: String,
    /// 模型 Bearer 的到期时间（Unix 秒），由 JWT `exp` 解析得到。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_bearer_exp: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mobile: Option<String>,
    /// 登录方式（目前仅 `wechat`）。
    pub login_method: String,
    /// 登录时间（毫秒时间戳）。
    pub logged_in_at: i64,
}

impl Credential {
    pub fn load(root: &Path) -> Result<Option<Self>, credential::CredentialError> {
        credential::load(root, PROVIDER)
    }

    pub fn store(&self, root: &Path) -> Result<(), credential::CredentialError> {
        credential::store(root, PROVIDER, self)
    }

    /// 模型 Bearer 是否已到期或即将到期（留 [`EXPIRY_MARGIN_SECS`] 余量）。
    ///
    /// `model_bearer_exp` 缺失时视为未过期（无从判断，交给上游 401 再刷新）。
    pub fn model_bearer_expired(&self) -> bool {
        match self.model_bearer_exp {
            Some(exp) => now_secs() + EXPIRY_MARGIN_SECS >= exp,
            None => false,
        }
    }
}

/// 判定「即将到期」的提前量（秒）。
const EXPIRY_MARGIN_SECS: i64 = 60;

/// 当前 Unix 秒时间戳。
pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 当前 Unix 毫秒时间戳。
pub(crate) fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 校验并解析模型 Bearer（HS256 JWT）的 `exp`（Unix 秒）。
///
/// 与客户端 `isAstronModelBearerJwt` 一致：3 段 base64url、`header.alg == "HS256"`、
/// payload 含字符串 `uid`、整数 `exp`。校验不过返回 `None`（视为非法令牌）。
pub(crate) fn model_bearer_exp(token: &str) -> Option<i64> {
    let token = token.trim();
    let mut segs = token.split('.');
    let (h, p, s) = (segs.next()?, segs.next()?, segs.next()?);
    if segs.next().is_some() || h.is_empty() || p.is_empty() || s.is_empty() {
        return None;
    }
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let header: serde_json::Value = serde_json::from_slice(&engine.decode(h).ok()?).ok()?;
    if header.get("alg").and_then(|v| v.as_str()) != Some("HS256") {
        return None;
    }
    let payload: serde_json::Value = serde_json::from_slice(&engine.decode(p).ok()?).ok()?;
    if !payload
        .get("uid")
        .and_then(|v| v.as_str())
        .is_some_and(|u| !u.trim().is_empty())
    {
        return None;
    }
    payload.get("exp").and_then(|v| v.as_i64())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(header: &str, payload: &str) -> String {
        let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let h = engine.encode(header);
        let p = engine.encode(payload);
        format!("{h}.{p}.c2ln")
    }

    #[test]
    fn 解析合法令牌的_exp() {
        let t = jwt(
            r#"{"alg":"HS256","typ":"JWT"}"#,
            r#"{"uid":"abc","iat":100,"exp":200}"#,
        );
        assert_eq!(model_bearer_exp(&t), Some(200));
    }

    #[test]
    fn 非_hs256_或字段缺失一律非法() {
        assert_eq!(
            model_bearer_exp(&jwt(r#"{"alg":"RS256"}"#, r#"{"uid":"a","exp":1}"#)),
            None
        );
        // 缺 uid。
        assert_eq!(
            model_bearer_exp(&jwt(r#"{"alg":"HS256"}"#, r#"{"exp":1}"#)),
            None
        );
        // 段数不对。
        assert_eq!(model_bearer_exp("a.b"), None);
        assert_eq!(model_bearer_exp(""), None);
    }
}
