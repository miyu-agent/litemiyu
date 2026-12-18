//! 「把别的 agent 当模型」去掉以前留下的会话（主线 RM-1，2026-12-05）重放给应用：日志同主线端到端测试 `old_agent_log.rs` 那一份
//! （改前的程序交给假 ACP agent 真跑出来的：`{"k":"acp",…}` 那一条、`acp_*` 的调用和结果、`hazard` 是 `agent` 的问人记录，带中文和
//! 表情），另加一轮确认被拒的（同改前的程序写的：问、拒、那一步的结果是被拒的那一句）。照 `cli/acp/replay/resume.rs` 的读法读一遍：
//! 用量明细的收尾行逐段同终端重开这个会话画的（问人的那几段不算用时，同终端），叫醒的那几行一条都不出（这几样都不是回报），
//! 轮号同撤回认的。`acp_*` 的调用、被拒的那一步照普通的工具调用报（`wire.rs` 的 `tool_call`，同电脑上的 `litemiyu acp`），
//! 只在模拟器上的走查里看得到（`lm2` 的那一层只在 Android 上编）。

use std::path::PathBuf;

use lm2_core::record::read::{Kind, Record};
use lm2_core::store::{self, Log};

use crate::config::Config;
use crate::core::{Push, Replay, Update};
use crate::json::Value;
use crate::remote::replayed::Marks;
use crate::remote::undo;
use crate::remote::usage::{Book, Words};
use crate::transcript::{Kind as Entry, Transcript};

