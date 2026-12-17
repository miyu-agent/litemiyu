//! 日志读回成推送：一轮的先后同会话线程交的（`relay.rs`），排着的话、`!` 命令、出错的收尾。

use lm2_core::openai::{Call, Reply};
use lm2_core::record::{self, Record, Timing};

use super::Replay;
use crate::core::{Block, EndReason, Push};

/// 读一份日志（一行一条记录），交回推送（钟不比）。
fn replayed(lines: &[Vec<u8>]) -> Vec<Push> {
    let mut replay = Replay::new(false);
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        replay.read(i, Record::parse(line, false).expect("读得懂"), &mut out);
    }
    replay.finish(true, &mut out);
    out.into_iter()
        .filter(|p| !matches!(p, Push::Clock(_)))
        .collect()
}

fn reply(text: &str, calls: &[&str]) -> Reply {
    Reply {
        text: text.into(),
        calls: calls
            .iter()
            .map(|id| Call {
                id: (*id).into(),
                name: "read".into(),
                arguments: "{}".into(),
            })
            .collect(),
        ..Reply::default()
    }
}

#[test]
fn a_turn_reads_back_in_the_order_the_session_thread_pushed() {
    let timing = |seen| Timing {
        seen,
        ms: 100,
        ..Timing::default()
    };
    let lines = vec![
        record::user("看看", None),
        record::assistant_timed(&reply("", &["c1"]), "fake/m1", Some(&timing(1))),
        record::tool("c1", "read", true, "内容"),
        record::user("插一句", None),
        record::assistant_timed(&reply("好了", &[]), "fake/m1", Some(&timing(4))),
        record::end("completed", None),
    ];
    let pushes = replayed(&lines);
    let start = |index, block| Push::BlockStart { index, block };
    let delta = |index, text: &str| Push::Delta {
        index,
        text: text.into(),
    };
    let sent = |seen| Push::Sent {
        seen,
        changed: false,
        summary: false,
    };
    let model = || Push::Model {
        endpoint: "fake".into(),
        model: "m1".into(),
    };
    let usage = Push::Usage(crate::core::Usage::default());
    assert_eq!(
        pushes[0],
        Push::Said {
            seq: 1,
            text: "看看".into()
        }
    );
    assert_eq!(
        pushes[1],
        Push::TurnStarted(1, Some(1)),
        "第一次回答认出一轮开始"
    );
    assert_eq!(
        pushes[2..10],
        [
            sent(1),
            Push::Heard(1),
            start(0, Block::ToolCall("read".into())),
            delta(0, "{}"),
            Push::BlockEnd(0),
            model(),
            Push::Calls(vec!["c1".into()]),
            usage.clone(),
        ]
    );
    assert!(
        matches!(&pushes[11], Push::ToolResult { call_id, text, .. } if call_id == "c1" && text == "内容")
    );
    assert_eq!(
        pushes[12],
        Push::Said {
            seq: 4,
            text: "插一句".into()
        },
        "插的话照你说的画"
    );
    assert_eq!(
        pushes[13..15],
        [sent(4), Push::Heard(4)],
        "下一次请求听到了它"
    );
    assert_eq!(pushes.last(), Some(&Push::TurnEnded(EndReason::Completed)));
}

#[test]
fn a_bang_starts_its_own_turn_and_a_failure_is_told_before_the_end() {
    let ran = lm2_core::bang::Ran {
        exit: Some(0),
        ms: 5,
        text: "a.txt\n".into(),
        ..lm2_core::bang::Ran::default()
    };
    let lines = vec![
        record::shell("<block/>", None, "ls", &ran),
        record::end("error", Some(("auth", "HTTP 401: bad key"))),
        record::user("没收尾就关了窗口", None),
        record::assistant(&reply("说到一半", &[]), "fake/m1"),
    ];
    let pushes = replayed(&lines);
    assert_eq!(
        pushes[..3],
        [
            Push::Said {
                seq: 1,
                text: "ls".into()
            },
            Push::ShellAsked(1),
            Push::TurnStarted(1, Some(1)),
        ]
    );
    assert!(matches!(&pushes[3], Push::ShellRan(r) if r.text == "a.txt\n" && r.exit == Some(0)));
    assert!(
        matches!(&pushes[4], Push::CallFailed(e) if e.class == "auth" && e.status == Some(401))
    );
    assert_eq!(pushes[5], Push::TurnEnded(EndReason::Error));
    assert_eq!(pushes[7], Push::TurnStarted(3, Some(3)));
    assert_eq!(
        pushes.last(),
        Some(&Push::TurnEnded(EndReason::Interrupted)),
        "没收尾的一轮打开时照打断收"
    );
}

