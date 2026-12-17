//! `--format text`（照 litemiyu `cli/ask/text.rs`）：标准输出只有回答；思考、每一步、用量、最后那几句都在标准错误上
//! （旁白，灰）。标准错误是终端、`NO_COLOR` 没设或者是空的才上色；标准输出从不上色。
//!
//! 接终端的那一头（标准输出、标准错误各看各的），回答、思考、每一步的标题和摘要里的终端控制序列洗掉再写（`wash`，审计 #064）；
//! 接管道、写进文件的照原样。

use std::io::{IsTerminal, Write};

use super::out::{Done, Ending, Out, Output, Status, Turn};
use super::steps::{Block, Step};
use super::wash::Wash;
use crate::cli::words::{Words, clean};
use lm2_core::record::Usage;

const GRAY: &str = "\x1b[90m";
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const RESET: &str = "\x1b[0m";

/// 标准错误上最后印的是什么：管空行。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    /// 还什么都没印，或者刚印了一个空行。
    Blank,
    /// 一行旁白（一步）。
    Line,
    /// 一段思考没收尾。
    Thinking,
    /// 一块（执行命令的输出、编辑的改动）收了尾：下一样来之前空一行。
    Block,
}

pub struct Text<'w> {
    words: &'w Words,
    color: bool,
    last: Last,
    /// 回答那一行没完。
    open: bool,
    /// 标准错误是终端。
    terminal: bool,
    /// 标准输出是终端：回答一路洗着写。
    answer: Option<Wash>,
    /// 标准错误是终端：思考一路洗着写。
    thought: Option<Wash>,
    /// 印过「等待……回报」那一行了（只印一次）。
    waited: bool,
    /// 终端里原地刷着「正在压缩」那一行：下一样印以前先擦掉（同旧程序）。
    progress: bool,
}

