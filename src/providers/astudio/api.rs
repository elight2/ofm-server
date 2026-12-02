//! AStudio HTTP 客户端、常量与共享辅助。
//!
//! 上游分两个域：
//!
//! * **账号网关** `https://agent.xfyun.cn/xingchen-studio/`（[`super::AUTH_BASE`]）：
//!   登录态、积分/余额，用 `Cookie` 鉴权，回 `{flag,code,desc,data}` 信封。
//! * **模型网关** `https://astronstudio-api-volces-prod.xf-yun.com`（[`ASTRON_CODE_API`]）：
//!   `/model-gateway/v1/responses` 对话（`Authorization: Bearer`）、
//!   `/api/v1/model-manager/models` 模型目录。对话/目录是 **OpenAI Responses API**
//!   语义（见 `provider-info/astudio.md` §模型列表 / §对话），错误是
//!   `{"error":{...}}` 或 `{code,flag,desc}` 信封。
//!
//! 所有请求都带客户端身份头（[`identity_headers`]）：`clientType` / `studioVersion` /
//! `clientVersion`。实测这些头**不是必需**，但官方客户端一律携带，照抄最稳。

use reqwest::{Client, RequestBuilder};
use serde_json::Value;

use super::AUTH_BASE;
use super::STUDIO_VERSION;

/// 模型网关基址（对话 + 模型目录）。
///
/// 来源: 客户端 `resolveAstronRuntimeProfile` 的 `astronCodeApiUrl`（prod）。
/// 属易变项：客户端切环境时域名会变（pre 为 `...-pre.xf-yun.com`）。
pub(crate) const ASTRON_CODE_API: &str = "https://astronstudio-api-volces-prod.xf-yun.com";

/// 对话接口路径（OpenAI Responses API）。
pub(crate) const RESPONSES_PATH: &str = "/model-gateway/v1/responses";

/// 模型目录路径。
pub(crate) const MODELS_PATH: &str = "/api/v1/model-manager/models";

/// 对话客户端。
///
/// 推理模型首帧可能几十秒才到，故不设整请求超时；用 `connect_timeout` +
/// `read_timeout`（两次数据到达的最大间隔）避免挂死。
pub(crate) fn client() -> Result<Client, reqwest::Error> {
    crate::core::http::client(
        crate::core::http::Spec::default()
            .connect_timeout(20)
            .read_timeout(600),
    )
}

/// 客户端身份头（`clientType` / `studioVersion` / `clientVersion` + `Accept`）。
///
/// `clientType` 按平台区分（win32 `21`、darwin `22`），见客户端
/// `resolveAstronStudioClientType`。
pub(crate) fn identity_headers() -> Vec<(&'static str, &'static str)> {
    let client_type = if cfg!(target_os = "macos") {
        "22"
    } else {
        "21"
    };
    vec![
        ("clientType", client_type),
        ("studioVersion", STUDIO_VERSION),
        ("clientVersion", STUDIO_VERSION),
        ("Accept", "application/json"),
    ]
}

/// 给请求加客户端身份头。
pub(crate) fn identity(rb: RequestBuilder) -> RequestBuilder {
    identity_headers()
        .into_iter()
        .fold(rb, |rb, (k, v)| rb.header(k, v))
}

/// 按客户端 `unwrapEnvelope` 语义解包：`code` 非 0 判失败，否则取 `data`
/// （无 `data` 时返回整个信封）。
///
/// 成功判据只看 `code == 0`，**不校验 `flag`**（与客户端 `unwrapEnvelope` 一致；
/// `flag` 另由调用方按需判断）。返回 `Err` 时携带可读错误文案。
pub(crate) fn unwrap_envelope(v: &Value) -> Result<Value, String> {
    if let Some(code) = v.get("code") {
        let ok = code.as_i64() == Some(0) || code.as_str() == Some("0");
        if !ok {
            return Err(message_of(v).unwrap_or_else(|| format!("code {code}")));
        }
    }
    Ok(v.get("data").cloned().unwrap_or_else(|| v.clone()))
}

/// 取信封里的人话错误（`message`/`msg`/`error`/`desc`）。
pub(crate) fn message_of(v: &Value) -> Option<String> {
    for key in ["message", "msg", "error", "desc"] {
        if let Some(s) = v.get(key).and_then(Value::as_str)
            && !s.trim().is_empty()
        {
            return Some(s.trim().to_string());
        }
    }
    None
}

/// 账号网关 `GET`（带 Cookie，返回**已解包**的 `data`）。
///
/// `path` 相对 [`super::AUTH_BASE`]（如 `"points/balance"`）。失败时返回可读文案。
pub(crate) async fn account_get(
    client: &Client,
    path: &str,
    cookie: &str,
) -> Result<Value, String> {
    let url = format!("{AUTH_BASE}{path}");
    let rb = identity(client.get(&url).header("Cookie", cookie));
    let resp = rb.send().await.map_err(|e| format!("请求失败: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let v: Value =
        serde_json::from_str(&text).map_err(|e| format!("响应非 JSON(HTTP {status}): {e}"))?;
    if !status.is_success() {
        return Err(message_of(&v).unwrap_or_else(|| format!("HTTP {status}")));
    }
    unwrap_envelope(&v)
}

/// 账号网关 `POST`（带 Cookie + JSON body，返回**已解包**的 `data`）。
pub(crate) async fn account_post(
    client: &Client,
    path: &str,
    cookie: &str,
    body: &Value,
) -> Result<Value, String> {
    let url = format!("{AUTH_BASE}{path}");
    let payload = serde_json::to_vec(body).map_err(|e| format!("序列化 body 失败: {e}"))?;
    let rb = identity(
        client
            .post(&url)
            .header("Cookie", cookie)
            .header("Content-Type", "application/json")
            .body(payload),
    );
    let resp = rb.send().await.map_err(|e| format!("请求失败: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let v: Value =
        serde_json::from_str(&text).map_err(|e| format!("响应非 JSON(HTTP {status}): {e}"))?;
    if !status.is_success() {
        return Err(message_of(&v).unwrap_or_else(|| format!("HTTP {status}")));
    }
    unwrap_envelope(&v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解包_code_0_取_data() {
        let v: Value =
            serde_json::from_str(r#"{"code":0,"flag":true,"data":{"banned":false}}"#).unwrap();
        assert_eq!(unwrap_envelope(&v).unwrap()["banned"], Value::Bool(false));
        let v: Value = serde_json::from_str(r#"{"code":"0","data":"x"}"#).unwrap();
        assert_eq!(unwrap_envelope(&v).unwrap(), Value::String("x".into()));
    }

    #[test]
    fn 解包_非零_code_报错() {
        let v: Value = serde_json::from_str(r#"{"code":80000,"desc":"登录异常"}"#).unwrap();
        assert_eq!(unwrap_envelope(&v).unwrap_err(), "登录异常");
    }

    #[test]
    fn 无_code_原样返回() {
        let v: Value = serde_json::from_str(r#"{"models":[]}"#).unwrap();
        assert_eq!(unwrap_envelope(&v).unwrap(), v);
    }
}
