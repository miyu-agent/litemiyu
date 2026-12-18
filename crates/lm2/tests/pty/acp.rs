//! `litemiyu acp`（施工线 ACP，AC-1）：标准输入、输出上一行一条 JSON-RPC。测试当编辑器：握手、
//! 新建会话、说一句、收流式的更新、取消。不进伪终端。

use lm2_core::mpsc;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

// 旧文件 1070 行，超过门禁的 500 行：后两截原样挪进子模块。
mod inner;
mod later;
mod load;
// 比旧程序多补的（规范 v1）：新写的，不是搬来的。
mod spec;
// 比旧程序多补的第二批：思考程度做成配置项、`session/delete`（新写的）。
mod effort;
mod more;
// 后台命令的回报叫醒她开一轮（帮手四十三，照发行版）。
mod woke;
// 闲着的会话歇下、要用时叫起来（LM-24，帮手八十九）。
mod rest;
// 预设里没有的工具不跑（帮手四十五）。
mod offered;
mod retired;
// 电脑上有 Miyu 的配置也不导入（MV-2）。
mod no_import;
mod unset;
mod usable;
// 看不了图的模型交给看图的模型转述（帮手四十五）。
mod vision;
// 本家目录没收、别家收了的模型照别家的资料看图（CM-1）。
mod borrowed;
// 载入旧会话时重放你发过的图（2026-12-03 帮手二十八）。
mod pictures;
// 没开着时别的会话发来的话，载入以后下一句以前收进来（帮手九十二，M-21）。
mod held;
// 歇下的子代理不留着线程栈（TS-2）。
mod stacks;
// 说话、调工具不解构建时压起来的文字（ZT-1）。
mod packed;
// 编辑器交来的图过上限（PX-1，大图不再缩）。
mod limit;
// 分段重放、取更早的一段、列你说的话（PG-1）。
mod pages;
// 日志里的图的 blob 没有了时照常接着说（FL-7）。
mod lost;
// 主会话的定时醒来（CT-14）。
mod wakeup;
mod wakeup_end;
// 「工具使用教学」那一块 ACP 的会话也照预设带（EG-1）。
mod guide;
// `usage_update` 的金额和底栏、`session_usage` 同一个数（SU-3）。
mod cost;
// 桌面的程序不认设置扩展方法（`_litemiyu/…` 只在 Android 上编，2026-12-03 帮手十一）。
mod ext;
// 报得出列表的那一家列它报的和标了 `added` 的手动加的（MM-1），没标的不列（帮手四十四，2026-12-05 帮手七十八照主线改）。
mod custom_models;
// 电脑上的重放钉死：Android 上重放的回报、压缩、清空另照现场发，电脑上一个字节都不变（2026-12-04 帮手五十四）。
mod replay_same;

/// 等一行最多多久。
const WAIT: Duration = Duration::from_secs(30);

/// 当编辑器的那一头。
struct Editor {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: mpsc::Receiver<String>,
    next: u64,
    /// 读到了、还没被取走的通知和请求。
    seen: Vec<Value>,
}

impl Editor {
    fn start(home: &Home) -> Editor {
        Editor::spawn(home.command(&["acp"]))
    }

    /// 照 `command`（[`Home::command`] 起的 `acp`，调用方可以再加环境变量）起程序。
    fn spawn(mut command: std::process::Command) -> Editor {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("起得来");
        let stdout = child.stdout.take().expect("有标准输出");
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        Editor {
            stdin: child.stdin.take(),
            child,
            lines,
            next: 0,
            seen: Vec::new(),
        }
    }

    fn write(&mut self, value: &Value) {
        let pipe = self.stdin.as_mut().expect("标准输入还开着");
        writeln!(pipe, "{value}").expect("写得进");
        pipe.flush().expect("冲得掉");
    }

