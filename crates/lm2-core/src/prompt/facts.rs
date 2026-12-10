//! 回合开始时接在那一句前面的几块（照旧程序内核 `kernel/facts.rs` 的 `boundary`，和引擎回合开始的两个模块 `memory`、
//! `skills/watch`），照这个先后：
//!
//! 1. 环境（时间到十分钟一档、时区、工作目录）、会话编号、模型（供应商、模型名、思考强度）：每一块和有效历史里同一类的最近一块比，
//!    逐字节相同的不带；
//! 2. 记忆的目录（[`super::memory`]）：有效历史里没带过的带一块；
//! 3. 技能列表变了的那一块（[`super::pin`]）：和有效历史里最近的那一块（没有的照会话定下的那一份）不一样的交一份完整的。会话的
//!    头一句话时定下那一份（记一条 `skills`），这一句不带。
//!
//! 以前还带项目说明（`AGENTS.md`，2026-11-28 去掉了）：以前的日志里留着的那几块照外壳认出来（[`super::old_docs`]），查有效历史时
//! 整块跳过，切 Anthropic 的一块一块时照旧单成一块。
//!
//! 有效历史是最近一次还算数的压缩、清空以后、没被撤掉的那几行：所以压缩以后的头一个回合几块都重新带上，撤掉头一轮以后也是。
//! 只在开一个回合的那一句话前面带（全屏里回答进行中插的话不带，同旧程序：只在开回合时查）。
//!
//! 旧程序认「交过没有」照的是每一块注入时记下的模块和指纹；新主干的日志里只有字，这里照外壳认出每一块（[`blocks`]）。

use std::path::Path;

use super::{memory, old_docs, pin};
use crate::presets::Fact;
use crate::setup::Paths;
use crate::store::Log;

/// 这一个回合是谁、在哪：拼那几块要的。
pub struct Identity<'a> {
    /// 会话的工作目录。
    pub cwd: &'a Path,
    /// 会话编号。
    pub session: &'a str,
    /// 供应商（配置里的编号）、模型名。
    pub provider: &'a str,
    pub model: &'a str,
    /// 这一次请求用的思考强度（[`crate::turn::Conn::effort`]）；没有的写 `default`。
    pub effort: Option<&'a str>,
    /// 数据放的几处：记忆的目录是 `<数据目录>/memory`，技能照配置目录、缓存目录找，开关照 `config.toml`。
    pub paths: &'a Paths,
    /// 模型那一行排在最后（这个进程里上一个回合以后换过模型、思考强度的：旧程序换了的限额到回合开始的挂接点以后才交给内核，
    /// 那一行由挂接点以后的那一次查补上，排在项目说明、记忆、技能后面）。
    pub model_after: bool,
    /// 会话的预设（阶段 3 P7）：无功能的什么都不带；别的技能照它筛。
    pub preset: &'a crate::presets::Chosen,
}

/// 环境、会话编号、模型这三类（一块一行）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Env,
    Session,
    Model,
}

/// 认出来的一块。
enum Block {
    Line(Line, String),
    Memory,
    /// 技能列表变了的那一块里的列表。
    Skills(Option<String>),
}

