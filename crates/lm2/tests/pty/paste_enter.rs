//! `Ctrl+V` 读剪贴板还没回来就按了回车（帮手一百二十，2026-12-01；协调人定「照 Miyu 修」）。读剪贴板在一条小线程上，不挡
//! 界面（`lm2-ui/src/app/clip_wait.rs`）；原来这时的回车当场把输入框里的字发了出去，图读回来以后落进空了的输入框。Miyu 终端是
//! 在界面线程上同步读的，按下 `Ctrl+V` 以后的键都排在收图后面。现在读还没回来时按的键、粘贴先攒着，读回来（收了图、读不成）
//! 以后照先后补办：人看到的先后和 Miyu 一样。
//!
//! 剪贴板是 `attach.rs` 的假剪贴板，交图的那一下先等一会儿（剪贴板慢的机器上读一张图要几十到几百毫秒）。

use crate::attach::{Clipboard, config, png, posted};
use crate::replies::says;
use crate::support::{Session, base64::Engine, served};

/// 交图前等这么久（秒）：比按完几个键、回车长得多，回车一定到在图读回来以前。
const SLOW: &str = "1";

/// 输入框那一行（画着 `❯`、两边是框）。
fn input_line(screen: &str) -> String {
    screen
        .lines()
        .rev()
        .find(|line| line.contains('❯') && line.contains('│'))
        .unwrap_or_default()
        .to_string()
}

#[test]
fn enter_pressed_before_a_slow_clipboard_answers_sends_the_picture_and_the_words_after_it() {
    let shot = png(64);
    let encoded = crate::support::base64::engine::general_purpose::STANDARD.encode(&shot);
    let clipboard = Clipboard::holding("slow-enter", "image/png\n", &shot);
    clipboard.script(
        "wl-paste",
        &format!(
            "case \"$*\" in *--list-types*) cat \"$here/types\" ;; *) sleep {SLOW}; cat \"$here/data\" ;; esac"
        ),
    );
    // macOS 上读的是 `osascript`（`attach.rs`）：取图的那一下同样先等。
    clipboard.script(
        "osascript",
        &format!(
            "case \"$*\" in *'clipboard info'*) printf '«class PNGf», 100' ;; \
             *) sleep {SLOW}; printf '«data PNGf'; cat \"$here/hex\"; printf '»' ;; esac"
        ),
    );
    let server = served(vec![says(&["看到了", "图😀"])]);
    let config = config("openai-chat", &server.base_url, true);
    let session = Session::launch_with(Some(&config), &[], &[], &clipboard.options());
    session.wait_for("❯", "输入框");
    session.type_text("看看这张图😀 ");
    session.wait_for("看看这张图😀", "打的字");
    // Ctrl+V，紧接着又打了几个字、按了回车：都在剪贴板读回来以前。
    session.press(&[0x16]);
    session.type_text("，还有字🎉");
    session.press_enter();
    session.wait_until("回答了", |s| s.screen().contains("看到了图😀"));
    let sent = posted(&server);
    assert_eq!(sent.len(), 1, "发出去一句");
    assert!(sent[0].contains(&encoded), "请求里带着这张图");
    assert!(
        sent[0].contains("看看这张图😀 [图片 1]，还有字🎉"),
        "先后照按的先后：图在 Ctrl+V 那里，之后打的字跟在后面：{}",
        sent[0]
    );
    let screen = session.screen();
    assert!(
        screen.contains("看看这张图😀 [图片 1]，还有字🎉"),
        "正文里那一句带着图片块：\n{screen}"
    );
    assert!(
        !input_line(&screen).contains("[图片"),
        "输入框里不剩图片块：\n{screen}"
    );
}

#[test]
fn enter_pressed_before_a_clipboard_that_fails_still_sends_the_words() {
    let clipboard = Clipboard::holding("slow-fail", "image/png\n", &png(8));
    // 说有图，读的时候等一会儿再失败（取字的那一下也一样）。
    clipboard.script(
        "wl-paste",
        &format!(
            "case \"$*\" in *--list-types*) cat \"$here/types\" ;; *) sleep {SLOW}; exit 1 ;; esac"
        ),
    );
    // macOS 上读的是 `osascript`、`pbpaste`：同样说有图、读的时候等一会儿再失败（原来只换了 `wl-paste`，macOS 上照旧读到图，
    // CI-1，2026-12-10）。
    clipboard.script(
        "osascript",
        &format!(
            "case \"$*\" in *'clipboard info'*) printf '«class PNGf», 100' ;; *) sleep {SLOW}; exit 1 ;; esac"
        ),
    );
    clipboard.script("pbpaste", &format!("sleep {SLOW}; exit 1"));
    let server = served(vec![says(&["好的", "🙂"])]);
    let config = config("openai-chat", &server.base_url, true);
    let session = Session::launch_with(Some(&config), &[], &[], &clipboard.options());
    session.wait_for("❯", "输入框");
    session.type_text("没有图也发出去🙂");
    session.wait_for("没有图也发出去🙂", "打的字");
    session.press(&[0x16]);
    session.press_enter();
    session.wait_until("回答了", |s| s.screen().contains("好的🙂"));
    let sent = posted(&server);
    assert_eq!(sent.len(), 1, "发出去一句");
    assert!(sent[0].contains("没有图也发出去🙂"), "{}", sent[0]);
    assert!(!sent[0].contains("data:image/"), "没有图：{}", sent[0]);
    let screen = session.screen();
    assert!(
        !input_line(&screen).contains("没有图也发出去"),
        "发出去了，输入框空了：\n{screen}"
    );
    // 之后照常能打字。
    session.type_text("接着打字✅");
    session.wait_for("接着打字✅", "读不成以后照常打字");
}
