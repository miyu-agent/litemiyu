//! SY-1（2026-12-13 项目主人定）：请求里的系统提示只有 `prompt.md` 的原文（去掉末尾的空白）；没有 `prompt.md` 的不发 system
//! 那一条（SY-3）。全部功能、自己定义的预设、无功能，带用户身份、带技能、带 MCP 服务（交了说明的）、普通子代理，都一样；原来在
//! 系统提示里的那几样
//! （本机、版本、用户身份、技能列表、MCP 服务的说明、子代理的场所说明）在用户消息那一侧。

use crate::cli::{Home, Input, serve_by};
use crate::replies::{says, spawns};

/// 提示词（中文、表情，末尾带空行：系统提示里去掉末尾的空白）。
const PROMPT: &str = "你是小林的助手😀\n回答先给结论。\n\n";

/// 交了说明的假 MCP 服务（stdio）：一件工具 `echo`。
const MCP: &str = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"held","version":"1"},"instructions":"说明😀：用 echo。"}}\n' "$id" ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"Says it back.","inputSchema":{"type":"object","properties":{}}}]}}\n' "$id" ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
"#;

/// 假模型：主会话说「派子代理」的派一个；子代理、看到工具结果的说一句；说「等一等」的等 3 秒再说（MCP 服务这时列完工具）。
fn pick(body: &str) -> lm2_testkit::Reply {
    use lm2_testkit::{Piece, Reply};
    if body.contains(r#""role":"tool""#) || body.contains("子代理的任务") {
        return crate::cli::stream(says(&["好了。"]));
    }
    if body.contains("派子代理") {
        return crate::cli::stream(spawns(
            r#"{"description":"查一下","prompt":"子代理的任务😀"}"#,
        ));
    }
    if body.contains("等一等") {
        return Reply::stream(vec![
            Piece::Wait(std::time::Duration::from_secs(3)),
            Piece::Bytes(says(&["等完了。"]).into_bytes()),
        ]);
    }
    crate::cli::stream(says(&["好。"]))
}

/// 每一次请求的系统提示（没有 system 那一条的是 `None`）和全部用户消息连起来的字。
fn seen(bodies: &[String]) -> Vec<(Option<String>, String)> {
    bodies
        .iter()
        .map(|body| {
            let value: serde_json::Value = serde_json::from_str(body).expect("请求体是 JSON");
            let messages = value["messages"].as_array().expect("有消息");
            let system = messages
                .iter()
                .find(|m| m["role"] == "system")
                .map(|m| m["content"].as_str().unwrap_or_default().to_owned());
            let said = messages
                .iter()
                .filter(|m| m["role"] == "user")
                .filter_map(|m| m["content"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            (system, said)
        })
        .collect()
}

#[test]
fn the_system_prompt_is_prompt_md_in_every_preset_and_for_subagents() {
    use std::os::unix::fs::PermissionsExt as _;
    for prompt in [Some(PROMPT), None] {
        // 没有 `prompt.md` 的不发 system 那一条（SY-3：三种接口一样；另两种接口的见 `turn/body/tests.rs`）。
        let want = prompt.map(str::trim_end);
        let server = serve_by(pick);
        let home = Home::new(Some(&server.base_url));
        let script = home.home.join("held-mcp");
        std::fs::write(&script, MCP).expect("写得进");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("改得了");
        home.write_config(&format!(
            "{}\n[profile]\nname = \"小林😀\"\n\n[presets.mine]\nunlisted = \"on\"\n\n[presets.mine.features]\nenv-machine = false\nenv-harness = false\n\n\
             [presets.quiet]\nunlisted = \"on\"\n\n[presets.quiet.features]\nenv-profile = false\n\n[mcp.held]\ncommand = [\"/bin/sh\", \"{}\"]\n",
            crate::cli::config(&server.base_url),
            script.display()
        ));
        let config = home.data.join("config");
        if let Some(text) = prompt {
            std::fs::write(config.join("prompt.md"), text).expect("写得进");
        }
        let skill = config.join("skills/notes");
        std::fs::create_dir_all(&skill).expect("建得了");
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: notes\ndescription: \"记笔记😀\"\n---\n正文\n",
        )
        .expect("写得进");
        let ask = |args: &[&str]| {
            let out = home.run(args, Input::Null);
            assert_eq!(out.code, Some(0), "{args:?} {out:?}");
        };
        // 全部功能（带用户身份、技能；头一轮 MCP 服务还在列工具，第二轮工具面上有它）。
        ask(&["ask", "等一等"]);
        ask(&["ask", "-c", "再说"]);
        ask(&["ask", "--preset", "mine", "自己的预设"]);
        ask(&["ask", "--preset", "quiet", "不带身份"]);
        ask(&["ask", "--bare", "无功能"]);
        ask(&["ask", "派子代理"]);
        let bodies = server.requests();
        let all = seen(&bodies);
        let tooled: Vec<bool> = bodies
            .iter()
            .map(|b| b.contains("mcp__held__echo"))
            .collect();
        assert!(all.len() >= 8, "{}", all.len());
        for (system, said) in &all {
            assert_eq!(system.as_deref(), want, "{said}");
        }
        let find = |end: &str| {
            all.iter()
                .find(|(_, said)| said.ends_with(end))
                .map(|(_, said)| said.clone())
                .unwrap_or_else(|| panic!("没有以 {end} 结尾的请求"))
        };
        // 挪过去的几样在用户消息里。
        let first = find("等一等");
        assert!(
            first.starts_with("The local machine runs ")
                && first.contains("\nYou run in LiteMiyu ")
                && first.contains("<user>\nname: 小林😀\n</user>\n")
                && first.contains("- notes: 记笔记😀 ("),
            "{first}"
        );
        let second = find("再说");
        assert!(
            second.contains(
                "<mcp-instructions server=\"held\">\n说明😀：用 echo。\n</mcp-instructions>\n再说"
            ),
            "{tooled:?} {second}"
        );
        let mine = find("自己的预设");
        assert!(
            !mine.contains("The local machine runs") && !mine.contains("You run in LiteMiyu"),
            "{mine}"
        );
        assert!(!find("不带身份").contains("<user>"));
        assert_eq!(find("无功能"), "无功能", "无功能的什么都不加");
        let child = find("子代理的任务😀");
        assert!(
            child.contains("You are a subagent, started by another session")
                && !child.contains("<user>"),
            "{child}"
        );
    }
}
