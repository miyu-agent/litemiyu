//! 请求正文的测试（从 `body.rs` 挪出来：那个文件加了压缩以后放不下）。

use std::path::{Path, PathBuf};

use lm2_net::Body as _;

use super::Body;
use crate::openai::{Call, Reply};
use crate::record;
use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/body"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// 编出来的请求里 `messages` 那一截（去掉开头的系统提示和结尾的工具说明），和先报的长度对不对得上。
fn encoded(conn: &Conn, s: &store::Session) -> String {
    let mut body = Body::new(conn, s, s.len());
    let len = body.len().expect("数得出");
    let mut out = Vec::new();
    body.write_to(&mut out).expect("编得出");
    assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
    let text = String::from_utf8(out).expect("utf8");
    let start = String::from_utf8_lossy(&conn.ends().head).len();
    let end = text.len() - conn.ends().tail.len();
    every_with_a_comma(conn, &text[start..end])
}

/// `messages` 那一截照「每一条前面一个逗号」交回：开头没写 system 那一条的（提示词是空的，SY-3），头一条前面的逗号不写，这里补回来，
/// 下面各条测试照原样比。有没有 system 两种的长度、字节另见 [`an_empty_prompt_leaves_out_only_the_system_message`]。
fn every_with_a_comma(conn: &Conn, messages: &str) -> String {
    match conn.ends().head.ends_with(b"[") && !messages.is_empty() {
        true => format!(",{messages}"),
        false => messages.to_owned(),
    }
}

#[test]
fn words_said_between_a_call_and_its_result_go_after_it_and_skipped_lines_are_left_out() {
    let root = scratch("order");
    let paths = Paths::under(&root);
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        key: None,
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let s = store::create(&paths.data, "s1", Path::new("/w"), "p/m").expect("建得了");
    s.append(&record::user("一", None)).expect("写得进");
    let reply = Reply {
        calls: vec![Call {
            id: "c1".into(),
            name: "read".into(),
            arguments: "{}".into(),
        }],
        ..Reply::default()
    };
    s.append(&record::assistant(&reply, "p/m")).expect("写得进");
    // 跑工具的时候插了一句。
    s.append(&record::user("插一句", None)).expect("写得进");
    s.append(&record::tool("c1", "read", true, "结果"))
        .expect("写得进");
    s.append(&record::user("退回的", None)).expect("写得进");
    s.log().skip(4, 5);
    assert_eq!(
        encoded(&conn, &s),
        concat!(
            r#",{"role":"user","content":"一"}"#,
            r#",{"role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{"name":"read","arguments":"{}"}}]}"#,
            r#",{"role":"tool","tool_call_id":"c1","content":"结果"}"#,
            r#",{"role":"user","content":"插一句"}"#
        )
    );
    drop(s);
    let reopened = store::open(&paths.data, "s1").expect("开得了");
    assert!(
        reopened.log().skips().is_empty(),
        "跳过只记在内存里的，重开以后照日志里的标记"
    );
    reopened
        .append(&record::withdraw(&[(4, 5)]))
        .expect("写得进");
    drop(reopened);
    let again = store::open(&paths.data, "s1").expect("开得了");
    assert_eq!(again.log().skips(), [(4, 5)], "照日志里的标记认出跳过的");
    let _ = std::fs::remove_dir_all(root);
}

