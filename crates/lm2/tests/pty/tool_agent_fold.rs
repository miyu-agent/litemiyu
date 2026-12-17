//! 前台的 `tool agent`（CT-5，CT-9f2 改）：命令派出去就返回，子代理的报告照原生派的那条路作为一句话到会话，正文里同原生派的
//! 一样有一行「后台任务完成 · 标题」，只一行；重开会话一样。中文、英文各一遍。

use crate::replies::{calls, says};
use crate::support::{Options, Session, served_by};

fn answer(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let all = v["messages"].to_string();
    let tool = v["messages"]
        .as_array()
        .and_then(|m| m.last())
        .is_some_and(|m| m["role"] == "tool");
    if all.contains("You are a subagent") {
        // 晚一点报：报告在这一轮说完以后到，叫醒会话另开一轮（这一轮里就到的，那一行收进这一步，同原生派的）。
        std::thread::sleep(std::time::Duration::from_millis(1500));
        return says(&["画好了😀"]);
    }
    if !tool && all.contains("<subagent-report") {
        return says(&["拿到报告了。"]);
    }
    match tool {
        false => calls(
            "shell",
            &serde_json::json!({"command": "\"$LITEMIYU_BIN\" tool agent 画一只猫", "description": "Agent"})
                .to_string(),
        ),
        true => says(&["派出去了。"]),
    }
}

fn walk(english: bool) {
    let ui = if english {
        "\n[ui]\nlanguage = \"en\"\n"
    } else {
        ""
    };
    let config = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n{ui}",
        served_by(answer)
    );
    let options = Options::default();
    let session = Session::launch_with(Some(&config), &[], &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("派前台");
    session.press_enter();
    session.wait_done("拿到报告了。", "前台子代理报完");
    let row = match english {
        true => "Background task done · 画一只猫",
        false => "后台任务完成 · 画一只猫",
    };
    let screen = session.screen();
    assert_eq!(screen.matches(row).count(), 1, "{screen}");
    session.shot(if english {
        "agent-fg-en"
    } else {
        "agent-fg-zh"
    });
    session.type_text("/exit");
    session.wait_for("/exit", "打的字");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let again = session.another_with(&["-c"], &options);
    let screen = again.wait_for("拿到报告了。", "重开");
    assert_eq!(screen.matches(row).count(), 1, "重开以后一样：\n{screen}");
}

#[test]
fn a_foreground_tool_agent_reports_like_a_native_subagent_in_chinese() {
    walk(false);
}

#[test]
fn a_foreground_tool_agent_reports_like_a_native_subagent_in_english() {
    walk(true);
}
