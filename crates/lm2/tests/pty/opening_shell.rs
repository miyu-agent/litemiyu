//! 首次引导最后一步「shell 集成」（2026-11-30 项目主人定，帮手一百零五）：选择预设后面、完成前面；光标默认停在「跳过」，一路
//! 回车的人不改 shell 的配置；选安装的走 `shellhook install` 同一条路，说装到了哪个文件；已经装过的、bash 低于 4.4 的、认不出的
//! shell、shell 集成请来的配置引导都不出现这一步。
//!
//! 家目录、`ZDOTDIR`、数据根都在这一次的临时目录里，`SHELL` 指那里面的假程序：不碰真的 `~/.zshrc`、`~/.bashrc`。key 是假的，不说话。

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::support::{Options, Session};

const DOWN: &[u8] = b"\x1b[B";
const UP: &[u8] = b"\x1b[A";
const ESC: &[u8] = b"\x1b";

/// 说明的开头（`resources/tui/settings/zh.json` 的 `opening.shell.sub`）。
const SUB: &str = "无缝集成后可以在终端直接和 AI 对话";

/// 配好了一家（假地址）。
const CONFIGURED: &str = "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n\
                          [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n";

/// 人原来的 `.zshrc`：中文、表情结尾，没有换行。
const ORIGINAL: &str = "alias 看看='ls -la' # 原来的一行 🐚";

/// 这一次的家目录。
fn home_of(session: &Session) -> PathBuf {
    session.data().parent().expect("在临时目录里").join("home")
}

/// 在家目录下放一个假的 `name`（`SHELL` 指着它）：问 bash 版本时答 `answer`。
fn fake_shell(home: &Path, name: &str, answer: &str) -> PathBuf {
    let dir = home.join("假的 shell 🐚");
    std::fs::create_dir_all(&dir).expect("建得了目录");
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\necho '{answer}'\n")).expect("写得进");
    let mut permissions = std::fs::metadata(&path).expect("在").permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    std::fs::set_permissions(&path, permissions).expect("改得了权限");
    path
}

/// 第一次运行（开头没走完：记号在）、配置写好；照 `shell`（`SHELL` 指的假程序名、问版本的回答）重新起来，`ZDOTDIR` 指家目录下的
/// `zdot`，那里先放好 [`ORIGINAL`]；从头走到选择预设那一步，在「使用默认预设」上回车。
fn past_the_preset(shell: Option<(&str, &str)>, args: &[&str]) -> (Session, Session) {
    past_the_preset_with(shell, args, ORIGINAL, &[])
}

/// 同 [`past_the_preset`]：`.zshrc` 先放好 `zshrc`，另加几个环境变量（`more`）。
fn past_the_preset_with(
    shell: Option<(&str, &str)>,
    args: &[&str],
    zshrc: &str,
    more: &[(String, OsString)],
) -> (Session, Session) {
    let first = Session::launch(None, &[], &[]);
    first.wait_for("你喜欢的操作方式", "开头第一屏");
    let paths = crate::support::paths::Paths::under(first.data());
    std::fs::write(paths.config_file(), CONFIGURED).expect("写得进");
    first.press(ESC);
    assert!(first.wait_exit());
    let home = home_of(&first);
    let zdot = home.join("zdot");
    std::fs::create_dir_all(&zdot).expect("建得了目录");
    std::fs::write(zdot.join(".zshrc"), zshrc).expect("写得进");
    std::fs::write(home.join(".bashrc"), ORIGINAL).expect("写得进");
    let mut more_env: Vec<(String, OsString)> = vec![("ZDOTDIR".into(), zdot.into_os_string())];
    more_env.extend(more.iter().cloned());
    if let Some((name, answer)) = shell {
        more_env.push((
            "SHELL".into(),
            fake_shell(&home, name, answer).into_os_string(),
        ));
    }
    let options = Options {
        more_env,
        ..Options::default()
    };
    let again = first.another_with(args, &options);
    again.wait_for("你喜欢的操作方式", "记号在：还在开头，第一步是操作方式");
    again.press_enter();
    again.wait_for("你看到的是图标", "图标");
    again.press_enter();
    again.wait_for("已配置：fake/m1", "接模型");
    again.press_enter();
    again.wait_for("提示词是每次对话开头交给 AI", "AI 提示词");
    again.press(DOWN);
    again.press_enter();
    again.wait_for("用户身份告诉 AI 你是谁", "用户身份");
    for _ in 0..3 {
        again.press(DOWN);
    }
    again.press_enter();
    again.wait_for("预设决定 AI 可以使用的功能", "选择预设");
    again.press_enter();
    (first, again)
}

