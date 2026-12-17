//! 工具结果那一条另带的几格（2026-11-27 帮手四十一，从 `record.rs` 拆出来）：交回的图（`images`）怎么写进 OpenAI Chat 的 `content`、
//! 读出来；这一步读过写过的文件（`files`，[`crate::tools::Done::files`]）；估用量时 `output` 有几个字节的字。

use std::io::{self, Write};

use lm2_json::raw::{elements, fields};

use super::{NEWLINE, chat, ends_with_newline, io_err, is_tool, joined};
use crate::drivers::Media;

/// 工具结果的 `content`（同旧程序 `openai_chat/messages.rs` 的 `tool`）：字照原样；带图的，模型看得了的图挪到这一串结果后面的一条
/// user 里（[`chat::moved`]），这里只写字，一个字都没有的写「只交回了图」那一句；看不了的每张图换成占位那一句接在字后面。什么都
/// 没有的写「没有输出」那一句。
pub(super) fn tool_content(
    output: Option<&[u8]>,
    images: Option<&[u8]>,
    media: &Media<'_>,
    out: &mut dyn Write,
) -> io::Result<()> {
    let output = output.filter(|o| o.len() > 2);
    let images = match images {
        Some(raw) => crate::drivers::media::images(raw).map_err(io_err)?,
        None => Vec::new(),
    };
    if images.is_empty() || media.sees {
        return match (output, images.is_empty()) {
            (Some(o), _) => out.write_all(o),
            (None, true) => out.write_all(&chat::literal(crate::drivers::media::NO_OUTPUT)),
            (None, false) => out.write_all(&chat::literal(crate::drivers::media::ATTACHMENTS_ONLY)),
        };
    }
    let omitted: Vec<Vec<u8>> = images
        .iter()
        .map(|i| chat::literal(&crate::drivers::media::omitted(i)))
        .collect();
    let mut parts: Vec<&[u8]> = Vec::new();
    for part in output.into_iter().chain(omitted.iter().map(Vec::as_slice)) {
        if parts.last().is_some_and(|last| !ends_with_newline(last)) {
            parts.push(NEWLINE);
        }
        parts.push(part);
    }
    joined(out, &parts)
}

/// 一条工具结果的 `output` 有几个字节的字（估用量，[`crate::turn::estimate::literal`]）。
pub fn tool_output_words(line: &[u8]) -> u64 {
    let mut words = 0;
    let _ = fields(line, &mut |key, v| {
        if key == "output" {
            words = crate::turn::estimate::literal(v);
        }
        Ok(())
    });
    words
}

/// 一条工具结果带的图（`images`）；不是工具结果的、没有图的是空的。
pub fn tool_images(line: &[u8]) -> io::Result<Vec<crate::drivers::media::Image>> {
    if !is_tool(line) {
        return Ok(Vec::new());
    }
    let mut images = None;
    fields(line, &mut |key, v| {
        if key == "images" {
            images = Some(v);
        }
        Ok(())
    })
    .map_err(io_err)?;
    match images {
        Some(raw) => crate::drivers::media::images(raw).map_err(io_err),
        None => Ok(Vec::new()),
    }
}

/// 一条工具结果记下的、这一步读过写过的文件（`files`，[`tool_with`]）；不是工具结果的、没有的是空的。
pub fn tool_files(line: &[u8]) -> Vec<(std::path::PathBuf, String)> {
    let mut out = Vec::new();
    // 经通道来的内层调用读过、写过的文件同样算模型看过的（CT-1）。
    if !is_tool(line) && !super::is_inner(line) {
        return out;
    }
    let _ = fields(line, &mut |key, v| {
        if key == "files" {
            elements(v, &mut |pair| {
                let mut two = Vec::new();
                elements(pair, &mut |s| {
                    let mut src = s;
                    two.push(lm2_json::Reader::new(&mut src).string()?);
                    Ok(())
                })?;
                if let [path, hash] = two.as_slice() {
                    out.push((std::path::PathBuf::from(path), hash.clone()));
                }
                Ok(())
            })?;
        }
        Ok(())
    });
    out
}
