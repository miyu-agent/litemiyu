//! 日志里有调用没有结果的（那一轮跑着时会话被切走、程序没了，结果没写进日志）：拼请求时每个调用都要有结果，缺的补一条占位，
//! 紧跟着那条回答、照调用的先后。三种接口都要；同一段历史每次拼出来的一样。不然供应商回 400，这个会话再也接不下去。

use std::path::{Path, PathBuf};

use lm2_net::Body as _;

use super::Body;
use crate::drivers::Driver;
use crate::openai::{Call, Reply};
use crate::record;
use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;

const WIRES: [(&str, Driver); 3] = [
    ("chat", Driver::Chat),
    ("responses", Driver::Responses),
    ("anthropic", Driver::Anthropic),
];

/// 补的那一句（`resources/core/tool-results/no-result.txt`）里的一截。
const NO_RESULT: &str = "has no recorded result";

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/body-orphan"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// 一条调了 `ids` 这几个 `shell` 的回答。
fn calling(ids: &[&str]) -> Vec<u8> {
    let reply = Reply {
        calls: ids
            .iter()
            .map(|id| Call {
                id: (*id).into(),
                name: "shell".into(),
                arguments: format!(r#"{{"command":"echo {id}"}}"#),
            })
            .collect(),
        ..Reply::default()
    };
    record::assistant(&reply, "p/m")
}

fn saying(text: &str) -> Vec<u8> {
    let reply = Reply {
        text: text.into(),
        ..Reply::default()
    };
    record::assistant(&reply, "p/m")
}

/// 照 `lines` 写一份日志，用 `driver` 编两遍（两遍逐字节一样、先报的长度对得上），交回编好的整份请求。
fn encode(name: &str, driver: Driver, lines: &[Vec<u8>]) -> String {
    let root = scratch(name);
    let paths = Paths::under(&root);
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        driver: Some(driver),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let s = store::create(&paths.data, "s1", Path::new("/w"), "p/m").expect("建得了");
    for line in lines {
        s.append(line).expect("写得进");
    }
    let mut twice = Vec::new();
    for _ in 0..2 {
        let mut body = Body::new(&conn, &s, s.len());
        let len = body.len().expect("算得出");
        let mut out = Vec::new();
        body.write_to(&mut out).expect("编得出");
        assert_eq!(out.len() as u64, len, "{name}：先报的长度和写出去的一样");
        twice.push(String::from_utf8(out).expect("utf8"));
    }
    assert_eq!(twice[0], twice[1], "{name}：同一段历史两次编的一样");
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    twice.remove(0)
}

/// 调用、结果在这一种接口的请求里写成什么样（找位置用）。
fn marks(driver: Driver, id: &str) -> (String, String) {
    match driver {
        Driver::Chat => (
            format!(r#"{{"id":"{id}","type":"function""#),
            format!(r#""tool_call_id":"{id}""#),
        ),
        Driver::Responses => (
            format!(r#"{{"type":"function_call","call_id":"{id}""#),
            format!(r#"{{"type":"function_call_output","call_id":"{id}""#),
        ),
        Driver::Anthropic => (
            format!(r#"{{"type":"tool_use","id":"{id}""#),
            format!(r#"{{"type":"tool_result","tool_use_id":"{id}""#),
        ),
    }
}

/// `body` 里 `what` 只出现一次，交回位置。
fn once(body: &str, what: &str, wire: &str) -> usize {
    assert_eq!(body.matches(what).count(), 1, "{wire}：{what} 一次：{body}");
    body.find(what).unwrap_or_default()
}

/// 每个调用都有一条结果，结果照调用的先后紧跟着这一串调用（全在 `next` 那一句前面）。
fn answered_in_order(body: &str, driver: Driver, ids: &[&str], next: &str, wire: &str) {
    let mut last_call = 0;
    for id in ids {
        let (call, _) = marks(driver, id);
        let at = once(body, &call, wire);
        assert!(at > last_call, "{wire}：调用照先后");
        last_call = at;
    }
    let mut last = last_call;
    for id in ids {
        let (_, result) = marks(driver, id);
        let at = once(body, &result, wire);
        assert!(
            at > last,
            "{wire}：{id} 的结果照调用的先后、在调用后面：{body}"
        );
        last = at;
    }
    assert!(
        last < once(body, next, wire),
        "{wire}：结果在「{next}」前面"
    );
}

#[test]
fn a_call_left_without_a_result_gets_one_on_every_wire() {
    let lines = [
        record::user("做两件事", None),
        calling(&["c1", "c2"]),
        record::tool("c1", "shell", true, "c1 的输出"),
        record::user("继续", None),
    ];
    for (wire, driver) in WIRES {
        let body = encode(wire, driver, &lines);
        answered_in_order(&body, driver, &["c1", "c2"], "继续", wire);
        assert_eq!(body.matches(NO_RESULT).count(), 1, "{wire}：只补缺的那一个");
        assert_eq!(body.matches("c1 的输出").count(), 1, "{wire}");
    }
}

#[test]
fn gaps_in_the_middle_are_filled_in_place() {
    let lines = [
        record::user("头一句", None),
        // 三个调用只有中间那个有结果，这一轮被打断了。
        calling(&["c1", "c2", "c3"]),
        record::tool("c2", "shell", true, "c2 的输出"),
        record::end("interrupted", None),
        record::user("接着", None),
        saying("好"),
        record::user("再来", None),
        // 一个调用都没有结果的。
        calling(&["c4", "c5"]),
        record::user("又一句", None),
        calling(&["c6"]),
        record::tool("c6", "shell", true, "c6 的输出"),
        saying("完"),
        record::user("最后", None),
    ];
    for (wire, driver) in WIRES {
        let body = encode(&format!("mid-{wire}"), driver, &lines);
        answered_in_order(&body, driver, &["c1", "c2", "c3"], "接着", wire);
        answered_in_order(&body, driver, &["c4", "c5"], "又一句", wire);
        answered_in_order(&body, driver, &["c6"], "最后", wire);
        assert_eq!(body.matches(NO_RESULT).count(), 4, "{wire}：c1、c3、c4、c5");
        assert!(once(&body, "\"好\"", wire) > once(&body, "接着", wire));
    }
}

#[test]
fn a_log_without_gaps_gets_no_placeholder() {
    let lines = [
        record::user("做两件事", None),
        calling(&["c1", "c2"]),
        record::tool("c1", "shell", true, "c1 的输出"),
        record::user("插一句", None),
        record::tool("c2", "shell", true, "c2 的输出"),
        saying("做完了"),
        record::user("继续", None),
    ];
    for (wire, driver) in WIRES {
        let body = encode(&format!("whole-{wire}"), driver, &lines);
        answered_in_order(&body, driver, &["c1", "c2"], "继续", wire);
        assert!(!body.contains(NO_RESULT), "{wire}：{body}");
    }
}
