//! AStudio 的「签到」：无每日签到。
//!
//! 客户端只提供**兑换码**（`POST {AUTH_BASE}redeem-codes/redeem`，人工输入兑换码）
//! 与积分余额查询，**没有**领取每日福利 / 签到的接口（见 `provider-info/astudio.md`
//! §签到：无每日签到）。故 [`crate::core::provider::Provider::claim`] 恒报「未开启」，
//! 不做任何网络请求。

use crate::core::claim::{ClaimOutcome, SkipReason};
use crate::core::provider::ClaimReport;

/// 恒为「签到活动未开启」。上游无签到接口，无需请求。
pub fn claim() -> ClaimReport {
    ClaimReport {
        outcome: ClaimOutcome::skipped(SkipReason::NotEnabled, vec![]),
        credits_delta: None,
        balance: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 无签到时报告未开启() {
        let r = claim();
        assert!(r.skipped());
        assert_eq!(r.outcome.code_en(), "skipped");
        assert_eq!(r.outcome.skip_reason_en(), Some("check-in not enabled"));
    }
}
