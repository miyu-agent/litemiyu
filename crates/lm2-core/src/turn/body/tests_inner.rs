//! 经通道来的内层调用的结果（CT-1，`k:"inner"`）不进请求：三种接口编出来的请求和日志里没有那几条时逐字节一样，不会变成找不到
//! 调用的工具结果。

use std::path::{Path, PathBuf};

use lm2_net::Body as _;

use super::Body;
use crate::drivers::Driver;
use crate::openai::{Call, Reply};
use crate::record;
use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/body-inner"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// 一轮：一次 `shell`，跑着时经通道调了两次（`with_inner` 的写进日志），接着说完；交回编好的整份请求。
fn encode(name: &str, driver: Driver, with_inner: bool) -> String {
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
    s.append(&record::user("改一下😀", None)).expect("写得进");
    let reply = Reply {
        calls: vec![Call {
            id: "c1".into(),
            name: "shell".into(),
            arguments:
                r#"{"command":"\"$LITEMIYU_BIN\" tool read --file_path /w/a","description":"读"}"#
                    .into(),
        }],
        ..Reply::default()
    };
    s.append(&record::assistant(&reply, "p/m")).expect("写得进");
    if with_inner {
        for (id, name, output) in [
            ("c1.i1", "read", "内层的秘密😀\n"),
            ("c1.i2", "write", "写好了\n"),
        ] {
            let line = record::inner_pieces(
                (
                    "c1",
                    r#"{"file_path":"/w/a","content":"内层的秘密😀\r\n"}"#,
                    None,
                ),
                (id, name, true, output),
                None,
                false,
                &[],
                &[(PathBuf::from("/w/a"), "h1".to_owned())],
                &[],
            );
            s.append(&line).expect("写得进");
        }
    }
    s.append(&record::tool("c1", "shell", true, "外层的输出\n"))
        .expect("写得进");
    let after = Reply {
        text: "改好了".into(),
        ..Reply::default()
    };
    s.append(&record::assistant(&after, "p/m")).expect("写得进");
    s.append(&record::user("再看看", None)).expect("写得进");
    let mut body = Body::new(&conn, &s, s.len());
    let len = body.len().expect("算得出");
    let mut out = Vec::new();
    body.write_to(&mut out).expect("编得出");
    assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    String::from_utf8(out).expect("utf8")
}

#[test]
fn inner_results_never_reach_the_request_on_any_wire() {
    for (name, driver) in [
        ("chat", Driver::Chat),
        ("responses", Driver::Responses),
        ("anthropic", Driver::Anthropic),
    ] {
        let with = encode(&format!("{name}-with"), driver, true);
        let without = encode(&format!("{name}-without"), driver, false);
        assert!(!with.contains("内层的秘密"), "{name}：{with}");
        assert!(!with.contains("c1.i1"), "{name}");
        assert_eq!(with, without, "{name}：有没有内层的那几条，请求逐字节一样");
        assert_eq!(with.matches("外层的输出").count(), 1, "{name}");
    }
}
