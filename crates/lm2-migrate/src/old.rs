//! 读旧会话（LiteMiyu 2026.11.2、2026.11.3：两版之间会话的存法没有变）：会话目录里的段 `<12 位数字>.jsonl`，照数字排，一行一条
//! 事件。事件的外壳是 `{"seq","at","kind","turn","by","cause","body"}`（旧内核 `kernel/event.rs` 的 `LineOut`），`body` 照种类不同。
//!
//! 只读、边读边交：一次只留一行。最后一段的最后一行没有换行的（写到一半断了电、被杀了）不交，记下截掉了半行（旧程序打开时也是
//! 截掉它）；中间有一行读不懂的，整个会话转不了（旧程序也只能只读地看坏行以前的）。

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::json;

pub mod time;

/// 事件是谁引起的（旧内核 `kernel/origin.rs` 的 `By`）：只留迁移要看的几格。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct By {
    /// `person`、`model`、`tool`、`module`、`session`、`kernel`、`schedule`。
    pub kind: String,
    /// `session` 的会话编号、`module` 的模块编号。
    pub id: String,
    /// `model` 的供应商、模型。
    pub endpoint: String,
    pub model: String,
    /// `schedule` 的任务编号、循环的种类（`fixed`、`dynamic`，定时任务是空的）。
    pub schedule: String,
    pub looping: String,
}

impl By {
    fn read(raw: &[u8]) -> By {
        let mut by = By::default();
        json::object(raw, &mut |k, v| {
            let slot = match k {
                "kind" => &mut by.kind,
                "id" => &mut by.id,
                "endpoint" => &mut by.endpoint,
                "model" => &mut by.model,
                "schedule" => &mut by.schedule,
                "loop" => &mut by.looping,
                _ => return,
            };
            *slot = json::text(v).unwrap_or_default();
        });
        by
    }

    pub fn person(&self) -> bool {
        self.kind == "person"
    }
}

/// 一条事件：外壳解开，`body` 留着原文。
#[derive(Debug)]
pub struct Event<'a> {
    pub seq: u64,
    /// 毫秒（Unix）。
    pub at: u64,
    pub kind: String,
    pub turn: Option<u64>,
    pub by: By,
    pub cause: Option<String>,
    pub body: &'a [u8],
}

impl Event<'_> {
    /// 解一行；外壳缺格、读不懂的交回 `None`。
    pub fn parse(line: &[u8]) -> Option<Event<'_>> {
        let (mut seq, mut at, mut kind, mut turn, mut by, mut cause, mut body) =
            (None, None, None, None, By::default(), None, None);
        let whole = json::object(line, &mut |k, v| match k {
            "seq" => seq = json::u64_of(v),
            "at" => at = json::text(v).and_then(|t| time::parse_ms(&t)),
            "kind" => kind = json::text(v),
            "turn" => turn = json::u64_of(v),
            "by" => by = By::read(v),
            "cause" => cause = json::text(v),
            "body" => body = Some(v),
            _ => {}
        });
        if !whole {
            return None;
        }
        Some(Event {
            seq: seq?,
            at: at?,
            kind: kind?,
            turn,
            by,
            cause,
            body: body?,
        })
    }
}

/// 会话目录 `dir` 里旧程序的段，照第一条的序号排；一段都没有的是空的。
pub fn segments(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found: Vec<(u64, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(stem) = name.strip_suffix(".jsonl") else {
            continue;
        };
        if stem.len() == 12 && stem.bytes().all(|b| b.is_ascii_digit()) && entry.path().is_file() {
            found.push((stem.parse().unwrap_or(0), entry.path()));
        }
    }
    found.sort();
    Ok(found.into_iter().map(|(_, p)| p).collect())
}

/// 读一遍出的毛病。
#[derive(Debug)]
pub enum Problem {
    /// 第 `line` 行（全部段连起来从 1 数）读不懂。
    Broken {
        line: u64,
    },
    /// 序号不接着（旧程序写的日志序号从 1 起一条一条往上）。
    Gap {
        line: u64,
    },
    Io(io::Error),
}

/// 读完的样子。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tail {
    /// 第一条的序号：主会话是 1；fork 的子会话接着父会话的序号往下数（旧程序的子会话日志从分叉点的下一条起）。
    pub first: u64,
    /// 最后一条的序号（一条都没有的是 0）。
    pub events: u64,
    /// 最后一行只写了一半，没交。
    pub cut: bool,
}

impl Tail {
    /// 读到了几条。
    pub fn count(&self) -> u64 {
        match self.events {
            0 => 0,
            last => last + 1 - self.first,
        }
    }
}

/// 照先后把每一条完整的事件交给 `each`。`each` 交回 `Err` 的停下、原样交回。
pub fn read(
    dir: &Path,
    each: &mut dyn FnMut(&Event<'_>) -> Result<(), Problem>,
) -> Result<Tail, Problem> {
    let files = segments(dir).map_err(Problem::Io)?;
    let mut tail = Tail::default();
    let mut line = Vec::with_capacity(4096);
    let mut number = 0u64;
    for (k, path) in files.iter().enumerate() {
        let last = k + 1 == files.len();
        let mut src = BufReader::with_capacity(64 * 1024, File::open(path).map_err(Problem::Io)?);
        loop {
            line.clear();
            let n = src.read_until(b'\n', &mut line).map_err(Problem::Io)?;
            if n == 0 {
                break;
            }
            number += 1;
            if line.last() != Some(&b'\n') {
                // 没有换行的只会是文件的最后一行：最后一段的是写到一半，别的段的算坏（旧程序换段前写完整行）。
                if last {
                    tail.cut = true;
                    break;
                }
                return Err(Problem::Broken { line: number });
            }
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let event = Event::parse(&line).ok_or(Problem::Broken { line: number })?;
            if tail.events == 0 {
                tail.first = event.seq;
            } else if event.seq != tail.events + 1 {
                return Err(Problem::Gap { line: number });
            }
            each(&event)?;
            tail.events = event.seq;
        }
        // 读到最后一段的半行就停，后面不会再有段。
        if tail.cut {
            break;
        }
    }
    Ok(tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_envelope_reads_back() {
        let line = br#"{"seq":3,"at":"2026-11-26T11:27:50.382Z","kind":"turn.started","turn":3,"by":{"kind":"model","endpoint":"fake","model":"m1"},"cause":"c-1","body":{"trigger":2}}"#;
        let e = Event::parse(line).expect("读得懂");
        assert_eq!(
            (e.seq, e.turn, e.kind.as_str()),
            (3, Some(3), "turn.started")
        );
        assert_eq!(e.at, 1_795_692_470_382);
        assert_eq!(
            (
                e.by.kind.as_str(),
                e.by.endpoint.as_str(),
                e.by.model.as_str()
            ),
            ("model", "fake", "m1")
        );
        assert_eq!(e.cause.as_deref(), Some("c-1"));
        assert_eq!(e.body, br#"{"trigger":2}"#);
        assert!(Event::parse(br#"{"seq":1,"kind":"x"}"#).is_none());
    }
}
