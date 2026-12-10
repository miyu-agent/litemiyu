//! `litemiyu ask` 收到信号以后的收尾带期限（2026-11-27 帮手四十七）：刷盘、写 `meta.json` 卡住了也照
//! 期限退（这一步以前 `session.sync()`、`save_meta()` 不带上限，盘卡住就一直不退）；SIGHUP 照 SIGTERM 收尾（这一步以前没接，
//! 照系统默认当场结束，同旧版）。卡住落盘照 `quit_signals.rs`：会话目录里的 `meta.json` 换成一个同名的命名管道（收尾时原地盖写它）。

use std::process::Stdio;

use lm2_testkit::{Piece, Reply};

use crate::cli::{Home, json, serve, until, wait};

/// 起 `ask`，等它停在一个不回的请求上，交回子进程和会话目录。
fn stalled(home: &Home) -> (std::process::Child, std::path::PathBuf) {
    let mut command = home.command(&["ask", "--format", "jsonl", "说一句"]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = command.spawn().expect("起得来");
    let sessions = home.data.join("data").join("sessions");
    let find = || {
        std::fs::read_dir(&sessions).ok().and_then(|d| {
            d.flatten()
                .map(|e| e.path())
                .find(|p| p.join("meta.json").exists())
        })
    };
    until("会话目录有了", || find().is_some());
    (child, find().expect("有会话目录"))
}

fn kill(child: &std::process::Child, signal: &str) {
    let sent = std::process::Command::new("kill")
        .args([signal, &child.id().to_string()])
        .status()
        .expect("kill 跑得了");
    assert!(sent.success());
}

#[test]
fn ask_does_not_wait_for_a_stuck_disk_after_sigterm() {
    let server = serve(vec![Reply::stream(vec![Piece::Stall])]);
    let home = Home::new(Some(&server.base_url));
    let (child, dir) = stalled(&home);
    until("停在请求上", || !server.talks().is_empty());
    std::fs::remove_file(dir.join("meta.json")).expect("删得掉 meta.json");
    let made = std::process::Command::new("mkfifo")
        .arg(dir.join("meta.json"))
        .status()
        .expect("mkfifo 跑得了");
    assert!(made.success());
    kill(&child, "-TERM");
    let out = wait(child);
    assert_eq!(out.code, Some(3), "{out:?}");
    // 没人读过那个管道：是到点退的。
    assert!(!dir.join("meta.json").is_file(), "管道还是管道");
}

#[test]
fn ask_closes_up_on_sighup_like_sigterm() {
    let server = serve(vec![Reply::stream(vec![Piece::Stall])]);
    let home = Home::new(Some(&server.base_url));
    let (child, dir) = stalled(&home);
    until("停在请求上", || !server.talks().is_empty());
    kill(&child, "-HUP");
    let out = wait(child);
    assert_eq!(out.code, Some(3), "{out:?}");
    let done = json(out.stdout.lines().last().expect("有收尾那一行"));
    assert_eq!(done["reason"], "interrupted");
    let log = std::fs::read_dir(&dir)
        .expect("读得了会话目录")
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .expect("有日志");
    let text = std::fs::read_to_string(log).expect("读得了日志");
    assert!(text.ends_with('\n'), "日志最后一行完整");
}
