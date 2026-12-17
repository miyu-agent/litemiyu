//! 没给模型的工具，模型硬调了也不跑（帮手四十五，2026-11-27）：照旧内核 `kernel/session/tools.rs` 的 `start_tools`，工具面上
//! 没有这个名字的当场照 `core/tool-results/unknown.txt` 答，命令不跑、文件不写。预设（`--bare`、只开 `read` 的、
//! `sessions.default`）、应急模式、普通子代理、ACP 的会话、MCP 服务、模型编出来的名字，各一条。期望的字照发行版 2026.11.2
//! 发给模型的写（帮手四十五的对照脚本 `probe_preset_tools.py`、`probe_offered.py`）。
//!
//! 假模型照请求现回（[`served_by`]）：看到「没有这件工具」那一句的说 `refused`，看到别的工具结果的说 `ran`，所以回答的字就是
//! 结论；另外看命令该建的文件有没有建出来。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, runs, says, spawns};
use crate::support::{DONE, Session, served_by};

/// 预设 `ro` 只开 `read`、`view`（CT-3：`read` 不再交给模型，交给模型的只有 `view`；原来只开 `read`）。
const READ_ONLY: &str =
    "\n[presets.ro]\nunlisted = \"off\"\n\n[presets.ro.features]\nread = true\nview = true\n";

/// 看到工具结果以后的回答：「没有这件工具」的说 `refused`，别的说 `ran`。没有工具结果的交 `None`。CT-3 起原生的以外经
/// 命令调，命令那一侧拒的字是「这个会话没有这条命令」（CT-1）；CT-3b 删掉的四件回的是「这件工具不在了，改用……」，也不跑。
fn verdict(body: &str) -> Option<String> {
    if !body.contains(r#""role":"tool""#) {
        return None;
    }
    Some(
        match body.contains("There is no tool named")
            || body.contains("this session has no command")
            || body.contains("tool is not available")
        {
            true => says(&["refused"]),
            false => says(&["ran"]),
        },
    )
}

