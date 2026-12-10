//! OpenAI Chat 里人这一边的一条消息（阶段 2 块四 T18，照旧程序 `drivers/openai_chat/messages.rs` 的 `user`、`Pieces`）：字一段段
//! 照旧程序的拼法接（前一段不以换行结尾的中间接一个换行，空的一段不接）；看得了图的，带名字的图前后各一段标签，图写成一段
//! `image_url`（data URL，base64 边读边写），内容是几段的数组；看不了图的换成占位的那一句，照字接，内容还是一个字符串。
//!
//! 人这一边挨着的几块（摘要那一块、回合没走完的那一句、几句你说的话和它们的图、摘要请求的指令）并成一条（[`group`]，旧程序
//! `assemble/render.rs`：人这一边的块先攒着，碰到回答、工具结果再合成一条 user）。

use std::io::{self, Write};

use lm2_json::raw::fields;

use super::{NEWLINE, ends_with_newline, io_err, joined};
use crate::drivers::Media;
use crate::drivers::media::{self, Image};

/// 拼成的一段：几块 JSON 字符串的原文（接成一个字符串），或者一张图。
enum Seg<'a> {
    Text(Vec<&'a [u8]>),
    Image(&'a Image),
}

/// 一块字（几个原文直接接起来）是不是空的。
fn empty(block: &[&[u8]]) -> bool {
    block.iter().all(|lit| lit.len() <= 2)
}

/// 人这一边的一块：几个原文直接接起来的字、自己现编的一段字（[`Pieces::owned`] 的第几个）、一张图。
enum Plan<'a> {
    Borrowed(Vec<&'a [u8]>),
    Own(usize),
    Image(&'a Image),
}

/// 攒着的几块（照先后），写的时候再照拼法排成几段。
#[derive(Default)]
struct Pieces<'a> {
    plan: Vec<Plan<'a>>,
    owned: Vec<Vec<u8>>,
}

impl<'a> Pieces<'a> {
    fn text(&mut self, parts: Vec<&'a [u8]>) {
        self.plan.push(Plan::Borrowed(parts));
    }

    /// 一句话附的图：看得了的带名字的前后各一段标签，看不了的换成占位的那一句。
    fn images(&mut self, images: &'a [Image], media_of: &Media<'_>) {
        for image in images {
            // 太大的旧图换成一句说明（`drivers/fitted.rs`）。
            let left = if media_of.sees {
                crate::drivers::fitted::left_out(media_of, image)
            } else {
                None
            };
            if let Some(note) = left {
                self.plan.push(Plan::Own(self.owned.len()));
                self.owned.push(literal(&note));
            } else if media_of.sees {
                match media::tags(image) {
                    Some((open, close)) => {
                        self.plan.push(Plan::Own(self.owned.len()));
                        self.owned.push(literal(&open));
                        self.plan.push(Plan::Image(image));
                        self.plan.push(Plan::Own(self.owned.len()));
                        self.owned.push(literal(&close));
                    }
                    None => self.plan.push(Plan::Image(image)),
                }
            } else {
                self.plan.push(Plan::Own(self.owned.len()));
                self.owned.push(literal(&media::omitted(image)));
            }
        }
    }

    /// 写成一条 user：连着的几块字并成一段，中间照拼法接换行；有图的内容是几段的数组，没有的是一个字符串。
    fn write(&self, media_of: &Media<'_>, out: &mut dyn Write) -> io::Result<()> {
        let mut segs: Vec<Seg<'_>> = Vec::new();
        for step in &self.plan {
            let block: Vec<&[u8]> = match step {
                Plan::Borrowed(parts) => parts.clone(),
                Plan::Own(i) => vec![self.owned[*i].as_slice()],
                Plan::Image(image) => {
                    segs.push(Seg::Image(image));
                    continue;
                }
            };
            if empty(&block) {
                continue;
            }
            match segs.last_mut() {
                Some(Seg::Text(text)) => {
                    if text.last().is_some_and(|last| !ends_with_newline(last)) {
                        text.push(NEWLINE);
                    }
                    text.extend(block);
                }
                _ => segs.push(Seg::Text(block)),
            }
        }
        out.write_all(br#"{"role":"user","content":"#)?;
        if !segs.iter().any(|s| matches!(s, Seg::Image(_))) {
            match segs.first() {
                Some(Seg::Text(text)) => joined(out, text)?,
                _ => out.write_all(br#""""#)?,
            }
            return out.write_all(b"}");
        }
        out.write_all(b"[")?;
        for (i, seg) in segs.iter().enumerate() {
            if i > 0 {
                out.write_all(b",")?;
            }
            match seg {
                Seg::Text(text) => {
                    out.write_all(br#"{"type":"text","text":"#)?;
                    joined(out, text)?;
                    out.write_all(b"}")?;
                }
                Seg::Image(image) => {
                    out.write_all(br#"{"type":"image_url","image_url":{"url":"data:"#)?;
                    lm2_json::escape(out, &image.media_type)?;
                    out.write_all(b";base64,")?;
                    media::base64(media_of, image, out)?;
                    out.write_all(br#""}}"#)?;
                }
            }
        }
        out.write_all(b"]}")
    }
}

/// 写一句带图的话：`said` 是这一句的几块原文（环境说明、字，直接接起来），前后接 `before`、`after`。
pub(super) fn user(
    said: &[&[u8]],
    images: &[Image],
    before: Option<&[u8]>,
    after: Option<&[u8]>,
    media_of: &Media<'_>,
    out: &mut dyn Write,
) -> io::Result<()> {
    let mut pieces = Pieces::default();
    if let Some(b) = before {
        pieces.text(vec![b]);
    }
    pieces.text(said.to_vec());
    pieces.images(images, media_of);
    if let Some(a) = after {
        pieces.text(vec![a]);
    }
    pieces.write(media_of, out)
}

/// 挪出来的图放成一条 user（同旧程序 `openai_chat/messages.rs` 的 `flush`）：先一句说明，再照先后放这一串工具结果交回的图。
/// 没有图的什么都不写。
pub fn moved(images: &[Image], media_of: &Media<'_>, out: &mut dyn Write) -> io::Result<()> {
    if images.is_empty() {
        return Ok(());
    }
    let mut pieces = Pieces::default();
    pieces.plan.push(Plan::Own(0));
    pieces.owned.push(literal(media::ATTACHMENTS));
    pieces.images(images, media_of);
    pieces.write(media_of, out)
}

/// 人这一边并成一条的一块：一段字（JSON 字符串的原文，带引号），或者日志里你说的一句话（原文的一行）。
pub enum Part<'a> {
    Text(&'a [u8]),
    Said(&'a [u8]),
}

/// 一句话（日志的一行）里拼请求要的几格：环境说明、字、图。
struct Said<'a> {
    context: Option<&'a [u8]>,
    text: &'a [u8],
    images: Vec<Image>,
}

/// 人这一边挨着的几块并成一条 user（照先后，拼法同 [`user`]）。
///
/// # Errors
///
/// 日志里有读不懂的一行；读 blob、写 `out` 出的错。
pub fn group(parts: &[Part<'_>], media_of: &Media<'_>, out: &mut dyn Write) -> io::Result<()> {
    let mut said: Vec<Option<Said<'_>>> = Vec::with_capacity(parts.len());
    for part in parts {
        said.push(match part {
            Part::Text(_) => None,
            Part::Said(line) => Some(read_said(line)?),
        });
    }
    let mut pieces = Pieces::default();
    for (part, said) in parts.iter().zip(&said) {
        match (part, said) {
            (Part::Text(text), _) => pieces.text(vec![text]),
            (Part::Said(_), Some(s)) => {
                pieces.text(s.context.into_iter().chain([s.text]).collect());
                pieces.images(&s.images, media_of);
            }
            (Part::Said(_), None) => {}
        }
    }
    pieces.write(media_of, out)
}

fn read_said(line: &[u8]) -> io::Result<Said<'_>> {
    let (mut context, mut text, mut images) = (None, None, None);
    fields(line, &mut |key, v| {
        match key {
            "context" => context = Some(v),
            "text" => text = Some(v),
            "images" => images = Some(v),
            _ => {}
        }
        Ok(())
    })
    .map_err(io_err)?;
    let images = match images {
        Some(v) => media::images(v).map_err(io_err)?,
        None => Vec::new(),
    };
    Ok(Said {
        context,
        text: text.unwrap_or(br#""""#),
        images,
    })
}

pub(crate) fn literal(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 2);
    // 写进 Vec 不会出错。
    let _ = lm2_json::Writer::new(&mut out).string(text);
    out
}
