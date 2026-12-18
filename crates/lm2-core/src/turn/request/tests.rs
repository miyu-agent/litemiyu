//! 出了能再来的错等多久（2026-11-28 帮手六十九，草稿）：连不上的几类照 [`AWAY`] 等，别的几类照旧 [`OTHER`]；从头一次出错起超过
//! [`BUDGET`] 的不再来；供应商说了要等多久的照它；等的时候打断当场停。表里的一秒在这里缩成几毫秒（`retrying_by` 的 `second`）。

use std::cell::RefCell;
use std::time::{Duration, Instant};

use super::backoff::{AWAY, BUDGET, OTHER};
use super::{Failure, retrying_by};
use lm2_net::Cancel;

fn failure(class: &'static str, wait_ms: Option<u64>) -> Failure {
    Failure {
        class,
        detail: format!("{class}：连不上"),
        wait_ms,
    }
}

/// 照 `script` 一次次地交错（`Some`）、成了（`None`），每次记下是什么时候被调的；交回结果、每次的时刻、`retry` 收到的第几次。
fn run(
    script: &[Option<(&'static str, Option<u64>)>],
    second: Duration,
    cancel: &Cancel,
    each: Duration,
) -> (Result<u32, Failure>, Vec<Instant>, Vec<u32>) {
    let calls = RefCell::new(Vec::new());
    let mut attempts = Vec::new();
    let result = retrying_by(
        cancel,
        &mut |n, _, _| attempts.push(n),
        &mut || {
            let mut calls = calls.borrow_mut();
            calls.push(Instant::now());
            std::thread::sleep(each);
            let at = calls.len() - 1;
            match script
                .get(at)
                .copied()
                .unwrap_or(script.last().copied().flatten())
            {
                Some((class, wait)) => Err((failure(class, wait), false)),
                None => Ok(at as u32),
            }
        },
        false,
        second,
    );
    (result, calls.into_inner(), attempts)
}

/// 相邻两次调用之间隔了多久。
fn gaps(calls: &[Instant]) -> Vec<Duration> {
    calls.windows(2).map(|w| w[1] - w[0]).collect()
}

const UNIT: Duration = Duration::from_millis(5);

#[test]
fn the_tables_add_up_to_about_two_minutes_and_the_old_half_minute() {
    assert_eq!(AWAY.iter().sum::<u64>(), 121);
    assert_eq!(OTHER.iter().sum::<u64>(), 31);
    assert_eq!(BUDGET, 151);
}

#[test]
fn a_connection_that_fails_a_few_times_waits_by_the_table_and_then_succeeds() {
    let refused = Some(("retryable", None));
    let (result, calls, attempts) = run(
        &[refused, refused, refused, None],
        UNIT,
        &Cancel::new(),
        Duration::ZERO,
    );
    assert_eq!(result.ok(), Some(3), "第四次成了");
    assert_eq!(attempts, vec![1, 2, 3]);
    for (gap, want) in gaps(&calls).into_iter().zip([1, 2, 4]) {
        let want = UNIT * want;
        assert!(
            gap >= want && gap < want + Duration::from_millis(500),
            "{gap:?} 对 {want:?}"
        );
    }
}

#[test]
fn a_connection_that_never_comes_back_gives_up_after_the_whole_table() {
    let started = Instant::now();
    let (result, calls, attempts) = run(
        &[Some(("retryable", None))],
        UNIT,
        &Cancel::new(),
        Duration::ZERO,
    );
    let took = started.elapsed();
    let err = result.expect_err("一直不通");
    assert_eq!(
        (err.class, err.detail.as_str()),
        ("retryable", "retryable：连不上")
    );
    assert_eq!(calls.len(), 1 + AWAY.len(), "头一次加上表里的每一次");
    assert_eq!(attempts, (1..=AWAY.len() as u32).collect::<Vec<_>>());
    let table = UNIT * 121;
    assert!(
        took >= table && took < table + Duration::from_secs(2),
        "{took:?}"
    );
    for (gap, want) in gaps(&calls).into_iter().zip(AWAY) {
        assert!(gap >= UNIT * want as u32, "{gap:?} 对 {want} 格");
    }
}

#[test]
fn a_rate_limit_without_a_wait_uses_the_long_table_too() {
    let (result, calls, _) = run(
        &[Some(("rate_limited", None))],
        UNIT,
        &Cancel::new(),
        Duration::ZERO,
    );
    assert_eq!(result.expect_err("一直限速").class, "rate_limited");
    assert_eq!(calls.len(), 1 + AWAY.len());
}

#[test]
fn other_retryable_kinds_keep_the_old_five_tries() {
    for class in ["bad_stream", "empty_reply"] {
        let (result, calls, _) = run(&[Some((class, None))], UNIT, &Cancel::new(), Duration::ZERO);
        assert_eq!(result.expect_err(class).class, class);
        assert_eq!(calls.len(), 1 + OTHER.len(), "{class}");
        for (gap, want) in gaps(&calls).into_iter().zip(OTHER) {
            assert!(gap >= UNIT * want as u32, "{class}：{gap:?} 对 {want} 格");
        }
    }
    // U-3 去掉了「卡住」那一类（原来这里断言卡住的连着两次不再来）：程序不再判出 `stalled`，万一有，照不认得的那一类不重试。
    let (_, calls, _) = run(
        &[Some(("stalled", None))],
        UNIT,
        &Cancel::new(),
        Duration::ZERO,
    );
    assert_eq!(calls.len(), 1);
}

#[test]
fn errors_that_waiting_cannot_fix_are_not_retried() {
    for class in [
        "auth",
        "quota",
        "context_too_long",
        "content_policy",
        "other",
    ] {
        let (result, calls, attempts) =
            run(&[Some((class, None))], UNIT, &Cancel::new(), Duration::ZERO);
        assert_eq!(result.expect_err(class).class, class);
        assert_eq!((calls.len(), attempts.len()), (1, 0), "{class}");
    }
}

#[test]
fn a_wait_the_provider_asks_for_is_kept_as_it_is() {
    // `Retry-After` 是供应商说的真毫秒，不跟着测试里缩短的一秒变。
    let (result, calls, _) = run(
        &[Some(("rate_limited", Some(150))), None],
        Duration::from_millis(1),
        &Cancel::new(),
        Duration::ZERO,
    );
    assert_eq!(result.ok(), Some(1));
    assert!(gaps(&calls)[0] >= Duration::from_millis(150));
    // 要等两分钟以上的不等（同旧程序）。
    let (result, calls, _) = run(
        &[Some(("rate_limited", Some(300_000)))],
        UNIT,
        &Cancel::new(),
        Duration::ZERO,
    );
    assert_eq!(result.expect_err("不等").class, "rate_limited");
    assert_eq!(calls.len(), 1);
}

#[test]
fn slow_failures_stop_at_the_budget_instead_of_adding_up() {
    // 每一次本身就要 40 格（像连接没人应、照系统的时限等满）：表还没用完，从头一次出错起过了 151 格就不再来。
    let each = UNIT * 40;
    let started = Instant::now();
    let (result, calls, _) = run(&[Some(("retryable", None))], UNIT, &Cancel::new(), each);
    let took = started.elapsed();
    assert!(result.is_err());
    assert!(
        calls.len() < 1 + AWAY.len(),
        "表没用完就停了：{} 次",
        calls.len()
    );
    // 最坏：头一次的 40 格，加上预算 151 格，再加最后一次的 40 格。
    let worst = each + UNIT * 151 + each + Duration::from_secs(1);
    assert!(took < worst, "{took:?}");
}

#[test]
fn an_interrupt_while_waiting_stops_at_once() {
    let cancel = Cancel::new();
    let later = cancel.clone();
    let started = Instant::now();
    let stopper = std::thread::Builder::new()
        .spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            later.cancel();
        })
        .expect("起得来");
    // 表里的一秒是真的一秒：第二次本来要等 1 秒以后。
    let (result, calls, _) = run(
        &[Some(("retryable", None))],
        Duration::from_secs(1),
        &cancel,
        Duration::ZERO,
    );
    let took = started.elapsed();
    stopper.join().expect("停得下");
    assert_eq!(result.expect_err("打断了").class, "retryable");
    assert_eq!(calls.len(), 1, "没有再发");
    assert!(
        took < Duration::from_millis(800),
        "等的时候打断当场停：{took:?}"
    );
}

/// Android 的 ACP 报重试的进度时说等多久（帮手四十）：同 `retrying_by` 的算法，供应商说了的照它，没说的照表（测试里没设
/// `LITEMIYU_TEST_RETRY_MS` 时一秒就是一秒），表里没有的是 0。
#[test]
fn the_reported_wait_follows_the_same_table() {
    if std::env::var_os("LITEMIYU_TEST_RETRY_MS").is_some() {
        return;
    }
    assert_eq!(
        super::backoff::wait_ms(&failure("rate_limited", None), 3),
        AWAY[2] * 1000
    );
    assert_eq!(
        super::backoff::wait_ms(&failure("bad_stream", None), 1),
        OTHER[0] * 1000
    );
    assert_eq!(
        super::backoff::wait_ms(&failure("rate_limited", Some(2_500)), 1),
        2_500,
        "限流说了要等多久😵"
    );
    assert_eq!(
        super::backoff::wait_ms(&failure("rate_limited", None), 99),
        0
    );
    assert_eq!(super::backoff::wait_ms(&failure("auth", None), 1), 0);
}
