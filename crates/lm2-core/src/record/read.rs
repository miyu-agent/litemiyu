//! 读回一条记录（阶段 2 块二：重开会话、读回放掉的段、列你说的话时，界面那一侧照它画）。一次读一行，
//! 读完就放；拼请求不走这里（编码器照原文拼，[`super::openai_chat`]）。

use lm2_json::{Error, Reader};

use super::{Timing, Usage};

/// 记录的种类（`k`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    User,
    Assistant,
    Tool,
    Revert,
    Withdraw,
    End,
    /// 恢复刚撤掉的一轮（阶段 2 块三）。
    Unrevert,
    /// 压缩、清空（阶段 2 块三）。
    Compact,
    /// 换模型、换思考强度（阶段 2 块四）。
    Model,
    Effort,
    /// 问人确认、模型问人：问了、答了（阶段 3，[`super::ask`]、[`super::answer`]）。
    Ask,
    Answer,
    /// 循环开着没有（阶段 3 P6，[`super::looped`]）。
    Loop,
    /// 会话当中换了预设（2026-11-30，`store/preset.rs`）：预设本身照 [`crate::store::preset_of`] 读。
    Preset,
    /// 经通道来的内层调用的结果（CT-1，[`super::inner_pieces`]）：外层调用的编号在 [`Record::parent`]，别的格同 `tool`。拼请求不带，
    /// 界面照它在外层那一步下面写一行（CT-1d）。
    Inner,
    /// 不进对话的一次请求花掉的（SU-1，[`super::spent`]）。
    Spent,
    /// 认不出的（新版本才有的）：不画。
    #[default]
    Other,
}

/// 回答里的一次工具调用。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub args: String,
}

/// 工具给人看的那一句（[`crate::tools::Said`] 读回来的样子）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    pub key: String,
    pub one: bool,
    pub fields: Vec<(String, String)>,
}

/// 人用 `!` 跑的命令（[`super::shell`]）：输出在 [`Record::output`]。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shell {
    pub command: String,
    pub exit: Option<i64>,
    pub signal: Option<i64>,
    pub ms: Option<u64>,
    pub reason: Option<String>,
}

/// 后台任务表写下的一句（阶段 3 P2，[`crate::jobs`]）：哪一个任务、结束的原因（监视的一批行是 `lines`）、退出码、信号、用时、
/// 这一批几行和原样的字。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobNote {
    pub job: String,
    pub report: String,
    pub exit: Option<i64>,
    pub signal: Option<i64>,
    pub ms: Option<u64>,
    pub lines: u64,
    pub out: String,
    /// 不叫醒她的（她自己停的、会话停下时停的）。
    pub quiet: bool,
    /// 是子代理的回报（阶段 3 P1）：子会话的编号；原样的回答在 `out`。
    pub agent: bool,
    pub session: String,
}

