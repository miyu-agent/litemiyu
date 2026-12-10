//! 撤到一轮中间（UN-1，`/undo` 只撤你最近发出的那一句和它以后的）以后接着说一句：三种接口编出来的请求和「那一句根本没说过、
//! 下一句接在工具结果后面」的一样，也就是一轮进行中插话被带上时的那个样子（调用紧跟着它的结果，思考原样带回）。

use std::path::Path;

use lm2_net::Body as _;

use super::Body;
use crate::drivers::Driver;
use crate::openai::{Call, Reply};
use crate::record;
use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;

fn session(name: &str, driver: Driver) -> (std::path::PathBuf, Conn, store::Session) {
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/body-undo"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::under(&root);
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        key: None,
        driver: Some(driver),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let s = store::create(&paths.data, "s1", Path::new("/w"), "p/m").expect("建得了");
    (root, conn, s)
}

fn answer(text: &str, calls: &[&str], seen: u64) -> Vec<u8> {
    let reply = Reply {
        text: text.into(),
        reasoning: "先想一想 🤔".into(),
        calls: (calls.iter())
            .map(|id| Call {
                id: (*id).into(),
                name: "read".into(),
                arguments: "{}".into(),
            })
            .collect(),
        ..Reply::default()
    };
    let timing = record::Timing {
        seen,
        ..record::Timing::default()
    };
    record::assistant_timed(&reply, "p/m", Some(&timing))
}

fn body(conn: &Conn, s: &store::Session) -> String {
    let mut body = Body::new(conn, s, s.len());
    let len = body.len().expect("数得出");
    let mut out = Vec::new();
    body.write_to(&mut out).expect("编得出");
    assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
    String::from_utf8(out).expect("utf8")
}

#[test]
fn after_undoing_words_said_mid_turn_the_next_request_is_the_plain_interjection_shape() {
    for (k, driver) in [Driver::Chat, Driver::Anthropic, Driver::Responses]
        .into_iter()
        .enumerate()
    {
        // 撤过的：开轮的话、调用、跑工具时插的话（落盘在结果前面）、结果、带上插话的回答、收尾；插话和以后的跳过；再说一句。
        let (root, conn, undone) = session(&format!("undone-{k}"), driver);
        for line in [
            record::user("先看看文件 🙂", None),
            answer("我看一下。", &["c1"], 1),
            record::user("顺便看看测试，中文结尾", None),
            record::tool("c1", "read", true, "内容😀"),
            answer("都看了。", &[], 4),
            record::end("completed", None),
        ] {
            undone.append(&line).expect("写得进");
        }
        undone.log().skip(2, 3);
        undone.log().skip(4, 6);
        undone
            .append(&record::revert(3, &[(2, 3), (4, 6)]))
            .expect("写得进");
        undone
            .append(&record::user("换个说法 🐍", None))
            .expect("写得进");
        // 从来没说过插话的：调用、结果，接着就是那一句。
        let (root2, conn2, plain) = session(&format!("plain-{k}"), driver);
        for line in [
            record::user("先看看文件 🙂", None),
            answer("我看一下。", &["c1"], 1),
            record::tool("c1", "read", true, "内容😀"),
            record::user("换个说法 🐍", None),
        ] {
            plain.append(&line).expect("写得进");
        }
        let got = body(&conn, &undone);
        assert_eq!(got, body(&conn2, &plain), "{driver:?}");
        assert!(
            !got.contains("顺便看看测试") && !got.contains("都看了"),
            "{driver:?}：{got}"
        );
        let call = got.find("c1").expect("有调用");
        let result = got.find("内容😀").expect("有结果");
        let next = got.find("换个说法 🐍").expect("有下一句");
        assert!(call < result && result < next, "{driver:?}：{got}");
        drop((undone, plain));
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(root2);
    }
}
