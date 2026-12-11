//! `ofm-server claim [供应商id|all]`：签到。
//!
//! 不带参数或写 `all` 时串行签到所有供应商；带参数只签该供应商（便于单测与排障）。
//!
//! codearts 的签到走「限时福利 / 每日签到」协议（`/v1/ops/*`，见
//! `providers::codearts::ops`），不是 benefit-service 的福利渠道检查。
//!
//! 串行而非并发：签到要读余额前后对比，并发会让对账混在一起。
//!
//! 每次签到（领取/已领/未开通/失败）都写一条 `providers/<id>/claim.log` 记录。
//!
//! 记录内容用英文（`success` / `skipped: ...` / `failed: ...`）；控制台输出极简，
//! 只报「领没领到、加了多少积分」：`签到: 已签到, 跳过` / `签到: 积分+xxx`。

use std::path::Path;
use std::sync::Arc;

use crate::core::claim::ClaimCode;
use crate::core::claimlog::{self, Entry};
use crate::core::provider::Provider;
use crate::core::registry::Registry;

pub async fn run(root: std::path::PathBuf, provider_id: Option<&str>) -> anyhow::Result<()> {
    let registry = crate::providers::build_registry(&root)?;
    // 不带参数或写 `all` 都视为签到全部供应商。
    match provider_id {
        Some(id) if id != crate::cli::ALL => {
            let provider = registry
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("未知供应商 `{id}`"))?;
            claim_one(&provider, &root).await;
        }
        _ => claim_all(&registry, &root).await,
    }
    Ok(())
}

/// 串行签到所有供应商（手动 `claim` 子命令用）。
pub async fn claim_all(registry: &Registry, root: &Path) {
    for provider in registry.all() {
        claim_one(provider, root).await;
    }
}

/// 签到单个供应商。结果均写一条 `claim.log`。
///
/// 签到后无论成功/跳过/失败，都补记一条余额到 `balance.log`（只记时间+余额，
/// 不记签到结果），捕捉签到前后的余额跳动。
///
/// 自动签到与手动 `claim` 都走本函数，故两条路径都会记录余额。
pub async fn claim_one(provider: &Arc<dyn Provider>, root: &Path) {
    {
        let id = provider.id();
        let (code, reason, detail, balance, delta) = match provider.claim().await {
            Ok(report) => {
                // 控制台极简输出：跳过报原因，成功报积分增量（无增量时只报完成）。
                // 其余细节（第几天、连续天数等）只进英文记录，不上控制台。
                if report.skipped() {
                    tracing::info!("[{id}] 签到: {}, 跳过", report.outcome.skip_zh());
                } else if let Some(d) = report.credits_delta {
                    tracing::info!("[{id}] 签到: 积分+{}", crate::core::fmt_num(d));
                } else {
                    tracing::info!("[{id}] 签到: 完成");
                }
                let o = &report.outcome;
                (
                    o.code_en().to_string(),
                    o.skip_reason_en().map(str::to_string),
                    o.detail_en(),
                    report.balance,
                    report.credits_delta,
                )
            }
            Err(e) => {
                tracing::warn!("[{id}] 签到失败: {e}");
                // 文件里只留英文原因 + 上游业务码（错误详情可能含中文，进控制台即可）。
                let mut detail = crate::core::claim::failure_reason(&e).to_string();
                if let Some(code) = crate::core::claim::failure_code(&e) {
                    detail.push_str(" code=");
                    detail.push_str(&code);
                }
                (
                    ClaimCode::Failed.en().to_string(),
                    None,
                    Some(detail),
                    None,
                    None,
                )
            }
        };

        record(root, id, code, reason, detail, balance, delta);
    }

    // 签到后补记余额：只记时间+余额，与签到结果无关，失败也不影响签到本身。
    crate::core::balancelog::record(provider.as_ref(), root).await;
}

/// 追加一条签到记录；写盘失败只记日志，不影响签到本身。
///
/// 结果分 `code` / `reason` / `detail` 三个字段存，不拼成一个串：拼接后判断
/// 「是否成功」只能靠字符串匹配，改文案会静默弄坏判断。
///
/// 余额与增量在写盘前经 [`crate::core::round2`] 取整到小数点后 2 位，
/// 与 `status` 展示口径一致，日志里不残留多余小数。
fn record(
    root: &Path,
    provider: &str,
    code: String,
    reason: Option<String>,
    detail: Option<String>,
    balance: Option<f64>,
    delta: Option<f64>,
) {
    let entry = Entry {
        time: crate::core::clock::now_rfc3339(),
        code,
        reason,
        detail,
        balance: balance.map(crate::core::round2),
        delta: delta.map(crate::core::round2),
    };
    if let Err(e) = claimlog::append(root, provider, entry) {
        tracing::warn!("[{provider}] 写签到记录失败: {e}");
    }
}