/// 这一个回合开始的那一句前面要带的几块（都以换行结尾）；都不用带的是 `None`。日志里还没有定下技能列表的，先记一条（模块文档）。
pub fn facts(log: &Log, who: &Identity<'_>) -> Option<String> {
    // 无功能的预设：回合开始什么都不注入（同旧程序）。
    if who.preset.is_bare() {
        return None;
    }
    let lines = three(who);
    let seen = latest(log);
    let mut out = String::new();
    let mut model = None;
    for (kind, text) in &lines {
        let last = seen.iter().find_map(|b| match b {
            Block::Line(k, line) if k == kind => Some(line),
            _ => None,
        });
        if last == Some(text) {
            continue;
        }
        if *kind == Line::Model && who.model_after {
            model = Some(text);
            continue;
        }
        out.push_str(text);
        out.push('\n');
    }
    // 应急模式（阶段 3 的 P14）没有记忆、技能（同旧程序）；记忆的目录、技能列表要读文件的工具（同旧程序 `reads_files`）：预设里
    // 关了 `read` 的不交（阶段 3 P7）。
    let rescue = crate::rescue::on();
    let reads = who.preset.allows("read");
    // 预设关了「记忆」的也不交（2026-11-30；2026-11-28 起原来是「注入环境信息」里的「记忆的索引」）。
    let memory_on = who.preset.remembers();
    if !rescue && reads && memory_on && !seen.iter().any(|b| matches!(b, Block::Memory)) {
        out.push_str(&memory::block(&who.paths.data.join("memory")));
    }
    let doc = || {
        crate::setup::config(who.paths)
            .ok()
            .flatten()
            .unwrap_or_default()
    };
    // 预设开着的技能（阶段 3 P7：`skill-<名字>`）。
    let allowed = |mut skills: Vec<crate::skills::Skill>| {
        skills.retain(|s| reads && who.preset.allows(&crate::skills::feature_id(&s.head.name)));
        skills
    };
    match pin::pinned(log) {
        _ if rescue => {}
        // 会话的头一句话：定下这一份，系统提示照它写，这一句不带；指纹先量（找的时候变了的，下一个回合照指纹不一样再找一遍）。
        // 写不进去的下一句再定。这一步以前开的会话（日志里早有话、没有定下的）不补记：系统提示每个回合照这时找得到的写
        // （`Conn::pin`），也就没有「变了」的那一块。
        None if log.context_line(log.len()).is_none() => {
            let doc = doc();
            let stamp = crate::skills::watch::Stamp::of(who.paths, &doc);
            let (skills, _) = crate::skills::look(who.paths, &doc);
            let now = crate::skills::listing(&allowed(skills));
            if log.append(&pin::record(now.as_deref())).is_ok() {
                *log.skills_stamp() = Some(stamp);
            }
        }
        None => {}
        // 以后的回合（同旧程序 `skills_turn`）：指纹和上一次的一样的什么都不读、不交（压缩以后也是）；不一样的再找一遍，列出来的
        // 和她最后看到的（有效历史里最后一块技能列表，没有的是定下的那一份）不一样的交一份完整的。
        Some(pinned) => {
            let doc = doc();
            let stamp = crate::skills::watch::Stamp::of(who.paths, &doc);
            let changed = log.skills_stamp().replace(stamp.clone()) != Some(stamp);
            if changed {
                let now =
                    crate::skills::listing(&allowed(crate::skills::watch::again(who.paths, &doc)));
                let last = seen
                    .iter()
                    .find_map(|b| match b {
                        Block::Skills(listing) => Some(listing.clone()),
                        _ => None,
                    })
                    .unwrap_or(pinned);
                if last != now {
                    out.push_str(&pin::changed(now.as_deref()));
                }
            }
        }
    }
    if let Some(text) = model {
        out.push_str(text);
        out.push('\n');
    }
    (!out.is_empty()).then_some(out)
}

/// 环境、会话编号、模型那三行，照预设的「注入环境信息」开关（2026-11-28）：关了的那一行不出，环境那一行少关了的属性
/// （[`super::env_told`]）。都开着的和以前一样三行。
fn three(who: &Identity<'_>) -> Vec<(Line, String)> {
    let tells = |fact| who.preset.tells(fact);
    let mut out = Vec::with_capacity(3);
    if let Some(env) = super::env_told(who.cwd, tells(Fact::Time), tells(Fact::Workdir)) {
        out.push((Line::Env, env));
    }
    if tells(Fact::Session) {
        out.push((
            Line::Session,
            super::fill(super::core_text::session(), &[("id", who.session)]),
        ));
    }
    if tells(Fact::Model) {
        out.push((
            Line::Model,
            super::fill(
                super::core_text::model(),
                &[
                    ("provider", who.provider),
                    ("name", who.model),
                    ("effort", who.effort.unwrap_or("default")),
                ],
            ),
        ));
    }
    out
}

/// 回合里压缩过以后要补的那几行（旧程序压完照有效历史把环境、会话编号、模型查一遍，`refresh_facts`）：和压完的有效历史里最近的
/// 不一样的带上；记忆、技能是回合开始时的，不在这里。都不用带的是 `None`。
pub fn refreshed(log: &Log, who: &Identity<'_>) -> Option<String> {
    if who.preset.is_bare() {
        return None;
    }
    missing(&latest(log), who)
}

/// 同 [`refreshed`]，照「换掉了前 `upto` 行」的那一份有效历史比（那一条压缩还没记下：压完估的用量要算上它们，`turn/compact.rs`）。
pub fn refreshed_from(log: &Log, who: &Identity<'_>, upto: usize) -> Option<String> {
    missing(&latest_from(log, upto, None), who)
}

