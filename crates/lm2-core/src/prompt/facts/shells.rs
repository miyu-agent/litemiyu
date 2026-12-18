//! 一句话前面带的那几块照外壳认出来（[`blocks`]），切成一块一块（[`pieces`]）：从 `facts.rs` 挪出来（那一份超了 500 行）。

use super::super::{memory, old_docs, pin};
use super::{Block, Line};

/// 用户身份没了的那一句、普通子代理的场所说明、MCP 服务关了的那一句的模板（`{name}` 是服务名）。
pub(super) const PROFILE_NONE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/profile-none.txt"
));
pub(super) const VENUE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/jobs/subagent-venue.txt"
));
pub(super) const MCP_CLOSED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/mcp/closed.txt"
));

/// 用户身份那一块的头一行、收尾一行（`profile.txt`）；MCP 服务的说明那一块的头一行的开头、收尾一行（`mcp/instructions.txt`）。
const USER_OPEN: &str = "<user>\n";
const USER_CLOSE: &str = "</user>\n";
const MCP_OPEN: &str = "<mcp-instructions server=\"";
const MCP_CLOSE: &str = "</mcp-instructions>\n";

/// 「工具使用教学」那一块（EG-1）的头一行、末一行（都带换行）：照它们认出整块。
fn guide_first() -> &'static str {
    let guide = super::super::core_text::GUIDE;
    guide.split_inclusive('\n').next().unwrap_or(guide)
}

fn guide_last() -> &'static str {
    let guide = super::super::core_text::GUIDE;
    guide.split_inclusive('\n').next_back().unwrap_or(guide)
}

/// MCP 服务的说明那一块的头一行里的服务名。
pub(super) fn mcp_name(line: &str) -> Option<&str> {
    line.strip_prefix(MCP_OPEN)?
        .split_once('"')
        .map(|(name, _)| name)
}

/// MCP 服务关了的那一句里的服务名。
fn mcp_closed_name(line: &str) -> Option<&str> {
    let (head, tail) = MCP_CLOSED.split_once("{name}")?;
    line.strip_prefix(head)?.strip_suffix(tail)
}

/// 一行一块的几类照开头认（本机、版本照模板里 `{` 前面的那一段）。
fn line_kind(one: &str) -> Option<Line> {
    let machine = super::super::core_text::machine_head();
    let version = super::super::core_text::version_head();
    [
        (machine, Line::Machine),
        (version, Line::Version),
        ("<env ", Line::Env),
        ("<session ", Line::Session),
        ("<model ", Line::Model),
        ("<litemiyu-tools ", Line::Tools),
    ]
    .into_iter()
    .find_map(|(head, kind)| one.starts_with(head).then_some(kind))
}

/// 本机那一行（`kind` 是 [`Line::Machine`]）后面紧跟着 Android 那一段的（[`super::super::machine_tail`]）接上，算在这一块里。
#[cfg(any(target_os = "android", test))]
fn with_tail<'a>(
    kind: Line,
    mut text: String,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
) -> String {
    if kind == Line::Machine
        && let Some(tail) = lines.next_if(|l| super::super::machine_tail(l.trim_end_matches('\n')))
    {
        text.push('\n');
        text.push_str(tail.trim_end_matches('\n'));
    }
    text
}

