//! `ofm-server status <供应商id|all>`：读取供应商当前信息。
//!
//! 写 `all` 时输出全部供应商的**简要信息**，每个供应商一段（以供应商 id 开头，
//! 段间空一行），不列模型，也不拉模型目录：
//!
//! ```text
//! trae
//! 登录状态: 已登录
//! 登录凭证到期时间: 2026-11-18 02:19:34
//! 余额: 8437.46
//! 最后成功签到: 2026-11-18 02:19:34 (10680.00 + 54.00 = 10734.00)
//! ```
//!
//! 单个供应商的输出格式（固定顺序）：
//!
//! ```text
//! 状态: 正常                   或  状态: 未接入
//! 登录凭证到期时间: 2026-11-18 02:19:34
//! 余额: 8437.46
//! 最近成功签到(3次):
//! 2026-11-18 02:19:34 (10680.00 + 54.00 = 10734.00)
//! 2026-11-17 02:19:34 (10680.00 + 54.00 = 10734.00)
//! 2026-11-16 02:19:34 (10680.00 + 54.00 = 10734.00)
//! 模型(2个):
//! minimax/MiniMax-M3.1-Flash
//! ```
//!
//! 时间一律 **UTC**（`fmt_ms` 与 `fmt_rfc3339` 同一口径，记录存的也是 UTC）。
//! 余额与增量均按金额口径显示，固定小数点后 2 位。
//! 「成功签到」取自 `claim.log`，看的是 `code` 字段是否为 `success`：
//! `skipped`（今日已领等）与 `failed` 都不算成功，否则该行永远显示今天；
//! 无成功记录显示 `无记录`。`code` 是封闭取值的枚举词，与 `detail`/`reason` 分字段存，
//! 所以此处判定不受明细文案影响。
//! 每条带积分：`(<原余额> + <增量> = <新余额>)`，`新余额` 取记录里的 `balance`，
//! `增量` 取 `delta`，`原余额 = 新余额 - 增量`（反推）。缺 `balance` 或 `delta` 时只显示时间。
//! `status all` 只显示最近一次成功签到；单供应商显示最近 5 次（时间倒序）。
//! 日志只保留最近 50 条，故最多只能回溯这 50 次。

use anyhow::Context;

use crate::cli::ALL;
use crate::core::claimlog;
use crate::core::fmt_amount;
use crate::core::provider::{Provider, rate_suffix};

pub async fn run(root: std::path::PathBuf, provider_id: &str) -> anyhow::Result<()> {
    let registry = crate::providers::build_registry(&root)?;

    if provider_id == ALL {
        // 先并发拉齐各家的余额与到期信息，再按注册顺序打印：
        // 串行时总耗时是各家之和，而打印顺序必须稳定（对外输出不能变）。
        let ids: Vec<&'static str> = registry.all().map(|p| p.id()).collect();
        let details: Vec<(String, String)> = futures_util::future::join_all(
            registry
                .all()
                .map(|p| async move { (expire_text(p.as_ref()), balance_text(p.as_ref()).await) }),
        )
        .await;

        for (n, (id, (expire, balance))) in ids.into_iter().zip(details).enumerate() {
            if n > 0 {
                println!();
            }
            print_brief(&root, id, &expire, &balance);
        }
        return Ok(());
    }

    let provider = registry
        .get(provider_id)
        .with_context(|| format!("未知供应商 `{provider_id}`"))?;

    // 状态：真实拉一次模型目录，成功即可用。
    let models = provider.fetch_models().await;
    match &models {
        Ok(_) => println!("状态: 正常"),
        Err(_) => println!("状态: 未接入"),
    }

    // 登录凭证到期时间。
    println!("登录凭证到期时间: {}", expire_text(provider.as_ref()));

    // 余额。
    println!("余额: {}", balance_text(provider.as_ref()).await);

    // 最近 5 次成功签到（时间倒序）。时间与上面到期时间同格式。
    print_recent_claim_success(&root, provider_id);

    // 模型：一行一个，格式与 `/v1/models` 的 id 一致。
    match models {
        Ok(list) if !list.is_empty() => {
            println!("模型({}个):", list.len());
            for m in list {
                println!("{provider_id}/{}{}", m.model, rate_suffix(m.rate));
            }
        }
        Ok(_) => println!("模型(0个):"),
        Err(e) => println!("模型: 获取失败（{e}）"),
    }

    Ok(())
}

