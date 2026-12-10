//! 一次调用回来的换成交给模型的结果（照旧程序 `mcp/result.rs`、`mcp/tool.rs`、`mcp/content.rs` 的 `Called::read`）：
//!
//! - 文字照原文；声音、二进制的资源写一行说没给模型看（`core/mcp/not-shown.txt`）；链接写成 `[名字](地址)`；带文字的资源照
//!   文字；认不出的照紧凑的 JSON；一段文字都没有、有结构化结果的照紧凑的 JSON。几段之间照旧程序的拼法接换行。
//! - 文字加起来超过 [`LIMIT`] 个字符的留前面那么多，末尾写一行截掉了多少（`core/mcp/cut.txt`）。
//! - 一个字都没有的照旧程序写 `(no output)`（`core/drivers/no-output.txt`）。`isError` 的算出错。
//! - 起不来、等着时断了的说暂时不可用；到了时限说没在 N 秒内答完；服务回 JSON-RPC 的错照它的原话；写法不对、要补信息的照
//!   工具出了内部错误说；人停了这一轮的照被打断说（`core/tool-results/`）。
//!
//! - 图片（2026-11-27 帮手四十一照旧程序接上）：照 `read` 认的四种、解得开、量得出宽高、不超上限的交回成图（[`Done::images`]，
//!   会话写日志时存成 blob，驱动照各家的写法放）；别的同声音一样写一行说没给模型看。只有图、没有字的结果不写「没有输出」，由驱动
//!   写「只交回了图」那一句。
//!
//! 旧程序每一段字是一块：Anthropic 的 `tool_result` 里一段写一块，另两种接口照拼法接成一段。这里接成一段字，另记每一段的范围
//! （[`Done::with_pieces`]），Anthropic 照它分块。

use super::failed::Failed;
use super::json::J;
use crate::tools::{Done, Said};

/// 文字最多留几个字符（同 Claude Code 给 MCP 结果设的上限）。
pub(crate) const LIMIT: usize = 100_000;

/// 没写类型的二进制资源算什么类型。
const OCTETS: &str = "application/octet-stream";

macro_rules! core_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/",
            $path
        ))
    };
}

const NOT_SHOWN: &str = core_text!("mcp/not-shown.txt");
const CUT: &str = core_text!("mcp/cut.txt");
const NO_OUTPUT: &str = core_text!("drivers/no-output.txt");
const UNAVAILABLE: &str = core_text!("tool-results/unavailable.txt");
const TIMED_OUT: &str = core_text!("tool-results/timed-out.txt");
const CRASHED: &str = core_text!("tool-results/crashed.txt");
const CANCELLED: &str = core_text!("tool-results/cancelled-running.txt");
const UNKNOWN: &str = core_text!("tool-results/unknown.txt");

#[optimize(size)]
fn fill(template: &str, fields: &[(&str, &str)]) -> String {
    let mut out = template.to_owned();
    for (k, v) in fields {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

#[optimize(size)]
fn said(key: &'static str, fields: &[(&'static str, &str)]) -> Option<Said> {
    Some(Said {
        key,
        fields: fields.iter().map(|(k, v)| (*k, (*v).to_owned())).collect(),
        one: false,
    })
}

/// 一次调用回来的 `result`（`tools/call` 的结果原样）换成结局。
#[optimize(size)]
pub(crate) fn done(result: &J) -> Done {
    let mut pieces: Vec<String> = Vec::new();
    let mut images = Vec::new();
    let mut texted = false;
    let items = result
        .get("content")
        .and_then(J::as_array)
        .unwrap_or_default();
    for item in items {
        let text = |value: &J, key: &str| value.text(key).map(str::to_owned);
        let piece = match item.text("type") {
            Some("text") => text(item, "text").inspect(|_| texted = true),
            Some("image") if let Some(picture) = item.text("data").and_then(picture) => {
                images.push(picture);
                continue;
            }
            Some("image" | "audio") => text(item, "data")
                .zip(text(item, "mimeType"))
                .map(|(data, mime)| not_shown(&mime, &data)),
            Some("resource_link") => text(item, "uri").map(|uri| match text(item, "name") {
                Some(name) => format!("[{name}]({uri})"),
                None => uri,
            }),
            Some("resource") => item.get("resource").and_then(|resource| {
                let uri = text(resource, "uri")?;
                Some(match (text(resource, "text"), text(resource, "blob")) {
                    (Some(text), _) => {
                        texted = true;
                        text
                    }
                    (None, Some(blob)) => {
                        not_shown(resource.text("mimeType").unwrap_or(OCTETS), &blob)
                    }
                    (None, None) => uri,
                })
            }),
            _ => None,
        };
        pieces.push(piece.unwrap_or_else(|| compact(item)));
    }
    if !texted && let Some(structured) = result.get("structuredContent").filter(|v| **v != J::Null)
    {
        pieces.push(compact(structured));
    }
    let mut output = String::new();
    let mut ranges = Vec::new();
    for piece in cut(pieces) {
        join(&mut output, &piece);
        if !piece.is_empty() {
            ranges.push((output.len() - piece.len(), output.len()));
        }
    }
    if output.is_empty() && images.is_empty() {
        output = NO_OUTPUT.to_owned();
    }
    Done {
        ok: result.get("isError").and_then(J::as_bool) != Some(true),
        output,
        said: None,
        ..Done::default()
    }
    .with_images(images)
    .with_pieces(ranges)
}