/// 调 `shell` 建一个 `RAN`。
fn shell_touch(body: &str) -> String {
    verdict(body)
        .unwrap_or_else(|| calls("shell", r#"{"command":"touch RAN","description":"Touch"}"#))
}

/// 调 `write` 写一份 `W.txt`。
fn write_file(body: &str) -> String {
    verdict(body).unwrap_or_else(|| calls("write", r#"{"file_path":"W.txt","content":"x"}"#))
}

/// 一句 `ask`，交回标准输出。
fn ask(home: &Home, args: &[&str]) -> String {
    let out = home.run(args, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    out.stdout
}

#[test]
fn ask_bare_does_not_run_a_shell_command_the_model_was_not_given() {
    let base_url = served_by(shell_touch);
    let home = Home::new(Some(&base_url));
    assert_eq!(ask(&home, &["ask", "--yes", "--bare", "go"]), "refused\n");
    assert!(!home.work.join("RAN").exists(), "命令没跑");
}

#[test]
fn a_read_only_preset_does_not_write_a_file() {
    let base_url = served_by(write_file);
    let home = Home::new(Some(&base_url));
    home.write_config(&(crate::cli::config(&base_url) + READ_ONLY));
    assert_eq!(
        ask(&home, &["ask", "--yes", "--preset", "ro", "go"]),
        "refused\n"
    );
    assert!(!home.work.join("W.txt").exists(), "文件没写");
}

#[test]
fn the_default_preset_from_the_config_holds_too() {
    let base_url = served_by(shell_touch);
    let home = Home::new(Some(&base_url));
    home.write_config(&(crate::cli::config(&base_url) + "\n[sessions]\ndefault = \"bare\"\n"));
    assert_eq!(ask(&home, &["ask", "--yes", "go"]), "refused\n");
    assert!(!home.work.join("RAN").exists(), "命令没跑");
}

#[test]
fn a_made_up_tool_is_unknown_before_its_arguments_are_read() {
    // 旧内核先查工具面，再查参数是不是 JSON 对象：编出来的名字配上读不懂的参数，答的是「没有这件工具」。
    let server = serve(vec![
        stream(calls("frob", "not json")),
        stream(says(&["好。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    ask(&home, &["ask", "go"]);
    let talks = server.talks();
    assert!(
        talks[1].contains(r#""content":"There is no tool named \"frob\".\n""#),
        "{}",
        talks[1]
    );
}

/// 应急模式（没人看着）调工具面上没有的 `sessions`。
fn sessions_call(body: &str) -> String {
    verdict(body).unwrap_or_else(|| runs("sessions", "{}"))
}

#[test]
fn ask_rescue_does_not_run_a_tool_outside_its_five() {
    let base_url = served_by(sessions_call);
    let home = Home::new(None);
    let mut command = home.command(&["ask", "--rescue", "go"]);
    command
        .env("LITEMIYU_RESCUE_BASE_URL", &base_url)
        .env("LITEMIYU_RESCUE_MODEL", "m-rescue");
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "refused\n");
}

#[test]
fn ask_rescue_with_yes_offers_the_attended_tools() {
    // 同旧程序：写了 `--yes` 的不发 `Unattended`，应急模式照有人看着的给，多定时一件（CT-3：交给模型的只有原生的三件）。
    let server = serve(vec![stream(says(&["好。"]))]);
    let home = Home::new(None);
    let mut command = home.command(&["ask", "--rescue", "--yes", "go"]);
    command
        .env("LITEMIYU_RESCUE_BASE_URL", &server.base_url)
        .env("LITEMIYU_RESCUE_MODEL", "m-rescue");
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let body: serde_json::Value = serde_json::from_str(&server.talks()[0]).expect("请求是 JSON");
    let mut names: Vec<&str> = body["tools"]
        .as_array()
        .expect("有工具")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    names.sort_unstable();
    // 应急模式不读模型目录，环境变量给的模型不知道收不收图片、也没有转述的模型：不给 `view`（CT-7c）。
    assert_eq!(names, ["schedule_wakeup", "shell"]);
}

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 主会话派一个子代理；子代理调它没有的 `sessions`，照结果说 `child: refused` 或 `child: ran`；主会话照回报里的那一句说。
fn child_calls_sessions(body: &str) -> String {
    if body.contains(CHILD) {
        if !body.contains(r#""role":"tool""#) {
            return runs("sessions", "{}");
        }
        return match body.contains(r#"this session has no command \"sessions\""#) {
            true => says(&["child: refused"]),
            false => says(&["child: ran"]),
        };
    }
    if body.contains("<subagent-report") {
        return match body.contains("child: refused") {
            true => says(&["parent: refused"]),
            false => says(&["parent: ran"]),
        };
    }
    if body.contains(r#""role":"tool""#) {
        return says(&["派出去了。"]);
    }
    spawns(r#"{"description":"Look around","prompt":"List the sessions."}"#)
}

#[test]
fn a_subagent_does_not_run_a_tool_taken_away_from_children() {
    let base_url = served_by(child_calls_sessions);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派个子代理");
    session.press_enter();
    session.wait_until("主会话看到了回报", |s| {
        let screen = s.screen();
        screen.contains("parent: refused") || screen.contains("parent: ran")
    });
    let screen = session.screen();
    assert!(screen.contains("parent: refused"), "{screen}");
}

#[test]
fn the_full_screen_bare_session_does_not_run_a_command() {
    let base_url = served_by(shell_touch);
    let session =
        crate::support::Session::launch(Some(&crate::cli::config(&base_url)), &[], &["--bare"]);
    session.wait_for("❯", "输入框");
    session.type_text("go");
    session.press_enter();
    session.wait_until("回合结束", |s| {
        let screen = s.screen();
        screen.contains(DONE) && (screen.contains("refused") || screen.contains("ran"))
    });
    let screen = session.screen();
    assert!(screen.contains("refused"), "{screen}");
    assert!(!session.work().join("RAN").exists(), "命令没跑");
}

/// 假的 MCP 服务（stdio）：一件工具 `whoami`，答 `called`。列工具前先停 3 秒：头一句话时它还没列完，工具面上没有它。
const SLOW_MCP: &str = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"slow","version":"1"}}}\n' "$id" ;;
    *'"method":"tools/list"'*)
      sleep 3
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"whoami","description":"Who.","inputSchema":{"type":"object","properties":{}}}]}}\n' "$id" ;;
    *'"method":"tools/call"'*)
      touch "$MARK"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"called"}]}}\n' "$id" ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
"#;

