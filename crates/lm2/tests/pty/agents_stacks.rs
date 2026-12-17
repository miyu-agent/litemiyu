//! 报完了、歇下的子代理不留着线程栈（TS-1，2026-12-05）：一个主会话连着派 [`MANY`] 个子代理、每个一步就报回来，都报完、歇下
//! 以后，进程里没有文件名的可读写映射（线程栈都在里面）不随派过的个数涨。原来歇下的那条会话线程退出了，句柄还记在叫起来要的
//! 那一份里（`core/engine/session/rest.rs`），没 join 也没放手，C 库要等 join 才拆它的栈（512 KiB 的映射），每歇下一个就多留
//! 一段，直到叫起来或者主会话停下。数法、假模型在 `support/stacks.rs`（ACP 那一头 `acp/stacks.rs` 共用）。
//!
//! 只在 Linux 上数（`/proc/<pid>/maps`）。
#![cfg(target_os = "linux")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::support::stacks::{QUIET_LIBC, anon_rw_kb, batch};
use crate::support::{Options, Session, served_by};

/// 派多少个。
const MANY: usize = 20;
/// 派完、都报完以后，没有文件名的可读写映射最多比派以前多多少 kB：原来每歇下一个多 516 kB 上下（20 个约 10 MB），修好以后
/// 只剩分配器的起伏（起程序时带上 [`QUIET_LIBC`]，机器占满时实测 132～516 kB）。
const ROOM_KB: u64 = 4096;
/// 主会话的请求里最多带过几份回报。
static REPORTS: AtomicUsize = AtomicUsize::new(0);

fn answer(body: &str) -> String {
    batch(body, "派一批子代理", MANY, &REPORTS)
}

#[test]
fn subagents_that_have_gone_to_rest_do_not_keep_their_thread_stacks() {
    let base_url = served_by(answer);
    let options = Options {
        more_env: vec![(QUIET_LIBC.0.to_owned(), QUIET_LIBC.1.into())],
        ..Options::default()
    };
    let session = Session::start_with(&base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("先热个身");
    session.press_enter();
    session.wait_for("热身好了。", "主会话开好了");
    let pid = session.pid().expect("有进程号");
    // 热身那一轮收尾、刷盘都办完了再数。
    std::thread::sleep(Duration::from_millis(500));
    let before = anon_rw_kb(pid);
    session.type_text("派一批子代理 🧵");
    session.press_enter();
    let deadline = Instant::now() + Duration::from_secs(300);
    while REPORTS.load(Ordering::SeqCst) < MANY {
        assert!(
            Instant::now() < deadline,
            "五分钟里只收到 {} 份回报：\n{}",
            REPORTS.load(Ordering::SeqCst),
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // 最后几个歇下、收尾要一会儿：等总量落到限度以内，最多 30 秒。
    let settled = Instant::now() + Duration::from_secs(30);
    let after = loop {
        let now = anon_rw_kb(pid);
        if now <= before + ROOM_KB || Instant::now() >= settled {
            break now;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    eprintln!("没有文件名的可读写映射：派以前 {before} kB，派完 {MANY} 个、都报完以后 {after} kB");
    assert!(
        after <= before + ROOM_KB,
        "派完 {MANY} 个子代理、都报完以后，没有文件名的可读写映射从 {before} kB 涨到 {after} kB"
    );
}
