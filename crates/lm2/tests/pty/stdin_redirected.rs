//! 标准输入不是终端时全屏界面照样能用（2026-11-27 帮手三十九，阶段 4：别的平台上和旧版对齐）：
//! 标准输入接 `/dev/null`、接一个没人写也没关上的管道、接一个已经关上的管道，三种都起得来、能打字、能说一句，闲着不花 CPU。
//!
//! 原来读按键读的是另开的 `/dev/tty`、等的却是标准输入：接 `/dev/null` 的一直有得读，读按键的线程空转、占满一个核；接管道的
//! 等不到按键（输入框不动）；管道那一头关了的当场当成终端挂断、退出。发行版 2026.11.2 也是这样（crossterm 那一路同一个等法）。
//! macOS 上 `poll` 等不了 `/dev/tty`，原来是一起来就退出，这里照设备名开真的终端（`term/terminal.rs` 的 `input`）。
//!
//! 管道用命名管道造：`<>` 读写地打开的那一个自己就是写的一头，一直没有字也不会读到结尾；先让后台的 `:` 打开写的一头再关上
//! 的那一个，打开以后马上读到结尾。命名管道放在这一次的临时目录里（`..`），用完跟着删。

use std::time::{Duration, Instant};

use crate::replies::says;
use crate::support::{Options, Session, served_by};

fn hello(_body: &str) -> String {
    says(&["好的。"])
}

/// 屏幕连着 1 秒没有新的字节为止（至多 20 秒）。
fn settle(session: &Session) {
    let end = Instant::now() + Duration::from_secs(20);
    let mut seen = session.written();
    let mut since = Instant::now();
    while since.elapsed() < Duration::from_secs(1) {
        assert!(Instant::now() < end, "屏幕 20 秒里一直在写，静不下来");
        std::thread::sleep(Duration::from_millis(50));
        let now = session.written();
        if now != seen {
            seen = now;
            since = Instant::now();
        }
    }
}

/// 标准输入照 `script` 接（[`Options::stdin`]）起来：画出输入框，闲 2 秒不花 CPU，打一句、看它上了输入框，回车、等回答。
fn talks_with_stdin(script: &'static str, what: &str) {
    let base_url = served_by(hello);
    let options = Options {
        stdin: Some(script),
        ..Options::default()
    };
    let session = Session::start_with(&base_url, &[], &options);
    session.wait_for("❯", &format!("{what}：输入框"));
    settle(&session);
    let pid = session.pid().expect("有进程号");
    let cpu = crate::support::process::cpu_centis(pid).expect("进程还在");
    std::thread::sleep(Duration::from_secs(2));
    let spent = crate::support::process::cpu_centis(pid).expect("进程还在") - cpu;
    assert_eq!(
        spent, 0,
        "{what}：闲着的 2 秒里花了 {spent} 个百分之一秒的 CPU（读按键的线程在空转）"
    );
    session.type_text("你好呀");
    session.wait_for("你好呀", &format!("{what}：打的字上了输入框"));
    session.press_enter();
    session.wait_for("好的。", &format!("{what}：回答"));
}

#[test]
fn with_stdin_from_dev_null_the_window_works_and_stays_quiet() {
    talks_with_stdin(r#"exec "$0" "$@" </dev/null"#, "接 /dev/null");
}

#[test]
fn with_stdin_from_a_pipe_nobody_writes_the_window_works() {
    talks_with_stdin(
        r#"mkfifo ../stdin.fifo && exec "$0" "$@" <>../stdin.fifo"#,
        "接没人写的管道",
    );
}

#[test]
fn with_stdin_from_a_closed_pipe_the_window_works() {
    talks_with_stdin(
        r#"mkfifo ../stdin.fifo && (: >../stdin.fifo &) && exec "$0" "$@" <../stdin.fifo"#,
        "接关上的管道",
    );
}
