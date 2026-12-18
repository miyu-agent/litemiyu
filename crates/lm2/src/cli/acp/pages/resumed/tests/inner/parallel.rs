//! 一步里两条并行的命令各调一件工具（AD-108）：内层卡片编号的前半段是应用看到的那张外层卡片的编号，现场、整份载入、分段载入
//! 各挂各的。

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::Arc;

use lm2_core::openai::Reply;
use lm2_core::record;
use lm2_core::store::{self, Session};
use lm2_core::turn::Event;
use lm2_ui::json::Value;

use super::super::super::super::super::compaction::Compactions;
use super::super::super::super::super::live::Shared;
use super::super::super::super::super::replay::resume::{self, Replayer, Sink};
use super::super::super::super::super::wire::Wire as Live;
use super::super::super::super::Pages;
use super::super::{MODEL, Wire, ctx, fresh, kit, scratch};
use super::{CWD, Inner, PATCH, agent_said, answer, cards, paged};

const SHELL_PATCH: &str =
    r#"{"command":"cd 子 目录😀 && \"$LITEMIYU_BIN\" tool apply_patch < p","description":"改😀"}"#;
const SHELL_AGENT: &str = r#"{"command":"\"$LITEMIYU_BIN\" tool agent 查","description":"派🔎"}"#;

/// 一步里两条并行的命令（模型说完以前都报过「准备执行命令」），一条调 `tool apply_patch`、一条调 `tool agent`，两件交错着办；
/// 写日志，同时照现场的先后交给 `Wire`。
fn parallel(root: &Path, ctx: &Arc<super::super::super::super::super::session::Ctx>) -> Session {
    let session = store::create(root, "s1", root, MODEL).expect("建得了");
    let log = Arc::clone(session.log());
    let put = |line: Vec<u8>| log.append(&line).expect("写得进");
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
    let patch = Inner {
        parent: "call_改😀",
        id: "call_改😀.i1",
        name: "apply_patch",
        args: PATCH,
        cwd: Some(CWD),
        output: "改好了✅",
        said: None,
    };
    let agent = Inner {
        parent: "call_2",
        id: "call_2.i2",
        name: "subagent",
        args: r#"{"task":"查"}"#,
        cwd: None,
        output: "",
        said: Some(agent_said("j1")),
    };
    put(record::user("两件一起做🙂", None));
    live.event(Event::Request {
        seen: 1,
        changed: false,
    });
    live.event(Event::Call {
        index: 0,
        name: "shell",
    });
    live.event(Event::Call {
        index: 1,
        name: "shell",
    });
    let calls = [
        ("call_改😀", "shell", SHELL_PATCH),
        ("call_2", "shell", SHELL_AGENT),
    ];
    put(answer("", &calls, 1));
    let reply = Reply {
        calls: (calls.iter())
            .map(|(id, name, args)| lm2_core::openai::Call {
                id: (*id).into(),
                name: (*name).into(),
                arguments: (*args).into(),
            })
            .collect(),
        ..Reply::default()
    };
    live.event(Event::Replied {
        reply: &reply,
        first_ms: Some(10),
        ms: 1500,
        cut: None,
    });
    for (id, name, args) in calls {
        live.event(Event::Step { id, name, args });
    }
    // 交错着办：两件先后开头，第二条命令里的那件先做完。
    live.event(open(&patch));
    live.event(open(&agent));
    put(agent.line());
    live.event(finish(&agent));
    put(patch.line());
    live.event(finish(&patch));
    for (id, output) in [("call_2", "派好了"), ("call_改😀", "改好了")] {
        put(record::tool(id, "shell", true, output));
        live.event(Event::StepDone {
            id,
            ok: true,
            output: output.into(),
            said: None,
        });
    }
    live.event(Event::Request {
        seen: 6,
        changed: false,
    });
    put(answer("都做完了✅", &[], 6));
    put(record::end("completed", None));
    session
}

/// 现场一件内层调用开头的那件事。
fn open(c: &Inner) -> Event<'_> {
    Event::Inner {
        parent: c.parent,
        id: c.id,
        name: c.name,
        args: c.args,
        cwd: c.cwd.map(Path::new),
    }
}

/// 现场一件内层调用做完的那件事。
fn finish(c: &Inner) -> Event<'_> {
    Event::InnerDone {
        parent: c.parent,
        id: c.id,
        ok: true,
        output: c.output,
        said: c.said.as_ref(),
    }
}

/// 外层的卡片（报过 `tool_call`、编号里没有 `.i` 的）的编号，照先后。
fn outers(updates: &[Value]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for u in updates {
        let Some(id) = u["toolCallId"].as_str() else {
            continue;
        };
        if u["sessionUpdate"] == "tool_call"
            && lm2_core::door::Door::outer_of(id).is_none()
            && !seen.iter().any(|s| s == id)
        {
            seen.push(id.to_owned());
        }
    }
    seen
}

