//! shell 集成的 `say`（施工线 shellhook，SH-1）：照 shell 的脚本那样，在伪终端里把一句话从管道交给 `litemiyu shellhook say`。
//! 不起交互的 shell：脚本做的事只有「把话从标准输入交进来、带上这个终端的记号和放提前敲的字的文件」，这里用 `bash -c`
//! 照做（不用 `/bin/sh`，见 `say_probed`）。终端是测试自己开的伪终端，不碰人的终端。
//!
//! 从 litemiyu `02f0b081` 的 `crates/litemiyu/tests/pty/shellhook.rs` 搬来（阶段 3，P17），旧文件 1851 行超过门禁的 500 行，
//! 照先后切成五截。

mod carried;
mod closing;
mod front_job;
mod leftover;
mod links;
mod long_paths;
mod more;
mod named;
mod named_more;
mod old_bash;
mod rails;
mod real;
mod real_blank;
mod real_cases;
mod real_paste;
mod real_reports;
mod real_requeue;
mod replace_ask;
mod results;
mod send_now;
mod setup;
mod slash;
mod stay;
mod usable;
mod withdraw;
mod worker_gone;

use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lm2_testkit::{Piece, Reply};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};

use crate::cli::{Home, serve, stream, until, wait_child_in_pty};
use crate::replies::{calls, says};

/// 这个测试进程里的一个终端记号：进程号是测试进程的（活着，不会被当成退出了的 shell 清掉）。
fn terminal(name: &str) -> String {
    format!("{}-{name}", std::process::id())
}

/// 说完的样子。
struct Said {
    code: Option<i32>,
    /// 终端上印出来的。
    shown: String,
    /// 终端收到的原样的字节。
    raw: Vec<u8>,
}

impl Said {
    /// 终端照收到的字节画完以后，从上到下的每一行（行尾的空格去掉，末尾的空行去掉）。模拟的终端开得很高，什么都不会
    /// 滚出去：程序以为的高度是伪终端的那个，它往上回、往下清都是相对光标的，画出来和真终端的滚动历史加屏幕一样。
    fn lines(&self, cols: u16) -> Vec<String> {
        let mut terminal = vt100::Parser::new(1000, cols, 0);
        terminal.process(&self.raw);
        let text = terminal.screen().contents();
        let mut lines: Vec<String> = text
            .lines()
            .map(|line| line.trim_end().to_string())
            .collect();
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines
    }
}

/// 在伪终端里说一句：`cwd` 里跑，`extra` 是 `say` 后面另加的参数，`hook` 是脚本带的指纹（`None` 不带）；`during` 在程序
/// 跑着的时候拿到往终端里敲字的口子和到这时印出来的字。
fn say(
    home: &Home,
    cwd: &Path,
    what: (&str, &str, Option<&str>),
    extra: &[&str],
    during: impl FnOnce(&mut dyn Write, &dyn Fn() -> String),
) -> Said {
    say_sized(home, cwd, (40, 120), what, extra, during)
}

/// 同 [`say`]，伪终端开成 `rows` 行、`cols` 列。
fn say_sized(
    home: &Home,
    cwd: &Path,
    size: (u16, u16),
    what: (&str, &str, Option<&str>),
    extra: &[&str],
    during: impl FnOnce(&mut dyn Write, &dyn Fn() -> String),
) -> Said {
    say_with(home, cwd, size, what, (extra, &[]), during)
}

/// 同 [`say_sized`]，另外带几个环境变量（`more`）。
fn say_with(
    home: &Home,
    cwd: &Path,
    size: (u16, u16),
    said: (&str, &str, Option<&str>),
    more: (&[&str], &[(&str, &str)]),
    during: impl FnOnce(&mut dyn Write, &dyn Fn() -> String),
) -> Said {
    say_probed(home, cwd, size, said, more, b"", |keys, shown, _, _| {
        during(keys, shown);
    })
}

