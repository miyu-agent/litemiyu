//! CT-6：`ask -s` 接着改前的程序跑出来的一轮（`old_files.rs` 的 [`ASKS`]：`read`、`write`、`edit`、`ask_user` 各一次），三种接口
//! 各说一句。旧的调用和结果照原样发（工具名不改写、不转成文字）；交给模型的工具只有三件原生的；模型又调 `read` 的，回一句改用什么，
//! 照这一家的写法配好对。假服务器照各家的规矩核对每一个请求：
//!
//! - OpenAI Chat：带 `tool_calls` 的回答后面紧跟着每个调用的 `tool` 一条（编号对得上、不多不少），`tool` 不单独出现。
//! - Responses：每个 `function_call_output` 前面有同一编号的 `function_call`，每个 `function_call` 都有结果。
//! - Anthropic：消息照「你说、回答」轮流排，头一条是你说的；带 `tool_use` 的回答下一条是你说的，开头是这几次调用的
//!   `tool_result`（编号对得上、不多不少），`tool_result` 不出现在别处；历史里有调用的请求带 `tools`。
//!
//! 三家公开的规矩都不核对历史里的调用名在不在这次的 `tools` 里（2026-12-14 真模型经网关三种接口各续了一个旧会话，都没有被拒），
//! 所以旧的名字照原样发。
//!
//! 这条测试在 CT-6 以前就过：三种接口的编码本来就照日志原样发，CT-3b 删工具时没有改编码。它锁住这个形状，以后谁改了编码
//! （比如把旧调用改写掉了一半）会红。

use lm2_testkit::{Piece, Reply};
use serde_json::Value;

use crate::cli::{Home, Input, serve, stream};
use crate::old_files::ASKS;
use crate::replies::{calls, says};
use crate::wire_replies::{anthropic, responses};

/// 模型又调 `read` 时回给它的那一句（`resources/core/tool-results/read-moved.txt`，同 `old_asks.rs`）。
const READ_MOVED: &str = "The read tool is not available.\n";

const OLD: [&str; 4] = ["read", "write", "edit", "ask_user"];

fn sse(body: String) -> Reply {
    Reply::stream(vec![Piece::Bytes(body.into_bytes())])
}

/// 一种接口：配置里的写法、两次回答（调 `read`，说完）、照这一家的规矩核对一个请求并交回（交给模型的工具名、历史里调过的
/// 工具名、每次调用的结果原文）。
struct Wire {
    driver: &'static str,
    replies: fn() -> Vec<Reply>,
    check: fn(&Value) -> Checked,
}

#[derive(Default)]
struct Checked {
    offered: Vec<String>,
    called: Vec<String>,
    results: Vec<String>,
}

const READ_ARGS: &str = r#"{"file_path":"笔记.txt"}"#;

const WIRES: [Wire; 3] = [
    Wire {
        driver: "openai-chat",
        replies: || {
            vec![
                stream(calls("read", READ_ARGS)),
                stream(says(&["接着做完了。"])),
            ]
        },
        check: chat,
    },
    Wire {
        driver: "openai-responses",
        replies: || {
            vec![
                sse(responses("", "", "", Some(("id_1", "read", READ_ARGS)))),
                sse(responses("", "", "接着做完了。", None)),
            ]
        },
        check: responses_rules,
    },
    Wire {
        driver: "anthropic",
        replies: || {
            vec![
                sse(anthropic("", "", "", Some(("id_1", "read", READ_ARGS)))),
                sse(anthropic("", "", "接着做完了。", None)),
            ]
        },
        check: anthropic_rules,
    },
];

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .concat(),
        _ => String::new(),
    }
}

fn chat(body: &Value) -> Checked {
    let mut out = Checked {
        offered: names(&body["tools"], |t| &t["function"]["name"]),
        ..Checked::default()
    };
    let messages = body["messages"].as_array().expect("有 messages");
    let mut owed: Vec<String> = Vec::new();
    for m in messages {
        if m["role"] == "tool" {
            let id = m["tool_call_id"].as_str().expect("tool 带编号");
            assert_eq!(
                owed.first().map(String::as_str),
                Some(id),
                "结果照调用的先后紧跟着"
            );
            owed.remove(0);
            out.results.push(text_of(&m["content"]));
            continue;
        }
        assert!(owed.is_empty(), "调用 {owed:?} 没有结果就接了别的");
        for call in m["tool_calls"].as_array().into_iter().flatten() {
            owed.push(call["id"].as_str().expect("调用带编号").to_owned());
            out.called.push(
                call["function"]["name"]
                    .as_str()
                    .expect("有名字")
                    .to_owned(),
            );
        }
    }
    assert!(owed.is_empty(), "最后的调用 {owed:?} 没有结果");
    out
}

