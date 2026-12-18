//! 叫醒的一轮，现场和重放逐条对得上（2026-12-05 帮手八十六）：一轮里派了几个子代理，它们的回报在这一轮进行中落了盘、这一轮后来的
//! 请求都没带上，这一轮收尾以后叫醒一轮。现场 `started` 的轮号是 [`undo::woke_opened_at`]；重放照 `cli/acp/replay/resume.rs` 的读法
//! （[`undo::Opener`]：主线 PG-1 的 `Turns`，2026-12-10 帮手一百三十八起；读收尾以前看一眼下一条）。原来重放把这几条带 `inTurn`、轮号是上一轮的，现场的 `started`
//! 也是上一轮的轮号：应用不另开一轮，叫醒那一行没了，叫醒的那一轮的回答、收尾行并进上一轮。
//!
//! 另：带上了的照旧带 `inTurn`；收尾以后是你说的话（没开叫醒的一轮）的照旧带 `inTurn`；一轮收尾以后才落的照原来（轮号是它自己的）；
//! 「空了告诉我」等到了的照现场叫醒那一行（原来重放成交给模型的原文）。

use std::path::PathBuf;

use lm2_core::openai::{Call, Reply};
use lm2_core::record::{self, Timing, read::Kind, read::Record};
use lm2_core::store::{self, Log, Session};

use crate::json::Value;
use crate::remote::replayed::{Marks, opens_woke};
use crate::remote::undo;
use crate::remote::usage::Words;

const MODEL: &str = "fake/opencode-go/m1";