    /// 发一个请求，交回它的编号。
    fn request(&mut self, method: &str, params: Value) -> u64 {
        self.next += 1;
        let id = self.next;
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    /// 读下一行（每一行都得是合法的 JSON-RPC）。
    fn read(&mut self) -> Value {
        let line = self
            .lines
            .recv_timeout(WAIT)
            .expect("等到了一行（没等到的是超时或者程序退了）");
        let value: Value =
            serde_json::from_str(&line).unwrap_or_else(|_| panic!("不是 JSON：{line}"));
        assert_eq!(value["jsonrpc"], "2.0", "{line}");
        value
    }

    /// 读到编号是 `id` 的回答为止；路上的通知、请求攒进 `seen`。
    fn answer(&mut self, id: u64) -> Value {
        loop {
            let value = self.read();
            if value.get("method").is_none() && value["id"] == id {
                return value;
            }
            self.seen.push(value);
        }
    }

    /// 握手、新建会话，交回会话编号。
    fn session(&mut self, home: &Home) -> String {
        let id = self.request("initialize", json!({"protocolVersion": 1}));
        let hello = self.answer(id);
        assert_eq!(hello["result"]["protocolVersion"], 1, "{hello}");
        let id = self.request(
            "session/new",
            json!({"cwd": home.work.display().to_string(), "mcpServers": []}),
        );
        let made = self.answer(id);
        made["result"]["sessionId"]
            .as_str()
            .unwrap_or_else(|| panic!("有会话编号：{made}"))
            .to_string()
    }

    /// 攒下的 `session/update` 里的那一截（`params.update`），取走。
    fn updates(&mut self) -> Vec<Value> {
        let (updates, rest): (Vec<Value>, Vec<Value>) = std::mem::take(&mut self.seen)
            .into_iter()
            .partition(|value| value["method"] == "session/update");
        self.seen = rest;
        // 会话开好时报的那一条斜杠命令的清单不算在里面（它有自己的一条测试）。
        updates
            .into_iter()
            .map(|value| value["params"]["update"].clone())
            .filter(|update| update["sessionUpdate"] != "available_commands_update")
            .collect()
    }

    /// 攒下的通知、请求连成的字（不取走，CT-5 的测试照它等）。
    fn updates_so_far(&self) -> String {
        serde_json::to_string(&self.seen).unwrap_or_default()
    }

    /// 攒下读到的一条。
    fn keep(&mut self, value: Value) {
        self.seen.push(value);
    }

    /// 关掉标准输入，等它退出，交回退出码。
    fn close(mut self) -> Option<i32> {
        drop(self.stdin.take());
        let (tx, rx) = mpsc::channel();
        let mut child = self.child;
        std::thread::spawn(move || drop(tx.send(child.wait())));
        rx.recv_timeout(WAIT)
            .expect("标准输入关了它就退出")
            .ok()
            .and_then(|status| status.code())
    }
}

fn prompt(session: &str, text: &str) -> Value {
    json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]})
}

/// 一类更新的名字，照先后。
fn kinds(updates: &[Value]) -> Vec<&str> {
    updates
        .iter()
        .map(|update| update["sessionUpdate"].as_str().unwrap_or("?"))
        .collect()
}

