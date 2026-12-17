//! 回合当中才列完工具的 MCP 服务（CT-7d）：回合开始时服务还在起，shell 里停一会儿（服务这时已经列完）再查、再调，这一轮就
//! 认它；预设关掉的服务照旧不认。

use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

/// 假的 MCP 服务：一件 `pic`，交回一段字；列工具前等 0.3 秒，头一轮请求时它还没列完。`{NAME}` 换成服务名。
const FAKE: &str = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      sleep 0.3
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"{NAME}","version":"1"}}}\n' "$id" ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"pic","description":"Draws a {NAME} picture.","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
    *'"method":"tools/call"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"{NAME} 的图😀"}]}}\n' "$id" ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
"#;

/// 跑一遍：配上 `names` 这几个服务，`more` 接在配置后面，`args` 是 `ask` 的参数（不含那一句），模型在 shell 里跑 `run`；交回
/// 第二次请求。
fn walk(names: &[&str], more: &str, args: &[&str], run: &str) -> String {
    let server = serve(vec![
        stream(calls(
            "shell",
            &serde_json::json!({"command": run, "description": "Late"}).to_string(),
        )),
        stream(says(&["好了"])),
    ]);
    let home = Home::new(None);
    let mut config = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = [\"text\"]\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    );
    for name in names {
        let script = home.work.join(format!("mcp-{name}"));
        std::fs::write(&script, FAKE.replace("{NAME}", name)).expect("写得进");
        config.push_str(&format!(
            "\n[mcp.{name}]\ncommand = [\"/bin/sh\", \"{}\"]\n",
            script.display()
        ));
    }
    config.push_str(more);
    home.write_config(&config);
    let mut all = vec!["ask", "--yes"];
    all.extend_from_slice(args);
    all.push("画一张");
    let out = home.run(&all, crate::cli::Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:?}");
    talks[1].clone()
}

/// 停 1.5 秒（服务早列完了）以后，`tool list`、`tool search` 列得出，调得通。
#[test]
fn a_server_listed_mid_turn_is_usable_in_that_turn() {
    let run = r#"sleep 1.5; "$LITEMIYU_BIN" tool list | grep late; "$LITEMIYU_BIN" tool search picture; "$LITEMIYU_BIN" tool late.pic; echo "exit=$?""#;
    let second = walk(&["late"], "", &[], run);
    assert!(
        second.contains("late.pic: Draws a late picture."),
        "{second}"
    );
    assert!(second.contains("late 的图😀"), "{second}");
    assert!(second.contains("exit=0"), "{second}");
}

/// 不先查、停一会儿以后直接调，也调得通。
#[test]
fn a_server_listed_mid_turn_answers_a_direct_call() {
    let run = r#"sleep 1.5; "$LITEMIYU_BIN" tool late.pic; echo "exit=$?""#;
    let second = walk(&["late"], "", &[], run);
    assert!(second.contains("late 的图😀"), "{second}");
    assert!(second.contains("exit=0"), "{second}");
    assert!(!second.contains("has no command"), "{second}");
}

/// 预设关掉的服务（`mcp-off`）列不出、调不到；同一个预设开着的那一个照样这一轮就能用。
#[test]
fn a_server_switched_off_by_the_preset_stays_unknown() {
    let more = "\n[presets.p]\nunlisted = \"on\"\n\n[presets.p.features]\n\"mcp-off\" = false\n";
    let run = r#"sleep 1.5; "$LITEMIYU_BIN" tool list | grep -E 'late|off'; "$LITEMIYU_BIN" tool off.pic; echo "off=$?"; "$LITEMIYU_BIN" tool late.pic; echo "late=$?""#;
    let second = walk(&["late", "off"], more, &["--preset", "p"], run);
    assert!(
        second.contains("late.pic: Draws a late picture."),
        "{second}"
    );
    assert!(!second.contains("off.pic: Draws"), "{second}");
    assert!(
        second.contains(r#"this session has no command \"off.pic\""#),
        "{second}"
    );
    assert!(!second.contains("off 的图"), "{second}");
    assert!(!second.contains("off=0"), "{second}");
    assert!(second.contains("late 的图😀"), "{second}");
    assert!(second.contains("late=0"), "{second}");
}