fn scratch(name: &str) -> PathBuf {
    let dir = crate::settings::test_root().join(format!(
        "litemiyu-remote-woke-turns-{}-{name}",
        std::process::id()
    ));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

fn put(session: &Session, lines: &[Vec<u8>]) {
    for line in lines {
        session.append(line).expect("写得进");
    }
}

/// 一次回答：这一次请求带上了日志的前 `seen` 行。
fn reply(text: &str, calls: &[(&str, &str, &str)], seen: u64) -> Vec<u8> {
    let reply = Reply {
        text: text.to_owned(),
        calls: (calls.iter())
            .map(|(id, name, args)| Call {
                id: (*id).into(),
                name: (*name).into(),
                arguments: (*args).into(),
            })
            .collect(),
        ..Reply::default()
    };
    let timing = Timing {
        seen,
        first: Some(10),
        ms: 20,
        spans: Vec::new(),
        bound: None,
        alone: false,
    };
    record::assistant_timed(&reply, MODEL, Some(&timing))
}

/// 派出去一个子代理的那一步的结果。
fn started(call: &str, job: &str, title: &str) -> Vec<u8> {
    let said = lm2_core::tools::Said {
        key: "agent/started",
        fields: vec![
            ("job", job.to_owned()),
            ("title", title.to_owned()),
            ("session", format!("子会话-{job}")),
        ],
        one: false,
    };
    record::tool_said(call, "subagent", true, "派出去了🚀", Some(&said), false)
}

/// 子代理交回的回报（同 `lm2_core::jobs` 写的：你说的话那一种，带 `job`、`report`、`agent`、`session`）。
fn done(job: &str, at: u64) -> Vec<u8> {
    format!(
        r#"{{"k":"user","text":"<subagent-ended job=\"{job}\">\n查完了✅\n</subagent-ended>\n","job":"{job}","report":"done","agent":true,"session":"子会话-{job}","at":{at}}}"#
    )
    .into_bytes()
}

/// 照 `cli/acp/replay/resume.rs` 读一遍：交回发出去的每一条叫醒那一行（读到第几行时发的、内容）。
fn replay(log: &Log, words: &Words) -> Vec<(usize, Value)> {
    let mut marks = Marks::default();
    let mut opener = None;
    let mut turns = undo::Opener::default();
    let mut out = Vec::new();
    let mut buf = Vec::new();
    for i in 0..log.len() {
        log.read(i, &mut buf).expect("读得了");
        let rec = Record::parse(&buf, false).expect("读得懂");
        let open = opener.is_some();
        opener = turns.read(i, &rec);
        if rec.kind == Kind::End {
            marks.next_opens(opens_woke(log, i + 1, log.len()));
        }
        let (sent, _) = marks.read(words, (i as u64 + 1, &rec), (opener, open), &[]);
        out.extend(sent.map(|s| (i, s)));
    }
    out.extend(marks.finish().map(|s| (log.len(), s)));
    out
}

fn lm(update: &Value) -> &Value {
    &update["_meta"]["litemiyu"]
}

/// 派三个、它们在这一轮里做完、这一轮最后一次请求没带上：`(会话, 第一条回报在第几行)`。`heard` 的最后一次请求带上了它们；
/// `then` 是这一轮收尾以后写的（叫醒的一轮、你说的一句）。
fn three(root: &std::path::Path, id: &str, heard: bool, then: &[Vec<u8>]) -> (Session, usize) {
    three_with(root, id, (heard, &[]), then)
}

/// 同 [`three`]，`mid` 写在回报和这一轮最后一次回答中间。
fn three_with(
    root: &std::path::Path,
    id: &str,
    (heard, mid): (bool, &[Vec<u8>]),
    then: &[Vec<u8>],
) -> (Session, usize) {
    let session = store::create(root, id, root, MODEL).expect("建得了");
    let args = |k: u32| format!(r#"{{"description":"查第{k}个目录📂","prompt":"查"}}"#);
    let (a1, a2, a3) = (args(1), args(2), args(3));
    put(
        &session,
        &[
            record::user("派三个等🙂", Some("<env/>\n")),
            reply(
                "我派子代理分头查。",
                &[
                    ("c1", "subagent", &a1),
                    ("c2", "subagent", &a2),
                    ("c3", "subagent", &a3),
                ],
                1,
            ),
            started("c1", "j1", "查第1个目录📂"),
            started("c2", "j2", "查第2个目录📂"),
            started("c3", "j3", "查第3个目录📂"),
        ],
    );
    let first = session.len();
    put(
        &session,
        &[done("j1", 4_000), done("j2", 8_000), done("j3", 12_000)],
    );
    put(&session, mid);
    let seen = if heard {
        first as u64 + 3
    } else {
        first as u64
    };
    put(
        &session,
        &[
            reply("三个子代理都做完了✅", &[], seen),
            record::end("completed", None),
        ],
    );
    put(&session, then);
    (session, first)
}

#[test]
fn reports_a_turn_never_heard_open_the_woke_turn_after_it_live_and_replayed_alike() {
    let zh = Words::load("zh").expect("编进程序的字");
    let root = scratch("unheard");
    let woke = [
        reply("好的，收到了🙂", &[], 9),
        record::end("completed", None),
    ];
    let (session, first) = three(&root, "s1", false, &woke);
    let log = session.log();
    // 现场：叫醒的一轮的轮号是第一条回报的行号（原来往前认到上一轮开头那一句，是 1）。
    let live = undo::woke_opened_at(log, first);
    assert_eq!(live, first as u64 + 1);
    assert_eq!(
        undo::opened_at(log, first),
        Some(1),
        "旧的认法：上一轮的轮号"
    );
    // 重放：一条，在上一轮收尾以后（读到叫醒的一轮的回答时发），不带 inTurn，轮号同现场，三条都在。
    let out = replay(log, &zh);
    assert_eq!(out.len(), 1, "{out:?}");
    let (at, chunk) = &out[0];
    let end = first + 4;
    assert_eq!(*at, end + 1, "上一轮的收尾（第 {end} 行）以后");
    assert_eq!(lm(chunk)["turn"], live);
    assert!(lm(chunk)["woke"]["inTurn"].is_null(), "{chunk}");
    let causes = lm(chunk)["woke"]["causes"].as_array().expect("几条");
    let lines: Vec<&str> = causes.iter().filter_map(|c| c["line"].as_str()).collect();
    assert_eq!(
        lines,
        [
            "后台任务完成 · 查第1个目录📂 · 0s",
            "后台任务完成 · 查第2个目录📂 · 0s",
            "后台任务完成 · 查第3个目录📂 · 0s"
        ]
    );
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn reports_heard_in_their_turn_or_followed_by_your_words_stay_in_that_turn() {
    let zh = Words::load("zh").expect("编进程序的字");
    let root = scratch("heard");
    // 这一轮最后一次请求带上了：照原来带 inTurn、轮号 1，在那一次回答以前发。
    let (session, first) = three(&root, "s2", true, &[]);
    let out = replay(session.log(), &zh);
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].0, first + 3, "读到带上它们的那一次回答时");
    assert_eq!(lm(&out[0].1)["woke"]["inTurn"], true);
    assert_eq!(lm(&out[0].1)["turn"], 1u64);
    drop(session);
    // 没带上、收尾以后是你说的一句（没开叫醒的一轮）：照原来带 inTurn、轮号 1，在收尾以前发。
    let said = [record::user("接着说😀", None)];
    let (session, first) = three(&root, "s3", false, &said);
    let out = replay(session.log(), &zh);
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].0, first + 4, "读到收尾时");
    assert_eq!(lm(&out[0].1)["woke"]["inTurn"], true);
    assert_eq!(lm(&out[0].1)["turn"], 1u64);
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_report_after_the_turn_and_an_idle_notice_read_like_the_live_woke_line() {
    let zh = Words::load("zh").expect("编进程序的字");
    let root = scratch("after");
    let session = store::create(&root, "s4", &root, MODEL).expect("建得了");
    let peer = "0011223344556677-aabbccdd";
    put(
        &session,
        &[
            record::user("一😀", Some("<env/>\n")),
            reply("答一", &[], 1),
            record::end("completed", None),
            record::peer_idle(
                "<session-idle>\n做完了✅\n</session-idle>",
                peer,
                "idle",
                Some("做完了✅"),
            ),
            reply("好的", &[], 4),
            record::end("completed", None),
            record::peer_idle("<session-idle/>", peer, "closed", None),
        ],
    );
    let log = session.log();
    assert_eq!(undo::woke_opened_at(log, 3), 4, "收尾以后落的：照它自己");
    let out = replay(log, &zh);
    assert_eq!(out.len(), 2, "{out:?}");
    let idle = &out[0].1;
    assert_eq!(lm(idle)["turn"], 4u64);
    assert!(lm(idle)["woke"]["inTurn"].is_null());
    let cause = &lm(idle)["woke"]["causes"][0];
    assert_eq!(cause["kind"], "idle");
    assert_eq!(cause["session"], peer);
    assert_eq!(
        idle["content"]["text"], "会话 aabbccdd 回复 · 做完了✅",
        "同现场叫醒那一行（live::from_session），不是交给模型的原文"
    );
    let closed = &out[1].1;
    assert_eq!(
        closed["content"]["text"], "会话 aabbccdd 未打开，已停止等待",
        "不叫醒的照终端那一行"
    );
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}

