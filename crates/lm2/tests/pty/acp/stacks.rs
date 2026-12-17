//! ACP 里报完了、歇下的子代理不留着线程栈（TS-2，2026-12-05）：同全屏的 `agents_stacks.rs`，这一头的子代理跑在
//! `lm2_core::agents::runner` 的线程上。一个会话一次派 [`MANY`] 个、每个一步就报回来，都报完、歇下以后，进程里没有文件名的
//! 可读写映射不随派过的个数涨。原来歇下的那条线程退出了，句柄还记在 `Handle` 里，没 join 也没放手，C 库要等 join 才拆它的栈，
//! 每歇下一个多留 512 KiB，直到给它留言叫起来或者停它。ACP 是长驻的进程，一直留着。
#![cfg(target_os = "linux")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::{Editor, prompt};
use crate::cli::Home;
use crate::support::served_by;
use crate::support::stacks::{QUIET_LIBC, anon_rw_kb, batch};

/// 派多少个。
const MANY: usize = 20;
/// 最多比派以前多多少 kB（同 `agents_stacks.rs`：原来 20 个约 10 MB；带上 [`QUIET_LIBC`] 以后实测多 132 kB）。
const ROOM_KB: u64 = 4096;
/// 会话的请求里最多带过几份回报。
static REPORTS: AtomicUsize = AtomicUsize::new(0);

fn answer(body: &str) -> String {
    batch(body, "派一批子代理", MANY, &REPORTS)
}

#[test]
fn subagents_that_have_gone_to_rest_do_not_keep_their_thread_stacks_in_acp() {
    let base_url = served_by(answer);
    let home = Home::new(Some(&base_url));
    let mut command = home.command(&["acp"]);
    command.env(QUIET_LIBC.0, QUIET_LIBC.1);
    let mut editor = Editor::spawn(command);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "先热个身🙂"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let pid = editor.child.id();
    // 热身那一轮收尾、刷盘都办完了再数。
    std::thread::sleep(Duration::from_millis(500));
    let before = anon_rw_kb(pid);
    let id = editor.request("session/prompt", prompt(&session, "派一批子代理 🧵"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let deadline = Instant::now() + Duration::from_secs(300);
    while REPORTS.load(Ordering::SeqCst) < MANY {
        while editor.lines.try_recv().is_ok() {}
        assert!(
            Instant::now() < deadline,
            "五分钟里只收到 {} 份回报",
            REPORTS.load(Ordering::SeqCst)
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // 最后几个歇下、收尾要一会儿：等总量落到限度以内，最多 30 秒。
    let settled = Instant::now() + Duration::from_secs(30);
    let after = loop {
        while editor.lines.try_recv().is_ok() {}
        let now = anon_rw_kb(pid);
        if now <= before + ROOM_KB || Instant::now() >= settled {
            break now;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    eprintln!(
        "ACP：没有文件名的可读写映射：派以前 {before} kB，派完 {MANY} 个、都报完以后 {after} kB"
    );
    assert!(
        after <= before + ROOM_KB,
        "ACP 里派完 {MANY} 个子代理、都报完以后，没有文件名的可读写映射从 {before} kB 涨到 {after} kB"
    );
    assert_eq!(editor.close(), Some(0));
}
