//! `litemiyu tool apply_patch`（CT-2）：模型在 shell 里用 heredoc 交一个补丁，一次改两个文件（一个 CRLF、中文和表情结尾，一个
//! 改名）；文件照补丁改好，shell 的结果里是补丁的那几行，日志里记了一条 `inner`（名字是 `apply_patch`，带改好的文件）。对不上的
//! 补丁一个文件都不写，报错交回 shell 的结果。

use crate::replies::{calls, says};
use crate::support::{DONE, Session, served};

const GOOD: &str = concat!(
    "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Update File: a.txt\n",
    "@@ 第一行\n",
    "-第二行\n",
    "+第二行改了😀\n",
    " 结尾🙂\n",
    "*** Update File: b.txt\n",
    "*** Move to: c/b2.txt\n",
    "@@\n",
    "-old\n",
    "+new\n",
    "*** End Patch\n",
    "EOF",
);

const BAD: &str = concat!(
    "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Add File: d.txt\n",
    "+d\n",
    "*** Update File: a.txt\n",
    "-没有这一行\n",
    "+x\n",
    "*** End Patch\n",
    "EOF\n",
    "echo \"exit=$?\"",
);

fn shell(command: &str) -> String {
    calls(
        "shell",
        &serde_json::json!({"command": command, "description": "Patch"}).to_string(),
    )
}

/// 最后一次请求里最后一条工具结果的内容。
fn last_result(body: &[u8]) -> String {
    let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let messages = v["messages"].as_array().cloned().unwrap_or_default();
    messages
        .iter()
        .rev()
        .find(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .unwrap_or_default()
}

#[test]
fn a_patch_from_the_shell_changes_two_files_and_logs_an_inner_call() {
    let server = served(vec![shell(GOOD), shell(BAD), says(&["改好了。"])]);
    let session = Session::start(
        &server.base_url,
        &[("a.txt", "第一行\r\n第二行\r\n结尾🙂"), ("b.txt", "old\n")],
    );
    session.wait_for("❯", "输入框");
    session.type_text("改两个文件");
    session.press_enter();
    session.wait_for("改好了。", "回答");
    session.wait_for(DONE, "这一轮结束");
    let work = session.work();
    assert_eq!(
        std::fs::read(work.join("a.txt")).expect("在"),
        "第一行\r\n第二行改了😀\r\n结尾🙂".as_bytes()
    );
    assert!(!work.join("b.txt").exists(), "改了名");
    assert_eq!(std::fs::read(work.join("c/b2.txt")).expect("在"), b"new\n");
    assert!(!work.join("d.txt").exists(), "对不上的补丁一个都不写");
    let received = server.received();
    let good = last_result(&received[1]);
    assert!(
        good.contains(
            "Updated \\\"a.txt\\\": 1 hunk.\nMoved \\\"b.txt\\\" to \\\"c/b2.txt\\\": 1 hunk."
        ) || good.contains("Updated \"a.txt\": 1 hunk.\nMoved \"b.txt\" to \"c/b2.txt\": 1 hunk."),
        "{good}"
    );
    let bad = last_result(&received[2]);
    assert!(
        bad.contains("hunk 1: its context and removed lines were not found"),
        "{bad}"
    );
    assert!(bad.contains("No file was changed."), "{bad}");
    assert!(bad.contains("exit=1"), "{bad}");
    // 日志里两条 `inner`，名字是 `apply_patch`；成了的那一条带改好的两个文件。
    let sessions = session.data().join("data/sessions");
    let log = std::fs::read_dir(&sessions)
        .expect("有会话")
        .filter_map(|e| std::fs::read_to_string(e.ok()?.path().join("log.jsonl")).ok())
        .find(|log| log.contains("\"k\":\"inner\""))
        .expect("日志里有内层调用");
    let inner: Vec<serde_json::Value> = log
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["k"] == "inner")
        .collect();
    assert_eq!(inner.len(), 2, "{log}");
    assert!(inner.iter().all(|v| v["name"] == "apply_patch"), "{log}");
    assert_eq!(inner[0]["ok"], true, "{log}");
    assert_eq!(inner[1]["ok"], false, "{log}");
    let files = inner[0]["files"].to_string();
    assert!(
        files.contains("a.txt") && files.contains("b2.txt"),
        "{files}"
    );
}
