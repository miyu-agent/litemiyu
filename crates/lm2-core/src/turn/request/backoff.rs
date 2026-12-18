//! 出了能再来的错等多久（从 `request.rs` 挪出来，2026-11-28 帮手六十九的草稿：连不上的几类等得久一点，从头一次出错起有总的上限）。

use std::time::Duration;

/// 连不上的几类（`retryable`：连接被拒、解析不了域名、超时、连接中途断、5xx、到了整次的总时限；`rate_limited`：429 这类）第几次
/// 重试以前等几秒（2026-11-28 帮手六十九，草稿，等项目主人定）：合起来 121 秒，约 2 分钟。原来同别的几类：1、2、4、8、16 秒，
/// 合起来 31 秒，跑分时记录代理断了半分钟就放弃了整道题。另一档约 3 分钟是 `[1, 2, 4, 8, 16, 30, 30, 30, 30, 30]`（181 秒）。
/// 表多长就最多重试几次。
pub(super) const AWAY: [u64; 8] = [1, 2, 4, 8, 16, 30, 30, 30];

/// 别的几类（`bad_stream` 流不对、`empty_reply` 回复是空的）照旧（同 litemiyu `kernel/session/retry.rs`）：1、2、4、
/// 8、16 秒，最多 5 次。这几类不是连不上，久等没有用。
pub(super) const OTHER: [u64; 5] = [1, 2, 4, 8, 16];

/// 一步里连着最多重试几次：两张表里长的那一张（[`AWAY`]）。
const RETRY_LIMIT: u32 = AWAY.len() as u32;

/// 从头一次出错起，重试最多花多久（等的加上再发出去的那几次），秒：[`AWAY`] 合起来再多 30 秒。再等一次会超过的不再等，以出错收。
/// 每一次本身要很久的（连接没人应、照系统的连接时限一次约两分钟；读着读着到了整次的总时限）照它截住，不会连着几次各等那么久，
/// 加起来十几分钟、几十分钟（2026-11-28 帮手六十九）。
pub(super) const BUDGET: u64 = {
    let mut sum = 30;
    let mut i = 0;
    while i < AWAY.len() {
        sum += AWAY[i];
        i += 1;
    }
    sum
};

/// 换掉表里「一秒」的环境变量（只给测试用，同 `quiet.rs` 的 `LITEMIYU_TEST_IDLE_MS`）：写多少就是一秒算多少毫秒。供应商说了要等
/// 多久的（`Retry-After`）照它的原数，不换。
const TEST_SECOND: &str = "LITEMIYU_TEST_RETRY_MS";

/// 表里的一秒（[`TEST_SECOND`]）。
pub(super) fn second() -> Duration {
    static SECOND: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *SECOND.get_or_init(|| {
        std::env::var(TEST_SECOND)
            .ok()
            .and_then(|v| v.parse().ok())
            .map_or(Duration::from_secs(1), Duration::from_millis)
    })
}

/// 第 `tried` 次出错以后（从 1 数）、这一类要不要再来：再来以前等多久，表里没有的（次数用完了、不再来的类）是 `None`。
pub(super) fn backoff(class: &str, tried: u32, second: Duration) -> Option<Duration> {
    let table: &[u64] = match class {
        "retryable" | "rate_limited" => &AWAY,
        "bad_stream" | "empty_reply" => &OTHER,
        _ => return None,
    };
    let n = usize::try_from(tried).ok()?.checked_sub(1)?;
    table.get(n).map(|&s| second.saturating_mul(s as u32))
}

/// 这一类最多重试几次（给人看的「重试 3/8」）。
pub(super) fn limit(class: &str) -> u32 {
    match class {
        "bad_stream" | "empty_reply" => OTHER.len() as u32,
        _ => RETRY_LIMIT,
    }
}

/// 第 `attempt` 次重试以前等多久（毫秒，同 `request.rs` 的 `retrying_by`）：供应商说了要等多久的照它，没说的照退避表；表里没有的是 0。只给 Android
/// 的 ACP 报重试的进度用（`lm2` 的 `cli/acp/live.rs`，2026-12-04 帮手四十）。
#[cfg(any(target_os = "android", test))]
pub fn wait_ms(failure: &super::Failure, attempt: u32) -> u64 {
    failure.wait_ms.unwrap_or_else(|| {
        backoff(failure.class, attempt, second())
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    })
}
