//! 后台命令跨重开（2026-11-27 帮手四十三，期望的字照发行版 2026.11.2 同一个场景发出去的请求写）：窗口被 `kill -9`，它放到后台的
//! 命令跟着没（看门的 `/bin/sh`，同旧程序 `lifeline`）；`-c` 重开以后，上一次没跑完的那一条补一条 `aborted` 的回报（下一句话时
//! 一起带上），`jobs list` 列得出以前派的，编号接着往下数。
//!
//! 跑的只是无害、自己会结束的 `sh -c 'sleep 30'`；认命令照窗口的子孙（`support/process.rs`）。

use std::time::{Duration, Instant};

use crate::replies::{calls, runs, says};
use crate::support::{Session, served};

/// 等到窗口起的进程里有一个 `sleep 30` 在跑，交回窗口的进程号。
fn wait_sleeping(session: &Session) -> u32 {
    let pid = session.pid().expect("窗口有进程号");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !crate::support::process::descendants(pid)
        .iter()
        .any(|(_, line)| line.contains("sleep 30"))
    {
        assert!(
            Instant::now() < deadline,
            "命令没跑起来：\n{}",
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    pid
}

#[test]
fn a_background_command_killed_with_the_window_is_reported_aborted_after_reopening() {
    let server = served(vec![
        calls(
            "shell",
            r#"{"command":"sh -c 'sleep 30'","description":"Hold","run_in_background":true}"#,
        ),
        says(&["派出去了。"]),
        runs("jobs", r#"{"action":"list"}"#),
        says(&["列好了。"]),
        calls(
            "shell",
            // 晚一点结束（2026-11-28 帮手四十九）：后台命令结束的回报现在当场交，`echo` 当场就完的那一条常常赶上「又派了一个。」
            // 那一次请求、在那一轮里就听到了，不再另叫醒一轮；这条测试要的是被它叫醒的那一轮。
            r#"{"command":"sleep 0.5; echo next","description":"Next","run_in_background":true}"#,
        ),
        says(&["又派了一个。"]),
        says(&["收到。"]),
    ]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("跑一下");
    session.press_enter();
    session.wait_for("派出去了。", "放到后台、她说完");
    let pid = wait_sleeping(&session);
    let before = crate::support::process::descendants(pid);
    let killed = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .expect("跑得了 kill");
    assert!(killed.success());
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut left = crate::support::process::still_running(&before);
    while !left.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        left = crate::support::process::still_running(&before);
    }
    assert!(left.is_empty(), "窗口没了，后台的命令还在：{left:?}");

    let again = session.another(&["-c"]);
    again.wait_for("❯", "重开的输入框");
    again.type_text("列一下");
    again.press_enter();
    again.wait_for("列好了。", "列完");
    again.type_text("再派一个");
    again.press_enter();
    again.wait_for("收到。", "新派的那一条报回来、她说完");
    let bodies: Vec<String> = server
        .received()
        .into_iter()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .filter(|b| b.contains("\"tools\""))
        .collect();
    assert!(
        bodies[2].contains(
            r#"{"role":"user","content":"<command-ended job=\"j1\" title=\"Hold\" reason=\"aborted\">\n</command-ended>\n列一下"}"#
        ),
        "重开以后的头一句前面带着补的 aborted：{}",
        bodies[2]
    );
    assert!(
        bodies[3].contains(r#"j1 command \"Hold\": aborted, "#),
        "jobs list 列得出上一次派的：{}",
        bodies[3]
    );
    assert!(
        bodies[5].contains(r#""content":"Started j2 in the background. When it ends, its exit status and output arrive as a message, which starts a new turn if this turn has ended; a reply given before then is followed by that turn."#),
        "编号接着往下数：{}",
        bodies[5]
    );
}
