//! 预设「注入环境信息」里的「工具使用教学」（EG-1，2026-12-17 项目主人：「我写在system里开启新会话，和我开启会话后发给他效果
//! 是一样的。所以`注入环境信息`里新增一项：工具使用教学。」）：原来写在起始提示词里的两段，改由程序放在会话头一句前面、环境那几行
//! 后面、记忆的目录前面。照真的程序、假模型、临时的数据目录走：默认预设带、关了这一项不带、压缩以后还在、子代理带、以前的会话
//! 记下的开头照原样。ACP 的那一条在 `acp/guide.rs`。

use std::sync::Mutex;

use crate::cli::{Home, Input, config, serve, stream};
use crate::replies::{calls, says};
use crate::support::{Session, served_by};

/// 模型看到的那一块：两段（EG-2 换成量过的短写法，原来是起始提示词后面那两段，CT-22、CT-24），中间空一行。
pub const GUIDE: &str = "Need the result of a background command or subagent? End your turn: it arrives as a message and starts your next turn. No sleep, no polling.\n\nBefore doing a job by hand: `\"$LITEMIYU_BIN\" tool search <word>`, then `\"$LITEMIYU_BIN\" tool <name> --help`.\n";

/// 模型那一行（假供应商、默认的思考强度）。
const MODEL: &str = "<model provider=\"fake\" name=\"m1\" effort=\"default\"/>\n";