/// `status all` 的单供应商简要信息：标题行 + 登录状态/凭证到期/余额 + 最后成功签到。
///
/// 不拉模型目录（`all` 仅要求简要信息；串行拉各家目录太慢）。
/// 登录状态看凭证文件是否存在（不联网），不依赖 `credential_expire_at`
/// ——部分供应商没有到期字段，`None` 同时表示「未知」而非「未登录」。
fn print_brief(root: &std::path::Path, id: &str, expire: &str, balance: &str) {
    println!("[{id}]");
    let logged_in = crate::core::paths::credential_path(root, id).is_file();
    println!("登录状态: {}", if logged_in { "已登录" } else { "未登录" });
    println!("登录凭证到期时间: {expire}");
    println!("余额: {balance}");
    println!("{}: {}", SUCCESS_HEAD, claim_success_line(root, id));
}

/// 凭证到期时间文本（`未知` 兜底）。
fn expire_text(provider: &dyn Provider) -> String {
    match provider.credential_expire_at() {
        Some(ms) => crate::core::fmt_ms(ms),
        None => "未知".to_string(),
    }
}

/// 余额文本：`未提供` / `获取失败（…）` / 金额。
async fn balance_text(provider: &dyn Provider) -> String {
    match provider.balance().await {
        Ok(Some(v)) => fmt_amount(v),
        Ok(None) => "未提供".to_string(),
        Err(e) => format!("获取失败（{e}）"),
    }
}

/// 「最后成功签到」行的标签（`status all` 用）。
const SUCCESS_HEAD: &str = "最后成功签到";
/// 「最近成功签到」区的标题（单供应商 `status` 用）。
const RECENT_SUCCESS_HEAD: &str = "最近成功签到";
/// 单供应商最多展示的成功签到条数。
const RECENT_SUCCESS_COUNT: usize = 5;

/// 一条成功签到的格式化文本：`<时间> (<orig> + <delta> = <new>)`。
///
/// `new` 取记录里的 `balance`，`delta` 取记录里的 `delta`，
/// `orig = new - delta`（反推）。若缺 `balance` 或 `delta`，无法拼
/// `x + y = z`，只显示时间。
fn success_line(entry: &claimlog::Entry) -> String {
    let time = crate::core::fmt_rfc3339(&entry.time);
    match (entry.balance, entry.delta) {
        (Some(bal), Some(delta)) => {
            let orig = bal - delta;
            format!(
                "{time} ({} + {} = {})",
                fmt_amount(orig),
                fmt_amount(delta),
                fmt_amount(bal)
            )
        }
        _ => time,
    }
}

/// `status all` 的「最后成功签到」文本：最近一次成功记录，带积分。
///
/// 来自 `claim.log`，看 `code` 字段是否为 `success`；`skipped`（今日已领等）与
/// `failed` 都不算。无记录显示 `无记录`。
fn claim_success_line(root: &std::path::Path, provider_id: &str) -> String {
    match claimlog::recent_success(root, provider_id, 1)
        .into_iter()
        .next()
    {
        Some(e) => success_line(&e),
        None => "无记录".to_string(),
    }
}

/// 单供应商的「最近 5 次成功签到」区（时间倒序，一行一条）。
///
/// 无成功记录时只打一行 `最近成功签到: 无记录`。
fn print_recent_claim_success(root: &std::path::Path, provider_id: &str) {
    let entries = claimlog::recent_success(root, provider_id, RECENT_SUCCESS_COUNT);
    if entries.is_empty() {
        println!("{RECENT_SUCCESS_HEAD}: 无记录");
        return;
    }
    println!("{RECENT_SUCCESS_HEAD}({}次):", entries.len());
    for e in &entries {
        println!("{}", success_line(e));
    }
}
