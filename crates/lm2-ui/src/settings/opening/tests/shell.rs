//! 开头的「shell 集成」那一步碰到 Miyu 的集成（2026-12-01 帮手一百二十九）：命令行那一边说 Miyu 的集成也在、`miyu` 又还在时，
//! 第一项写成「停用 Miyu 的集成，安装到 zsh」，下面一句说为什么；光标照旧停在「跳过」；选它交给命令行那一边的是「先停用」。
//! 没有别家集成的这一步和原来一样。命令行那一边换成这里的两个假函数：不碰任何 shell 的启动文件。

use std::sync::Mutex;

use super::*;
use crate::settings::opening::shell::{ShellOffer, ShellStep};

/// 交给假的 `install` 的几次：（shell、要不要先停用）。两个假函数各记各的。
static WITH_MIYU: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
static PLAIN: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());

fn offer_with_miyu() -> Option<ShellOffer> {
    Some(ShellOffer {
        shell: "zsh".into(),
        file: "~/配置 🐚/.zshrc".into(),
        other: Some("~/配置 🐚/.zshrc".into()),
    })
}

fn install_with_miyu(shell: &str, replace: bool) -> Result<String, String> {
    WITH_MIYU.lock().unwrap().push((shell.into(), replace));
    Ok("已从 ~/配置 🐚/.zshrc 移除 Miyu 的终端集成\nshell 集成已安装到 ~/配置 🐚/.zshrc，在新打开的 zsh 中生效".into())
}

fn offer_plain() -> Option<ShellOffer> {
    Some(ShellOffer {
        shell: "zsh".into(),
        file: "~/.zshrc".into(),
        other: None,
    })
}

fn install_plain(shell: &str, replace: bool) -> Result<String, String> {
    PLAIN.lock().unwrap().push((shell.into(), replace));
    Ok("shell 集成已安装到 ~/.zshrc，在新打开的 zsh 中生效".into())
}

/// 配好一家、交了 `step` 的开头，走到「shell 集成」那一步。
fn at_shell_step(scratch: &Scratch, step: ShellStep) -> Settings {
    let paths = scratch.paths();
    let config = format!("{CONFIGURED}\n[ui]\nlanguage = \"zh\"\n");
    std::fs::write(paths.config_file(), config).unwrap();
    let mut settings = Settings::at(paths, "zh", Outcome::Back).unwrap();
    settings.shell_step = Some(step);
    settings.start_opening();
    to_model(&mut settings);
    press(&mut settings, KeyCode::Enter);
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    for _ in 0..3 {
        press(&mut settings, KeyCode::Down);
    }
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step_of(&settings), Step::Preset);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step_of(&settings), Step::Shell, "选择预设后面是 shell 集成");
    settings
}

fn step_of(settings: &Settings) -> Step {
    step(settings)
}

/// 画出来的一整屏（120×40），一行一行（同 `later.rs` 的 `drawn`）。
fn drawn(settings: &Settings) -> String {
    let mut buffer = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 120, 40));
    crate::ui::draw_settings(&mut crate::ui::Frame::new(&mut buffer), settings);
    (0..40)
        .map(|y| {
            let mut line = String::new();
            let mut skip = false;
            for x in 0..120 {
                let symbol = buffer[(x, y)].symbol();
                if !std::mem::take(&mut skip) {
                    line.push_str(symbol);
                    skip = unicode_width::UnicodeWidthStr::width(symbol) > 1;
                }
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 光标停着的那一行。
fn pointed(screen: &str) -> String {
    screen
        .lines()
        .find(|line| line.contains('❯'))
        .unwrap_or_default()
        .to_string()
}

const WHY: &str = "~/配置 🐚/.zshrc 里已经装有 Miyu 的 shell 集成。两份集成同时装着时都会接管回车，一句话会被发送两遍，所以要先停用 Miyu 的集成，再安装 LiteMiyu 的。";

#[test]
fn with_miyus_integration_the_item_says_it_disables_it_first() {
    let scratch = Scratch::new("shell-miyu");
    let mut settings = at_shell_step(
        &scratch,
        ShellStep {
            offer: offer_with_miyu,
            install: install_with_miyu,
        },
    );
    let screen = drawn(&settings);
    assert!(
        screen.contains("停用 Miyu 的集成，安装到 zsh  ~/配置 🐚/.zshrc"),
        "{screen}"
    );
    assert!(
        !screen.contains("  安装到 zsh"),
        "原来那一项换掉了：{screen}"
    );
    // 说明照块宽折行：几行接起来是那一句。
    let joined: String = screen.lines().map(str::trim).collect::<Vec<_>>().join("");
    assert!(joined.contains(WHY), "下面一句说为什么：{screen}");
    assert!(
        pointed(&screen).contains("跳过"),
        "光标照旧停在跳过：{screen}"
    );
    // 回车在跳过上：什么都不装。
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step_of(&settings), Step::Done);
    assert!(WITH_MIYU.lock().unwrap().is_empty(), "跳过不装");
    // 完成那一屏不接 `Esc`：另开一份走到这一步，挪到第一项回车，交给命令行那一边的是「先停用」。
    let scratch = Scratch::new("shell-miyu-pick");
    let mut settings = at_shell_step(
        &scratch,
        ShellStep {
            offer: offer_with_miyu,
            install: install_with_miyu,
        },
    );
    press(&mut settings, KeyCode::Up);
    assert!(pointed(&drawn(&settings)).contains("停用 Miyu 的集成，安装到 zsh"));
    press(&mut settings, KeyCode::Enter);
    assert_eq!(
        WITH_MIYU.lock().unwrap().as_slice(),
        [("zsh".to_string(), true)],
        "照 --replace 的路走"
    );
    let screen = drawn(&settings);
    assert!(
        screen.contains("已从 ~/配置 🐚/.zshrc 移除 Miyu 的终端集成"),
        "结果照原话显示：{screen}"
    );
    assert!(screen.contains("下一步 →"), "{screen}");
}

#[test]
fn without_another_integration_the_step_is_as_before() {
    let scratch = Scratch::new("shell-plain");
    let mut settings = at_shell_step(
        &scratch,
        ShellStep {
            offer: offer_plain,
            install: install_plain,
        },
    );
    let screen = drawn(&settings);
    assert!(screen.contains("安装到 zsh  ~/.zshrc"), "{screen}");
    assert!(!screen.contains("停用"), "{screen}");
    assert!(!screen.contains("Miyu"), "{screen}");
    assert!(pointed(&screen).contains("跳过"), "{screen}");
    press(&mut settings, KeyCode::Up);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(
        PLAIN.lock().unwrap().as_slice(),
        [("zsh".to_string(), false)],
        "不停用别的"
    );
    assert!(drawn(&settings).contains("下一步 →"));
}
