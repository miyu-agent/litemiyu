//! 留在一个窗口后台的会话被别的窗口直接打开（阶段 3 P5，照 litemiyu `02f0b081` 的 `lm-engine/src/session/window.rs` 的
//! `ask_handover`、`peers/listen.rs` 的 `handover`、界面 `core/engine/setup.rs` 的 `take_over`；用户文档 `sessions.md`）。
//!
//! - 要打开的一方（[`take_over`]）：会话被别的窗口拿着时，往它的收件目录放一封「请放手」、敲门铃，每 50 毫秒试一次拿锁，最多等
//!   [`WAIT`]；那边回绝了（留了记号）、等满了的照旧报「已在其他窗口打开」。
//! - 拿着的一方（[`asked`]，等收件目录的线程上）：这个会话正显示在这个窗口里的不放，留一个回绝的记号；留在后台的有计划地停下
//!   ——在跑的那一轮照「重启了」收（调用照「重启了」那一句，`Cancel::restart`），后台命令各记一条 `restarted`，日志落好盘，锁
//!   放开。放久了（[`FRESH_MS`]）的信不理。打开的那一边补发时那一轮写「已暂停，重新打开后继续」，接着把它做完（[`resumes`]）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use lm2_core::peers::{Letter, letter};

use super::live::Ctx;

/// 发了「请放手」以后最多等多久锁放开（同旧程序 `HANDOVER_WAIT`）。
const WAIT: Duration = Duration::from_secs(3);
/// 多久以前写的「请放手」不理（同旧程序 `HANDOVER_FRESH_MS`）：发的一方早不等了。
const FRESH_MS: u64 = 2_000;
/// 回绝的记号（收件目录里）：那边正显示着这个会话。
const REFUSED: &str = "handover.refused";

/// 拿着的一方收到「请放手」：交回要不要停下放手（会话线程照 [`Ctx`] 的 `released` 收尾退出）。
pub(super) fn asked(ctx: &Ctx, at: i64, muted: &AtomicBool, inbox: &Path) -> bool {
    let age = lm2_core::clock::now_ms().abs_diff(at);
    if age > FRESH_MS {
        return false;
    }
    if !muted.load(Ordering::SeqCst) {
        // 正显示在这个窗口里：不放，留个记号叫那边别等了。写不进去的那边等满了照旧报。
        let _ = lm2_core::private::create(&inbox.join(REFUSED));
        return false;
    }
    let mut shared = ctx.shared();
    shared.released = true;
    shared.closing = true;
    super::looping::close(&mut shared);
    shared.halt(true);
    super::asking::wake(&mut shared, false);
    true
}

/// 要打开的一方：会话 `id`（数据目录 `data` 下）被别的窗口拿着，请那边放手，等锁放开。交回放开了没有。
pub(super) fn take_over(data: &Path, id: &str) -> bool {
    let dir = lm2_core::store::root(data).join(id);
    let refused = dir.join("inbox").join(REFUSED);
    let _ = std::fs::remove_file(&refused);
    let one = Letter::Handover {
        from: id.to_owned(),
        at: lm2_core::clock::now_ms(),
    };
    let Ok(name) = letter::post(&dir, &one) else {
        return false;
    };
    let posted: PathBuf = dir.join("inbox").join(name);
    let until = Instant::now() + WAIT;
    loop {
        std::thread::sleep(Duration::from_millis(50));
        if !lm2_core::store::taken(data, id) {
            // 那封信还在的删掉（2026-11-27 帮手五十六）：锁不是那边照信放开的（例如只是一时被起命令的子进程带着的副本占着，
            // `store/lock.rs`），没人读走它；留着的话这个窗口打开以后自己读到它，会把刚打开的会话放掉。
            let _ = std::fs::remove_file(&posted);
            return true;
        }
        if std::fs::remove_file(&refused).is_ok() || Instant::now() >= until {
            // 不等了：那封信还没被读走的删掉，那边之后不会照它放手。
            let _ = std::fs::remove_file(&posted);
            return false;
        }
    }
}

/// 重开的会话最后一轮是有计划地停下的（`end` 记的是 `restarted`，同旧程序「下次打开时接着做没有做完的那一轮」）：要接着做。
pub(super) fn resumes(log: &lm2_core::store::Log) -> bool {
    let mut buf = Vec::new();
    for i in (0..log.len()).rev() {
        if log.read(i, &mut buf).is_err() {
            return false;
        }
        // 循环的开关、换模型这些标记不算一轮里的东西：往前找。
        if buf.starts_with(br#"{"k":"loop""#) {
            continue;
        }
        return lm2_core::record::end_reason(&buf) == Some(lm2_core::record::RESTARTED);
    }
    false
}
