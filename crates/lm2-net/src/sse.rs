//! SSE（`text/event-stream`）的读法。

use std::io::{self, BufRead};

/// 攒的字超过这么多的，用完还掉（偶尔一个很长的事件不让缓冲一直留着那么大）。
const KEEP: usize = 64 * 1024;

/// 一行、一个事件最多多少字节（清单戊 2，2026-11-28 帮手八十一）：16 MiB。一条合理的事件里最大的是把整次回答再交一遍的那种
/// （Responses 的 `response.completed`、`response.output_item.done`）：现在的模型一次最多输出十几万 token，正文、思考、工具参数
/// 照 JSON 转义（中文写成 `\uXXXX` 时一个字六个字节）也就几 MB；一张生成的图写成 base64 是几 MB。16 MiB 留了几倍的余地。
/// 旧程序是 64 MiB；这么大的只会是对方坏了（`base_url` 指错、一直吐数据不换行的），早点停下少占内存。
pub const EVENT_LIMIT: usize = 16 * 1024 * 1024;
/// 一次读下来所有事件的 `data` 加起来最多多少字节：64 MiB。回答的每个字都从事件里来（还会再交一两遍：增量一遍、完了的那一项
/// 一遍、`response.completed` 一遍），所以它也管住了一次回答攒的总量。
pub const TOTAL_LIMIT: u64 = 64 * 1024 * 1024;

/// 超了上限的错（装在 `InvalidData` 的 [`io::Error`] 里，[`Sse::too_big`] 认它）：原话照旧程序。
#[derive(Debug)]
struct TooBig(String);

impl std::fmt::Display for TooBig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TooBig {}

/// SSE（`text/event-stream`）一个事件一个事件地读：照 WHATWG 的规矩，`data:` 的几行用 `\n` 接起来，空行结束一个事件，
/// `:` 开头的注释和 `id`、`retry` 这几格不管（`event` 的名字留着给 [`Sse::event`]）。行尾 `\n`、`\r\n`、`\r` 都认，流开头的
/// BOM 去掉。和 WHATWG 不同的一处：最后一个事件后面没有空行的也交出来。
pub struct Sse<'a> {
    src: &'a mut dyn BufRead,
    /// 正在读的一行。
    line: Vec<u8>,
    data: String,
    /// 上一个交出的事件的名字，和正在读的事件的名字。
    event: String,
    pending: String,
    /// 上一行以 `\r` 结尾：紧跟的 `\n` 是同一个行尾。
    skip_lf: bool,
    started: bool,
    /// 上一个交出的事件后面没有空行、是流完了才冲出来的（[`Sse::cut`]）。
    cut: bool,
    /// 一行、一个事件、所有事件加起来的上限（[`Sse::limits`]），和已经交出的字节数。
    max_event: usize,
    max_total: u64,
    total: u64,
}

impl<'a> Sse<'a> {
    pub fn new(src: &'a mut dyn BufRead) -> Sse<'a> {
        Sse {
            src,
            line: Vec::new(),
            data: String::new(),
            event: String::new(),
            pending: String::new(),
            skip_lf: false,
            started: false,
            cut: false,
            max_event: EVENT_LIMIT,
            max_total: TOTAL_LIMIT,
            total: 0,
        }
    }

    /// 换掉上限：一行、一个事件最多 `event` 字节，所有事件加起来最多 `total` 字节（默认是 [`EVENT_LIMIT`]、[`TOTAL_LIMIT`]）。
    #[must_use]
    pub fn limits(mut self, event: usize, total: u64) -> Sse<'a> {
        self.max_event = event;
        self.max_total = total;
        self
    }

    /// `e` 是超了上限的错（[`Sse::next`] 交出的）。它的原话是给人看的那一句：「流里一条事件超过 16 MiB，不再往下读」这类。
    pub fn too_big(e: &io::Error) -> bool {
        e.get_ref().is_some_and(|inner| inner.is::<TooBig>())
    }

