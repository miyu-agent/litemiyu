//! `agents_effort` 的两家假供应商（CT-9i）：子会话的请求记下哪一种、带的思考程度，主会话照用户说的那一句派。ACP 那一份
//! （`acp/effort.rs`）共用。

use std::sync::Mutex;

use serde_json::Value;

use crate::replies::{agent_front, calls, says, spawns};
use crate::support::Stream;

/// 普通子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";
/// fork 的子会话的交代前面接的那一段（`resources/core/jobs/fork-directive.txt`）的开头。
const FORKED: &str = "You are a fork of the agent above";
/// 几条测试的记号。
const TAGS: [&str; 7] = ["[ea]", "[eb]", "[ec]", "[ed]", "[ee]", "[eg]", "[eh]"];
/// 照编号重开子会话以后说的那一句。
pub(crate) const MORE: &str = "go on in the child";
/// 这几条测试的子会话第一次请求等测试放一个文件（`go-<记号>-<哪一种>`，在工作目录里）再答：测试趁它还在跑时切进去看。
const GATED: [&str; 3] = ["[ea]", "[eb]", "[ec]"];

/// 这几条测试的主会话把派子代理的命令放在前台跑（CT-9f2 起派出去就返回）。ACP 那一条要在会话闲下来以后接着说下一句：放在后台
/// 跑的话，那条命令结束也会叫醒主会话再开一轮，这一轮什么时候开照机器忙不忙变，碰上了下一句就被照「还在忙」回掉。
const FRONT: [&str; 1] = ["[ed]"];

/// 子会话的请求：`(记号, 哪一种, 带的思考程度, 是不是重开以后接着说的)`。
pub(crate) type Request = (String, &'static str, Option<String>, bool);
/// 记下的子会话的请求（[`Request`]）。
pub(crate) static CHILDREN: Mutex<Vec<Request>> = Mutex::new(Vec::new());
/// 主会话收到的回报：`(记号, 哪一种)`。
static REPORTS: Mutex<Vec<(String, &str)>> = Mutex::new(Vec::new());
/// 主会话的请求：`(记号, 带的思考程度)`。
pub(crate) static MAINS: Mutex<Vec<(String, Option<String>)>> = Mutex::new(Vec::new());

/// `m1` 四档、`small` 两档；`m1`、`small` 在配置里默认的那一档照 `m1_default`、`small_default`（`None` 的不写）。
pub(crate) fn config(
    fake: &str,
    other: &str,
    m1_default: Option<&str>,
    small_default: Option<&str>,
) -> String {
    let line = |d: Option<&str>| d.map_or_else(String::new, |d| format!("effort = \"{d}\"\n"));
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{fake}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\", \"max\"]\n{}\n\
         [providers.other]\ndriver = \"openai-chat\"\nbase_url = \"{other}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.other.models.\"small\"]\nwindow = 32000\nreasoning = [\"low\", \"high\"]\n{}\n\
         [models]\nchat = \"fake/m1\"\nlite = \"other/small\"\n\n[tui]\nkeys = \"arrows\"\n",
        line(m1_default),
        line(small_default),
    )
}

fn effort_of(json: &Value) -> Option<String> {
    json["reasoning_effort"].as_str().map(str::to_owned)
}

fn tag_of(text: &str) -> String {
    TAGS.iter()
        .find(|t| text.contains(**t))
        .map_or_else(String::new, |t| (*t).to_owned())
}

