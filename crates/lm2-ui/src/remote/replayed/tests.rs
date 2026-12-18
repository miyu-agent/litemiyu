//! 重放时的回报（帮手五十四）：和现场 `_litemiyu/session/woke` 的 `causes` 同形，连着的并成一条，一轮进行中落的带 `inTurn`。

use lm2_core::jobs::Listed;
use lm2_core::record::read::{Call, JobNote, Kind, Record, Said};

use super::Marks;
use crate::json::Value;
use crate::remote::usage::Words;

fn said(text: &str) -> Record {
    Record {
        kind: Kind::User,
        text: text.into(),
        at: Some(1_000),
        ..Record::default()
    }
}

fn reply(calls: &[(&str, &str, String)]) -> Record {
    Record {
        kind: Kind::Assistant,
        calls: (calls.iter())
            .map(|(id, name, args)| Call {
                id: (*id).into(),
                name: (*name).into(),
                args: args.clone(),
            })
            .collect(),
        ..Record::default()
    }
}

fn result(call: &str, key: &str, fields: &[(&str, &str)], at: u64) -> Record {
    Record {
        kind: Kind::Tool,
        id: call.into(),
        at: Some(at),
        said: Some(Said {
            key: key.into(),
            one: false,
            fields: (fields.iter())
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
        }),
        ..Record::default()
    }
}

fn note(
    job: &str,
    report: &str,
    agent: bool,
    exit: Option<i64>,
    ms: Option<u64>,
    at: u64,
) -> Record {
    Record {
        kind: Kind::User,
        at: Some(at),
        text: format!("<command-ended job=\"{job}\" reason=\"{report}\">原文🙂</command-ended>"),
        job: Some(JobNote {
            job: job.into(),
            report: report.into(),
            exit,
            ms,
            agent,
            session: if agent {
                "子会话-1".into()
            } else {
                String::new()
            },
            quiet: report == "aborted",
            ..JobNote::default()
        }),
        ..Record::default()
    }
}

