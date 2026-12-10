//! ZT-1：构建时压起来的文字（命令行的帮助和不常用的几句、设置页的字和配置项的说明，`lm2_core::packed`）只在用到时解开。
//! 平常聊天的那条路（起来、说话、出字、调工具）一次都不解：全屏界面、`ask` 走一遍带工具调用的一轮，记录的文件是空的；
//! `--help`、设置页（对话里 `/config` 起的子进程）照样解得开。ACP 的那一条在 `acp/packed.rs`。
//!
//! 记录照程序里的测试口子 `LITEMIYU_TEST_UNPACKED`：每解一次往那个文件末尾加一行。

use std::path::{Path, PathBuf};

use crate::cli::{Home, Input, run, serve, stream};
use crate::replies::{calls, says};
use crate::support::{Options, Session, served};

/// 测试口子的环境变量。
pub const HOOK: &str = "LITEMIYU_TEST_UNPACKED";

/// 一个还没有的记录文件（在这次测试的临时目录里）。
pub fn record(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("packed");
    std::fs::create_dir_all(&dir).expect("建得了");
    let file = dir.join(format!("{name}-{}", std::process::id()));
    drop(std::fs::remove_file(&file));
    file
}

/// 记录里解了几次。
pub fn unpacked(file: &Path) -> usize {
    std::fs::read_to_string(file).map_or(0, |text| text.lines().count())
}

#[test]
fn chatting_full_screen_unpacks_nothing_and_the_settings_page_does() {
    let server = served(vec![
        calls("read", r#"{"file_path":"notes.txt"}"#),
        says(&["笔记里写着 hello。"]),
    ]);
    let file = record("tui");
    let options = Options {
        more_env: vec![(HOOK.to_owned(), file.clone().into_os_string())],
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[("notes.txt", "hello\n")], &options);
    session.wait_for("❯", "输入框");
    session.type_text("看看 notes.txt");
    session.press_enter();
    session.wait_for("笔记里写着 hello。", "调了工具、答完");
    assert_eq!(unpacked(&file), 0, "起来、说话、出字、调工具一次都不解");
    session.type_text("/config");
    session.press_enter();
    session.wait_for("Enter 进入", "设置页的主菜单");
    assert!(
        unpacked(&file) >= 2,
        "设置页的字、配置项的说明在设置页里解开：{}",
        unpacked(&file)
    );
}

#[test]
fn ask_unpacks_nothing_and_help_does() {
    let server = serve(vec![
        stream(calls("read", r#"{"file_path":"notes.txt"}"#)),
        stream(says(&["笔记里写着 hello。"])),
        stream(says(&["标题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join("notes.txt"), "hello\n").expect("写得进");
    let file = record("ask");
    let out = run(
        home.command(&["ask", "看看 notes.txt"]).env(HOOK, &file),
        Input::Null,
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("笔记里写着 hello。"), "{out:?}");
    assert_eq!(unpacked(&file), 0, "ask 说话、调工具一次都不解");
    let out = run(
        home.command(&["ask", "--help"]).env(HOOK, &file),
        Input::Null,
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("--model"), "{out:?}");
    assert_eq!(unpacked(&file), 1, "--help 解一次");
}

/// ZT-2：每开一个 shell 都要跑的 `shellhook script` 只解要印的那一份钩子（一次），别的（命令行的字）不解；印出来的认得出是
/// 那种 shell 的脚本、调的是记下的程序。
#[test]
fn printing_a_shell_hook_unpacks_only_that_hook() {
    let home = Home::new(None);
    for shell in ["bash", "zsh", "fish"] {
        let file = record(&format!("hook-{shell}"));
        let out = run(
            home.command(&[
                "shellhook",
                "script",
                "--shell",
                shell,
                "--program",
                "/x/litemiyu",
            ])
            .env(HOOK, &file),
            Input::Null,
        );
        assert_eq!(out.code, Some(0), "{out:?}");
        assert!(
            out.stdout.contains("/x/litemiyu") && out.stdout.contains("shellhook say --shell"),
            "{shell}：{out:?}"
        );
        assert_eq!(unpacked(&file), 1, "{shell}：只解这一份钩子");
    }
}
