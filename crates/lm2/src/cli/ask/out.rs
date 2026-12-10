//! 三种输出（照 litemiyu `cli/ask/out.rs`、`ending.rs`）：[`Output`] 是共用的那几样；`text` 在 `text.rs`，`json`、`jsonl`
//! 在这里。JSON 的格照名字的字母先后排，可有可无的格没有时整格不写。

use std::io::{self, Write};

use lm2_json::Writer;

use super::Format;
use super::steps::Step;
use crate::cli::words::Words;
use lm2_core::record::Usage;
use lm2_core::turn::Failure;

/// 一步怎么结束的。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Error,
    /// 回合被打断时这一步没做完。
    Cancelled,
    /// 没做：被拒了（文件工具碰了自己的数据目录；旧日志里还有没人确认的、灭顶的命令）。
    Denied,
    /// 没做：跳过了（没人能答的提问）。
    Skipped,
}

/// 一步结束了。
pub struct Done {
    pub status: Status,
    /// 结果那一句。
    pub summary: Option<String>,
    /// 结果里的字（模型看到的）。
    pub text: String,
}

/// 结束了的一轮。
pub struct Turn {
    /// 回合编号：开这一轮的那句话在日志里是第几条。
    pub turn: u64,
    /// `completed`、`interrupted`、`error`。
    pub reason: &'static str,
    /// 这一轮的全部回答。
    pub text: String,
    pub usage: Usage,
    /// 有没有一次请求报过用量。
    pub reported: bool,
    pub error: Option<Failure>,
}