/// 问人的两种记录（阶段 3）：答了的推「问了」「定了」，结果照给人看的那一句算被拒；还没答就有了结果的（打断了）什么都不推；
/// 补完了还没答的也不推（CT-3b 以前会话还在等时推「问了」、界面打开抽屉，删了 `ask_user` 以后没有还在等的）。
#[test]
fn asks_read_back_as_the_drawer_saw_them() {
    use crate::compat::event::Decision;
    use crate::core::{Asking, ToolStatus};
    let shell = |id: &str| Reply {
        calls: vec![Call {
            id: id.into(),
            name: "shell".into(),
            arguments: r#"{"command":"git push --force"}"#.into(),
        }],
        ..Reply::default()
    };
    // 旧日志里被拒的那一步（RM-1 以后程序里不再出这一句，旧日志里照旧有）。
    let denied = lm2_core::tools::Said {
        key: "core/tool-results/denied-with-reason",
        fields: vec![("reason", "先别推".to_owned())],
        one: false,
    };
    let denied_output = "The user denied the call and said \"先别推\".";
    let lines = vec![
        record::user("推一下", None),
        record::assistant(&shell("c1"), "fake/m1"),
        record::ask("c1", Some("git_force_push"), Some(1_800_000_300_000)),
        record::answer("c1", "deny", Some("先别推"), None),
        record::tool_said("c1", "shell", false, denied_output, Some(&denied), false),
        record::assistant(&shell("c2"), "fake/m1"),
        record::ask("c2", Some("git_force_push"), None),
        record::tool_said("c2", "shell", false, "cancelled", None, true),
        record::assistant(&shell("c3"), "fake/m1"),
        record::ask("c3", Some("git_force_push"), None),
    ];
    let pushes = replayed(&lines);
    let asking: Vec<&Asking> = pushes
        .iter()
        .filter_map(|p| match p {
            Push::Asking(a) => Some(a),
            _ => None,
        })
        .collect();
    assert_eq!(
        asking.len(),
        2,
        "c1 问了、定了；c2 打断了、c3 停了的不推：{asking:?}"
    );
    assert!(
        matches!(asking[0], Asking::Approval(a) if a.call_id == "c1" && a.expires_at.is_some())
    );
    assert!(matches!(asking[1], Asking::Decided(d)
        if d.call_id == "c1" && d.decision == Decision::Deny && d.reason.as_deref() == Some("先别推")));
    let status = |id: &str| {
        pushes.iter().find_map(|p| match p {
            Push::ToolResult {
                call_id, status, ..
            } if call_id == id => Some(*status),
            _ => None,
        })
    };
    assert_eq!(status("c1"), Some(ToolStatus::Denied));
    assert_eq!(status("c2"), Some(ToolStatus::Cancelled));
}

/// RM-1：「把别的 agent 当模型」去掉以前的日志（`{"k":"acp",…}` 那一条由日志那一层照设置行收下，不到这里，整份日志见端到端的
/// `old_agent_log.rs`）：`acp_*` 的调用照普通的工具名推；`hazard` 是 `agent` 的问人记录同别的旧确认一样推「问了」「定了」（界面照它写「不允许」那一行）。
#[test]
fn an_old_agent_session_reads_back_like_any_other() {
    use crate::compat::event::Decision;
    use crate::core::Asking;
    let call = |id: &str, name: &str| Reply {
        calls: vec![Call {
            id: id.into(),
            name: name.into(),
            arguments:
                r#"{"title":"Run touch made 😀","kind":"execute","input":{"command":"touch made"}}"#
                    .into(),
        }],
        ..Reply::default()
    };
    let lines = vec![
        record::user("要权限 🙂", None),
        record::ask("call_2", Some("agent"), None),
        record::answer("call_2", "deny", Some("别动 🙅"), None),
        record::assistant(&call("call_2", "acp_execute"), "agent/smart"),
        record::tool("call_2", "acp_execute", false, "denied"),
        record::assistant_timed(&reply("没做。", &[]), "agent/smart", None),
        record::end("completed", None),
    ];
    let pushes = replayed(&lines);
    let asking: Vec<&Asking> = pushes
        .iter()
        .filter_map(|p| match p {
            Push::Asking(a) => Some(a),
            _ => None,
        })
        .collect();
    assert!(
        matches!(asking.as_slice(), [Asking::Approval(a), Asking::Decided(d)]
        if a.call_id == "call_2" && d.decision == Decision::Deny && d.reason.as_deref() == Some("别动 🙅")),
        "{asking:?}"
    );
    assert!(
        pushes
            .iter()
            .any(|p| matches!(p, Push::ToolResult { call_id, .. } if call_id == "call_2")),
        "{pushes:?}"
    );
    assert!(
        format!("{pushes:?}").contains("acp_execute"),
        "照普通的工具名推：{pushes:?}"
    );
}

