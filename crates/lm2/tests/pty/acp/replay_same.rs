//! 电脑上的 ACP 重放钉死（2026-12-04 帮手五十四）：Android 上重放的回报照现场叫醒的那一行发、压缩和清空补上（`cli/acp/replay/
//! marked.rs`，只编进 Android 的程序），别的编辑器收到的重放一个字节都不许变。一个会话里有回报叫醒的一轮、`/compact`、`/clear`、
//! 关掉时还在跑的后台命令（重开时补「上次退出时已停止」），载入以后逐条对照 3da0d17（改之前）的重放原文。
//!
//! 原文里会变的几样先换掉：会话编号、这一套目录、命令跑了多少毫秒。

use serde_json::{Value, json};

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

/// 3da0d17 上同一个场面载入时重放的每一条 `session/update`（`params.update`，键照字母排）。变基到主线 SY-1 以后
/// （AR-18）：会话的头一句话时不再记一条技能列表，日志的行号少一行，`toolCallId` 前面的行号跟着少 1（2→1、20→19），别的不变。
/// 变基到主线 e161eab6 以后（AD-114）：放到后台那一步的结果是现场落盘的启动句，主线 CT-22 给它加了后半句，两处跟着换，别的不变。
/// 变基到主线 3e9f2607 以后（AD-115）：主线 CT-29 把给模型看的 `exit code` 换成 `exit status`，启动句两处、回报里那一行一处跟着换；主线 SU-1 起
/// `/compact` 的摘要请求在压缩记号前记一条 `spent`，日志多一行，后面那一步的 `toolCallId` 行号跟着多 1（19→20），别的不变。
const BEFORE: &str = r#"{"content":{"text":"跑一下🙂","type":"text"},"sessionUpdate":"user_message_chunk"}
{"kind":"execute","name":"shell","rawInput":{"command":"sleep 1; echo 完成🎉","description":"睡一秒😴","run_in_background":true},"sessionUpdate":"tool_call","status":"in_progress","title":"执行命令 sleep 1; echo 完成🎉","toolCallId":"1/call_1"}
{"content":[{"content":{"text":"Started j1 in the background. When it ends, its exit status and output arrive as a message, which starts a new turn if this turn has ended; a reply given before then is followed by that turn.\n","type":"text"},"type":"content"}],"sessionUpdate":"tool_call_update","status":"completed","toolCallId":"1/call_1"}
{"content":{"text":"派出去了🚀","type":"text"},"sessionUpdate":"agent_message_chunk"}
{"content":{"text":"<command-ended job=\"j1\" title=\"睡一秒😴\" reason=\"exited\">\nExit status 0.\nRan for N ms.\nOutput:\n完成🎉\n</command-ended>\n","type":"text"},"sessionUpdate":"user_message_chunk"}
{"content":{"text":"回报收到了📬","type":"text"},"sessionUpdate":"agent_message_chunk"}
{"content":{"text":"<长×3000>\n暗号是蓝莓🫐","type":"text"},"sessionUpdate":"user_message_chunk"}
{"content":{"text":"记住了🫐","type":"text"},"sessionUpdate":"agent_message_chunk"}
{"content":{"text":"<长×3000>\n还有橘子🍊","type":"text"},"sessionUpdate":"user_message_chunk"}
{"content":{"text":"又记住了🍊","type":"text"},"sessionUpdate":"agent_message_chunk"}
{"content":{"text":"再跑一个慢的🐢","type":"text"},"sessionUpdate":"user_message_chunk"}
{"kind":"execute","name":"shell","rawInput":{"command":"sleep 30","description":"睡三十秒😴","run_in_background":true},"sessionUpdate":"tool_call","status":"in_progress","title":"执行命令 sleep 30","toolCallId":"20/call_1"}
{"content":[{"content":{"text":"Started j2 in the background. When it ends, its exit status and output arrive as a message, which starts a new turn if this turn has ended; a reply given before then is followed by that turn.\n","type":"text"},"type":"content"}],"sessionUpdate":"tool_call_update","status":"completed","toolCallId":"20/call_1"}
{"content":{"text":"又派出去了🚀","type":"text"},"sessionUpdate":"agent_message_chunk"}
{"content":{"text":"<command-ended job=\"j2\" title=\"睡三十秒😴\" reason=\"aborted\">\n</command-ended>\n","type":"text"},"sessionUpdate":"user_message_chunk"}
"#;

