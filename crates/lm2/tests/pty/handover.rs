//! 留在一个窗口后台的会话被别的窗口直接打开（阶段 3 P5，用户文档 `sessions.md`；新写的，旧程序没有这一条伪终端测试）：第一个
//! 窗口里她跑着一条要几秒的命令时 `/new`，会话留在后台；第二个窗口从 `/sessions` 打开它，第一个窗口放手，正文多一行
//! `已暂停，重新打开后继续`，那一轮在第二个窗口里接着做完。第一个窗口正显示着的不放，第二个窗口照旧说开在别的窗口里。
//!
//! 命令只跑无害、自己会结束的 `sh -c 'sleep 4'`（顶层不是 `sleep`，前台照跑）。

use crate::replies::{calls, says};
use crate::support::{Session, served_by};

/// 第一次请求调那条慢命令，看到结果（不管成没成）说一句。
fn slow(body: &str) -> String {
    if body.contains(r#""role":"tool""#) {
        says(&["命令跑完了。"])
    } else {
        calls(
            "shell",
            r#"{"command":"sh -c 'sleep 4; echo slept'","description":"Slow"}"#,
        )
    }
}

#[test]
fn a_session_left_running_in_one_window_is_taken_over_by_another() {
    let base_url = served_by(slow);
    let first = Session::start(&base_url, &[]);
    first.wait_for("❯", "输入框");
    first.type_text("跑一下");
    first.press_enter();
    first.wait_for("Slow", "命令跑起来了");
    first.type_text("/new");
    first.press_enter();
    first.wait_until("回到首页，那个会话留在后台", |s| {
        !s.screen().contains("跑一下")
    });
    let second = first.another(&[]);
    second.wait_for("❯", "输入框");
    second.type_text("/sessions");
    second.press_enter();
    second.wait_for("跑一下", "列表里有它");
    second.press_enter();
    second.wait_for(
        "已暂停，重新打开后继续",
        "第一个窗口放手了，那一轮照「重启了」收",
    );
    second.wait_for("命令跑完了。", "那一轮在这个窗口里接着做完");
}

#[test]
fn a_session_shown_in_its_window_is_not_handed_over() {
    let base_url = served_by(slow);
    let first = Session::start(&base_url, &[]);
    first.wait_for("❯", "输入框");
    first.type_text("跑一下");
    first.press_enter();
    first.wait_for("Slow", "命令跑起来了");
    let second = first.another(&[]);
    second.wait_for("❯", "输入框");
    second.type_text("/sessions");
    second.press_enter();
    second.wait_for("跑一下", "列表里有它");
    second.press_enter();
    second.wait_for("此会话已在其他窗口打开", "正显示着的不放");
    first.wait_for("命令跑完了。", "第一个窗口里照旧做完");
}

fn fine(_: &str) -> String {
    says(&["好。"])
}

/// 锁一时被别的进程占着（2026-11-27 帮手五十六：这里用一个带着锁文件描述符、1 秒后退出的子进程演，同全屏起命令时子进程到
/// `exec` 以前带着的副本，只是更久），打开的这一边走接管那一路、寄了一封「请放手」：锁放开、打开以后，这个窗口不会照自己寄的
/// 那封把刚打开的会话放掉，收件目录里也不留那封。
#[test]
fn a_session_opened_after_a_brief_foreign_hold_keeps_running_and_leaves_no_letter() {
    let base_url = served_by(fine);
    let first = Session::start(&base_url, &[]);
    first.wait_for("❯", "输入框");
    first.type_text("说一句");
    first.press_enter();
    first.wait_for("好。", "答完");
    first.press(b"\x04");
    assert!(first.wait_exit(), "Ctrl+D 好好退出");
    let sessions = crate::support::paths::Paths::under(first.data()).sessions();
    let dir = std::fs::read_dir(&sessions)
        .expect("有会话目录")
        .flatten()
        .map(|e| e.path())
        .find(|p| p.join("meta.json").exists())
        .expect("有会话");
    let lock = || {
        std::fs::OpenOptions::new()
            .write(true)
            .open(dir.join("lock"))
            .expect("打得开锁文件")
    };
    let held = lock();
    held.try_lock().expect("没人开着");
    let mut holder = std::process::Command::new("sleep")
        .arg("1")
        .stdin(std::process::Stdio::from(held))
        .spawn()
        .expect("起得了 sleep");
    let second = first.another(&[]);
    second.wait_for("❯", "输入框");
    second.type_text("/sessions");
    second.press_enter();
    second.wait_for("说一句", "列表里有它");
    second.press_enter();
    let _ = holder.wait();
    second.wait_until("打开了、锁在这个窗口手里", |_| {
        matches!(lock().try_lock(), Err(std::fs::TryLockError::WouldBlock))
    });
    // 收件的线程要是照那封信放手，会在这之后很快放开锁。
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(
        matches!(lock().try_lock(), Err(std::fs::TryLockError::WouldBlock)),
        "刚打开的会话被自己寄的信放掉了：\n{}",
        second.screen()
    );
    let letters: Vec<_> = std::fs::read_dir(dir.join("inbox"))
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(
        !letters
            .iter()
            .any(|n| n.to_string_lossy().ends_with(".json")),
        "收件目录里留着信：{letters:?}"
    );
    second.type_text("再说一句");
    second.press_enter();
    second.wait_until("接着说得了", |s| {
        s.screen().matches("好。").count() >= 2
    });
}
