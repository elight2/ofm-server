//! 余额：`GET {AUTH_BASE}points/balance`（Cookie 鉴权）。
//!
//! 响应：`{"flag":true,"code":0,"desc":"成功","data":{
//!   "totalAmount":1800,"totalBalance":493,
//!   "memberTotal":0,...,"activityTotal":1800,"activityBalance":493,
//!   "sparkTotalAmount":0,...,"activityNextExpireTime":"2026-12-14T00:44:29"}}`
//!
//! 对外展示的主数字取 `totalBalance`（当前总剩余额度）。`*Total` 是累计发放、
//! `*Balance` 是剩余；`member`/`buy`/`activity`/`spark` 是分账户明细。
//! （见 `provider-info/astudio.md` §余额获取）

use serde::Deserialize;
use serde_json::Value;

use super::api;

/// 余额路径（相对 [`super::AUTH_BASE`]）。
pub const PATH: &str = "points/balance";

/// 余额响应 `data`。
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Balance {
    /// 当前总剩余额度（对外主数字）。
    #[serde(default)]
    pub total_balance: f64,
    /// 累计总发放额度。
    #[serde(default)]
    #[allow(dead_code)]
    pub total_amount: f64,
}

impl Balance {
    /// 对外展示的主数字。
    pub fn main(&self) -> f64 {
        self.total_balance
    }
}

/// 从 `points/balance` 的**已解包** `data` 解析余额。
pub fn parse(data: &Value) -> Result<Balance, String> {
    serde_json::from_value(data.clone()).map_err(|e| format!("解析余额失败: {e}"))
}

/// 拉取余额（带登录 Cookie）。
pub async fn fetch(client: &reqwest::Client, cookie: &str) -> Result<Balance, String> {
    let url = format!("{}{PATH}", super::AUTH_BASE);
    let rb = api::identity(client.get(&url).header("Cookie", cookie));
    let resp = rb.send().await.map_err(|e| format!("请求余额失败: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let v: Value =
        serde_json::from_str(&text).map_err(|e| format!("余额响应非 JSON(HTTP {status}): {e}"))?;
    if !status.is_success() {
        return Err(api::message_of(&v).unwrap_or_else(|| format!("HTTP {status}")));
    }
    let data = api::unwrap_envelope(&v)?;
    parse(&data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析真实响应() {
        let data: Value = serde_json::from_str(
            r#"{"totalAmount":1800,"totalBalance":493,"memberTotal":0,"memberBalance":0,
                "activityTotal":1800,"activityBalance":493,"sparkTotalAmount":0,"sparkTotalBalance":0}"#,
        )
        .unwrap();
        let b = parse(&data).unwrap();
        assert_eq!(b.main(), 493.0);
        assert_eq!(b.total_amount, 1800.0);
    }

    #[test]
    fn 空对象取零() {
        assert_eq!(Balance::default().main(), 0.0);
    }
}
