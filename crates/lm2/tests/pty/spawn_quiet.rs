//! CT-9j（2026-12-15）：模型在后台跑 `"$LITEMIYU_BIN" tool agent …`，命令派出去就结束（CT-9f2），以前它结束本身就叫醒会话
//! 开一轮，这一轮除了「命令结束了」没有新东西，白花一次请求。现在全部输出只是派出子代理那一句的后台命令结束不叫醒，子代理的报告
//! 到了照常叫醒，那一次请求同时带上命令结束和报告两份回报。数据在临时目录，供应商是本机的假服务器。
//!
//! 子代理的回答等测试放一个文件再答；测试等到主会话日志里记下命令结束，再多等一秒（以前的程序这时已经被它叫醒、发出了一次请求）
//! 才放：两份回报落在同一次请求里不靠碰运气。

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::agents_effort::cwd;
use crate::cli::Home;
use crate::replies::{says, spawns};
use crate::support::{Stream, served_by_streams};

/// 普通子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";
/// 子代理等的那个文件（在工作目录里）。
const GATE: &str = "go-spawn-quiet";

/// 主会话每次请求答的那一句，照先后。
static MAINS: Mutex<Vec<&str>> = Mutex::new(Vec::new());

fn fake(body: &str) -> Vec<Stream> {
    if body.contains(CHILD) {
        let mut streams = Vec::new();
        if let Some(work) = cwd(body) {
            streams.push(Stream::Until(work.join(GATE)));
        }
        streams.push(Stream::Send(says(&["子代理做完了 ✅"])));
        return streams;
    }
    let json: Value = serde_json::from_str(body).unwrap_or_default();
    let last = json["messages"]
        .as_array()
        .and_then(|m| m.last())
        .map_or("", |m| m["role"].as_str().unwrap_or_default());
    let answer = if body.contains("<subagent-report") {
        "看到回报了。"
    } else if last == "tool" {
        "派出去了。"
    } else if body.contains("<command-ended") {
        "命令结束了。"
    } else {
        ""
    };
    if answer.is_empty() {
        MAINS.lock().expect("锁得上").push("派");
        return vec![Stream::Send(spawns(
            r#"{"description":"Look","prompt":"看一眼 🐢"}"#,
        ))];
    }
    MAINS.lock().expect("锁得上").push(answer);
    vec![Stream::Send(says(&[answer]))]
}

/// 数据目录里会话日志连起来的字。
fn logs(home: &Home) -> String {
    let root = home.data.join("data/sessions");
    let mut all = String::new();
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        if let Ok(text) = std::fs::read_to_string(entry.path().join("log.jsonl")) {
            all.push_str(&text);
        }
    }
    all
}

#[test]
fn a_background_command_that_only_spawns_a_subagent_does_not_wake_the_session() {
    let home = Home::new(None);
    home.write_config(&crate::cli::config(&served_by_streams(fake)));
    let child = home
        .command(&["ask", "派一个子代理"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("起得来");
    let deadline = Instant::now() + Duration::from_secs(60);
    while !logs(&home).contains(r#""report":"exited""#) {
        assert!(
            Instant::now() < deadline,
            "等到命令结束记进日志：{}",
            logs(&home)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_secs(1));
    std::fs::write(home.work.join(GATE), "").expect("放得下");
    let out = crate::cli::wait(child);
    assert_eq!(out.code, Some(0), "{out:?}");
    let mains = MAINS.lock().expect("锁得上").clone();
    assert_eq!(
        mains,
        ["派", "派出去了。", "看到回报了。"],
        "命令结束不另叫醒一轮：{out:?}"
    );
    let log = logs(&home);
    assert!(
        log.contains(r#""report":"exited""#) && log.contains(r#""quiet":true"#),
        "命令结束照常记、记成不叫醒：{log}"
    );
}