/// 改前的程序写下的日志（同主线 `tests/pty/old_agent_log.rs` 的 `LOG`，环境那一块删短了），接着一轮确认被拒的。
const LOG: &str = r##"{"k":"skills","listing":"Skills you can use","preset":{"name":"full"}}
{"k":"user","context":"<env time=\"Sat 2026-12-05 16:20–16:30\"/>\n","text":"看看工具 😀","at":1796455271322}
{"k":"acp","agent":"agent","session":"fake-30553-1","at":1796455271379}
{"k":"assistant","calls":[{"id":"call_1","name":"acp_read","args":"{\"title\":\"Read notes.txt\",\"kind\":\"read\",\"input\":{\"path\":\"notes.txt\"}}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"agent/smart","seen":2,"first":0,"ms":410,"spans":[[2,0,0]],"at":1796455271790}
{"k":"tool","id":"call_1","name":"acp_read","ok":true,"output":"hello","at":1796455271790}
{"k":"assistant","text":"读到了 hello。","usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"agent/smart","seen":2,"first":0,"ms":0,"spans":[[1,0,0]],"at":1796455271790}
{"k":"end","reason":"completed","at":1796455271790}
{"k":"user","text":"要权限 🙂","at":1796455271800}
{"k":"ask","id":"call_2","hazard":"agent","at":1796455271816}
{"k":"answer","id":"call_2","decision":"once","at":1796455271816}
{"k":"assistant","calls":[{"id":"call_2","name":"acp_execute","args":"{\"title\":\"Run touch made\",\"kind\":\"execute\",\"input\":{\"command\":\"touch made\"}}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"agent/smart","seen":8,"first":0,"ms":0,"spans":[[2,0,0]],"at":1796455271816}
{"k":"tool","id":"call_2","name":"acp_execute","ok":true,"output":"done","at":1796455271816}
{"k":"assistant","text":"做了。","usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"agent/smart","seen":8,"first":0,"ms":0,"spans":[[1,0,0]],"at":1796455271817}
{"k":"end","reason":"completed","at":1796455271817}
{"k":"user","text":"删掉它 🗑","at":1796455280000}
{"k":"ask","id":"call_3","hazard":"agent","at":1796455280400}
{"k":"answer","id":"call_3","decision":"deny","at":1796455283400}
{"k":"assistant","calls":[{"id":"call_3","name":"acp_execute","args":"{\"title\":\"Run rm made\",\"kind\":\"execute\",\"input\":{\"command\":\"rm made\"}}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"agent/smart","seen":15,"first":0,"ms":0,"spans":[[2,0,0]],"at":1796455283400}
{"k":"tool","id":"call_3","name":"acp_execute","ok":false,"output":"The user denied this operation.","at":1796455283400}
{"k":"assistant","text":"好的，不删了。","usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"agent/smart","seen":15,"first":0,"ms":0,"spans":[[1,0,0]],"at":1796455284000}
{"k":"end","reason":"completed","at":1796455284000}"##;

fn scratch(name: &str) -> PathBuf {
    let dir = crate::settings::test_root().join(format!(
        "litemiyu-remote-old-agent-{}-{name}",
        std::process::id()
    ));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

/// 照 `resume.rs` 读一行：撤掉的、读不了的、读不懂的跳过（`{"k":"acp",…}` 那一条日志那一层照设置行收下）。
fn record(log: &Log, i: usize, buf: &mut Vec<u8>) -> Option<Record> {
    if log.skipped(i) || log.read(i, buf).is_err() {
        return None;
    }
    Record::parse(buf, false).ok()
}

/// 终端重开这个会话：每一轮的收尾行（照 ` · ` 分段），和正文里每一行的字。
fn terminal(log: &Log) -> (Vec<Vec<String>>, Vec<String>) {
    let texts = Config::builtin().unwrap().text().clone();
    let mut replay = Replay::new(false);
    let mut t = Transcript::default();
    let (mut pushes, mut done, mut buf) = (Vec::new(), Vec::new(), Vec::new());
    let mut take = |pushes: &mut Vec<Push>, t: &mut Transcript| {
        for p in pushes.drain(..) {
            let ended = matches!(p, Push::TurnEnded(_));
            t.update(Update::Push(p), &texts);
            match t.entries.last() {
                Some(last) if ended && last.kind == Entry::Done => {
                    done.push(last.text.split(" · ").map(str::to_owned).collect());
                }
                _ => {}
            }
        }
    };
    for i in 0..log.len() {
        if let Some(rec) = record(log, i, &mut buf) {
            replay.read(i, rec, &mut pushes);
            take(&mut pushes, &mut t);
        }
    }
    replay.finish(true, &mut pushes);
    take(&mut pushes, &mut t);
    let lines = t.entries.iter().map(|e| e.text.clone()).collect();
    (done, lines)
}

fn parts(turn: &Value) -> Vec<String> {
    match &turn["parts"] {
        Value::Array(a) => a.iter().map(|s| s.as_str().unwrap().to_owned()).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn an_old_agent_session_replays_like_the_terminal_reopening_it() {
    let words = Words::load("zh").expect("编进程序的字");
    let root = scratch("replay");
    let session = store::create(&root, "s1", &root, "agent/smart").expect("建得了");
    for line in LOG.lines() {
        session.append(line.as_bytes()).expect("写得进");
    }
    let log = session.log();
    let (shown, lines) = terminal(log);
    // 应用收到的：同 `resume.rs`，每一行先交用量明细的账、再认轮号、再看是不是回报。
    let zh = std::sync::Arc::new(Words::load("zh").expect("编进程序的字"));
    let mut book = Book::new(zh, None, (None, None));
    let (mut marks, mut opener) = (Marks::default(), None);
    let mut numbers = undo::Opener::default();
    let (mut turns, mut woke, mut opened, mut buf) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for i in 0..log.len() {
        let Some(mut rec) = record(log, i, &mut buf) else {
            continue;
        };
        turns.extend(book.read(i, &mut rec, false));
        let open = opener.is_some();
        opener = numbers.read(i, &rec);
        if rec.kind == Kind::User {
            opened.push((opener, undo::opened_at(log, i)));
        }
        let (sent, _) = marks.read(&words, (i as u64 + 1, &rec), (opener, open), &[]);
        woke.extend(sent);
    }
    turns.extend(book.replayed());
    woke.extend(marks.finish());
    assert_eq!(turns.len(), 3, "三轮各一份：{turns:?}");
    assert_eq!(shown.len(), 3, "{lines:?}");
    for (turn, shown) in turns.iter().zip(&shown) {
        assert_eq!(&parts(turn), shown, "收尾行逐段同终端");
        assert_eq!(parts(turn).get(1).map(String::as_str), Some("agent/smart"));
    }
    // 同终端重开这个会话：被拒的那一轮记的是请求发出去到回答落盘（0.6 秒），问人的三秒在请求以前、不算进去。
    assert_eq!(parts(&turns[2])[2], "0.6s", "{:?}", parts(&turns[2]));
    assert!(
        woke.is_empty(),
        "问人的记录不是回报，不出叫醒的那一行：{woke:?}"
    );
    for (replayed, live) in &opened {
        assert_eq!(replayed, live, "轮号同撤回认的");
    }
    assert_eq!(opened.len(), 3);
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}