/// 同 [`say_with`]：起程序以前先往终端里敲好 `ahead`（人提前敲的字，程序起来时已经在终端的缓冲里）；`during` 另拿到改终端大小
/// 的口子（行、列，程序会收到 `SIGWINCH`）、看终端现在是不是照常把 `Ctrl+C` 当信号（`ISIG` 开着，前台不在原始模式）的口子。
fn say_probed(
    home: &Home,
    cwd: &Path,
    (rows, cols): (u16, u16),
    (message, token, hook): (&str, &str, Option<&str>),
    (extra, more): (&[&str], &[(&str, &str)]),
    ahead: &[u8],
    during: impl FnOnce(&mut dyn Write, &dyn Fn() -> String, &dyn Fn(u16, u16), &dyn Fn() -> bool),
) -> Said {
    let pty = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("开得了伪终端");
    let hook = hook.map_or_else(String::new, |hook| format!("--hook {hook}"));
    let script = format!(
        "printf '%s' \"$MESSAGE\" | \"$PROGRAM\" shellhook {hook} say --shell bash --shell-pid $$ --terminal {token} {}",
        extra.join(" ")
    );
    // 外面包的一层是 bash（同真用时集成跑在 bash 里），不是 `/bin/sh`：Debian、Ubuntu 的 `/bin/sh` 是 dash，按 `Ctrl+C` 时它自己
    // 也收到 `SIGINT`、当场被打死，量到的是 dash 死于信号，不是程序照惯例的 130；bash 等前台的子进程退了再看它是不是死于
    // 信号（CI-1，2026-12-10）。
    let mut command = CommandBuilder::new("/bin/bash");
    command.args(["-c", &script]);
    command.env_clear();
    command.cwd(cwd);
    for (key, value) in [
        // `SHELL`、`HOME` 钉住：不给的话 portable-pty 调 `getpwuid` 去查（见 `support.rs`）。
        ("SHELL", "/bin/bash"),
        ("PATH", "/usr/bin:/bin"),
        ("LANG", "zh_CN.UTF-8"),
        ("TERM", "xterm-256color"),
        ("LITEMIYU_TEST_KEY", "sk-test"),
        ("LITEMIYU_CATALOG_UPDATE", "false"),
        ("PROGRAM", env!("CARGO_BIN_EXE_litemiyu")),
        ("MESSAGE", message),
    ] {
        command.env(key, value);
    }
    command.env("LITEMIYU_HOME", &home.data);
    command.env("HOME", &home.home);
    for (key, value) in more {
        command.env(key, value);
    }
    let mut writer = pty.master.take_writer().expect("写得了");
    if !ahead.is_empty() {
        writer.write_all(ahead).expect("敲得进");
        writer.flush().expect("敲得进");
    }
    let child = pty.slave.spawn_command(command).expect("起得来");
    drop(pty.slave);
    let mut reader = pty.master.try_clone_reader().expect("读得了");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let into = Arc::clone(&seen);
    let screen = std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        while let Ok(count) = reader.read(&mut buffer) {
            if count == 0 {
                break;
            }
            into.lock()
                .expect("锁得上")
                .extend_from_slice(&buffer[..count]);
        }
    });
    let shown = || String::from_utf8_lossy(&seen.lock().expect("锁得上")).into_owned();
    let resize = |rows: u16, cols: u16| {
        pty.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("改得了大小");
    };
    let device = pty.master.tty_name();
    let signals_on = || closing::signals_on(device.as_deref());
    during(&mut writer, &shown, &resize, &signals_on);
    let code = wait_child_in_pty(child);
    drop(writer);
    drop(pty.master);
    screen.join().expect("读完了");
    let raw = seen.lock().expect("锁得上").clone();
    Said {
        code,
        shown: shown(),
        raw,
    }
}

/// 回答中间的几段（照 `says` 的写法，不带收尾的那两条）。
fn says_part(pieces: &[&str]) -> String {
    let whole = says(pieces);
    let end = whole
        .rfind("data: {\"choices\":[{\"index\":0,\"delta\":{},")
        .expect("有收尾的那一条");
    whole[..end].to_string()
}

/// 什么都不敲。
fn nothing(_: &mut dyn Write, _: &dyn Fn() -> String) {}

