//! 外部编辑器改了终端模式、没还原就结束（2026-11-28 帮手七十九，LM-11）：程序退出以后终端要回到起来以前的样子。原来每次让出
//! 终端回来进原始模式时都把当时的模式记成「原样」，编辑器被 `kill -9`、被 `SIGTERM` 以默认动作结束时留下的原始模式就成了原样，
//! 退出以后回显、行编辑、信号键、输出处理全关着。
//!
//! 程序由一段 `/bin/sh` 起（[`WRAP`]，同 `quit_signals.rs`）：起程序以前、程序退出以后各用 `stty -g` 记一份伪终端的全部模式，
//! 退出码写进临时目录，再换成一个 `sleep` 拿着伪终端。两份逐字比。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::support::{Options, Session, served};

/// 起程序的那一段 `sh`：程序是 `$0`，命令行是 `"$@"`。
const WRAP: &str = "stty -g > ../modes-before; \"$0\" \"$@\"; echo $? > ../exit-code; \
                    stty -g > ../modes-after; exec sleep 60";

/// 等程序退出最多多久（机器忙的时候也不误报）。
const EXIT_WAIT: Duration = Duration::from_secs(30);

/// 照 `editor` 起一个窗口，等到输入框；交回窗口、程序本身的进程号。
fn launch(editor: &'static str) -> (Session, u32, crate::support::Served) {
    let server = served(Vec::new());
    let options = Options {
        stdin: Some(WRAP),
        env: vec![("VISUAL", editor)],
        ..Options::default()
    };
    let session = Session::launch_with(
        Some(&crate::cli::config(&server.base_url)),
        &[],
        &[],
        &options,
    );
    session.wait_for("❯", "输入框");
    let sh = session.pid().expect("窗口有进程号");
    let pid = crate::support::process::table()
        .into_iter()
        .find(|(_, parent, line)| *parent == sh && line.contains("litemiyu"))
        .map(|(pid, _, _)| pid)
        .expect("找得到 sh 起的程序");
    (session, pid, server)
}

/// 临时目录里 `name` 那个文件写完了（末尾有换行）的内容；[`EXIT_WAIT`] 内没写完的报。
fn written(session: &Session, name: &str) -> String {
    let file: PathBuf = session.work().join("..").join(name);
    let deadline = Instant::now() + EXIT_WAIT;
    loop {
        if let Ok(text) = std::fs::read_to_string(&file)
            && text.ends_with('\n')
        {
            return text.trim().to_string();
        }
        assert!(
            Instant::now() < deadline,
            "{EXIT_WAIT:?} 内没写下 {name}：\n{}",
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// macOS（BSD 的终端）每次打开行缓冲（`ICANON`）时内核自己置上 `PENDIN`（`lflag` 的 `0x20000000`：「下一次读时把还没读的输入重打
/// 一遍」），下一次读就清掉；谁设的模式都一样（`stty raw; stty -raw; stty -g` 也带着它），不是程序留下的。比以前把这一位去掉，
/// 别的位、别的栏照旧逐字比。Linux 上原样交回。
fn settled(modes: &str) -> String {
    if !cfg!(target_os = "macos") {
        return modes.to_owned();
    }
    const PENDIN: u64 = 0x2000_0000;
    modes
        .split(':')
        .map(|field| match field.strip_prefix("lflag=") {
            Some(hex) => match u64::from_str_radix(hex, 16) {
                Ok(bits) => format!("lflag={:x}", bits & !PENDIN),
                Err(_) => field.to_owned(),
            },
            None => field.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(":")
}

/// 退出以后伪终端的模式和起来以前逐字一样（`stty -g`；macOS 上不算内核自己置的 `PENDIN`，[`settled`]）。
fn same_modes_after_exit(session: &Session, what: &str) {
    let before = settled(&written(session, "modes-before"));
    let after = settled(&written(session, "modes-after"));
    assert_eq!(
        after, before,
        "{what}：退出以后终端的模式和起来以前不一样（之前 {before}，之后 {after}）"
    );
}

/// 编辑器（包它的那一层 `sh`）开着：程序下面有 `sleep 4711`。
fn editor_open(pid: u32) -> bool {
    crate::support::process::descendants(pid)
        .iter()
        .any(|(_, line)| line.contains("sleep 4711"))
}

/// 按 `Ctrl+G`，等编辑器结束、程序收回终端（收回时清一次屏，`terminal.rs` 的 `edit`）；再打 `/exit` 回车退出。交回退出码。
fn edit_then_exit(session: &Session) -> String {
    let before = session.raw().len();
    session.press(b"\x07");
    let deadline = Instant::now() + EXIT_WAIT;
    while !crate::support::contains(session.raw().get(before..).unwrap_or_default(), b"\x1b[2J") {
        assert!(
            Instant::now() < deadline,
            "没等到收回终端：\n{}",
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // 回来以后照常能打字（读按键的接着读，字一个个进框）。
    session.type_text("/exit");
    session.wait_for("❯ /exit", "回来以后照常打字");
    session.press_enter();
    written(session, "exit-code")
}

#[test]
fn an_editor_killed_after_setting_raw_mode_leaves_the_terminal_as_it_was() {
    // 编辑器把终端设成原始模式、不回显，接着被 `kill -9`（崩了的编辑器一样，什么都来不及还原）。草稿里有中文、表情。
    let (session, _pid, _server) = launch("stty raw -echo; kill -9 $$; :");
    session.type_text("草稿🙂");
    session.wait_for("❯ 草稿🙂", "打的字");
    // 输入框里有字时 `/exit` 接在后面不成命令：先清掉（`Ctrl+G` 取不回来的照原样留着，见 `editor_keep.rs`）。
    session.press(b"\x7f\x7f\x7f");
    session.wait_until("输入框空了", |s| !s.screen().contains("草稿"));
    assert_eq!(edit_then_exit(&session), "0", "正常退出");
    same_modes_after_exit(&session, "编辑器被 kill -9");
}

#[test]
fn a_sigterm_while_the_raw_mode_editor_is_open_leaves_the_terminal_as_it_was() {
    // 编辑器设了原始模式、一直开着；这时给程序发 `SIGTERM`：程序叫编辑器结束（照 `SIGTERM` 的默认动作结束，不还原），再退出。
    let (session, pid, _server) = launch("stty raw -echo; exec sleep 4711; :");
    session.press(b"\x07");
    let deadline = Instant::now() + EXIT_WAIT;
    while !editor_open(pid) {
        assert!(Instant::now() < deadline, "编辑器没起来");
        std::thread::sleep(Duration::from_millis(20));
    }
    let sent = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("跑得了 kill");
    assert!(sent.success(), "发不了 SIGTERM");
    assert_eq!(written(&session, "exit-code"), "143", "照收到 SIGTERM 退出");
    same_modes_after_exit(&session, "编辑器开着时收到 SIGTERM");
}

#[test]
fn an_editor_that_restores_its_modes_changes_nothing() {
    // 对照：编辑器改了模式、自己还原了再退。
    let (session, _pid, _server) = launch("old=$(stty -g); stty raw -echo; stty \"$old\"; :");
    assert_eq!(edit_then_exit(&session), "0", "正常退出");
    same_modes_after_exit(&session, "编辑器自己还原了");
}
