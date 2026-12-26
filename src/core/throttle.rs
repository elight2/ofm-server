//! 对话请求的节流：**发出间隔** + **在途并发上限**（每供应商一份）。
//!
//! 1. 发出间隔语义是**发出时刻间隔**：同一供应商两次请求的「发出时刻」至少
//!    相隔 `min_interval`。第 1 个请求发出后，第 2 个请求等够间隔就发出，
//!    之后两者**并行跑完**——不等待前一个请求的流结束，因此间隔本身不构成
//!    串行化。
//! 2. 并发上限 `max_in_flight` 限制同一供应商**同时在途**（已发出、响应流
//!    尚未结束）的请求数；拿不到槽位时排队，直到先发出的请求完整结束。
//!    这是比发出间隔更强的保护：agent 客户端会在前一个流未结束时继续开新
//!    轮次，只有间隔会让在途请求越积越多（2026-12 workbuddy 凭证被风控
//!    吊销的事故中，61 秒内 21 个请求重叠在途）。
//!
//! 不同供应商各用各的节流器，互不影响：trae 的间隔不会拖慢 codearts。
//! 间隔为 0 时 [`Throttle::acquire`] 对间隔不加任何延迟；并发上限为 0 表示
//! 不限制。
//!
//! 调度方式：间隔在互斥锁内**只做时隙预占**（算出该等到什么时候并立刻把
//! 「上一次发出时刻」推进到那个时隙），把等待放到锁外 `sleep`。并发槽用
//! tokio [`Semaphore`] 管理，返回的 [`Permit`] 持有到请求流结束。

use std::time::Duration;

use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};

/// 单个供应商的对话请求节流器。
#[derive(Debug)]
pub struct Throttle {
    /// 最小发出间隔；`ZERO` 表示不限（此时不加锁、不等待）。
    min_interval: Duration,
    /// 下一个可用时隙。`None` 表示还没发过请求；`Some(t)` 表示上一次请求
    /// 发出于 `t`（或更早的已排定时隙）。
    next_slot: Mutex<Option<std::time::Instant>>,
    /// 在途请求槽；`None` 表示不限制并发。
    slots: Option<std::sync::Arc<Semaphore>>,
}

