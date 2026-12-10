//! 命令起在新的会话里以后（2026-11-27 帮手五十九，`lm2-core/src/tools/shell/alone.rs`），整组结束的几条路照旧：打断（两下 `Esc`）、
//! 开头是 `sleep` 的到时限被杀、命令退出以后它放到后台的孙进程、后台命令的孙进程、程序收到 `SIGTERM` 退出时还在跑的后台命令，
//! 都跟着没；孙进程自己 `setsid` 跑掉的，原来就不在命令那一组里、不跟着没，现在也一样（`lifeline.rs` 管 `kill -9`，`jobs_reopen.rs`
//! 管重开以后认得出，`quit_signals.rs` 管 `SIGHUP` 时的前台命令）。
//!
//! 跑的只是无害、自己会结束的 `sleep`（30 秒以内自己退出，修坏了也不留进程）。认命令照它的工作目录（Linux 上
//! `/proc/<号>/cwd`），别的系统照 `ps` 认窗口的子孙，再加上组号是其中一个的进程（父进程退出以后被系统收养的孙进程，
//! `support::process::kin`）。

use std::path::Path;
use std::time::{Duration, Instant};

use crate::replies::{calls, says};
use crate::support::{Session, served};

/// 这个窗口起的进程，连同命令行（同 `lifeline.rs` 的 `ours`）。
#[cfg(target_os = "linux")]
pub(crate) fn ours(_pid: u32, work: &Path) -> Vec<(u32, String)> {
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

/// 同上，别的系统：窗口 `pid` 的子孙，连同被系统收养、组号还是命令的孙进程（`ps`，`support::process::kin`）。
#[cfg(not(target_os = "linux"))]
pub(crate) fn ours(pid: u32, _work: &Path) -> Vec<(u32, String)> {
    crate::support::process::kin(pid)
}

/// 工作目录里在跑的 `sleep 2x`（不算窗口自己，也不算等信号的 `sleep 0.1`）。
fn sleeps(session: &Session) -> Vec<(u32, String)> {
    let pid = session.pid().expect("窗口有进程号");
    ours(pid, &session.work())
        .into_iter()
        .filter(|(p, l)| *p != pid && l.contains("sleep 2"))
        .collect()
}

/// 等到有 `n` 个 `sleep 2x` 在跑（30 秒以内），交回它们。
fn wait_sleeping(session: &Session, n: usize) -> Vec<(u32, String)> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let found = sleeps(session);
        if found.len() >= n {
            return found;
        }
        assert!(
            Instant::now() < deadline,
            "30 秒内没有 {n} 个 sleep：{found:?}\n{}",
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `pid` 还在不在（僵尸算不在）。
pub(crate) fn alive(pid: u32) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .ok();
    out.is_some_and(|o| {
        let stat = String::from_utf8_lossy(&o.stdout).trim().to_owned();
        !stat.is_empty() && !stat.starts_with('Z')
    })
}

/// 等 `pids` 都没了（5 秒以内），交回还在的。
fn gone(pids: &[(u32, String)]) -> Vec<(u32, String)> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let left: Vec<_> = pids.iter().filter(|(p, _)| alive(*p)).cloned().collect();
        if left.is_empty() || Instant::now() >= deadline {
            return left;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 起窗口，说一句，模型调 `shell`（参数 `arguments`），之后照先后回 `then`。假服务器跟着交回，放掉了就不回了。
fn run(arguments: &str, then: Vec<String>) -> (Session, crate::support::Served) {
    let mut bodies = vec![calls("shell", arguments)];
    bodies.extend(then);
    let server = served(bodies);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("跑一下");
    session.press_enter();
    (session, server)
}

#[test]
fn two_escapes_end_the_command_and_its_grandchild() {
    let (session, _server) = run(
        r#"{"command":"sh -c 'sleep 21 & sleep 22'","description":"Hold"}"#,
        vec![says(&["不会到这里。"])],
    );
    let found = wait_sleeping(&session, 2);
    // `Esc` 后面紧跟的键会和它读成一个组合键：等头一下的提示出来再按第二下（同 `esc_count.rs`）。
    session.press(b"\x1b");
    session.wait_for("再按一次 Esc 中断", "头一下只提示");
    session.press(b"\x1b");
    session.wait_for("已中断", "第二下打断");
    let left = gone(&found);
    assert!(left.is_empty(), "打断了，命令还在：{left:?}");
}

#[test]
fn a_command_led_by_sleep_is_ended_at_its_timeout_with_its_grandchild() {
    let (session, _server) = run(
        r#"{"command":"sleep 1; sh -c 'sleep 23 & sleep 24'","description":"Hold","timeout":2000}"#,
        vec![says(&["时限到了。"])],
    );
    let found = wait_sleeping(&session, 2);
    session.wait_for("时限到了。", "到时限杀掉以后她接着说");
    let left = gone(&found);
    assert!(left.is_empty(), "到了时限，命令还在：{left:?}");
}

#[test]
fn what_a_finished_command_left_running_goes_with_it() {
    for background in [false, true] {
        let mut arguments = serde_json::json!({
            "command": "sh -c 'sleep 25 &'; until [ -e go ]; do sleep 0.1; done; echo LEFT",
            "description": "Leave",
        });
        let mut then = vec![says(&["做完了。"])];
        if background {
            arguments["run_in_background"] = true.into();
            then.insert(0, says(&["放到后台了。"]));
        }
        let (session, _server) = run(&arguments.to_string(), then);
        let found = wait_sleeping(&session, 1);
        // 看到孙进程以后才让命令做完（负载下 0.5 秒不够看到它）。
        std::fs::write(session.work().join("go"), "").expect("写得进");
        session.wait_for(
            "做完了。",
            &format!("后台 {background}：命令做完以后她接着说"),
        );
        let left = gone(&found);
        assert!(
            left.is_empty(),
            "后台 {background}：命令做完了，它放到后台的还在：{left:?}"
        );
    }
}

#[test]
fn quitting_ends_the_background_commands() {
    let (session, _server) = run(
        r#"{"command":"sh -c 'sleep 26'","description":"Hold","run_in_background":true}"#,
        vec![says(&["放到后台了。"])],
    );
    session.wait_for("放到后台了。", "放到后台以后她接着说");
    let found = wait_sleeping(&session, 1);
    let pid = session.pid().expect("窗口有进程号");
    let pid = rustix::process::Pid::from_raw(i32::try_from(pid).expect("进程号")).expect("不是 0");
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).expect("发得了 SIGTERM");
    let left = gone(&found);
    assert!(left.is_empty(), "程序退出了，后台命令还在：{left:?}");
}

/// 孙进程自己 `setsid` 跑掉的（Linux 的 `setsid` 小工具；没有的不测）：不在命令那一组里，命令做完时不跟着没，第二层以前也是这样。
/// 测试自己杀掉它。
#[test]
fn a_grandchild_that_leaves_with_setsid_is_left_alone_as_before() {
    if !crate::foreground::has("setsid") {
        return;
    }
    let (session, _server) = run(
        r#"{"command":"setsid sleep 27 </dev/null >/dev/null 2>&1 & until [ -e go ]; do sleep 0.1; done; echo LEFT","description":"Leave"}"#,
        vec![says(&["做完了。"])],
    );
    let found = wait_sleeping(&session, 1);
    std::fs::write(session.work().join("go"), "").expect("写得进");
    session.wait_for("做完了。", "命令做完以后她接着说");
    std::thread::sleep(Duration::from_millis(500));
    let left: Vec<_> = found.iter().filter(|(p, _)| alive(*p)).cloned().collect();
    for (pid, _) in &found {
        if let Some(pid) = i32::try_from(*pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
    assert_eq!(left.len(), 1, "setsid 跑掉的孙进程照旧留着：{found:?}");
}
