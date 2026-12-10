//! 程序被信号杀掉以后，MCP 服务和它带的子进程跟着没（2026-11-27 帮手四十三，同旧程序 `mcp/launch.rs` 的 lifeline；写法照
//! `lifeline.rs`）：服务起在看门的 `/bin/sh` 那一组里，主程序没了它读到生命线的结尾、杀掉整组。`SIGKILL`、`SIGTERM`、`SIGHUP`、
//! `SIGINT` 各起一个窗口试一遍。
//!
//! 服务是 `bench/fake_mcp.sh`，前面先放一个无害、自己会结束的 `sh -c 'sleep 30'` 到后台（服务带的子进程）；认进程照窗口的子孙
//! （`support/process.rs`），杀以前记下、杀了以后看还在不在。

use std::time::{Duration, Instant};

use crate::replies::says;
use crate::support::{Session, served};

/// 配一个带子进程的 MCP 服务的配置（接在假供应商的配置后面）。
fn with_mcp(base_url: &str) -> String {
    let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/../../bench/fake_mcp.sh");
    format!(
        "{}\n[mcp.held]\ncommand = [\"/bin/sh\", \"-c\", \"sh -c 'sleep 30' & exec /bin/sh {fake}\"]\n",
        crate::cli::config(base_url)
    )
}

fn killed_by(signal: &str) {
    let server = served(vec![says(&["好。"]), says(&["好。"])]);
    let session = Session::launch(Some(&with_mcp(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("说一句");
    session.press_enter();
    session.wait_for("好。", "答完");
    let pid = session.pid().expect("窗口有进程号");
    let deadline = Instant::now() + Duration::from_secs(30);
    let held = loop {
        let mine = crate::support::process::descendants(pid);
        if mine.iter().any(|(_, line)| line.contains("sleep 30")) {
            break mine;
        }
        assert!(
            Instant::now() < deadline,
            "MCP 服务没起来：\n{}",
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let killed = std::process::Command::new("kill")
        .args([&format!("-{signal}"), &pid.to_string()])
        .status()
        .expect("跑得了 kill");
    assert!(killed.success(), "杀不了窗口 {pid}");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut left = crate::support::process::still_running(&held);
    while !left.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        left = crate::support::process::still_running(&held);
    }
    assert!(
        left.is_empty(),
        "窗口被 SIG{signal} 杀了，MCP 服务带的还在：{left:?}"
    );
}

#[test]
fn an_mcp_servers_children_go_when_the_window_is_killed() {
    killed_by("KILL");
}

#[test]
fn an_mcp_servers_children_go_when_the_window_gets_term_hup_or_int() {
    for signal in ["TERM", "HUP", "INT"] {
        killed_by(signal);
    }
}
