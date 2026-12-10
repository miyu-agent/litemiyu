//! AI 还没开始做事（正文一个字没出、一个工具没调，只在等模型、只在想也算）就被 `Ctrl+C` 打断的：撤掉这一轮；这一句新开了
//! 会话的，连会话一起删掉；接在已有会话后面的只撤这一轮；说了话、调了工具的照旧留着（2026-12-02 帮手一百三十三，项目主人：
//! 「运行错命令，被发给了 shellhook 集成，然后我立马就中断了……会话列表就会出现那个消息新建的会话」）。

use std::path::{Path, PathBuf};
use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use super::{Said, nothing, say, says_part, terminal};
use crate::cli::{Home, processes_with, serve, stream, until};
use crate::replies::{calls, says};

/// 打错的那条命令：中文、表情结尾。
const WRONG: &str = "gti stauts 打错了😀";

/// 回一段思考、接着停住不动（正文一个字都不出）。
fn thinking_then_stall() -> Reply {
    let event = serde_json::json!({
        "choices": [{ "index": 0, "delta": { "reasoning_content": "先想一想这是不是 git 的命令……🤔" }, "finish_reason": null }]
    });
    Reply::stream(vec![
        Piece::Bytes(format!("data: {event}\n\n").into_bytes()),
        Piece::Stall,
    ])
}

/// 一个字都不回，停住不动。
fn silent() -> Reply {
    Reply::stream(vec![Piece::Stall])
}

/// 会话的目录。
fn sessions_dir(home: &Home) -> PathBuf {
    home.data.join("data").join("sessions")
}

/// 数据目录里有几个会话的目录（连没写 `meta.json` 的也算）。
fn dirs(home: &Home) -> usize {
    std::fs::read_dir(sessions_dir(home)).map_or(0, Iterator::count)
}

/// 会话 `id` 的日志原样的字节。
fn log_of(home: &Home, id: &str) -> Vec<u8> {
    std::fs::read(sessions_dir(home).join(id).join("log.jsonl")).expect("读得了日志")
}

/// 这个终端记着的会话的那个文件。
fn record(home: &Home, token: &str) -> PathBuf {
    crate::support::paths::Paths::under(&home.data)
        .state
        .join("shellhook")
        .join(token)
}

