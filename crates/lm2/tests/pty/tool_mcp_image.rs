//! 经命令调的 MCP 工具交回的图（CT-4）：挂到外层前台 `shell` 那次调用的结果上，看得了图的模型收到图，看不了的照 `view` 的
//! 那一句占位。刚配好、头一轮还在后台起的 MCP 服务，`tool list` 现查：头一轮的 shell 里就列得出、调得通。

use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

/// 假的 MCP 服务：一件 `pic`，交回一张 1×1 的 PNG 和一段字；起得慢一点（列工具前等 0.3 秒），头一轮请求时它还没列完。
const FAKE: &str = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      sleep 0.3
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"1"}}}\n' "$id" ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"pic","description":"Draws a picture.","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
    *'"method":"tools/call"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"image","data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGBgAAAABQABh6FO1AAAAABJRU5ErkJggg==","mimeType":"image/png"},{"type":"text","text":"一张图😀"}]}}\n' "$id" ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
"#;

const RUN: &str =
    r#""$LITEMIYU_BIN" tool list | grep fake; "$LITEMIYU_BIN" tool fake.pic; echo "exit=$?""#;

/// 跑一遍：`inputs` 是模型那一档的输入；交回第二次请求。
fn walk(inputs: &str) -> String {
    let server = serve(vec![
        stream(calls(
            "shell",
            &serde_json::json!({"command": RUN, "description": "Picture"}).to_string(),
        )),
        stream(says(&["看到了"])),
    ]);
    let home = Home::new(None);
    let script = home.work.join("fake-mcp");
    std::fs::write(&script, FAKE).expect("写得进");
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = {inputs}\n\n[models]\nchat = \"fake/m1\"\n\n\
         [mcp.fake]\ncommand = [\"/bin/sh\", \"{}\"]\n",
        server.base_url,
        script.display()
    ));
    let out = home.run(&["ask", "--yes", "画一张"], crate::cli::Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:?}");
    let second = talks[1].clone();
    // 头一轮就列得出、调得通。
    assert!(second.contains("fake.pic: Draws a picture."), "{second}");
    assert!(second.contains("一张图😀"), "{second}");
    assert!(second.contains("exit=0"), "{second}");
    second
}

#[test]
fn an_mcp_picture_reaches_a_model_that_sees() {
    let second = walk(r#"["text", "image"]"#);
    assert!(
        second.contains(
            r#"{"type":"image_url","image_url":{"url":"data:image/png;base64,iVBORw0KGgo"#
        ),
        "{second}"
    );
}

#[test]
fn a_blind_model_gets_the_placeholder_for_an_mcp_picture() {
    let second = walk(r#"["text"]"#);
    assert!(
        second.contains("but this model cannot view images."),
        "{second}"
    );
    assert!(!second.contains("data:image/png"), "{second}");
}
