//! 子代理用派它那一刻父会话在用的模型（2026-11-28 帮手七十七报，同旧程序 `lm-engine/src/session/agents.rs` 的 `Inherit::of`：
//! 父会话这时生效的引用）：`/model` 换成 `m2` 以后派的子代理跑在 `m2` 上。原来照父会话开会话时的模型（`m1`）派。

use std::sync::Mutex;

use crate::replies::{calls, says};
use crate::support::{Options, Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";
/// 子会话的请求写的模型。
static CHILD_MODELS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn config(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n[providers.fake.models.\"m2\"]\nwindow = 64000\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\nkeys = \"arrows\"\n"
    )
}

fn answer(body: &str) -> String {
    if body.contains(CHILD) {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(body) {
            let model = json["model"].as_str().unwrap_or_default().to_owned();
            CHILD_MODELS.lock().expect("锁得上").push(model);
        }
        return says(&["child: done ✅"]);
    }
    if !body.contains("派一个子代理") {
        return says(&["热身好了。"]);
    }
    if body.contains("<subagent-report") {
        return says(&["看到回报了。"]);
    }
    if body.contains("\"tool_call_id\"") {
        return says(&["派出去了。"]);
    }
    calls(
        "subagent",
        r#"{"description":"Look","prompt":"Say done：看一眼 🐢"}"#,
    )
}

#[test]
fn a_subagent_runs_on_the_model_the_parent_uses_when_it_is_sent() {
    let base_url = served_by(answer);
    let session = Session::launch_with(Some(&config(&base_url)), &[], &[], &Options::default());
    session.wait_for("❯", "输入框");
    session.type_text("先热个身");
    session.press_enter();
    session.wait_for("热身好了。", "主会话开好了");
    session.type_text("/model");
    session.press_enter();
    session.wait_until("列出两个模型", |s| s.screen().contains("m2"));
    session.type_text("m2");
    session.wait_until("筛成一个", |s| s.screen().contains("1 个"));
    session.press_enter();
    session.wait_until("窗关了", |s| !s.screen().contains("─ 模型"));
    session.type_text("派一个子代理");
    session.press_enter();
    session.wait_for("看到回报了。", "子代理报回来了");
    let models = CHILD_MODELS.lock().expect("锁得上").clone();
    assert_eq!(models, ["m2"], "子代理的请求照换过的模型发");
}