/// 说打错的那一句；`ready` 说可以按了就按 `Ctrl+C`，按了以后等程序自己退出。
fn interrupted(
    home: &Home,
    token: &str,
    leftover: &Path,
    ready: impl Fn(&dyn Fn() -> String) -> bool,
) -> Said {
    let said = say(
        home,
        &home.work,
        (WRONG, token, None),
        &["--leftover", &leftover.to_string_lossy()],
        |keys, shown| {
            until("可以按 Ctrl+C 了", || ready(shown));
            keys.write_all(b"\x03").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(3), "被打断的退出码照旧：{:?}", said.shown);
    // 屏幕上照现在被打断时的样子：「已中断」，回答一个字都没有。
    let lines = said.lines(120);
    assert!(
        lines.iter().any(|line| line.contains("已中断")),
        "{lines:#?}"
    );
    assert!(!leftover.exists(), "撤掉的那一句不回到命令行");
    said
}

/// 新开的会话、模型一个字都没回（`asked` 是请求到了以后、按以前还要等的）：会话列表、数据目录里都没有它；这个终端下一句
/// 再新开一个会话，和从没说过那一句一样。
fn new_session_is_deleted(first: Reply, asked: impl Fn(&dyn Fn() -> String) -> bool) {
    let server = serve(vec![first, stream(says(&["下一句的回答😀"]))]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("withdraw-new");
    let leftover = home.work.join("leftover");
    interrupted(&home, &token, &leftover, |shown| {
        !server.talks().is_empty() && asked(shown)
    });
    assert!(home.sessions().is_empty(), "会话列表里没有它");
    assert_eq!(dirs(&home), 0, "数据目录里没有它的目录");
    assert!(!record(&home, &token).exists(), "这个终端不再记着它");

    let said = say(&home, &home.work, ("下一句😀", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert_eq!(home.sessions().len(), 1, "下一句新开了一个会话");
    let talks = server.talks();
    assert_eq!(talks.len(), 2);
    assert!(
        !talks[1].contains("打错了"),
        "下一句的请求里没有撤掉的那一句：{}",
        talks[1]
    );
}

#[test]
fn a_new_session_interrupted_before_any_word_is_deleted_新会话一个字没回() {
    new_session_is_deleted(silent(), |_| true);
}

#[test]
fn a_new_session_interrupted_while_thinking_is_deleted_新会话只在想() {
    new_session_is_deleted(thinking_then_stall(), |shown| shown().contains("思考中"));
}

/// 接在已有会话后面、模型一个字没回（同上）：会话还在，原来的日志一个字节不少，这一句不在历史里，下一句的请求里没有它。
fn earlier_session_keeps_all_but_the_turn(
    second: Reply,
    asked: impl Fn(&dyn Fn() -> String) -> bool,
) {
    let server = serve(vec![
        stream(says(&["第一轮的回答😀"])),
        second,
        stream(says(&["第三轮的回答😀"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("withdraw-earlier");
    let said = say(
        &home,
        &home.work,
        ("第一句话😀", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let listed = home.sessions();
    assert_eq!(listed.len(), 1);
    let before = log_of(&home, &listed[0]);

    let leftover = home.work.join("leftover");
    let said = interrupted(&home, &token, &leftover, |shown| {
        server.talks().len() == 2 && asked(shown)
    });
    assert_eq!(home.sessions(), listed, "会话还在，没有另开");
    let after = log_of(&home, &listed[0]);
    assert!(
        after.starts_with(&before),
        "原来的内容一个字节不少：\n{}\n——\n{}",
        String::from_utf8_lossy(&before),
        String::from_utf8_lossy(&after)
    );
    assert!(
        String::from_utf8_lossy(&after[before.len()..]).contains(r#""k":"revert""#),
        "这一轮照撤销记下：{}",
        String::from_utf8_lossy(&after[before.len()..])
    );
    assert!(
        !said
            .lines(120)
            .iter()
            .any(|line| line.contains("第一轮的回答")),
        "不把以前的几轮再印一遍"
    );

    let said = say(
        &home,
        &home.work,
        ("第三句话😀", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let talks = server.talks();
    assert_eq!(talks.len(), 3);
    assert!(
        talks[2].contains("第一轮的回答") && talks[2].contains("第三句话"),
        "下一句接着原来的会话：{}",
        talks[2]
    );
    assert!(
        !talks[2].contains("打错了"),
        "下一句的请求里没有撤掉的那一句：{}",
        talks[2]
    );
    assert_eq!(home.sessions(), listed);
}

#[test]
fn an_earlier_session_interrupted_before_any_word_drops_only_that_turn_接着的会话一个字没回() {
    earlier_session_keeps_all_but_the_turn(silent(), |_| true);
}

#[test]
fn an_earlier_session_interrupted_while_thinking_drops_only_that_turn_接着的会话只在想() {
    earlier_session_keeps_all_but_the_turn(thinking_then_stall(), |shown| {
        shown().contains("思考中")
    });
}

/// 打断以后会话留着，下一句的请求带着被打断的那一句和 `kept`（AI 已经做了的）。
fn kept_after(home: &Home, server: &crate::cli::Served, token: &str, kept: &str) {
    assert_eq!(home.sessions().len(), 1, "会话留着");
    let said = say(home, &home.work, ("接着说😀", token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let talks = server.talks();
    assert_eq!(home.sessions().len(), 1, "接着同一个会话");
    let last = talks.last().expect("有请求");
    assert!(
        last.contains("打错了") && last.contains(kept),
        "被打断的这一轮照旧在历史里：{last}"
    );
}

#[test]
fn a_turn_that_already_spoke_is_kept_说了话的照旧留着() {
    let server = serve(vec![
        Reply::stream(vec![
            Piece::Bytes(says_part(&["开了个头😀"]).into_bytes()),
            Piece::Stall,
        ]),
        stream(says(&["接着的回答"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("withdraw-spoke");
    let said = say(
        &home,
        &home.work,
        (WRONG, &token, None),
        &[],
        |keys, shown| {
            until("正文出了字", || shown().contains("开了个头"));
            keys.write_all(b"\x03").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(3), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(
        lines.iter().any(|line| line.contains("开了个头😀")),
        "说了的话留在屏幕上：{lines:#?}"
    );
    kept_after(&home, &server, &token, "开了个头");
}

#[test]
fn a_turn_that_already_called_a_tool_is_kept_调了工具的照旧留着() {
    let id = std::process::id();
    // 前台干等的命令（`sleep` 工具不跑）：`tail -f` 一个空文件，这一轮一直在跑，等人按 `Ctrl+C`。文件名带进程号，照它认这条
    // 命令。原来用 `timeout 600.<进程号> tail -f /dev/null`，macOS 没有 `timeout`，命令当场出错（CI-1，2026-12-10）。
    let fore = format!("held-{id}.log");
    let command = format!("tail -f {fore}");
    let arguments = serde_json::json!({
        "command": command,
        "description": "等一会儿中文😀"
    });
    let server = serve(vec![
        stream(calls("shell", &arguments.to_string())),
        stream(says(&["接着的回答"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join(&fore), "").expect("写得进");
    let token = terminal("withdraw-tool");
    let said = say(
        &home,
        &home.work,
        (WRONG, &token, None),
        &[],
        |keys, shown| {
            let running = super::real::within(Duration::from_secs(60), || {
                !processes_with(&fore).is_empty()
            });
            assert!(running, "工具起的命令在跑：{:?}", shown());
            keys.write_all(b"\x03").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    // 万一没停掉：照进程号收掉，不留给别的测试。
    for pid in processes_with(&fore) {
        drop(
            std::process::Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status(),
        );
    }
    assert_eq!(said.code, Some(3), "{:?}", said.shown);
    kept_after(&home, &server, &token, &command);
}