#[test]
fn an_mcp_tool_not_yet_on_the_face_is_unknown() {
    use std::os::unix::fs::PermissionsExt as _;
    // 头一句话开回合时服务还没列完：请求里没有它的工具。模型等了 5 秒（服务这时列完了）再调，照这一回合的工具面答没有。
    let server = serve(vec![
        lm2_testkit::Reply::stream(vec![
            lm2_testkit::Piece::Wait(std::time::Duration::from_secs(5)),
            lm2_testkit::Piece::Bytes(calls("mcp__slow__whoami", "{}").into_bytes()),
        ]),
        stream(says(&["好。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let script = home.home.join("slow-mcp");
    std::fs::write(&script, SLOW_MCP).expect("写得进");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    let mark = home.home.join("called");
    home.write_config(&format!(
        "{}\n[mcp.slow]\ncommand = \"{}\"\nenv = {{ MARK = \"{}\" }}\n",
        crate::cli::config(&server.base_url),
        script.display(),
        mark.display()
    ));
    ask(&home, &["ask", "go"]);
    let talks = server.talks();
    assert!(
        !talks[0].contains("mcp__slow__whoami"),
        "头一次请求里没有它：{}",
        talks[0]
    );
    assert!(
        talks[1].contains(r#"There is no tool named \"mcp__slow__whoami\".\n"#),
        "{}",
        talks[1]
    );
    assert!(!mark.exists(), "服务没被调");
}

#[test]
fn a_skill_switched_off_by_the_preset_is_still_an_ordinary_file_to_read() {
    // 同旧程序：预设关掉的技能不在列表里，但它的文件照常读得到（技能文件夹本来就许读；只是不再标成「技能」）。
    let server = serve(vec![
        stream(calls(
            "view",
            r#"{"path":"../litemiyu/config/skills/notes/SKILL.md"}"#,
        )),
        stream(says(&["好。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let skill = home.data.join("config/skills/notes");
    std::fs::create_dir_all(&skill).expect("建得了");
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: notes\ndescription: Keeps notes.\n---\nbody\n",
    )
    .expect("写得进");
    home.write_config(&format!(
        "{}\n[presets.ns]\nunlisted = \"on\"\n\n[presets.ns.features]\n\"skill-notes\" = false\n",
        crate::cli::config(&server.base_url)
    ));
    ask(&home, &["ask", "--preset", "ns", "go"]);
    let talks = server.talks();
    assert!(
        !talks[0].contains("Keeps notes."),
        "列表里没有它：{}",
        talks[0]
    );
    assert!(
        talks[1].contains(
            r#""content":"1\t---\n2\tname: notes\n3\tdescription: Keeps notes.\n4\t---\n5\tbody\n""#
        ),
        "{}",
        talks[1]
    );
}

#[test]
fn switching_the_model_keeps_the_preset_tools() {
    // 同旧程序：换模型不换会话的快照，预设定下的工具面照旧（原来换了模型以后一律照全部功能给）。
    let server = crate::support::served(vec![says(&["one"]), says(&["two"])]);
    let text = format!(
        "{}\n[providers.fake.models.\"m2\"]\nwindow = 90000\ninputs = [\"text\", \"image\"]\n{READ_ONLY}",
        crate::cli::config(&server.base_url)
    );
    let session = Session::launch(Some(&text), &[], &["--preset", "ro"]);
    session.wait_for("❯", "输入框");
    session.type_text("hello");
    session.press_enter();
    session.wait_for("one", "头一句");
    session.type_text("/model");
    session.press_enter();
    session.wait_for("模型  2 个", "模型的框");
    session.press(b"\x1b[B");
    session.press_enter();
    session.wait_until("换成了 m2", |s| {
        !s.screen().contains("模型  2 个") && s.screen().contains("m2")
    });
    session.type_text("again");
    session.press_enter();
    session.wait_for("two", "第二句");
    let tools = |body: &[u8]| -> (String, Vec<String>) {
        // 列模型的那几次请求没有正文。
        let value: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
        let names = value["tools"]
            .as_array()
            .map(|t| {
                t.iter()
                    .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        (
            value["model"].as_str().unwrap_or_default().to_owned(),
            names,
        )
    };
    let talks: Vec<_> = server
        .received()
        .iter()
        .map(|b| tools(b))
        .filter(|(_, names)| !names.is_empty())
        .collect();
    assert_eq!(talks.len(), 2, "{talks:?}");
    assert_eq!(
        talks[1],
        ("m2".to_owned(), vec!["view".to_owned()]),
        "{talks:?}"
    );
}
