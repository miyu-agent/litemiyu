//! 工具结果交回的图怎么编（2026-11-27 帮手四十一）：期望的字照发行版 2026.11.2 发出去的写（`bench/toolcmp.py` 的 `read-media`、
//! `mcp` 两组三种接口、看得了和看不了图的都比过）。OpenAI Chat 的图挪到这一串结果后面的一条 user 里；Anthropic、Responses 放在
//! 结果里面；看不了图的换成占位那一句；blob 被换掉的报「编码要用的 blob … 取不出来」。

use std::path::{Path, PathBuf};

use lm2_net::Body as _;

use super::Body;
use crate::drivers::Driver;
use crate::drivers::media::{self, Image};
use crate::openai::{Call, Reply};
use crate::record;
use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/body-images"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// 一轮：读一张图（只交回图）、读一份文字，模型 `sees` 看不看得了图；交回编好的整份请求。
fn encode(name: &str, driver: Driver, sees: bool, tamper: bool) -> std::io::Result<String> {
    let root = scratch(name);
    let paths = Paths::under(&root);
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        driver: Some(driver),
        inputs: Some(if sees {
            vec!["text".into(), "image".into()]
        } else {
            vec!["text".into()]
        }),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let s = store::create(&paths.data, "s1", Path::new("/w"), "p/m").expect("建得了");
    s.append(&record::user("看图", None)).expect("写得进");
    let reply = Reply {
        calls: vec![
            Call {
                id: "c1".into(),
                name: "read".into(),
                arguments: "{}".into(),
            },
            Call {
                id: "c2".into(),
                name: "read".into(),
                arguments: "{}".into(),
            },
        ],
        ..Reply::default()
    };
    s.append(&record::assistant(&reply, "p/m")).expect("写得进");
    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x03\x00\x00\x00\x02xyz".to_vec();
    let blob = media::put_blob(&paths.data.join("blobs"), &png).expect("存得下");
    let image = Image {
        blob: blob.clone(),
        media_type: "image/png".into(),
        width: 3,
        height: 2,
        ..Image::default()
    };
    s.append(&record::tool_with(
        "c1",
        "read",
        true,
        "",
        None,
        false,
        &[image],
        &[],
    ))
    .expect("写得进");
    s.append(&record::tool("c2", "read", true, "1\tx\n"))
        .expect("写得进");
    if tamper {
        std::fs::write(media::blob_path(&paths.data.join("blobs"), &blob), b"other").unwrap();
    }
    let mut body = Body::new(&conn, &s, s.len());
    let len = body.len()?;
    let mut out = Vec::new();
    body.write_to(&mut out)?;
    assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
    Ok(String::from_utf8(out).expect("utf8"))
}

const DATA: &str = "iVBORw0KGgoAAAANSUhEUgAAAAMAAAACeHl6";

#[test]
fn openai_chat_moves_the_picture_after_the_results() {
    let got = encode("chat", Driver::Chat, true, false).expect("编得出");
    assert!(got.contains(concat!(
        r#"{"role":"tool","tool_call_id":"c1","content":"The tool returned only images or files, in the next message.\n"}"#,
        r#",{"role":"tool","tool_call_id":"c2","content":"1\tx\n"}"#,
        r#",{"role":"user","content":[{"type":"text","text":"Images and files returned by the tool calls above.\n"},{"type":"image_url","image_url":{"url":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAMAAAACeHl6"}}]}"#
    )), "{got}");
    let blind = encode("chat-blind", Driver::Chat, false, false).expect("编得出");
    assert!(blind.contains(
        r#"{"role":"tool","tool_call_id":"c1","content":"An image was attached here, but this model cannot view images.\n"}"#
    ), "{blind}");
    assert!(!blind.contains("Images and files returned"), "{blind}");
}

#[test]
fn anthropic_and_responses_keep_the_picture_inside_the_result() {
    let got = encode("anthropic", Driver::Anthropic, true, false).expect("编得出");
    assert!(got.contains(&format!(
        r#"{{"type":"tool_result","tool_use_id":"c1","content":[{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":"{DATA}"}}}}]}}"#
    )), "{got}");
    let got = encode("responses", Driver::Responses, true, false).expect("编得出");
    assert!(got.contains(&format!(
        r#"{{"type":"function_call_output","call_id":"c1","output":[{{"type":"input_image","image_url":"data:image/png;base64,{DATA}"}}]}}"#
    )), "{got}");
    let blind = encode("responses-blind", Driver::Responses, false, false).expect("编得出");
    assert!(blind.contains(
        r#"{"type":"function_call_output","call_id":"c1","output":"An image was attached here, but this model cannot view images.\n"}"#
    ), "{blind}");
}

#[test]
fn a_replaced_blob_is_not_sent() {
    for (name, driver) in [("t-chat", Driver::Chat), ("t-anthropic", Driver::Anthropic)] {
        let e = encode(name, driver, true, true).expect_err("对不上的不发");
        let inner = e
            .get_ref()
            .and_then(|i| i.downcast_ref::<media::Unreadable>());
        assert!(inner.is_some(), "{name}: {e}");
        assert!(
            e.to_string().starts_with("编码要用的 blob sha256:"),
            "{name}: {e}"
        );
    }
}

/// 帮手一百一十七核实（会话日志不再刷盘，blob 照旧刷盘的理由）：blob 改了名、内容没落盘（断电留下半截的、空的），核对对不上，以后
/// 这个会话每一次请求都报「编码要用的 blob … 取不出来」、不重试（上一条）；同一张图再存一次也不重写（已经在的不再写），一直坏着。
#[test]
fn a_half_written_blob_stays_broken() {
    let blobs = scratch("half-blob").join("blobs");
    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x03\x00\x00\x00\x02xyz".to_vec();
    let hex = media::put_blob(&blobs, &png).expect("存得下");
    let path = media::blob_path(&blobs, &hex);
    for torn in [&png[..png.len() / 2], &[][..]] {
        std::fs::write(&path, torn).expect("写得进");
        let e = media::check(&path, &hex).expect_err("对不上");
        assert!(
            e.get_ref()
                .and_then(|i| i.downcast_ref::<media::Unreadable>())
                .is_some(),
            "{e}"
        );
        assert_eq!(media::put_blob(&blobs, &png).expect("存得下"), hex);
        assert_eq!(std::fs::read(&path).expect("读得了"), torn, "坏的留着");
    }
}
