use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::input::{Action, Draft, InputBox};

/// 一个空的输入框，翻历史要它知道多宽（`vertical` 照宽度折行）。
fn input_box() -> InputBox {
    let mut i = InputBox::new(8, std::time::Duration::from_millis(400));
    i.place(ratatui::layout::Rect::new(0, 0, 40, 3));
    i
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

#[test]
fn a_bang_in_an_empty_box_enters_the_mode_and_backspace_leaves_it() {
    // 「人自己跑命令 `!`」第 1 条：`!` 不写进框，空着按 Backspace、Esc 回到平常。
    let mut input = input_box();
    input.key(key(KeyCode::Char('!')));
    assert!(input.shell());
    assert_eq!(input.editor.text(), "");
    input.key(key(KeyCode::Char('l')));
    input.key(key(KeyCode::Char('s')));
    assert_eq!(input.editor.text(), "ls");
    input.key(key(KeyCode::Backspace));
    input.key(key(KeyCode::Backspace));
    assert!(input.shell(), "有字时 Backspace 照常删字");
    input.key(key(KeyCode::Backspace));
    assert!(!input.shell(), "空着按 Backspace 回到平常");
    input.key(key(KeyCode::Char('!')));
    input.key(key(KeyCode::Esc));
    assert!(!input.shell(), "空着按 Esc 也回到平常");
}

#[test]
fn recalled_commands_come_back_in_the_mode() {
    // 第 1、5 条：手打的、`↑` 翻出来的以 `!` 打头的进这个模式，输入历史里记成 `!` 打头的一条。原来粘进来的也算，2026-11-28
    // 起不算（清单丁 5，见下一条）：这里改成手打。
    let mut input = input_box();
    input.key(key(KeyCode::Char('!')));
    for c in "git status".chars() {
        input.key(key(KeyCode::Char(c)));
    }
    assert!(input.shell());
    assert_eq!(input.editor.text(), "git status");
    let Action::Submit(draft) = input.key(key(KeyCode::Enter)) else {
        panic!("回车交出去");
    };
    let typed = input.as_typed(&draft);
    assert_eq!(typed.text, "!git status");
    input.leave_shell();
    input.remember(typed);
    input.remember(Draft::plain("你好"));
    input.key(key(KeyCode::Up));
    assert!(!input.shell(), "翻到普通的话");
    input.key(key(KeyCode::Up));
    assert!(input.shell(), "翻到跑命令的那一条");
    assert_eq!(input.editor.text(), "git status");
    assert!(input.recalled(), "还算翻出来的、没改过：接着翻");
    input.key(key(KeyCode::Down));
    assert!(!input.shell());
    assert_eq!(input.editor.text(), "你好");
}

#[test]
fn a_command_picked_from_the_history_list_comes_back_in_the_mode() {
    // 第 5 条：`Ctrl+R` 挑出来的 `!` 打头的照样进跑命令；挑普通的回到平常。
    let mut input = input_box();
    input.remember(Draft::plain("!cargo test"));
    input.pick("!cargo test");
    assert!(input.shell());
    assert_eq!(input.editor.text(), "cargo test");
    input.editor.take();
    input.pick("你好");
    assert!(!input.shell());
}

/// 清单丁 5（2026-11-28 帮手八十三）：粘进来的 `!` 打头的字不进跑命令的模式（括号粘贴、`Ctrl+V`、不括起来的连发都走
/// [`InputBox::paste`]），之后再打字也不进；回车照说话发出去。手打的 `!` 照旧进。
#[test]
fn pasted_text_starting_with_a_bang_stays_plain_text_粘贴不跑命令() {
    let mut input = input_box();
    input.paste("![图😀](a.png)");
    assert!(!input.shell(), "粘进来的不进跑命令的模式");
    assert_eq!(input.editor.text(), "![图😀](a.png)", "`!` 留在框里");
    input.key(key(KeyCode::Char(' ')));
    input.key(key(KeyCode::Char('好')));
    assert!(!input.shell(), "之后再打字也不进");
    let Action::Submit(draft) = input.key(key(KeyCode::Enter)) else {
        panic!("回车交出去");
    };
    assert_eq!(draft.text, "![图😀](a.png) 好", "照说话发");
    assert_eq!(input.as_typed(&draft).text, "![图😀](a.png) 好");
    // 粘一段 `!` 打头的命令也一样：只有手打的 `!` 才算。
    input.paste("!rm -rf 目录");
    assert!(!input.shell());
    input.editor.take();
    input.key(key(KeyCode::Char('!')));
    assert!(input.shell(), "手打的照旧进");
    // 跑命令的模式里粘进来的照样是命令的字。
    input.paste("ls 目录");
    assert!(input.shell());
    assert_eq!(input.editor.text(), "ls 目录");
}

/// 粘进来、照话发出去的 `!` 打头的一句，翻回来、挑回来、`↓` 翻回没发的那句都照话放（2026-11-30 帮手九十四）：输入历史里另记一格
/// 「是话」，记进文件的写成 `"words":true`，重开以后照文件翻回来的也一样；旧文件没有这一格的照命令认。
#[test]
fn a_pasted_bang_line_comes_back_from_the_history_as_words_粘的话翻回来还是话() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/lm2-ui-tests")
        .join(format!("bang-words-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("history.jsonl");
    let mut input = input_box();
    input.keep_history(crate::input::Saved::at(Some(path.clone())));
    input.paste("!echo 粘的话 😀");
    let Action::Submit(draft) = input.key(key(KeyCode::Enter)) else {
        panic!("回车交出去");
    };
    input.remember_said(draft);
    // 手打的命令照旧记成命令。
    input.key(key(KeyCode::Char('!')));
    for c in "ls 目录".chars() {
        input.key(key(KeyCode::Char(c)));
    }
    let Action::Submit(command) = input.key(key(KeyCode::Enter)) else {
        panic!("回车交出去");
    };
    input.remember(input.as_typed(&command));
    input.leave_shell();
    input.key(key(KeyCode::Up));
    assert!(input.shell(), "命令翻回来进跑命令的模式");
    input.key(key(KeyCode::Up));
    assert!(!input.shell(), "粘的话翻回来照话");
    assert_eq!(input.editor.text(), "!echo 粘的话 😀");
    assert!(input.recalled());
    input.editor.take();
    input.pick("!echo 粘的话 😀");
    assert!(!input.shell(), "挑回来的也照话");
    assert_eq!(input.editor.text(), "!echo 粘的话 😀");
    // 框里是粘的 `!` 打头的话时往上翻（照它开头筛到那一句）、再翻回来：还是话。
    input.editor.take();
    input.paste("!echo");
    input.key(key(KeyCode::Up));
    assert_eq!(input.editor.text(), "!echo 粘的话 😀");
    input.key(key(KeyCode::Down));
    assert!(!input.shell(), "翻回没发的那句照话");
    assert_eq!(input.editor.text(), "!echo");
    // 文件里：话的那一行带 `"words":true`，命令的不带。
    let written = std::fs::read_to_string(&path).expect("记进了文件");
    let lines: Vec<&str> = written.lines().collect();
    assert_eq!(lines.len(), 2, "{written}");
    assert!(
        lines[0].ends_with(r#","text":"!echo 粘的话 😀","words":true}"#),
        "{}",
        lines[0]
    );
    assert!(lines[1].ends_with(r#","text":"!ls 目录"}"#), "{}", lines[1]);
    // 重开（别的窗口）照文件翻回来。
    let mut again = input_box();
    again.keep_history(crate::input::Saved::at(Some(path.clone())));
    again.key(key(KeyCode::Up));
    again.key(key(KeyCode::Up));
    assert!(!again.shell(), "重开以后翻回来的话照话");
    assert_eq!(again.editor.text(), "!echo 粘的话 😀");
    // 旧文件（没有这一格）：`!` 打头的照命令认。
    std::fs::write(&path, "{\"at\":5,\"text\":\"!git status 旧的 ✅\"}\n").expect("写得进");
    let mut old = input_box();
    old.keep_history(crate::input::Saved::at(Some(path)));
    old.key(key(KeyCode::Up));
    assert!(old.shell(), "旧文件里 `!` 打头的照命令");
    assert_eq!(old.editor.text(), "git status 旧的 ✅");
    let _ = std::fs::remove_dir_all(dir);
}
