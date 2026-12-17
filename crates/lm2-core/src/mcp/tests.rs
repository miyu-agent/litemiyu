//! MCP 模块的测试（照旧程序 `lm-engine/tests/session/mcp.rs`、`tests/mcp/` 的几条）：真起一个照剧本回话的服务进程（一段
//! `/bin/sh` 脚本，在标准输入输出上一行一条，收到的每一行记进一个文件），网址的服务照本机端口上的假服务（`tests_http.rs`）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::*;

/// 假的服务：`$1` 记收到的每一行，`$2` 记自己的进程号，`$3` 是时代（`legacy`：`server/discover` 回「没有这个方法」；`modern`：
/// 答得上；`deaf`：不答）。三件工具：`echo` 回参数里的 `text`，`slow` 不回，`die` 当场退出。
const FAKE: &str = r#"#!/bin/sh
log=$1; pids=$2; era=$3
echo $$ >> "$pids"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"server/discover"'*)
      case "$era" in
        modern) printf '{"jsonrpc":"2.0","id":%s,"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}},"instructions":"Modern rules."}}\n' "$id" ;;
        deaf) ;;
        *) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
      esac ;;
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"1"},"instructions":"  Use echo politely.\\n"}}\n' "$id" ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","title":"Echo","description":"Says it back.","inputSchema":{"type":"object","required":["text"],"properties":{"text":{"type":"string"}}},"annotations":{"readOnlyHint":true}},{"name":"slow","inputSchema":{"type":"object"}},{"name":"die","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
    *'"name":"echo"'*)
      text=$(printf '%s\n' "$line" | sed -n 's/.*"text":"\([^"]*\)".*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"%s"}]}}\n' "$id" "$text" ;;
    *'"name":"die"'*) exit 1 ;;
    *'"name":"slow"'*) ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
"#;

/// 起服务进程的测试一个一个跑：[`stop_all`] 收的是整个进程里连着的服务，并着跑会收掉别的测试的（`turn/inner_tests.rs` 也拿它）。
pub(crate) static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 一个临时的数据目录，用完删掉。拿着 [`SERIAL`]。
pub(super) struct Home {
    pub root: PathBuf,
    pub paths: Paths,
    _serial: std::sync::MutexGuard<'static, ()>,
}

