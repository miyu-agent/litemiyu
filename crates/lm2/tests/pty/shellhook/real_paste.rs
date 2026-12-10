//! 真的 bash、zsh、fish 里按 `Ctrl+V`（SP-1，2026-12-07 项目主人报：fish 里贴截图，命令行里出来 `�PNG`、后面一串报错）：程序自己读
//! 剪贴板（假的 `wl-paste` 排在 `PATH` 最前面，真的剪贴板一个字节都不碰），图片、复制的文件、大段的字收成块插进命令行，说这句话
//! 时换回原文、带上附件；剪贴板里是收不成的东西时什么都不插、说一句原因，不退回 shell 自己的粘贴（不然图片的字节会被插进命令行）。

use crate::support::base64::{self, Engine};

use super::real::{Kind, PROMPT, Real, within};
use super::stay::Runtime;
use crate::attach::{Clipboard, config, png};
use crate::cli::{Home, serve, stream, until};
use crate::replies::says;

/// 命令行（屏幕上最后一个提示符那一行，提示符后面的字）。
fn command_line(shell: &Real) -> String {
    let screen = shell.screen();
    let line = screen
        .iter()
        .rev()
        .find(|line| line.starts_with(PROMPT.trim_end()))
        .cloned()
        .unwrap_or_default();
    line.get(PROMPT.trim_end().len()..)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// 假剪贴板排在 `PATH` 最前面、当有 Wayland（照 shell 的写法）。
fn fake_clipboard(kind: Kind, clipboard: &Clipboard) -> String {
    let dir = clipboard.dir().display();
    match kind {
        Kind::Fish => {
            format!("set -gx PATH {dir} $PATH\nset -gx WAYLAND_DISPLAY wayland-litemiyu-test")
        }
        Kind::Bash | Kind::Zsh => {
            format!("export PATH={dir}:$PATH\nexport WAYLAND_DISPLAY=wayland-litemiyu-test")
        }
    }
}

/// 按 `Ctrl+V`，等命令行变成 `want`。
fn paste_into(shell: &Real, want: &str) {
    shell.typed("\u{16}");
    within(std::time::Duration::from_secs(20), || {
        command_line(shell) == want
    });
    assert_eq!(command_line(shell), want, "{:#?}", shell.screen());
}

/// 回车，等回答 `answer` 印出来、提示符回来。
fn send(shell: &Real, answer: &str) {
    let from = shell.len();
    shell.enter();
    until(
        &format!("回答「{answer}」印出来、提示符回来"),
        || {
            let after = shell.after(from);
            after
                .find(answer)
                .is_some_and(|at| after[at..].contains(PROMPT))
        },
    );
}

fn ctrl_v_pastes_blocks(kind: Kind) {
    if !kind.here() {
        return;
    }
    let shot = png(64);
    let encoded = base64::engine::general_purpose::STANDARD.encode(&shot);
    let other = png(96);
    let encoded_other = base64::engine::general_purpose::STANDARD.encode(&other);
    let server = serve(vec![
        stream(says(&["看到图了🙂"])),
        stream(says(&["两张都看到了"])),
        stream(says(&["长文收到了"])),
        stream(says(&["从历史里又看到图了"])),
    ]);
    let home = Home::new(None);
    home.write_config(&config("openai-chat", &server.base_url, true));
    let clipboard = Clipboard::holding(&format!("sp1-{}", kind.name()), "image/png\n", &shot);
    let runtime = Runtime::new(&format!("p{}", &kind.name()[..1]));
    let shell = Real::start(&home, &runtime, kind, &fake_clipboard(kind, &clipboard));

    // 一张截图：插进命令行的是块，前后带着中文和表情；发出去的是这张图本身。
    shell.typed("看看这张图😀 ");
    paste_into(&shell, "看看这张图😀 [图片 1]");
    shell.typed(" 是什么？");
    send(&shell, "看到图了🙂");
    let talks = server.talks();
    assert_eq!(talks.len(), 1);
    assert!(talks[0].contains(&encoded), "请求里带着这张图的内容");
    assert!(
        talks[0].contains("看看这张图😀 [图片 1] 是什么？"),
        "{}",
        talks[0]
    );
    assert_eq!(command_line(&shell), "", "发出去以后命令行是空的");

    // 再贴两张：编号在这个终端里接着往下排；两张都发出去。
    clipboard.hold("image/png\n", &other);
    paste_into(&shell, "[图片 2]");
    shell.typed(" 和 ");
    clipboard.hold("image/png\n", &shot);
    paste_into(&shell, "[图片 2] 和 [图片 3]");
    send(&shell, "两张都看到了");
    let talks = server.talks();
    assert!(
        talks[1].contains(&encoded_other) && talks[1].contains(&encoded),
        "两张图都在"
    );

    // 大段的字：收成一块，发出去的是原文。
    let long: String = (1..=12).map(|n| format!("第 {n} 行日志🙂\n")).collect();
    clipboard.hold("text/plain;charset=utf-8\n", long.as_bytes());
    shell.typed("这段日志：");
    paste_into(&shell, "这段日志：[已粘贴 12 行]");
    send(&shell, "长文收到了");
    let talks = server.talks();
    assert!(
        talks[2].contains("第 12 行日志🙂"),
        "发出去的是原文：{}",
        talks[2]
    );
    assert!(!talks[2].contains("[已粘贴 12 行]"), "{}", talks[2]);

    // 剪贴板里是收不成的东西（不认得的二进制）：什么都不插，说一句原因。
    clipboard.hold("application/octet-stream\n", b"\xff\xfe\x00\x01PNG");
    shell.typed("\u{16}");
    let told = within(std::time::Duration::from_secs(20), || {
        shell
            .screen()
            .iter()
            .any(|l| l.contains("既不是文字，也不是支持的图片"))
    });
    assert!(told, "说了原因：{:#?}", shell.screen());
    assert_eq!(
        command_line(&shell),
        "",
        "什么都没插：{:#?}",
        shell.screen()
    );

    // 剪贴板说它有图、可是图读不成（不认得的 BMP）：一样不插、不退回 shell 自己的粘贴。
    clipboard.hold("image/bmp\n", b"BM\x3a\x00\x00\x00\xff\xfe");
    shell.typed("\u{16}");
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert_eq!(
        command_line(&shell),
        "",
        "图片的字节没插进来：{:#?}",
        shell.screen()
    );

    // 剪贴板是空的：什么都不插。
    clipboard.hold("", b"");
    shell.typed("\u{16}");
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert_eq!(command_line(&shell), "", "{:#?}", shell.screen());

    // 从历史里调出头一句再发：块照样认得出，图照样带上。zsh 不测这一步：交给 AI 的那一行在 zsh 里翻不出来（改前就这样，
    // `print -rs` 记下的那一条 `Ctrl+P`、方向键都调不出，2026-12-07 实测，另报），和贴图无关。
    if kind == Kind::Zsh {
        return;
    }
    // `Ctrl+P` 往上翻历史（三种 shell 的 emacs 键表都是它；方向键在应用模式下的写法各家不一样）。
    shell.typed("\u{10}\u{10}\u{10}");
    within(std::time::Duration::from_secs(10), || {
        command_line(&shell).contains("看看这张图😀 [图片 1]")
    });
    assert!(
        command_line(&shell).contains("看看这张图😀 [图片 1]"),
        "{:#?}",
        shell.screen()
    );
    send(&shell, "从历史里又看到图了");
    let talks = server.talks();
    assert!(
        talks[3].contains(&encoded),
        "从历史里调出来再发，图照样带上"
    );
}

#[test]
fn fish_ctrl_v_pastes_blocks() {
    ctrl_v_pastes_blocks(Kind::Fish);
}

#[test]
fn zsh_ctrl_v_pastes_blocks() {
    ctrl_v_pastes_blocks(Kind::Zsh);
}

#[test]
fn bash_ctrl_v_pastes_blocks() {
    ctrl_v_pastes_blocks(Kind::Bash);
}
