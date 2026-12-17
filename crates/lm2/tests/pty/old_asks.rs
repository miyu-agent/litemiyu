//! CT-3b 删了 `read`、`write`、`edit`、`ask_user` 以后打开以前的会话（`old_files.rs` 的 [`ASKS`]：改前的程序真跑出来的一轮，
//! 四件各调一次，提问照「没答」交了）：全屏界面照原样显示那几步和「你回答了 1 个问题」那一块（只看、不弹抽屉），接着说一句照常
//! 发出去，请求里旧的调用、结果照原样带着，交给模型的工具只有三件原生的；模型又调那四件的，不跑，每件回一句改用什么。

use crate::cli::{Home, serve, stream};
use crate::old_files::ASKS;
use crate::replies::{calls, says};
use crate::support::{Options, Session};

/// 删掉的四件回给模型的那一句（`resources/core/tool-results/*-moved.txt`）。
const MOVED: [(&str, &str); 4] = [
    ("read", "The read tool is not available.\n"),
    ("write", "The write tool is not available.\n"),
    ("edit", "The edit tool is not available.\n"),
    ("ask_user", "The ask_user tool is not available.\n"),
];

/// 请求里交给模型的工具名，照先后。
fn offered(body: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(body).expect("请求是 JSON");
    v["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
        .collect()
}

/// 请求里最后一条工具的结果。
fn last_result(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).expect("请求是 JSON");
    v["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rfind(|m| m["role"] == "tool")
        .and_then(|m| m["content"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[test]
fn an_old_session_with_the_removed_tools_opens_shows_them_and_goes_on() {
    let mut replies: Vec<_> = MOVED
        .iter()
        .map(|(name, _)| {
            let args = match *name {
                "ask_user" => r#"{"questions":[{"question":"还要改吗？😀"}]}"#,
                _ => r#"{"file_path":"笔记.txt","old_string":"结尾😀","new_string":"x","content":"x"}"#,
            };
            stream(calls(name, args))
        })
        .collect();
    replies.push(stream(says(&["改用新办法了。"])));
    let server = serve(replies);
    let home = Home::new(Some(&server.base_url));
    // 每一步一行地画（不收起），好看清那几步。
    home.write_config(&(crate::cli::config(&server.base_url) + "\n[tui]\ntimeline_fold = false\n"));
    // 那一轮以后工作目录里的样子（同改前的程序跑完）。
    std::fs::write(home.work.join("笔记.txt"), "第一行（改过）\r\n结尾😀").expect("写得进");
    std::fs::write(home.work.join("新的.txt"), "新文件第一行\n结尾😀").expect("写得进");
    ASKS.place(&home);
    let session = Session::spawn_at(
        (home.data.clone(), home.home.clone(), home.work.clone()),
        &["-s", ASKS.id],
        &Options::default(),
    );
    let screen = session.wait_for("旧会话完了。", "旧的那一轮显示出来了");
    for shown in [
        "读取 · 笔记.txt · 2 行",
        "写入 · 新的.txt · +2 -0",
        "编辑 · 笔记.txt · +1 -1",
        "提问 · 你已回答",
        "你回答了 1 个问题",
        "用哪种颜色？",
        "→ 未回答",
    ] {
        assert!(screen.contains(shown), "{shown}：{screen}");
    }
    assert!(!screen.contains("输入其他答案"), "不弹提问：{screen}");
    // 接着说一句：模型把四件又各调一次，都不跑，回改用什么；文件一个字节都不变。
    session.type_text("调旧工具");
    session.press_enter();
    session.wait_done("改用新办法了。", "这一轮说完");
    let talks = server.talks();
    assert_eq!(talks.len(), 5, "四次调用各一次请求，加上头一次");
    for body in &talks {
        assert_eq!(
            offered(body),
            ["schedule_wakeup", "shell", "view"],
            "交给模型的只有三件"
        );
    }
    // 旧的调用、结果照原样发：头一次请求里带着那一轮的四次调用和它们的结果。
    for old in [
        r#""name":"read""#,
        r#""name":"write""#,
        r#""name":"edit""#,
        r#""name":"ask_user""#,
        r#"\"用哪种颜色？\" = (no answer)\nGo on with these answers in mind.\n"#,
        "Edited \\\"笔记.txt\\\".\\n",
    ] {
        assert!(talks[0].contains(old), "{old}：{}", talks[0]);
    }
    for (k, (name, said)) in MOVED.iter().enumerate() {
        assert_eq!(last_result(&talks[k + 1]), *said, "{name}");
    }
    assert_eq!(
        std::fs::read(home.work.join("笔记.txt")).expect("在"),
        "第一行（改过）\r\n结尾😀".as_bytes()
    );
    assert!(!home.work.join("x.txt").exists());
}