impl Home {
    pub fn new(name: &str) -> Home {
        let serial = SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test"
        ))
        .join(format!("mcp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::under(&root);
        std::fs::create_dir_all(&paths.config).unwrap();
        Home {
            root,
            paths,
            _serial: serial,
        }
    }

    pub fn config(&self, text: &str) {
        std::fs::write(self.paths.config_file(), text).unwrap();
    }

    /// 配一个本机的服务 `probe`，时代照 `era`。
    fn probe(&self, era: &str, more: &str) {
        let script = self.root.join("fake-mcp");
        std::fs::write(&script, FAKE).unwrap();
        let words = [
            "/bin/sh".to_owned(),
            script.display().to_string(),
            self.file("seen").display().to_string(),
            self.file("pids").display().to_string(),
            era.to_owned(),
        ];
        let quoted: Vec<String> = words.iter().map(|w| format!("{w:?}")).collect();
        self.config(&format!(
            "[mcp.probe]\ncommand = [{}]\n{more}",
            quoted.join(", ")
        ));
    }

    fn file(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// 服务收到的每一行。
    fn seen(&self) -> Vec<String> {
        std::fs::read_to_string(self.file("seen"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// 起过的进程号。
    fn pids(&self) -> Vec<String> {
        std::fs::read_to_string(self.file("pids"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// 进程还在不在（`kill -0`）。
fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// 十秒内等到 `ok`。
pub(super) fn until(what: &str, ok: impl Fn() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "十秒内等到：{what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn quick() -> Options {
    Options {
        waits: Waits {
            probe: Duration::from_millis(500),
            answer: Duration::from_secs(5),
        },
        idle: IDLE,
    }
}

fn never() -> bool {
    false
}

#[test]
fn a_legacy_server_lists_in_the_background_and_serves_a_call() {
    let home = Home::new("legacy");
    home.probe("legacy", "");
    let servers = Servers::read_with(&home.paths, &[], quick());
    assert!(
        servers.face().specs.is_empty(),
        "没缓存的头一次没有它的工具"
    );
    servers.warm();
    until("后台列完了", || !servers.face().specs.is_empty());
    let face = servers.face();
    let names: Vec<&str> = face.specs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["mcp__probe__echo", "mcp__probe__slow", "mcp__probe__die"]
    );
    assert_eq!(
        face.blocks,
        ["<mcp-instructions server=\"probe\">\nUse echo politely.\n</mcp-instructions>"]
    );
    assert_eq!(servers.title("mcp__probe__echo").as_deref(), Some("Echo"));
    let done = servers
        .call("mcp__probe__echo", r#"{"text":"hi"}"#, &never)
        .unwrap();
    assert!(done.ok);
    assert_eq!(done.output, "hi");
    let seen = home.seen();
    assert!(
        seen[0].contains(r#""method":"server/discover""#),
        "先探：{seen:?}"
    );
    assert!(
        seen[1].contains(r#""method":"initialize""#) && seen[1].contains("2025-11-25"),
        "{seen:?}"
    );
    assert!(seen[2].contains("notifications/initialized"), "{seen:?}");
    assert!(
        seen[1..]
            .iter()
            .all(|l| !l.contains("io.modelcontextprotocol/")),
        "旧时代的请求不带版本那一份 _meta（调工具带进度令牌，同旧程序）：{seen:?}"
    );
    // 缓存写好了：下一个会话照它先列上，连的时候照旧时代直接握手，不再探。
    let cache = cache::path(&home.paths.cache, "probe");
    assert!(cache.exists());
    drop(servers);
    let again = Servers::read_with(&home.paths, &[], quick());
    assert_eq!(again.face().specs.len(), 3, "照缓存先列上");
    assert_eq!(again.live(), Vec::<String>::new(), "调到时才起");
    let before = home.seen().len();
    let done = again
        .call("mcp__probe__echo", r#"{"text":"again"}"#, &never)
        .unwrap();
    assert_eq!(done.output, "again");
    assert!(
        home.seen()[before].contains(r#""method":"initialize""#),
        "认得的旧时代直接握手"
    );
    assert!(
        again
            .call("mcp__probe__nope", "{}", &never)
            .unwrap()
            .output
            .contains("no tool named"),
        "这一轮没有的照没有这个工具说"
    );
    assert!(
        again.call("read", "{}", &never).is_none(),
        "不是 MCP 的名字不管"
    );
}

#[test]
fn a_modern_server_answers_the_probe_and_every_request_carries_its_version() {
    let home = Home::new("modern");
    home.probe("modern", "");
    let servers = Servers::read_with(&home.paths, &[], quick());
    let done = servers.call("mcp__probe__echo", "{}", &never).unwrap();
    assert!(
        done.output.contains("no tool named"),
        "还没列过：这一轮没有"
    );
    servers.warm();
    until("列完了", || !servers.face().specs.is_empty());
    assert!(servers.face().blocks[0].contains("Modern rules."));
    let done = servers
        .call("mcp__probe__echo", r#"{"text":"hey"}"#, &never)
        .unwrap();
    assert_eq!(done.output, "hey");
    let seen = home.seen();
    assert!(
        seen.iter().all(|l| !l.contains("\"initialize\"")),
        "新时代不握手：{seen:?}"
    );
    let call = seen.iter().find(|l| l.contains("tools/call")).unwrap();
    assert!(
        call.contains(r#""_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"litemiyu","#),
        "{call}"
    );
}

#[test]
fn a_silent_probe_falls_back_to_the_handshake() {
    let home = Home::new("deaf");
    home.probe("deaf", "");
    let servers = Servers::read_with(&home.paths, &[], quick());
    servers.warm();
    until("等过探的时限、握了手、列完了", || {
        !servers.face().specs.is_empty()
    });
    let cached = std::fs::read_to_string(cache::path(&home.paths.cache, "probe")).unwrap();
    assert!(
        cached.contains(r#""era":{"era":"legacy","version":"2025-06-18"}"#),
        "{cached}"
    );
}

#[test]
fn slow_calls_time_out_stopped_ones_are_cancelled_and_a_dead_server_comes_back() {
    let home = Home::new("calls");
    home.probe("legacy", "timeout_ms = 1000\n");
    let servers = Servers::read_with(&home.paths, &[], quick());
    servers.warm();
    until("列完了", || !servers.face().specs.is_empty());
    let started = Instant::now();
    let slow = servers.call("mcp__probe__slow", "{}", &never).unwrap();
    assert!(!slow.ok);
    assert_eq!(
        slow.output,
        "The tool \"mcp__probe__slow\" did not answer within 1 seconds. It may have been partly done.\n"
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    until("服务收到了取消", || {
        home.seen()
            .iter()
            .any(|l| l.contains("notifications/cancelled"))
    });
    let stop = AtomicBool::new(false);
    let stopped = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            stop.store(true, Ordering::SeqCst);
        });
        servers
            .call("mcp__probe__slow", "{}", &|| stop.load(Ordering::SeqCst))
            .unwrap()
    });
    assert!(
        !stopped.ok && stopped.output.contains("interrupted"),
        "{}",
        stopped.output
    );
    let first = home.pids();
    let died = servers.call("mcp__probe__die", "{}", &never).unwrap();
    assert_eq!(
        died.output,
        "The tool \"mcp__probe__die\" is not available right now.\n"
    );
    let back = servers
        .call("mcp__probe__echo", r#"{"text":"back"}"#, &never)
        .unwrap();
    assert_eq!(back.output, "back", "下一次调用再起");
    assert_eq!(home.pids().len(), first.len() + 1);
}

#[test]
fn an_idle_server_stops_and_a_dropped_one_leaves_no_process() {
    let home = Home::new("idle");
    home.probe("legacy", "");
    let options = Options {
        idle: Duration::from_millis(300),
        ..quick()
    };
    let servers = Servers::read_with(&home.paths, &[], options);
    servers.warm();
    until("连上了", || servers.live() == ["probe"]);
    let first = home.pids()[0].clone();
    until("闲够了停", || {
        servers.live().is_empty() && !alive(&first)
    });
    servers.face();
    let done = servers
        .call("mcp__probe__echo", r#"{"text":"hi"}"#, &never)
        .unwrap();
    assert_eq!(done.output, "hi", "再调又起来");
    let second = home.pids().last().unwrap().clone();
    assert_ne!(first, second);
    drop(servers);
    until("没人要了，进程没了", || !alive(&second));
    let servers = Servers::read_with(&home.paths, &[], quick());
    servers.call("mcp__probe__echo", "{}", &never);
    servers.face();
    let done = servers
        .call("mcp__probe__echo", r#"{"text":"x"}"#, &never)
        .unwrap();
    assert_eq!(done.output, "x");
    let third = home.pids().last().unwrap().clone();
    stop_all();
    until("程序退出前整组杀掉", || !alive(&third));
}

#[test]
fn switched_off_servers_are_neither_listed_nor_started() {
    let home = Home::new("off");
    home.probe("legacy", "\n[features]\nmcp-probe = false\n");
    let servers = Servers::read_with(&home.paths, &[], quick());
    assert!(servers.is_empty(), "读服务时关着的不要");
    // 读服务时开着、中途关掉的：下一个回合起看不到，再打开又能用。
    home.probe("legacy", "");
    let servers = Servers::read_with(&home.paths, &[], quick());
    servers.warm();
    until("列完了", || !servers.face().specs.is_empty());
    let text = std::fs::read_to_string(home.paths.config_file()).unwrap();
    home.config(&format!("{text}\n[features]\nmcp-probe = false\n"));
    assert!(servers.face().specs.is_empty() && servers.face().blocks.is_empty());
    home.config(&text);
    assert_eq!(servers.face().specs.len(), 3);
}

#[test]
fn handed_servers_come_after_the_configured_ones_and_lose_to_the_same_name() {
    let home = Home::new("handed");
    home.probe("legacy", "");
    let (handed, refused) = editor::read(
        br#"[{"name":"probe","command":"true"},{"name":"Extra One","command":"/bin/true","env":[{"name":"T","value":"v"}]}]"#,
    );
    assert!(refused.is_empty());
    let servers = Servers::read_with(&home.paths, &handed, quick());
    assert_eq!(servers.servers.len(), 2);
    assert_eq!(servers.servers[1].name(), "extra-one");
    assert!(
        matches!(&servers.servers[0].config.reach, Reach::Command { command, .. } if command[0] == "/bin/sh")
    );
}

/// 回合开始换上的请求开头、结尾：没有服务的一字不变；有的工具照名字排进去，系统提示不变，说明交给回合开始的事实（SY-1）。
#[test]
fn the_request_carries_the_tools_and_the_instructions() {
    let home = Home::new("conn");
    let model = crate::setup::Model {
        provider: "fake".into(),
        name: "m1".into(),
        base_url: "http://127.0.0.1:9/v1".into(),
        ..crate::setup::Model::default()
    };
    let conn = crate::turn::Conn::new(&home.paths, &model).unwrap();
    let plain = conn.ends_for_tests();
    conn.refresh_mcp();
    assert!(conn.mcp_servers().is_none(), "没配服务的不读第二回");
    assert_eq!(conn.ends_for_tests(), plain, "没有服务的一字不变");
    home.probe("legacy", "");
    let conn = crate::turn::Conn::new(&home.paths, &model).unwrap();
    conn.refresh_mcp();
    let servers = conn.mcp_servers().unwrap();
    until("列完了", || !servers.face().specs.is_empty());
    conn.refresh_mcp();
    let (system, request) = conn.ends_for_tests();
    // CT-3：MCP 服务的工具不进请求的工具说明（请求里照旧只有原生的几件），只经命令用：在允许用的那一份里。
    assert_eq!(request, plain.1);
    let tools = conn.listed_for_tests();
    // SY-1：说明不进系统提示，回合开始作为事实交（`Conn::mcp_blocks`，`prompt/facts.rs`）。
    assert_eq!(system, plain.0);
    assert_eq!(
        conn.mcp_blocks(),
        ["<mcp-instructions server=\"probe\">\nUse echo politely.\n</mcp-instructions>"]
    );
    let order: Vec<String> = json::J::parse(tools.as_bytes())
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.get("function").unwrap().text("name").unwrap().to_owned())
        .collect();
    let at = |name: &str| order.iter().position(|n| n == name).unwrap();
    assert!(
        at("jobs") < at("mcp__probe__die") && at("mcp__probe__slow") < at("send_message"),
        "{order:?}"
    );
    assert!(tools.contains(r#"{"type":"function","function":{"name":"mcp__probe__echo","description":"Says it back.","parameters":{"properties":{"text":{"type":"string"}},"required":["text"],"type":"object"}}}"#));
}

/// 审计「不合理」甲 6：别人正在起这个服务（后台第一次起、或者另一个调用起，起得慢）时，这一次调用等着它，`Esc`（`stop`）要
/// 当场叫得回来。原来等在一把锁上，`stop` 管不到，要等别人起完。
#[test]
fn a_call_waiting_for_someone_else_to_start_the_server_can_be_stopped() {
    let home = Home::new("starting");
    home.probe("legacy", "timeout_ms = 20000\n");
    let servers = Servers::read_with(&home.paths, &[], quick());
    servers.warm();
    until("列完了", || !servers.face().specs.is_empty());
    let died = servers.call("mcp__probe__die", "{}", &never).unwrap();
    assert!(!died.ok);
    until("断了", || servers.live().is_empty());
    // 下一次起得慢：先睡三秒才读请求（起得慢的服务：`npx` 头一次下包这一类）。
    let script = home.root.join("fake-mcp");
    let slow = FAKE.replacen(
        "echo $$ >> \"$pids\"\n",
        "echo $$ >> \"$pids\"\nsleep 3\n",
        1,
    );
    assert_ne!(slow, FAKE);
    std::fs::write(&script, slow).unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let starter =
            scope.spawn(|| servers.call("mcp__probe__echo", r#"{"text":"先起的"}"#, &never));
        until("先起的那一个在起", || home.pids().len() >= 2);
        let started = Instant::now();
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            stop.store(true, Ordering::SeqCst);
        });
        let waited = servers
            .call("mcp__probe__echo", r#"{"text":"等着的😀"}"#, &|| {
                stop.load(Ordering::SeqCst)
            })
            .unwrap();
        let took = started.elapsed();
        assert!(
            !waited.ok && waited.output.contains("interrupted"),
            "{}",
            waited.output
        );
        assert!(
            took < Duration::from_millis(1500),
            "停下当场回来，用了 {took:?}"
        );
        let first = starter.join().unwrap().unwrap();
        assert_eq!(first.output, "先起的", "先起的那一个照常起完、答了");
    });
}