/// 最后一条消息：`(角色, 字)`。
fn last(json: &Value) -> (String, String) {
    let messages = json["messages"].as_array().cloned().unwrap_or_default();
    let Some(m) = messages.last() else {
        return (String::new(), String::new());
    };
    let text = match &m["content"] {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    (m["role"].as_str().unwrap_or_default().to_owned(), text)
}

/// 请求体里环境那一行写的工作目录（`cwd="…"`，在 JSON 的字里引号是转义的）。
pub(crate) fn cwd(body: &str) -> Option<std::path::PathBuf> {
    let start = body.find("cwd=\\\"")? + 6;
    let len = body[start..].find("\\\"")?;
    Some(std::path::PathBuf::from(&body[start..start + len]))
}

/// 等的那个文件的名字。
pub(crate) fn gate(tag: &str, kind: &str) -> String {
    format!("go-{}-{kind}", tag.trim_matches(|c| c == '[' || c == ']'))
}

/// 子会话的请求：记下，答一句（带记号、哪一种）；[`GATED`] 里的第一次请求先等测试放文件。
fn child(body: &str, json: &Value, lite: bool) -> Option<Vec<Stream>> {
    let kind = match (lite, body.contains(FORKED), body.contains(CHILD)) {
        (true, _, _) => "lite",
        (false, true, _) => "fork",
        (false, false, true) => "plain",
        _ => return None,
    };
    // 交代那一句、重开以后说的那一句都带着记号。
    let messages = json["messages"].to_string();
    let tag = tag_of(&messages);
    let (_, text) = last(json);
    let more = text.contains(MORE);
    CHILDREN
        .lock()
        .expect("锁得上")
        .push((tag.clone(), kind, effort_of(json), more));
    let mut streams = Vec::new();
    if !more
        && GATED.contains(&tag.as_str())
        && let Some(work) = cwd(body)
    {
        streams.push(Stream::Until(work.join(gate(&tag, kind))));
    }
    streams.push(Stream::Send(says(&[&format!("{tag} {kind} 做完了 ✅")])));
    Some(streams)
}

/// 乙：只该收到换了模型的子会话的请求。
pub(crate) fn other(body: &str) -> Vec<Stream> {
    let json: Value = serde_json::from_str(body).unwrap_or_default();
    child(body, &json, true).unwrap_or_else(|| vec![Stream::Send(says(&["乙不该收到别的请求。"]))])
}

/// 甲：子会话的记下；主会话的照 [`main`] 答。
pub(crate) fn fake(body: &str) -> Vec<Stream> {
    let json: Value = serde_json::from_str(body).unwrap_or_default();
    child(body, &json, false).unwrap_or_else(|| vec![Stream::Send(main(&json))])
}

/// 主会话照用户说的那一句派（普通的、fork 的、点名 `lite` 的）。
fn main(json: &Value) -> String {
    let (role, text) = last(json);
    let tag = tag_of(&text);
    if role == "user" {
        MAINS
            .lock()
            .expect("锁得上")
            .push((tag.clone(), effort_of(json)));
    }
    if role == "tool" {
        return says(&["派出去了。"]);
    }
    if text.contains("<subagent-report") {
        let kind = ["plain", "fork", "lite"]
            .into_iter()
            .find(|k| text.contains(&format!("{k} 做完了")))
            .unwrap_or("");
        REPORTS.lock().expect("锁得上").push((tag, kind));
        return says(&["看到回报了。"]);
    }
    let order = |description: &str, kind: &str, fork: bool, lite: bool| {
        let mut arguments = serde_json::json!({
            "description": description,
            "prompt": format!("{tag} {kind}：看一眼 🐢"),
        });
        if fork {
            arguments["fork"] = true.into();
        }
        if lite {
            arguments["model"] = "lite".into();
        }
        if FRONT.contains(&tag.as_str()) {
            calls(
                "shell",
                &agent_front(&arguments.to_string(), &format!("Send {kind}")),
            )
        } else {
            spawns(&arguments.to_string())
        }
    };
    if text.contains("派普通") {
        order("Plain", "plain", false, false)
    } else if text.contains("派分叉") {
        order("Forked", "fork", true, false)
    } else if text.contains("派轻量") {
        order("Lite", "lite", false, true)
    } else {
        says(&["好的。"])
    }
}

/// 记号 `tag` 的子会话里 `kind` 那一种第一次请求带的思考程度（`None` 是请求里不带）。
pub(crate) fn sent(tag: &str, kind: &str) -> Option<Option<String>> {
    CHILDREN
        .lock()
        .expect("锁得上")
        .iter()
        .find(|(t, k, _, more)| t == tag && *k == kind && !more)
        .map(|(_, _, e, _)| e.clone())
}

/// 记号 `tag` 的子会话里 `kind` 那一种重开以后接着说时带的思考程度。
pub(crate) fn sent_after(tag: &str, kind: &str) -> Option<Option<String>> {
    CHILDREN
        .lock()
        .expect("锁得上")
        .iter()
        .find(|(t, k, _, more)| t == tag && *k == kind && *more)
        .map(|(_, _, e, _)| e.clone())
}

pub(crate) fn reported(tag: &str, kind: &str) -> bool {
    REPORTS
        .lock()
        .expect("锁得上")
        .iter()
        .any(|(t, k)| t == tag && *k == kind)
}

/// 主会话的最后一次请求带的思考程度。
pub(crate) fn main_sent(tag: &str) -> Option<Option<String>> {
    MAINS
        .lock()
        .expect("锁得上")
        .iter()
        .rev()
        .find(|(t, _)| t == tag)
        .map(|(_, e)| e.clone())
}
