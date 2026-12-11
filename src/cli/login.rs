//! `ofm-server login <供应商id>`：浏览器 OAuth + 本地回调，保存凭证。
//!
//! 流程见 `provider-info/<id>.md` §1。各家登录差异太大（回调 / 设备码 / 短信），
//! 无法泛化，故这里只做**按供应商分发**；与供应商无关的部件
//! （本地回调服务、打开浏览器、查询串解析）在 [`crate::login_util`]。
//!
//! * trae：PKCE S256 + `ExchangeToken`（`trae::auth`）
//! * codearts：PKCE(SHA-256) + DPoP(ES256)，门户授权 + STS 换 AKSK
//! * minimax：OAuth 2.0 设备码 + PKCE，**无本地回调**，打印 `user_code`
//!   后轮询令牌（需要用户在浏览器扫码 + 短信验证）
//! * workbuddy：浏览器授权 + **无本地回调**，轮询上游换令牌

use crate::providers::{codearts, minimax, trae, workbuddy};

/// 浏览器 OAuth 登录。
pub async fn run(root: std::path::PathBuf, provider_id: &str) -> anyhow::Result<()> {
    match provider_id {
        trae::ID => trae::auth::login(root).await,
        codearts::ID => codearts::auth::run(root).await,
        minimax::ID => minimax::auth::run(root).await,
        workbuddy::ID => workbuddy::auth::run(root).await,
        other => anyhow::bail!(
            "未知供应商 `{other}`，可用: {}, {}, {}, {}",
            trae::ID,
            codearts::ID,
            minimax::ID,
            workbuddy::ID
        ),
    }
}
