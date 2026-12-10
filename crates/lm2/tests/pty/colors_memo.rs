//! 照终端颜色生成的那一套记在 `terminal-palette`（`theme/memo.rs`，TM-1）：终端答的颜色和记录的不一样、现算了新的一套时，
//! 当场记下，下一次起来对得上、不再重算；颜色没变的不写。原来只在起来时写：换了终端以后第一次起来记的还是旧颜色那一套，
//! 第二次起来又整套重算一遍才记下，第三次才用上。

use std::path::Path;
use std::time::SystemTime;

use crate::colors::TOKYO;
use crate::support::{Options, Session, served};

/// 另一个终端（VS Code 深色那一套）记下来的那一行：字色、底色、16 色。
const CODE_RECORD: &str = "#e5e5e5 #1e1e1e #000000 #cd3131 #0dbc79 #e5e510 #2472c8 #bc3fbc #11a8cd #e5e5e5 #666666 \
                           #f14c4c #23d18b #f5f543 #3b8eea #d670d6 #29b8db #ffffff\n";
/// 答 Tokyo Night 的终端那一套的输入里，字色、底色那一截（`memo.rs` 的 `key`）。
const TOKYO_KEY: &str = " #c0caf5 #1a1b26 ";
/// 照 VS Code 那一套记的输入里那一截。
const CODE_KEY: &str = " #e5e5e5 #1e1e1e ";

/// 答 Tokyo Night、认得键盘协议的真彩色终端；`record` 是起来以前放好的颜色记录。
fn tokyo(record: Option<&'static str>) -> Options {
    Options {
        env: vec![("COLORTERM", "truecolor")],
        answer: Some(("c0c0/caca/f5f5", "1a1a/1b1b/2626")),
        sixteen: Some(TOKYO),
        attributes: true,
        keyboard: Some(true),
        record,
        ..Options::default()
    }
}

/// `terminal-palette` 的内容和改动时刻。
fn palette(session: &Session) -> Option<(String, SystemTime)> {
    let path = session.state().join("terminal-palette");
    let text = std::fs::read_to_string(&path).ok()?;
    let when = std::fs::metadata(Path::new(&path)).ok()?.modified().ok()?;
    Some((text, when))
}

/// 颜色答完、主线程处理完：答了底色以后才问键盘协议，认得的终端打开它的那一句出来时，记颜色的那一步已经走过了。
fn answered(session: &Session) {
    session.wait_for("❯", "输入框");
    session.wait_for_raw(b"\x1b[>1u", "答完颜色以后打开键盘协议");
}

#[test]
fn a_new_terminals_set_is_kept_as_soon_as_its_colors_are_in_and_reused_next_time() {
    let server = served(Vec::new());
    // 上次在另一个终端里用过：记录是 VS Code 那一套。这一次的终端答 Tokyo Night。
    let first = Session::start_with(&server.base_url, &[], &tokyo(Some(CODE_RECORD)));
    answered(&first);
    first.wait_until("记下的那一套换成这个终端的", |_| {
        palette(&first).is_some_and(|(text, _)| {
            text.lines()
                .next()
                .is_some_and(|key| key.contains(TOKYO_KEY))
        })
    });
    let (kept, when) = palette(&first).expect("记下了");
    assert!(!kept.contains(CODE_KEY), "记的还是上一个终端那一套：{kept}");
    // 第二次起来：记录、记下的那一套都是这个终端的，对得上，不重算、不再写。
    let second = first.another_with(&[], &tokyo(None));
    answered(&second);
    assert_eq!(
        palette(&second),
        Some((kept, when)),
        "第二次起来又算了一遍、写了一遍"
    );
}

#[test]
fn the_same_colors_never_rewrite_the_kept_set() {
    let server = served(Vec::new());
    // 记录已经是这个终端的，还没有记下的那一套：起来时现算、写一次。
    let first = Session::start_with(
        &server.base_url,
        &[],
        &tokyo(Some(crate::colors::TOKYO_RECORD)),
    );
    answered(&first);
    let kept = palette(&first).expect("起来时现算的那一套写下了");
    assert!(kept.0.contains(TOKYO_KEY), "{}", kept.0);
    // 答的颜色和记录一样（`answered` 等到了答完以后的那一句），之后再起一次：对得上，一次都不写。
    let second = first.another_with(&[], &tokyo(None));
    answered(&second);
    assert_eq!(palette(&second), Some(kept), "颜色没变的第二次起来写了");
}