/// 光标（`❯`）停着的那一行。
fn pointed(session: &Session) -> Option<String> {
    session
        .screen()
        .lines()
        .find(|l| l.contains('❯'))
        .map(str::to_string)
}

fn zshrc(session: &Session) -> String {
    std::fs::read_to_string(home_of(session).join("zdot").join(".zshrc")).expect("在")
}

#[test]
fn enter_all_the_way_skips_and_leaves_the_startup_file_alone() {
    let (_first, session) = past_the_preset(Some(("zsh", "")), &[]);
    session.wait_for(SUB, "shell 集成那一步");
    session.wait_for("~/zdot/.zshrc", "「安装到 zsh」那一行后面写出要改的文件");
    session.wait_for("安装到 zsh", "第一项");
    session.wait_for("◉ shell 集成", "进度那一行多一步");
    session.wait_until("光标默认停在「跳过」", |s| {
        pointed(s).is_some_and(|l| l.contains("跳过"))
    });
    session.shot("opening-shell-arrive-zh");
    // Esc 回到选择预设，再回车回到这一步。
    session.press(ESC);
    session.wait_until("回到选择预设", |s| !s.screen().contains(SUB));
    session.wait_for("预设决定 AI 可以使用的功能", "选择预设");
    session.press_enter();
    session.wait_for(SUB, "又到 shell 集成那一步");
    session.press_enter();
    session.wait_for("按 Enter 开始对话", "跳过以后到完成那一屏");
    assert_eq!(zshrc(&session), ORIGINAL, "跳过：一个字节都不变");
}

#[test]
fn installing_writes_the_hook_and_a_second_opening_does_not_ask_again() {
    let (_first, session) = past_the_preset(Some(("zsh", "")), &[]);
    session.wait_for("安装到 zsh", "shell 集成那一步");
    session.press(UP);
    session.wait_until("光标挪到「安装到 zsh」", |s| {
        pointed(s).is_some_and(|l| l.contains("安装到 zsh"))
    });
    session.press_enter();
    session.wait_for(
        "shell 集成已安装到",
        "照 shellhook install 的原话说装到了哪",
    );
    // 路径照这一步的说明写成 `~`（2026-11-30 帮手一百零五再续：原来是绝对路径，长了在中间断行）。
    session.wait_for(
        "shell 集成已安装到 ~/zdot/.zshrc，在新打开的 zsh 中生效",
        "装到的文件写成 ~",
    );
    session.wait_for("下一步 →", "两项换成下一步");
    session.shot("opening-shell-installed-zh");
    let written = zshrc(&session);
    assert!(written.starts_with(ORIGINAL), "原来的留着：{written}");
    assert!(
        written.contains("# >>> litemiyu shellhook >>>"),
        "{written}"
    );
    assert!(
        written.contains("shellhook script --shell zsh"),
        "{written}"
    );
    session.press_enter();
    session.wait_for("按 Enter 开始对话", "完成那一屏");
    session.press_enter();
    session.wait_for("❯", "进了对话");
    session.press(b"\x04");
    assert!(session.wait_exit(), "Ctrl+D 退出");
    // 重走开头（放回记号）：已经装过的不出现这一步，进度那一行也没有它；预设那一步回车直接到完成。
    let paths = crate::support::paths::Paths::under(session.data());
    std::fs::write(paths.state.join("opening"), "").expect("写得进");
    let options = Options {
        more_env: vec![
            (
                "ZDOTDIR".into(),
                home_of(&session).join("zdot").into_os_string(),
            ),
            (
                "SHELL".into(),
                home_of(&session)
                    .join("假的 shell 🐚")
                    .join("zsh")
                    .into_os_string(),
            ),
        ],
        ..Options::default()
    };
    let third = session.another_with(&[], &options);
    third.wait_for("你喜欢的操作方式", "又进了开头");
    assert!(!third.screen().contains("shell 集成"), "{}", third.screen());
    assert_eq!(zshrc(&third), written, "没有重复装");
}

