//! 经命令调的工具（CT-9b，项目主人试用后的反馈）：相对路径照 shell 里 `cd` 到的目录算，不照会话的工作目录；原生的 `view`、
//! `schedule_wakeup` 不做成命令；必填的参数没写的算用法错（退出码 2）。

use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

/// 跑一遍 `ask --yes`：模型调一次 `shell` 跑 `command`，再说一句；交回第二次请求（带着那次 `shell` 的结果）。
fn walk(home: &Home, command: &str) -> String {
    let server = serve(vec![
        stream(calls(
            "shell",
            &serde_json::json!({"command": command, "description": "Try"}).to_string(),
        )),
        stream(says(&["好了"])),
    ]);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = [\"text\", \"image\"]\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let out = home.run(&["ask", "--yes", "试一下"], crate::cli::Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:?}");
    talks[1].clone()
}

/// `cd` 到子目录（中文、带空格）以后 `apply_patch` 写相对路径：新文件落在子目录里，改的也是子目录里的那一份；会话的工作目录里
/// 什么都没多。
#[test]
fn a_relative_path_is_taken_from_where_the_shell_has_cd_to() {
    let home = Home::new(None);
    let deep = home.work.join("sub").join("中文 目录");
    std::fs::create_dir_all(&deep).expect("建得了");
    std::fs::write(deep.join("旧.txt"), "一\r\n二😀\r\n").expect("写得进");
    std::fs::write(home.work.join("旧.txt"), "顶上的\n").expect("写得进");
    let command = "cd 'sub/中文 目录' && \"$LITEMIYU_BIN\" tool apply_patch <<'PATCH'\n\
*** Begin Patch\n\
*** Add File: 笔记.txt\n\
+你好😀\n\
*** Update File: 旧.txt\n\
@@\n\
\x20一\n\
-二😀\n\
+贰😀\n\
*** End Patch\n\
PATCH\n\
echo \"exit=$?\"";
    let second = walk(&home, command);
    assert!(second.contains("exit=0"), "{second}");
    assert_eq!(
        std::fs::read_to_string(deep.join("笔记.txt")).expect("落在子目录里"),
        "你好😀\n"
    );
    assert_eq!(
        std::fs::read(deep.join("旧.txt")).expect("在"),
        "一\r\n贰😀\r\n".as_bytes(),
        "改的是子目录里的那一份，CRLF 照旧"
    );
    assert!(!home.work.join("笔记.txt").exists(), "会话的工作目录里没多");
    assert_eq!(
        std::fs::read_to_string(home.work.join("旧.txt")).expect("在"),
        "顶上的\n"
    );
}

/// `tool list` 里没有原生的 `view`、`schedule_wakeup`，经命令调回它们是直接调用的工具（CT-13，原来回「没有这件命令」）、退出码 2；
/// `send_message` 缺了必填的参数也是退出码 2（`--json-args` 交的整份同样查）。`jobs` 的 `action` CT-13 起不是必填（没写的是列出），
/// 从这里挪到 `tool_forms.rs`。
#[test]
fn native_tools_are_not_commands_and_a_missing_required_parameter_is_a_usage_error() {
    let home = Home::new(None);
    std::fs::write(home.work.join("x.txt"), "字\n").expect("写得进");
    let command = r#"B="$LITEMIYU_BIN"; "$B" tool list; "$B" tool view --path x.txt 2>&1; echo "view=$?"; "$B" tool schedule_wakeup --delay_seconds 1 --prompt hi 2>&1; echo "wake=$?"; "$B" tool send_message --message hi 2>&1; echo "send=$?"; "$B" tool send_message --json-args '{"message":"hi"}' 2>&1; echo "whole=$?""#;
    let second = walk(&home, command);
    for gone in ["view: ", "schedule_wakeup: "] {
        assert!(!second.contains(&format!("\\n{gone}")), "{gone}: {second}");
    }
    assert!(second.contains("history: "), "{second}");
    for name in ["view", "schedule_wakeup"] {
        assert!(
            second.contains(&format!(
                r#"\"{name}\" is a tool called directly, not a command of \"$LITEMIYU_BIN\" tool. Run \"$LITEMIYU_BIN\" tool list"#
            )),
            "{name}: {second}"
        );
    }
    assert!(
        second.contains("--to is required for send_message."),
        "{second}"
    );
    for code in ["view=2", "wake=2", "send=2", "whole=2"] {
        assert!(second.contains(code), "{code}: {second}");
    }
}
