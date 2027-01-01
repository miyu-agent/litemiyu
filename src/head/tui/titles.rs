//! 思考摘要里的标题：每一段打头单独一行的 `**标题**`，前面是开头或者空行。最近的一个写在「思考中」「已思考」的位置，滚动的几行里不再有它。
//! 规矩照 Miyu 的网页（它返工过两次）：句子里的加粗、没写完的半截都不算；没有标题的不拿正文顶替，那一行会来回跳。

use crate::base::split::lean;
use super::{text, tx};

/// 标题最长多少个字；再长的是正文。
const MOST: usize = 120;

/// 这一行是标题的，交回里面的字；还没写完的交回空的。
#[lean]
fn title(l: &str) -> Option<&str> {
    let l = l.trim();
    let Some(rest) = l.strip_prefix("**") else { return (l == "*").then_some("") };
    let k = rest.find('*').unwrap_or(rest.len());
    let (name, end) = (rest[..k].trim(), &rest[k..]);
    match end {
        _ if rest[..k].chars().count() > MOST => None,
        "" => Some(""),
        "*" | "**" if !name.is_empty() => Some(if end.len() == 2 { name } else { "" }),
        _ => None,
    }
}

/// 最后一个标题（没有的是空的），和去掉各个标题、它们后面的空行、末尾没写完的半截以后剩下的。
#[lean]
pub fn split(s: &str) -> (&str, String) {
    // 前面是开头或者空行，这一行才会是标题；刚过了一个标题。
    let (mut last, mut rest, mut free, mut past) = ("", String::new(), true, false);
    for line in s.split_inclusive('\n') {
        let ink = !line.trim().is_empty();
        match title(line).filter(|_| free && ink) {
            Some("") if !line.ends_with('\n') => break,
            None | Some("") => {}
            Some(t) => {
                (last, free, past) = (t, false, true);
                continue;
            }
        }
        free = !ink;
        if ink || !past {
            past = false;
            rest.push_str(line);
        }
    }
    (last, rest)
}

/// 前面的一截 `gone` 要丢掉了：里面最后一个标题照原样再写一遍，接在剩下的前面，后面的空行有没有也一样。
#[lean]
pub fn front(gone: &str) -> String {
    let gone = &gone[..gone.rfind('\n').map_or(0, |i| i + 1)];
    let blank = gone[gone.trim_end().len()..].bytes().filter(|b| *b == b'\n').count() > 1;
    match split(gone).0 {
        "" => String::new(),
        t => ["**", t, if blank { "**\n\n" } else { "**\n" }].concat(),
    }
}

/// 有标题的，换掉 `label` 开头的「思考中」「已思考」。正文宽 `cw` 列，截的是标题，后面的用时留着；剩下的还不够写「思考中」的不换。
#[lean]
pub fn name(title: &str, label: &mut String, running: bool, cw: usize) {
    let n = (if running { tx::THINKING } else { tx::THOUGHT }).get().len();
    let (room, mut cut) = (cw.saturating_sub(2 + text::width(&label[n..])), String::new());
    if room >= 6 {
        text::truncate(text::one_line(title, &mut String::new()), room, &mut cut);
    }
    if !cut.is_empty() {
        label.replace_range(0..n, &cut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bold_line_of_its_own_is_the_title() {
        let long = "长".repeat(MOST);
        for (text, last, rest) in [
            ("**先看目录😀**\n\n要看几个文件。\n\n**再数行数**\n\n现在数。", "再数行数", "要看几个文件。\n\n现在数。"),
            ("开头的一段\n \n  ** 缩进的 **  \n后面", "缩进的", "开头的一段\n \n后面"),
            // 收在标题上的也算；没写完的半截不算，也不画出来。
            ("**只有标题**", "只有标题", ""),
            ("**甲**\n\n字\n\n**没写完", "甲", "字\n\n"),
            ("**甲**\n\n字\n\n**没写完*", "甲", "字\n\n"),
            ("**甲**\n\n字\n\n*", "甲", "字\n\n"),
            // 都不是标题：句子里的、前面一行有字的、里面有星号的、空的、太长的、列表、写了一半就换行的。
            ("我想 **这个** 要紧。", "", "我想 **这个** 要紧。"),
            ("上一行\n**加粗**\n下一行", "", "上一行\n**加粗**\n下一行"),
            ("**甲**乙**\n\n***\n\n****\n\n** **\n\n* 列表\n\n**句**子\n\n**半截\n", "", "**甲**乙**\n\n***\n\n****\n\n** **\n\n* 列表\n\n**句**子\n\n**半截\n"),
            (&format!("**{long}**\n\n**{long}长**\n字"), &long, &format!("**{long}长**\n字")),
            ("\n\n没有标题的摘要，结尾是表情😀", "", "\n\n没有标题的摘要，结尾是表情😀"),
        ] {
            assert_eq!(split(text), (last, rest.to_owned()), "{text:?}");
        }
    }
}