/// base64 的 `data` 认成一张图（同旧程序 `mcp/result.rs` 的 `image`）：解得开、是 `read` 认的四种、量得出宽高、不超上限（5 MB、
/// 最长边 2000 像素，[`crate::picture::admit`]）的才算；别的照不是图的写一行说明（`not-shown`）。2026-12-03 起缩过大图，2026-12-08
/// 拿掉了（PX-1）。
#[optimize(size)]
fn picture(data: &str) -> Option<crate::tools::Picture> {
    let bytes = crate::attach::from_base64(data)?;
    let (media_type, width, height) = crate::picture::admit(&bytes, bytes.len() as u64).ok()?;
    Some(crate::tools::Picture {
        bytes,
        media_type: media_type.to_owned(),
        width,
        height,
    })
}

/// 没成的一次调用：`name` 是请求里的工具名，`timeout_ms` 是这个服务的时限。
#[optimize(size)]
pub(crate) fn failed(name: &str, timeout_ms: u64, why: Failed) -> Done {
    let (output, said) = match why {
        Failed::Closed => (
            fill(UNAVAILABLE, &[("name", name)]),
            said("core/tool-results/unavailable", &[("name", name)]),
        ),
        Failed::TimedOut => {
            let seconds = timeout_ms.div_ceil(1000).to_string();
            let fields = [("name", name), ("seconds", seconds.as_str())];
            (
                fill(TIMED_OUT, &fields),
                said("core/tool-results/timed-out", &fields),
            )
        }
        Failed::Stopped => (
            CANCELLED.to_owned(),
            said("core/tool-results/cancelled-running", &[]),
        ),
        // 服务回的错照原话，太长的同正常结果一样截到 [`LIMIT`] 个字（清单戊 2：原来不截，最多可以有 64 MiB，原样进日志、之后每次
        // 请求都带着它）。
        Failed::Rpc { message, .. } => {
            let mut output = String::new();
            for piece in cut(vec![message]) {
                join(&mut output, &piece);
            }
            (output, None)
        }
        _ => (
            fill(CRASHED, &[("name", name)]),
            said("core/tool-results/crashed", &[("name", name)]),
        ),
    };
    Done {
        ok: false,
        output,
        said,
        ..Done::default()
    }
}

/// 名字像 MCP 的工具、这时没有这一件（服务关掉了、没列出来）：照执行器替目录里没有的工具写的那一句。
#[optimize(size)]
pub(crate) fn unknown(name: &str) -> Done {
    Done {
        ok: false,
        output: fill(UNKNOWN, &[("name", name)]),
        said: said("core/tool-results/unknown", &[]),
        ..Done::default()
    }
}

/// 照 serde_json 的 `to_string` 写的紧凑的一行（键照字节序排）。
#[optimize(size)]
fn compact(value: &J) -> String {
    let mut out = Vec::new();
    if !value.canonical(&mut out) {
        out.clear();
        value.write(&mut out);
    }
    String::from_utf8(out).unwrap_or_default()
}

/// 不给模型看的一样东西：类型 `mime`，base64 的 `data` 解出来多少字节（照长度算，不解）。
#[optimize(size)]
fn not_shown(mime: &str, data: &str) -> String {
    let bytes = (data.trim_end_matches('=').len() * 3 / 4).to_string();
    fill(NOT_SHOWN, &[("mime", mime), ("bytes", &bytes)])
        .trim_end()
        .to_owned()
}

/// 文字加起来超过 [`LIMIT`] 个字符的，留前面那么多（截在中间的那一段截短，后面的不要），末尾加一段说截掉了多少。
#[optimize(size)]
fn cut(pieces: Vec<String>) -> Vec<String> {
    let total: usize = pieces.iter().map(|piece| piece.chars().count()).sum();
    if total <= LIMIT {
        return pieces;
    }
    let mut left = LIMIT;
    let mut kept = Vec::new();
    for piece in pieces {
        if left == 0 {
            break;
        }
        match piece.char_indices().nth(left) {
            Some((at, _)) => {
                kept.push(piece[..at].to_owned());
                left = 0;
            }
            None => {
                left -= piece.chars().count();
                kept.push(piece);
            }
        }
    }
    let cut = (total - LIMIT).to_string();
    kept.push(fill(CUT, &[("cut", &cut)]).trim_end().to_owned());
    kept
}

/// 几段字接成一段（同旧驱动 `media.rs` 的 `join`）：空的不接；前面不是换行结尾的先接一个换行。
#[optimize(size)]
fn join(into: &mut String, next: &str) {
    if next.is_empty() {
        return;
    }
    if !into.is_empty() && !into.ends_with('\n') {
        into.push('\n');
    }
    into.push_str(next);
}

#[cfg(test)]
#[path = "result_tests.rs"]
mod tests;
