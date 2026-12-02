//! AStudio 供应商（讯飞 星辰 AStudio，id `astudio`）。
//!
//! 目前实现：**微信扫码登录**（`auth`），二维码直接在终端用半块字符渲染，
//! 无需浏览器、无需 Geetest 滑块。协议见 `provider-info/astudio.md` §登录。
//!
//! 相关部件：
//! * [`auth`]：扫码 → 轮询 → 换取模型 Bearer 令牌 → 落盘。
//! * [`qr`]：把微信下发的二维码 JPEG 解码出内容，再用 `qrcode` 库重新渲染成终端文本。
//! * [`credential`]：凭证结构与读写（`providers/astudio/credential.toml`）。
//!
//! 说明：模型目录 / 对话 / 刷新 / 签到等尚未接入，故本供应商暂未注册进
//! [`crate::providers::build_registry`]，`login` 由 [`crate::cli::login`] 按 id 分发。

pub mod auth;
pub mod credential;
pub mod qr;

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
