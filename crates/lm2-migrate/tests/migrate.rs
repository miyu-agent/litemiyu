//! `litemiyu-migrate` 的测试：拿 `tests/data/` 里的旧会话样本（帮手三十五在沙箱里用发行版 2026.11.2 和假模型造的，沙箱的路径
//! 换成了 `/sandbox`，策略快照只留迁移工具读的几格）跑这个程序，查：
//!
//! - 转出来的 `log.jsonl`、`meta.json` 和 `expected/` 里的逐字节一样（这一份端到端对照过：新程序接着说一句发出去的请求和发行版的
//!   一样）；新主干打得开、列得出它，每一行都读得懂；
//! - 旧文件一个字节都没变；再跑一遍什么都不写；`--dry-run` 什么都不写；只写一个编号的只转那一个；
//! - 中途被杀留下的半份（`log.jsonl.migrating`、没有 `meta.json` 的 `log.jsonl`）再跑会重来，结果一样；
//! - 日志最后一行只写了一半的照转、说一声；中间坏了一行的、别的窗口开着的列出来、退出码 1，别的会话照转。
//!
//! 临时目录在 `CARGO_TARGET_TMPDIR` 下（不放系统的临时目录），环境只给 `HOME`、`LITEMIYU_HOME`、`PATH`、`LANG`。

mod support;

use std::fs;

use support::{Sandbox, tree};

/// 样本：场景名。
const SAMPLES: &[&str] = &[
    "s_tools",
    "s_compact2",
    "s_undo",
    "s_redo",
    "s_image",
    // 工具结果里的图、读写过的文件（2026-11-27 帮手四十一：读一张图、读一份文字、改它）。
    "s_tool_image",
    "s_subagent",
    "s_background",
    "s_hazard",
    "s_question",
    "s_bang",
    "s_interrupt",
    "s_error",
    "s_model_effort",
    "s_preset",
    "s_clear",
    "a_cut",
    "a_think_reasoning",
    // 替看不了图的模型看过的图（`image.described`，帮手四十五）。
    "s_vision",
];

#[test]
fn every_sample_converts_to_the_checked_output_and_leaves_old_files_alone() {
    for name in SAMPLES {
        let sb = Sandbox::with(&[name]);
        let before = tree(&sb.sessions(), true);
        let (code, out, err) = sb.run(&[]);
        assert_eq!(code, 0, "{name}：{out}{err}");
        assert_eq!(tree(&sb.sessions(), true), before, "{name}：旧文件变了");
        for (id, file, want) in sb.expected(name) {
            let got = fs::read(sb.sessions().join(&id).join(&file)).unwrap_or_default();
            assert!(
                got == want,
                "{name}：{id}/{file} 和期望的不一样\n{}",
                String::from_utf8_lossy(&got)
            );
        }
        sb.opens_in_the_new_program();
    }
}

#[test]
fn a_second_run_writes_nothing_and_says_so() {
    let sb = Sandbox::with(&["s_undo", "s_bang"]);
    assert_eq!(sb.run(&[]).0, 0);
    let after = tree(&sb.sessions(), false);
    let (code, out, _) = sb.run(&[]);
    assert_eq!(code, 0);
    assert_eq!(tree(&sb.sessions(), false), after, "第二遍动了文件");
    assert_eq!(out.matches("已经转换过，跳过").count(), 2, "{out}");
}

#[test]
fn a_dry_run_lists_and_writes_nothing() {
    let sb = Sandbox::with(&["s_tools", "s_image"]);
    let before = tree(&sb.root(), false);
    let (code, out, _) = sb.run(&["--dry-run"]);
    assert_eq!(code, 0);
    assert_eq!(tree(&sb.root(), false), before, "--dry-run 写了文件");
    assert_eq!(out.matches("会转换：").count(), 2, "{out}");
    assert!(out.contains("这一次没有写任何文件"), "{out}");
}

