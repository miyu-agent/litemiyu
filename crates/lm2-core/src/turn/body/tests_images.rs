//! 工具结果交回的图怎么编（2026-11-27 帮手四十一）：期望的字照发行版 2026.11.2 发出去的写（读图片、MCP 结果里的图
//! 三种接口、看得了和看不了图的都比过）。OpenAI Chat 的图挪到这一串结果后面的一条 user 里；Anthropic、Responses 放在
//! 结果里面；看不了图的换成占位那一句；blob 没有了、被换掉的换成文件已经不在的那一句，请求照常发（FL-7，原来报「编码要用的
//! blob … 取不出来」）。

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

/// FL-7 改了行为：原来对不上的 blob 报「编码要用的 blob sha256:… 取不出来」（`media::Unreadable`）、请求不发；现在这张图换成文件
/// 已经不在的那一句，请求照常发，三种接口一样。
#[test]
fn a_replaced_blob_is_sent_as_a_note() {
    for (name, driver) in [
        ("t-chat", Driver::Chat),
        ("t-anthropic", Driver::Anthropic),
        ("t-responses", Driver::Responses),
    ] {
        let got = encode(name, driver, true, true).expect("照常编得出");
        assert!(
            got.contains(r#"An image was attached here, but its file is no longer available.\n"#),
            "{name}: {got}"
        );
        assert!(!got.contains(DATA), "{name}: 对不上的内容不发");
        assert!(!got.contains("base64,"), "{name}: {got}");
        assert!(!got.contains(r#""type":"image""#), "{name}: {got}");
    }
}

/// 帮手一百一十七核实（会话日志不再刷盘，blob 照旧刷盘的理由）：blob 改了名、内容没落盘（断电留下半截的、空的），核对对不上；
/// 同一张图再存一次也不重写（已经在的不再写），一直坏着。原来以后这个会话每一次请求都报「编码要用的 blob … 取不出来」、不重试；
/// FL-7 起这张图每次都换成文件已经不在的那一句（`fitted::left_out`），请求照常发（上一条）。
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
        let image = Image {
            blob: hex.clone(),
            media_type: "image/png".into(),
            name: Some("图🙂.png".into()),
            width: 3,
            height: 2,
            ..Image::default()
        };
        for counting in [true, false] {
            let at = crate::drivers::Media {
                sees: true,
                blobs: &blobs,
                counting,
                replay: Default::default(),
            };
            assert_eq!(
                crate::drivers::fitted::left_out(&at, &image).as_deref(),
                Some(
                    "An image was attached here (图🙂.png), but its file is no longer available.\n"
                ),
                "数长度、写出去两遍都换成那一句"
            );
        }
    }
}

/// 一轮里人附了一张图（带名字、路径），模型 `sees` 看不看得了图；`lost` 的发以前删掉 blob。交回编好的整份请求。
fn encode_user(name: &str, driver: Driver, lost: bool) -> std::io::Result<String> {
    let root = scratch(name);
    let paths = Paths::under(&root);
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        driver: Some(driver),
        inputs: Some(vec!["text".into(), "image".into()]),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let s = store::create(&paths.data, "s1", Path::new("/w"), "p/m").expect("建得了");
    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x03\x00\x00\x00\x02xyz".to_vec();
    let blob = media::put_blob(&paths.data.join("blobs"), &png).expect("存得下");
    let image = Image {
        blob: blob.clone(),
        media_type: "image/png".into(),
        name: Some("截图.png".into()),
        path: Some("/家/截图.png".into()),
        width: 3,
        height: 2,
    };
    s.append(&record::user_with(
        "看图，结尾是表情🙂",
        None,
        None,
        &[image],
    ))
    .expect("写得进");
    if lost {
        std::fs::remove_file(media::blob_path(&paths.data.join("blobs"), &blob)).expect("删得了");
    }
    let mut body = Body::new(&conn, &s, s.len());
    let len = body.len()?;
    let mut out = Vec::new();
    body.write_to(&mut out)?;
    assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
    Ok(String::from_utf8(out).expect("utf8"))
}

const LOST: &str = "An image was attached here (截图.png, from /家/截图.png), but its file is no longer available.\n";

/// FL-7：人附的图 blob 没有了（被删了），看得了图的模型照常发，那个位置换成文件已经不在的那一句（带名字、路径），三种接口一样。
#[test]
fn a_lost_picture_is_sent_as_a_note_on_every_api() {
    for (name, driver) in [
        ("u-chat", Driver::Chat),
        ("u-anthropic", Driver::Anthropic),
        ("u-responses", Driver::Responses),
    ] {
        let kept = encode_user(&format!("{name}-kept"), driver, false).expect("编得出");
        assert!(kept.contains(DATA), "{name}: 图在的照发图：{kept}");
        assert!(!kept.contains("no longer available"), "{name}");
        let got = encode_user(name, driver, true).expect("照常编得出");
        // 写进 JSON 字符串：只有结尾的换行要转义。
        assert!(got.contains(&LOST.replace('\n', "\\n")), "{name}: {got}");
        assert!(!got.contains(DATA), "{name}");
        assert!(got.contains("看图，结尾是表情🙂"), "{name}: {got}");
    }
}

/// FL-7：OpenAI Chat 记着每一条的长度（`fill_lens`），记的时候图还在、后来才删的：这一次写出去时报「blob 取不出来」（请求还没
/// 发出去），照 `turn/request.rs` 的做法作废长度、重编一次，那张图换成那一句，先报的长度和写出去的一样。
#[test]
fn a_picture_lost_after_its_length_was_remembered_is_a_note_on_the_retry() {
    let root = scratch("u-chat-late");
    let paths = Paths::under(&root);
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        driver: Some(Driver::Chat),
        inputs: Some(vec!["text".into(), "image".into()]),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let s = store::create(&paths.data, "s1", Path::new("/w"), "p/m").expect("建得了");
    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x03\x00\x00\x00\x02late".to_vec();
    let blob = media::put_blob(&paths.data.join("blobs"), &png).expect("存得下");
    let image = Image {
        blob: blob.clone(),
        media_type: "image/png".into(),
        width: 3,
        height: 2,
        ..Image::default()
    };
    s.append(&record::user_with("看图\r\n", None, None, &[image]))
        .expect("写得进");
    let mut body = Body::new(&conn, &s, s.len());
    body.len().expect("数得出");
    std::fs::remove_file(media::blob_path(&paths.data.join("blobs"), &blob)).expect("删得了");
    let mut body = Body::new(&conn, &s, s.len());
    body.len().expect("照记着的长度数");
    let e = body.write_to(&mut Vec::new()).expect_err("写的时候才发现");
    assert!(e.to_string().starts_with("编码要用的 blob sha256:"), "{e}");
    *conn.lens.borrow_mut() = Default::default();
    let mut body = Body::new(&conn, &s, s.len());
    let len = body.len().expect("重数");
    let mut out = Vec::new();
    body.write_to(&mut out).expect("照常写得出");
    assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
    let got = String::from_utf8(out).expect("utf8");
    assert!(
        got.contains(r#"An image was attached here, but its file is no longer available.\n"#),
        "{got}"
    );
    assert!(!got.contains("base64,"), "{got}");
}