impl<'w> Text<'w> {
    pub fn new(words: &'w Words) -> Text<'w> {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        let terminal = std::io::stderr().is_terminal();
        Text {
            words,
            color: terminal && !no_color,
            last: Last::Blank,
            open: false,
            terminal,
            answer: std::io::stdout().is_terminal().then(Wash::default),
            thought: terminal.then(Wash::default),
            waited: false,
            progress: false,
        }
    }

    /// 原地刷着的进度行擦掉（回到行首清掉这一行）。
    fn erase(&mut self) {
        if std::mem::take(&mut self.progress) {
            err("\r\x1b[2K");
        }
    }

    /// 标准错误上要印的一整段（标题、摘要）：接终端的洗掉控制序列，别的原样。
    fn shown(&self, text: &str) -> String {
        if self.terminal {
            Wash::once(text)
        } else {
            text.to_owned()
        }
    }

    /// 上了色的一段：不上色的原样。
    fn paint(&self, color: &str, text: &str) -> String {
        if self.color {
            format!("{color}{text}{RESET}")
        } else {
            text.to_owned()
        }
    }

    /// 要印旁白了：回答那一行没完的先换行，思考没收尾的收尾，一块后面空一行。
    fn before_aside(&mut self, block: bool) {
        if self.open {
            out("\n");
            self.open = false;
        }
        match self.last {
            Last::Thinking => err("\n\n"),
            Last::Block => err("\n"),
            Last::Line if block => err("\n"),
            _ => return,
        }
        self.last = Last::Blank;
    }

    /// 一行旁白（同旧程序 `aside`）。
    fn aside(&mut self, line: &str) {
        self.before_aside(false);
        let line = self.paint(GRAY, line);
        err(&format!("{line}\n"));
        self.last = Last::Line;
    }

    /// 一步结束：标题一行，执行命令的下面印模型看到的输出，编辑的下面印改动。
    fn step(&mut self, step: &Step, done: &Done) {
        // `apply_patch` 成了的（CT-5）：补丁动了的每个文件照原来的编辑印一步，不印这一步自己。
        if done.status == Status::Ok && !step.files.is_empty() {
            let each = Done {
                status: Status::Ok,
                summary: None,
                text: String::new(),
            };
            for file in &step.files {
                self.step(file, &each);
            }
            return;
        }
        let failed = done.status == Status::Error;
        // 被拒的同出错的一样标红（旧程序：`$` 不标红，只标那个词）。
        let bad = failed || done.status == Status::Denied;
        let word = match done.status {
            Status::Error => Some(self.words.get("step.failed")),
            Status::Denied => Some(self.words.get("step.denied")),
            Status::Cancelled if done.summary.is_none() => Some(self.words.get("step.cancelled")),
            Status::Skipped if done.summary.is_none() => Some(self.words.get("step.skipped")),
            _ => None,
        };
        let summary = done.summary.as_deref().map(|text| self.shown(text));
        let said = match (word, &summary) {
            (Some(word), Some(summary)) if bad => {
                format!(
                    "{}{}{summary}",
                    self.paint(RED, word),
                    self.words.get("colon")
                )
            }
            (Some(word), _) if bad => self.paint(RED, word),
            (Some(word), _) => word.to_owned(),
            (None, Some(summary)) => summary.clone(),
            (None, None) => String::new(),
        };
        let command = step.block == Some(Block::Command);
        let shown = command && done.status == Status::Ok && !done.text.trim().is_empty();
        let head = match (command, &step.command) {
            (true, Some(text)) => {
                let dollar = if failed {
                    self.paint(RED, "$")
                } else {
                    "$".to_owned()
                };
                let mut lines = text.lines();
                let mut head = format!("{dollar} {}", clean(lines.next().unwrap_or("")));
                for more in lines {
                    head.push_str(&format!("\n> {}", clean(more)));
                }
                head
            }
            _ => format!("{} {}", step.icon, self.shown(&step.title)),
        };
        let line = if !said.is_empty() && !shown {
            format!("{head} · {said}")
        } else {
            head
        };
        let edits =
            step.block == Some(Block::Edits) && done.status == Status::Ok && !step.edits.is_empty();
        self.before_aside(shown || edits);
        err(&format!("{line}\n"));
        self.last = Last::Line;
        if edits {
            err(&self.edits(&step.edits));
            self.last = Last::Block;
        }
        if shown {
            // 一行一行洗了再接：整段一起洗的话，行和行之间的换行也是控制字符，印成了 `�`（同发行版，2026-11-26 改）。
            let body: Vec<String> = done.text.trim_matches('\n').lines().map(clean).collect();
            err(&format!("{}\n", body.join("\n")));
            self.last = Last::Block;
        }
    }

    /// 改动那一块：每一处改掉的一行一个 `-`（红）、改成的一行一个 `+`（绿），两处之间一行 `…`（灰）；控制字符换成 `�`。
    fn edits(&self, edits: &[(String, String)]) -> String {
        let mut text = String::new();
        for (at, (old, new)) in edits.iter().enumerate() {
            if at > 0 {
                text.push_str(&format!("{}\n", self.paint(GRAY, "…")));
            }
            for line in old.lines() {
                let line = format!("-{}", clean(line));
                text.push_str(&format!("{}\n", self.paint(RED, &line)));
            }
            for line in new.lines() {
                let line = format!("+{}", clean(line));
                text.push_str(&format!("{}\n", self.paint(GREEN, &line)));
            }
        }
        text
    }

    /// 用量那一行：`· 输入 400 · 命中缓存 160（40%）· 输出 40`。
    fn usage(&self, usage: &Usage) -> String {
        let rate = match usage.input {
            0 => String::new(),
            input => {
                let rate = (usage.cache_read * 100 + input / 2) / input;
                self.words.say("usage.rate", &[("rate", &rate.to_string())])
            }
        };
        self.words.say(
            "usage.line",
            &[
                ("input", &grouped(usage.input)),
                ("hit", &grouped(usage.cache_read)),
                ("rate", &rate),
                ("output", &grouped(usage.output)),
            ],
        )
    }
}

impl Output for Text<'_> {
    fn session(&mut self, _id: &str, _new: bool) {}