#[test]
fn a_too_old_bash_or_an_unknown_shell_has_no_such_step() {
    for (shell, what) in [
        (Some(("bash", "3 2 57")), "bash 3.2"),
        (None, "SHELL 是 /bin/sh"),
    ] {
        let (_first, session) = past_the_preset(shell, &[]);
        session.wait_for("按 Enter 开始对话", "选择预设以后直接到完成那一屏");
        let frames = session.frames_since(0).join("\n");
        assert!(!frames.contains(SUB), "{what}：没有这一步");
        assert!(!frames.contains("shell 集成"), "{what}：进度那一行也没有");
        let bashrc = std::fs::read_to_string(home_of(&session).join(".bashrc")).expect("在");
        assert_eq!(bashrc, ORIGINAL, "{what}：.bashrc 一个字节都不变");
        assert_eq!(zshrc(&session), ORIGINAL, "{what}：.zshrc 一个字节都不变");
    }
}

#[test]
fn the_setup_asked_for_by_the_shell_integration_has_no_such_step() {
    let (_first, session) = past_the_preset(Some(("zsh", "")), &["shellhook", "setup"]);
    session.wait_for("按 Enter 开始对话", "选择预设以后直接到完成那一屏");
    let frames = session.frames_since(0).join("\n");
    assert!(!frames.contains(SUB), "shell 集成请来的引导没有这一步");
    assert_eq!(zshrc(&session), ORIGINAL);
}

/// Miyu 那一段（`miyu shellhook install` 写的样子）。
const MIYU: &str = "# >>> miyu shellhook >>>\neval \"$(miyu shellhook script --shell zsh)\"\n# <<< miyu shellhook <<<\n";

/// Miyu 的 shell 集成也装着、`miyu` 还在（`PATH` 最前面一个空的假 `miyu`，不会被调用）时（2026-12-01 帮手一百二十九）：第一项写明
/// 「停用 Miyu 的集成，安装到 zsh」，下面一句说为什么；光标照旧停在「跳过」；选它停用 Miyu 那一段再装，前后的行原样留着。
#[test]
fn with_miyus_integration_the_step_offers_to_disable_it_and_install() {
    let scratch = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("opening-shell-miyu-{}", std::process::id()));
    let bin = scratch.join("假的程序");
    std::fs::create_dir_all(&bin).expect("建得了目录");
    let miyu = bin.join("miyu");
    std::fs::write(&miyu, "").expect("写得进");
    let mut permissions = std::fs::metadata(&miyu).expect("在").permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    std::fs::set_permissions(&miyu, permissions).expect("改得了权限");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let zshrc_text = format!("# 我的配置 🐚\n{MIYU}{ORIGINAL}");
    let (_first, session) = past_the_preset_with(
        Some(("zsh", "")),
        &[],
        &zshrc_text,
        &[("PATH".into(), path.into())],
    );
    session.wait_for("停用 Miyu 的集成，安装到 zsh", "第一项写明先停用");
    session.wait_for("里已经装有 Miyu 的 shell 集成", "下面一句说为什么");
    // 说明照块宽折行：等折下来的第二行里的一截。
    session.wait_for("两遍，所以要先停用", "说明的后半句");
    session.wait_until("光标默认停在「跳过」", |s| {
        pointed(s).is_some_and(|l| l.contains("跳过"))
    });
    session.shot("opening-shell-miyu-zh");
    assert_eq!(zshrc(&session), zshrc_text, "到这一步还没改");
    session.press(UP);
    session.wait_until("光标挪到第一项", |s| {
        pointed(s).is_some_and(|l| l.contains("停用 Miyu 的集成"))
    });
    session.press_enter();
    session.wait_for("已从 ~/zdot/.zshrc 移除 Miyu 的终端集成", "说动了哪个文件");
    session.wait_for(
        "shell 集成已安装到 ~/zdot/.zshrc，在新打开的 zsh 中生效",
        "装好了",
    );
    session.wait_for("下一步 →", "两项换成下一步");
    session.shot("opening-shell-miyu-replaced-zh");
    let written = zshrc(&session);
    assert!(!written.contains("# >>> miyu shellhook >>>"), "{written}");
    assert!(
        written.starts_with(&format!(
            "# 我的配置 🐚\n{ORIGINAL}\n# >>> litemiyu shellhook >>>"
        )),
        "前后的行原样留着：{written}"
    );
    drop(std::fs::remove_dir_all(&scratch));
}