/// 回答分两截、中间停一会儿的一份：前一截印出来以后测试有空往终端里敲字。
fn slow(first: &str, second: &str) -> Reply {
    let body = says(&[first, second]);
    let cut = body
        .find(second)
        .map_or(0, |at| body[..at].rfind("data:").unwrap_or(0));
    Reply::stream(vec![
        Piece::Bytes(body.as_bytes()[..cut].to_vec()),
        Piece::Wait(Duration::from_millis(1500)),
        Piece::Bytes(body.as_bytes()[cut..].to_vec()),
    ])
}

#[test]
fn a_sentence_is_answered_in_the_terminal_and_each_terminal_keeps_its_own_session() {
    let server = serve(vec![
        stream(says(&["第一句的回答"])),
        stream(says(&["第二句的回答"])),
        stream(says(&["别的终端的回答"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let (one, two) = (terminal("one"), terminal("two"));
    // 退出了的 shell 留下的记录（进程号不存在）：下一次说话时清掉。
    let records = crate::support::paths::Paths::under(&home.data)
        .state
        .join("shellhook");
    std::fs::create_dir_all(&records).expect("建得了");
    std::fs::write(records.join("999999999-gone"), "x\n").expect("写得进");

    let said = say(&home, &home.work, ("第一句", &one, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    // 看终端画完以后留在屏幕上的，不看中间哪一帧出现过：回答留着（新开的会话刚拿到编号时不许把它当成「换了会话」
    // 而不印，2026-11-23 出过）。
    let lines = said.lines(120);
    assert!(
        lines.iter().any(|line| line.contains("第一句的回答")),
        "{lines:#?}"
    );
    assert_eq!(home.sessions().len(), 1);
    assert!(
        !records.join("999999999-gone").exists(),
        "退出了的 shell 的记录清掉了"
    );
    assert!(records.join(&one).is_file(), "这个终端的会话记下了");

    // 同一个终端再说一句：接着同一个会话；人 `cd` 过，这一句在新的目录里办。
    let elsewhere = home.home.join("别处");
    std::fs::create_dir_all(&elsewhere).expect("建得了");
    let said = say(&home, &elsewhere, ("第二句", &one, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(
        lines.iter().any(|line| line.contains("第二句的回答")),
        "{lines:#?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("第一句的回答")),
        "接着说的时候不把以前的几轮再印一遍：{lines:#?}"
    );
    assert_eq!(home.sessions().len(), 1, "没有另开会话");
    let talks = server.talks();
    assert_eq!(talks.len(), 2);
    assert!(
        talks[1].contains("第一句的回答") && talks[1].contains("第二句"),
        "第二次请求带着第一轮：{}",
        talks[1]
    );
    assert!(
        talks[1].contains(&*elsewhere.to_string_lossy()) && !talks[0].contains("别处"),
        "换了目录，模型知道：{}",
        talks[1]
    );

    // 别的终端：另一个会话（坑 P11）。
    let said = say(
        &home,
        &home.work,
        ("别的终端说的", &two, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert_eq!(home.sessions().len(), 2);
    assert!(
        !server.talks()[2].contains("第一句"),
        "别的终端的话不在这个会话里"
    );
}

#[test]
fn what_is_typed_during_the_answer_goes_back_to_the_command_line() {
    // 坑 S13、P8、P9：答话的时候敲的字画在回答下面的输入那一行；没按回车的，答完写进 `--leftover` 的文件，脚本放回命令行。
    let server = serve(vec![slow("前半截", "后半截")]);
    let home = Home::new(Some(&server.base_url));
    let leftover = home.work.join("leftover");
    let said = say(
        &home,
        &home.work,
        ("说慢一点", &terminal("typed"), None),
        &["--leftover", &leftover.to_string_lossy()],
        |keys, shown| {
            until("前半截印出来了", || shown().contains("前半截"));
            // 敲几个字、退格改一个、往左挪两格再插一个字（照全屏输入框的编辑）。
            keys.write_all(
                "git stx\u{7f}aus 状态\u{1b}[D\u{1b}[D\u{1b}[D\u{1b}[D\u{1b}[Dt".as_bytes(),
            )
            .expect("敲得进");
            keys.flush().expect("敲得进");
            until("敲的字画在输入那一行", || {
                shown().contains("git stat")
            });
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(said.shown.contains("后半截"), "{:?}", said.shown);
    assert_eq!(
        std::fs::read_to_string(&leftover).expect("写了"),
        "git status 状态"
    );
    assert_eq!(server.talks().len(), 1, "没按回车的不发");
    // 答完以后屏幕上不留输入那一行：它回到 shell 的命令行上了。
    let lines = said.lines(120);
    assert!(
        !lines.iter().any(|line| line.contains("git stat")),
        "{lines:#?}"
    );
}

#[test]
fn enter_during_the_answer_interjects_and_the_model_hears_it() {
    // 答话的时候回车是插话：这一句排着，AI 下一次请求时听到。
    let server = serve(vec![
        slow("前半截", "后半截"),
        stream(says(&["听到了插的话"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let leftover = home.work.join("leftover");
    let said = say(
        &home,
        &home.work,
        ("说慢一点", &terminal("interject"), None),
        &["--leftover", &leftover.to_string_lossy()],
        |keys, shown| {
            until("前半截印出来了", || shown().contains("前半截"));
            keys.write_all("顺便看看日期\r".as_bytes()).expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "插的话另开了一次请求");
    assert!(talks[1].contains("顺便看看日期"), "{}", talks[1]);
    let lines = said.lines(120);
    let at = |needle: &str| {
        lines
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("屏幕上有「{needle}」：{lines:#?}"))
    };
    assert!(at("后半截") < at("顺便看看日期"), "{lines:#?}");
    assert!(at("顺便看看日期") < at("听到了插的话"), "{lines:#?}");
    assert!(!leftover.exists(), "发出去了的不回到命令行");
    assert_eq!(home.sessions().len(), 1);
}

#[test]
fn a_question_opens_the_drawer_in_the_shell_and_the_answer_reaches_the_model() {
    let asked = r#"{"questions":[{"question":"用哪种颜色？","header":"颜色","options":[{"label":"紫色"},{"label":"绿色"}]}]}"#;
    let server = serve(vec![
        stream(calls("ask_user", asked)),
        stream(says(&["好，用紫色。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let said = say(
        &home,
        &home.work,
        ("挑个颜色", &terminal("ask"), None),
        &[],
        |keys, shown| {
            until("提问的抽屉", || {
                let shown = shown();
                shown.contains("用哪种颜色？") && shown.contains("紫色")
            });
            keys.write_all(b"1").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let talks = server.talks();
    assert_eq!(talks.len(), 2);
    assert!(talks[1].contains("紫色"), "答的交回给模型：{}", talks[1]);
    assert!(said.shown.contains("好，用紫色。"), "{:?}", said.shown);
}

#[test]
fn ctrl_c_interrupts_the_turn_and_the_prompt_comes_back() {
    let server = serve(vec![Reply::stream(vec![
        Piece::Bytes(says(&["开了个头"]).into_bytes()[..40].to_vec()),
        Piece::Stall,
    ])]);
    let home = Home::new(Some(&server.base_url));
    let leftover = home.work.join("leftover");
    let said = say(
        &home,
        &home.work,
        ("说个没完", &terminal("stop"), None),
        &["--leftover", &leftover.to_string_lossy()],
        |keys, _| {
            until("请求发出去了", || !server.talks().is_empty());
            std::thread::sleep(Duration::from_millis(300));
            keys.write_all(b"\x03").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(3), "被打断的退出码同 ask：{:?}", said.shown);
    assert!(said.shown.contains("已中断"), "{:?}", said.shown);
    assert!(!leftover.exists(), "`Ctrl+C` 不算提前敲的字");
}

#[test]
fn control_sequences_in_the_answer_do_not_reach_the_terminal() {
    // 审计 2026-11-18 #064：在 shell 里说话，回答印在终端上，控制序列照样要洗掉。
    let server = serve(vec![stream(says(&["前面 \u{1b}]52;c;QVVESVQ=\u{7} 后面"]))]);
    let home = Home::new(Some(&server.base_url));
    let said = say(
        &home,
        &home.work,
        ("说一句", &terminal("wash"), None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(
        said.shown.contains("前面") && said.shown.contains("后面"),
        "{:?}",
        said.shown
    );
    assert!(!said.shown.contains("\u{1b}]52"), "{:?}", said.shown);
}