/// 三行里 `seen` 没有的、不一样的。
fn missing(seen: &[Block], who: &Identity<'_>) -> Option<String> {
    let mut out = String::new();
    for (kind, text) in three(who) {
        let last = seen.iter().find_map(|b| match b {
            Block::Line(k, line) if *k == kind => Some(line),
            _ => None,
        });
        if last != Some(&text) {
            out.push_str(&text);
            out.push('\n');
        }
    }
    (!out.is_empty()).then_some(out)
}

/// 压完补的那几行记成的一条（不是消息）：`before` 是这一轮还没回答过时触发它的那一句（照它排在那一句前面），回答过的照它在日志里的
/// 位置排（`turn/body/plan.rs`）。
pub fn refreshed_record(context: &str, before: Option<usize>) -> Vec<u8> {
    let mut out = br#"{"k":"facts","context":"#.to_vec();
    // 写进 Vec 不会出错。
    let _ = lm2_json::Writer::new(&mut out).string(context);
    if let Some(line) = before {
        out.extend_from_slice(format!(r#","before":{line}"#).as_bytes());
    }
    out.push(b'}');
    out
}

/// 开回合时补的那几块记成的一条（不是消息，2026-11-28 帮手四十九）：这一轮由排着、落盘时没带那几块的一句开（回答进行中插的、回报
/// 叫醒的），开的时候照有效历史查出来要带的（同旧程序每个回合开始的挂接点查一遍：回答进行中换了模型、这一轮说完了才听到插的话的，
/// 模型那一行跟着它交给换过的模型）。拼请求时排在这一轮头一句前面、和它并成一条（`turn/body/plan.rs`）；查有效历史时同一句话前面
/// 带的算（`store/log.rs` 把它记进带着环境说明的那几行）。
pub fn opened_record(context: &str) -> Vec<u8> {
    let mut out = br#"{"k":"opened","context":"#.to_vec();
    // 写进 Vec 不会出错。
    let _ = lm2_json::Writer::new(&mut out).string(context);
    out.push(b'}');
    out
}

/// 第 `line` 行是压完补的那几行（[`refreshed_record`]）：交回字和排在哪一句前面。
fn refreshed_at(log: &Log, line: usize) -> Option<(String, Option<usize>)> {
    let mut buf = Vec::new();
    log.read(line, &mut buf).ok()?;
    if !buf.starts_with(br#"{"k":"facts""#) {
        return None;
    }
    let (mut context, mut before) = (String::new(), None);
    let mut src = &buf[..];
    lm2_json::Reader::new(&mut src)
        .object(&mut |k, r| match k {
            "context" => r.string_into(&mut context),
            "before" => r.u64().map(|n| before = usize::try_from(n).ok()),
            _ => r.skip(),
        })
        .ok()?;
    Some((context, before))
}

/// 第 `checkpoint` 行那一条压缩后面紧跟着的、压完补的那几行（[`refreshed_record`]；中间可能夹着别的线程这时写进来的一两句，往后
/// 看几行），只看前 `len` 行：交回它在第几行、字、排在哪一句前面。
pub fn refreshed_after(
    log: &Log,
    checkpoint: usize,
    len: usize,
) -> Option<(usize, String, Option<usize>)> {
    (checkpoint + 1..len.min(checkpoint + 5))
        .filter(|&line| !log.skipped(line))
        .find_map(|line| refreshed_at(log, line).map(|(text, before)| (line, text, before)))
}

/// 有效历史里每一种最近的那一块：从最近一句带着环境说明的话往前找，到最近一次还算数的
/// 压缩、清空换掉的那几行为止。
fn latest(log: &Log) -> Vec<Block> {
    let len = log.len();
    let checkpoint = log.checkpoint(len);
    let from = checkpoint.map_or(0, |c| c.upto);
    // 压完补的那几行（紧跟着那一条压缩，`refreshed_record`）也在有效历史里，照它的位置排。
    let refreshed = checkpoint
        .and_then(|c| refreshed_after(log, c.line, len))
        .map(|(line, text, _)| (line, text));
    latest_from(log, from, refreshed)
}

/// 同 [`latest`]：有效历史从第 `from` 行起，压完补的那几行是 `refreshed`。
fn latest_from(log: &Log, from: usize, mut refreshed: Option<(usize, String)>) -> Vec<Block> {
    let len = log.len();
    let mut found: Vec<Block> = Vec::new();
    let mut before = len;
    let mut buf = Vec::new();
    loop {
        let line = log.context_line(before).filter(|&line| line >= from);
        let context = match (line, &refreshed) {
            (l, Some((at, _))) if l.is_none_or(|l| l < *at) => refreshed.take().map(|(_, c)| c),
            (Some(line), _) => {
                before = line;
                if log.read(line, &mut buf).is_err() {
                    continue;
                }
                let Ok(rec) = crate::record::Record::parse(&buf, false) else {
                    continue;
                };
                Some(rec.context)
            }
            (None, _) => None,
        };
        let Some(context) = context else {
            break;
        };
        // 同一句里同一类有两行的（还没开会话时选了思考程度，头一句先写开会话时的模型那一行、后面再接换成的那一档）照后一行算。
        for block in blocks(&context).into_iter().rev() {
            let have = found.iter().any(|b| match (b, &block) {
                (Block::Line(a, _), Block::Line(b, _)) => a == b,
                (Block::Memory, Block::Memory) => true,
                (Block::Skills(_), Block::Skills(_)) => true,
                _ => false,
            });
            if !have {
                found.push(block);
            }
        }
    }
    found
}

/// 一句话前面带的那几块照外壳认出来，照先后（[`facts`] 写的样子）。以前带的项目说明（[`old_docs`]）整块跳过。
fn blocks(context: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut lines = context.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let one = line.trim_end_matches('\n');
        let kind = [
            ("<env ", Line::Env),
            ("<session ", Line::Session),
            ("<model ", Line::Model),
        ]
        .into_iter()
        .find_map(|(head, kind)| one.starts_with(head).then_some(kind));
        if let Some(kind) = kind {
            out.push(Block::Line(kind, one.to_owned()));
        } else if line.starts_with(old_docs::OPEN_PREFIX) {
            take_until(&mut lines, old_docs::CLOSE, &mut String::new());
        } else if line.starts_with(memory::HEAD) {
            take_until(&mut lines, "</memory>\n", &mut String::new());
            out.push(Block::Memory);
        } else if line == pin::open_line() {
            let mut inner = String::new();
            take_until(&mut lines, pin::close_line(), &mut inner);
            let inner = inner.strip_suffix(pin::close_line()).unwrap_or(&inner);
            out.push(Block::Skills(pin::listing_of(inner)));
        }
    }
    out
}

/// 一句话前面带的那几块各自的那一段字（照 [`blocks`] 的认法切，先后不变；认不出的那几行并在前一块里，开头认不出的自成一块）：
/// Anthropic 的请求里一块一个 `text`（同旧程序：每一块是一条单独的事实，2026-11-27 帮手四十三）。以前带的项目说明
/// （[`old_docs`]：换一份的那一句、接着的几份、截断的那一句）照旧切成一块，以前的会话发出去的和原来一样。
pub(crate) fn pieces(context: &str) -> Vec<&str> {
    let replaced_head = old_docs::REPLACED_PREFIX;
    let mut starts = vec![0];
    let mut at = 0;
    let mut until: Option<&str> = None;
    let mut in_docs = false;
    for line in context.split_inclusive('\n') {
        let here = at;
        at += line.len();
        if let Some(close) = until {
            if line == close {
                until = None;
            }
            continue;
        }
        if in_docs
            && (line.starts_with(old_docs::OPEN_PREFIX) || line.starts_with(old_docs::CUT_PREFIX))
        {
            if line.starts_with(old_docs::OPEN_PREFIX) {
                until = Some(old_docs::CLOSE);
            }
            continue;
        }
        in_docs = false;
        let one = line.trim_end_matches('\n');
        let start = if ["<env ", "<session ", "<model "]
            .iter()
            .any(|h| one.starts_with(h))
        {
            true
        } else if line.starts_with(old_docs::OPEN_PREFIX) || line.starts_with(replaced_head) {
            in_docs = true;
            if !line.starts_with(replaced_head) {
                until = Some(old_docs::CLOSE);
            }
            true
        } else if line.starts_with(memory::HEAD) {
            until = Some("</memory>\n");
            true
        } else if line == pin::open_line() {
            until = Some(pin::close_line());
            true
        } else {
            false
        };
        if start && here > 0 {
            starts.push(here);
        }
    }
    let mut out: Vec<&str> = Vec::with_capacity(starts.len());
    for (n, &from) in starts.iter().enumerate() {
        let to = starts.get(n + 1).copied().unwrap_or(context.len());
        if to > from {
            out.push(&context[from..to]);
        }
    }
    out
}

/// 接着往下收，到收尾的那一行（连它）为止。
fn take_until<'a>(
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    close: &str,
    into: &mut String,
) {
    for line in lines.by_ref() {
        into.push_str(line);
        if line == close {
            return;
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "facts/told.rs"]
mod told;
