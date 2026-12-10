//! 回答进行中换了模型、思考程度以后插的话（2026-11-28 帮手四十九，新写的；期望的字照发行版 2026.11.3 发出去的写，同样的按键拿
//! 它跑过）：
//!
//! - 这一轮说完了才听到的那一句：交给换过的模型，前面带模型那一行（发行版换了的到回合开始的挂接点才交上，那一句由下一轮开）。
//! - 这一轮里还有下一次请求、在那一次里就听到的：照换之前的模型发、不带那一行（发行版一轮中间不换）。
//! - 换了模型以后由后台命令的回报叫醒的一轮：回报前面带模型那一行。
//! - 带过以后再说的一句不再带。
//!
//! 不靠真的时间（2026-11-30 帮手九十四；另一台测试机忙的时候原来的写法会红）：停着的回答等测试换好、插的话落了盘才放行
//! （[`Hold`]，原来停 4 秒），后台命令等测试换好模型、放下一个文件才结束（原来 `sleep 5`）；墙上的钟跨过十分钟一档时那一句前面
//! 另带的环境那一行认出来再比（[`without_new_env`]）。

use std::sync::{Arc, Barrier};

use lm2_testkit::{Piece, Reply};

use crate::replies::{calls, says, says_then_calls};
use crate::support::{Session, served_replies};

/// 两个模型，`m1` 有三档思考程度。
fn config(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\n\n\
         [providers.fake.models.\"m2\"]\nwindow = 64000\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\nkeys = \"arrows\"\n"
    )
}

/// 停着的一份回答的闸：测试这一头 [`Hold::release`] 了，假服务器才接着写后面那一截。
pub(crate) struct Hold(Arc<Barrier>);

impl Hold {
    pub(crate) fn new() -> Hold {
        Hold(Arc::new(Barrier::new(2)))
    }

    /// 停在这里的那一截：放行以前不往下写。
    pub(crate) fn piece(&self) -> Piece {
        Piece::Gate(Arc::clone(&self.0))
    }

    /// 等插的话 `said` 落进会话日志（引擎收下了它，这一轮里下一次请求带得上），再放行。
    pub(crate) fn release_after(&self, session: &Session, said: &str) {
        session.wait_until("插的话落了盘", |s| {
            logs(s).iter().any(|log| log.contains(said))
        });
        self.0.wait();
    }
}

