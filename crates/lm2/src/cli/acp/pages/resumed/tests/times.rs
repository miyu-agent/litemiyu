//! 重开以后时间线上每一步的用时同现场（2026-12-16 帮手一百五十八）：项目主人在真机上看到一轮四条命令现场是 99 ms、87 ms、139 ms、
//! 1.0 s，杀掉应用重开、载入同一个会话以后是 462 ms、978 ms、611 ms、1.8 s，思考也差 0.1 秒。现场的应用照「开始跑」到「做完」
//! 算命令、照「第一段思考」到「下一块开始」算思考；重放原来给的是「模型开始写这个调用」的时刻和思考「最后一段」的时刻。
//!
//! 日志照模拟器上一轮真实的记下（h158 runs/new-times/session-log.txt：每次请求先想约 0.4 秒、停 0.3 秒，再写约 0.5 秒的参数；
//! 第一次一条 `sleep 0.1`，第二次一次写两条 `sleep 0.3`、`sleep 0.05`，第三次 `sleep 1`；那时应用现场写的是 119 ms、319 ms、
//! 61 ms、1.0 s，思考都是 0.7s）。

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use lm2_core::openai::{Call, Reply};
use lm2_core::store::{self, now_ms};
use lm2_core::turn::Event;
use lm2_ui::json::Value;

use super::super::super::super::compaction::Compactions;
use super::super::super::super::live::Shared;
use super::super::super::super::wire::Wire as Live;
use super::{MODEL, Wire, ctx, scratch, whole};

/// 一次回答（`k:"assistant"`，同核心写的）：思考、调用（模型起的编号、命令），整次用的毫秒、每块的起止、落盘的时刻。
fn answer(calls: &[(&str, &str)], ms: u64, spans: &str, at: u64) -> String {
    let calls: Vec<String> = (calls.iter())
        .map(|(id, cmd)| {
            format!(r#"{{"id":"{id}","name":"shell","args":"{{\"command\": \"{cmd}\", \"description\": \"睡一下😴\"}}"}}"#)
        })
        .collect();
    format!(
        r#"{{"k":"assistant","reasoning":"第0段思考🤔。第1段思考🤔。","calls":[{}],"usage":{{"input":10,"output":2,"cache_read":0,"cache_write":0}},"model":"{MODEL}","seen":1,"first":5,"ms":{ms},"spans":{spans},"at":{at}}}"#,
        calls.join(",")
    )
}

fn result(id: &str, out: &str, at: u64) -> String {
    format!(
        r#"{{"k":"tool","id":"{id}","name":"shell","ok":true,"output":"{out}\n","said":{{"key":"shell/done","one":true,"fields":{{"count":"1"}}}},"at":{at}}}"#
    )
}

/// 重放出来的那几条里 `kind` 的、`_meta.litemiyu` 的那一格（按先后）。
fn meta<'a>(updates: &'a [Value], kind: &str, key: &str) -> Vec<&'a Value> {
    (updates.iter())
        .filter(|u| u["sessionUpdate"].as_str() == Some(kind))
        .filter(|u| kind != "tool_call_update" || u["status"].as_str() == Some("completed"))
        .map(|u| &u["_meta"]["litemiyu"][key])
        .collect()
}