#[test]
fn an_auto_compaction_before_the_first_answer_belongs_to_the_turn_the_words_opened() {
    // 2026-11-30 帮手九十六（帮手九十七长跑第 111 步）：你说了一句、上下文过线，第一次请求以前先自动压缩。会话线程照那句话开这一轮
    // （`undo.rs` 的 `earlier` 也不把自动压缩认成开头）；读回来原来照压缩那一条单开一轮、不带开它的话，那句话没归到哪一轮。
    let compaction = |trigger: &str| record::Compaction {
        trigger: trigger.into(),
        summary: "摘要：先前的几句 📝".into(),
        before: 120_000,
        after: 9_000,
        ..record::Compaction::default()
    };
    let lines = vec![
        record::user("过线以后的一句 🔗", None),
        record::compact(&compaction("auto")),
        record::assistant_timed(&reply("好了", &[]), "fake/m1", None),
        record::end("completed", None),
        record::compact(&compaction("manual")),
        record::end("completed", None),
    ];
    let started: Vec<_> = replayed(&lines)
        .into_iter()
        .filter(|p| matches!(p, Push::TurnStarted(..)))
        .collect();
    assert_eq!(
        started,
        [Push::TurnStarted(1, Some(1)), Push::TurnStarted(5, None)],
        "自动压缩接着那句话开的一轮；手动压缩照旧单开、不带话"
    );
}

/// 会话当中换了预设（2026-11-30）：日志里另记的那一条补发成「换成了」（正文那一行旁白），和前一次一样的（头一行带的那一格、
/// 重复的一条）不补；只列你说的话的不读。
#[test]
fn a_preset_switch_reads_back_once_per_change() {
    let lines: Vec<Vec<u8>> = [
        r#"{"k":"user","text":"第一句😀","preset":{"name":"full"}}"#,
        r#"{"k":"end","reason":"completed"}"#,
        r#"{"k":"preset","preset":{"name":"bare"},"at":1}"#,
        r#"{"k":"preset","preset":{"name":"bare"},"at":2}"#,
        r#"{"k":"preset","preset":{"name":"只读😀","unlisted":false,"features":{"read":true}},"at":3}"#,
        r#"{"k":"preset","preset":{"name":"full"},"at":4}"#,
    ]
    .iter()
    .map(|l| l.as_bytes().to_vec())
    .collect();
    let set: Vec<String> = replayed(&lines)
        .into_iter()
        .filter_map(|p| match p {
            Push::PresetSet(name) => Some(name),
            _ => None,
        })
        .collect();
    assert_eq!(set, ["bare", "只读😀", "full"]);
    let mut light = Replay::new(true);
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        light.read(i, Record::parse(line, true).expect("读得懂"), &mut out);
    }
    assert!(!out.iter().any(|p| matches!(p, Push::PresetSet(_))));
}

/// 读回时大段的字挪进推送（帮手一百四十一，P1：不再复制一份）：你说的话、收成块的粘贴、回答、工具的结果交给界面的字和日志里的
/// 一字不差，中文、表情结尾的也一样。
#[test]
fn long_words_read_back_unchanged_when_moved_into_the_pushes() {
    let pasted: String = (0..2000)
        .map(|i| format!("{i:06} 一段粘贴的字 😀\n"))
        .collect();
    let said = format!("看看这一大段：{pasted}最后一句🇨🇳");
    let label = "[已粘贴 2000 行]";
    let from = "看看这一大段：".len();
    let to = from + pasted.len();
    let output = "工具的输出，中文结尾👍🏻".repeat(500);
    let answer = "回答的正文，表情结尾🎉".repeat(300);
    let lines = vec![
        record::user_pasted(&said, None, None, &[], &[(from, to, label)]),
        record::assistant_timed(&reply("", &["c1"]), "fake/m1", None),
        record::tool("c1", "read", true, &output),
        record::assistant_timed(&reply(&answer, &[]), "fake/m1", None),
        record::end("completed", None),
    ];
    let pushes = replayed(&lines);
    assert_eq!(pushes[0], Push::Said { seq: 1, text: said });
    assert_eq!(
        pushes[1],
        Push::Pasted {
            seq: 1,
            blocks: vec![(from, to, label.to_owned())],
        }
    );
    assert!(
        pushes
            .iter()
            .any(|p| matches!(p, Push::ToolResult { text, .. } if *text == output)),
        "工具的结果整段交给界面"
    );
    assert!(
        pushes
            .iter()
            .any(|p| matches!(p, Push::Delta { text, .. } if *text == answer)),
        "回答的正文整段交给界面"
    );
}

