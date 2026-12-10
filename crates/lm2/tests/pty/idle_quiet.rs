//! 空闲零唤醒（帮手三十二新写的，2026-11-26；照基准测试的场景量的第 5 项）：窗口打开闲着，程序不往
//! 终端写字、不花 CPU。发行版 2026.11.2 闲 60 秒是全零（基准测试那份数据；本机 `bench/idle.py` 量的同样是零）。
//!
//! 两种空闲各一条：刚起来、画出输入框以后；说过一句、回完以后（会话线程、连接都起了）。先等屏幕连着 1 秒没有新的字节，再闲
//! 4 秒：这 4 秒里写出来的字节是 0，utime+stime（含所有线程；Linux 读 `/proc/<pid>/stat`，别的系统照 `ps`）没涨。CPU 照
//! 百分之一秒一格比：一直醒着、每次只花几微秒的也看不出来，那一种由写终端的字节和 `bench/idle.py` 的上下文切换次数看。

use std::time::{Duration, Instant};

use crate::replies::says;
use crate::support::{Session, served_by};

/// 屏幕连着 `quiet` 没有新的字节为止（至多 20 秒）。
fn settle(session: &Session, quiet: Duration) {
    let end = Instant::now() + Duration::from_secs(20);
    let mut seen = session.written();
    let mut since = Instant::now();
    while since.elapsed() < quiet {
        assert!(Instant::now() < end, "屏幕 20 秒里一直在写，静不下来");
        std::thread::sleep(Duration::from_millis(50));
        let now = session.written();
        if now != seen {
            seen = now;
            since = Instant::now();
        }
    }
}

/// 进程起来以后用户态加内核态一共花了多少 CPU，单位百分之一秒（Linux 照 `/proc/<pid>/stat` 第 14、15 格的时钟滴答，别的系统
/// 照 `ps -o time=`：`support/process.rs`）。
fn ticks(pid: u32) -> u64 {
    crate::support::process::cpu_centis(pid).expect("读得出进程花了多少 CPU")
}

/// 闲 4 秒：不写终端、不花 CPU。
fn stays_quiet(session: &Session, what: &str) {
    settle(session, Duration::from_secs(1));
    let pid = session.pid().expect("有进程号");
    let (bytes, cpu) = (session.written(), ticks(pid));
    std::thread::sleep(Duration::from_secs(4));
    let wrote = session.written() - bytes;
    let spent = ticks(pid) - cpu;
    assert_eq!(
        wrote,
        0,
        "{what}：闲着的 4 秒里往终端写了 {wrote} 字节，最后一截：{:?}",
        String::from_utf8_lossy(&session.raw()[session.written().saturating_sub(200)..])
    );
    assert_eq!(
        spent, 0,
        "{what}：闲着的 4 秒里花了 {spent} 个时钟滴答的 CPU"
    );
}

fn hello(_body: &str) -> String {
    says(&["好的。"])
}

#[test]
fn a_fresh_window_left_alone_writes_nothing_and_spends_no_cpu() {
    let base_url = served_by(hello);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    stays_quiet(&session, "刚起来");
}

#[test]
fn after_one_sentence_an_idle_window_writes_nothing_and_spends_no_cpu() {
    let base_url = served_by(hello);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("你好");
    session.press_enter();
    session.wait_for("好的。", "回答");
    stays_quiet(&session, "说过一句");
}
