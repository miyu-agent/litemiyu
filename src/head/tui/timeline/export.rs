//! 一个会话照日志写成一份 Markdown（`/export`）。读一块写一块：多长的会话，内存里都只有几块和日志的索引。属于 head 层。
//!
//! 先后和屏幕上一样，一轮一轮写：人说的话在「你」下面，别的在「回答」下面。做过的一步一行：叫什么、命令的头一行、怎么没成功的；思考、
//! 命令的输出不写，撤掉的几行不写。

use crate::base::split::lean;
use super::*;
use crate::core::log::Log;

/// 攒够这么多字节写一次。
const BLOCK: usize = 16 << 10;
/// 一步的名字、它的命令各至多这么宽。
const WIDE: usize = 80;
/// 一条没成功的结果，怎么结束的在末尾这么多字节里。
const LAST: usize = 256;

/// 刚写的是哪一样；`Turn` 是一轮的开头。
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Turn,
    You,
    Text,
    Step,
}

struct Sheet<'a> {
    to: &'a mut dyn FnMut(&[u8]) -> i32,
    buf: Vec<u8>,
    bytes: u64,
    /// 头一次没写成的错误号，以后都不写了。
    bad: i32,
    part: Part,
    /// 这一段还没写过字；末尾的空白，后面还有字才写。
    fresh: bool,
    gap: String,
}

impl Sheet<'_> {
    #[cold]
    fn flush(&mut self) {
        if self.bad == 0 {
            self.bad = (self.to)(&self.buf);
        }
        self.bytes += self.buf.len() as u64;
        self.buf.clear();
    }

    /// 写 `s`；控制字符不要，换行、制表符留着。
    #[lean]
    fn put(&mut self, s: &str) {
        for part in s.split(#[cold] |c| fmt::barred(c) && !matches!(c, '\n' | '\t')) {
            self.buf.extend_from_slice(part.as_bytes());
        }
        if self.buf.len() >= BLOCK {
            self.flush();
        }
    }

    /// 起一段，隔一个空行；换了人的写上小标题。几步挨着写。
    #[lean]
    fn open(&mut self, to: Part) {
        let was = core::mem::replace(&mut self.part, to);
        self.put(if (was, to) == (Part::Step, Part::Step) { "\n" } else { "\n\n" });
        if to == Part::You && was != Part::You || to != Part::You && !matches!(was, Part::Text | Part::Step) {
            self.put("## ");
            self.put(if to == Part::You { tx::YOU } else { tx::REPLY }.get());
            self.put("\n\n");
        }
        self.fresh = true;
        self.gap.clear();
    }

    /// 这一段的又一截：开头的空行、末尾的空白不写。
    #[lean]
    fn text(&mut self, p: &str) {
        let ink = p.trim_end();
        if !ink.is_empty() {
            let gap = core::mem::take(&mut self.gap);
            if !core::mem::take(&mut self.fresh) {
                self.put(&gap);
            }
            self.put(ink);
        }
        self.gap.push_str(&p[ink.len()..]);
    }

    /// 一步写一行：几段隔开，空的不写。
    #[lean]
    fn step(&mut self, parts: &[&str]) {
        self.open(Part::Step);
        let mut lead = "- ";
        for p in parts.iter().filter(#[cold] |p| !p.is_empty()) {
            let (mut flat, mut said) = (String::new(), String::new());
            text::truncate(text::one_line(p, &mut flat), WIDE, &mut said);
            self.put(lead);
            self.put(&said);
            lead = words::sep();
        }
    }
}