#[test]
fn initialize_answers_version_1_whatever_the_editor_offers() {
    let home = Home::new(None);
    let mut editor = Editor::start(&home);
    let id = editor.request(
        "initialize",
        json!({"protocolVersion": 2, "clientCapabilities": {}}),
    );
    let hello = editor.answer(id);
    assert_eq!(hello["result"]["protocolVersion"], 1, "{hello}");
    assert_eq!(hello["result"]["agentInfo"]["name"], "litemiyu");
    assert_eq!(
        hello["result"]["agentInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(hello["result"]["agentCapabilities"]["loadSession"], true);
    assert_eq!(hello["result"]["authMethods"], json!([]));
    // 不认识的方法照 JSON-RPC 回「没有这个方法」，不退出。
    let id = editor.request("no/such_method", json!({}));
    let bad = editor.answer(id);
    assert_eq!(bad["error"]["code"], -32601, "{bad}");
    // 不是 JSON 的一行回「读不懂」，编号是 null。
    editor.write(&json!("not an object"));
    let bad = editor.read();
    assert_eq!(bad["error"]["code"], -32600, "{bad}");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn a_prompt_streams_the_tool_call_and_the_answer_then_ends_the_turn() {
    let server = serve(vec![
        stream(calls("view", r#"{"path":"notes.txt"}"#)),
        stream(says(&["笔记里", "写着 hello。"])),
        stream(says(&["标题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join("notes.txt"), "hello\n").expect("写得进");
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    assert_eq!(
        home.sessions(),
        std::slice::from_ref(&session),
        "编辑器拿到的编号就是会话自己的编号"
    );
    let id = editor.request("session/prompt", prompt(&session, "看看 notes.txt"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let updates = editor.updates();
    assert_eq!(
        kinds(&updates),
        [
            "tool_call",
            "tool_call_update",
            "agent_message_chunk",
            "agent_message_chunk"
        ],
        "{updates:?}"
    );
    assert_eq!(updates[0]["name"], "view");
    assert_eq!(updates[0]["kind"], "read");
    assert_eq!(updates[0]["title"], "查看 notes.txt");
    assert_eq!(updates[0]["status"], "in_progress");
    assert_eq!(updates[1]["toolCallId"], updates[0]["toolCallId"]);
    assert_eq!(updates[1]["status"], "completed");
    assert_eq!(
        updates[2]["content"],
        json!({"type": "text", "text": "笔记里"})
    );
    assert_eq!(updates[3]["content"]["text"], "写着 hello。");
    assert!(server.talks()[0].contains("看看 notes.txt"));
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn a_new_session_without_any_provider_is_an_error_that_says_what_to_do() {
    let home = Home::new(None);
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let id = editor.request(
        "session/new",
        json!({"cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let bad = editor.answer(id);
    let message = bad["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("litemiyu"), "说了怎么配：{bad}");
    assert!(home.sessions().is_empty(), "没有开出会话");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn sessions_in_different_directories_each_work_in_their_own() {
    // 两个会话各读各目录里的 `notes.txt`（相对路径），第二个再跑一次 `pwd`。程序自己是在 `work` 里起的。
    let pwd = json!({"command": "pwd", "description": "Test"}).to_string();
    let server = serve(vec![
        stream(calls("view", r#"{"path":"notes.txt"}"#)),
        stream(says(&["甲"])),
        stream(calls("view", r#"{"path":"notes.txt"}"#)),
        stream(says(&["乙"])),
        stream(calls("shell", &pwd)),
        stream(says(&["丙"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join("notes.txt"), "from work\n").expect("写得进");
    std::fs::write(home.home.join("notes.txt"), "from home\n").expect("写得进");
    let mut editor = Editor::start(&home);
    let first = editor.session(&home);
    let id = editor.request(
        "session/new",
        json!({"cwd": home.home.display().to_string(), "mcpServers": []}),
    );
    let made = editor.answer(id);
    let second = made["result"]["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("另一个目录的也开得出：{made}"))
        .to_string();
    assert_ne!(first, second);
    for (session, text) in [(&first, "读"), (&second, "读"), (&second, "在哪")] {
        let id = editor.request("session/prompt", prompt(session, text));
        let done = editor.answer(id);
        assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    }
    let talks = server.talks();
    assert!(
        talks[1].contains("from work"),
        "第一个读的是 work 里的：{}",
        talks[1]
    );
    assert!(
        talks[3].contains("from home"),
        "第二个读的是 home 里的：{}",
        talks[3]
    );
    let there = home.home.canonicalize().expect("在").display().to_string();
    assert!(
        talks[5].contains(&there),
        "第二个的命令在 home 里跑：{}",
        talks[5]
    );
    // 会话列表里各记各的工作目录。
    let id = editor.request("session/list", json!({"cwd": there}));
    let listed = editor.answer(id);
    let sessions = listed["result"]["sessions"].as_array().expect("有列表");
    assert_eq!(sessions.len(), 1, "{listed}");
    assert_eq!(sessions[0]["sessionId"], second.as_str());
    // 工作目录得是绝对路径。
    let id = editor.request("session/new", json!({"cwd": "relative", "mcpServers": []}));
    let bad = editor.answer(id);
    assert_eq!(bad["error"]["code"], -32602, "{bad}");
    // 没有的会话照「找不到」回。
    let id = editor.request("session/prompt", prompt("no-such-session", "在吗"));
    let bad = editor.answer(id);
    assert_eq!(bad["error"]["code"], -32002, "{bad}");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn a_session_shows_up_in_the_list_with_its_directory_and_first_words() {
    let server = serve(vec![stream(says(&["你好。"]))]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let hello = editor.answer(id);
    let capabilities = &hello["result"]["agentCapabilities"];
    assert_eq!(capabilities["sessionCapabilities"]["list"], json!({}));
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "你好，在吗\n第二行"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let work = home.work.canonicalize().expect("在").display().to_string();
    let id = editor.request("session/list", json!({}));
    let listed = editor.answer(id);
    let sessions = listed["result"]["sessions"].as_array().expect("有列表");
    assert_eq!(sessions.len(), 1, "{listed}");
    assert_eq!(sessions[0]["sessionId"], session.as_str());
    assert_eq!(sessions[0]["cwd"], work.as_str());
    assert_eq!(
        sessions[0]["title"], "你好，在吗",
        "没起标题的写第一句话的第一行（LiteMiyu 不自动起标题）"
    );
    let updated = sessions[0]["updatedAt"].as_str().expect("有时刻");
    assert!(updated.contains('T') && updated.ends_with('Z'), "{updated}");
    assert!(listed["result"].get("nextCursor").is_none(), "一页就完");
    // 照工作目录筛：这个目录的有，别的目录的没有。
    let id = editor.request("session/list", json!({"cwd": work}));
    let same = editor.answer(id);
    assert_eq!(same["result"]["sessions"].as_array().map(Vec::len), Some(1));
    let other = home.home.display().to_string();
    let id = editor.request("session/list", json!({"cwd": other}));
    let none = editor.answer(id);
    assert_eq!(none["result"]["sessions"], json!([]), "{none}");
    // 从来不发翻页的记号，带来的都是错的。
    let id = editor.request("session/list", json!({"cursor": "abc"}));
    let bad = editor.answer(id);
    assert_eq!(bad["error"]["code"], -32602, "{bad}");
    assert_eq!(editor.close(), Some(0));
}
