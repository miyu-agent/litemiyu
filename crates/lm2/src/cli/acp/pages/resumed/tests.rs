//! 分段重放照 Android 的读法（2026-12-10 帮手一百三十八）：同一份会话，整份重放出来的每一条，按它是读到哪一行时报的分到那一行
//! 所在的一轮、带上这一轮的轮号，就是分段重放（载入时最近几轮、往前取、往后取）取回来的，一条不多、一条不少、逐字相同。会话里有
//! 图（还有只有图的一句）、思考、工具、子代理的回报（落在一轮里没被带上、叫醒了一轮的，落在两轮之间的）、手动压缩、一轮里的自动
//! 压缩、清空、出错的一轮、撤回、没收尾的最后一轮；字带中文和表情。整份重放里本来就带轮号的（你说的话、叫醒那一行）和分段带的
//! 是同一个数。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lm2_core::openai::{Call, Reply};
use lm2_core::record::{self, Timing};
use lm2_core::store::{self, Log, Session};
use lm2_ui::json::{self, Value};

use super::super::super::replay::resume::{self, Replayer, Sink};
use super::super::super::rpc::{Rpc, obj};
use super::super::super::session::{Ctx, State};
use super::super::{Pages, tagged};
use super::{Kit, fresh_book};
use crate::cli::ask::steps::Human;
use crate::cli::words::Words;

mod inner;
mod spent;
mod times;

const MODEL: &str = "fake/m1";

/// 写到一块共用的内存里（拿 `Rpc` 发出去的看）。
#[derive(Clone, Default)]
struct Wire(Arc<Mutex<Vec<u8>>>);

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("没中毒").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Wire {
    /// 发出去的每一条 `session/update` 的 `update`（拿走）。
    fn updates(&self) -> Vec<Value> {
        let bytes = std::mem::take(&mut *self.0.lock().expect("没中毒"));
        let text = String::from_utf8(bytes).expect("是 UTF-8");
        (text.lines())
            .map(|l| json::from_str::<Value>(l).expect("是 JSON"))
            .filter(|m| m["method"].as_str() == Some("session/update"))
            .map(|m| m["params"]["update"].clone())
            .collect()
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "litemiyu-acp-resumed-{name}-{}",
        std::process::id()
    ));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

fn ctx(wire: &Wire) -> Arc<Ctx> {
    Arc::new(Ctx {
        rpc: Rpc::writing_to(Box::new(wire.clone())),
        words: Words::load("zh"),
        human: Human::load("zh"),
        notices: true.into(),
        compaction: true.into(),
        usage: lm2_ui::remote::usage::Words::load("zh").ok().map(Arc::new),
    })
}

