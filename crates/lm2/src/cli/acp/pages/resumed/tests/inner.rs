//! 经命令调的工具（CT-5，日志里的 `k:"inner"`）在 Android 上载入会话时照现场报（AD-104）：每一次 `tool <名>` 的 `tool_call` 和
//! `tool_call_update` 和现场 `Wire`（一轮里）、`Idle`（闲着时，后台命令里调的）发的逐条相同（编号、标题、种类、参数、位置、对比、
//! 结果；结果是空的照给人看的那一句）；分段重放取回来的是整份重放里同一段的那几条、带上轮号。字带中文和表情。

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::Arc;

use lm2_core::openai::Reply;
use lm2_core::record::{self, Timing};
use lm2_core::store::{self, Session};
use lm2_core::tools::Said;
use lm2_core::turn::Event;
use lm2_ui::json::Value;

use super::super::super::super::compaction::Compactions;
use super::super::super::super::live::Shared;
use super::super::super::super::replay::resume::{self, Replayer, Sink};
use super::super::super::super::wire::{Idle, Wire as Live};
use super::super::super::{Pages, tagged};
use super::{MODEL, Wire, ctx, fresh, kit, plain, scratch, whole};

mod parallel;

const PATCH: &str = r#"{"patch":"*** Begin Patch\n*** Update File: 笔记.txt\n-一\n+甲😀\n*** Add File: 新.txt\n+第一行\n*** End Patch\n"}"#;
const CWD: &str = "/w/子 目录😀";

