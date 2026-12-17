//! 经命令调删掉的工具（CT-3b）：模型在 shell 里执行 `"$LITEMIYU_BIN" tool read`、`write`、`edit`、`ask_user`（连 `read --help`），
//! 每一条都在标准错误上回原生调用时的那一句改用什么，退出码 2；什么都不跑，文件一个字节都不变（中文、CRLF、表情结尾的），日志里
//! 不记内层调用。

use crate::replies::{calls, says};
use crate::support::{DONE, Session, served};

/// 工作目录里的文件：CRLF、中文、表情结尾。
const NOTE: &str = "第一行\r\n第二行😀";

const COMMAND: &str = concat!(
    "\"$LITEMIYU_BIN\" tool read --file_path 笔记.txt; echo \"read=$?\"\n",
    "\"$LITEMIYU_BIN\" tool write --file_path 笔记.txt --content 盖掉; echo \"write=$?\"\n",
    "\"$LITEMIYU_BIN\" tool edit --file_path 笔记.txt --old_string 第一行 --new_string 改了; echo \"edit=$?\"\n",
    "\"$LITEMIYU_BIN\" tool ask_user --questions '[]'; echo \"ask_user=$?\"\n",
    "\"$LITEMIYU_BIN\" tool read --help; echo \"help=$?\"",
);

/// 原生调用回的那几句（`resources/core/tool-results/*-moved.txt`），和命令打印的退出码。
const MOVED: [(&str, &str); 5] = [
    ("The read tool is not available.\n", "read=2"),
    ("The write tool is not available.\n", "write=2"),
    ("The edit tool is not available.\n", "edit=2"),
    ("The ask_user tool is not available.\n", "ask_user=2"),
    ("The read tool is not available.\n", "help=2"),
];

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
fn removed_tools_called_from_the_shell_say_what_to_use_instead_and_exit_2() {
    let shell = calls(
        "shell",
        &serde_json::json!({"command": COMMAND, "description": "Old tools"}).to_string(),
    );
    let server = served(vec![shell, says(&["知道了。"])]);
    let session = Session::start(&server.base_url, &[("笔记.txt", NOTE)]);
    session.wait_for("❯", "输入框");
    session.type_text("调旧工具");
    session.press_enter();
    session.wait_for("知道了。", "回答");
    session.wait_for(DONE, "这一轮结束");
    let result = last_result(&server.received()[1]);
    for (text, code) in MOVED {
        assert!(result.contains(text), "少了「{text}」：{result}");
        assert!(result.contains(code), "少了 {code}：{result}");
    }
    assert_eq!(
        result.matches(MOVED[0].0).count(),
        2,
        "read 和 read --help 各一句：{result}"
    );
    assert!(!result.contains("第二行"), "没有读文件：{result}");
    assert_eq!(
        std::fs::read(session.work().join("笔记.txt")).expect("在"),
        NOTE.as_bytes(),
        "文件一个字节都不变"
    );
    let sessions = session.data().join("data/sessions");
    let inner = std::fs::read_dir(&sessions)
        .expect("有会话")
        .filter_map(|e| std::fs::read_to_string(e.ok()?.path().join("log.jsonl")).ok())
        .any(|log| log.contains("\"k\":\"inner\""));
    assert!(!inner, "什么都没跑，不记内层调用");
}