/// 交给输出那一头的一样。
pub enum Out<'a> {
    TurnStarted(u64),
    Thinking(&'a str),
    Text(&'a str),
    Step(&'a Step),
    StepDone(&'a Step, &'a Done),
    TurnEnded(&'a Turn),
    /// 等的后台命令报回来了（阶段 3 P2）：编号、标题、原因、退出码。
    JobReported(&'a str, &'a str, &'a str, Option<i32>),
    /// 等的子代理报回来了（阶段 3 P1）：编号、标题、它交回来的回答。
    AgentReported(&'a str, &'a str, &'a str),
    /// 压好了上下文：压之前、压完估的用量（同旧程序 `Out::Compaction`，2026-11-28 帮手九十二补，A-2）。
    Compacted(u64, u64),
    /// 在压：摘要写了多少字（只在终端里原地刷）。
    Compacting(u64),
    /// 压缩没成、改走隔离式：原话。
    CompactFailed(&'a str),
}

/// 收尾：退出码、为什么（退出码不是 0 的）、说为什么结束的那一句（`text` 印在标准错误上，不用说的没有）。
pub struct Ending {
    pub exit: u8,
    pub reason: Option<&'static str>,
    pub said: Option<String>,
}

impl Ending {
    /// 开好会话以前就出错的：话已经说过了。
    pub fn early(exit: u8, reason: &'static str) -> Ending {
        Ending {
            exit,
            reason: Some(reason),
            said: None,
        }
    }
}

/// 输出的那一头。
pub trait Output {
    /// 开好了会话：编号，是不是这一次新开的。
    fn session(&mut self, id: &str, new: bool);
    fn put(&mut self, out: Out<'_>);
    /// 一轮结束了还有没报的子代理、后台命令，在等（阶段 3 P2；只有 `text` 印一行）。
    fn waiting(&mut self, _agents: usize, _commands: usize) {}
    /// 收尾：`turns` 是跑过的几轮（说的那一句开的、回报叫醒的），`session` 是开好了的会话（开好以前就出错的都没有）。
    fn finish(&mut self, ending: &Ending, turns: &[Turn], session: Option<&str>);
}

/// 等的那一行：`· 等待 1 个子代理、2 个后台命令回报…`（同旧程序 `out.rs` 的 `waiting_line`）。
pub fn waiting_line(words: &Words, agents: usize, commands: usize) -> String {
    let count = |n: usize, one: &str, many: &str| {
        let key = if n == 1 { one } else { many };
        words.say(key, &[("count", &n.to_string())])
    };
    let what = match (agents, commands) {
        (0, n) => count(n, "wait.command", "wait.commands"),
        (n, 0) => count(n, "wait.agent", "wait.agents"),
        (a, c) => words.say(
            "wait.both",
            &[
                ("agents", &count(a, "wait.agent", "wait.agents")),
                ("commands", &count(c, "wait.command", "wait.commands")),
            ],
        ),
    };
    words.say("wait", &[("what", &what)])
}

/// 套在三种输出外面：标准输出那头关了以后（`lm2_ui::stdout_gone`）收尾那一下什么都不印（同被 `SIGPIPE` 结束的程序，不在标准错误上
/// 说「被打断」、用量）；别的照交给里面那一份。
pub struct Watched<'w>(pub Box<dyn Output + 'w>);

impl Output for Watched<'_> {
    fn session(&mut self, id: &str, new: bool) {
        self.0.session(id, new);
    }

    fn put(&mut self, out: Out<'_>) {
        self.0.put(out);
    }

    fn waiting(&mut self, agents: usize, commands: usize) {
        self.0.waiting(agents, commands);
    }

    fn finish(&mut self, ending: &Ending, turns: &[Turn], session: Option<&str>) {
        if !lm2_ui::stdout_gone::closed() {
            self.0.finish(ending, turns, session);
        }
    }
}

pub fn new<'w>(format: Format, words: &'w Words) -> Box<dyn Output + 'w> {
    match format {
        Format::Text => Box::new(super::text::Text::new(words)),
        Format::Json => Box::new(Json { words }),
        Format::Jsonl => Box::new(Jsonl { words }),
    }
}

/// 写一行到标准输出、冲掉（那头关了的不崩）。
fn line(build: &mut dyn FnMut(&mut Writer<'_>) -> io::Result<()>) {
    let mut buf = Vec::new();
    // 写进 Vec 不会出错。
    let _ = build(&mut Writer::new(&mut buf));
    buf.push(b'\n');
    let mut out = io::stdout().lock();
    // 写不进的没处可报；那头关了的（管道断了）取消这一轮（`lm2_ui::stdout_gone`）。
    if let Err(error) = out.write_all(&buf).and_then(|()| out.flush()) {
        lm2_ui::stdout_gone::check(&error);
    }
}

fn usage(w: &mut Writer<'_>, u: &Usage) -> io::Result<()> {
    w.key("usage")?;
    w.begin_object()?;
    for (k, v) in [
        ("cache_read", u.cache_read),
        ("cache_write", u.cache_write),
        ("input", u.input),
        ("output", u.output),
    ] {
        w.key(k)?;
        w.u64(v)?;
    }
    w.end_object()
}

fn error(w: &mut Writer<'_>, failure: &Failure) -> io::Result<()> {
    w.key("error")?;
    w.begin_object()?;
    w.key("class")?;
    w.string(failure.class)?;
    w.key("message")?;
    w.string(&english(&failure.detail))?;
    w.end_object()
}

/// `error.message` 是给脚本读的原话（M-20，照旧程序：底层网络库的英文原话，不是给人看的那一句）：新程序网络那一层的几句中文说法
/// 换回旧程序（reqwest）的写法——连不上的 `error sending request: client error (Connect): tcp connect error: <系统的原话>`、解析不了
/// 主机名的 `… dns error: <原话>`、TLS 的 `… (Connect): <rustls 的原话>`；别的照原样。
fn english(detail: &str) -> std::borrow::Cow<'_, str> {
    const SENDING: &str = "error sending request: client error (Connect): ";
    if let Some(why) = detail.strip_prefix("TLS 出错：") {
        return format!("{SENDING}{why}").into();
    }
    let Some(rest) = detail.strip_prefix("连不上：") else {
        return detail.into();
    };
    if let Some((_, why)) = rest
        .strip_prefix("解析不了 ")
        .and_then(|r| r.split_once('：'))
    {
        return format!("{SENDING}dns error: {why}").into();
    }
    match rest.split_once('：') {
        Some((at, why))
            if at
                .rsplit_once(':')
                .is_some_and(|(_, port)| port.parse::<u16>().is_ok()) =>
        {
            format!("{SENDING}tcp connect error: {why}").into()
        }
        _ => format!("{SENDING}{rest}").into(),
    }
}

/// 一轮的几格：`json` 的 `turns` 里一项；`jsonl` 的 `turn.ended` 也照它，另加 `turn`、`type`（`ended` 给了的）。
fn turn(w: &mut Writer<'_>, t: &Turn, ended: bool) -> io::Result<()> {
    w.begin_object()?;
    if let Some(failure) = &t.error {
        error(w, failure)?;
    }
    w.key("reason")?;
    w.string(t.reason)?;
    w.key("text")?;
    w.string(&t.text)?;
    if ended {
        w.key("turn")?;
        w.u64(t.turn)?;
        w.key("type")?;
        w.string("turn.ended")?;
    }
    usage(w, &t.usage)?;
    w.end_object()
}

/// 收尾时 `done`、`json` 共有的几格（`exit`、`reason`、`session`）。
fn ended(w: &mut Writer<'_>, ending: &Ending, session: Option<&str>) -> io::Result<()> {
    w.key("exit")?;
    w.u64(u64::from(ending.exit))?;
    if let Some(reason) = ending.reason {
        w.key("reason")?;
        w.string(reason)?;
    }
    if let Some(session) = session {
        w.key("session")?;
        w.string(session)?;
    }
    Ok(())
}

/// `--format json`：全部结束时印一行。
struct Json<'w> {
    words: &'w Words,
}

impl Output for Json<'_> {
    fn session(&mut self, _id: &str, _new: bool) {}

    fn put(&mut self, _out: Out<'_>) {}

    fn finish(&mut self, ending: &Ending, turns: &[Turn], session: Option<&str>) {
        line(&mut |w| {
            w.begin_object()?;
            if let Some(failure) = turns.last().and_then(|t| t.error.as_ref()) {
                error(w, failure)?;
            }
            ended(w, ending, session)?;
            w.key("turns")?;
            w.begin_array()?;
            for t in turns {
                turn(w, t, false)?;
            }
            w.end_array()?;
            w.end_object()
        });
        if let Some(said) = &ending.said {
            self.words.error(said, None);
        }
    }
}

/// `--format jsonl`：一行一个事件，边跑边出。
struct Jsonl<'w> {
    words: &'w Words,
}

impl Output for Jsonl<'_> {
    fn session(&mut self, id: &str, new: bool) {
        line(&mut |w| {
            w.begin_object()?;
            w.key("new")?;
            w.bool(new)?;
            w.key("session")?;
            w.string(id)?;
            w.key("type")?;
            w.string("session")?;
            w.end_object()
        });
    }

    fn put(&mut self, out: Out<'_>) {
        // 压缩的进度只在终端里原地刷（`text`），这里不出事件（同旧程序）。
        if let Out::Compacting(_) = out {
            return;
        }
        let failed = match out {
            Out::CompactFailed(why) => self.words.say("compact.failed", &[("reason", why)]),
            _ => String::new(),
        };
        line(&mut |w| {
            if let Out::TurnEnded(t) = &out {
                return turn(w, t, true);
            }
            w.begin_object()?;
            match &out {
                Out::TurnStarted(n) => {
                    w.key("turn")?;
                    w.u64(*n)?;
                    w.key("type")?;
                    w.string("turn.started")?;
                }
                Out::Thinking(text) | Out::Text(text) => {
                    w.key("text")?;
                    w.string(text)?;
                    w.key("type")?;
                    w.string(if matches!(out, Out::Text(_)) {
                        "text"
                    } else {
                        "thinking"
                    })?;
                }
                Out::Step(step) => {
                    for (k, v) in [
                        ("id", &step.id),
                        ("title", &step.title),
                        ("tool", &step.tool),
                    ] {
                        w.key(k)?;
                        w.string(v)?;
                    }
                    w.key("type")?;
                    w.string("step")?;
                }
                Out::StepDone(step, done) => {
                    w.key("id")?;
                    w.string(&step.id)?;
                    w.key("ok")?;
                    w.bool(done.status == Status::Ok)?;
                    if let Some(summary) = &done.summary {
                        w.key("summary")?;
                        w.string(summary)?;
                    }
                    w.key("type")?;
                    w.string("step.done")?;
                }
                Out::AgentReported(job, _, text) => {
                    w.key("agent")?;
                    w.string(job)?;
                    w.key("text")?;
                    w.string(text)?;
                    w.key("type")?;
                    w.string("agent.reported")?;
                }
                Out::JobReported(job, _, reason, exit) => {
                    if let Some(exit) = exit {
                        w.key("exit")?;
                        w.i64(i64::from(*exit))?;
                    }
                    w.key("job")?;
                    w.string(job)?;
                    w.key("reason")?;
                    w.string(reason)?;
                    w.key("type")?;
                    w.string("job.reported")?;
                }
                Out::Compacted(before, after) => {
                    w.key("after")?;
                    w.u64(*after)?;
                    w.key("before")?;
                    w.u64(*before)?;
                    w.key("type")?;
                    w.string("compaction")?;
                }
                Out::CompactFailed(_) => {
                    w.key("message")?;
                    w.string(&failed)?;
                    w.key("type")?;
                    w.string("warning")?;
                }
                // 上面写过了、不写的。
                Out::TurnEnded(_) | Out::Compacting(_) => {}
            }
            w.end_object()
        });
    }

    fn finish(&mut self, ending: &Ending, _turns: &[Turn], session: Option<&str>) {
        line(&mut |w| {
            w.begin_object()?;
            ended(w, ending, session)?;
            w.key("type")?;
            w.string("done")?;
            w.end_object()
        });
        if let Some(said) = &ending.said {
            self.words.error(said, None);
        }
    }
}

#[cfg(test)]
mod tests {
    /// M-20：`json` 的 `error.message` 照旧程序的英文原话；别的（HTTP 的、中文的模型报错）照原样。
    #[test]
    fn network_errors_read_like_the_old_program_for_scripts() {
        for (ours, old) in [
            (
                "连不上：127.0.0.1:9：Connection refused (os error 111)",
                "error sending request: client error (Connect): tcp connect error: Connection refused (os error 111)",
            ),
            (
                "连不上：解析不了 nowhere.invalid：failed to lookup address information: Name or service not known",
                "error sending request: client error (Connect): dns error: failed to lookup address information: Name or service not known",
            ),
            (
                "TLS 出错：received corrupt message of type InvalidContentType",
                "error sending request: client error (Connect): received corrupt message of type InvalidContentType",
            ),
            ("HTTP 400: 参数不对 🙅", "HTTP 400: 参数不对 🙅"),
        ] {
            assert_eq!(super::english(ours), old);
        }
    }
}