/// 一次请求占有的并发槽凭证；drop 时归还槽位（含提前 return / 错误路径）。
#[derive(Debug)]
pub struct Permit(#[allow(dead_code)] Option<OwnedSemaphorePermit>);

impl Permit {
    /// 不占槽的空许可（该供应商没有节流器时用）。
    pub fn none() -> Self {
        Self(None)
    }
}

impl Throttle {
    /// 构造一个节流器。`min_interval` 为 0 表示不限制发出间隔；
    /// `max_in_flight` 为 0 表示不限制在途并发。
    pub fn new(min_interval: Duration, max_in_flight: usize) -> Self {
        let slots = if max_in_flight > 0 {
            Some(std::sync::Arc::new(Semaphore::new(max_in_flight)))
        } else {
            None
        };
        Self {
            min_interval,
            next_slot: Mutex::new(None),
            slots,
        }
    }

    /// 不做限制的节流器（间隔 0、并发不限）。单测用。
    #[cfg(test)]
    pub fn unlimited() -> Self {
        Self::new(Duration::ZERO, 0)
    }

    /// 间隔是否为 0（单测用；服务层直接读配置决定日志）。
    #[cfg(test)]
    pub fn is_unlimited(&self) -> bool {
        self.min_interval.is_zero()
    }

    /// 申请发出许可：必要时等待到下一个时隙，并领取一个在途并发槽。
    ///
    /// 返回的 [`Permit`] 必须保留到**响应流结束**（或请求失败）才 drop，
    /// 否则并发上限会失效。
    pub async fn acquire(&self) -> Permit {
        if !self.min_interval.is_zero() {
            // 关键：锁内只算「该等到什么时候」，锁外 sleep。
            // 若在锁内 sleep，并发请求会被串行阻塞（第 2 个请求要等第 1 个 sleep
            // 完才拿得到锁），那就退化成排队了。
            let wait = {
                let mut slot = self.next_slot.lock().await;
                let now = std::time::Instant::now();
                let start = match *slot {
                    // 首次：本请求立刻发出，下一个时隙在 interval 之后。
                    None => now,
                    // 已有上一次：不得早于 next_slot，也不得早于 now（时钟已过则不等）。
                    Some(prev) => {
                        let earliest = prev + self.min_interval;
                        if earliest > now { earliest } else { now }
                    }
                };
                *slot = Some(start);
                start.saturating_duration_since(now)
            };

            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
        }

        // 先按时隙发出，再等并发槽：并发排队不影响已经排定的发出节奏。
        let permit = match &self.slots {
            Some(sem) => Some(
                sem.clone()
                    .acquire_owned()
                    .await
                    .expect("信号量未关闭，不会出错"),
            ),
            None => None,
        };
        Permit(permit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// 间隔为 0 时立刻返回，不产生任何延迟。
    #[tokio::test]
    async fn 不限速时不等待() {
        let t = Throttle::unlimited();
        assert!(t.is_unlimited());
        let start = Instant::now();
        for _ in 0..50 {
            t.acquire().await;
        }
        assert!(start.elapsed() < Duration::from_millis(100), "不该有延迟");
    }

    /// 连续的 acquire 必须按 interval 排开。
    #[tokio::test]
    async fn 连续请求按时隙排开() {
        let t = Throttle::new(Duration::from_millis(100), 0);
        let start = Instant::now();
        t.acquire().await; // 第 1 个立刻发出
        let first = start.elapsed();
        assert!(first < Duration::from_millis(50), "首个请求不该等");

        t.acquire().await; // 第 2 个等到 100ms
        let second = start.elapsed();
        assert!(second >= Duration::from_millis(95), "第 2 个应等够间隔");

        t.acquire().await; // 第 3 个等到 200ms
        let third = start.elapsed();
        assert!(
            third >= Duration::from_millis(195),
            "第 3 个应排在第 3 个时隙"
        );
    }

    /// 空闲超出一个间隔后，上一次的时隙已过期，新请求不该再等。
    #[tokio::test]
    async fn 空闲后不累积延迟() {
        let t = Throttle::new(Duration::from_millis(50), 0);
        t.acquire().await;
        tokio::time::sleep(Duration::from_millis(80)).await;
        let start = Instant::now();
        t.acquire().await;
        assert!(
            start.elapsed() < Duration::from_millis(30),
            "空闲已超过间隔，新请求应立刻发出"
        );
    }

    /// 并发上限：第 3 个请求必须等某个在途请求释放槽位。
    #[tokio::test]
    async fn 并发槽限制在途数() {
        let t = std::sync::Arc::new(Throttle::new(Duration::ZERO, 2));
        let p1 = t.acquire().await;
        let p2 = t.acquire().await;
        // 槽位已满：第三个 acquire 在另一任务中应被阻塞。
        let t3 = t.clone();
        let h = tokio::spawn(async move {
            let _p3 = t3.acquire().await;
            std::time::Instant::now()
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!h.is_finished(), "槽满时第三个请求必须排队");
        drop(p1);
        let start = Instant::now();
        let _p3 = h.await.unwrap();
        assert!(start.elapsed() < Duration::from_millis(200));
        drop(p2);
    }

    /// 间隔为 0 且并发不限时 Permit 为空，不影响请求。
    #[tokio::test]
    async fn 无限流时许可为空() {
        let t = Throttle::unlimited();
        let p = t.acquire().await;
        assert!(p.0.is_none());
    }

    /// 并发请求不得同时发出：每个都被排到各自的时隙。
    ///
    /// 这条守住「锁内 sleep」这个易犯的错误——若在锁内 sleep，第 2 个请求要等
    /// 第 1 个睡完才拿锁，总耗时会翻倍且顺序仍对；更糟的是若误在锁外不推进
    /// 时隙，多个请求会同时醒来一起发出。
    #[tokio::test]
    async fn 并发请求各自排到不同时隙() {
        let t = std::sync::Arc::new(Throttle::new(Duration::from_millis(60), 0));
        let start = Instant::now();
        let mut handles = Vec::new();
        for _ in 0..3 {
            let t = t.clone();
            handles.push(tokio::spawn(async move {
                t.acquire().await;
                start.elapsed()
            }));
        }
        let mut times = Vec::new();
        for h in handles {
            times.push(h.await.expect("任务不应 panic"));
        }
        // 三个请求的发出时刻必须拉开，不能挤在同一时刻。
        assert!(
            times.iter().all(|d| *d < Duration::from_millis(500)),
            "不该串行阻塞：{times:?}"
        );
        // 最晚的至少排到第 3 个时隙。
        let latest = times.iter().max().copied().unwrap();
        assert!(
            latest >= Duration::from_millis(115),
            "应排到时隙上：{times:?}"
        );
    }
}
