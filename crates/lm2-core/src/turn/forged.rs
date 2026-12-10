//! 模型编的下一轮（照旧程序 `lm-kernel/src/kernel/forged.rs`、`session/call/forged.rs`，施工 FT-1；2026-11-28 帮手九十一搬回来，
//! 功能核对 D-6）：模型在回答后面接着写出一个角色词，再照这一次请求里人这一边的样子编出一整条「别人说的话」。它落进日志，就成了
//! 她上下文里一条伪造的指令（旧程序线上那一次编的是主人的话，后面两轮的思考都当了真）。
//!
//! 认法同旧程序，认得严，宁可漏、不错截：角色词要在行首，后面挨着的要是这一次请求里人这一边真出现过的开标签（[`Shells`]，
//! `body/shells.rs` 照这一次请求算）；人让她写的示范对话（`user: 你好`）后面没有外壳，不截。
//!
//! 截法同旧程序：回答的字从编的那一行的行首截到末尾，再去掉末尾的空白；思考、工具调用不动；截掉的原文哪儿都不留，日志里那一条
//! 回答只记截在哪（`cut`：从第几个字节起、截掉多少字节、哪个角色词，[`crate::record::assistant_cut`]）。流着的时候屏上照原样
//! 画，说完了界面照 [`crate::turn::Event::Replied`] 的 `cut` 截短（同旧程序 `model.called` 的 `cut`）；`ask` 交出去的字是流着
//! 交的，同旧程序不截。回答的字是流完以后整段认的，标记被流切成几段到也认得出。

use std::collections::BTreeSet;

use crate::openai::Reply;

/// 认的角色词，都写成小写；比的时候不分大小写（同旧程序 `ROLES`）。
const ROLES: [&str; 5] = ["user", "assistant", "system", "human", "tool"];

/// 一次请求里人这一边出现过的开标签的名字（同旧程序 `Shells`）：核心自己写的事实块、人的话里碰巧写的，都照请求里实际的字认。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Shells(pub(super) BTreeSet<String>);

impl Shells {
    /// `text`（人这一边的一块字）里的开标签，并进来。
    pub(super) fn scan(&mut self, text: &str) {
        for (at, _) in text.match_indices('<') {
            if let Some(name) = open_tag(&text[at..])
                && !self.0.contains(name)
            {
                self.0.insert(name.to_string());
            }
        }
    }
}

/// 一块字里编的那一段从哪儿起。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Forged {
    /// 角色词那一行的行首在第几个字节：从这里到末尾都是编的。总在字的边界上（开头，或者一个换行后面）。
    pub at: usize,
    /// 那个角色词，写成小写。
    pub role: &'static str,
}

/// 截掉了的那一段（记进日志的那一格，同旧程序 `ForgedCut`，少了块的编号：这里的回答只有一段字）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cut {
    /// 从原文的第几个字节起截掉：角色词那一行的行首。
    pub at: usize,
    /// 截掉了多少字节：从 `at` 到原文的末尾。截完以后末尾的空白另去掉，不算在里面。
    pub bytes: usize,
    pub role: &'static str,
}

/// `text`（回答的字）里最早的一处编的下一轮；没有的是 `None`（同旧程序 `find`）。
///
/// 要两样挨着：一行的开头（或者整段的开头）是一个角色词，后面可以有空格、一个 `:` 或 `：`；跳过空白和换行，紧接着是 `shells`
/// 里有的开标签。只有角色词的、只有外壳的都不算。
pub(crate) fn find(text: &str, shells: &Shells) -> Option<Forged> {
    let starts = std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1));
    for at in starts {
        let Some((role, rest)) = role_word(&text[at..]) else {
            continue;
        };
        let rest = rest.trim_start_matches([' ', '\t']);
        let rest = rest.strip_prefix([':', '：']).unwrap_or(rest);
        let rest = rest.trim_start();
        if open_tag(rest).is_some_and(|name| shells.0.contains(name)) {
            return Some(Forged { at, role });
        }
    }
    None
}