/// 一句话前面带的那几块照外壳认出来，照先后（[`super::facts`] 写的样子）。以前带的项目说明（[`old_docs`]）整块跳过。
pub(super) fn blocks(context: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut lines = context.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let one = line.trim_end_matches('\n');
        if let Some(kind) = line_kind(one) {
            let text = one.to_owned();
            // 本机那一行后面另起一行接着的那一段（Android 的程序，AD-18）算在这一块里；电脑上的程序没有这一段，不编（AD-106）。
            #[cfg(any(target_os = "android", test))]
            let text = with_tail(kind, text, &mut lines);
            out.push(Block::Line(kind, text));
        } else if line.starts_with(old_docs::OPEN_PREFIX) {
            take_until(&mut lines, old_docs::CLOSE, &mut String::new());
        } else if line.starts_with(memory::HEAD) {
            take_until(&mut lines, "</memory>\n", &mut String::new());
            out.push(Block::Memory);
        } else if line == guide_first() {
            take_until(&mut lines, guide_last(), &mut String::new());
            out.push(Block::Guide);
        } else if line == pin::open_line() {
            let mut inner = String::new();
            take_until(&mut lines, pin::close_line(), &mut inner);
            let inner = inner.strip_suffix(pin::close_line()).unwrap_or(&inner);
            out.push(Block::Skills(pin::listing_of(inner)));
        } else if line == pin::raw_open_line() {
            let mut listing = line.to_owned();
            while let Some(next) = lines.next_if(|l| l.starts_with("- ")) {
                listing.push_str(next);
            }
            out.push(Block::Skills(Some(
                listing.trim_end_matches('\n').to_owned(),
            )));
        } else if line == USER_OPEN {
            let mut block = line.to_owned();
            take_until(&mut lines, USER_CLOSE, &mut block);
            out.push(Block::Profile(Some(
                block.trim_end_matches('\n').to_owned(),
            )));
        } else if line == PROFILE_NONE {
            out.push(Block::Profile(None));
        } else if one == VENUE.trim_end() {
            out.push(Block::Venue);
        } else if let Some(name) = mcp_name(one) {
            let mut block = line.to_owned();
            take_until(&mut lines, MCP_CLOSE, &mut block);
            out.push(Block::Mcp(
                name.to_owned(),
                Some(block.trim_end_matches('\n').to_owned()),
            ));
        } else if let Some(name) = mcp_closed_name(line) {
            out.push(Block::Mcp(name.to_owned(), None));
        }
    }
    out
}

/// 一句话前面带的那几块各自的那一段字（照 [`blocks`] 的认法切，先后不变；认不出的那几行并在前一块里，开头认不出的自成一块）：
/// Anthropic 的请求里一块一个 `text`（同旧程序：每一块是一条单独的事实，2026-11-27 帮手四十三）。以前带的项目说明
/// （[`old_docs`]：换一份的那一句、接着的几份、截断的那一句）照旧切成一块，以前的会话发出去的和原来一样。
pub(crate) fn pieces(context: &str) -> Vec<&str> {
    let replaced_head = old_docs::REPLACED_PREFIX;
    let mut starts = vec![0];
    let mut at = 0;
    let mut until: Option<&str> = None;
    let mut in_docs = false;
    let mut in_listing = false;
    for line in context.split_inclusive('\n') {
        let here = at;
        at += line.len();
        if let Some(close) = until {
            if line == close {
                until = None;
            }
            continue;
        }
        if in_docs
            && (line.starts_with(old_docs::OPEN_PREFIX) || line.starts_with(old_docs::CUT_PREFIX))
        {
            if line.starts_with(old_docs::OPEN_PREFIX) {
                until = Some(old_docs::CLOSE);
            }
            continue;
        }
        in_docs = false;
        // 技能列表的原文：`- ` 开头的那几行接在头一行后面。
        if in_listing && line.starts_with("- ") {
            continue;
        }
        in_listing = false;
        let one = line.trim_end_matches('\n');
        let start = if line_kind(one).is_some()
            || line == PROFILE_NONE
            || one == VENUE.trim_end()
            || mcp_closed_name(line).is_some()
        {
            true
        } else if line.starts_with(old_docs::OPEN_PREFIX) || line.starts_with(replaced_head) {
            in_docs = true;
            if !line.starts_with(replaced_head) {
                until = Some(old_docs::CLOSE);
            }
            true
        } else if line.starts_with(memory::HEAD) {
            until = Some("</memory>\n");
            true
        } else if line == guide_first() {
            until = Some(guide_last());
            true
        } else if line == pin::open_line() {
            until = Some(pin::close_line());
            true
        } else if line == pin::raw_open_line() {
            in_listing = true;
            true
        } else if line == USER_OPEN {
            until = Some(USER_CLOSE);
            true
        } else if mcp_name(one).is_some() {
            until = Some(MCP_CLOSE);
            true
        } else {
            false
        };
        if start && here > 0 {
            starts.push(here);
        }
    }
    let mut out: Vec<&str> = Vec::with_capacity(starts.len());
    for (n, &from) in starts.iter().enumerate() {
        let to = starts.get(n + 1).copied().unwrap_or(context.len());
        if to > from {
            out.push(&context[from..to]);
        }
    }
    out
}

/// 接着往下收，到收尾的那一行（连它）为止。
fn take_until<'a>(
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    close: &str,
    into: &mut String,
) {
    for line in lines.by_ref() {
        into.push_str(line);
        if line == close {
            return;
        }
    }
}