/// 读回来的一条记录：哪一种用哪几格见 [`super`] 的模块文档，没有的格是空的。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub kind: Kind,
    /// 预设（`store/preset.rs`）：会话当中换的那一条（[`Kind::Preset`]）、日志头一行带的那一格。
    pub preset: Option<crate::presets::Chosen>,
    /// 写下它的时刻（毫秒）；阶段 2 块二以前写的没有。
    pub at: Option<u64>,
    /// 你说的话、回答的字。
    pub text: String,
    /// 第一句话前面的环境说明（`light` 的不读）。
    pub context: String,
    /// 写下它的命令：重做撤掉一轮的 `revert`、重发的那句话（阶段 2 块三）。
    pub cause: Option<String>,
    pub reasoning: String,
    pub calls: Vec<Call>,
    pub usage: Usage,
    /// `供应商/模型`。
    pub model: String,
    /// 回答的那一次请求怎么来的（块二以前写的没有）。
    pub timing: Option<Timing>,
    /// 工具结果：调用编号、工具名、成没成、输出（`!` 命令的输出也在这里）、给人看的那一句、是不是被打断的。
    pub id: String,
    pub name: String,
    pub ok: bool,
    pub output: String,
    pub said: Option<Said>,
    pub cancelled: bool,
    pub shell: Option<Shell>,
    /// `revert`、`unrevert` 撤的、恢复的那一轮（一次撤几轮的写 `turns`）；`revert`、`withdraw` 跳过的几段行。
    pub turn: Option<u64>,
    pub turns: Vec<u64>,
    pub skip: Vec<(usize, usize)>,
    /// `end`：怎么结束的、错的种类、原话。
    pub reason: String,
    pub class: String,
    pub error: String,
    /// `compact`：换掉日志的前几行、怎么来的、摘要、人附的要求、压之前和压完估的用量（[`super::Compaction`]）。
    pub upto: usize,
    pub trigger: String,
    pub summary: String,
    pub notes: String,
    pub instructions: Option<String>,
    pub before: u64,
    pub after: u64,
    /// 你说的话附的图（阶段 2 块四）。
    pub images: Vec<crate::drivers::media::Image>,
    /// 你说的话里收成块的粘贴：在 `text` 里的起止（字节）、块上写的字（`pasted.rs`；旧日志没有）。
    pub pasted: Vec<(usize, usize, String)>,
    /// `effort`：换成的那一档；回到跟着配置的是 `None`。
    pub effort: Option<String>,
    /// `ask`：要人确认的种类（对方 agent 的是 `agent`，旧日志里还有高危命令的种类；模型问人的是空的）、到点替人拒的时刻；`answer`：怎么定的、提问的回答（不允许的理由在 `reason`）。
    pub hazard: String,
    pub expires: Option<u64>,
    pub decision: String,
    pub answers: Vec<super::Response>,
    /// 你说的话里后台任务表写下的那几句（阶段 3 P2）。
    pub job: Option<JobNote>,
    /// 别的会话发来的话（阶段 3 P1、P3）：发话的会话。
    pub from: Option<String>,
    /// 「空了告诉我」的通知（阶段 3 P3）：等的会话（原因在 `reason`）、`idle` 的那一行。
    pub peer: Option<String>,
    pub status: Option<String>,
    /// 循环、定时触发到点交进来的一句（阶段 3 P6）：任务的编号、哪一种、人亲手敲的 `/loop` 那一行；`loop` 那一种记录开着没有、
    /// 是不是重开时记的那一条。
    pub woke: Option<(String, String)>,
    pub typed: Option<String>,
    pub on: bool,
    pub closed: bool,
    /// 内层调用的外层调用的编号（CT-1）：人用 `!` 打的命令里的是空的。
    pub parent: String,
    /// 内层调用的参数原文（CT-5，`inner` 那一条的 `args`）：CT-5 以前记的、别的种类没有，是空的。
    pub args: String,
    /// 内层调用时 shell 所在的目录（CT-9d，`inner` 那一条的 `cwd`）：参数里的相对路径照它算。没记的（CT-9d 以前的、命令没交的）是
    /// 空的，照会话的工作目录。
    pub cwd: String,
}

