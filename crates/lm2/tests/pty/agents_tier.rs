//! 模型分级（MP-1）：`subagent` 的 `model` 参数。点名的那一档填了模型的，子代理的请求发给那一档的供应商、写那一档的模型；
//! 没填的，工具失败（CT-5d 起一档都没填时命令没有 `--model`，回「unknown parameter --model for agent. …」；填了别的档时回「No model is set
//! for the lite tier. Tiers with a model set: …」，见 `agent_help.rs`），界面写「@轻量 未设置模型」；fork 的照父会话的模型，不看
//! 参数。两家假供应商各一个服务器：主会话用 `fake/m1`（甲），`lite` 填 `other/small`（乙）。`tool agent --help`（CT-3 以前是请求里的工具说明）的 `model` 只列填了模型的几档、每档写模型，一档都没填的没有这个参数（CT-5d，项目主人 12-14 改；原来不管配没配都带三档）。
//! 几条测试同时跑、共用两个服务器的回法：每条用自己的记号（`[t1]` 这类），交代、记下的东西都带着它。

use std::sync::Mutex;

use crate::replies::{says, spawns};
use crate::support::{Options, Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";
/// fork 的子会话的交代前面接的那一段（`resources/core/jobs/fork-directive.txt`）的开头。
const FORKED: &str = "You are a fork of the agent above";
/// `tool agent --help` 里的 `model` 参数：配置里只填了 `lite`（`other/small`）时现场写的那一段（CT-5d）。
const HELP: &str = r"  --model <string>, one of: lite\n      Model for the subagent: lite (small, fastest, cheapest). Default: your model (m1).\n";
/// 说明里有 `model` 参数（用法行里的写法）。
const MODEL_OPTION: &str = "[--model <string>]";
/// 几条测试的记号。
const TAGS: [&str; 3] = ["[t1]", "[t2]", "[t3]"];

/// 子会话的请求：`(记号, 哪一家, 模型)`。
static CHILDREN: Mutex<Vec<(String, &str, String)>> = Mutex::new(Vec::new());
/// 主会话看到的 `tool agent --help`：`(记号, 带没带只填了 lite 时的那一段 model, 有没有 model 这个参数)`（CT-3：子代理经命令派，参数照命令的说明给）。
static OFFERED: Mutex<Vec<(String, bool, bool)>> = Mutex::new(Vec::new());
/// 回给模型的没派出去的那一句：`(记号, 那一句)`。
static RESULTS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn config(fake: &str, other: &str, lite: bool) -> String {
    let tier = if lite { "lite = \"other/small\"\n" } else { "" };
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{fake}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n\
         [providers.other]\ndriver = \"openai-chat\"\nbase_url = \"{other}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.other.models.\"small\"]\nwindow = 32000\n\n\
         [models]\nchat = \"fake/m1\"\n{tier}\n[tui]\nkeys = \"arrows\"\n"
    )
}

fn model_of(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .map(|json| json["model"].as_str().unwrap_or_default().to_owned())
        .unwrap_or_default()
}

fn tag_of(body: &str) -> String {
    TAGS.iter()
        .find(|t| body.contains(**t))
        .map_or_else(String::new, |t| (*t).to_owned())
}

/// 子会话的请求（普通的带子代理那一段，fork 的带分叉的外壳）：记下，答一句。
fn child(body: &str, at: &'static str) -> Option<String> {
    (body.contains(CHILD) || body.contains(FORKED)).then(|| {
        CHILDREN
            .lock()
            .expect("锁得上")
            .push((tag_of(body), at, model_of(body)));
        says(&["child: done ✅"])
    })
}

/// 乙：只该收到子会话的请求。
fn other(body: &str) -> String {
    child(body, "other").unwrap_or_else(|| says(&["乙不该收到主会话的请求。"]))
}