/// 一个空会话和连它的 `Conn`（`driver` 是这一家的接口）。
fn setup(name: &str, driver: crate::drivers::Driver) -> (PathBuf, Conn, store::Session) {
    let root = scratch(name);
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

/// 一条回答：带上了日志的前 `seen` 行，说了 `text`，调了 `calls` 那几次（`read`，参数 `{}`）。
fn answer(text: &str, calls: &[&str], seen: u64) -> Vec<u8> {
    let reply = Reply {
        text: text.into(),
        calls: calls
            .iter()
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

/// 回答流式收着的时候插的话（落盘在回答前面）挪到回答后面：没有调用的回答紧跟着它，有调用的跟在结果后面（同发行版：内核
/// `History::ordered` 照每条回答看到了第几条切段，一段里回答在前）。收回答以前就在的话不挪。
#[test]
fn words_said_while_an_answer_streamed_in_go_after_the_answer() {
    let (root, conn, s) = setup("late", crate::drivers::Driver::Chat);
    s.append(&record::user("一", None)).expect("写得进");
    // 第一次请求带上了 1 行；回答收着的时候插了一句。
    s.append(&record::user("插一句", None)).expect("写得进");
    s.append(&answer("前半截后半截", &[], 1)).expect("写得进");
    // 第二次请求带上了 3 行；调用收着的时候又插了两句，跑工具的时候再插一句。
    s.append(&record::user("插甲", None)).expect("写得进");
    s.append(&record::user("插乙", None)).expect("写得进");
    s.append(&answer("", &["c1"], 3)).expect("写得进");
    s.append(&record::user("插丙", None)).expect("写得进");
    s.append(&record::tool("c1", "read", true, "结果"))
        .expect("写得进");
    // 第三次请求带上了 8 行：照常的。
    s.append(&answer("好", &[], 8)).expect("写得进");
    s.append(&record::user("下一句", None)).expect("写得进");
    let want = concat!(
        r#",{"role":"user","content":"一"}"#,
        r#",{"role":"assistant","content":"前半截后半截"}"#,
        r#",{"role":"user","content":"插一句"}"#,
        r#",{"role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{"name":"read","arguments":"{}"}}]}"#,
        r#",{"role":"tool","tool_call_id":"c1","content":"结果"}"#,
        // 人这一边挨着的几句并成一条（同发行版：中间接换行）。
        r#",{"role":"user","content":"插甲\n插乙\n插丙"}"#,
        r#",{"role":"assistant","content":"好"}"#,
        r#",{"role":"user","content":"下一句"}"#
    );
    assert_eq!(encoded(&conn, &s), want);
    // 重开会话（长度缓存从头认）、跳过插的那一句：照样。
    drop(s);
    let s = store::open(&conn_paths(&root).data, "s1").expect("开得了");
    s.log().skip(1, 2);
    let conn = Conn::new(&conn_paths(&root), &chat_model()).expect("备得好");
    assert_eq!(
        encoded(&conn, &s),
        want.replace(r#",{"role":"user","content":"插一句"}"#, "")
    );
    let _ = std::fs::remove_dir_all(root);
}

/// 另两种接口照同一个先后（Anthropic：人这一边挨着的几块并成一条）。
#[test]
fn the_other_drivers_put_late_words_after_the_answer_too() {
    let (root, conn, s) = setup("late-anthropic", crate::drivers::Driver::Anthropic);
    s.append(&record::user("一", None)).expect("写得进");
    s.append(&record::user("插一句", None)).expect("写得进");
    s.append(&answer("前半截", &[], 1)).expect("写得进");
    let text = {
        let mut body = Body::new(&conn, &s, s.len());
        let len = body.len().expect("数得出");
        let mut out = Vec::new();
        body.write_to(&mut out).expect("编得出");
        assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
        String::from_utf8(out).expect("utf8")
    };
    let (one, cut, said) = (
        text.find("\"一\"").expect("有头一句"),
        text.find("前半截").expect("有回答"),
        text.find("插一句").expect("有插的话"),
    );
    assert!(one < cut && cut < said, "回答在插的话前面：{text}");
    let _ = std::fs::remove_dir_all(root);
}

fn conn_paths(root: &Path) -> Paths {
    Paths::under(root)
}

fn chat_model() -> Model {
    Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        key: None,
        ..Model::default()
    }
}

/// 回合没走完（打断、出错）的那一句和下一句话并成一条（同发行版：`core/turn-ended/`，人这一边挨着的几块并成一条）；正常走完
/// 的、压缩清空单开的那一轮（前面没有对话）不出这一句。
#[test]
fn an_unfinished_turn_is_said_before_the_next_words() {
    let (root, conn, s) = setup("ended", crate::drivers::Driver::Chat);
    s.append(&record::user("说个没完", None)).expect("写得进");
    s.append(&answer("前半截", &[], 1)).expect("写得进");
    s.append(&record::end("interrupted", None)).expect("写得进");
    // 打断了一次压缩（单开的那一轮，前面是上一轮的收尾）：不出字。
    s.append(&record::end("interrupted", None)).expect("写得进");
    s.append(&record::user("算了", None)).expect("写得进");
    s.append(&record::end("error", Some(("other", "坏了"))))
        .expect("写得进");
    s.append(&record::user("再来", None)).expect("写得进");
    s.append(&answer("好", &[], 7)).expect("写得进");
    s.append(&record::end("completed", None)).expect("写得进");
    s.append(&record::user("下一句", None)).expect("写得进");
    assert_eq!(
        encoded(&conn, &s),
        concat!(
            r#",{"role":"user","content":"说个没完"}"#,
            r#",{"role":"assistant","content":"前半截"}"#,
            r#",{"role":"user","content":"<turn-ended reason=\"interrupted\">The user interrupted this turn.</turn-ended>\n算了\n<turn-ended reason=\"error\">This turn stopped on an error.</turn-ended>\n再来"}"#,
            r#",{"role":"assistant","content":"好"}"#,
            r#",{"role":"user","content":"下一句"}"#
        )
    );
    let _ = std::fs::remove_dir_all(root);
}

/// 写出整份请求体，先报的长度要和写出去的一样。
fn whole(conn: &Conn, s: &store::Session) -> String {
    let mut body = Body::new(conn, s, s.len());
    let len = body.len().expect("数得出");
    let mut out = Vec::new();
    body.write_to(&mut out).expect("编得出");
    assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
    String::from_utf8(out).expect("utf8")
}

/// SY-3：提示词是空的，三种接口都不发系统提示；OpenAI Chat 的请求体和提示词不空的那一份比，只少了 system 那一条（连它后面的
/// 逗号），别的逐字节一样，先报的长度两种都和写出去的一样。只有一条消息的、带事实（中文、表情）、工具调用和结果的都算。
#[test]
fn an_empty_prompt_leaves_out_only_the_system_message() {
    use crate::drivers::Driver;
    for driver in [Driver::Chat, Driver::Anthropic, Driver::Responses] {
        let (root, empty, s) = setup(&format!("bare-system-{driver:?}"), driver);
        let paths = Paths::under(&root);
        std::fs::create_dir_all(&paths.config).expect("建得了");
        std::fs::write(paths.config.join("prompt.md"), "人格😀\n").expect("写得进");
        let model = Model {
            provider: "p".into(),
            name: "m".into(),
            base_url: "http://127.0.0.1:9".into(),
            key: None,
            driver: Some(driver),
            ..Model::default()
        };
        let with = Conn::new(&paths, &model).expect("备得好");
        s.append(&record::user("头一句😀", Some("<env cwd=\"/工作\"/>\n")))
            .expect("写得进");
        // 只有一条消息的。
        let (bare, full) = (whole(&empty, &s), whole(&with, &s));
        let check = |bare: &str, full: &str| match driver {
            Driver::Chat => {
                assert!(!bare.contains(r#""role":"system""#), "{bare}");
                assert_eq!(
                    full,
                    bare.replacen(
                        r#""messages":["#,
                        r#""messages":[{"role":"system","content":"人格😀"},"#,
                        1
                    )
                );
            }
            Driver::Anthropic => {
                assert!(!bare.contains(r#""system":"#), "{bare}");
                assert!(
                    full.contains(r#""system":[{"type":"text","text":"人格😀""#),
                    "{full}"
                );
            }
            Driver::Responses => {
                assert!(!bare.contains(r#""instructions":"#), "{bare}");
                assert!(full.contains(r#""instructions":"人格😀""#), "{full}");
            }
        };
        check(&bare, &full);
        s.append(&answer("看一下", &["c1"], 1)).expect("写得进");
        s.append(&record::tool("c1", "read", true, "结果🙂"))
            .expect("写得进");
        s.append(&answer("好", &[], 3)).expect("写得进");
        s.append(&record::user("再说", None)).expect("写得进");
        let (bare, full) = (whole(&empty, &s), whole(&with, &s));
        check(&bare, &full);
        drop(s);
        let _ = std::fs::remove_dir_all(root);
    }
}