/// 不进对话的一次请求记的账（主线 SU-1 的 `spent`：断了重来的那一次、压缩的摘要请求）。
fn spent() -> Vec<u8> {
    br#"{"k":"spent","usage":{"input":7,"output":2,"cache_read":0,"cache_write":0},"model":"fake/opencode-go/m1","at":1}"#
        .to_vec()
}

/// 一种摆法：名字、写在回报和这一轮最后一次回答中间的、没有 `spent` 的收尾以后、有 `spent` 的收尾以后。
type Case<'a> = (&'a str, &'a [Vec<u8>], Vec<Vec<u8>>, Vec<Vec<u8>>);

#[test]
fn spent_lines_change_nothing_about_the_woke_turn() {
    // 同上面头一条：回报在这一轮里落了盘、这一轮的请求都没带上，收尾以后叫醒一轮。`spent` 落在上一轮收尾和叫醒的那次回答中间
    // （叫醒的一轮头一次请求断了重来）、叫醒的一轮的自动压缩前面（压缩的摘要请求）、上一轮里回报以后（这一轮断了重来）：重放
    // 照没有它认（同主线 SU-2 的 `Turns`），发出的叫醒那一行和没有 `spent` 的逐条相同，轮号同现场。
    let zh = Words::load("zh").expect("编进程序的字");
    let root = scratch("spent");
    let auto = br#"{"k":"compact","upto":5,"trigger":"auto"}"#.to_vec();
    let woke = |head: &[Vec<u8>]| {
        let mut lines = head.to_vec();
        lines.push(reply("好的，收到了🙂", &[], 9));
        lines.push(record::end("completed", None));
        lines
    };
    let cases: [Case<'_>; 3] = [
        ("收尾以后", &[], woke(&[]), woke(&[spent()])),
        (
            "自动压缩前面",
            &[],
            woke(std::slice::from_ref(&auto)),
            woke(&[spent(), auto.clone()]),
        ),
        ("这一轮里", &[spent()], woke(&[]), woke(&[])),
    ];
    for (n, (case, mid, plain, with)) in cases.iter().enumerate() {
        let (a, first) = three(&root, &format!("p{n}"), false, plain);
        let (b, _) = three_with(&root, &format!("q{n}"), (false, mid), with);
        let want: Vec<Value> = replay(a.log(), &zh).into_iter().map(|o| o.1).collect();
        let got: Vec<Value> = replay(b.log(), &zh).into_iter().map(|o| o.1).collect();
        assert_eq!(want.len(), 1, "{case}：没有 spent 的 {want:?}");
        assert_eq!(got, want, "{case}");
        assert_eq!(
            lm(&got[0])["turn"],
            undo::woke_opened_at(a.log(), first),
            "{case}"
        );
        assert!(lm(&got[0])["woke"]["inTurn"].is_null(), "{case}");
    }
    std::fs::remove_dir_all(&root).ok();
}