/// 数据目录里每个会话的日志。
fn logs(session: &Session) -> Vec<String> {
    let dir = crate::support::paths::Paths::under(session.data()).sessions();
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|e| std::fs::read_to_string(e.ok()?.path().join("log.jsonl")).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// 一份回答停在 `marker` 那一段以前，等 [`Hold::release_after`]：停着的时候换模型、插话。
fn held(all: &str, marker: &str) -> (Reply, Hold) {
    let at = all.find(marker).expect("有那一段");
    let at = all[..at].rfind("data:").expect("是一段");
    let hold = Hold::new();
    let reply = Reply::stream(vec![
        Piece::Bytes(all.as_bytes()[..at].to_vec()),
        hold.piece(),
        Piece::Bytes(all.as_bytes()[at..].to_vec()),
    ]);
    (reply, hold)
}

/// 后台命令：等工作目录里出现 `go` 才结束（测试换好模型以后放下它，[`go`]）。
pub(crate) const WAITS_FOR_GO: &str = "until [ -e go ]; do sleep 0.05; done; echo bg";

/// 放下 `go`：等着它的后台命令结束。
pub(crate) fn go(session: &Session) {
    std::fs::write(session.work().join("go"), "走 🚦\n").expect("写得进");
}

/// 环境那一行的时间（`<env time="…"`）：不是这样打头的是 `None`。
fn env_time(text: &str) -> Option<&str> {
    text.strip_prefix("<env time=\"")?.split('"').next()
}

/// 墙上的钟跨过十分钟一档（`lm2-core` `prompt.rs` 的 `env_told`）以后的头一句前面另带环境那一行（2026-11-28 门禁里在 20:00 整
/// 红过两条）：照头一次请求那一句的时间认，真的换了档的那一行去掉再比；同一档里又带了的照样留着，断言照旧红。头一句没带环境那一行
/// 的什么都不去。
pub(crate) fn without_new_env(talks: &mut [(String, String, String)]) {
    let Some(mut at) = talks
        .first()
        .and_then(|t| env_time(&t.2))
        .map(str::to_owned)
    else {
        return;
    };
    for talk in talks.iter_mut().skip(1) {
        let Some(time) = env_time(&talk.2).map(str::to_owned) else {
            continue;
        };
        if time == at {
            continue;
        }
        at = time;
        if let Some(end) = talk.2.find("/>") {
            let end = end + 2 + usize::from(talk.2[end + 2..].starts_with('\n'));
            talk.2.drain(..end);
        }
    }
}

fn plain(text: &str) -> Reply {
    Reply::stream(vec![Piece::Bytes(says(&[text]).into_bytes())])
}

/// 对话的几次请求（带 `tools` 的，起标题的不算）：模型、思考程度、最后一条消息的字（跨档另带的环境那一行去掉，
/// [`without_new_env`]）。
fn talks(bodies: Vec<Vec<u8>>) -> Vec<(String, String, String)> {
    let mut talks: Vec<(String, String, String)> = bodies
        .iter()
        .filter_map(|b| serde_json::from_slice::<serde_json::Value>(b).ok())
        .filter(|j| j.get("tools").is_some())
        .map(|j| {
            let last = j["messages"]
                .as_array()
                .and_then(|m| m.last())
                .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
                .unwrap_or_default();
            (
                j["model"].as_str().unwrap_or_default().to_owned(),
                j["reasoning_effort"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                last,
            )
        })
        .collect();
    without_new_env(&mut talks);
    talks
}

pub(crate) fn pick_model(session: &Session) {
    session.type_text("/model");
    session.press_enter();
    session.wait_until("列出两个模型", |s| s.screen().contains("m2"));
    session.type_text("m2");
    session.wait_until("筛成一个", |s| s.screen().contains("1 个"));
    session.press_enter();
    session.wait_until("窗关了", |s| !s.screen().contains("─ 模型"));
}

pub(crate) fn pick_high(session: &Session) {
    session.type_text("/effort");
    session.press_enter();
    session.wait_for("high", "列出几档");
    for _ in 0..3 {
        session.press(b"\x1b[B");
    }
    session.press_enter();
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
}

/// 头一句的回答停在说完以前，这时照 `switch` 换了、插一句；这一轮说完了才听到它。
fn said_while_answering(switch: fn(&Session)) -> Vec<(String, String, String)> {
    let (first, hold) = held(&says(&["第一句的回答"]), "finish_reason\":\"stop");
    let server = served_replies(vec![first, plain("第二句的回答"), plain("第三句的回答")]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句话");
    session.press_enter();
    session.wait_for("第一句的回答", "第一轮在答");
    switch(&session);
    session.type_text("插的话");
    session.press_enter();
    hold.release_after(&session, "插的话");
    session.wait_done("第二句的回答", "插的话那一轮答完");
    session.type_text("第三句话");
    session.press_enter();
    session.wait_done("第三句的回答", "第三句答完");
    talks(server.received())
}

#[test]
fn words_said_after_a_model_switch_while_answering_go_to_the_new_model_with_its_line() {
    let talks = said_while_answering(pick_model);
    assert_eq!(talks.len(), 3, "{talks:?}");
    assert_eq!(talks[0].0, "m1");
    assert_eq!(
        (talks[1].0.as_str(), talks[1].2.as_str()),
        (
            "m2",
            "<model provider=\"fake\" name=\"m2\" effort=\"default\"/>\n插的话"
        )
    );
    assert_eq!(
        (talks[2].0.as_str(), talks[2].2.as_str()),
        ("m2", "第三句话"),
        "带过以后不再带"
    );
}

#[test]
fn words_said_after_an_effort_switch_while_answering_carry_the_new_level() {
    let talks = said_while_answering(pick_high);
    assert_eq!(talks.len(), 3, "{talks:?}");
    assert_eq!(
        talks[1],
        (
            "m1".to_owned(),
            "high".to_owned(),
            "<model provider=\"fake\" name=\"m1\" effort=\"high\"/>\n插的话".to_owned()
        )
    );
    assert_eq!(talks[2].2, "第三句话", "带过以后不再带");
}

#[test]
fn words_heard_later_in_the_same_turn_still_go_to_the_old_model() {
    let first = says_then_calls(
        "先说一半",
        "shell",
        r#"{"command":"echo x","description":"Echo"}"#,
    );
    let (first, hold) = held(&first, "tool_calls");
    let server = served_replies(vec![first, plain("第二次的回答"), plain("第三句的回答")]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句话");
    session.press_enter();
    session.wait_for("先说一半", "第一轮在答");
    pick_model(&session);
    session.type_text("插的话");
    session.press_enter();
    hold.release_after(&session, "插的话");
    session.wait_done("第二次的回答", "这一轮答完");
    session.type_text("第三句话");
    session.press_enter();
    session.wait_done("第三句的回答", "第三句答完");
    let talks = talks(server.received());
    assert_eq!(talks.len(), 3, "{talks:?}");
    assert_eq!(
        (talks[1].0.as_str(), talks[1].2.as_str()),
        ("m1", "插的话"),
        "一轮中间照旧的模型"
    );
    assert_eq!(
        (talks[2].0.as_str(), talks[2].2.as_str()),
        (
            "m2",
            "<model provider=\"fake\" name=\"m2\" effort=\"default\"/>\n第三句话"
        )
    );
}

#[test]
fn a_report_that_wakes_a_turn_after_a_model_switch_carries_the_model_line() {
    let server = served_replies(vec![
        Reply::stream(vec![Piece::Bytes(
            calls(
                "shell",
                &serde_json::json!({"command": WAITS_FOR_GO, "run_in_background": true, "description": "Bg"})
                    .to_string(),
            )
            .into_bytes(),
        )]),
        plain("放到后台了"),
        plain("看到回报了"),
    ]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句话");
    session.press_enter();
    session.wait_done("放到后台了", "第一轮答完");
    pick_model(&session);
    go(&session);
    session.wait_done("看到回报了", "回报叫醒的一轮");
    let talks = talks(server.received());
    assert_eq!(talks.len(), 3, "{talks:?}");
    assert_eq!(talks[2].0, "m2");
    assert!(
        talks[2]
            .2
            .starts_with("<model provider=\"fake\" name=\"m2\" effort=\"default\"/>\n<command-ended job=\"j1\" title=\"Bg\" reason=\"exited\">\n"),
        "{}",
        talks[2].2
    );
}