/// 会变的几样换成固定的字。
fn steady(text: &str, home: &Home, session: &str) -> String {
    let mut out = text
        .replace(session, "<会话>")
        .replace(&home.data.display().to_string(), "<数据>")
        .replace(&home.work.display().to_string(), "<工作>")
        .replace(&"长".repeat(3000), "<长×3000>");
    // 「Ran for 1003 ms.」里的数。
    let mut at = 0;
    while let Some(found) = out[at..].find("Ran for ") {
        let from = at + found + "Ran for ".len();
        let digits = out[from..].bytes().take_while(u8::is_ascii_digit).count();
        out.replace_range(from..from + digits, "N");
        at = from;
    }
    out
}

#[test]
fn the_desktop_replay_of_reports_compaction_and_clearing_is_unchanged() {
    let server = serve(vec![
        stream(calls(
            "shell",
            r#"{"command":"sleep 1; echo 完成🎉","description":"睡一秒😴","run_in_background":true}"#,
        )),
        stream(says(&["派出去了🚀"])),
        stream(says(&["回报收到了📬"])),
        stream(says(&["记住了🫐"])),
        stream(says(&["又记住了🍊"])),
        stream(says(&["摘要📝"])),
        stream(calls(
            "shell",
            r#"{"command":"sleep 30","description":"睡三十秒😴","run_in_background":true}"#,
        )),
        stream(says(&["又派出去了🚀"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    // 窗口小一点、说两句长的，`/compact` 才有可压的（同帮手四十四的走查）。
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 8000\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let long = "长".repeat(3000);
    let mut first = Editor::start(&home);
    let session = first.session(&home);
    let id = first.request("session/prompt", prompt(&session, "跑一下🙂"));
    assert_eq!(first.answer(id)["result"]["stopReason"], "end_turn");
    // 回报叫醒的那一轮：读到它的回答为止。
    loop {
        let value = first.read();
        if value["params"]["update"]["content"]["text"] == "回报收到了📬" {
            break;
        }
    }
    let first_long = format!("{long}\n暗号是蓝莓🫐");
    let second_long = format!("{long}\n还有橘子🍊");
    for said in [
        first_long.as_str(),
        second_long.as_str(),
        "/compact 只留结论",
        "/clear",
        "再跑一个慢的🐢",
    ] {
        // 叫醒的那一轮出完字还要收个尾：碰上「还在忙」的过一会儿再说。
        let mut done = Value::Null;
        for _ in 0..100 {
            let id = first.request("session/prompt", prompt(&session, said));
            done = first.answer(id);
            if done["error"].is_null() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(done["result"]["stopReason"], "end_turn", "{said}：{done}");
    }
    // 关掉时那条 `sleep 30` 还在跑：核心收掉它，重开时补一条「上次退出时已停止」。
    assert_eq!(first.close(), Some(0));
    assert_eq!(server.talks().len(), 8, "叫醒的一轮、压缩的摘要都发了请求");

    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let hello = editor.answer(id);
    assert!(
        hello["result"]["agentCapabilities"]["_meta"]
            == json!({"litemiyu": {"picture": {"maxBytes": 5_242_880, "maxSide": 2000}, "history": 1}}),
        "电脑上不声明 Android 的那几样：{hello}"
    );
    let cwd = home.work.display().to_string();
    let id = editor.request(
        "session/load",
        json!({"sessionId": session, "cwd": cwd, "mcpServers": []}),
    );
    editor.answer(id);
    let replayed: Vec<String> = editor
        .updates()
        .iter()
        .map(|update| steady(&update.to_string(), &home, &session))
        .collect();
    let replayed = replayed.join("\n") + "\n";
    if replayed != BEFORE {
        // 对不上时整份印出来（改之前的程序上跑一次，照它填 `BEFORE`）。
        eprintln!("===== 重放原文 =====\n{replayed}===== 完 =====");
    }
    assert_eq!(replayed, BEFORE);
    let reports: Vec<&str> = BEFORE
        .lines()
        .filter(|line| line.contains("command-ended"))
        .collect();
    assert_eq!(reports.len(), 2, "两条回报照你说的话重放（电脑上同原来）");
    assert!(
        !BEFORE.contains("compaction_update") && !BEFORE.contains("woke"),
        "电脑上没有压缩、清空、叫醒的标记"
    );
    assert_eq!(editor.close(), Some(0));
}