/// 一次回答：思考、字、调用（编号、工具、参数），这一次请求带上了日志的前 `seen` 行。
fn reply(thought: &str, text: &str, calls: &[(&str, &str, &str)], seen: u64) -> Vec<u8> {
    let reply = Reply {
        text: text.to_owned(),
        reasoning: thought.to_owned(),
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
        ms: 1500,
        spans: vec![(0, 100, 600), (2, 700, 1400)],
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

/// 子代理交回的回报（同 `lm2_core::jobs` 写的）。
fn done(job: &str) -> Vec<u8> {
    format!(
        r#"{{"k":"user","text":"<subagent-ended job=\"{job}\">\n查完了✅\n</subagent-ended>\n","job":"{job}","report":"done","agent":true,"session":"子会话-{job}","at":1796819454000}}"#
    )
    .into_bytes()
}

/// 一张存成文件的图（`resource_link`）。
fn picture(dir: &Path, name: &str) -> lm2_core::drivers::media::Image {
    let path = dir.join(name);
    std::fs::write(&path, b"\x89PNG \xF0\x9F\x99\x82").expect("写得进");
    lm2_core::drivers::media::Image {
        blob: "ab".repeat(32),
        media_type: "image/png".into(),
        name: None,
        path: Some(path.display().to_string()),
        width: 1,
        height: 1,
    }
}

/// 造一个什么都有的会话（见开头），交回它。
fn session(root: &Path) -> Session {
    let session = store::create(root, "s1", root, MODEL).expect("建得了");
    let log = Arc::clone(session.log());
    let put = |line: Vec<u8>| log.append(&line).expect("写得进");
    let compaction = |trigger: &str, upto: usize| record::Compaction {
        upto,
        trigger: trigger.into(),
        summary: "前面说了几件事📝".into(),
        instructions: None,
        notes: String::new(),
        before: 5000,
        after: 800,
    };
    let image = picture(root, "图 一🙂.png");
    // 第一轮：带图的一句、思考、调命令、结果、回答。
    put(record::user_with("第一句🙂", None, None, &[image]));
    put(reply(
        "想一想🤔",
        "好的。",
        &[("c1", "shell", r#"{"command":"ls"}"#)],
        1,
    ));
    put(record::tool("c1", "shell", true, "a.txt\n说明.md"));
    put(reply("", "列好了✅", &[], 3));
    put(record::end("completed", None));
    // 第二轮：派一个子代理，回报落在这一轮里、这一轮后来的请求没带上，收尾以后叫醒一轮。
    put(record::user("派个子代理查一下🔍", None));
    put(reply("", "", &[("a1", "subagent", r#"{"task":"查"}"#)], 6));
    put(started("a1", "j1", "查一查🔎"));
    let report = put(done("j1"));
    put(reply("", "等它回来⏳", &[], report as u64));
    put(record::end("completed", None));
    put(reply("思考回报", "子代理说完了🎉", &[], report as u64 + 3));
    put(record::end("completed", None));
    // 两轮之间落的回报开下一轮，人接着说的一句算这一轮。
    put(done("j1"));
    put(record::user("接着说😀", None));
    put(reply("", "好", &[], 15));
    put(record::end("completed", None));
    // 手动压缩自己一轮；一轮里的自动压缩归那一轮，那一轮出错收尾；清空自己一轮。
    put(record::compact(&compaction("manual", 17)));
    put(record::end("completed", None));
    put(record::user("再来一次🔁", None));
    put(record::compact(&compaction("auto", 19)));
    put(reply("", "压完了接着答", &[], 21));
    put(record::end("error", Some(("http", "连不上 🌐"))));
    put(record::compact(&compaction("clear", 23)));
    put(record::end("completed", None));
    // 只有图的一句。
    put(record::user_with(
        "",
        None,
        None,
        &[picture(root, "只有图.png")],
    ));
    put(reply("", "看到图了🖼", &[], 26));
    put(record::end("completed", None));
    // 撤掉的一轮。
    let undone = put(record::user("撤掉的这一句❌", None));
    put(reply("", "不要了", &[], undone as u64 + 1));
    let last = put(record::end("completed", None));
    put(record::revert(undone as u64 + 1, &[(undone, last + 1)]));
    log.skip(undone, last + 1);
    // 没收尾的最后一轮（程序被停掉了）。
    let tail = put(record::user("最后一句🎯，结尾是中文", None));
    put(reply("最后想想", "答到一半", &[], tail as u64 + 1));
    session
}

/// 压缩的编号是这个进程里数的（每次重放都不同）：按出现的先后换成 `c1`、`c2`……再比。
fn plain(updates: &[Value]) -> Vec<Value> {
    let mut n = 0;
    (updates.iter())
        .map(|u| {
            let mut u = u.clone();
            if u["compactionId"].is_string() {
                n += 1;
                super::super::super::rpc::put(&mut u, "compactionId", format!("c{n}").into());
            }
            u
        })
        .collect()
}

fn kit(root: &Path) -> Arc<Kit> {
    Arc::new(Kit {
        session: "s1".into(),
        data: root.to_path_buf(),
        jobs: None,
        price: None,
        limits: (Some(128_000), Some(100_000)),
        model: MODEL.into(),
        paths: None,
        state: Arc::new(Mutex::new(State::default())),
    })
}

/// 整份重放（同 `Owner::replay` 的 Android 那一份），每一条记下是读到第几行时报的（读完以后收尾报的算最后一行）。
fn whole(ctx: &Arc<Ctx>, root: &Path, log: &Log) -> Vec<(usize, Value)> {
    let k = kit(root);
    let book = fresh_book(ctx, None, k.limits, MODEL, None);
    let mut rep = Replayer::new(ctx, "s1", (root, root), None, 0);
    rep.sink = Sink::Kept(Vec::new());
    let mut at = Vec::new();
    for i in 0..log.len() {
        rep.lines(log, i + 1, (true, true), book.as_ref());
        let Sink::Kept(out) = &rep.sink else {
            unreachable!()
        };
        at.resize(out.len(), i);
    }
    rep.flush();
    rep.finish(true, book.as_ref());
    let Sink::Kept(out) = rep.sink else {
        unreachable!()
    };
    at.resize(out.len(), log.len().saturating_sub(1));
    at.into_iter().zip(out).collect()
}

#[test]
fn a_paged_replay_is_the_whole_replay_cut_at_turns_and_tagged_with_their_numbers() {
    let root = scratch("same");
    let session = session(&root);
    let log = Arc::clone(session.log());
    let wire = Wire::default();
    let ctx = ctx(&wire);
    ctx.rpc.set_kit("s1", Some(kit(&root)));
    let pages = Pages::build(&log, true);
    let starts = pages.caught_up().starts().to_vec();
    assert_eq!(
        starts.iter().map(|&s| s + 1).collect::<Vec<_>>(),
        [1, 6, 9, 14, 18, 20, 24, 26, 33],
        "九轮（撤掉的那一轮不算；叫醒的一轮从回报那一行起）"
    );
    // 整份重放：照生产那一路（`resume::whole`）报的，和一行一行读的逐条相同。
    let mut rep = Replayer::new(&ctx, "s1", (&root, &root), None, 0);
    rep.sink = Sink::Kept(Vec::new());
    let book = fresh(&ctx);
    resume::whole(&mut rep, &log, true, book.as_ref());
    let Sink::Kept(prod) = rep.sink else {
        unreachable!()
    };
    let lined = whole(&ctx, &root, &log);
    let untagged: Vec<Value> = lined.iter().map(|(_, u)| u.clone()).collect();
    assert_eq!(plain(&untagged), plain(&prod));
    // 什么都有。
    let kinds = |kind: &str| {
        prod.iter()
            .filter(|u| u["sessionUpdate"].as_str() == Some(kind))
            .count()
    };
    assert!(
        prod.iter()
            .any(|u| u["content"]["type"].as_str() == Some("resource_link"))
    );
    assert!(
        prod.iter()
            .any(|u| !u["_meta"]["litemiyu"]["woke"].is_null()),
        "叫醒那一行"
    );
    assert!(
        prod.iter()
            .any(|u| !u["_meta"]["litemiyu"]["startedAt"].is_null()),
        "时刻"
    );
    assert!(kinds("compaction_update") >= 4, "压缩：{prod:?}");
    assert!(kinds("tool_call") >= 2 && kinds("agent_thought_chunk") >= 2);
    assert!(
        prod.iter()
            .any(|u| !u["_meta"]["litemiyu"]["turn"]["error"].is_null()),
        "出错的一轮"
    );
    assert!(kinds("usage_update") >= 6, "一轮收尾一条：{prod:?}");
    assert!(!prod.iter().any(|u| u.to_string().contains("撤掉的这一句")));
    // 分到它那一轮、带上轮号：整份重放本来带的轮号和它一样。
    let row = |line: usize| {
        let at = starts.partition_point(|&s| s as usize <= line).max(1) - 1;
        u64::from(starts[at]) + 1
    };
    let expected: Vec<Value> = (lined.iter())
        .map(|(line, u)| {
            let turn = row(*line);
            let mut u = u.clone();
            if u["sessionUpdate"].as_str() == Some("usage_update") {
                assert!(
                    u["_meta"]["litemiyu"]["turn"].is_null()
                        || u["_meta"]["litemiyu"]["turn"].is_object()
                );
                return u;
            }
            if let Some(had) = u["_meta"]["litemiyu"]["turn"].as_u64() {
                assert_eq!(had, turn, "同一条里只有一个轮号：{u:?}");
            }
            tagged(&mut u, turn);
            u
        })
        .collect();
    // 载入时最近 n 轮，再往前一段段取到头。
    for n in [1u64, 2, 3, 9] {
        let want = super::super::want(&obj([("turns", n.into())])).expect("对");
        let book = fresh(&ctx);
        let history = pages.latest_resumed((&ctx, ctx.rpc.kit("s1")), &root, want, book.as_ref());
        let mut got = wire.updates();
        let (mut before, mut more) = (
            history["before"].clone(),
            history["more"].as_bool() == Some(true),
        );
        while more {
            let params = obj([
                ("sessionId", "s1".into()),
                ("before", before.clone()),
                ("turns", n.into()),
            ]);
            let page = pages
                .history_resumed((&ctx, ctx.rpc.kit("s1")), &root, &params)
                .expect("取得到");
            let mut earlier = page["updates"].as_array().expect("是数组").clone();
            earlier.extend(got);
            got = earlier;
            before = page["before"].clone();
            more = page["more"].as_bool() == Some(true);
        }
        assert_eq!(plain(&got), plain(&expected), "最近 {n} 轮再往前取");
        // 从头往后取到尾，同样。
        let mut forward = Vec::new();
        let mut from = before;
        loop {
            let params = obj([
                ("sessionId", "s1".into()),
                ("from", from.clone()),
                ("turns", n.into()),
            ]);
            let page = pages
                .history_resumed((&ctx, ctx.rpc.kit("s1")), &root, &params)
                .expect("取得到");
            forward.extend(page["updates"].as_array().expect("是数组").iter().cloned());
            from = page["after"].clone();
            if page["moreAfter"].as_bool() != Some(true) {
                break;
            }
        }
        assert_eq!(plain(&forward), plain(&expected), "每 {n} 轮往后取");
    }
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}

/// 一份新账。
fn fresh(ctx: &Ctx) -> Option<std::cell::RefCell<lm2_ui::remote::usage::Book>> {
    fresh_book(ctx, None, (Some(128_000), Some(100_000)), MODEL, None)
}
