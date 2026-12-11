//! 签到结果模型。
//!
//! # 为什么区分「英文记录」与「控制台输出」
//!
//! `providers/<id>/claim.log` 是**机器可读**的记录：其中的 `code` / `reason` /
//! `detail` 一律使用英文，便于 grep、脚本统计与跨语言工具处理。
//!
//! 记录里 `code` 与 `reason` 是**分开的两个字段**（`success` / `skipped` +
//! `already claimed`），不拼成一个 `"skipped: already claimed"` 串：拼接后想判断
//! 「这次是不是成功」只能靠字符串匹配，改文案就会悄悄破坏判断。
//!
//! 控制台输出极简：`签到: 已签到, 跳过` 或 `签到: 积分+xxx`，只关心「领没领到、
//! 加了多少积分」，其余细节（第几天、连续天数、周期进度等）不入控制台，
//! 只进英文记录。

/// 签到结果码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimCode {
    /// 成功领取到额度。
    Success,
    /// 本次没领到（不是错误）。
    Skipped(SkipReason),
    /// 签到失败。
    Failed,
}

/// 跳过的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// 今日已领取。
    AlreadyClaimed,
    /// 签到活动未开启。
    NotEnabled,
    /// 今日不在可领取窗口。
    NotClaimable,
    /// 今日没有可领取的福利。
    NoBenefit,
}

impl SkipReason {
    /// 英文原因（写入 `claim.log` 的 `reason` 字段）。
    pub fn en(&self) -> &'static str {
        match self {
            SkipReason::AlreadyClaimed => "already claimed",
            SkipReason::NotEnabled => "check-in not enabled",
            SkipReason::NotClaimable => "not claimable today",
            SkipReason::NoBenefit => "no benefit available",
        }
    }

    /// 中文跳过原因（控制台展示用）。
    pub fn zh(&self) -> &'static str {
        match self {
            SkipReason::AlreadyClaimed => "已签到",
            SkipReason::NotEnabled => "签到活动未开启",
            SkipReason::NotClaimable => "今日不可签到",
            SkipReason::NoBenefit => "今日无可领取福利",
        }
    }
}

impl ClaimCode {
    /// 英文结果码（写入 `claim.log` 的 `code` 字段）。
    ///
    /// 只取「成功 / 跳过 / 失败」三态，跳过原因另由 [`SkipReason::en`] 记录。
    pub fn en(&self) -> &'static str {
        match self {
            ClaimCode::Success => "success",
            ClaimCode::Skipped(_) => "skipped",
            ClaimCode::Failed => "failed",
        }
    }

    /// 跳过原因（`claim.log` 的 `reason` 字段）；非跳过时为 `None`。
    pub fn skip_reason_en(&self) -> Option<&'static str> {
        match self {
            ClaimCode::Skipped(r) => Some(r.en()),
            _ => None,
        }
    }

    /// 控制台展示用：跳过的中文原因；非跳过时为 `None`。
    pub fn skip_zh(&self) -> &'static str {
        match self {
            ClaimCode::Skipped(r) => r.zh(),
            ClaimCode::Success => "成功",
            ClaimCode::Failed => "失败",
        }
    }

    /// 是否为「跳过」。
    pub fn is_skipped(&self) -> bool {
        matches!(self, ClaimCode::Skipped(_))
    }
}

/// 签到明细（结构化，避免每个供应商各写一套文案）。
#[derive(Debug, Clone, PartialEq)]
pub enum ClaimDetail {
    /// 名称 / 标题。英文与中文各一份（上游原文可能是中文）。
    Label { en: String, zh: String },
    /// 积分数量。
    Points(f64),
    /// 第几天。
    Day(i64),
    /// 连续签到天数。
    Streak(i64),
    /// 本周期已领 / 总天数。
    Cycle { claimed: i64, total: i64 },
    /// 额度（trae 的 credits）。
    Credits(f64),
    /// 余额变化。
    Delta(f64),
    /// 已到账待用的积分数。
    PendingPoints(f64),
    /// 待领条目（英文名 + 中文名 + 数量）。
    PendingItem { en: String, zh: String, count: i64 },
}

impl ClaimDetail {
    /// 英文明细。
    pub fn en(&self) -> String {
        match self {
            ClaimDetail::Label { en, .. } => en.clone(),
            ClaimDetail::Points(v) => format!("{} points", super::fmt_num(*v)),
            ClaimDetail::Day(v) => format!("day {v}"),
            ClaimDetail::Streak(v) => format!("streak {v} days"),
            ClaimDetail::Cycle { claimed, total } => format!("cycle {claimed}/{total}"),
            ClaimDetail::Credits(v) => format!("{} credits", super::fmt_num(*v)),
            ClaimDetail::Delta(v) => format!("balance change {v:+.2}"),
            ClaimDetail::PendingPoints(v) => format!("{} points pending", super::fmt_num(*v)),
            ClaimDetail::PendingItem { en, count, .. } => format!("{en} pending {count}"),
        }
    }
}

/// 签到结果：结果码 + 明细。
#[derive(Debug, Clone)]
pub struct ClaimOutcome {
    pub code: ClaimCode,
    pub details: Vec<ClaimDetail>,
}

impl Default for ClaimOutcome {
    fn default() -> Self {
        Self::failed()
    }
}

impl ClaimOutcome {
    /// 成功。
    pub fn success(details: Vec<ClaimDetail>) -> Self {
        Self {
            code: ClaimCode::Success,
            details,
        }
    }

