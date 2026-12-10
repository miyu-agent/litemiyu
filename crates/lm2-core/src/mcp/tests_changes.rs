//! 服务说工具变了、调用的进度令牌（2026-11-28 帮手五十，照旧程序 `mcp/link.rs`、`client.rs` 的 `call_reporting`、`server.rs` 的
//! `watch_over`）：调用带 `_meta.progressToken`（每个连接 `p1` 起），推来的进度不碍事；服务说变了以后不等下一个回合开始，
//! 当场在后台再列一次。

use super::tests::{Home, until};
use super::*;

/// 假的服务：`$1` 记收到的每一行，`$2` 是计数的文件。两件工具起步（`echo`、`gone`）；调过一次以后先推一条进度、再回，接着推
/// `notifications/tools/list_changed`，再列时 `gone` 没了、多了 `extra`。
const FAKE: &str = r#"#!/bin/sh
log=$1; count=$2
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"server/discover"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{"listChanged":true}},"serverInfo":{"name":"fake","version":"1"}}}\n' "$id" ;;
    *'"method":"tools/list"'*)
      if [ -s "$count" ]; then
        printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","inputSchema":{"type":"object"}},{"name":"extra","inputSchema":{"type":"object"}}]}}\n' "$id"
      else
        printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","inputSchema":{"type":"object"}},{"name":"gone","inputSchema":{"type":"object"}}]}}\n' "$id"
      fi ;;
    *'"method":"tools/call"'*)
      token=$(printf '%s\n' "$line" | sed -n 's/.*"progressToken":"\([^"]*\)".*/\1/p')
      printf '{"jsonrpc":"2.0","method":"notifications/progress","params":{"progressToken":"%s","progress":1,"total":2,"message":"half"}}\n' "$token"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"done"}]}}\n' "$id"
      if [ ! -s "$count" ]; then
        echo 1 > "$count"
        printf '{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}\n'
      fi ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
"#;

#[optimize(size)]
fn names(face: &Face) -> Vec<&str> {
    face.specs.iter().map(|s| s.name.as_str()).collect()
}

#[test]
#[optimize(size)]
fn calls_carry_a_progress_token_and_a_change_is_listed_again_at_once() {
    let home = Home::new("changes");
    let script = home.root.join("fake-mcp");
    std::fs::write(&script, FAKE).unwrap();
    let (log, count) = (home.root.join("seen"), home.root.join("count"));
    home.config(&format!(
        "[mcp.probe]\ncommand = [\"/bin/sh\", {:?}, {:?}, {:?}]\n",
        script.display().to_string(),
        log.display().to_string(),
        count.display().to_string()
    ));
    let servers = Servers::read(&home.paths, &[]);
    servers.warm();
    until("列完了", || !servers.face().specs.is_empty());
    assert_eq!(
        names(&servers.face()),
        ["mcp__probe__echo", "mcp__probe__gone"]
    );
    let never = || false;
    let done = servers.call("mcp__probe__echo", "{}", &never).unwrap();
    assert_eq!(done.output, "done", "推来的进度不进结果");
    // 不再调 `face`（回合开始）：服务说变了，后台当场再列一次（同旧程序 `watch_over`）。
    until("当场再列了一次", || {
        let listing = servers.servers[0].listing();
        listing
            .tools
            .iter()
            .any(|t| t.text("name") == Some("extra"))
    });
    let lists = || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains("tools/list"))
            .count()
    };
    assert_eq!(lists(), 2, "列了两次：起来时、说变了以后");
    // 下一个回合开始时换上：多了的有、少了的没了；少了的照「没有这个工具」说。
    assert_eq!(
        names(&servers.face()),
        ["mcp__probe__echo", "mcp__probe__extra"]
    );
    let gone = servers.call("mcp__probe__gone", "{}", &never).unwrap();
    assert!(gone.output.contains("no tool named"), "{}", gone.output);
    servers.call("mcp__probe__extra", "{}", &never).unwrap();
    let calls: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .filter(|l| l.contains("tools/call"))
        .map(str::to_owned)
        .collect();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls[0]
            .contains(r#""params":{"name":"echo","arguments":{},"_meta":{"progressToken":"p1"}}"#),
        "{}",
        calls[0]
    );
    assert!(
        calls[1].contains(r#""_meta":{"progressToken":"p2"}"#),
        "{}",
        calls[1]
    );
    stop_all();
}
