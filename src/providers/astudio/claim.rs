//! AStudio「签到」= **限时每日福利**（客户端 `DAILY_REWARD_DIALOG`）。
//!
//! 与多数供应商不同，AStudio 没有「领取」接口，每日积分是**服务端登录即发放**的：
//! `GET client-popups/pending` 会下发一条 `componentType==DAILY_REWARD_DIALOG`、
//! `popupCode==DAILY_LOGIN_REWARD_V1` 的弹窗（`instanceKey` 为当天日期，如 `20261202`），
//! 前端点「领取」只是调用 `POST client-popups/complete {popupId, instanceKey}`
//! 做**确认**——确认的瞬间服务端才真正把当天积分入账（实测余额 482→582）。
//! 同一 `instanceKey` 重复 complete 幂等（不再加钱），次日换新 `instanceKey`。
//!
//! 因此 `claim` 流程：
//! 1. `GET client-popups/pending`，找 `DAILY_REWARD_DIALOG` 条目；
//! 2. 无 → 今日已领/已确认（`AlreadyClaimed`）；
//! 3. `POST client-popups/complete {popupId, instanceKey}` → 成功（附本计划每日积分数）；
//! 4. `GET points/balance` 回读余额，供 `claim.log` 对账。
//!
//! 见 `provider-info/astudio.md` §签到。

use reqwest::Client;
use serde_json::{Value, json};

use crate::core::claim::{ClaimDetail, ClaimOutcome, SkipReason};
use crate::core::provider::ClaimReport;

use super::api;

/// 相关接口路径（相对 [`super::AUTH_BASE`]）。
const PENDING_PATH: &str = "client-popups/pending";
const COMPLETE_PATH: &str = "client-popups/complete";
const BALANCE_PATH: &str = "points/balance";
const PLAN_CONFIG_PATH: &str = "membership/plan-config";

/// 每日福利弹窗的组件类型。
const DAILY_COMPONENT: &str = "DAILY_REWARD_DIALOG";

/// 待领取的每日福利弹窗。
#[derive(Debug, Clone, PartialEq)]
pub struct DailyPopup {
    pub popup_id: i64,
    pub instance_key: String,
}

/// 从 `client-popups/pending` 的 `data` 数组里找每日福利弹窗。
///
/// 入参是**已解包**的 `data`（即 popup 数组）。找不到返回 `None`。
/// 多个时取 `componentType==DAILY_REWARD_DIALOG` 的第一个。
pub fn find_daily(data: &Value) -> Option<DailyPopup> {
    let arr = data.as_array()?;
    arr.iter().find_map(|item| {
        if item.get("componentType").and_then(Value::as_str) != Some(DAILY_COMPONENT) {
            return None;
        }
        let popup_id = item.get("popupId").and_then(Value::as_i64)?;
        let instance_key = item.get("instanceKey").and_then(Value::as_str)?.to_string();
        Some(DailyPopup {
            popup_id,
            instance_key,
        })
    })
}

/// 从 `membership/plan-config` 的 `data` 里取当前计划的每日积分数。
///
/// `plan-config` 形如 `{dailyLoginEnabled, plans:[{planCode, planName, dailyLoginPoints}]}`；
/// `plan_code` 来自 `membership/me` 的 `planCode`。找不到返回 `None`，不影响签到。
pub fn daily_points_for_plan(config: &Value, plan_code: &str) -> Option<f64> {
    let plans = config.get("plans")?.as_array()?;
    plans.iter().find_map(|p| {
        if p.get("planCode").and_then(Value::as_str) == Some(plan_code) {
            p.get("dailyLoginPoints").and_then(Value::as_f64)
        } else {
            None
        }
    })
}

/// 读取当前计划的 `planCode`（`membership/me` 的 `data.planCode`）。
fn plan_code(session: &Value) -> Option<String> {
    session
        .get("planCode")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// 执行签到。
pub async fn claim(client: &Client, cookie: &str) -> Result<ClaimReport, String> {
    // 1) 拉待领取弹窗。
    let pending = api::account_get(client, PENDING_PATH, cookie).await?;
    let Some(popup) = find_daily(&pending) else {
        // 没有每日福利弹窗 → 今日已领/已确认。
        return Ok(ClaimReport {
            outcome: ClaimOutcome::skipped(SkipReason::AlreadyClaimed, vec![]),
            credits_delta: None,
            balance: None,
        });
    };

    // 2) 确认领取。服务端在 complete 时才把积分入账。
    let body = json!({ "popupId": popup.popup_id, "instanceKey": popup.instance_key });
    api::account_post(client, COMPLETE_PATH, cookie, &body).await?;

    // 3) 回读余额 + 计划每日积分，组装明细。
    let balance = api::account_get(client, BALANCE_PATH, cookie)
        .await
        .ok()
        .and_then(|d| d.get("totalBalance").and_then(Value::as_f64));

    // 一次 membership/me 拿计划码与名称，再按需查 plan-config 取每日积分。
    let me = api::account_get(client, "membership/me", cookie).await.ok();
    let plan_name = me
        .as_ref()
        .and_then(|m| m.get("planName"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let daily_points = match me.as_ref().and_then(plan_code) {
        Some(code) => api::account_get(client, PLAN_CONFIG_PATH, cookie)
            .await
            .ok()
            .and_then(|cfg| daily_points_for_plan(&cfg, &code)),
        None => None,
    };

    let mut details = vec![];
    if let Some(pts) = daily_points {
        details.push(ClaimDetail::Points(pts));
    }
    if let Some(label) = plan_name {
        details.push(ClaimDetail::Label {
            en: label.clone(),
            zh: label,
        });
    }

    Ok(ClaimReport {
        outcome: ClaimOutcome::success(details),
        credits_delta: daily_points,
        balance,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 找到每日福利弹窗() {
        let data: Value = serde_json::from_str(
            r#"[{"popupId":2,"popupCode":"DAILY_LOGIN_REWARD_V1","popupType":"BANNER",
                 "componentType":"DAILY_REWARD_DIALOG","instanceKey":"20261202",
                 "payload":{"points":"100"}}]"#,
        )
        .unwrap();
        let p = find_daily(&data).unwrap();
        assert_eq!(p.popup_id, 2);
        assert_eq!(p.instance_key, "20261202");
    }

    #[test]
    fn 无每日福利弹窗() {
        let data: Value = serde_json::from_str(r#"[]"#).unwrap();
        assert!(find_daily(&data).is_none());
        // 只有其它类型弹窗也不算。
        let data: Value = serde_json::from_str(
            r#"[{"popupId":1,"componentType":"NEW_USER_DIALOG","instanceKey":"x"}]"#,
        )
        .unwrap();
        assert!(find_daily(&data).is_none());
    }

    #[test]
    fn 按计划取每日积分() {
        let cfg: Value = serde_json::from_str(
            r#"{"dailyLoginEnabled":true,"plans":[
                {"planCode":"TRIAL","planName":"体验版","dailyLoginPoints":100},
                {"planCode":"PRO","planName":"高级版","dailyLoginPoints":400}]}"#,
        )
        .unwrap();
        assert_eq!(daily_points_for_plan(&cfg, "TRIAL"), Some(100.0));
        assert_eq!(daily_points_for_plan(&cfg, "PRO"), Some(400.0));
        assert_eq!(daily_points_for_plan(&cfg, "BASIC"), None);
        assert_eq!(daily_points_for_plan(&json!({}), "TRIAL"), None);
    }
}
