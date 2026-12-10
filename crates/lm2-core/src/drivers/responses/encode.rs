//! Responses 的请求编码（[`super`] 的模块文档）：一遍写完，`input` 里一条记录写成一项或几项。

use std::io::{self, Write};
use std::ops::Range;

use crate::drivers::anthropic::common::{self, Call, Cursor, Entry, Kind, Line};
use crate::drivers::{Frame, Item, Items, Media, media};
use crate::record::ends_with_newline;

pub(super) fn write(
    frame: &Frame<'_>,
    media: &Media<'_>,
    items: &mut dyn Items,
    out: &mut dyn Write,
) -> io::Result<()> {
    out.write_all(br#"{"model":"#)?;
    common::literal(out, frame.model)?;
    if let Some(system) = frame.system.filter(|s| !s.is_empty()) {
        out.write_all(br#","instructions":"#)?;
        common::literal(out, system)?;
    }
    out.write_all(br#","input":["#)?;
    let mut input = Input {
        out: &mut *out,
        media,
        first: true,
        called: false,
    };
    items.each(&mut |item| input.item(item))?;
    let called = input.called;
    out.write_all(b"]")?;
    let tools = common::tools(frame.tools)?;
    // 没有工具、历史里也没有调用的不发；有调用的没有工具也发一个空的。
    if !tools.is_empty() || called {
        out.write_all(br#","tools":["#)?;
        for (i, tool) in tools.iter().enumerate() {
            if i > 0 {
                out.write_all(b",")?;
            }
            out.write_all(br#"{"type":"function","name":"#)?;
            out.write_all(tool.name)?;
            out.write_all(br#","description":"#)?;
            out.write_all(tool.description)?;
            out.write_all(br#","parameters":"#)?;
            out.write_all(tool.parameters)?;
            // 一定写假的：这一家默认严格，严格模式要每个参数都必填。
            out.write_all(br#","strict":false}"#)?;
        }
        out.write_all(b"]")?;
    }
    out.write_all(br#","store":false,"stream":true"#)?;
    if let Some(limit) = frame.max_output {
        write!(out, r#","max_output_tokens":{limit}"#)?;
    }
    crate::drivers::write_temperature(out, frame.temperature)?;
    match frame.effort {
        // 这一家没有开关：`on` 什么都不加。
        None | Some("on") => {}
        Some("off") => out.write_all(br#","reasoning":{"effort":"none"}"#)?,
        Some(level) => {
            out.write_all(br#","reasoning":{"effort":"#)?;
            common::literal(out, level)?;
            out.write_all(br#","summary":"auto"},"include":["reasoning.encrypted_content"]"#)?;
        }
    }
    out.write_all(b"}")
}

struct Input<'o, 'm> {
    out: &'o mut dyn Write,
    media: &'m Media<'m>,
    /// 还没写过一项。
    first: bool,
    /// 历史里有工具调用。
    called: bool,
}

/// 回答里的一项：思考（`reasoning` 里的那一截、`kept` 里第几项）、正文（`text` 里的那一截）、第几次调用。
enum Step {
    Reasoning(Range<usize>, usize),
    Text(Range<usize>),
    Call(usize),
}

impl Input<'_, '_> {
    /// 一项的开头：前面有项的接一个逗号。
    fn next(&mut self) -> io::Result<()> {
        if !self.first {
            self.out.write_all(b",")?;
        }
        self.first = false;
        Ok(())
    }

    fn item(&mut self, item: Item<'_>) -> io::Result<()> {
        let Some(raw) = item.line else {
            return self.user([item.before, item.after, None, None], &[]);
        };
        let line = common::line(raw)?;
        match line.kind {
            Kind::User => {
                let images = match line.images {
                    Some(raw) => media::images(raw).map_err(common::bad)?,
                    None => Vec::new(),
                };
                self.user([item.before, line.context, line.text, item.after], &images)
            }
            Kind::Assistant => self.assistant(&line),
            // 工具的结果：内容照你说的话的写法（同旧程序 `openai_responses/input.rs`），图放在里面；一个字都没有的写「没有输出」。
            Kind::Tool => {
                let images = match line.images {
                    Some(raw) => media::images(raw).map_err(common::bad)?,
                    None => Vec::new(),
                };
                self.next()?;
                self.out
                    .write_all(br#"{"type":"function_call_output","call_id":"#)?;
                self.out.write_all(line.id.unwrap_or(common::EMPTY))?;
                self.out.write_all(br#","output":"#)?;
                let output = line.output.filter(|o| o.len() > 2);
                self.content([output, None, None, None], &images, Some(common::NO_OUTPUT))?;
                self.out.write_all(b"}")
            }
        }
    }

    /// 你说的话：几块字照 OpenAI Chat 的拼法接成一段（前一块不以换行结尾的中间接一个换行，空的不接）；模型看得了图、带着图的
    /// 分成几段（`input_text`、`input_image`），看不了的图换成占位那一句接进字里。
    fn user(&mut self, said: [Option<&[u8]>; 4], images: &[media::Image]) -> io::Result<()> {
        self.next()?;
        self.out.write_all(br#"{"role":"user","content":"#)?;
        self.content(said, images, None)?;
        self.out.write_all(b"}")
    }

    /// 一段内容（你说的话、工具的结果）：字照拼法接成一个字符串；模型看得了图、带着图的分成几段（`input_text`、`input_image`），
    /// 看不了的图换成占位那一句接进字里。不分段又一个字都没有的写 `empty`（工具的结果写「没有输出」）。
    fn content(
        &mut self,
        said: [Option<&[u8]>; 4],
        images: &[media::Image],
        empty: Option<&str>,
    ) -> io::Result<()> {
        let out = &mut *self.out;
        let parts = self.media.sees && !images.is_empty();
        let mut run = Run {
            parts,
            ..Run::default()
        };
        if parts {
            out.write_all(b"[")?;
        } else {
            out.write_all(b"\"")?;
        }
        for literal in said.into_iter().flatten() {
            run.raw(
                out,
                common::inner(Some(literal)),
                ends_with_newline(literal),
            )?;
        }
        for image in images {
            if !parts {
                run.said(out, &media::omitted(image))?;
                continue;
            }
            // 太大的旧图换成一句说明（`drivers/fitted.rs`）。
            if let Some(note) = super::super::fitted::left_out(self.media, image) {
                run.said(out, &note)?;
                continue;
            }
            let tags = media::tags(image);
            if let Some((open, _)) = &tags {
                run.said(out, open)?;
            }
            run.part(out)?;
            out.write_all(br#"{"type":"input_image","image_url":"data:"#)?;
            lm2_json::escape(out, &image.media_type)?;
            out.write_all(b";base64,")?;
            media::base64(self.media, image, out)?;
            out.write_all(br#""}"#)?;
            if let Some((_, close)) = &tags {
                run.said(out, close)?;
            }
        }
        if parts {
            run.close(out)?;
            out.write_all(b"]")
        } else {
            if !run.any
                && let Some(empty) = empty
            {
                run.said(out, empty)?;
            }
            out.write_all(b"\"")
        }
    }

    /// 回答：照 `kept` 记的先后写加密的思考、正文（连着的接成一项）、调用；没有 `kept` 的写正文、调用，思考不写（`store` 是
    /// 假的，没有加密内容这一家认不出）。调用不写 `id`（服务端没存，写了会去找）。
    fn assistant(&mut self, line: &Line<'_>) -> io::Result<()> {
        let calls = common::calls(line.calls)?;
        self.called |= !calls.is_empty();
        let text = Cursor::new(line.text).s;
        let thought = Cursor::new(line.reasoning).s;
        let entries = common::kept(line.kept, "openai-responses", "items").unwrap_or_default();
        let steps = steps(line, &entries, calls.len()).unwrap_or_else(|| {
            let mut steps = vec![Step::Text(0..text.len())];
            steps.extend((0..calls.len()).map(Step::Call));
            steps
        });
        let mut pending: Option<Range<usize>> = None;
        for step in steps {
            match step {
                Step::Text(r) => match &mut pending {
                    Some(p) if p.end == r.start => p.end = r.end,
                    _ => {
                        self.flush(text, pending.take())?;
                        pending = Some(r);
                    }
                },
                Step::Reasoning(r, e) => {
                    let Entry::Reasoning {
                        id: Some(id),
                        encrypted: Some(encrypted),
                        ..
                    } = entries[e]
                    else {
                        continue;
                    };
                    self.flush(text, pending.take())?;
                    self.next()?;
                    self.out.write_all(br#"{"type":"reasoning","id":"#)?;
                    self.out.write_all(id)?;
                    if r.is_empty() {
                        self.out.write_all(br#","summary":[]"#)?;
                    } else {
                        self.out
                            .write_all(br#","summary":[{"type":"summary_text","text":""#)?;
                        self.out.write_all(&thought[r])?;
                        self.out.write_all(br#""}]"#)?;
                    }
                    self.out.write_all(br#","encrypted_content":"#)?;
                    self.out.write_all(encrypted)?;
                    self.out.write_all(b"}")?;
                }
                Step::Call(k) => {
                    self.flush(text, pending.take())?;
                    self.call(calls[k])?;
                }
            }
        }
        self.flush(text, pending)
    }

    /// 攒着的正文写成一项 `{"role":"assistant","content":<字>}`；空的不写。
    fn flush(&mut self, text: &[u8], range: Option<Range<usize>>) -> io::Result<()> {
        let Some(r) = range.filter(|r| !r.is_empty()) else {
            return Ok(());
        };
        self.next()?;
        self.out.write_all(br#"{"role":"assistant","content":""#)?;
        self.out.write_all(&text[r])?;
        self.out.write_all(br#""}"#)
    }

    /// 一次调用：参数是一个 JSON 对象的照抄（还是那个字符串），空的、坏的写 `"{}"`。
    fn call(&mut self, call: Call<'_>) -> io::Result<()> {
        self.next()?;
        self.out
            .write_all(br#"{"type":"function_call","call_id":"#)?;
        self.out.write_all(call.id)?;
        self.out.write_all(br#","name":"#)?;
        self.out.write_all(call.name)?;
        self.out.write_all(br#","arguments":"#)?;
        if common::object(call.args).is_some() {
            self.out.write_all(call.args)?;
        } else {
            self.out.write_all(br#""{}""#)?;
        }
        self.out.write_all(b"}")
    }
}

/// 拼一段字（去掉引号的 JSON 字符串原文接在一起）：分段的（`parts`）照需要开一段 `input_text`。
#[derive(Default)]
struct Run {
    parts: bool,
    /// 这一段开了（分段的才有开关；不分段的整个内容就是一段）。
    open: bool,
    /// 这一段写过字。
    any: bool,
    /// 写过的最后一块以换行结尾。
    newline: bool,
    /// 写了几段（逗号用）。
    count: usize,
}

impl Run {
    fn raw(&mut self, out: &mut dyn Write, inner: &[u8], newline: bool) -> io::Result<()> {
        if inner.is_empty() {
            return Ok(());
        }
        if self.parts && !self.open {
            if self.count > 0 {
                out.write_all(b",")?;
            }
            out.write_all(br#"{"type":"input_text","text":""#)?;
            self.open = true;
        }
        if self.any && !self.newline {
            out.write_all(br"\n")?;
        }
        out.write_all(inner)?;
        self.any = true;
        self.newline = newline;
        Ok(())
    }

    fn said(&mut self, out: &mut dyn Write, text: &str) -> io::Result<()> {
        let mut escaped = Vec::with_capacity(text.len());
        lm2_json::escape(&mut escaped, text)?;
        self.raw(out, &escaped, text.ends_with('\n'))
    }

    /// 收一段 `input_text`（开着的话）。
    fn close(&mut self, out: &mut dyn Write) -> io::Result<()> {
        if self.open {
            out.write_all(br#""}"#)?;
            self.open = false;
            self.any = false;
            self.newline = false;
            self.count += 1;
        }
        Ok(())
    }

    /// 接着写一段别的（图）：收了开着的字，前面有段的接逗号。
    fn part(&mut self, out: &mut dyn Write) -> io::Result<()> {
        self.close(out)?;
        if self.count > 0 {
            out.write_all(b",")?;
        }
        self.count += 1;
        Ok(())
    }
}

/// 照 `kept` 排回答里的几项（同 Anthropic 的 `steps`）：对不上的交回 `None`。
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
            Entry::Reasoning { len, .. } => steps.push(Step::Reasoning(thought.take(len)?, e)),
            Entry::Text(len) => steps.push(Step::Text(text.take(len)?)),
            Entry::Call(k) => {
                if *used.get(k)? {
                    return None;
                }
                used[k] = true;
                steps.push(Step::Call(k));
            }
            Entry::Redacted(_) => {}
        }
    }
    steps.push(Step::Text(text.rest()));
    steps.extend((0..calls).filter(|&k| !used[k]).map(Step::Call));
    Some(steps)
}