fn shell(command: &str, title: &str) -> String {
    format!(r#"{{"command":"{command}","description":"{title}","run_in_background":true}}"#)
}

/// 一条条读，交回每一条的（先发的、是不是回报），末尾再收一次。
fn run(
    marks: &mut Marks,
    words: &Words,
    rows: &[(Record, Option<u64>, bool)],
    listed: &[Listed],
) -> Vec<Value> {
    let mut out = Vec::new();
    for (i, (rec, turn, in_turn)) in rows.iter().enumerate() {
        let (sent, taken) = marks.read(words, (i as u64 + 1, rec), (*turn, *in_turn), listed);
        out.extend(sent);
        if !taken {
            out.push(Value::from(format!("照原来：第 {} 行", i + 1)));
        }
    }
    out.extend(marks.finish());
    out
}

fn lm(update: &Value) -> &Value {
    &update["_meta"]["litemiyu"]
}

#[test]
fn a_report_after_a_turn_replays_like_the_woke_notice() {
    let zh = Words::load("zh").expect("编进程序的字");
    let mut marks = Marks::default();
    let rows = vec![
        (said("跑一下🙂"), Some(1), false),
        (
            reply(&[("c1", "shell", shell("sleep 3; echo 完成🎉", "睡三秒😴"))]),
            Some(1),
            true,
        ),
        (
            result("c1", "shell/background", &[("job", "j1")], 1_100),
            Some(1),
            true,
        ),
        (
            note("j1", "exited", false, Some(0), Some(3_013), 4_200),
            Some(4),
            false,
        ),
        (reply(&[]), Some(4), true),
    ];
    let out = run(&mut marks, &zh, &rows, &[]);
    assert_eq!(out.len(), 5, "{out:?}");
    let woke = &out[3];
    assert_eq!(woke["sessionUpdate"], "user_message_chunk");
    assert_eq!(woke["content"]["text"], "后台命令完成 · 睡三秒😴 · 3s");
    assert_eq!(lm(woke)["turn"], 4u64);
    let causes = &lm(woke)["woke"]["causes"];
    assert_eq!(causes[0]["kind"], "command");
    assert_eq!(causes[0]["job"], "j1");
    assert_eq!(causes[0]["title"], "睡三秒😴");
    assert_eq!(causes[0]["line"], "后台命令完成 · 睡三秒😴 · 3s");
    assert!(
        lm(woke)["woke"]["inTurn"].is_null(),
        "一轮以后落的不带 inTurn"
    );
    assert!(
        !woke.to_string().contains("command-ended"),
        "不再是交给模型的原文"
    );
    assert_eq!(out[4], Value::from("照原来：第 5 行"), "回答照原来");
}

#[test]
fn reports_in_a_row_are_one_line_each_in_one_update_and_a_report_mid_turn_says_so() {
    let zh = Words::load("zh").expect("编进程序的字");
    let mut marks = Marks::default();
    let agent = r#"{"description":"查资料🔍","prompt":"查"}"#.to_owned();
    let rows = vec![
        (said("一起跑🏃"), Some(1), false),
        (
            reply(&[
                ("c1", "shell", shell("make", "编译🔨")),
                ("c2", "subagent", agent),
            ]),
            Some(1),
            true,
        ),
        (
            result("c1", "shell/background", &[("job", "j1")], 10_000),
            Some(1),
            true,
        ),
        (
            result(
                "c2",
                "agent/started",
                &[
                    ("job", "j2"),
                    ("title", "查资料🔍"),
                    ("session", "子会话-1"),
                ],
                10_000,
            ),
            Some(1),
            true,
        ),
        // 一轮进行中落的：同一轮，带 inTurn。
        (
            note("j1", "exited", false, Some(2), Some(500), 10_600),
            Some(1),
            true,
        ),
        (reply(&[]), Some(1), true),
        // 一轮收了尾以后连着落的两条：一条，轮号是头一条的。
        (note("j2", "done", true, None, None, 75_000), Some(7), false),
        (
            Record {
                kind: Kind::User,
                text: "还有一句🙂".into(),
                from: Some("子会话-1".into()),
                ..Record::default()
            },
            Some(7),
            true,
        ),
        (reply(&[]), Some(7), true),
    ];
    let out = run(&mut marks, &zh, &rows, &[]);
    let chunks: Vec<&Value> = out.iter().filter(|v| v.is_object()).collect();
    assert_eq!(chunks.len(), 2, "{out:?}");
    let mid = chunks[0];
    assert_eq!(lm(mid)["woke"]["inTurn"], true);
    assert_eq!(lm(mid)["turn"], 1u64);
    assert_eq!(mid["content"]["text"], "后台命令失败 · 编译🔨 · 退出码 2");
    let after = chunks[1];
    assert_eq!(lm(after)["turn"], 7u64);
    let causes = lm(after)["woke"]["causes"].as_array().expect("几条");
    assert_eq!(causes.len(), 2, "连着的并成一条");
    assert_eq!(
        causes[0]["line"], "后台任务完成 · 查资料🔍 · 1m 05s",
        "子代理照两条记录的时刻"
    );
    assert_eq!(
        (
            causes[1]["kind"].as_str(),
            causes[1]["job"].as_str(),
            causes[1]["title"].as_str()
        ),
        (Some("message"), Some("j2"), Some("查资料🔍"))
    );
    assert_eq!(causes[1]["line"], "从子代理 j2 收到消息");
    assert_eq!(
        after["content"]["text"],
        "后台任务完成 · 查资料🔍 · 1m 05s\n从子代理 j2 收到消息"
    );
}

#[test]
fn a_report_left_from_last_time_and_strangers_messages() {
    let en = Words::load("en").expect("编进程序的字");
    let mut marks = Marks::default();
    // 派它的那一步不在日志里读到的（撤回了）：标题照任务表；表里也没有的写编号。
    let listed = [Listed {
        job: "j3".into(),
        what: "command",
        title: "睡三十秒😴".into(),
        ended: Some("aborted"),
        took_ms: 0,
    }];
    let rows = vec![
        (
            note("j3", "aborted", false, None, None, 9_000),
            Some(1),
            false,
        ),
        (
            note("j4", "aborted", false, None, None, 9_000),
            Some(1),
            true,
        ),
        (
            Record {
                kind: Kind::User,
                text: "别的会话说的🙂".into(),
                from: Some("别的会话".into()),
                ..Record::default()
            },
            Some(1),
            true,
        ),
    ];
    let out = run(&mut marks, &en, &rows, &listed);
    assert_eq!(out.len(), 1, "{out:?}");
    let causes = lm(&out[0])["woke"]["causes"].as_array().expect("几条");
    assert_eq!(causes[0]["title"], "睡三十秒😴");
    assert!(
        causes[0]["line"].as_str().is_some_and(
            |l| l.contains("睡三十秒😴") && l.starts_with("Background command stopped")
        ),
        "{causes:?}"
    );
    assert_eq!(causes[1]["title"], "");
    assert!(
        causes[1]["line"].as_str().is_some_and(|l| l.contains("j4")),
        "{causes:?}"
    );
    // 对不上子代理的是别的会话发来的话（AD-54）：同现场叫醒那一轮的起因，名字不知道的只写编号。
    assert_eq!(causes[2]["kind"], "session");
    assert_eq!(causes[2]["session"], "别的会话");
    assert_eq!(causes[2]["job"], "");
    assert_eq!(causes[2]["line"], "Message from session 别的会话");
}

/// 别的会话来的话、空了的通知写成叫醒那一轮的起因（AD-54）：同终端正文那一行；名字里的换行、控制字符去掉，中文、表情原样。
#[test]
fn messages_and_idle_notices_from_other_sessions_read_like_the_terminal() {
    use crate::remote::live::from_session;
    let zh = Words::load("zh").expect("编进程序的字");
    let id = "0011223344556677-aabbccdd";
    let c = from_session(&zh, 7, id, Some("写周报📝\n第二行"), None);
    assert_eq!((c.kind, c.job.as_str(), c.seq), ("session", "", 7));
    assert_eq!(c.title, "写周报📝 第二行");
    assert_eq!(c.line, "从会话 aabbccdd「写周报📝 第二行」收到消息");
    assert_eq!(c.json()["session"], id);
    let c = from_session(&zh, 8, id, None, None);
    assert_eq!(c.line, "从会话 aabbccdd 收到消息");
    let c = from_session(&zh, 9, id, Some("乙🅱️"), Some("做完了✅\n细节"));
    assert_eq!(c.kind, "idle");
    assert!(
        c.line.starts_with("会话 aabbccdd「乙🅱️」回复"),
        "{}",
        c.line
    );
    assert!(c.line.ends_with("做完了✅ 细节"), "{}", c.line);
}

/// 子代理的会话里父会话交代的、发来的话（`from` 是父会话）照原来的样子重放，不当成别的会话来的话（AD-54）。
#[test]
fn the_parents_words_in_a_subagent_replay_stay_plain() {
    let zh = Words::load("zh").expect("编进程序的字");
    let mut marks = Marks::default().with_data(None, Some("父会话👪".into()));
    let rows = vec![(
        Record {
            kind: Kind::User,
            text: "查一下测试🧪".into(),
            from: Some("父会话👪".into()),
            ..Record::default()
        },
        Some(1),
        false,
    )];
    let out = run(&mut marks, &zh, &rows, &[]);
    assert_eq!(out, vec![Value::from("照原来：第 1 行")]);
}

/// 被停下的子代理自己的会话（`agents/view`，帮手一百一十四）：它停下时收摊写的回报（子代理 `aborted`、后台命令 `restarted`）照它
/// 停下的原因写「已停止」，同父会话的列表（AD-72）；没给原因的（没被停、上次退出时停的）照原样。
#[test]
fn reports_cut_off_by_its_own_stop_take_the_reason_it_was_stopped_for() {
    let zh = Words::load("zh").expect("编进程序的字");
    let rows = vec![
        (note("j1", "aborted", true, None, None, 9_000), None, false),
        (
            note("j2", "restarted", false, None, Some(3_000), 9_000),
            None,
            false,
        ),
    ];
    let lines = |marks: &mut Marks| -> Vec<String> {
        let out = run(marks, &zh, &rows, &[]);
        (out[0]["_meta"]["litemiyu"]["woke"]["causes"]
            .as_array()
            .expect("表")
            .iter())
        .map(|c| c["line"].as_str().unwrap_or_default().to_owned())
        .collect()
    };
    let mut stopped = Marks::default();
    stopped.stopped(Some("stopped"));
    // 人停的那一种不带后缀（同父会话列表里「（已停止）」那一项的回报那一行）。
    assert_eq!(
        lines(&mut stopped),
        ["后台任务已停止 · j1", "后台命令已停止 · j2"]
    );
    let mut plain = Marks::default();
    plain.stopped(Some("aborted"));
    assert!(
        lines(&mut plain)
            .iter()
            .all(|l| l.contains("上次退出时已停止"))
    );
    assert!(
        lines(&mut Marks::default())
            .iter()
            .all(|l| l.contains("上次退出时已停止"))
    );
}