    /// 跳过。
    pub fn skipped(reason: SkipReason, details: Vec<ClaimDetail>) -> Self {
        Self {
            code: ClaimCode::Skipped(reason),
            details,
        }
    }

    /// 失败。
    pub fn failed() -> Self {
        Self {
            code: ClaimCode::Failed,
            details: Vec::new(),
        }
    }

    /// 写入 `claim.log` 的 `code` 字段（`success` / `skipped` / `failed`）。
    pub fn code_en(&self) -> &'static str {
        self.code.en()
    }

    /// 写入 `claim.log` 的 `reason` 字段；非跳过时为 `None`。
    pub fn skip_reason_en(&self) -> Option<&'static str> {
        self.code.skip_reason_en()
    }

    /// 控制台展示用：跳过的中文原因。
    pub fn skip_zh(&self) -> &'static str {
        self.code.skip_zh()
    }

    /// 写入 `claim.log` 的 `detail` 字段（明细，逗号分隔；无明细时为 `None`）。
    pub fn detail_en(&self) -> Option<String> {
        if self.details.is_empty() {
            return None;
        }
        Some(
            self.details
                .iter()
                .map(|d| d.en())
                .collect::<Vec<_>>()
                .join(", "),
        )
    }
}

/// 签到失败原因（英文，写 `claim.log`）。
///
/// 错误详情（多为中文）只进控制台日志，文件里只留英文原因，便于 grep。
/// 但上游业务码（`code=9074` 这类）是排查关键且全 ASCII，另由
/// [`failure_code`] 单独提取。
pub fn failure_reason(e: &crate::core::provider::ProviderError) -> &'static str {
    use crate::core::provider::ProviderError;
    match e {
        ProviderError::NotLoggedIn(_) => "not logged in",
        ProviderError::Unauthorized(_) => "credential invalid or expired",
        ProviderError::RateLimit(_) => "upstream rate limited",
        ProviderError::Transport(_) => "network request failed",
        ProviderError::Protocol(_) => "unexpected upstream response",
        ProviderError::Unsupported(_) => "not supported by provider",
        ProviderError::Other(_) => "internal error",
    }
}

/// 从错误消息里抽出上游业务码（`code=9074` → `9074`）。
///
/// 只收纯数字，避免把中文 message 写进日志文件。
pub fn failure_code(e: &crate::core::provider::ProviderError) -> Option<String> {
    use crate::core::provider::ProviderError;
    let msg = match e {
        ProviderError::Protocol(m) | ProviderError::Other(m) => m,
        _ => return None,
    };
    let rest = msg.split_once("code=")?.1;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 英文记录分字段不含中文() {
        let o = ClaimOutcome::success(vec![
            ClaimDetail::Day(3),
            ClaimDetail::Points(1000.0),
            ClaimDetail::Streak(3),
            ClaimDetail::Cycle {
                claimed: 3,
                total: 7,
            },
        ]);
        // 码就是裸 `success`，明细在另一个字段（不拼串）。
        assert_eq!(o.code_en(), "success");
        assert_eq!(o.skip_reason_en(), None);
        let detail = o.detail_en().unwrap();
        assert_eq!(detail, "day 3, 1000 points, streak 3 days, cycle 3/7");
        let all = format!("{}{detail}", o.code_en());
        assert!(!all.chars().any(|c| c as u32 > 0x2FFF));
    }

    #[test]
    fn 跳过原因中英文分开() {
        let o = ClaimOutcome::skipped(SkipReason::AlreadyClaimed, vec![ClaimDetail::Day(2)]);
        assert_eq!(o.code_en(), "skipped");
        assert_eq!(o.skip_reason_en(), Some("already claimed"));
        assert_eq!(o.detail_en().as_deref(), Some("day 2"));
        // 控制台文案：跳过原因单独还原，不含明细。
        assert_eq!(SkipReason::AlreadyClaimed.zh(), "已签到");
    }

    #[test]
    fn 无明细时_detail_为空() {
        let o = ClaimOutcome::skipped(SkipReason::NotEnabled, vec![]);
        assert_eq!(o.code_en(), "skipped");
        assert_eq!(o.skip_reason_en(), Some("check-in not enabled"));
        assert_eq!(o.detail_en(), None);
        assert_eq!(ClaimOutcome::failed().detail_en(), None);
        assert_eq!(ClaimOutcome::failed().code_en(), "failed");
    }

    #[test]
    fn 跳过原因与码分开() {
        let o = ClaimOutcome::skipped(SkipReason::NotEnabled, vec![]);
        assert_eq!(o.code_en(), "skipped");
        assert_eq!(o.skip_reason_en(), Some("check-in not enabled"));
        assert_eq!(SkipReason::NotEnabled.zh(), "签到活动未开启");
    }

    #[test]
    fn 失败时提取上游业务码() {
        use crate::core::provider::ProviderError;
        let e =
            ProviderError::Protocol("code=9074 message=当前参与用户太多，请稍后再试".to_string());
        assert_eq!(failure_reason(&e), "unexpected upstream response");
        assert_eq!(failure_code(&e).as_deref(), Some("9074"));

        // 无码 / 非协议类错误不产生码。
        let e = ProviderError::Other("boom".to_string());
        assert_eq!(failure_code(&e), None);
        let e = ProviderError::Protocol("缺少字段".to_string());
        assert_eq!(failure_code(&e), None);
    }
}
