//! 「服务说工具变了」赶在两个时机上（帮手六十八甲审 DM-1 时加的红测试）：
//!
//! - A-1：刚起来列工具的那一下，服务答完 `tools/list` 紧接着说「变了」。
//! - A-2：说变了以后后台正在再列的那一下，服务答完又说一次「变了」。
//!
//! 两种都该再列一次，换上最后那一份工具。

use super::tests::{Home, until};
use super::*;
use std::time::Instant;

/// 假的服务：`$1` 记收到的每一行，`$2` 是记列过几次的文件，`$3` 是剧本（`first`：头一次答完 `tools/list` 马上说变了；
/// `again`：调过一次工具说变了，后台再列的那一次答完又说变了）。第 n 次列交回 `echo` 加上 `v<n>`。
const FAKE: &str = r#"#!/bin/sh
log=$1; count=$2; plot=$3
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"server/discover"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{"listChanged":true}},"serverInfo":{"name":"fake","version":"1"}}}\n' "$id" ;;
    *'"method":"tools/list"'*)
      n=$(( $(cat "$count" 2>/dev/null || echo 0) + 1 ))
      echo "$n" > "$count"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","inputSchema":{"type":"object"}},{"name":"v%s","inputSchema":{"type":"object"}}]}}\n' "$id" "$n"
      if [ "$plot" = first ] && [ "$n" = 1 ]; then
        printf '{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}\n'
      fi
      if [ "$plot" = again ] && [ "$n" = 2 ]; then
        printf '{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}\n'
      fi ;;
    *'"method":"tools/call"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"done"}]}}\n' "$id"
      if [ "$plot" = again ]; then
        printf '{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}\n'
      fi ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
"#;

#[optimize(size)]
fn servers(home: &Home, plot: &str) -> Servers {
    let script = home.root.join("fake-mcp");
    std::fs::write(&script, FAKE).unwrap();
    let (log, count) = (home.root.join("seen"), home.root.join("count"));
    home.config(&format!(
        "[mcp.probe]\ncommand = [\"/bin/sh\", {:?}, {:?}, {:?}, {:?}]\n",
        script.display().to_string(),
        log.display().to_string(),
        count.display().to_string(),
        plot
    ));
    Servers::read(&home.paths, &[])
}

#[optimize(size)]
fn has(servers: &Servers, tool: &str) -> bool {
    servers.servers[0]
        .listing()
        .tools
        .iter()
        .any(|t| t.text("name") == Some(tool))
}

/// 等到 `tool` 出现，最多 `secs` 秒；`turns` 的每 20 毫秒开一个回合（`face`）。
#[optimize(size)]
fn appears(servers: &Servers, tool: &str, secs: u64, turns: bool) -> bool {
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        if turns {
            servers.face();
        }
        if has(servers, tool) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// A-1：起来时列完工具，服务紧接着说变了。原来记「列到第几次变了」是在列完、写完缓存以后才读，那一次「变了」被当成已经列过，
/// 之后回合开始时也不再列：工具面一直是旧的（`v2` 永远不出现）。
#[test]
#[optimize(size)]
fn a_change_right_after_the_first_listing_is_listed_again() {
    let home = Home::new("race-first");
    let servers = servers(&home, "first");
    servers.warm();
    // 列完了：修好以后头一次列的 `v1` 马上就被再列的 `v2` 换掉，可能看不到 `v1`（帮手七十六改：原来只等 `v1`，修好后十秒等不到）。
    until("列完了", || has(&servers, "v1") || has(&servers, "v2"));
    let got = appears(&servers, "v2", 5, true);
    stop_all();
    assert!(
        got,
        "刚列完就说变了的那一次丢了：开了 5 秒的回合，工具还是头一次列的那一份"
    );
}

/// A-2：说变了以后后台正在再列，这时服务又说一次变了。原来那一次叫醒看门的时「后台在列」，不再起；列完只记到开始列时的
/// 那一次，没人再看，要等下一个回合开始才再列，违背「当场再列」（不开回合，`v3` 不出现）。
#[test]
#[optimize(size)]
fn a_change_while_listing_again_is_listed_again_at_once() {
    let home = Home::new("race-again");
    let servers = servers(&home, "again");
    servers.warm();
    until("列完了", || has(&servers, "v1"));
    servers.face();
    let never = || false;
    servers.call("mcp__probe__echo", "{}", &never).unwrap();
    until("说变了以后再列了一次", || {
        has(&servers, "v2") || has(&servers, "v3")
    });
    let got = appears(&servers, "v3", 3, false);
    stop_all();
    assert!(
        got,
        "再列的那一下又说了变了，没有当场再列：3 秒里工具还是第二次列的那一份"
    );
}
