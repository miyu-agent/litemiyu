//! 经通道办的内层调用报给编辑器（CT-5）：模型在 shell 里跑 `litemiyu tool apply_patch`、`tool history`，外层 `shell` 那一张卡片
//! 后面各起一张：补丁归 `edit`，动了的每个文件报一处位置（改名的报新路径），每一块一项对比（新建的原来写 `null`，删掉的只报位置）；
//! `history` 归 `search`。载入会话时照日志报得一样。`tool agent` 派出去就返回（CT-9f2），子代理的报告作为一句别处来的话叫醒
//! 会话开一轮，载入时只报一遍。

use serde_json::{Value, json};

use super::{Editor, prompt};
use crate::cli::Home;
use crate::replies::{calls, says};
use crate::support::served_by;

const PATCH: &str = concat!(
    "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Update File: notes.txt\n",
    "-一\n",
    "+甲😀\n",
    " 二\n",
    "*** Update File: b.txt\n",
    "*** Move to: c/b2.txt\n",
    "-old\n",
    "+new\n",
    "*** Delete File: gone.txt\n",
    "*** Add File: 新.txt\n",
    "+第一行\n",
    "*** End Patch\n",
    "EOF\n",
    "\"$LITEMIYU_BIN\" tool history --query 甲 >/dev/null; echo 好了",
);

fn shell(command: &str, background: bool) -> String {
    let mut args = json!({"command": command, "description": "Do"});
    if background {
        args["run_in_background"] = true.into();
    }
    calls("shell", &args.to_string())
}

fn answer(body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let messages = v["messages"].as_array().cloned().unwrap_or_default();
    let all = v["messages"].to_string();
    let tool = messages.last().is_some_and(|m| m["role"] == "tool");
    if all.contains("You are a subagent") {
        return says(&["子代理的报告😀"]);
    }
    if all.contains("<subagent-report") {
        return says(&["收到报告。"]);
    }
    if all.contains("command-ended") {
        return says(&["收到了。"]);
    }
    match (all.contains("改文件"), all.contains("派一个"), tool) {
        (true, _, false) => shell(PATCH, false),
        (_, true, false) => shell("\"$LITEMIYU_BIN\" tool agent 看看", true),
        (_, true, true) => says(&["派出去了。"]),
        _ => says(&["改好了。"]),
    }
}

/// 编辑器那一头的卡片：`tool_call` 照名字找。
fn card<'a>(updates: &'a [Value], name: &str) -> &'a Value {
    updates
        .iter()
        .find(|u| u["sessionUpdate"] == "tool_call" && u["name"] == name)
        .unwrap_or_else(|| panic!("有 {name} 的卡片：{updates:#?}"))
}

fn check(updates: &[Value], work: &str) {
    let patch = card(updates, "apply_patch");
    assert_eq!(patch["kind"], "edit");
    let at = |p: &str| format!("{work}/{p}");
    assert_eq!(
        patch["locations"],
        json!([{"path": at("notes.txt")}, {"path": at("c/b2.txt")}, {"path": at("gone.txt")}, {"path": at("新.txt")}])
    );
    assert_eq!(
        patch["content"],
        json!([
            {"type": "diff", "path": at("notes.txt"), "oldText": "一\n二\n", "newText": "甲😀\n二\n"},
            {"type": "diff", "path": at("c/b2.txt"), "oldText": "old\n", "newText": "new\n"},
            {"type": "diff", "path": at("新.txt"), "oldText": null, "newText": "第一行\n"},
        ])
    );
    let id = &patch["toolCallId"];
    let done = updates
        .iter()
        .find(|u| u["sessionUpdate"] == "tool_call_update" && &u["toolCallId"] == id)
        .expect("补丁那一张有结果");
    assert_eq!(done["status"], "completed");
    assert!(done.get("content").is_none(), "开头报的对比留着：{done}");
    assert_eq!(card(updates, "history")["kind"], "search");
    let shell = card(updates, "shell");
    assert_eq!(shell["kind"], "execute");
    assert_ne!(&shell["toolCallId"], id);
}

