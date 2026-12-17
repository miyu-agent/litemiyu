//! CT-10：随程序装的工具（`web`）放在程序文件旁边的 `tools/`，程序照自己的真实位置（解开符号链接）认它。照安装脚本装出来的
//! 样子（`bin/litemiyu` → `lib/litemiyu/current/litemiyu` → `releases/<版本>/litemiyu`，旁边 `tools/web`）和系统包的样子
//! （`usr/bin/litemiyu`，`usr/share/litemiyu/tools/web`）各摆一份，经命令的链接起 `ask --yes`，模型在 shell 里跑 `tool list`、
//! `tool web --help`：列得出、调得到；关掉开关（`features.web`，没写的读旧的 `features.skill-web`）的不列、调了答「没有这件命令」；
//! 项目的 tools 目录里放了同名的，以那一件为准，随程序装的那一件写明被盖住了。

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::{Home, Input, config, run, serve, stream};
use crate::replies::{calls, says};

/// 仓库里的工具原文。
const WEB: &str = include_str!("../../../../assets/tools/web");

/// `tool list` 里它那一行（`web --help` 的第一行）。
const LINE: &str = "web: Search the web and read web pages.\n";

/// 把这一次编的程序放到 `to`（同一个盘上的硬链接，链不了的拷一份）。
fn place_program(to: &Path) {
    std::fs::create_dir_all(to.parent().expect("有上一层")).expect("建得了");
    let from = env!("CARGO_BIN_EXE_litemiyu");
    if std::fs::hard_link(from, to).is_err() {
        std::fs::copy(from, to).expect("拷得了程序");
    }
}

/// 在 `dir` 放工具 `web`（0755，同安装脚本）。
fn place_tool(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).expect("建得了");
    std::fs::write(dir.join("web"), WEB).expect("写得进");
    std::fs::set_permissions(dir.join("web"), std::fs::Permissions::from_mode(0o755))
        .expect("改得了");
}

/// 经 `program` 起 `ask --yes`（环境同 [`Home::command`]，配置末尾接上 `more`），模型调一次 `shell` 跑 `command`；交回那次
/// `shell` 交给模型的结果。工作目录是项目根（放了 `.git`）。
fn shell_result(program: &Path, more: &str, command: &str) -> (Home, String) {
    let server = serve(vec![
        stream(calls(
            "shell",
            &serde_json::json!({"command": command, "description": "看工具"}).to_string(),
        )),
        stream(says(&["好了😀"])),
    ]);
    let home = Home::new(None);
    home.write_config(&format!("{}{more}", config(&server.base_url)));
    std::fs::write(home.work.join(".git"), "gitdir: /nonexistent\n").expect("写得进");
    let mut cmd = Command::new(program);
    cmd.args(["ask", "--yes", "看看工具"])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "zh_CN.UTF-8")
        .env("LITEMIYU_HOME", &home.data)
        .env("HOME", &home.home)
        .env("LITEMIYU_TEST_KEY", "sk-test")
        .env("LITEMIYU_CATALOG_UPDATE", "false")
        .current_dir(&home.work);
    let out = run(&mut cmd, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:?}");
    let body: serde_json::Value = serde_json::from_str(&talks[1]).expect("请求体是 JSON");
    let text = body["messages"]
        .as_array()
        .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
        .and_then(|m| m["content"].as_str())
        .expect("有 shell 的结果")
        .to_owned();
    (home, text)
}

/// 跑 `tool list` 和 `tool web --help`，各自的退出码另印一行。
const LOOK: &str =
    r#"B="$LITEMIYU_BIN"; "$B" tool list; echo "list=$?"; "$B" tool web --help; echo "help=$?""#;

/// 一个空的临时目录。
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("beside-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

#[test]
fn the_web_tool_beside_an_installed_program_is_listed_and_runs() {
    let root = scratch("script");
    let release = root.join("lib/litemiyu/releases/litemiyu-1-linux-x86_64");
    place_program(&release.join("litemiyu"));
    place_tool(&release.join("tools"));
    std::os::unix::fs::symlink(
        "releases/litemiyu-1-linux-x86_64",
        root.join("lib/litemiyu/current"),
    )
    .expect("链得了");
    std::fs::create_dir_all(root.join("bin")).expect("建得了");
    std::os::unix::fs::symlink(
        root.join("lib/litemiyu/current/litemiyu"),
        root.join("bin/litemiyu"),
    )
    .expect("链得了");
    let program = root.join("bin/litemiyu");
    let (_home, got) = shell_result(&program, "", LOOK);
    assert!(got.contains(&format!("{LINE}list=0\n")), "{got}");
    assert!(
        got.contains(
            "Search the web and read web pages.\n\nUsage: web search [-n COUNT] WORDS...\n"
        ),
        "{got}"
    );
    assert!(got.contains("help=0"), "{got}");
    // 全局开关关掉：不列，调了答没有这件命令、退出码 2。改名以前的键同样算。
    for more in [
        "\n[features]\nweb = false\n",
        "\n[features]\nskill-web = false\n",
    ] {
        let (_home, got) = shell_result(&program, more, LOOK);
        assert!(!got.contains("web:"), "{more}{got}");
        assert!(
            got.contains("list=0") && got.contains("help=2"),
            "{more}{got}"
        );
        assert!(got.contains(r#"has no command "web""#), "{more}{got}");
    }
    // 新键开着的，旧键关着也不算。
    let (_home, got) = shell_result(
        &program,
        "\n[features]\nweb = true\nskill-web = false\n",
        LOOK,
    );
    assert!(got.contains(LINE), "{got}");
    drop(std::fs::remove_dir_all(&root));
}

#[test]
fn the_web_tool_from_a_system_package_yields_to_a_project_tool_and_to_the_preset() {
    let root = scratch("package");
    let program = root.join("usr/bin/litemiyu");
    place_program(&program);
    let share = root.join("usr/share/litemiyu/tools");
    place_tool(&share);
    let (_home, got) = shell_result(&program, "", LOOK);
    assert!(got.contains(&format!("{LINE}list=0\n")), "{got}");
    // 预设里关掉 `web`（改名以前的 `skill-web` 读成它）：不列。
    let preset = "\n[sessions]\ndefault = \"noweb\"\n\n[presets.noweb]\nunlisted = \"on\"\n\n[presets.noweb.features]\nskill-web = false\n";
    let (_home, got) = shell_result(&program, preset, LOOK);
    assert!(!got.contains("web:") && got.contains("help=2"), "{got}");
    // 项目的 tools 目录里放了同名的：调的是它，随程序装的那一件排在最后，写明被盖住了。
    let mine = r#"mkdir -p .litemiyu/tools && printf '#!/bin/sh\necho 我的联网😀\necho "$*"\n' > .litemiyu/tools/web && chmod +x .litemiyu/tools/web && "$LITEMIYU_BIN" tool list && "$LITEMIYU_BIN" tool web 搜 一下"#;
    let (_home, got) = shell_result(&program, "", mine);
    let real = std::fs::canonicalize(share.join("web")).expect("在");
    assert!(
        got.contains(&format!(
            "web: 我的联网😀\nweb: not callable, a tool in a tools directory has the same name ({})\n",
            real.display()
        )),
        "{got}"
    );
    assert!(got.contains("我的联网😀\n搜 一下\n"), "{got}");
    drop(std::fs::remove_dir_all(&root));
}