    fn over(&self, what: &str) -> io::Error {
        let message = match what {
            "event" => format!("流里一条事件超过 {} MiB，不再往下读", self.max_event >> 20),
            _ => format!("一次回答超过 {} MiB，不再往下读", self.max_total >> 20),
        };
        io::Error::new(io::ErrorKind::InvalidData, TooBig(message))
    }

    /// 下一个事件的 `data`。流完了交回 `None`；最后一个事件后面没有空行的也交出来。不是 UTF-8 的报 `InvalidData`；一行、一个
    /// 事件、加起来超了上限的也报 `InvalidData`（[`Sse::too_big`] 认得出），不再往下读。
    // 交回的 `&str` 借着自己的缓冲，做不成 `Iterator`；名字是定好的接口。
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> io::Result<Option<&str>> {
        if self.data.capacity() > KEEP {
            self.data = String::new();
        }
        self.data.clear();
        self.cut = false;
        let mut has_data = false;
        loop {
            if !self.read_line()? {
                if !has_data {
                    return Ok(None);
                }
                self.cut = true;
                break;
            }
            let mut line = &self.line[..];
            if !self.started {
                self.started = true;
                line = line.strip_prefix("\u{feff}".as_bytes()).unwrap_or(line);
            }
            if line.is_empty() {
                if has_data {
                    break;
                }
                self.pending.clear();
                continue;
            }
            let (field, value) = match line.iter().position(|&b| b == b':') {
                Some(0) => continue,
                Some(i) => (
                    &line[..i],
                    line[i + 1..].strip_prefix(b" ").unwrap_or(&line[i + 1..]),
                ),
                None => (line, &[][..]),
            };
            match field {
                b"data" => {
                    if has_data {
                        self.data.push('\n');
                    }
                    self.data.push_str(utf8(value)?);
                    has_data = true;
                    if self.data.len() > self.max_event {
                        return Err(self.over("event"));
                    }
                }
                b"event" => {
                    self.pending.clear();
                    self.pending.push_str(utf8(value)?);
                }
                _ => {}
            }
        }
        self.total += self.data.len() as u64;
        if self.total > self.max_total {
            return Err(self.over("total"));
        }
        std::mem::swap(&mut self.event, &mut self.pending);
        self.pending.clear();
        Ok(Some(&self.data))
    }

    /// 上一个交出的事件后面没有空行：流完了才冲出来的，它是断在半路上的（同旧程序 `sse.finish()` 冲出来的那一条，2026-11-28
    /// 帮手四十九：解不开的这一条算「流断在半段 JSON 上」，空行结束了的算「流里有一段不是 JSON」）。
    pub fn cut(&self) -> bool {
        self.cut
    }

    /// 上一个事件的 `event` 名字（没写的是空的）。
    pub fn event(&self) -> &str {
        &self.event
    }

    /// 读一行进 `self.line`（不带行尾）。流完了、一个字也没有的交回 `false`。
    fn read_line(&mut self) -> io::Result<bool> {
        if self.line.capacity() > KEEP {
            self.line = Vec::new();
        }
        self.line.clear();
        loop {
            let buf = match self.src.fill_buf() {
                Ok(buf) => buf,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            let Some(&first) = buf.first() else {
                return Ok(!self.line.is_empty());
            };
            if self.skip_lf {
                self.skip_lf = false;
                if first == b'\n' {
                    self.src.consume(1);
                    continue;
                }
            }
            match buf.iter().position(|&b| b == b'\n' || b == b'\r') {
                Some(i) => {
                    self.line.extend_from_slice(&buf[..i]);
                    self.skip_lf = buf[i] == b'\r';
                    self.src.consume(i + 1);
                    return Ok(true);
                }
                None => {
                    let n = buf.len();
                    self.line.extend_from_slice(buf);
                    self.src.consume(n);
                    if self.line.len() > self.max_event {
                        return Err(self.over("event"));
                    }
                }
            }
        }
    }
}

fn utf8(bytes: &[u8]) -> io::Result<&str> {
    std::str::from_utf8(bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "SSE 里有不是 UTF-8 的字"))
}

#[cfg(test)]
mod tests;