/// 甲：主会话照用户说的那一句派（普通的、fork 的，都点名 `lite`），子会话（照父会话的模型派的）记下。
fn fake(body: &str) -> String {
    if let Some(answer) = child(body, "fake") {
        return answer;
    }
    let tag = tag_of(body);
    if !body.contains("派") {
        return says(&["热身好了。"]);
    }
    if body.contains("<subagent-report") {
        return says(&["看到回报了。"]);
    }
    // CT-3：先看 `tool agent --help`（参数说明在那里），看过了再派。
    let results = body.matches("\"tool_call_id\"").count();
    if results == 0 {
        let help = serde_json::json!({
            "command": "\"$LITEMIYU_BIN\" tool agent --help",
            "description": "Help",
        });
        return crate::replies::calls("shell", &help.to_string());
    }
    if results == 1 {
        OFFERED.lock().expect("锁得上").push((
            tag.clone(),
            body.contains(HELP),
            body.contains(MODEL_OPTION),
        ));
    }
    if results >= 2 {
        // 一档都没填时命令没有 `--model`（CT-5d），命令那一头当用错报。
        let failed = body
            .find("No model is set")
            .or_else(|| body.find("unknown parameter --model"));
        if let Some(at) = failed {
            let end = body[at..].find('"').map_or(body.len(), |e| at + e);
            RESULTS
                .lock()
                .expect("锁得上")
                .push((tag, body[at..end].to_owned()));
            return says(&["没派出去。"]);
        }
        return says(&["派出去了。"]);
    }
    let fork = body.contains("分叉");
    let arguments = serde_json::json!({
        "description": "Look",
        "prompt": format!("{tag} Say done：看一眼 🐢"),
        "fork": fork,
        "model": "lite",
    });
    spawns(&arguments.to_string())
}

fn launch(lite: bool) -> Session {
    let (fake, other) = (served_by(fake), served_by(other));
    let session = Session::launch_with(
        Some(&config(&fake, &other, lite)),
        &[],
        &[],
        &Options::default(),
    );
    session.wait_for("❯", "输入框");
    session
}

fn children(tag: &str) -> Vec<(&'static str, String)> {
    CHILDREN
        .lock()
        .expect("锁得上")
        .iter()
        .filter(|(t, _, _)| t == tag)
        .map(|(_, at, model)| (*at, model.clone()))
        .collect()
}

fn offered(tag: &str) -> Vec<(bool, bool)> {
    OFFERED
        .lock()
        .expect("锁得上")
        .iter()
        .filter(|(t, _, _)| t == tag)
        .map(|(_, help, option)| (*help, *option))
        .collect()
}

#[test]
fn a_subagent_on_a_filled_tier_runs_on_that_tiers_model_and_provider() {
    let session = launch(true);
    session.type_text("[t1] 派一个轻量的子代理");
    session.press_enter();
    session.wait_for("看到回报了。", "子代理报回来了");
    assert_eq!(
        children("[t1]"),
        [("other", "small".to_owned())],
        "子代理的请求发给乙、写那一档的模型"
    );
    let offered = offered("[t1]");
    assert!(
        !offered.is_empty() && offered.iter().all(|&(help, option)| help && option),
        "`tool agent --help` 带着 `model`，只列填了的 lite、写它的模型"
    );
}

#[test]
fn a_tier_without_a_model_fails_the_call_and_says_so() {
    let session = launch(false);
    session.type_text("[t2] 派一个轻量的子代理");
    session.press_enter();
    session.wait_for("没派出去。", "工具失败了");
    let results = RESULTS.lock().expect("锁得上").clone();
    assert!(
        results
            .iter()
            .any(|(t, r)| t == "[t2]" && r.starts_with("unknown parameter --model for agent.")),
        "{results:?}"
    );
    assert!(children("[t2]").is_empty(), "一个子会话都没起");
    let offered = offered("[t2]");
    assert!(
        !offered.is_empty() && offered.iter().all(|&(_, option)| !option),
        "一档都没填：说明里没有 `model` 这个参数（CT-5d）"
    );
}

#[test]
fn a_fork_keeps_the_parents_model_whatever_tier_it_names() {
    let session = launch(true);
    session.type_text("[t3] 先热个身");
    session.press_enter();
    session.wait_for("热身好了。", "主会话开好了");
    session.type_text("[t3] 派一个分叉的子代理");
    session.press_enter();
    session.wait_for("看到回报了。", "fork 的报回来了");
    assert_eq!(
        children("[t3]"),
        [("fake", "m1".to_owned())],
        "fork 的照父会话的模型，不去乙"
    );
}
