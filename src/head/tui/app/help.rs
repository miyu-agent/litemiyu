//! `/help`：全部命令和按键，列在一个只看的列表里，滚动、关闭和 `/status` 共用。样子和用字照旧版的 `ui/help.rs`。属于 head 层。

use crate::base::split::lean;
use super::menu::{saved, takes};
use super::{fmt, keys, text, tx, words};
use crate::base::opt::split;

/// 从上到下一行一行交给 `f`：左边的命令、按键（连同缩进的两列，补齐到一样宽），右边的说明，折下来的说明和上一行怎么接（同 `status.rs` 的 `each`）；段名没有说明。一共 `wide` 列，左边至多占一半，两边放
/// 不下的都折行。`ephemeral` 是会话不留在硬盘上，它没有的命令不写。
#[lean]
pub(super) fn each(ephemeral: bool, wide: usize, f: &mut dyn FnMut(&str, &str, &str)) {
    let mut rows: Vec<(String, tx::T)> = Vec::new();
    for (i, l) in tx::COMMANDS.lines().enumerate() {
        let (name, alias) = split(l, '\t').unwrap_or((l, ""));
        if name == "loop" {
            // 有几种写法，一种一行。
            rows.extend((0..4).map(#[cold] |k| (tx::LOOPS.at(k).get().into(), tx::LOOPS_DO.at(k))));
        } else if !(ephemeral && saved(name)) {
            let mut said = String::new();
            let more = if alias.is_empty() { [""; 3] } else { [words::sep(), "/", alias] };
            fmt::put(&mut said, &["/", name, takes(name), more[0], more[1], more[2]]);
            rows.push((said, tx::ABOUT.at(i)));
        }
    }
    let commands = rows.len();
    // 没有设按键的不写；应急模式里回不到首页。
    rows.extend(tx::KEYS.lines().enumerate().map(#[cold] |(i, l)| (keys::every(l), tx::KEYS_DO.at(i))).filter(#[cold] |r| !(r.0.is_empty() || ephemeral && r.0 == "←")));
    let (commands, keys) = rows.split_at(commands);
    let (mut lefts, mut rights) = (Vec::new(), Vec::new());
    for (head, rows) in [(tx::COMMANDS_HEAD.at(0), commands), (tx::KEYS_TITLE, keys)] {
        f(head.get(), "", "");
        let left = rows.iter().map(#[cold] |r| text::width(&r.0)).max().unwrap_or(0).min(wide / 2);
        for (names, about) in rows {
            let about = about.get();
            text::wrap(names, left, &mut lefts);
            text::wrap(about, wide.saturating_sub(left + 4), &mut rights);
            for k in 0..lefts.len().max(rights.len()) {
                let mut said = ["  ", cut(names, &lefts, k)].concat();
                for _ in text::width(&said)..left + 2 {
                    said.push(' ');
                }
                // 左边也折了的是两列，接不回去。
                let on = rights.get(k).filter(#[cold] |_| k >= lefts.len());
                f(&said, cut(about, &rights, k), on.map_or("", #[cold] |r| if about[..r.0 as usize].ends_with(' ') { "+ " } else { "+" }));
            }
        }
    }
}

/// 折成几行的 `s` 的第 `k` 行；没有的是空的。
#[lean]
fn cut<'a>(s: &'a str, rows: &[(u32, u32)], k: usize) -> &'a str {
    rows.get(k).map_or("", #[cold] |&(from, to)| s[from as usize..to as usize].trim_ascii())
}