/// 内层卡片的编号的前半段换成它的外层卡片是第几张（`#0`、`#1`；不在手里的照原样），载入和现场照它比。照编号排（同一张的
/// 开头、结果先后不变）：日志里一件内层调用做完才写一条，载入时各件照做完的先后、开头和结果挨着报，现场交错着办的照开头的先后。
fn by_outer(cards: &[Value], outers: &[String]) -> Vec<Value> {
    let mut renamed: Vec<Value> = (cards.iter())
        .map(|u| {
            let mut u = u.clone();
            let id = u["toolCallId"].as_str().expect("有编号").to_owned();
            let outer = lm2_core::door::Door::outer_of(&id).expect("是内层的编号");
            if let Some(at) = outers.iter().position(|o| o == outer) {
                let renamed = format!("#{at}{}", &id[outer.len()..]);
                u.as_object_mut()
                    .expect("是对象")
                    .insert("toolCallId".to_owned(), renamed.into());
            }
            u
        })
        .collect();
    renamed.sort_by(|a, b| a["toolCallId"].as_str().cmp(&b["toolCallId"].as_str()));
    renamed
}

/// 内层卡片的编号前半段是应用看到的那张外层卡片的编号（AD-108）：现场外层报的是准备时的编号（`1/~1.0`），内层也接在它后面；
/// 一步里两条并行的命令里调的各挂在自己的那一张下面；整份载入、分段载入（外层是 `1/call_…`）同样各挂各的，除了外层的编号，
/// 每一张逐条和现场相同（各张之间的先后见 [`by_outer`]）。
#[test]
fn inner_cards_of_parallel_commands_hang_under_their_own_outer_card() {
    let root = scratch("parallel");
    let wire = Wire::default();
    let ctx = ctx(&wire);
    let session = parallel(&root, &ctx);
    let sent = wire.updates();
    let live = cards(&sent);
    assert_eq!(live.len(), 4, "两件，各一张开头、一张结果：{sent:#?}");
    let live_outers = outers(&sent);
    assert_eq!(
        live_outers,
        ["1/~1.0", "1/~1.1"],
        "现场的外层是准备时的编号：{sent:#?}"
    );
    let outer_of = |u: &Value| {
        lm2_core::door::Door::outer_of(u["toolCallId"].as_str().expect("有编号"))
            .expect("是内层的编号")
            .to_owned()
    };
    let under = |cards: &[Value], name: &str| -> Vec<String> {
        (cards.iter())
            .filter(|u| u["sessionUpdate"] == "tool_call" && u["name"] == name)
            .map(outer_of)
            .collect()
    };
    assert_eq!(
        under(&live, "apply_patch"),
        [live_outers[0].clone()],
        "补丁挂在第一条命令下面：{live:#?}"
    );
    assert_eq!(
        under(&live, "subagent"),
        [live_outers[1].clone()],
        "子代理挂在第二条命令下面：{live:#?}"
    );
    for u in &live {
        assert!(
            live_outers.contains(&outer_of(u)),
            "现场每一张内层卡片都挂得上：{u:?}"
        );
    }
    let log = Arc::clone(session.log());
    ctx.rpc.set_kit("s1", Some(kit(&root)));
    // 整份载入。
    let mut rep = Replayer::new(&ctx, "s1", (&root, &root), None, 0);
    rep.sink = Sink::Kept(Vec::new());
    let book = fresh(&ctx);
    resume::whole(&mut rep, &log, true, book.as_ref());
    let Sink::Kept(prod) = rep.sink else {
        unreachable!()
    };
    let loaded = cards(&prod);
    let load_outers = outers(&prod);
    assert_eq!(
        load_outers,
        ["1/call_改😀", "1/call_2"],
        "载入的外层是真编号：{prod:#?}"
    );
    assert_eq!(under(&loaded, "apply_patch"), [load_outers[0].clone()]);
    assert_eq!(under(&loaded, "subagent"), [load_outers[1].clone()]);
    assert_eq!(
        by_outer(&loaded, &load_outers),
        by_outer(&live, &live_outers),
        "整份载入和现场逐条相同（外层的编号换成第几张）"
    );
    // 分段载入。
    let pages = Pages::build(&log, true);
    let got = paged(&ctx, &wire, &root, &pages);
    let paged_outers = outers(&got);
    assert_eq!(paged_outers, load_outers, "分段载入的外层同整份载入");
    assert_eq!(
        by_outer(&cards(&got), &paged_outers),
        by_outer(&live, &live_outers),
        "分段载入和现场逐条相同（外层的编号换成第几张）"
    );
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}
