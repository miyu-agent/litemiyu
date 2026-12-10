//! 指针停在回答正文里的链接上时，底栏整行暗色写它的地址（MD-1，2026-12-03 项目主人定，同浏览器左下角；样子、清洗和 Miyu 终端
//! 一致）：全屏界面里用链接语法写的链接只画标题，标题是模型写的，可能和地址对不上，点之前要看得到指向哪里。指针移开、内容滚走
//! 以后底栏照旧（`body_view.rs` 的 `rehover`）。
//!
//! 为什么占整行：指针这时在正文上，底栏的模型名、用量、后台按钮这一会儿用不着；地址常常很长，要整行的地方。提示（toast）
//! 浮在正文上、不在底栏，和它不抢地方。
//!
//! 地址是外来的字，进画面以前先洗（[`escaped`]）：控制字符（含 ESC、换行、制表、DEL、C1）、零宽和方向控制符、软连字符这些
//! 照 UTF-8 的字节写成 `%XX`（大写），一个都不原样进终端，也不悄悄没了（藏起来的字能让看到的主机名和真的不一样）；别的字（地址
//! 里的中文路径）原样。洗完，`http`、`https` 的地址主机那一段带 `用户名@`（或 `用户名:口令@`）的，最后一个 `@` 以前一律写成 `…`
//! （[`hide_user`]，2026-12-03 协调人定，两边照它）：真的主机名总在 `://…@` 后面、看得到的地方，一长串用户名挤不走它，也冒充不了
//! 主机名。最后照显示宽度截：放不下截后面、写 `…`，主机名在前面，先露出来。只管底栏里显示的字，交给系统打开的还是原来的地址。

use std::fmt::Write as _;

use crate::app::{Screen, Seen};
use crate::transcript::Kind;

/// 指针停着的、要写进底栏的链接：只认回答正文（她的回答，不是时间线的一段）里的；你说的话里的图片块、时间线的几步、别的界面
/// 自己挂的地址不写（2026-12-03 协调人转达，和 Miyu 终端一致）。
pub fn hovered<'s>(seen: &Seen, screen: &'s Screen) -> Option<&'s str> {
    let url = screen.view.hover_link.as_deref()?;
    let id = screen.view.entry_under(screen.pointer)?;
    let entry = seen.talk.transcript.entries.iter().find(|e| e.id == id)?;
    (entry.kind == Kind::Reply && entry.segment.is_none()).then_some(url)
}

/// 要写成 `%XX` 的字。前一半照 Miyu 终端：全部控制字符、U+200B–U+200F、U+2028–U+202E、U+2060–U+2069、U+FEFF、U+061C、
/// U+00AD。后一半是这里另加的、同样看不见能藏字的（报给 Miyu 那边）：组合用字形连接符 U+034F、谚文填充字 U+115F、U+1160、
/// U+3164、U+FFA0、蒙古文元音分隔符 U+180E、异体选择符 U+FE00–U+FE0F、标签字符 U+E0000–U+E007F。
fn escaped(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}'
                | '\u{FEFF}'
                | '\u{061C}'
                | '\u{00AD}'
                | '\u{034F}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{3164}'
                | '\u{FFA0}'
                | '\u{180E}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

