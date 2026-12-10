//! WS-2b：随程序带的技能（`web`）放在程序文件旁边，程序照自己的真实位置（解开符号链接）认它。照安装脚本装出来的样子
//! （`bin/litemiyu` → `lib/litemiyu/current/litemiyu` → `releases/<版本>/litemiyu`，旁边 `skills/web/`，`SKILL.md` 里的 `{dir}`
//! 换成那里的真实路径）和系统包的样子（`usr/bin/litemiyu`，`usr/share/litemiyu/skills/web/`）各摆一份，经命令的链接起 `ask`：
//! 假模型收到的系统提示里技能清单有 `web` 那一行，路径是程序旁边的那一份。`{dir}` 没换过的（只解开了发行包）不列。

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::{Home, Input, run, serve, stream};
use crate::replies::says;

/// 仓库里的技能原文。
const SKILL: &str = include_str!("../../../../assets/skills/web/SKILL.md");

/// 技能清单里 `web` 那一行（同 `assets/skills/web/SKILL.md` 的 `description`）。
const WEB: &str = "- web: Search the web and read web pages (联网搜索、读网页).";

/// 把这一次编的程序放到 `to`（同一个盘上的硬链接，链不了的拷一份）。
fn place_program(to: &Path) {
    std::fs::create_dir_all(to.parent().expect("有上一层")).expect("建得了");
    let from = env!("CARGO_BIN_EXE_litemiyu");
    if std::fs::hard_link(from, to).is_err() {
        std::fs::copy(from, to).expect("拷得了程序");
    }
}

/// 在 `dir` 放技能 `web` 的三个文件；`fill` 的把 `SKILL.md` 里的 `{dir}` 换成 `dir` 的真实路径（同安装脚本）。
fn place_skill(dir: &Path, fill: bool) {
    std::fs::create_dir_all(dir).expect("建得了");
    let real = std::fs::canonicalize(dir).expect("在");
    let text = match fill {
        true => SKILL.replace("{dir}", &real.display().to_string()),
        false => SKILL.to_owned(),
    };
    std::fs::write(dir.join("SKILL.md"), text).expect("写得进");
    for name in ["web-search.sh", "web-fetch.sh"] {
        std::fs::write(dir.join(name), "#!/bin/sh\n").expect("写得进");
    }
}

/// 经 `program` 起 `ask 你好`（环境同 [`Home::command`]），交回假模型收到的头一次请求的系统提示。
fn system_prompt(program: &Path) -> String {
    let server = serve(vec![stream(says(&["好"])), stream(says(&["标题"]))]);
    let home = Home::new(Some(&server.base_url));
    let mut command = Command::new(program);
    command
        .args(["ask", "你好"])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "zh_CN.UTF-8")
        .env("LITEMIYU_HOME", &home.data)
        .env("HOME", &home.home)
        .env("LITEMIYU_TEST_KEY", "sk-test")
        .env("LITEMIYU_CATALOG_UPDATE", "false")
        .current_dir(&home.work);
    let out = run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let body: serde_json::Value = serde_json::from_str(&server.talks()[0]).expect("请求体是 JSON");
    body["messages"][0]["content"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// 一个空的临时目录。
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("beside-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

#[test]
fn the_web_skill_beside_an_installed_program_reaches_the_model() {
    let root = scratch("script");
    let release = root.join("lib/litemiyu/releases/litemiyu-1-linux-x86_64");
    place_program(&release.join("litemiyu"));
    place_skill(&release.join("skills/web"), true);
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
    let system = system_prompt(&root.join("bin/litemiyu"));
    let file = std::fs::canonicalize(release.join("skills/web/SKILL.md")).expect("在");
    assert!(
        system.contains(&format!("{WEB} ({})", file.display())),
        "{system}"
    );
    drop(std::fs::remove_dir_all(&root));
}

#[test]
fn the_web_skill_from_a_system_package_reaches_the_model_and_an_unfilled_one_does_not() {
    let root = scratch("package");
    place_program(&root.join("usr/bin/litemiyu"));
    let share = root.join("usr/share/litemiyu/skills/web");
    place_skill(&share, true);
    let system = system_prompt(&root.join("usr/bin/litemiyu"));
    let file = std::fs::canonicalize(share.join("SKILL.md")).expect("在");
    assert!(
        system.contains(&format!("{WEB} ({})", file.display())),
        "{system}"
    );
    // 只解开了发行包、`{dir}` 没换过的：不列，正文里的路径是错的。
    place_skill(&share, false);
    let system = system_prompt(&root.join("usr/bin/litemiyu"));
    assert!(!system.contains("- web:"), "{system}");
    drop(std::fs::remove_dir_all(&root));
}
