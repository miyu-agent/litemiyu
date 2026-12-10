//! 窗口被 `kill -9` 以后，它起的命令跟着没（旧程序施工 7-8 的 `lifeline`，这里是新写的，不是搬来的）：前台的命令、到时挪到
//! 后台的命令、子代理跑的前台命令，组里都有看门的 `/bin/sh`，主程序没了它读到生命线的结尾、杀掉整组。
//!
//! 跑的只是无害、自己会结束的 `sh -c 'sleep 30'`（顶层不是 `sleep`，前台照跑）：修坏了也在 30 秒里自己退出，不留进程。认
//! 命令照它的工作目录（Linux 上 `/proc/<号>/cwd` 是这一次的工作目录），不照名字，认不到别的测试、别人起的 `sleep`。别的系统
//! 没有 `/proc`（2026-11-27 帮手三十九）：照 `ps` 认窗口起的子孙，杀窗口以前记下，杀了以后看它们还在不在（`support/process.rs`）。

use std::path::Path;
use std::time::{Duration, Instant};

use crate::replies::{calls, says};
use crate::support::{Session, served, served_by};

/// 这个窗口起的进程，连同命令行：Linux 上是工作目录是 `work` 的（`/proc/<号>/cwd`），别的系统是窗口 `pid` 的子孙。
#[cfg(target_os = "linux")]
fn ours(_pid: u32, work: &Path) -> Vec<(u32, String)> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
            let cwd = std::fs::read_link(entry.path().join("cwd")).ok()?;
            if cwd != work {
                return None;
            }
            let line = std::fs::read(entry.path().join("cmdline")).ok()?;
            let line = String::from_utf8_lossy(&line).replace('\0', " ");
            Some((pid, line.trim().to_owned()))
        })
        .collect()
}

/// 同上，别的系统：窗口 `pid` 的子孙（`ps`）。
#[cfg(not(target_os = "linux"))]
fn ours(pid: u32, _work: &Path) -> Vec<(u32, String)> {
    crate::support::process::descendants(pid)
}

/// 杀了窗口以后，`before`（杀以前照 [`ours`] 记下的）里还留着的：Linux 上照工作目录重新找，别的系统看记下的还在不在。
#[cfg(target_os = "linux")]
fn left_over(_before: &[(u32, String)], work: &Path) -> Vec<(u32, String)> {
    ours(0, work)
}

/// 同上，别的系统。
#[cfg(not(target_os = "linux"))]
fn left_over(before: &[(u32, String)], _work: &Path) -> Vec<(u32, String)> {
    crate::support::process::still_running(before)
}

/// 等到工作目录里有一个 `sleep 30` 在跑，交回窗口的进程号。
fn wait_sleeping(session: &Session) -> u32 {
    let work = session.work();
    let pid = session.pid().expect("窗口有进程号");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ours(pid, &work).iter().any(|(_, l)| l.contains("sleep 30")) {
        assert!(
            Instant::now() < deadline,
            "30 秒内命令没跑起来：\n{}",
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    pid
}

/// `kill -9` 窗口，最多等 5 秒，交回还留在工作目录里的进程。
fn kill_window(pid: u32, work: &Path) -> Vec<(u32, String)> {
    let before = ours(pid, work);
    let killed = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .expect("跑得了 kill");
    assert!(killed.success(), "杀不了窗口 {pid}");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let left = left_over(&before, work);
        if left.is_empty() || Instant::now() >= deadline {
            return left;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_foreground_command_goes_when_the_window_is_killed() {
    let server = served(vec![
        calls(
            "shell",
            r#"{"command":"sh -c 'sleep 30'","description":"Hold"}"#,
        ),
        says(&["不会到这里。"]),
    ]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("跑一下");
    session.press_enter();
    let pid = wait_sleeping(&session);
    let left = kill_window(pid, &session.work());
    assert!(left.is_empty(), "窗口没了，前台的命令还在：{left:?}");
}

#[test]
fn a_command_moved_to_the_background_goes_when_the_window_is_killed() {
    // 到时（1 秒）不杀，挪到后台接着跑；挪过去以后再杀窗口。
    let server = served(vec![
        calls(
            "shell",
            r#"{"command":"sh -c 'sleep 30'","description":"Hold","timeout":1000}"#,
        ),
        says(&["挪到后台了。"]),
    ]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("跑一下");
    session.press_enter();
    session.wait_for("挪到后台了。", "到时挪到后台，她接着说");
    let pid = wait_sleeping(&session);
    let left = kill_window(pid, &session.work());
    assert!(left.is_empty(), "窗口没了，挪到后台的命令还在：{left:?}");
}

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 主会话派一个子代理；子代理跑一条前台命令。
fn delegate(body: &str) -> String {
    let tool = body.contains(r#""role":"tool""#);
    if body.contains(CHILD) {
        return if tool {
            says(&["child: done"])
        } else {
            calls(
                "shell",
                r#"{"command":"sh -c 'sleep 30'","description":"Hold"}"#,
            )
        };
    }
    if tool {
        says(&["派出去了。"])
    } else {
        calls(
            "subagent",
            r#"{"description":"Hold it","prompt":"Run the long command."}"#,
        )
    }
}

#[test]
fn a_subagents_foreground_command_goes_when_the_window_is_killed() {
    let base_url = served_by(delegate);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派个子代理");
    session.press_enter();
    let pid = wait_sleeping(&session);
    let left = kill_window(pid, &session.work());
    assert!(left.is_empty(), "窗口没了，子代理的命令还在：{left:?}");
}
