//! `history` 的测试：读、找、筛，撤掉的和她自己翻记录的那几步不算，压掉的照样读得到，读别的会话。

use std::path::{Path, PathBuf};

use super::run;
use crate::openai::{Call, Reply};
use crate::record;
use crate::store;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/history"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn said(text: &str) -> Vec<u8> {
    record::assistant(
        &Reply {
            text: text.into(),
            ..Reply::default()
        },
        "p/m",
    )
}

#[test]
fn reads_finds_and_leaves_out_what_does_not_count() {
    let data = scratch("own");
    let s = store::create(
        &data,
        "0199aaaa-0000-7000-8000-00000000aaaa",
        Path::new("/w"),
        "p/m",
    )
    .expect("建得了");
    let lookup = Reply {
        calls: vec![Call {
            id: "h1".into(),
            name: "history".into(),
            arguments: r#"{"query":"紫色"}"#.into(),
        }],
        ..Reply::default()
    };
    for line in [
        record::user("记住紫色", Some("<env/>\n")),
        said("好的，紫色"),
        record::end("completed", None),
        record::user("撤掉的一句紫色", None),
        record::end("completed", None),
        record::revert(4, &[(3, 5)]),
        record::assistant(&lookup, "p/m"),
        record::tool("h1", "history", true, "#1 紫色"),
        record::compact(&record::Compaction {
            upto: 3,
            trigger: "auto".into(),
            summary: "摘要：说过紫色".into(),
            ..record::Compaction::default()
        }),
    ] {
        s.append(&line).expect("写得进");
    }
    s.log().skip(3, 5);
    let read = run("{}", &s, &data);
    assert!(read.ok, "{}", read.output);
    let entries: Vec<&str> = read.output.lines().filter(|l| l.starts_with('#')).collect();
    assert_eq!(
        entries.len(),
        3,
        "你说的、回答、以前的摘要：{}",
        read.output
    );
    assert!(entries[0].starts_with("#1 ") && entries[0].ends_with(" user"));
    assert!(entries[2].starts_with("#9 ") && entries[2].ends_with(" assistant"));
    assert!(!read.output.contains("撤掉的一句"), "撤掉的不算");
    assert!(
        !read.output.contains("→ history"),
        "她自己翻记录的那几步不算"
    );
    let found = run(r#"{"query":"紫色","by":"user"}"#, &s, &data);
    assert_eq!(found.output.lines().count(), 1, "{}", found.output);
    assert!(found.output.contains(": 记住紫色"));
    let paged = run(r#"{"limit":1}"#, &s, &data);
    assert!(
        paged.output.contains("(Entries 1-1. Next: from=2.)"),
        "{}",
        paged.output
    );
    let none = run(r#"{"query":"没有的词"}"#, &s, &data);
    assert_eq!(none.output, "No entries found");
    let bad = run(r#"{"limit":0}"#, &s, &data);
    assert!(!bad.ok);
    let when = run(r#"{"since":"昨天"}"#, &s, &data);
    assert!(when.output.contains("is not a time"), "{}", when.output);
    // 读别的会话：只读地开它的日志。
    let other = store::create(
        &data,
        "0199bbbb-0000-7000-8000-00000000bbbb",
        Path::new("/w"),
        "p/m",
    )
    .expect("建得了");
    other
        .append(&record::user("别处的话", None))
        .expect("写得进");
    let elsewhere = run(r#"{"session":"00000000bbbb"}"#, &s, &data);
    assert!(
        elsewhere.output.contains("别处的话"),
        "{}",
        elsewhere.output
    );
    let missing = run(r#"{"session":"nope"}"#, &s, &data);
    assert!(missing.output.contains(r#"No session has the id "nope"."#));
    drop((s, other));
    let _ = std::fs::remove_dir_all(data);
}

/// 参数种类不对照旧程序的 serde 报（C-8）：`limit: 1.5` 不把 `lm2-json` 的中文内部说法交给模型；`from: true`、`by: 3` 不当没写。
#[test]
fn wrong_kinds_of_arguments_are_said_like_the_old_program() {
    let said = |args: &str| match super::wanted(args, 0) {
        Ok(_) => "读得懂".to_owned(),
        Err(done) => done.output,
    };
    assert_eq!(
        said(r#"{"limit":1.5}"#),
        "Bad arguments: invalid value: number, expected an integer at line 1 column 13.\n"
    );
    assert_eq!(
        said(r#"{"from":true}"#),
        "Bad arguments: invalid type: boolean `true`, expected an integer at line 1 column 13.\n"
    );
    assert_eq!(
        said(r#"{"by":3,"query":"紫色😀"}"#),
        "Bad arguments: invalid type: integer `3`, expected a string at line 1 column 7.\n"
    );
    assert_eq!(
        said(r#"{"limit":"abc"}"#),
        "Bad arguments: invalid value: string \\u0022abc\\u0022, expected an integer at line 1 column 15.\n"
    );
    assert_eq!(
        said(r#"{"query":"紫色😀","limit":" 3 ","from":"2"}"#),
        "读得懂"
    );
}

/// C-1、C-2、C-3（2026-11-28 帮手九十二，照旧程序 `history/entry.rs`、`common.rs` 的 `given`）：`"null"`、`"undefined"` 当没写；
/// 附的图一张一行 `[image]`，只贴了图的那一句也算一条；别的会话发来的话写 `session <短编号>`，父会话、自己派的子代理发来的照 `user`。
#[test]
fn images_peers_and_null_arguments_read_like_the_old_program() {
    let data = scratch("blocks");
    let s = store::create(
        &data,
        "0199cccc-0000-7000-8000-00000000cccc",
        Path::new("/w"),
        "p/m",
    )
    .expect("建得了");
    let image = crate::drivers::media::Image {
        blob: "ab".repeat(32),
        media_type: "image/png".into(),
        width: 2,
        height: 2,
        ..crate::drivers::media::Image::default()
    };
    let started = crate::tools::Said {
        key: "agent/started",
        fields: vec![
            ("job", "j1".to_owned()),
            ("title", "查一下".to_owned()),
            ("session", "0199dddd-0000-7000-8000-0000kid00001".to_owned()),
        ],
        one: false,
    };
    let spawn = Reply {
        calls: vec![Call {
            id: "c1".into(),
            name: "subagent".into(),
            arguments: "{}".into(),
        }],
        ..Reply::default()
    };
    for line in [
        record::user_with("看这张图 🖼️", None, None, std::slice::from_ref(&image)),
        record::user_with("", None, None, &[image.clone(), image]),
        record::assistant(&spawn, "p/m"),
        record::tool_said("c1", "subagent", true, "Started j1.", Some(&started), false),
        record::user_from(
            "<session-message from=\"f1ce40f0\">\nping 8 中文\n</session-message>",
            None,
            "0199eeee-0000-7000-8000-0000f1ce40f0",
            Some("ping 8 中文"),
        ),
        record::user_from(
            "子代理说：做完了",
            None,
            "0199dddd-0000-7000-8000-0000kid00001",
            None,
        ),
    ] {
        s.append(&line).expect("写得进");
    }
    let read = run(
        r#"{"by":"null","query":"undefined","session":"null","since":"undefined"}"#,
        &s,
        &data,
    );
    assert!(read.ok, "{}", read.output);
    let lines: Vec<&str> = read.output.lines().collect();
    let at = |seq: &str| {
        lines
            .iter()
            .position(|l| l.starts_with(&format!("#{seq} ")))
            .unwrap_or_else(|| panic!("有第 {seq} 条：{}", read.output))
    };
    assert_eq!(lines[at("1") + 1..at("1") + 3], ["看这张图 🖼️", "[image]"]);
    assert_eq!(
        lines[at("2") + 1..at("2") + 3],
        ["[image]", "[image]"],
        "只贴了图的那一句也算一条"
    );
    assert!(
        lines[at("5")].ends_with(" session f1ce40f0"),
        "{}",
        read.output
    );
    assert_eq!(lines[at("5") + 1], "ping 8 中文");
    assert!(
        lines[at("6")].ends_with(" user"),
        "自己派的子代理照 user：{}",
        read.output
    );
    let by_user = run(r#"{"by":"user"}"#, &s, &data);
    assert!(
        by_user.output.contains("ping 8 中文"),
        "别的会话发来的也算 user：{}",
        by_user.output
    );
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}

/// XM-1：`session` 写自己派的子代理的任务编号（一层层往下的也算）、子会话的编号读得到它的日志；别人派的子代理照旧找不到。
#[test]
fn a_session_reads_its_own_subagents_by_job_or_session_but_not_others() {
    let data = scratch("kids");
    let w = Path::new("/w");
    let me =
        store::create(&data, "0199aaaa-0000-7000-8000-0000000000a1", w, "p/m").expect("建得了");
    let stranger =
        store::create(&data, "0199aaaa-0000-7000-8000-0000000000b1", w, "p/m").expect("建得了");
    let child = |id: &str, parent: &str, job: &str, depth: u32, said: &str| {
        let lineage = store::Lineage {
            parent: parent.into(),
            job: job.into(),
            depth,
            fork: None,
        };
        let s = store::create_child(&data, (id, w, "p/m"), lineage).expect("建得了");
        s.append(&record::user(said, None)).expect("写得进");
        s
    };
    let kid = child(
        "0199aaaa-0000-7000-8000-0000000000a2",
        &me.meta.id,
        "j1",
        1,
        "子代理的话",
    );
    let grandkid = child(
        "0199aaaa-0000-7000-8000-0000000000a3",
        &kid.meta.id,
        "j1.1",
        2,
        "孙代理的话",
    );
    let theirs = child(
        "0199aaaa-0000-7000-8000-0000000000b2",
        &stranger.meta.id,
        "j2",
        1,
        "别人的子代理",
    );
    let read = |session: &str| run(&format!(r#"{{"session":"{session}"}}"#), &me, &data).output;
    assert!(read("j1").contains("子代理的话"), "{}", read("j1"));
    assert!(read("j1.1").contains("孙代理的话"), "{}", read("j1.1"));
    assert!(read("0000000000a2").contains("子代理的话"));
    assert!(read(&grandkid.meta.id).contains("孙代理的话"));
    for refused in ["j2", "0000000000b2", theirs.meta.id.as_str()] {
        let said = read(refused);
        assert!(said.contains("No session has the id"), "{refused}：{said}");
    }
    // 子代理照样读得到它自己派的。
    let below = run(r#"{"session":"j1.1"}"#, &kid, &data).output;
    assert!(below.contains("孙代理的话"), "{below}");
    drop((me, stranger, kid, grandkid, theirs));
    let _ = std::fs::remove_dir_all(data);
}