/// 照 `shells` 截掉回答里编的下一轮（同旧程序 `cut_forged`）：截到行首、去掉末尾的空白；照接口记着每一块正文多长的（`kept`
/// 里的 `text`，Anthropic、Responses）跟着改短，写回请求时那几块照截剩下的切。交回截了哪儿；没编的一个字节不动。
pub(crate) fn cut(reply: &mut Reply, shells: &Shells) -> Option<Cut> {
    if shells.0.is_empty() {
        return None;
    }
    let forged = find(&reply.text, shells)?;
    let cut = Cut {
        at: forged.at,
        bytes: reply.text.len() - forged.at,
        role: forged.role,
    };
    reply.text.truncate(forged.at);
    let kept = reply.text.trim_end().len();
    reply.text.truncate(kept);
    if let Some(shorter) = kept_text_cut(&reply.kept, kept) {
        reply.kept = shorter;
    }
    Some(cut)
}

/// `line` 开头的角色词和它后面的字。角色词后面接着字母的（`username`）这里也交回，后面不是外壳，[`find`] 不认。
fn role_word(line: &str) -> Option<(&'static str, &str)> {
    ROLES.iter().find_map(|word| {
        let head = line.get(..word.len())?;
        head.eq_ignore_ascii_case(word)
            .then(|| (*word, &line[word.len()..]))
    })
}

/// `text` 开头是一个开标签的，交回它的名字：`<名字>`、`<名字/>`、`<名字 属性…>`（同一行里收住）。名字是字母开头，只有字母、
/// 数字、`-`、`_`。收尾标签 `</名字>` 不算（同旧程序 `open_tag`）。
fn open_tag(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('<')?;
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(rest.len());
    let (name, after) = rest.split_at(end);
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let closed = match after.chars().next()? {
        '>' => true,
        '/' => after.starts_with("/>"),
        // 带属性的：这一行里有收住它的 `>`，它前面没有另一个 `<`。
        ' ' | '\t' => after
            .lines()
            .next()
            .and_then(|line| line.split_once('>'))
            .is_some_and(|(attributes, _)| !attributes.contains('<')),
        _ => false,
    };
    closed.then_some(name)
}

/// `kept`（[`Reply::kept`] 的原文）里记着正文长度的几项改成只占前 `keep` 个字节：超出的那几项改短，一个字节都不剩的去掉，别的
/// 项原样。没有记正文长度的（OpenAI Chat 的来路、读不懂的）交回 `None`，照原样留着。
fn kept_text_cut(kept: &[u8], keep: usize) -> Option<Vec<u8>> {
    use lm2_json::raw::{elements, fields};
    if kept.is_empty() {
        return None;
    }
    let mut out = b"{".to_vec();
    let mut changed = false;
    let mut left = keep;
    let mut first = true;
    fields(kept, &mut |key, v| {
        if !std::mem::take(&mut first) {
            out.push(b',');
        }
        // 键是读出来的名字，原样写回（kept 的键都是 ASCII 的名字）。
        out.extend_from_slice(format!("\"{key}\":").as_bytes());
        if !v.starts_with(b"[") {
            out.extend_from_slice(v);
            return Ok(());
        }
        out.push(b'[');
        let mut item_first = true;
        elements(v, &mut |item| {
            let mut text = None;
            fields(item, &mut |k, v| {
                if k == "text" {
                    text = std::str::from_utf8(v)
                        .ok()
                        .and_then(|n| n.parse::<usize>().ok());
                }
                Ok(())
            })?;
            let item = match text {
                None => item.to_vec(),
                Some(n) => {
                    let now = n.min(left);
                    left -= now;
                    changed |= now != n;
                    if now == 0 {
                        return Ok(());
                    }
                    format!("{{\"text\":{now}}}").into_bytes()
                }
            };
            if !std::mem::take(&mut item_first) {
                out.push(b',');
            }
            out.extend_from_slice(&item);
            Ok(())
        })?;
        out.push(b']');
        Ok(())
    })
    .ok()?;
    out.push(b'}');
    changed.then_some(out)
}

#[cfg(test)]
mod tests;
