//! MCP 服务说工具变了（`notifications/tools/list_changed`，2026-11-28 帮手五十）：同旧程序（`mcp/server.rs` 的 `watch_over`
//! 收到就再列、`session/actor/mcp.rs` 回合开始换工具面），开着的窗口下一句话的请求里就有新的工具、没了的不再有；工具面
//! 只在回合开始时换，同一轮里接着的请求不变。调工具带进度令牌 `p1`、`p2`。

use std::os::unix::fs::PermissionsExt;

use crate::replies::{runs, says};
use crate::support::{Session, served};

/// 假的服务：`$1` 记收到的每一行，`$2` 是计数的文件。起步两件（`echo`、`gone`）；调过一次以后推 `list_changed`，再列时
/// `gone` 没了、多了 `extra`。
const FAKE: &str = r#"#!/bin/sh
log=$1; count=$2
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{"listChanged":true}},"serverInfo":{"name":"fake","version":"1"}}}\n' "$id" ;;
    *'"method":"tools/list"'*)
      if [ -s "$count" ]; then
        printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"Echo.","inputSchema":{"type":"object"}},{"name":"extra","description":"Later.","inputSchema":{"type":"object"}}]}}\n' "$id"
      else
        printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"Echo.","inputSchema":{"type":"object"}},{"name":"gone","description":"Goes.","inputSchema":{"type":"object"}}]}}\n' "$id"
      fi ;;
    *'"method":"tools/call"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"echoed"}]}}\n' "$id"
      if [ ! -s "$count" ]; then
        echo 1 > "$count"
        printf '{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}\n'
      fi ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
"#;

#[test]
fn a_changed_tool_list_reaches_the_next_turn_of_an_open_window() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("litemiyu-pty-mcp-changes-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).expect("建得了");
    let script = dir.join("fake-mcp");
    std::fs::write(&script, FAKE).expect("写得进");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    let (log, count) = (dir.join("seen"), dir.join("count"));
    // CT-3：MCP 服务的工具经命令 `litemiyu tool fake.<工具>` 调，不在请求的工具里；工具面换没换照命令调不调得通看（换了以后
    // 没了的报「这个会话没有这条命令」）。原来照请求里的工具名看，第二次调的也是 `echo`、下一句话只调 `extra`。
    let server = served(vec![
        says(&["热好了。"]),
        runs("fake.echo", "{}"),
        runs("fake.gone", "{}"),
        says(&["调了两次。"]),
        runs("fake.gone", "{}"),
        runs("fake.extra", "{}"),
        says(&["新的也调了。"]),
    ]);
    let config = format!(
        "{}\n[mcp.fake]\ncommand = [\"/bin/sh\", \"{}\", \"{}\", \"{}\"]\n",
        crate::cli::config(&server.base_url),
        script.display(),
        log.display(),
        count.display()
    );
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    // 头一句话：没缓存的服务在后台列工具，这一轮还没有它的工具。
    session.type_text("热一下");
    session.press_enter();
    session.wait_for("热好了。", "答完");
    session.wait_until("服务列完了工具", |_| {
        std::fs::read_to_string(&log).is_ok_and(|l| l.contains("tools/list"))
    });
    session.type_text("调一下");
    session.press_enter();
    session.wait_for("调了两次。", "调了两次 echo");
    session.type_text("再调新的");
    session.press_enter();
    session.wait_for("新的也调了。", "调了新的工具");
    let talks: Vec<String> = server
        .received()
        .iter()
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .collect();
    let refused = |n: usize, name: &str| {
        talks[n].contains(&format!("this session has no command \\\"fake.{name}\\\""))
    };
    assert_eq!(talks.len(), 7, "{talks:?}");
    assert!(
        !refused(3, "gone") && talks[3].contains("echoed"),
        "同一轮里接着的调用不换工具面：{}",
        talks[3]
    );
    assert!(refused(5, "gone"), "下一句话没了少的：{}", talks[5]);
    assert!(
        !refused(6, "extra") && talks[6].matches("echoed").count() == 3,
        "新工具调得通：{}",
        talks[6]
    );
    let seen = std::fs::read_to_string(&log).expect("服务记了");
    let calls: Vec<&str> = seen.lines().filter(|l| l.contains("tools/call")).collect();
    assert_eq!(calls.len(), 3, "{seen}");
    for (k, line) in calls.iter().enumerate() {
        assert!(
            line.contains(&format!("\"_meta\":{{\"progressToken\":\"p{}\"}}", k + 1)),
            "调工具带进度令牌：{line}"
        );
    }
    drop(std::fs::remove_dir_all(&dir));
}