    fn put(&mut self, o: Out<'_>) {
        if !matches!(o, Out::Compacting(_)) {
            self.erase();
        }
        match o {
            Out::Text(text) => {
                if !self.open && self.last != Last::Blank {
                    self.before_aside(false);
                    err("\n");
                    self.last = Last::Blank;
                }
                let text = match &mut self.answer {
                    Some(wash) => wash.push(text),
                    None => text.to_owned(),
                };
                out(&text);
                self.open = !text.ends_with('\n');
            }
            Out::Thinking(text) => {
                if self.open {
                    out("\n");
                    self.open = false;
                }
                if self.last != Last::Thinking {
                    self.before_aside(true);
                }
                let text = match &mut self.thought {
                    Some(wash) => wash.push(text),
                    None => text.to_owned(),
                };
                err(&self.paint(GRAY, &text));
                self.last = Last::Thinking;
            }
            Out::StepDone(step, done) => self.step(step, done),
            Out::AgentReported(job, title, _) | Out::JobReported(job, title, ..) => {
                let (job, title) = (&self.shown(job), &self.shown(title));
                let line = if title.is_empty() {
                    self.words.say("reported_untitled", &[("job", job)])
                } else {
                    self.words
                        .say("reported", &[("job", job), ("title", title)])
                };
                self.aside(&line);
            }
            // 压缩那几行（同旧程序 `text.rs`，2026-11-28 帮手九十二，A-2）。
            Out::Compacted(before, after) => {
                let (before, after) = (tokens(before), tokens(after));
                let line = self
                    .words
                    .say("compacted", &[("before", &before), ("after", &after)]);
                self.aside(&line);
            }
            // 不是终端的不印；终端里回到行首擦掉这一行重画。
            Out::Compacting(written) => {
                if !self.terminal {
                    return;
                }
                if !self.progress {
                    self.before_aside(false);
                }
                let line = match written {
                    0 => self.words.get("compacting").to_owned(),
                    n => self.words.say("compacting.n", &[("n", &grouped(n))]),
                };
                err(&format!("\r\x1b[2K{}", self.paint(GRAY, &line)));
                self.progress = true;
            }
            Out::CompactFailed(why) => {
                let why = self.shown(&crate::cli::why::Why::load(self.words.code()).say(why));
                let line = self.words.say("compact.failed", &[("reason", &why)]);
                self.before_aside(false);
                err(&format!("{}\n", self.paint(RED, &line)));
                self.last = Last::Line;
            }
            Out::TurnStarted(_) | Out::Step(_) | Out::TurnEnded(_) => {}
        }
    }

    fn waiting(&mut self, agents: usize, commands: usize) {
        self.erase();
        if !std::mem::replace(&mut self.waited, true) {
            let line = super::out::waiting_line(self.words, agents, commands);
            self.aside(&line);
        }
    }

    fn finish(&mut self, ending: &Ending, turns: &[Turn], _session: Option<&str>) {
        self.erase();
        if self.open {
            out("\n");
            self.open = false;
        }
        if self.last == Last::Thinking {
            err("\n");
        }
        // 几轮合起来的用量（同旧程序 `Follow::total`）：一轮都没报过用量的不印。
        if turns.iter().any(|t| t.reported) {
            let mut total = Usage::default();
            for t in turns {
                total.add(&t.usage);
            }
            err(&format!("{}\n", self.paint(GRAY, &self.usage(&total))));
        }
        if let Some(said) = &ending.said {
            self.words.error(said, None);
        }
    }
}

/// 标准输出上写一段（那头关了的不崩）。那头关了的（管道断了）取消这一轮（`lm2_ui::stdout_gone`）。
fn out(text: &str) {
    let mut out = std::io::stdout().lock();
    // 写不进的没处可报；管道断了的记下。
    if let Err(error) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        lm2_ui::stdout_gone::check(&error);
    }
}

/// 标准错误上写一段。
fn err(text: &str) {
    let mut err = std::io::stderr().lock();
    // 写不进的（那头关了）没处可报。
    let _ = err.write_all(text.as_bytes()).and_then(|()| err.flush());
}

/// 三位一撇：`1830` 写成 `1,830`。
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (k, c) in digits.chars().enumerate() {
        if k > 0 && (digits.len() - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// token 数：不到一千照写，一千以上写 `k`、一百万以上写 `M`，一位小数，整的不写小数（同旧程序压缩那一行）。
fn tokens(n: u64) -> String {
    let (unit, div) = match n {
        0..1_000 => return n.to_string(),
        1_000..1_000_000 => ("k", 1_000),
        _ => ("M", 1_000_000),
    };
    let tenths = (n * 10 + div / 2) / div;
    match tenths % 10 {
        0 => format!("{}{unit}", tenths / 10),
        rest => format!("{}.{rest}{unit}", tenths / 10),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tokens_are_written_in_k_and_m() {
        assert_eq!(super::tokens(999), "999");
        assert_eq!(super::tokens(8271), "8.3k");
        assert_eq!(super::tokens(3031), "3k");
        assert_eq!(super::tokens(1_250_000), "1.3M");
    }

    #[test]
    fn numbers_are_grouped() {
        assert_eq!(super::grouped(1830), "1,830");
        assert_eq!(super::grouped(999), "999");
        assert_eq!(super::grouped(1_000_000), "1,000,000");
    }
}