#[test]
fn replayed_steps_take_as_long_as_they_did_live() {
    let root = scratch("times");
    let session = store::create(&root, "s1", &root, MODEL).expect("建得了");
    let log = Arc::clone(session.log());
    let put = |line: String| log.append(line.as_bytes()).expect("写得进");
    put(r#"{"k":"user","text":"TIMES","at":1797361371404}"#.to_owned());
    put(answer(
        &[("call_a", "sleep 0.1; echo A")],
        1304,
        "[[0,5,403],[2,703,1204]]",
        1_797_361_372_711,
    ));
    put(result("call_a", "A", 1_797_361_372_830));
    put(answer(
        &[
            ("call_b", "sleep 0.3; echo B"),
            ("call_c", "sleep 0.05; echo C"),
        ],
        1806,
        "[[0,1,401],[2,702,1202],[3,1304,1703]]",
        1_797_361_374_636,
    ));
    put(result("call_b", "B", 1_797_361_374_955));
    put(result("call_c", "C", 1_797_361_375_017));
    put(answer(
        &[("call_d", "sleep 1; echo D")],
        1305,
        "[[0,2,402],[2,703,1204]]",
        1_797_361_376_320,
    ));
    put(result("call_d", "D", 1_797_361_377_336));
    put(r#"{"k":"end","reason":"completed","at":1797361378038}"#.to_owned());
    let wire = Wire::default();
    let ctx = ctx(&wire);
    let updates: Vec<Value> = whole(&ctx, &root, &log)
        .into_iter()
        .map(|(_, u)| u)
        .collect();
    // 命令：从开始跑（回答落盘、同一次回答里上一条做完）到做完。
    let ran: Vec<(u64, u64)> = (meta(&updates, "tool_call_update", "ranAt").into_iter())
        .zip(meta(&updates, "tool_call_update", "ranMs"))
        .map(|(at, ms)| {
            (
                at.as_u64().expect("有 ranAt"),
                ms.as_u64().expect("有 ranMs"),
            )
        })
        .collect();
    assert_eq!(
        ran,
        vec![
            (1_797_361_372_711, 119),
            (1_797_361_374_636, 319),
            (1_797_361_374_955, 62),
            (1_797_361_376_320, 1016),
        ],
        "每一条命令真跑的起止：{updates:?}"
    );
    // 原来就有的几格照旧（模型开始写这个调用的时刻、终端这一步的用时）。
    let took: Vec<_> = meta(&updates, "tool_call_update", "tookMs")
        .into_iter()
        .filter_map(Value::as_u64)
        .collect();
    assert_eq!(took, vec![720, 1423, 883, 1618]);
    // 思考：第一段到下一块（这里是调用）开始。
    let thought: Vec<_> = meta(&updates, "agent_thought_chunk", "tookMs")
        .into_iter()
        .filter_map(Value::as_u64)
        .collect();
    assert_eq!(thought, vec![698, 701, 701], "{updates:?}");
}

/// 后面没有别的块的思考到最后一段为止；别的块在思考结束以前就开始了的不算（交错的）。
#[test]
fn a_thought_with_nothing_after_it_ends_with_its_last_piece() {
    let root = scratch("times-alone");
    let session = store::create(&root, "s1", &root, MODEL).expect("建得了");
    let log = Arc::clone(session.log());
    let put = |line: String| log.append(line.as_bytes()).expect("写得进");
    put(r#"{"k":"user","text":"想一想","at":1000}"#.to_owned());
    put(answer(&[], 900, "[[0,100,500]]", 10_000));
    put(answer(&[], 900, "[[0,100,500],[1,50,90]]", 20_000));
    put(r#"{"k":"end","reason":"completed","at":20001}"#.to_owned());
    let wire = Wire::default();
    let ctx = ctx(&wire);
    let updates: Vec<Value> = whole(&ctx, &root, &log)
        .into_iter()
        .map(|(_, u)| u)
        .collect();
    let thought: Vec<_> = meta(&updates, "agent_thought_chunk", "tookMs")
        .into_iter()
        .filter_map(Value::as_u64)
        .collect();
    assert_eq!(thought, vec![400, 400]);
}

/// 现场：做完的那一条带上同样的两格。头一条从回答收完的那一刻算，同一次回答里后一条从前一条做完的那一刻算；经命令调的（内层）
/// 不带；新的一次请求从头算。
#[test]
fn live_steps_carry_when_they_ran() {
    let root = scratch("times-live");
    let wire = Wire::default();
    let ctx = ctx(&wire);
    let line = Cell::new(0);
    let told = RefCell::new(Vec::new());
    let prep = Shared::default();
    let mut live = Live {
        rpc: &ctx.rpc,
        session: "s1",
        cwd: &root,
        human: &ctx.human,
        steps: Vec::new(),
        line: &line,
        compactions: Compactions::new(&ctx.rpc, "s1", &ctx.words, &ctx.compaction),
        told: &told,
        book: (None, MODEL),
        live: (&prep, ctx.usage.as_deref()),
    };
    let reply = Reply {
        calls: vec![
            Call {
                id: "c1".into(),
                name: "shell".into(),
                arguments: r#"{"command":"sleep 0.1"}"#.into(),
            },
            Call {
                id: "c2".into(),
                name: "shell".into(),
                arguments: r#"{"command":"sleep 0.05"}"#.into(),
            },
        ],
        ..Reply::default()
    };
    live.event(Event::Request {
        seen: 1,
        changed: false,
    });
    let before = now_ms();
    live.event(Event::Replied {
        reply: &reply,
        first_ms: Some(5),
        ms: 1300,
        cut: None,
    });
    let replied = now_ms();
    for (id, args) in [
        ("c1", r#"{"command":"sleep 0.1"}"#),
        ("c2", r#"{"command":"sleep 0.05"}"#),
    ] {
        live.event(Event::Step {
            id,
            name: "shell",
            args,
        });
        std::thread::sleep(std::time::Duration::from_millis(30));
        if id == "c1" {
            // 经命令调的一件：不带。
            live.event(Event::Inner {
                parent: "c1",
                id: "c1.i1",
                name: "history",
                args: r#"{"query":"甲😀"}"#,
                cwd: None,
            });
            live.event(Event::InnerDone {
                parent: "c1",
                id: "c1.i1",
                ok: true,
                output: "找到 1 处🔍",
                said: None,
            });
        }
        live.event(Event::StepDone {
            id,
            ok: true,
            output: "好了✅".into(),
            said: None,
        });
    }
    let after = now_ms();
    // 新的一次请求：没收完回答以前做完的（不会有）不带开始的时刻。
    live.event(Event::Request {
        seen: 5,
        changed: false,
    });
    live.event(Event::Step {
        id: "c9",
        name: "shell",
        args: r#"{"command":"true"}"#,
    });
    live.event(Event::StepDone {
        id: "c9",
        ok: true,
        output: String::new().into(),
        said: None,
    });
    let updates = wire.updates();
    let done: Vec<&Value> = (updates.iter())
        .filter(|u| {
            u["sessionUpdate"].as_str() == Some("tool_call_update")
                && u["status"].as_str() == Some("completed")
        })
        .collect();
    let ids: Vec<_> = done
        .iter()
        .map(|u| u["toolCallId"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(ids, vec!["1/c1.i1", "1/c1", "1/c2", "5/c9"], "{updates:?}");
    let lm = |k: usize, key: &str| done[k]["_meta"]["litemiyu"][key].as_u64();
    assert_eq!(
        (lm(0, "ranAt"), lm(0, "ranMs")),
        (None, None),
        "内层的不带：{:?}",
        done[0]
    );
    let (a1, m1) = (
        lm(1, "ranAt").expect("头一条带"),
        lm(1, "ranMs").expect("头一条带"),
    );
    assert!(
        (before..=replied).contains(&a1),
        "从回答收完算起：{before} {a1} {replied}"
    );
    assert!(m1 >= 30 && a1 + m1 <= after, "{a1} {m1} {after}");
    let (a2, m2) = (
        lm(2, "ranAt").expect("第二条带"),
        lm(2, "ranMs").expect("第二条带"),
    );
    assert_eq!(a2, a1 + m1, "从上一条做完算起");
    assert!(m2 >= 30 && a2 + m2 <= after);
    assert_eq!(
        (lm(3, "ranAt"), lm(3, "ranMs")),
        (None, None),
        "新的一次请求还没收完回答：{:?}",
        done[3]
    );
}