fn responses_rules(body: &Value) -> Checked {
    let mut out = Checked {
        offered: names(&body["tools"], |t| &t["name"]),
        ..Checked::default()
    };
    let mut open: Vec<String> = Vec::new();
    for item in body["input"].as_array().expect("有 input") {
        match item["type"].as_str() {
            Some("function_call") => {
                open.push(item["call_id"].as_str().expect("带编号").to_owned());
                out.called
                    .push(item["name"].as_str().expect("有名字").to_owned());
            }
            Some("function_call_output") => {
                let id = item["call_id"].as_str().expect("带编号");
                let at = open.iter().position(|o| o == id);
                assert!(at.is_some(), "结果 {id} 前面没有这个调用");
                open.remove(at.unwrap_or_default());
                out.results.push(text_of(&item["output"]));
            }
            _ => {}
        }
    }
    assert!(open.is_empty(), "调用 {open:?} 没有结果");
    out
}

fn anthropic_rules(body: &Value) -> Checked {
    let mut out = Checked {
        offered: names(&body["tools"], |t| &t["name"]),
        ..Checked::default()
    };
    let messages = body["messages"].as_array().expect("有 messages");
    assert_eq!(
        messages.first().map(|m| &m["role"]),
        Some(&"user".into()),
        "头一条是你说的"
    );
    let mut owed: Vec<String> = Vec::new();
    for (k, m) in messages.iter().enumerate() {
        if k > 0 {
            assert_ne!(
                m["role"],
                messages[k - 1]["role"],
                "第 {k} 条和前一条同一边"
            );
        }
        let blocks = m["content"].as_array().cloned().unwrap_or_default();
        let results: Vec<&Value> = blocks
            .iter()
            .filter(|b| b["type"] == "tool_result")
            .collect();
        if !owed.is_empty() {
            let leading: Vec<&str> = blocks
                .iter()
                .take_while(|b| b["type"] == "tool_result")
                .filter_map(|b| b["tool_use_id"].as_str())
                .collect();
            assert_eq!(leading, owed, "第 {k} 条开头是上一条的几次调用的结果");
        }
        assert_eq!(
            results.len(),
            owed.len(),
            "第 {k} 条的结果和上一条的调用一样多"
        );
        for r in results {
            out.results.push(text_of(&r["content"]));
        }
        owed.clear();
        for b in blocks.iter().filter(|b| b["type"] == "tool_use") {
            assert_eq!(m["role"], "assistant");
            owed.push(b["id"].as_str().expect("带编号").to_owned());
            out.called
                .push(b["name"].as_str().expect("有名字").to_owned());
        }
    }
    assert!(owed.is_empty(), "最后的调用 {owed:?} 没有结果");
    if !out.called.is_empty() {
        assert!(body.get("tools").is_some(), "历史里有调用的请求带 tools");
    }
    out
}

fn names(tools: &Value, name: fn(&Value) -> &Value) -> Vec<String> {
    tools
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| name(t).as_str().map(str::to_owned))
        .collect()
}

#[test]
fn an_old_session_goes_on_in_each_wire_and_every_request_keeps_its_rules() {
    for wire in WIRES {
        let server = serve((wire.replies)());
        let home = Home::new(Some(&server.base_url));
        home.write_config(&format!(
            "[providers.fake]\ndriver = \"{}\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
             [providers.fake.models.\"m1\"]\ninputs = [\"text\", \"image\"]\n[models]\nchat = \"fake/m1\"\n",
            wire.driver, server.base_url
        ));
        std::fs::write(home.work.join("笔记.txt"), "第一行（改过）\r\n结尾😀").expect("写得进");
        ASKS.place(&home);
        let out = home.run(&["ask", "-s", ASKS.id, "接着说"], Input::Null);
        assert_eq!(out.code, Some(0), "{}：{}", wire.driver, out.stderr);
        assert!(
            out.stdout.contains("接着做完了。"),
            "{}：{}",
            wire.driver,
            out.stdout
        );
        let talks = server.talks();
        assert_eq!(talks.len(), 2, "{}：调一次、说完一次", wire.driver);
        let first = (wire.check)(&serde_json::from_str(&talks[0]).expect("JSON"));
        let second = (wire.check)(&serde_json::from_str(&talks[1]).expect("JSON"));
        for got in [&first, &second] {
            assert_eq!(
                got.offered,
                ["schedule_wakeup", "shell", "view"],
                "{}",
                wire.driver
            );
        }
        // 旧的四次调用照原样带着，名字不改写；头一次请求里没有别的调用。
        assert_eq!(first.called, OLD, "{}", wire.driver);
        assert!(
            first.results[3].starts_with("\"用哪种颜色？\" = (no answer)"),
            "{}：{:?}",
            wire.driver,
            first.results
        );
        // 模型又调 `read`：不跑，回一句改用什么，和调用配好对。
        assert_eq!(
            second.called,
            ["read", "write", "edit", "ask_user", "read"],
            "{}",
            wire.driver
        );
        assert_eq!(
            second.results.last().map(String::as_str),
            Some(READ_MOVED),
            "{}",
            wire.driver
        );
        assert_eq!(
            std::fs::read(home.work.join("笔记.txt")).expect("在"),
            "第一行（改过）\r\n结尾😀".as_bytes(),
            "{}",
            wire.driver
        );
    }
}
