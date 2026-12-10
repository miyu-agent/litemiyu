//! 拿着会话的进程（`shellhook worker`）没了，前台要马上回来（2026-11-28 帮手八十六，另一个会话实测报来的 F5）：它另存的
//! 控制线原来不带 `CLOEXEC`，它起的每一个子孙都拿着，脱离了进程组的（`setsid … &`）比它活得久，它被 `kill -9` 以后前台还等着
//! 控制线关上，终端停在原始模式、`Ctrl+C` 不管用。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{say_probed, terminal};
use crate::cli::{Home, processes_with, serve, stream};
use crate::replies::{calls, says};

/// 命令行里带着 `all` 每一样的进程。
fn processes_with_all(all: &[&str]) -> Vec<u32> {
    let Some((first, rest)) = all.split_first() else {
        return Vec::new();
    };
    processes_with(first)
        .into_iter()
        .filter(|pid| {
            let args = std::process::Command::new("ps")
                .args(["-ww", "-o", "args=", "-p", &pid.to_string()])
                .output()
                .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
                .unwrap_or_default();
            rest.iter().all(|marker| args.contains(marker))
        })
        .collect()
}

/// 结束这些进程。
fn kill(pids: &[u32], signal: &str) {
    for pid in pids {
        drop(
            std::process::Command::new("kill")
                .args([signal, &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status(),
        );
    }
}

#[test]
fn a_killed_worker_lets_the_front_return_even_with_a_detached_descendant_alive() {
    if !crate::foreground::has("setsid") {
        eprintln!("机器上没有 setsid：没测");
        return;
    }
    let id = std::process::id();
    // 工具起的命令：先放一个脱离了进程组的 `sleep` 到后台（它活 45 秒），再在前台等着（前台干等的 `sleep` 工具不跑，用
    // `timeout … tail -f /dev/null`），这一轮一直在跑。
    let (away, fore) = (format!("sleep 45.{id}"), format!("timeout 600.{id}"));
    let command = format!("setsid {away} </dev/null >/dev/null 2>&1 & {fore} tail -f /dev/null");
    let arguments = serde_json::json!({ "command": command, "description": "起一个后台的东西🙂" });
    let server = serve(vec![
        stream(calls("shell", &arguments.to_string())),
        stream(says(&["不会到这里"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("cloexec");
    let killed: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let at = Arc::clone(&killed);
    let said = say_probed(
        &home,
        &home.work,
        (40, 120),
        ("起一个后台的东西中文🙂", &token, None),
        (&[], &[]),
        b"",
        |_, shown, _, _| {
            let running = super::real::within(Duration::from_secs(60), || {
                !processes_with(&away).is_empty() && !processes_with(&fore).is_empty()
            });
            assert!(running, "工具起的两个命令都在跑：{:?}", shown());
            let worker = processes_with_all(&["shellhook worker", &token]);
            assert_eq!(worker.len(), 1, "拿着会话的进程：{worker:?}");
            kill(&worker, "-KILL");
            *at.lock().expect("锁得上") = Some(Instant::now());
        },
    );
    let waited = killed.lock().expect("锁得上").map(|at| at.elapsed());
    kill(&processes_with(&fore), "-TERM");
    kill(&processes_with(&away), "-TERM");
    let waited = waited.expect("杀过了");
    assert!(
        waited < Duration::from_secs(15),
        "拿着会话的进程被 kill -9 以后前台 {waited:?} 才回来：{:?}",
        said.shown
    );
}