/// SA-1a：读回的「派出去了」「报回来了」带着日志里记的时刻（界面照它算读秒，切回来、重开接着原来的）；派它的那一条没记时刻的
/// 照前一条记录的。
#[test]
fn replayed_starts_and_reports_carry_when_they_happened() {
    let started = br#"{"k":"tool","id":"c1","name":"subagent","ok":true,"output":"Started j1.","said":{"key":"agent/started","fields":{"job":"j1","title":"Look","session":"k1"}},"at":1000}"#;
    let bare = br#"{"k":"tool","id":"c2","name":"subagent","ok":true,"output":"Started j2.","said":{"key":"agent/started","fields":{"job":"j2","title":"Two","session":"k2"}}}"#;
    let report = br#"{"k":"user","text":"<subagent-report>","job":"j1","report":"done","agent":true,"session":"k1","out":"ok","at":5000}"#;
    let out = replayed(&[started.to_vec(), bare.to_vec(), report.to_vec()]);
    let starts: Vec<(String, Option<u64>)> = out
        .iter()
        .filter_map(|p| match p {
            Push::JobStarted(s) => Some((s.job.clone(), s.at)),
            _ => None,
        })
        .collect();
    assert_eq!(
        starts,
        [
            ("j1".to_string(), Some(1000)),
            ("j2".to_string(), Some(1000))
        ],
        "{out:?}"
    );
    let ended = out.iter().find_map(|p| match p {
        Push::ChildEnded(e) => Some(e.at),
        _ => None,
    });
    assert_eq!(ended, Some(Some(5000)), "{out:?}");
}

/// 经通道办的内层调用（CT-1d）：挂到外层那一步（照外层的编号）；人用 `!` 打的命令里的（外层编号空的）挂到前面那一条命令；
/// 只列你说的话的不推。工具结果、外层的那一条照旧。
#[test]
fn inner_records_read_back_under_their_outer_step_or_bang() {
    let ask = record::user("写一下", None);
    let answer = record::assistant(&reply("", &["c1"]), "fake/m1");
    let inner = |parent: &str, id: &str, name: &str| {
        format!(r#"{{"k":"inner","parent":"{parent}","id":"{id}","name":"{name}","ok":true,"output":"写好了😀\r\n"}}"#)
            .into_bytes()
    };
    let tool = br#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"done"}"#.to_vec();
    let end = record::end("completed", None);
    let ran = lm2_core::bang::Ran {
        exit: Some(0),
        ms: 3,
        ..lm2_core::bang::Ran::default()
    };
    let bang = record::shell("<block/>", None, "tool jobs", &ran);
    let lines = [
        ask,
        answer,
        inner("c1", "c1.i1", "write"),
        inner("c1", "c1.i2", "mcp__probe__echo"),
        tool,
        end,
        bang,
        inner("", "i3", "jobs"),
    ];
    let inners = |out: &[Push]| -> Vec<(String, Option<u64>, String)> {
        out.iter()
            .filter_map(|p| match p {
                Push::Inner {
                    call, shell, name, ..
                } => Some((call.clone(), *shell, name.clone())),
                _ => None,
            })
            .collect()
    };
    let out = replayed(&lines);
    assert_eq!(
        inners(&out),
        [
            ("c1".to_owned(), None, "write".to_owned()),
            ("c1".to_owned(), None, "mcp__probe__echo".to_owned()),
            (String::new(), Some(7), "jobs".to_owned()),
        ]
    );
    // 别的推送同这几行是认不出的记录时一样（CT-1a 时内层记录读成「别的」；序号不变）。
    let without: Vec<Vec<u8>> = lines
        .iter()
        .map(|l| match l.starts_with(br#"{"k":"inner""#) {
            true => br#"{"k":"future"}"#.to_vec(),
            false => l.clone(),
        })
        .collect();
    let others: Vec<String> = out
        .iter()
        .filter(|p| !matches!(p, Push::Inner { .. } | Push::InnerDone { .. }))
        .map(|p| format!("{p:?}"))
        .collect();
    let plain: Vec<String> = replayed(&without)
        .iter()
        .map(|p| format!("{p:?}"))
        .collect();
    assert_eq!(others, plain);
    // 只列你说的话：不推。
    let mut light = Replay::new(true);
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        light.read(i, Record::parse(line, true).expect("读得懂"), &mut out);
    }
    assert!(inners(&out).is_empty());
}

mod thought;