impl Record {
    /// 读一行。`light` 的不读大的字（回答、思考、调用的参数、工具和命令的输出）：只列你说的话时用。
    ///
    /// # Errors
    ///
    /// 不是一个 JSON 对象，或者格的值的种类不对。
    pub fn parse(line: &[u8], light: bool) -> Result<Record, Error> {
        let mut src = line;
        let mut r = Reader::new(&mut src);
        let mut rec = Record::default();
        let mut timing = Timing::default();
        let mut timed = false;
        let mut shell = Shell::default();
        let mut note = JobNote::default();
        let mut shown = None;
        let mut pace = String::new();
        r.object(&mut |k, r| {
            match k {
                "k" => {
                    rec.kind = match r.string()?.as_str() {
                        "user" => Kind::User,
                        "assistant" => Kind::Assistant,
                        "tool" => Kind::Tool,
                        "revert" => Kind::Revert,
                        "withdraw" => Kind::Withdraw,
                        "end" => Kind::End,
                        "unrevert" => Kind::Unrevert,
                        "compact" => Kind::Compact,
                        "model" => Kind::Model,
                        "effort" => Kind::Effort,
                        "ask" => Kind::Ask,
                        "answer" => Kind::Answer,
                        "loop" => Kind::Loop,
                        "preset" => Kind::Preset,
                        "inner" => Kind::Inner,
                        "spent" => Kind::Spent,
                        // 派它的那一轮撤掉了的回报（阶段 3 P2）：照你说的那一种读（界面照样画），拼请求不带。
                        "job" => Kind::User,
                        _ => Kind::Other,
                    };
                }
                "at" => rec.at = Some(r.u64()?),
                "text" if !light || rec.kind == Kind::User => r.string_into(&mut rec.text)?,
                "reasoning" if !light => r.string_into(&mut rec.reasoning)?,
                "calls" => r.array(&mut |r| {
                    let mut call = Call::default();
                    r.object(&mut |k, r| match k {
                        "id" => r.string_into(&mut call.id),
                        "name" => r.string_into(&mut call.name),
                        "args" if !light => r.string_into(&mut call.args),
                        _ => r.skip(),
                    })?;
                    rec.calls.push(call);
                    Ok(())
                })?,
                "usage" => r.object(&mut |k, r| {
                    let v = r.u64()?;
                    match k {
                        "input" => rec.usage.input = v,
                        "output" => rec.usage.output = v,
                        "cache_read" => rec.usage.cache_read = v,
                        "cache_write" => rec.usage.cache_write = v,
                        _ => {}
                    }
                    Ok(())
                })?,
                "model" => r.string_into(&mut rec.model)?,
                "preset" => rec.preset = Some(crate::presets::Chosen::read(r)?),
                "seen" => {
                    timed = true;
                    timing.seen = r.u64()?;
                }
                "first" => timing.first = Some(r.u64()?),
                "bound" => timing.bound = Some(r.string()?),
                "alone" => timing.alone = r.bool()?,
                "ms" => {
                    let ms = r.u64()?;
                    timing.ms = ms;
                    shell.ms = Some(ms);
                }
                "spans" => r.array(&mut |r| {
                    let mut three = Vec::with_capacity(3);
                    r.array(&mut |r| r.u64().map(|v| three.push(v)))?;
                    if let [block, from, to] = three[..] {
                        timing.spans.push((block, from, to));
                    }
                    Ok(())
                })?,
                "parent" => r.string_into(&mut rec.parent)?,
                "args" if !light => r.string_into(&mut rec.args)?,
                "cwd" if !light => r.string_into(&mut rec.cwd)?,
                "id" => r.string_into(&mut rec.id)?,
                "name" => r.string_into(&mut rec.name)?,
                "ok" => rec.ok = r.bool()?,
                "output" if !light => r.string_into(&mut rec.output)?,
                "said" => rec.said = Some(said(r)?),
                "cancelled" => rec.cancelled = r.bool()?,
                "shell" => {
                    r.string_into(&mut shell.command)?;
                    rec.shell = Some(Shell::default());
                }
                "exit" => shell.exit = Some(r.i64()?),
                "signal" => shell.signal = Some(r.i64()?),
                "reason" => {
                    let reason = r.string()?;
                    shell.reason = Some(reason.clone());
                    rec.reason = reason;
                }
                "turn" => rec.turn = Some(r.u64()?),
                "turns" => r.array(&mut |r| r.u64().map(|t| rec.turns.push(t)))?,
                "skip" => r.array(&mut |r| {
                    let mut pair = Vec::with_capacity(2);
                    r.array(&mut |r| r.u64().map(|n| pair.push(n as usize)))?;
                    if let [from, to] = pair[..] {
                        rec.skip.push((from, to));
                    }
                    Ok(())
                })?,
                "class" => r.string_into(&mut rec.class)?,
                "error" => r.string_into(&mut rec.error)?,
                "context" if !light => r.string_into(&mut rec.context)?,
                "cause" => rec.cause = Some(r.string()?),
                "upto" => rec.upto = r.u64()? as usize,
                "trigger" => r.string_into(&mut rec.trigger)?,
                "summary" if !light => r.string_into(&mut rec.summary)?,
                "notes" if !light => r.string_into(&mut rec.notes)?,
                "instructions" => rec.instructions = Some(r.string()?),
                "before" => rec.before = r.u64()?,
                "after" => rec.after = r.u64()?,
                "effort" => rec.effort = Some(r.string()?),
                "hazard" => r.string_into(&mut rec.hazard)?,
                "expires" => rec.expires = Some(r.u64()?),
                "decision" => r.string_into(&mut rec.decision)?,
                "job" => note.job = r.string()?,
                "report" => note.report = r.string()?,
                "lines" => note.lines = r.u64()?,
                "quiet" => note.quiet = r.bool()?,
                "out" if !light => r.string_into(&mut note.out)?,
                "agent" => note.agent = r.bool()?,
                "session" => r.string_into(&mut note.session)?,
                "from" => rec.from = Some(r.string()?),
                "peer" => rec.peer = Some(r.string()?),
                "status" => rec.status = Some(r.string()?),
                "woke" => rec.woke = Some((r.string()?, String::new())),
                "pace" => pace = r.string()?,
                "typed" => rec.typed = Some(r.string()?),
                "on" => rec.on = r.bool()?,
                "closed" => rec.closed = r.bool()?,
                // 给人看的原话（阶段 3 P1：子会话里人说的话，`text` 是包了标签交给模型的那一块）：界面照它画。
                "shown" => shown = Some(r.string()?),
                "answers" => r.array(&mut |r| {
                    let mut a = super::Response::default();
                    r.object(&mut |k, r| match k {
                        "picked" => r.array(&mut |r| r.string().map(|p| a.picked.push(p))),
                        "text" => r.string().map(|t| a.text = Some(t)),
                        "notes" => r.string().map(|n| a.notes = Some(n)),
                        _ => r.skip(),
                    })?;
                    rec.answers.push(a);
                    Ok(())
                })?,
                "pasted" => r.array(&mut |r| {
                    let (mut from, mut to, mut label) = (0, 0, String::new());
                    r.object(&mut |k, r| match k {
                        "from" => r.u64().map(|v| from = v as usize),
                        "to" => r.u64().map(|v| to = v as usize),
                        "label" => r.string_into(&mut label),
                        _ => r.skip(),
                    })?;
                    rec.pasted.push((from, to, label));
                    Ok(())
                })?,
                "images" => r.array(&mut |r| {
                    let mut image = crate::drivers::media::Image::default();
                    r.object(&mut |k, r| match k {
                        "blob" => r.string_into(&mut image.blob),
                        "type" => r.string_into(&mut image.media_type),
                        "name" => r.string().map(|v| image.name = Some(v)),
                        "path" => r.string().map(|v| image.path = Some(v)),
                        "width" => r.u64().map(|v| image.width = v as u32),
                        "height" => r.u64().map(|v| image.height = v as u32),
                        _ => r.skip(),
                    })?;
                    rec.images.push(image);
                    Ok(())
                })?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        r.finish()?;
        if !note.job.is_empty() && rec.kind == Kind::User && !note.report.is_empty() {
            note.exit = shell.exit;
            note.signal = shell.signal;
            note.ms = shell.ms;
            rec.job = Some(note);
        }
        if rec.shell.is_some() {
            rec.shell = Some(shell);
        }
        if timed && rec.kind == Kind::Assistant {
            rec.timing = Some(timing);
        }
        if let Some(shown) = shown {
            rec.text = shown;
        }
        if let Some((_, kind)) = rec.woke.as_mut() {
            *kind = pace;
        }
        Ok(rec)
    }
}

impl Record {
    /// 同 `parse(line, true)`，只是工具的结果（日志里最大的那几行）不解析：只认种类和末尾的时刻（`at` 写在每条记录的最后），
    /// 别的格都是空的。轻读只要这两样（认一轮从哪开始、列你说的话、每轮起点的小表，PG-1、PG-2a）。
    ///
    /// # Errors
    ///
    /// 不是工具结果的那一行同 [`Record::parse`]。
    pub fn skim(line: &[u8]) -> Result<Record, Error> {
        let at = trailing_at(line).filter(|_| line.starts_with(br#"{"k":"tool""#));
        let Some(at) = at else {
            return Record::parse(line, true);
        };
        Ok(Record {
            kind: Kind::Tool,
            at: Some(at),
            ..Record::default()
        })
    }
}

/// 一行记录末尾的 `,"at":<毫秒>}`（这个 `}` 是整行的最后一个字：收的是最外层，`at` 是最外层的键）。不是这样结尾的（块二以前
/// 写的没有时刻）是 `None`，调的一方照整行解析。
fn trailing_at(line: &[u8]) -> Option<u64> {
    let body = line.strip_suffix(b"}")?;
    let start = body.len() - body.iter().rev().take_while(|b| b.is_ascii_digit()).count();
    let digits = &body[start..];
    if digits.is_empty() || !body[..start].ends_with(br#","at":"#) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

fn said(r: &mut Reader<'_>) -> Result<Said, Error> {
    let mut said = Said::default();
    r.object(&mut |k, r| match k {
        "key" => r.string_into(&mut said.key),
        "one" => r.bool().map(|one| said.one = one),
        "fields" => r.object(&mut |k, r| {
            let v = r.string()?;
            said.fields.push((k.to_owned(), v));
            Ok(())
        }),
        _ => r.skip(),
    })?;
    Ok(said)
}

/// 这一行是不是读得懂的一条记录（一个完整的 JSON 对象，后面没有别的）：打开会话时照它找日志中间坏了的那一行。
pub fn sound(line: &[u8]) -> bool {
    let mut src = line;
    let mut r = Reader::new(&mut src);
    matches!(r.peek(), Ok(Some(lm2_json::Token::BeginObject)))
        && r.skip().is_ok()
        && r.finish().is_ok()
}

#[cfg(test)]
mod tests {
    use super::super::{Timing, assistant_timed, end, tool_said, user};
    use super::*;
    use crate::openai::{Call as Wire, Reply};

    #[test]
    fn what_is_written_reads_back() {
        let said = Record::parse(&user("你好", Some("<env/>")), false).expect("读得懂");
        assert_eq!((said.kind, said.text.as_str()), (Kind::User, "你好"));
        assert!(said.at.is_some());
        let reply = Reply {
            text: "好".into(),
            reasoning: "想".into(),
            calls: vec![Wire {
                id: "c1".into(),
                name: "read".into(),
                arguments: "{}".into(),
            }],
            ..Reply::default()
        };
        let timing = Timing {
            seen: 3,
            first: Some(20),
            ms: 900,
            spans: vec![(0, 20, 300), (1, 310, 800), (2, 810, 890)],
            ..Timing::default()
        };
        let back =
            Record::parse(&assistant_timed(&reply, "p/m", Some(&timing)), false).expect("读得懂");
        assert_eq!(back.timing, Some(timing));
        assert_eq!((back.text.as_str(), back.reasoning.as_str()), ("好", "想"));
        assert_eq!(back.calls[0].args, "{}");
        let light = Record::parse(&assistant_timed(&reply, "p/m", None), true).expect("读得懂");
        assert!(light.text.is_empty() && light.calls[0].args.is_empty() && light.timing.is_none());
        let said = crate::tools::Said {
            key: "read",
            fields: vec![("path", "a.txt".into())],
            one: true,
        };
        let tool = Record::parse(
            &tool_said("c1", "read", false, "x", Some(&said), true),
            false,
        )
        .expect("读得懂");
        assert!(tool.cancelled && !tool.ok);
        assert_eq!(
            tool.said,
            Some(Said {
                key: "read".into(),
                one: true,
                fields: vec![("path".into(), "a.txt".into())]
            })
        );
        let ended =
            Record::parse(&end("error", Some(("auth", "HTTP 401: no"))), false).expect("读得懂");
        assert_eq!(
            (ended.kind, ended.reason.as_str(), ended.class.as_str()),
            (Kind::End, "error", "auth")
        );
        assert!(
            sound(b"{\"k\":\"user\"}")
                && !sound("{坏了".as_bytes())
                && !sound(b"{\"k\":1} x")
                && !sound(b"[]")
        );
    }
}
