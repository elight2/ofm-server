//! `ofm-server`：启动服务 + 自动签到 / 自动刷新令牌 / 自动记录余额。
//!
//! 三项定时任务都是**每个供应商各一个独立计时循环**，间隔取全局配置：
//! `claim_interval`（小时）、`refresh_interval`（小时）与
//! `balance_record_interval`（分钟）。
//!
//! 刷新循环另受 `auto_refresh` 开关控制：关闭时**完全不启动**刷新循环，
//! 但供应商用 token 前的「已过期则续期」（[`crate::core::credential::renew_if_expired`]）
//! 与手动 `ofm-server refresh` 不受影响——否则关掉开关就会让凭证到期即失联。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::config::Config;
use crate::core::provider::{Provider, ProviderError};
use crate::core::registry::Registry;
use crate::providers;
use crate::server::{self, AppState};

pub async fn run(root: PathBuf) -> anyhow::Result<()> {
    tracing::info!("ofm-server v{}", crate::version::VERSION);
    let config = Config::load(&root)?;
    // 间隔先校验：非法配置在启动时就报错，不进入「服务已起、定时任务没跑」的半状态。
    let claim_interval = config.claim_interval()?;
    let refresh_interval = config.refresh_interval()?;
    let balance_interval = config.balance_record_interval()?;
    // 对话请求的最小发出间隔（0 = 不限）。
    let min_request_interval = config.min_request_interval()?;

    let registry = Arc::new(providers::build_registry(&root)?);

    tracing::info!("自动签到间隔 {}h", hours(claim_interval));
    let claim_root = root.clone();
    spawn_per_provider(&registry, claim_interval, false, move |provider| {
        let root = claim_root.clone();
        async move {
            crate::cli::claim::claim_one(&provider, &root).await;
            true
        }
    });
    // 自动刷新开关：关闭时不起循环（间隔已在上面校验过，配置写错仍会报错）。
    if config.auto_refresh {
        tracing::info!("登录令牌刷新间隔 {}h", hours(refresh_interval));
        // 首轮不立即刷新：刚登录的令牌通常还有效，启动即轮换没有必要。
        spawn_per_provider(&registry, refresh_interval, true, |provider| async move {
            let id = provider.id();
            match provider.refresh().await {
                Ok(msg) => {
                    tracing::info!("[{id}] {msg}");
                    true
                }
                Err(ProviderError::Unsupported(_)) => {
                    tracing::debug!("[{id}] 此供应商不支持刷新令牌，停止自动刷新");
                    false
                }
                // 刷新失败只记日志：凭证可能只是暂时过期，下一轮再试。
                Err(e) => {
                    tracing::warn!("[{id}] 自动刷新令牌失败: {e}");
                    true
                }
            }
        });
    } else {
        tracing::info!("自动刷新令牌已关闭（auto_refresh = false）");
    }
    tracing::info!("余额记录间隔 {} 分钟", balance_interval.as_secs() / 60);
    let balance_root = root.clone();
    spawn_per_provider(&registry, balance_interval, false, move |provider| {
        let root = balance_root.clone();
        async move {
            crate::core::balancelog::record(provider.as_ref(), &root).await;
            true
        }
    });

    let state = AppState::new(
        registry,
        root,
        min_request_interval,
        crate::server::auth::ApiKeys::from_config(config.api_keys()),
    );
    if state.api_keys.enabled() {
        tracing::info!(
            "api key 校验已开启（{} 个可用 key）",
            config.api_keys().len()
        );
    } else {
        tracing::info!("未配置 api key，不校验下游请求");
    }
    if min_request_interval.is_zero() {
        tracing::info!("对话请求不限速");
    } else {
        tracing::info!(
            "对话请求最小发出间隔 {}ms（每供应商独立计时）",
            min_request_interval.as_millis()
        );
    }
    server::run(state, &config).await?;
    Ok(())
}

/// 间隔转成日志里的「Nh」。
fn hours(interval: Duration) -> u64 {
    interval.as_secs() / 3600
}

/// 给每个供应商起一个**独立计时**的循环，间隔统一取全局配置。
///
/// 独立计时意味着各供应商互不阻塞：某个账号慢或失败，不影响其它供应商的
/// 节奏。首轮 `tick()` 立即就绪，故默认启动时先跑一轮；`skip_first_tick`
/// 为 `true` 时先等满一个间隔。`task` 返回 `false` 只结束该供应商的循环。
fn spawn_per_provider<F, Fut>(
    registry: &Registry,
    interval: Duration,
    skip_first_tick: bool,
    task: F,
) where
    F: Fn(Arc<dyn Provider>) -> Fut + Clone + Send + 'static,
    Fut: std::future::Future<Output = bool> + Send + 'static,
{
    for provider in registry.all() {
        let provider = provider.clone();
        let task = task.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            if skip_first_tick {
                ticker.tick().await;
            }
            loop {
                ticker.tick().await;
                if !task(provider.clone()).await {
                    return;
                }
            }
        });
    }
}