/// 请求体里每一条消息：角色和字（字是一串的才取）。
fn messages(body: &str) -> Vec<(String, String)> {
    let value: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    value["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            (
                m["role"].as_str().unwrap_or_default().to_owned(),
                m["content"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// 头一句（第一条 `user`）的字。
fn first_user(body: &str) -> String {
    messages(body)
        .into_iter()
        .find(|(role, _)| role == "user")
        .map(|(_, text)| text)
        .expect("有一句 user")
}

/// 默认预设（全部功能）：那一块原文接在模型那一行后面、记忆的目录前面；没有 `prompt.md` 的不发 system。
#[test]
fn the_default_preset_puts_the_guide_after_the_env_lines_and_before_the_memory() {
    let server = serve(vec![stream(says(&["在。"]))]);
    let home = Home::new(Some(&server.base_url));
    assert_eq!(home.run(&["ask", "你好😀"], Input::Null).code, Some(0));
    let body = &server.talks()[0];
    assert!(
        messages(body).iter().all(|(role, _)| role != "system"),
        "{body}"
    );
    let said = first_user(body);
    assert!(
        said.contains(&format!("{MODEL}{GUIDE}<memory folder=\"")),
        "{said}"
    );
    assert_eq!(said.matches(GUIDE).count(), 1, "{said}");
    assert!(said.ends_with("你好😀"), "{said}");
}

/// 自己定义的预设关了这一项（`env-tool-guide = false`）：没有那一块，模型那一行后面直接是记忆的目录。
#[test]
fn a_preset_with_the_guide_off_leaves_it_out() {
    let server = serve(vec![stream(says(&["在。"]))]);
    let home = Home::new(None);
    home.write_config(&format!(
        "{}\n[sessions]\ndefault = \"x\"\n\n[presets.x]\nunlisted = \"on\"\n\n[presets.x.features]\nenv-tool-guide = false\n",
        config(&server.base_url)
    ));
    assert_eq!(home.run(&["ask", "你好😀"], Input::Null).code, Some(0));
    let said = first_user(&server.talks()[0]);
    assert!(!said.contains(GUIDE), "{said}");
    assert!(
        said.contains(&format!("{MODEL}<memory folder=\"")),
        "{said}"
    );
}

/// 预设关了 `shell`（EG-2）：用不了任何命令，这一块没有意义，不给；模型那一行就是最后一行（记忆、技能列表本来就跟着 shell）。
#[test]
fn a_preset_without_the_shell_leaves_the_guide_out() {
    let server = serve(vec![stream(says(&["在。"]))]);
    let home = Home::new(None);
    home.write_config(&format!(
        "{}\n[sessions]\ndefault = \"x\"\n\n[presets.x]\nunlisted = \"on\"\n\n[presets.x.features]\nshell = false\n",
        config(&server.base_url)
    ));
    assert_eq!(home.run(&["ask", "你好😀"], Input::Null).code, Some(0));
    let said = first_user(&server.talks()[0]);
    assert!(!said.contains(GUIDE), "{said}");
    assert!(said.ends_with(&format!("{MODEL}你好😀")), "{said}");
}

/// 回合里自动压缩过（同 `ask_compact.rs` 的那一轮：命令输出大、压缩线低）：压完的下一个请求里那一块还在，只一份。
#[test]
fn after_a_compaction_the_guide_is_still_in_the_request() {
    let big = "长".repeat(1200) + &"x ".repeat(1500);
    let shell = || {
        crate::ask_compact::costing(
            calls(
                "shell",
                r#"{"command":"printf '%05000d' 0","description":"Print"}"#,
            ),
            7000,
        )
    };
    let server = serve(vec![
        stream(shell()),
        stream(shell()),
        stream(says(&["做完了 ✅"])),
    ]);
    let home = Home::new(None);
    home.write_config(&crate::ask_compact::compacting_config(
        &server.base_url,
        "window = 8000",
        "line = 50",
    ));
    let out = home.run(&["ask", "--yes", &format!("看看 🙂 {big}")], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stderr.contains("上下文已压缩"), "{out:?}");
    let last = server.talks().last().cloned().expect("有请求");
    let all: String = messages(&last).into_iter().map(|(_, t)| t).collect();
    assert_eq!(all.matches(GUIDE).count(), 1, "{last}");
}

/// 子会话的那一段的开头（`resources/core/jobs/subagent-venue.txt`）。
const CHILD: &str = "You are a subagent, started by another session";

/// 子会话收到的请求。
static CHILD_BODIES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn agent_answer(body: &str) -> String {
    if body.contains(CHILD) {
        CHILD_BODIES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(body.to_owned());
        return says(&["看过了"]);
    }
    let all: String = messages(body).into_iter().map(|(_, t)| t).collect();
    let last = messages(body).last().cloned().unwrap_or_default();
    if all.contains("<subagent-report") {
        return says(&["收到报告。"]);
    }
    if last.0 == "tool" {
        return says(&["派出去了"]);
    }
    let args = serde_json::json!({
        "command": "\"$LITEMIYU_BIN\" tool agent '看一眼教学' ; echo 退出=$?",
        "description": "Agent",
    });
    calls("shell", &args.to_string())
}

/// 子代理（默认预设下派的）：它的头一句前面也有那一块。
#[test]
fn a_subagent_gets_the_guide_too() {
    let session = Session::start(&served_by(agent_answer), &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派一个");
    session.press_enter();
    session.wait_done("收到报告。", "子代理的报告叫醒了会话");
    let bodies = CHILD_BODIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let first = bodies.first().expect("子会话发过请求");
    let said = first_user(first);
    assert_eq!(said.matches(GUIDE).count(), 1, "{said}");
    assert!(
        said.contains(&format!("{GUIDE}<memory folder=\"")),
        "{said}"
    );
}

/// 以前的会话（`old_files.rs` 的 `FILES`，开头没有这一块）接着说：日志里记下的开头照原样发，不补进去、不重写；那一块接在新的
/// 这一句前面（同升级以后补上新版本那一行）。
#[test]
fn an_old_session_keeps_its_recorded_opening() {
    let server = serve(vec![stream(says(&["在。"]))]);
    let home = Home::new(Some(&server.base_url));
    let old = crate::old_files::FILES;
    old.place(&home);
    let out = home.run(&["ask", "-s", old.id, "再看看😀"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let all = messages(&server.talks()[0]);
    let users: Vec<&String> = all
        .iter()
        .filter(|(role, _)| role == "user")
        .map(|(_, t)| t)
        .collect();
    assert!(
        users[0]
            .starts_with("The local machine runs Arch Linux.\nYou run in LiteMiyu 2026.12.1.\n")
            && users[0].contains(&format!(
                "{MODEL}<memory folder=\"/old/litemiyu/data/memory\">"
            ))
            && users[0].ends_with("写个计划")
            && !users[0].contains(GUIDE),
        "开头照原样：{}",
        users[0]
    );
    let now = users.last().expect("新的这一句");
    assert!(now.ends_with("再看看😀") && now.contains(GUIDE), "{now}");
}