#[test]
fn inner_calls_are_reported_with_their_kind_and_the_patch_as_diffs() {
    let home = Home::new(Some(&served_by(answer)));
    for (name, text) in [
        ("notes.txt", "一\n二\n"),
        ("b.txt", "old\n"),
        ("gone.txt", "x\n"),
    ] {
        std::fs::write(home.work.join(name), text).expect("写得进");
    }
    let work = home.work.display().to_string();
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "改文件"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let updates = editor.updates();
    check(&updates, &work);
    assert_eq!(editor.close(), Some(0));
    // 载入：照日志报得一样。
    let mut again = Editor::start(&home);
    let id = again.request("initialize", json!({"protocolVersion": 1}));
    again.answer(id);
    let id = again.request(
        "session/load",
        json!({"sessionId": session, "cwd": work, "mcpServers": []}),
    );
    again.answer(id);
    check(&again.updates(), &work);
    assert_eq!(again.close(), Some(0));
}

#[test]
fn a_tool_agent_report_wakes_the_session_and_is_replayed_once() {
    let home = Home::new(Some(&served_by(answer)));
    let work = home.work.display().to_string();
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "派一个"));
    editor.answer(id);
    // 后台命令的输出是派出去的那一句；子代理的报告另外叫醒会话，那一轮说「收到报告。」。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !editor.updates_so_far().contains("收到报告。") {
        assert!(std::time::Instant::now() < deadline, "等到报告叫醒的那一轮");
        let v = editor.read();
        editor.keep(v);
    }
    assert_eq!(editor.close(), Some(0));
    let mut again = Editor::start(&home);
    let id = again.request("initialize", json!({"protocolVersion": 1}));
    again.answer(id);
    let id = again.request(
        "session/load",
        json!({"sessionId": session, "cwd": work, "mcpServers": []}),
    );
    again.answer(id);
    let all = serde_json::to_string(&again.updates()).unwrap_or_default();
    assert_eq!(
        all.matches("子代理的报告😀").count(),
        1,
        "报告只报一遍：{all}"
    );
    assert_eq!(again.close(), Some(0));
}

/// 在 shell 里 `cd` 进子目录（中文、带空格）以后调 `apply_patch`（CT-9d）：新建、改、往上一层新建。
const CD_PATCH: &str = concat!(
    "mkdir -p 'sub/中 文' && printf '一\\n' > 'sub/中 文/旧.txt' && cd 'sub/中 文' && ",
    "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Add File: 新😀.txt\n",
    "+第一行\n",
    "*** Update File: 旧.txt\n",
    "-一\n",
    "+壹\n",
    "*** Add File: ../上.txt\n",
    "+上\n",
    "*** End Patch\n",
    "EOF",
);

fn cd_answer(body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let messages = v["messages"].as_array().cloned().unwrap_or_default();
    match messages.last().is_some_and(|m| m["role"] == "tool") {
        false => shell(CD_PATCH, false),
        true => says(&["改好了。"]),
    }
}

/// 编辑器里补丁那张卡片的位置、对比是子目录里的那几个文件的绝对路径（往上一层的照字面去掉 `..`），会话目录里同名的 `旧.txt`
/// 没被指到；载入会话时照日志里记的目录报得一样。
#[test]
fn a_patch_after_cd_reports_the_files_in_that_directory() {
    let home = Home::new(Some(&served_by(cd_answer)));
    std::fs::write(home.work.join("旧.txt"), "顶上的\n").expect("写得进");
    let work = home.work.display().to_string();
    let check = |updates: &[Value]| {
        let patch = card(updates, "apply_patch");
        let at = |p: &str| format!("{work}/{p}");
        assert_eq!(
            patch["locations"],
            json!([{"path": at("sub/中 文/新😀.txt")}, {"path": at("sub/中 文/旧.txt")}, {"path": at("sub/上.txt")}])
        );
        assert_eq!(
            patch["content"],
            json!([
                {"type": "diff", "path": at("sub/中 文/新😀.txt"), "oldText": null, "newText": "第一行\n"},
                {"type": "diff", "path": at("sub/中 文/旧.txt"), "oldText": "一\n", "newText": "壹\n"},
                {"type": "diff", "path": at("sub/上.txt"), "oldText": null, "newText": "上\n"},
            ])
        );
    };
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "到子目录改文件"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    assert_eq!(
        std::fs::read_to_string(home.work.join("sub/中 文/旧.txt")).expect("在"),
        "壹\n"
    );
    check(&editor.updates());
    assert_eq!(editor.close(), Some(0));
    let mut again = Editor::start(&home);
    let id = again.request("initialize", json!({"protocolVersion": 1}));
    again.answer(id);
    let id = again.request(
        "session/load",
        json!({"sessionId": session, "cwd": work, "mcpServers": []}),
    );
    again.answer(id);
    check(&again.updates());
    assert_eq!(again.close(), Some(0));
}
