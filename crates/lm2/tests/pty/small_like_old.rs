//! 几处小的和旧程序对齐（帮手四十五，2026-11-27）：`history`、`session_usage` 的结果以换行结尾；`litemiyu acp` 后面多写的词不管；
//! `ask` 里调 `schedule_wakeup` 一律用不了（写了 `--yes` 也是：旧程序的设计说没人看着的一次运行不给，发行版写了 `--yes` 时收下了，
//! 进程跟着就退出、那一次永远不会到，照设计不收）。期望的字照发行版 2026.11.2 回给模型的写。

use crate::cli::{Home, Input, json, serve, stream};
use crate::replies::{calls, says};

/// 一次 `ask`：模型调一次 `name`，交回第二次请求里那条工具结果。
fn result(args: &[&str], name: &str, arguments: &str) -> String {
    let server = serve(vec![
        stream(calls(name, arguments)),
        stream(says(&["好。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(args, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    let second: serde_json::Value = serde_json::from_str(&talks[1]).expect("JSON");
    second["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .find(|m| m["role"] == "tool")
        .and_then(|m| m["content"].as_str())
        .expect("有工具结果")
        .to_owned()
}

#[test]
fn history_and_usage_end_with_a_newline() {
    assert_eq!(
        result(&["ask", "go"], "history", r#"{"query":"hello"}"#),
        "No entries found\n"
    );
    assert_eq!(
        result(&["ask", "go"], "history", r#"{"since":"garbage"}"#),
        "\"garbage\" is not a time. Formats: 2026-09-29 14:00 or 2026-09-29.\n"
    );
    let usage = result(&["ask", "go"], "session_usage", "{}");
    assert!(
        usage.starts_with("Usage so far: 1 requests, ")
            && usage.ends_with(", not counting waits for the user.\n"),
        "{usage:?}"
    );
}

#[test]
fn acp_ignores_words_written_after_it() {
    let home = Home::new(None);
    let out = home.run(
        &["acp", "x"],
        Input::Bytes(
            br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}
"#
            .to_vec(),
        ),
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    let hello = json(out.stdout.lines().next().expect("有一行"));
    assert_eq!(hello["result"]["protocolVersion"], 1, "{hello}");
}

#[test]
fn ask_does_not_take_a_wakeup_even_with_yes() {
    let wakeup = r#"{"delay_seconds":60,"prompt":"go","reason":"r"}"#;
    for args in [&["ask", "go"][..], &["ask", "--yes", "go"][..]] {
        assert_eq!(
            result(args, "schedule_wakeup", wakeup),
            // 发行版这一句不带行尾的换行。
            "Loops are not available in this session.",
            "{args:?}"
        );
    }
}