fn answer(text: &str, calls: &[(&str, &str, &str)], seen: u64) -> Vec<u8> {
    let reply = Reply {
        text: text.to_owned(),
        calls: (calls.iter())
            .map(|(id, name, args)| lm2_core::openai::Call {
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
        ms: 1500,
        spans: vec![(2, 700, 1400)],
        bound: None,
        alone: false,
    };
    record::assistant_timed(&reply, MODEL, Some(&timing))
}

fn agent_said(job: &str) -> Said {
    Said {
        key: "agent/started",
        fields: vec![
            ("job", job.to_owned()),
            ("title", "查一查🔎".to_owned()),
            ("session", format!("子会话-{job}")),
        ],
        one: false,
    }
}

/// 一次内层调用：日志里那一条，和现场交给 `Wire`、`Idle` 的两件事。
struct Inner {
    parent: &'static str,
    id: &'static str,
    name: &'static str,
    args: &'static str,
    cwd: Option<&'static str>,
    output: &'static str,
    said: Option<Said>,
}

impl Inner {
    fn line(&self) -> Vec<u8> {
        record::inner_pieces(
            (self.parent, self.args, self.cwd.map(Path::new)),
            (self.id, self.name, true, self.output),
            self.said.as_ref(),
            false,
            &[],
            &[],
            &[],
        )
    }

    fn live(&self, on: &mut dyn FnMut(Event<'_>)) {
        on(Event::Inner {
            parent: self.parent,
            id: self.id,
            name: self.name,
            args: self.args,
            cwd: self.cwd.map(Path::new),
        });
        on(Event::InnerDone {
            parent: self.parent,
            id: self.id,
            ok: true,
            output: self.output,
            said: self.said.as_ref(),
        });
    }
}

fn calls() -> [Inner; 4] {
    [
        Inner {
            parent: "c1",
            id: "c1.i1",
            name: "apply_patch",
            args: PATCH,
            cwd: Some(CWD),
            output: "改好了✅",
            said: None,
        },
        Inner {
            parent: "c1",
            id: "c1.i2",
            name: "history",
            args: r#"{"query":"甲😀"}"#,
            cwd: None,
            output: "找到 1 处🔍",
            said: None,
        },
        Inner {
            parent: "c1",
            id: "c1.i3",
            name: "subagent",
            args: r#"{"task":"查"}"#,
            cwd: None,
            output: "",
            said: Some(agent_said("j1")),
        },
        // 后台命令里调的，那一轮结束以后会话闲着时办的（`Idle`）。
        Inner {
            parent: "c2",
            id: "c2.i4",
            name: "subagent",
            args: r#"{"task":"再查😀"}"#,
            cwd: None,
            output: "",
            said: Some(agent_said("j2")),
        },
    ]
}

const SHELL: &str = r#"{"command":"\"$LITEMIYU_BIN\" tool apply_patch < p; \"$LITEMIYU_BIN\" tool history --query 甲😀; \"$LITEMIYU_BIN\" tool agent 查","description":"改😀"}"#;
const BACKGROUND: &str = r#"{"command":"\"$LITEMIYU_BIN\" tool agent 再查😀","description":"派","run_in_background":true}"#;

/// 写日志，同时照现场的先后交给 `Wire`、`Idle`，交回会话和现场发的每一条。
fn session(root: &Path, ctx: &Arc<super::super::super::super::session::Ctx>) -> Session {
    let session = store::create(root, "s1", root, MODEL).expect("建得了");
    let log = Arc::clone(session.log());
    let put = |line: Vec<u8>| log.append(&line).expect("写得进");
    let calls = calls();
    let line = Cell::new(0);
    let told = RefCell::new(Vec::new());
    let prep = Shared::default();
    let mut live = Live {
        rpc: &ctx.rpc,
        session: "s1",
        cwd: root,
        human: &ctx.human,
        steps: Vec::new(),
        line: &line,
        compactions: Compactions::new(&ctx.rpc, "s1", &ctx.words, &ctx.compaction),
        told: &told,
        book: (None, MODEL),
        live: (&prep, ctx.usage.as_deref()),
    };
    // 第一轮：前台的命令里调三件。
    put(record::user("改一下🙂", None));
    live.event(Event::Request {
        seen: 1,
        changed: false,
    });
    put(answer("", &[("c1", "shell", SHELL)], 1));
    live.event(Event::Step {
        id: "c1",
        name: "shell",
        args: SHELL,
    });
    for c in &calls[..3] {
        put(c.line());
        c.live(&mut |e| live.event(e));
    }
    put(record::tool("c1", "shell", true, "好了"));
    live.event(Event::StepDone {
        id: "c1",
        ok: true,
        output: "好了".into(),
        said: None,
    });
    live.event(Event::Request {
        seen: 6,
        changed: false,
    });
    put(answer("做完了✅", &[], 6));
    put(record::end("completed", None));
    // 第二轮：后台派；那一轮结束以后，后台命令里调的那一件由闲着的会话办。
    line.set(8);
    put(record::user("后台派一个", None));
    live.event(Event::Request {
        seen: 9,
        changed: false,
    });
    put(answer("", &[("c2", "shell", BACKGROUND)], 9));
    live.event(Event::Step {
        id: "c2",
        name: "shell",
        args: BACKGROUND,
    });
    let bg = lm2_core::tools::Said {
        key: "shell/background",
        fields: vec![("job", "j9".into())],
        one: false,
    };
    put(record::tool_said(
        "c2",
        "shell",
        true,
        "放到后台了",
        Some(&bg),
        false,
    ));
    live.event(Event::StepDone {
        id: "c2",
        ok: true,
        output: "放到后台了".into(),
        said: Some(&bg),
    });
    live.event(Event::Request {
        seen: 11,
        changed: false,
    });
    put(answer("派出去了", &[], 11));
    put(record::end("completed", None));
    let mut idle = Idle {
        rpc: &ctx.rpc,
        session: "s1",
        cwd: root,
        human: &ctx.human,
        line: log.len(),
        steps: Vec::new(),
    };
    put(calls[3].line());
    calls[3].live(&mut |e| idle.event(e));
    session
}

/// 内层调用的那几张卡片（编号里有 `.i` 的），去掉轮号。
fn cards(updates: &[Value]) -> Vec<Value> {
    (updates.iter())
        .filter(|u| u["toolCallId"].as_str().is_some_and(|id| id.contains(".i")))
        .map(|u| {
            let mut u = u.clone();
            // 只看有没有（按下标取写的话没有的格子会被补上 `null`）。
            let tagged = (u.get("_meta").and_then(|m| m.get("litemiyu")))
                .is_some_and(|l| l.get("turn").is_some());
            if tagged {
                let lm = u["_meta"]["litemiyu"].as_object_mut().expect("是对象");
                lm.remove("turn");
                if lm.is_empty() {
                    u.as_object_mut().expect("是对象").remove("_meta");
                }
            }
            u
        })
        .collect()
}

#[test]
fn inner_calls_are_replayed_as_they_were_sent_live() {
    let root = scratch("inner");
    let wire = Wire::default();
    let ctx = ctx(&wire);
    let session = session(&root, &ctx);
    let sent = wire.updates();
    let live = cards(&sent);
    assert_eq!(live.len(), 8, "四件，各一张开头、一张结果：{sent:#?}");
    assert_eq!(live[0]["toolCallId"], "1/c1.i1");
    assert_eq!(live[6]["toolCallId"], "13/c2.i4");
    assert!(
        live[5]["content"].to_string().contains("已派出：j1"),
        "结果是空的照给人看的那一句：{:?}",
        live[5]
    );
    let log = Arc::clone(session.log());
    ctx.rpc.set_kit("s1", Some(kit(&root)));
    // 整份重放。
    let mut rep = Replayer::new(&ctx, "s1", (&root, &root), None, 0);
    rep.sink = Sink::Kept(Vec::new());
    let book = fresh(&ctx);
    resume::whole(&mut rep, &log, true, book.as_ref());
    let Sink::Kept(prod) = rep.sink else {
        unreachable!()
    };
    assert_eq!(cards(&prod), live, "整份重放和现场：{prod:#?}");
    // 分段重放：最近一轮，再往前取到头，和整份重放带上轮号的逐条相同。
    let pages = Pages::build(&log, true);
    let starts = pages.caught_up().starts().to_vec();
    let lined = whole(&ctx, &root, &log);
    let row = |line: usize| {
        let at = starts.partition_point(|&s| s as usize <= line).max(1) - 1;
        u64::from(starts[at]) + 1
    };
    let expected: Vec<Value> = (lined.iter())
        .map(|(line, u)| {
            let mut u = u.clone();
            if u["sessionUpdate"].as_str() != Some("usage_update") {
                tagged(&mut u, row(*line));
            }
            u
        })
        .collect();
    let got = paged(&ctx, &wire, &root, &pages);
    assert_eq!(plain(&got), plain(&expected), "分段和整份逐条相等");
    assert_eq!(cards(&got), live, "分段重放和现场");
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}

/// 分段重放：最近一轮，再往前一轮一轮取到头，接成一份。
fn paged(
    ctx: &Arc<super::super::super::super::session::Ctx>,
    wire: &Wire,
    root: &Path,
    pages: &Pages,
) -> Vec<Value> {
    let want = super::super::super::want(&super::super::super::super::rpc::obj([(
        "turns",
        1u64.into(),
    )]))
    .expect("对");
    let book = fresh(ctx);
    let history = pages.latest_resumed((ctx, ctx.rpc.kit("s1")), root, want, book.as_ref());
    let mut got = wire.updates();
    let (mut before, mut more) = (
        history["before"].clone(),
        history["more"].as_bool() == Some(true),
    );
    while more {
        let params = super::super::super::super::rpc::obj([
            ("sessionId", "s1".into()),
            ("before", before.clone()),
            ("turns", 1u64.into()),
        ]);
        let page = pages
            .history_resumed((ctx, ctx.rpc.kit("s1")), root, &params)
            .expect("取得到");
        let mut earlier = page["updates"].as_array().expect("是数组").clone();
        earlier.extend(got);
        got = earlier;
        before = page["before"].clone();
        more = page["more"].as_bool() == Some(true);
    }
    got
}
