//! Anthropic 的请求编码（[`super`] 的模块文档）：先走一遍只排版（几条线上的消息、每条最后一块能打点的在哪、历史里有没有
//! 工具调用），再走一遍照原文写。

use std::io::{self, Write};
use std::ops::Range;

use super::common::{self, Call, Cursor, Entry, Kind, Line};
use super::replay::Replay;
use crate::drivers::{Frame, Item, Items, Media, media};

/// 打点的写法，一份请求里只有这一种：接在一块的最后一格后面。
const MARK: &[u8] = br#","cache_control":{"type":"ephemeral"}"#;

/// 这一家收的图片媒体类型：别的发过去报 400，换成占位那一句（同旧程序）。
const IMAGE_TYPES: [&str; 4] = ["image/jpeg", "image/png", "image/gif", "image/webp"];

/// 输出上限没有时写的（同旧程序 `FALLBACK_MAX_TOKENS`：这一家一定要写，现役模型都收的保守值）。
pub(super) const FALLBACK_MAX_TOKENS: u64 = 8192;

/// 开着思考的写法。
const ADAPTIVE: &[u8] = br#","thinking":{"type":"adaptive","display":"summarized"}"#;

pub(super) fn write(
    frame: &Frame<'_>,
    media: &Media<'_>,
    items: &mut dyn Items,
    out: &mut dyn Write,
) -> io::Result<()> {
    // 思考块回传哪几条（CT-7a1，[`Replay`]）：头一遍边排边定；定下的和头一遍做的不一样的（过期的不是最前面连续的一段、后面有
    // 一条重发时一个思考块都没带的）照定下的再排一遍。
    let bound = format!("\"{}\"", super::binding::fingerprint(frame));
    let replay = Replay::new(frame, bound.as_bytes());
    let mut plan = Wire::new(None, media, [None, None], replay.clone());
    items.each(&mut |item| plan.item(item))?;
    let settled = replay.settled(&plan.replay);
    if plan.replay.differs(&settled) {
        plan = Wire::new(None, media, [None, None], settled.clone());
        items.each(&mut |item| plan.item(item))?;
    }
    let marks = [plan.previous, plan.latest()];
    let called = plan.called;
    out.write_all(br#"{"model":"#)?;
    common::literal(out, frame.model)?;
    write!(
        out,
        r#","max_tokens":{}"#,
        frame.max_output.unwrap_or(FALLBACK_MAX_TOKENS)
    )?;
    let system = frame.system.filter(|s| !s.is_empty());
    if let Some(system) = system {
        out.write_all(br#","system":[{"type":"text","text":"#)?;
        common::literal(out, system)?;
        out.write_all(MARK)?;
        out.write_all(b"}]")?;
    }
    let tools = common::tools(frame.tools)?;
    // 没有工具、历史里也没有调用的不发；有调用的没有工具也发一个空的（这一家要带着调用的请求有 `tools`）。
    if !tools.is_empty() || called {
        out.write_all(br#","tools":["#)?;
        for (i, tool) in tools.iter().enumerate() {
            if i > 0 {
                out.write_all(b",")?;
            }
            out.write_all(br#"{"name":"#)?;
            out.write_all(tool.name)?;
            out.write_all(br#","description":"#)?;
            out.write_all(tool.description)?;
            out.write_all(br#","input_schema":"#)?;
            out.write_all(tool.parameters)?;
            // system 是空的，第一处打在最后一件工具上。
            if system.is_none() && i + 1 == tools.len() {
                out.write_all(MARK)?;
            }
            out.write_all(b"}")?;
        }
        out.write_all(b"]")?;
    }
    out.write_all(br#","messages":["#)?;
    let mut wire = Wire::new(Some(&mut *out), media, marks, settled);
    items.each(&mut |item| wire.item(item))?;
    wire.close()?;
    out.write_all(br#"],"stream":true"#)?;
    crate::drivers::write_temperature(out, crate::drivers::temperature_of(frame))?;
    match frame.effort {
        None => {}
        Some("off") => out.write_all(br#","thinking":{"type":"disabled"}"#)?,
        Some("on") => out.write_all(ADAPTIVE)?,
        Some(level) => {
            out.write_all(ADAPTIVE)?;
            out.write_all(br#","output_config":{"effort":"#)?;
            common::literal(out, level)?;
            out.write_all(b"}")?;
        }
    }
    out.write_all(b"}")
}

/// 回答里的一块，照写的先后。
enum Step {
    /// 带签名的思考：`reasoning` 里的那一截、签名的原文在 `kept` 里第几项。
    Thinking(Range<usize>, usize),
    /// 加密的思考：`kept` 里第几项。
    Redacted(usize),
    /// 正文：`text` 里的那一截。
    Text(Range<usize>),
    /// 第几次调用。
    Call(usize),
}

/// 线上的消息：相邻同角色的合成一条，一块都没有的不发。`out` 是 `None` 的只排版（不写字节）。
struct Wire<'o, 'm> {
    out: Option<&'o mut dyn Write>,
    media: &'m Media<'m>,
    /// 打在第几条线上的消息的第几块（上一次请求的末尾、这一次的末尾）。
    marks: [Option<(usize, usize)>; 2],
    /// 开着的那一条的角色。
    role: Option<&'static str>,
    /// 开着的那一条是第几条。
    m: usize,
    /// 开着的那一条写了几块。
    b: usize,
    /// 开着的那一条最后一块能打点的（思考块不能）。
    markable: Option<usize>,
    /// 最后一条 assistant 前面那一条最后一块能打点的。
    previous: Option<(usize, usize)>,
    /// 历史里有工具调用。
    called: bool,
    /// 思考块回传哪几条。
    replay: Replay<'m>,
}

impl<'o, 'm> Wire<'o, 'm> {
    fn new(
        out: Option<&'o mut dyn Write>,
        media: &'m Media<'m>,
        marks: [Option<(usize, usize)>; 2],
        replay: Replay<'m>,
    ) -> Wire<'o, 'm> {
        Wire {
            out,
            media,
            marks,
            role: None,
            m: 0,
            b: 0,
            markable: None,
            previous: None,
            called: false,
            replay,
        }
    }

    /// 最后一条线上的消息最后一块能打点的。
    fn latest(&self) -> Option<(usize, usize)> {
        self.role.and(self.markable).map(|b| (self.m, b))
    }

    fn close(&mut self) -> io::Result<()> {
        match (self.role, self.out.as_deref_mut()) {
            (Some(_), Some(out)) => out.write_all(b"]}"),
            _ => Ok(()),
        }
    }

    /// 写一块：`body` 写这一块除了收尾的 `}` 以外的字节；打了点的在最后一格后面接上打点。
    fn block(
        &mut self,
        role: &'static str,
        markable: bool,
        body: &mut dyn FnMut(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        if self.role == Some(role) {
            if let Some(out) = self.out.as_deref_mut() {
                out.write_all(b",")?;
            }
        } else {
            if role == "assistant" {
                self.previous = self.latest();
            }
            if let Some(out) = self.out.as_deref_mut() {
                if self.role.is_some() {
                    out.write_all(b"]},")?;
                }
                out.write_all(br#"{"role":""#)?;
                out.write_all(role.as_bytes())?;
                out.write_all(br#"","content":["#)?;
            }
            if self.role.is_some() {
                self.m += 1;
            }
            self.role = Some(role);
            self.b = 0;
            self.markable = None;
        }
        if let Some(out) = self.out.as_deref_mut() {
            body(out)?;
            if self.marks.contains(&Some((self.m, self.b))) {
                out.write_all(MARK)?;
            }
            out.write_all(b"}")?;
        }
        if markable {
            self.markable = Some(self.b);
        }
        self.b += 1;
        Ok(())
    }

    /// 一块字（JSON 字符串的原文，带引号）：空的不写，这一家不收空字。
    fn text(&mut self, role: &'static str, literal: &[u8]) -> io::Result<()> {
        if literal.len() <= 2 {
            return Ok(());
        }
        self.block(role, true, &mut |out| {
            out.write_all(br#"{"type":"text","text":"#)?;
            out.write_all(literal)
        })
    }

    /// 一块字（还没转义的）。
    fn said(&mut self, text: &str) -> io::Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.block("user", true, &mut |out| {
            out.write_all(br#"{"type":"text","text":"#)?;
            common::literal(out, text)
        })
    }

    fn item(&mut self, item: Item<'_>) -> io::Result<()> {
        let Some(raw) = item.line else {
            for part in [item.before, item.after].into_iter().flatten() {
                self.text("user", part)?;
            }
            return Ok(());
        };
        let line = common::line(raw)?;
        match line.kind {
            Kind::User => self.user(&line, item),
            Kind::Assistant => self.assistant(&line, raw),
            Kind::Tool => self.tool(&line),
        }
    }

    /// 你说的话：摘要那一块、环境说明、这一句、摘要请求的指令一块一块写（同旧程序，user 的块不拼），图跟在后面。环境说明里的几块
    /// （环境、会话编号、模型、记忆这些，旧程序是一条条事实）也各写一块（[`crate::prompt::context_pieces`]）。
    fn user(&mut self, line: &Line<'_>, item: Item<'_>) -> io::Result<()> {
        if let Some(before) = item.before {
            self.text("user", before)?;
        }
        if let Some(context) = line.context {
            let context = common::string(context);
            for piece in crate::prompt::context_pieces(&context) {
                self.said(piece)?;
            }
        }
        for part in [line.text, item.after].into_iter().flatten() {
            self.text("user", part)?;
        }
        let Some(raw) = line.images else {
            return Ok(());
        };
        for image in media::images(raw).map_err(common::bad)? {
            if !self.media.sees || !IMAGE_TYPES.contains(&image.media_type.as_str()) {
                self.said(&media::omitted(&image))?;
                continue;
            }
            // 太大的旧图换成一句说明（`drivers/fitted.rs`）。
            if let Some(note) = super::super::fitted::left_out(self.media, &image) {
                self.said(&note)?;
                continue;
            }
            let tags = media::tags(&image);
            if let Some((open, _)) = &tags {
                self.said(open)?;
            }
            let media = self.media;
            self.block("user", true, &mut |out| {
                out.write_all(br#"{"type":"image","source":{"type":"base64","media_type":"#)?;
                common::literal(out, &image.media_type)?;
                out.write_all(br#","data":""#)?;
                media::base64(media, &image, out)?;
                out.write_all(br#""}"#)
            })?;
            if let Some((_, close)) = &tags {
                self.said(close)?;
            }
        }
        Ok(())
    }

    /// 回答：照 `kept` 记的先后写带签名的思考、加密的思考、正文、调用；没有 `kept`（别家的、没有思考的）写正文、调用，思考
    /// 不写（发回去这一家报 400）。思考块回传不回传照 [`Replay`]。
    fn assistant(&mut self, line: &Line<'_>, raw: &[u8]) -> io::Result<()> {
        let calls = common::calls(line.calls)?;
        self.called |= !calls.is_empty();
        let text = Cursor::new(line.text).s;
        let thought = Cursor::new(line.reasoning).s;
        let entries = common::kept(line.kept, "anthropic", "blocks").unwrap_or_default();
        let steps = steps(line, &entries, calls.len()).unwrap_or_else(|| {
            let mut steps = vec![Step::Text(0..text.len())];
            steps.extend((0..calls.len()).map(Step::Call));
            steps
        });
        let thinks = steps
            .iter()
            .any(|step| matches!(step, Step::Thinking(..) | Step::Redacted(_)));
        let replayed = self.replay.keep(raw, thinks);
        for step in steps {
            match step {
                Step::Thinking(..) | Step::Redacted(_) if !replayed => {}
                Step::Thinking(r, e) => {
                    let Entry::Reasoning {
                        signature: Some(signature),
                        ..
                    } = entries[e]
                    else {
                        continue;
                    };
                    self.block("assistant", false, &mut |out| {
                        out.write_all(br#"{"type":"thinking","thinking":""#)?;
                        out.write_all(&thought[r.clone()])?;
                        out.write_all(br#"","signature":"#)?;
                        out.write_all(signature)
                    })?;
                }
                Step::Redacted(e) => {
                    let Entry::Redacted(data) = entries[e] else {
                        continue;
                    };
                    self.block("assistant", false, &mut |out| {
                        out.write_all(br#"{"type":"redacted_thinking","data":"#)?;
                        out.write_all(data)
                    })?;
                }
                Step::Text(r) if r.is_empty() => {}
                Step::Text(r) => self.block("assistant", true, &mut |out| {
                    out.write_all(br#"{"type":"text","text":""#)?;
                    out.write_all(&text[r.clone()])?;
                    out.write_all(b"\"")
                })?,
                Step::Call(k) => {
                    let call = calls[k];
                    self.block("assistant", true, &mut |out| tool_use(out, call))?;
                }
            }
        }
        Ok(())
    }

    /// 一次调用的结果：一块 `tool_result`，里面照 user 的写法一块一块写（同旧程序 `anthropic/messages.rs` 的 `tool`）：字一块，
    /// 交回的图能看的写成 `image`、看不了的换成占位那一句；一块都没有的写「没有输出」那一句；没成的另写 `is_error`。
    fn tool(&mut self, line: &Line<'_>) -> io::Result<()> {
        let (id, output, ok) = (line.id.unwrap_or(common::EMPTY), line.output, line.ok);
        let images = match line.images {
            Some(raw) => media::images(raw).map_err(common::bad)?,
            None => Vec::new(),
        };
        let pieces = match line.pieces {
            Some(raw) => Some(common::ranges(raw)?),
            None => None,
        };
        let media = self.media;
        self.block("user", true, &mut |out| {
            out.write_all(br#"{"type":"tool_result","tool_use_id":"#)?;
            out.write_all(id)?;
            out.write_all(br#","content":["#)?;
            let mut n = 0usize;
            let comma = |out: &mut dyn Write, n: &mut usize| {
                *n += 1;
                if *n > 1 { out.write_all(b",") } else { Ok(()) }
            };
            match (output.filter(|o| o.len() > 2), &pieces) {
                // 几段接起来的：一段写一块（同旧程序，一个结果块一块），空的不写。
                (Some(o), Some(pieces)) => {
                    let text = common::string(o);
                    for &(from, to) in pieces {
                        let Some(piece) = text.get(from..to).filter(|p| !p.is_empty()) else {
                            continue;
                        };
                        comma(out, &mut n)?;
                        out.write_all(br#"{"type":"text","text":"#)?;
                        common::literal(out, piece)?;
                        out.write_all(b"}")?;
                    }
                }
                (Some(o), None) => {
                    comma(out, &mut n)?;
                    out.write_all(br#"{"type":"text","text":"#)?;
                    out.write_all(o)?;
                    out.write_all(b"}")?;
                }
                (None, _) => {}
            }
            for image in &images {
                comma(out, &mut n)?;
                if !media.sees || !IMAGE_TYPES.contains(&image.media_type.as_str()) {
                    out.write_all(br#"{"type":"text","text":"#)?;
                    common::literal(out, &media::omitted(image))?;
                    out.write_all(b"}")?;
                    continue;
                }
                if let Some(note) = super::super::fitted::left_out(media, image) {
                    out.write_all(br#"{"type":"text","text":"#)?;
                    common::literal(out, &note)?;
                    out.write_all(b"}")?;
                    continue;
                }
                out.write_all(br#"{"type":"image","source":{"type":"base64","media_type":"#)?;
                common::literal(out, &image.media_type)?;
                out.write_all(br#","data":""#)?;
                media::base64(media, image, out)?;
                out.write_all(br#""}}"#)?;
            }
            if n == 0 {
                out.write_all(br#"{"type":"text","text":"#)?;
                common::literal(out, common::NO_OUTPUT)?;
                out.write_all(b"}")?;
            }
            out.write_all(b"]")?;
            if !ok {
                out.write_all(br#","is_error":true"#)?;
            }
            Ok(())
        })
    }
}

/// `tool_use` 一块（不带收尾）：参数是一个 JSON 对象的原样嵌进去，空的、坏的、别的值写 `{}`。
fn tool_use(out: &mut dyn Write, call: Call<'_>) -> io::Result<()> {
    out.write_all(br#"{"type":"tool_use","id":"#)?;
    out.write_all(call.id)?;
    out.write_all(br#","name":"#)?;
    out.write_all(call.name)?;
    out.write_all(br#","input":"#)?;
    match common::object(call.args) {
        Some(args) => out.write_all(args.as_bytes()),
        None => out.write_all(b"{}"),
    }
}

/// 照 `kept` 排回答里的几块：长度对不上、调用的编号不对的交回 `None`（照没有 `kept` 写）。`kept` 没记到的正文、调用接在
/// 最后。
fn steps(line: &Line<'_>, entries: &[Entry<'_>], calls: usize) -> Option<Vec<Step>> {
    if entries.is_empty() {
        return None;
    }
    let mut text = Cursor::new(line.text);
    let mut thought = Cursor::new(line.reasoning);
    let mut used = vec![false; calls];
    let mut steps = Vec::with_capacity(entries.len() + 1);
    for (e, entry) in entries.iter().enumerate() {
        match *entry {
            Entry::Reasoning { len, signature, .. } => {
                let r = thought.take(len)?;
                if signature.is_some() {
                    steps.push(Step::Thinking(r, e));
                }
            }
            Entry::Redacted(_) => steps.push(Step::Redacted(e)),
            Entry::Text(len) | Entry::Phased(len, _) => steps.push(Step::Text(text.take(len)?)),
            Entry::Call(k) => {
                if *used.get(k)? {
                    return None;
                }
                used[k] = true;
                steps.push(Step::Call(k));
            }
        }
    }
    steps.push(Step::Text(text.rest()));
    steps.extend((0..calls).filter(|&k| !used[k]).map(Step::Call));
    Some(steps)
}