/// 洗过的地址：[`escaped`] 的字照 UTF-8 的字节写成 `%XX`（shell 里标成可点的地址也先照它洗，`shellhook/osc8.rs`）。
pub(crate) fn clean(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for c in url.chars() {
        if escaped(c) {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                let _ = write!(out, "%{b:02X}");
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// 底栏 `width` 列里写的地址：先洗，再照显示宽度截（放不下截后面、写 `…`）。
pub fn shown(url: &str, width: u16) -> String {
    crate::cells::clip(&hide_user(clean(url)), usize::from(width))
}

/// `http://`、`https://`（协议不分大小写）后面主机那一段（到第一个 `/`、`?`、`#` 以前）有 `@` 的，最后一个 `@` 以前写成 `…`；
/// 别的协议、主机那一段没有 `@` 的（路径里的 `@` 不算）原样交回。
fn hide_user(url: String) -> String {
    let lower = url.get(..8).unwrap_or(&url).to_ascii_lowercase();
    let Some(head) = ["https://", "http://"]
        .into_iter()
        .find(|h| lower.starts_with(h))
    else {
        return url;
    };
    let rest = &url[head.len()..];
    let host = rest.find(['/', '?', '#']).map_or(rest, |end| &rest[..end]);
    match host.rfind('@') {
        Some(at) => format!("{}…{}", &url[..head.len()], &rest[at..]),
        None => url,
    }
}

#[cfg(test)]
mod tests {
    use super::shown;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn a_short_address_is_written_whole() {
        assert_eq!(
            shown("https://example.com/路径😀", 40),
            "https://example.com/路径😀"
        );
    }

    #[test]
    fn a_long_address_keeps_its_host_and_cuts_the_end() {
        let url = format!("https://docs.example.com/{}", "很长的路径😀".repeat(20));
        let got = shown(&url, 40);
        assert!(got.starts_with("https://docs.example.com/"), "{got}");
        assert!(got.ends_with('…'), "{got}");
        assert!(got.width() <= 40, "{got}：{} 列", got.width());
    }

    /// 主机那一段的 `用户名@`（2026-12-03 协调人定）：一律写成 `…@`，放得下也一样。
    #[test]
    fn the_user_part_before_the_host_is_always_hidden() {
        assert_eq!(
            shown("https://good.example@evil.example.com/x", 80),
            "https://…@evil.example.com/x"
        );
        assert_eq!(
            shown("http://a:b@host.example.com/路径😀", 80),
            "http://…@host.example.com/路径😀"
        );
        assert_eq!(
            shown("HTTPS://u@h.example.com?q=1", 80),
            "HTTPS://…@h.example.com?q=1"
        );
        let long = format!(
            "https://good.example{}@evil.example.com/x",
            "很长".repeat(60)
        );
        let got = shown(&long, 40);
        assert!(got.starts_with("https://…@evil.example.com/x"), "{got}");
        // 主机那一段没有 `@`、路径里有的不动；别的协议不动。
        assert_eq!(
            shown("https://h.example/users/@me?a=@b#@c", 80),
            "https://h.example/users/@me?a=@b#@c"
        );
        assert_eq!(
            shown("mailto:someone@example.com", 80),
            "mailto:someone@example.com"
        );
        assert_eq!(shown("file:///tmp/a@b/c", 80), "file:///tmp/a@b/c");
        // 先洗再藏：藏起来的那一截里的控制字符、看不见的字不会留下；`@` 后面的照样洗成 `%XX`。
        assert_eq!(
            shown(
                "https://good\u{202e}.example\u{1b}@evil\u{200b}.example/\n",
                80
            ),
            "https://…@evil%E2%80%8B.example/%0A"
        );
        // 洗出来的 `%40` 不是 `@`，不算。
        assert_eq!(
            shown("https://a%40b.example/", 80),
            "https://a%40b.example/"
        );
    }

    /// Miyu 终端那边另加的几类看不见的字的用例（协调人转来），照抄。
    #[test]
    fn invisible_fillers_and_selectors_shared_with_miyu() {
        assert_eq!(shown("\u{3164}", 80), "%E3%85%A4");
        assert_eq!(shown("\u{fe0f}", 80), "%EF%B8%8F");
        assert_eq!(shown("\u{e0041}", 80), "%F3%A0%81%81");
        assert_eq!(shown("\u{34f}\u{180e}", 80), "%CD%8F%E1%A0%8E");
    }

    /// 协调人转来的 Miyu 终端的用例，照抄。
    #[test]
    fn the_cases_shared_with_miyu() {
        assert_eq!(shown("x\x1b[2Jy", 80), "x%1B[2Jy");
        assert_eq!(shown("\n", 80), "%0A");
        assert_eq!(
            shown("evil.com\u{202e}moc.elgoog", 80),
            "evil.com%E2%80%AEmoc.elgoog"
        );
        assert_eq!(shown("a\u{200b}b.com", 80), "a%E2%80%8Bb.com");
    }

    #[test]
    fn controls_and_invisible_characters_are_written_out_before_cutting() {
        let got = shown(
            "https://a.example/\t\u{7f}\u{85}\u{ad}\u{2066}\u{feff}\u{61c}\u{34f}\u{3164}\u{fe0f}\u{e0041}中文😀",
            200,
        );
        assert_eq!(
            got,
            "https://a.example/%09%7F%C2%85%C2%AD%E2%81%A6%EF%BB%BF%D8%9C%CD%8F%E3%85%A4%EF%B8%8F%F3%A0%81%81中文😀"
        );
        // 先洗再截：截出来的不带半个 `%XX` 以外的控制字符，宽度不超。
        let cut = shown("https://a.example/\u{1b}\u{1b}\u{1b}\u{1b}\u{1b}\u{1b}", 24);
        assert!(!cut.chars().any(char::is_control), "{cut:?}");
        assert!(cut.width() <= 24 && cut.ends_with('…'), "{cut:?}");
    }
}