/// 日志第 `l` 行的结果怎么没成功的：退出码，没有的只说失败。
#[lean]
fn failed(src: &mut Src, l: u32) -> String {
    const EXIT: &[u8] = b"Exit status ";
    let (mut b, mut out) = ([0; LAST], String::new());
    let size = (src.size)(l);
    let n = src.read(l, size.saturating_sub(LAST as u32), &mut b);
    let code = b[..n].windows(EXIT.len()).rposition(#[cold] |w| w == EXIT).map(#[cold] |i| &b[i + EXIT.len()..n]);
    let digits = code.map_or(0, #[cold] |c| c.iter().take_while(#[cold] |c| c.is_ascii_digit()).count());
    match code.and_then(#[cold] |c| fmt::parse_u64(core::str::from_utf8(&c[..digits]).ok()?)) {
        Some(code) => tx::JOB_EXIT.num(code, &mut out),
        None => out.push_str(tx::STATE_FAILED.get()),
    }
    out
}

/// 照 `log` 一块一块交给 `to` 写（交回错误号，写成了是 0），标题是 `title`，`sub` 见 [`Core::sub`]。交回写了多少字节，或者为什么没写成。
#[lean]
pub fn export(log: &Log, title: &str, sub: u8, to: &mut dyn FnMut(&[u8]) -> i32) -> Result<u64, String> {
    let short = core::cell::Cell::new(false);
    let mut kind = #[cold] |i: u32| log.entries()[i as usize].kind;
    let mut part = #[cold] |i: u32, off: u32, buf: &mut [u8], _: bool| {
        let n = log.read_part(i as usize, off as usize, buf);
        // 读不回来的一段不能当成没有：那样少了几句也看不出来。
        short.set(short.get() || n == 0 && !buf.is_empty() && (off as usize) < log.line_len(i as usize));
        Some(n)
    };
    let (mut size, mut mark) = (#[cold] |i: u32| log.line_len(i as usize) as u32, #[cold] |i: u32, k: u16| log.part(i as usize, k));
    let mut bits = #[cold] |i: u32| (log.entries()[i as usize].flags, log.entries()[i as usize].n);
    // 正在收的、正在跑的都不看。
    let mut src = Src {
        len: log.len() as u32,
        rev: 0,
        kept: 0,
        busy: false,
        kind: &mut kind,
        size: &mut size,
        mark: &mut mark,
        bits: &mut bits,
        part: &mut part,
        held: (u32::MAX, Vec::new()),
        live: &mut #[cold] |_, _| 0,
        said: &mut #[cold] |_, _| 0,
        thought: 0,
        owes: false,
        late: &mut #[cold] |_, _| None,
        call: &mut #[cold] |_, _| {},
        run: &mut #[cold] |_, _| false,
        bang: None,
        job: &mut #[cold] |_| None,
        job_out: &mut #[cold] |_, _| None,
    };
    let mut out = Sheet { to, buf: Vec::new(), bytes: 0, bad: 0, part: Part::Turn, fresh: true, gap: String::new() };
    out.put("# ");
    out.put(text::one_line(title, &mut String::new()));
    let (mut buf, mut cut) = (Vec::new(), false);
    for l in log.top() as u32..src.len {
        if short.get() || out.bad != 0 {
            break;
        }
        let (flags, n) = (src.bits)(l);
        match (src.kind)(l) {
            // 告诉模型接着说的那一句，界面上也不画；断开的两半连在一起写。
            log::USER if flags & log::CUT != 0 => cut = true,
            log::USER if flags & (log::JOB | log::WOKE | log::PEER) != 0 => {
                let (mut flat, mut label) = (String::new(), String::new());
                if flags & log::JOB != 0 {
                    label = read_report(&mut src, l).label;
                } else {
                    text::truncate(text::one_line(&origin(&mut src, l, WIDE, (false, true), sub, &mut buf).0, &mut flat), WIDE, &mut label);
                }
                out.step(&[&label]);
            }
            log::USER => {
                out.open(Part::You);
                pour(&mut src, &mut buf, Spot::Field(l, log::said_in(flags)), 0, &mut #[cold] |_, _, p| {
                    out.text(p);
                    true
                });
            }
            log::ASSISTANT => {
                let on = core::mem::take(&mut cut) && out.part == Part::Text;
                if flags & log::INKED != 0 {
                    if !on {
                        out.open(Part::Text);
                    }
                    pour(&mut src, &mut buf, Spot::Field(l, "text"), 0, &mut #[cold] |_, _, p| {
                        out.text(p);
                        true
                    });
                }
                // 结果照调用的先后记，坏了的一行也占一个。
                let mut at = l + 1;
                for k in 1..=n {
                    let mut why = String::new();
                    while at < src.len && matches!((src.kind)(at), log::TOOL | log::BAD | log::OTHER) {
                        at += 1;
                        let kind = (src.kind)(at - 1);
                        if kind == log::TOOL && (src.bits)(at - 1).0 & log::FAILED != 0 {
                            why = failed(&mut src, at - 1);
                        }
                        if kind != log::OTHER {
                            break;
                        }
                    }
                    // 命令写头一行，不管界面上设了预览几行。
                    let mut step = read_call(&mut src, l, k, WIDE + 2, 1, &mut buf);
                    step.rows.pop();
                    if step.more > 0 {
                        step.rows.push('…');
                    }
                    out.step(&[&step.label, &step.rows, &why]);
                }
            }
            log::END => out.part = Part::Turn,
            _ => {}
        }
    }
    out.put("\n");
    out.flush();
    match out.bad {
        _ if short.get() => Err("cannot read the session log".into()),
        0 => Ok(out.bytes),
        e => Err(crate::base::fsx::strerror(e)),
    }
}

#[cfg(test)]
#[path = "../export_tests.rs"]
mod tests;