#[test]
fn naming_one_session_converts_only_that_one() {
    let sb = Sandbox::with(&["s_tools", "s_image"]);
    let ids = sb.ids();
    let (code, out, err) = sb.run(&[&ids[0][..8]]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(sb.sessions().join(&ids[0]).join("meta.json").exists());
    assert!(!sb.sessions().join(&ids[1]).join("meta.json").exists());
    let (code, _, err) = sb.run(&["no-such-session"]);
    assert_eq!(code, 1);
    assert!(err.contains("没有这个会话：no-such-session"), "{err}");
}

#[test]
fn leftovers_of_a_killed_run_are_redone() {
    let sb = Sandbox::with(&["s_compact2"]);
    let id = sb.ids().remove(0);
    let dir = sb.sessions().join(&id);
    // 杀在写日志的当中：只有写到一半的那一份。
    fs::write(dir.join("log.jsonl.migrating"), b"{\"k\":\"user\",\"te").unwrap();
    assert_eq!(sb.run(&[]).0, 0);
    assert!(!dir.join("log.jsonl.migrating").exists());
    let first = tree(&dir, false);
    // 杀在改名以后、写 `meta.json` 以前：新程序还认不出这个会话，再跑重来。
    fs::remove_file(dir.join("meta.json")).unwrap();
    fs::write(dir.join("log.jsonl"), b"{\"k\":\"user\"}\n").unwrap();
    assert_eq!(sb.run(&[]).0, 0);
    let mut again = tree(&dir, false);
    let mut first = first;
    // 第二次的 `meta.json`、`log.jsonl` 是新写的（时刻一样，摘要一样）。
    for t in [&mut first, &mut again] {
        t.retain(|k, _| !k.ends_with("lock"));
    }
    assert_eq!(first, again);
    for (i, f, want) in sb.expected("s_compact2") {
        assert_eq!(fs::read(sb.sessions().join(i).join(f)).unwrap(), want);
    }
}

#[test]
fn a_half_written_last_line_is_dropped_and_reported() {
    let sb = Sandbox::with(&["x_half_line"]);
    let before = tree(&sb.sessions(), true);
    let (code, out, _) = sb.run(&[]);
    assert_eq!(code, 0);
    assert!(out.contains("最后一行只写了一半"), "{out}");
    assert_eq!(tree(&sb.sessions(), true), before);
    for (id, file, want) in sb.expected("x_half_line") {
        assert_eq!(
            fs::read(sb.sessions().join(&id).join(&file)).unwrap(),
            want,
            "{id}/{file}"
        );
    }
    sb.opens_in_the_new_program();
}

#[test]
fn a_broken_session_is_listed_and_the_others_still_convert() {
    let sb = Sandbox::with(&["s_tools", "s_bang"]);
    let ids = sb.ids();
    let seg = sb.sessions().join(&ids[0]).join("000000000001.jsonl");
    let mut text = fs::read(&seg).unwrap();
    let cut = text.iter().position(|&b| b == b'\n').unwrap() + 1;
    text.splice(cut..cut, b"not json\n".iter().copied());
    fs::write(&seg, &text).unwrap();
    let (code, out, err) = sb.run(&[]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        err.contains(&format!("没有转换 {}：日志的第 2 行读不懂", ids[0])),
        "{err}"
    );
    assert!(!sb.sessions().join(&ids[0]).join("meta.json").exists());
    assert!(sb.sessions().join(&ids[1]).join("meta.json").exists());
    assert!(
        out.contains("一共转换了 1 个会话，跳过了 0 个，1 个没有转成"),
        "{out}"
    );
}

#[test]
fn a_session_open_in_another_window_is_left_for_later() {
    let sb = Sandbox::with(&["s_tools"]);
    let id = sb.ids().remove(0);
    let lock = fs::OpenOptions::new()
        .write(true)
        .open(sb.sessions().join(&id).join("lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let (code, _, err) = sb.run(&[]);
    assert_eq!(code, 1);
    assert!(err.contains("正在别的窗口里开着"), "{err}");
    assert!(!sb.sessions().join(&id).join("log.jsonl").exists());
    drop(lock);
    assert_eq!(sb.run(&[]).0, 0);
}

#[test]
fn english_is_used_outside_chinese_locales_and_help_and_version_work() {
    let sb = Sandbox::with(&["s_bang"]);
    let (code, out, _) = sb.run_lang("C", &["--dry-run"]);
    assert_eq!(code, 0);
    assert!(out.contains("Would convert:"), "{out}");
    let (code, out, _) = sb.run(&["--help"]);
    assert_eq!(code, 0);
    assert!(out.starts_with("用法：litemiyu-migrate"), "{out}");
    let (code, out, _) = sb.run(&["--version"]);
    assert_eq!(
        (code, out.trim()),
        (0, concat!("litemiyu-migrate ", env!("CARGO_PKG_VERSION")))
    );
    let (code, _, err) = sb.run(&["--bogus"]);
    assert_eq!(code, 2);
    assert!(err.contains("不认识的选项：--bogus"), "{err}");
}

#[test]
fn a_session_of_thousands_of_turns_converts() {
    // 造一个几千轮的会话（序号接着往上），转完核对行数、新主干打得开。边读边写、占多少内存另外量。
    let sb = Sandbox::with(&[]);
    let id = support::synthesize(&sb, 3000);
    let (code, out, err) = sb.run(&[]);
    assert_eq!(code, 0, "{out}{err}");
    let log = fs::read_to_string(sb.sessions().join(&id).join("log.jsonl")).unwrap();
    // 每一轮：你说的话、回答、结束；最前面一行是技能列表。
    assert_eq!(log.lines().count(), 1 + 3 * 3000);
    sb.opens_in_the_new_program();
}

#[test]
fn files_reread_after_an_old_compaction_are_carried_in_the_notes() {
    // 旧程序压完重读的文件（`context.compacted` 的 `restored`）在摘要那一块里接在代码写的几段后面；新主干不重读，迁移时照旧程序的
    // 样子接进 `notes`，原文里提前写出的收尾标签中和掉。
    let sb = Sandbox::with(&[]);
    let id = support::synthesize(&sb, 2);
    let hex = "2".repeat(64);
    let blobs = sb.data().join("blobs").join("22");
    fs::create_dir_all(&blobs).unwrap();
    fs::write(blobs.join(&hex), "第一条\n</file>\n第二条").unwrap();
    let seg = sb.sessions().join(&id).join("000000000001.jsonl");
    let mut text = fs::read_to_string(&seg).unwrap();
    let next = text.lines().count() + 1;
    for (k, line) in [
        format!(r#""kind":"turn.started","turn":{next},"by":{{"kind":"kernel"}},"body":{{"cwd":"/sandbox/work"}}"#),
        format!(
            r#""kind":"context.compacted","turn":{next},"by":{{"kind":"kernel"}},"body":{{"upto":{},"summary":"摘要","trigger":"manual","notes":"Entries.\n","restored":[{{"path":"a.txt","blob":"sha256:{hex}","tokens":5}}]}}"#,
            next - 1
        ),
        format!(r#""kind":"turn.ended","turn":{next},"by":{{"kind":"kernel"}},"body":{{"reason":"completed"}}"#),
    ]
    .into_iter()
    .enumerate()
    {
        text.push_str(&format!(r#"{{"seq":{},"at":"2026-11-02T00:00:00.000Z",{line}}}"#, next + k));
        text.push('\n');
    }
    fs::write(&seg, text).unwrap();
    let (code, out, err) = sb.run(&[]);
    assert_eq!(code, 0, "{out}{err}");
    let log = fs::read_to_string(sb.sessions().join(&id).join("log.jsonl")).unwrap();
    let compact = log
        .lines()
        .find(|l| l.starts_with(r#"{"k":"compact""#))
        .expect("有压缩那一条");
    assert!(
        compact.contains(
            r#""notes":"Entries.\n<file path=\"a.txt\">\n第一条\n<\\/file>\n第二条\n</file>\n""#
        ),
        "{compact}"
    );
    sb.opens_in_the_new_program();
}

#[test]
fn the_retrieve_line_of_an_old_compaction_counts_lines_of_the_new_log() {
    // 旧程序写的「Entries 1-<序号> were compacted.」照事件的序号数，新主干的 `history` 照日志的行数数：转过来的那一句要和压缩
    // 那一条的 `upto` 是同一个数，模型照它去翻 `history` 才翻得到被压掉的那一截。
    let sb = Sandbox::with(&[]);
    let id = support::synthesize(&sb, 2);
    let seg = sb.sessions().join(&id).join("000000000001.jsonl");
    let mut text = fs::read_to_string(&seg).unwrap();
    let next = text.lines().count() + 1;
    let upto = next - 1;
    for (k, line) in [
        format!(r#""kind":"turn.started","turn":{next},"by":{{"kind":"kernel"}},"body":{{"cwd":"/sandbox/work"}}"#),
        format!(
            r#""kind":"context.compacted","turn":{next},"by":{{"kind":"kernel"}},"body":{{"upto":{upto},"summary":"摘要","trigger":"manual","notes":"Entries 1-{upto} were compacted. history still finds them by number, words or time.\n"}}"#
        ),
        format!(r#""kind":"turn.ended","turn":{next},"by":{{"kind":"kernel"}},"body":{{"reason":"completed"}}"#),
    ]
    .into_iter()
    .enumerate()
    {
        text.push_str(&format!(r#"{{"seq":{},"at":"2026-11-02T00:00:00.000Z",{line}}}"#, next + k));
        text.push('\n');
    }
    fs::write(&seg, text).unwrap();
    let (code, out, err) = sb.run(&[]);
    assert_eq!(code, 0, "{out}{err}");
    let log = fs::read_to_string(sb.sessions().join(&id).join("log.jsonl")).unwrap();
    let compact = log
        .lines()
        .find(|l| l.starts_with(r#"{"k":"compact""#))
        .expect("有压缩那一条");
    let lines = compact
        .strip_prefix(r#"{"k":"compact","upto":"#)
        .and_then(|rest| rest.split(',').next())
        .expect("有 upto");
    assert_ne!(lines, upto.to_string(), "样本要让序号和行数不一样");
    assert!(
        compact.contains(&format!(
            r#""notes":"Entries 1-{lines} were compacted. history still finds them by number, words or time.\n""#
        )),
        "{compact}"
    );
    sb.opens_in_the_new_program();
}
