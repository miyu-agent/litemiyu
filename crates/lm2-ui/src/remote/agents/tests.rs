//! 子代理在做什么（帮手六十）：照回合交来的事记，字同终端状态行；只在要变的时候说变了。

use lm2_core::openai::Reply;
use lm2_core::record::Usage as Spent;
use lm2_core::turn::Event;

use super::{Looks, Track, ended_text, tag};
use crate::remote::usage::Words;

fn words() -> Words {
    Words::load("zh").expect("编进程序的字")
}

/// 一轮里：想、说、调 shell（参数分两段到、说完了取对象），每一步状态行的字和该不该发通知。
#[test]
fn thinking_replying_and_a_tool_with_its_subject_like_the_status_row() {
    let (words, human) = (words(), Looks::load("zh"));
    let mut t = Track::default();
    let shown = |t: &Track| t.shown(&words, &human);
    assert!(t.began(&human), "一轮开始要发");
    assert!(!t.event(
        &Event::Request {
            seen: 3,
            changed: false
        },
        &human
    ));
    assert_eq!(t.seen(), 3);
    assert!(t.event(&Event::Reasoning("先想想🤔"), &human), "开始想");
    assert!(!t.event(&Event::Reasoning("再想想"), &human), "接着想不发");
    assert_eq!(shown(&t).1, "思考中");
    assert_eq!(shown(&t).0["doing"].as_str(), Some("thinking"));
    assert!(t.event(&Event::Text("我来看看📂"), &human), "开始说");
    assert_eq!(shown(&t).1, "回答中");
    assert_eq!(t.streaming(), ("先想想🤔再想想", "我来看看📂"));
    assert!(
        t.event(
            &Event::Call {
                index: 0,
                name: "shell"
            },
            &human
        ),
        "开始调工具"
    );
    let (extra, text) = shown(&t);
    assert_eq!(extra["doing"].as_str(), Some("tool"));
    assert_eq!(extra["tool"]["name"].as_str(), Some("shell"));
    assert!(extra["tool"]["subject"].is_null(), "参数没写完");
    assert!(
        !text.is_empty() && !text.contains(" · "),
        "只有名字：{text}"
    );
    for piece in [r#"{"command":"sleep 4","#, r#""description":"等一会儿⏳"}"#] {
        let args = Event::CallArgs {
            index: 0,
            text: piece,
        };
        assert!(!t.event(&args, &human), "参数一段段到不发");
    }
    let reply = Reply {
        usage: Spent {
            input: 1000,
            output: 20,
            cache_read: 600,
            cache_write: 0,
        },
        ..Reply::default()
    };
    let replied = Event::Replied {
        reply: &reply,
        first_ms: Some(10),
        ms: 50,
        cut: None,
    };
    assert!(t.event(&replied, &human), "对象出来了要发");
    let (extra, text) = shown(&t);
    // 出厂的工具表里 shell 的对象是命令本身（终端状态行同样写它）。
    assert_eq!(extra["tool"]["subject"].as_str(), Some("sleep 4"));
    assert!(text.ends_with(" · sleep 4"), "{text}");
    assert_eq!(extra["tokens"].as_u64(), Some(1020), "输入加输出");
    assert_eq!(t.streaming(), ("", ""), "说完了的字在日志里了");
    assert!(t.ended(&human), "一轮结束要发");
    assert_eq!(shown(&t).1, "", "一轮没在跑的空着");
    assert!(shown(&t).0["doing"].is_null());
    assert!(!t.busy());
}

/// 结束了的：交回了报告写「完成」，别的照面板那一句去掉括号；切进去以后输入框那一句。
#[test]
fn ended_rows_and_the_child_tag() {
    let words = words();
    assert_eq!(ended_text(&words, true, "（完成 3s）"), "完成");
    assert_eq!(ended_text(&words, false, "（已停止）"), "已停止");
    assert_eq!(tag(&words, "查测试🧪"), "子代理 · 查测试🧪");
}
