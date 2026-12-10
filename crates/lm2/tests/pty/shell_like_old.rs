//! `shell` 和旧程序对齐的几处（帮手四十五，2026-11-27）：有 bash 用 bash 跑（`--noprofile --norc`，命令原文不在命令行上），工具
//! 说明照它写；参数照旧程序的 serde 读（`description` 必填）；工作目录没了照实说；firefox 截图写相对路径时接一句提醒。期望的字照
//! 发行版 2026.11.2 回给模型的写（帮手四十五的对照脚本 `probe_shell_args.py`、`probe_nobash.py`、`probe_nocwd.py`，帮手四十二的
//! `tools_batch.py` 的 `shell` 组）。没有 bash 的系统上用 `sh`、说明写 `sh` 的那一支由 `tools/shell/program.rs` 的单元测试和
//! `probe_nobash.py`（bwrap 里把 bash 挡掉）管着。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};

/// 这台机器上有 bash（同程序找的两处：`PATH` 里的、`/bin/bash`）。
fn has_bash() -> bool {
    std::path::Path::new("/bin/bash").is_file() || std::path::Path::new("/usr/bin/bash").is_file()
}

/// 一次 `ask`：模型依次调 `replies` 里的几次 `shell`，交回第二次请求里每一条工具结果。
fn results(home: &Home, args: &[&str], replies: &[&str]) -> Vec<String> {
    let mut queue: Vec<_> = replies.iter().map(|r| stream(calls("shell", r))).collect();
    queue.push(stream(says(&["好。"])));
    let server = serve(queue);
    home.write_config(&crate::cli::config(&server.base_url));
    let out = home.run(args, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    let last: serde_json::Value =
        serde_json::from_str(talks.last().expect("有请求")).expect("JSON");
    last["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .filter(|m| m["role"] == "tool")
        .filter_map(|m| m["content"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn commands_run_in_bash_and_the_description_says_so() {
    if !has_bash() {
        return;
    }
    let server = serve(vec![
        stream(calls(
            "shell",
            r#"{"command":"[[ 1 == 1 ]] && echo bashism; set -o | grep -E '^posix'; echo \"[${LITEMIYU_COMMAND:-unset}]\"","description":"T"}"#,
        )),
        stream(says(&["好。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "--yes", "go"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert!(
        talks[0].contains("Execute a command with bash and return its output."),
        "{}",
        talks[0]
    );
    assert!(
        talks[1].contains(r#""content":"bashism\nposix          \toff\n[unset]\n""#),
        "bash 的写法认得、不是 POSIX 模式、看不到放命令的变量：{}",
        talks[1]
    );
}

#[test]
fn the_description_is_required_and_a_bad_timeout_is_refused() {
    let home = Home::new(None);
    let got = results(
        &home,
        &["ask", "--yes", "go"],
        &[
            r#"{"command":"touch RAN"}"#,
            r#"{"command":"touch RAN2","description":"T","timeout":"abc"}"#,
            r#"{"command":"echo ok","description":"T","timeout":"200"}"#,
        ],
    );
    assert_eq!(
        got,
        [
            "Bad arguments: missing field `description` at line 1 column 23.\n",
            "Bad arguments: invalid type: string \\u0022abc\\u0022, expected u64 at line 1 column 57.\n",
            "ok\n",
        ]
    );
    assert!(
        !home.work.join("RAN").exists() && !home.work.join("RAN2").exists(),
        "没跑"
    );
}

#[test]
fn a_working_directory_that_is_gone_is_said_plainly() {
    let home = Home::new(None);
    let gone = home.work.join("gone");
    std::fs::create_dir_all(&gone).expect("建得了");
    let gone_text = gone.display().to_string();
    let got = results(
        &home,
        &["ask", "--yes", "-C", &gone_text, "go"],
        &[
            r#"{"command":"cd .. && rm -r gone","description":"rm"}"#,
            r#"{"command":"echo x","description":"x"}"#,
        ],
    );
    assert_eq!(
        got[1],
        format!(
            "The working directory {gone_text} no longer exists, so no command can run here. The person can switch this session to another working directory.\n"
        )
    );
}

#[test]
fn a_relative_firefox_screenshot_gets_a_hint() {
    use std::os::unix::fs::PermissionsExt as _;
    // 假的 firefox（只回一句），不起真的浏览器。
    let home = Home::new(None);
    let bin = home.home.join("bin");
    std::fs::create_dir_all(&bin).expect("建得了");
    let fake = bin.join("firefox");
    std::fs::write(&fake, "#!/bin/sh\necho fake firefox \"$@\"\n").expect("写得进");
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    let mut queue = vec![
        stream(calls(
            "shell",
            r#"{"command":"firefox --screenshot shot.png","description":"T"}"#,
        )),
        stream(calls(
            "shell",
            r#"{"command":"firefox --screenshot \"$PWD/shot.png\"","description":"T"}"#,
        )),
    ];
    queue.push(stream(says(&["好。"])));
    let server = serve(queue);
    home.write_config(&crate::cli::config(&server.base_url));
    let mut command = home.command(&["ask", "--yes", "go"]);
    command.env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    let hint = r#"Firefox switches to / before it writes --screenshot, so a relative path is dropped without an error. An absolute path such as \"$PWD/shot.png\" works.\n"#;
    assert!(
        talks[1].contains(&format!(
            r#""content":"fake firefox --screenshot shot.png\n{hint}""#
        )),
        "{}",
        talks[1]
    );
    assert_eq!(
        talks[2].matches(hint).count(),
        1,
        "绝对路径的不接：{}",
        talks[2]
    );
}
