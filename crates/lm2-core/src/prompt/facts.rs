//! 回合开始时接在那一句前面的几块（照旧程序内核 `kernel/facts.rs` 的 `boundary`，和引擎回合开始的两个模块 `memory`、
//! `skills/watch`）。SY-1（2026-12-13 项目主人定：system 只留提示词）起，原来在系统提示里的几样也在这里，照这个先后：
//!
//! 1. 本机、版本（`machine.txt`、`agent-version.txt`）；
//! 2. 用户身份（`<user>`，[`super::profile`]）、普通子代理的场所说明（`jobs/subagent-venue.txt`，[`Identity::venue`]）；
//! 3. 环境（时间到十分钟一档、时区、工作目录）、会话编号、模型（供应商、模型名、思考强度），后面接「工具使用教学」那一块（EG-1，
//!    [`super::core_text::GUIDE`]：有效历史里没有的带，开回合、压完补的都带；预设里没有 `shell` 的不带，EG-2）；
//! 4. 记忆的目录（[`super::memory`]）：有效历史里没带过的带一块（只在回合开始带，压完补的那几行里没有）；
//! 5. 技能列表（[`super::pin`]）：有效历史里没有的交原文，有、和这时的不一样的交一份外壳里的完整列表（一个都没有了的说一句）；
//! 6. MCP 服务交的说明（[`Identity::mcp`]，`mcp/instructions.txt` 的外壳，一个服务一块）：有效历史里同一个服务最近的那一块和
//!    这时的不一样的交这时的；服务关了、它的工具不在工具面上了的说一句（`mcp/closed.txt`）。
//!
//! 1、3 每一行、2、5、6 每一块都和有效历史里同一类最近的那一块比，逐字节相同的不带：会话的头一轮、压缩和撤销拿走了的以后、发版换了
//! 版本以后、以前开的会话（那几样当时在系统提示里，有效历史里没有）都照这一条补上一次。用户身份没了的（配置里清空了、预设关了）
//! 说一句（`profile-none.txt`）；本机、版本、环境那几行关了的不说。
//!
//! 以前还带项目说明（`AGENTS.md`，2026-11-28 去掉了）：以前的日志里留着的那几块照外壳认出来（[`super::old_docs`]），查有效历史时
//! 整块跳过，切 Anthropic 的一块一块时照旧单成一块。
//!
//! 有效历史是最近一次还算数的压缩、清空以后、没被撤掉的那几行。只在开一个回合的那一句话前面带（全屏里回答进行中插的话不带，同
//! 旧程序：只在开回合时查）；回合里压缩过的，压完的头一次请求照旧补（[`refreshed`]，记忆的目录除外）。
//!
//! 旧程序认「交过没有」照的是每一块注入时记下的模块和指纹；新主干的日志里只有字，这里照外壳认出每一块（[`blocks`]）。

use std::path::Path;

use super::{memory, pin};
use crate::presets::Fact;
use crate::setup::Paths;
use crate::store::Log;

/// 用户身份没了的那一句、普通子代理的场所说明、MCP 服务关了的那一句（`{name}` 是服务名）：认法在 `facts/shells.rs`。
use shells::{MCP_CLOSED, PROFILE_NONE, mcp_name};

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
    /// 数据放的几处：记忆的目录是 `<数据目录>/memory`，技能照配置目录、缓存目录找，开关、用户身份照 `config.toml`。
    pub paths: &'a Paths,
    /// 模型那一行排在最后（这个进程里上一个回合以后换过模型、思考强度的：旧程序换了的限额到回合开始的挂接点以后才交给内核，
    /// 那一行由挂接点以后的那一次查补上，排在项目说明、记忆、技能后面）。
    pub model_after: bool,
    /// 会话的预设（阶段 3 P7）：无功能的什么都不带；别的技能照它筛。
    pub preset: &'a crate::presets::Chosen,
    /// 普通子代理的场所说明（[`crate::turn::Conn::venue`]）：有的带上，不带用户身份（同 Miyu：子代理不带）；主会话、fork 的是
    /// `None`。
    pub venue: Option<&'a str>,
    /// 这时工具面上的 MCP 服务交的说明（[`crate::turn::Conn::mcp_blocks`]，照服务名排好）：`None` 的这一次不比 MCP 那几块（开回合
    /// 的那一句落盘时还没读 MCP 服务，回合开始读过以后另查一遍，`turn.rs`）。
    pub mcp: Option<&'a [String]>,
}

/// 一行一块的几类。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Machine,
    Version,
    Env,
    Session,
    Model,
    /// 能经命令用的工具的名字（CT-3 起带过，CT-9b 起不再带）：以前的日志里留着的那一行照旧认出来、单成一块，以前的会话发出去的
    /// 和原来一样。
    Tools,
}

/// 认出来的一块。
enum Block {
    Line(Line, String),
    Memory,
    /// 「工具使用教学」那一块（EG-1）。
    Guide,
    /// 技能列表（原文那一份、变了的那一块）里的列表；「一个都没有了」那一句是 `None`。
    Skills(Option<String>),
    /// 用户身份那一块（不带末尾的换行）；「没了」那一句是 `None`。
    Profile(Option<String>),
    /// 普通子代理的场所说明。
    Venue,
    /// 一个 MCP 服务交的说明那一块（不带末尾的换行）；「关了」那一句是 `None`。
    Mcp(String, Option<String>),
}

impl Block {
    /// 和 `other` 是同一类（MCP 的照服务名分）。
    fn same_kind(&self, other: &Block) -> bool {
        match (self, other) {
            (Block::Line(a, _), Block::Line(b, _)) => a == b,
            (Block::Mcp(a, _), Block::Mcp(b, _)) => a == b,
            (Block::Memory, Block::Memory)
            | (Block::Guide, Block::Guide)
            | (Block::Skills(_), Block::Skills(_))
            | (Block::Profile(_), Block::Profile(_))
            | (Block::Venue, Block::Venue) => true,
            _ => false,
        }
    }
}

/// 这一个回合开始的那一句前面要带的几块（都以换行结尾）；都不用带的是 `None`。
pub fn facts(log: &Log, who: &Identity<'_>) -> Option<String> {
    // 无功能的预设：回合开始什么都不注入（同旧程序）。
    if who.preset.is_bare() {
        return None;
    }
    due(log, &latest(log), who, true)
}

/// 本机、版本那两行，环境、会话编号、模型那三行，照预设的「注入环境信息」开关（2026-11-28）：关了的那一行不出，环境那一行少
/// 关了的属性（[`super::env_told`]）。
fn lines(who: &Identity<'_>) -> Vec<(Line, String)> {
    let tells = |fact| who.preset.tells(fact);
    let mut out = Vec::with_capacity(5);
    if tells(Fact::Machine) {
        out.push((Line::Machine, super::machine_fact()));
    }
    if tells(Fact::Harness) {
        out.push((Line::Version, super::version_fact()));
    }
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

/// `seen`（有效历史里每一类最近的那一块）里没有的、和它不一样的几块，照模块文档的先后。`opening` 的是回合开始（带记忆的目录、
/// 模型那一行照 [`Identity::model_after`] 排），不是的是压完补的那几行。
fn due(log: &Log, seen: &[Block], who: &Identity<'_>, opening: bool) -> Option<String> {
    let last = |kind: &Block| seen.iter().find(|b| b.same_kind(kind));
    let mut out = String::new();
    let mut model = None;
    let mut config = None;
    let lines = lines(who);
    let mut push_lines = |out: &mut String, kinds: &[Line]| {
        for (kind, text) in lines.iter().filter(|(k, _)| kinds.contains(k)) {
            let fresh = match last(&Block::Line(*kind, String::new())) {
                Some(Block::Line(_, line)) => line != text,
                _ => true,
            };
            if !fresh {
                continue;
            }
            if *kind == Line::Model && opening && who.model_after {
                model = Some(text.clone());
                continue;
            }
            out.push_str(text);
            out.push('\n');
        }
    };
    push_lines(&mut out, &[Line::Machine, Line::Version]);
    // 用户身份：普通子代理不带；预设关了的照「没了」算。
    let profile = match who.venue.is_none() && who.preset.tells(Fact::Profile) {
        true => super::profile::block(doc(&mut config, who.paths)),
        false => None,
    };
    match (last(&Block::Profile(None)), profile) {
        (None, Some(now)) => push_block(&mut out, &now),
        (Some(Block::Profile(Some(was))), Some(now)) if *was != now => push_block(&mut out, &now),
        (Some(Block::Profile(Some(_))), None) => out.push_str(PROFILE_NONE),
        (Some(Block::Profile(None)), Some(now)) => push_block(&mut out, &now),
        _ => {}
    }
    if let Some(venue) = who.venue
        && last(&Block::Venue).is_none()
    {
        push_block(&mut out, venue);
    }
    push_lines(&mut out, &[Line::Env, Line::Session, Line::Model]);
    // 应急模式（阶段 3 的 P14）没有记忆、技能（同旧程序）；记忆的目录、技能列表要读文件（同旧程序 `reads_files`）：CT-3 起读文件
    // 用 shell（`cat`），预设里没有 `shell` 的不交（原来照 `read`）。
    let rescue = crate::rescue::on();
    let reads = who.preset.allows("shell");
    // 工具使用教学（EG-1）：环境那几行后面、记忆的目录前面。压缩拿走了的压完补回来（不同于记忆的目录，只在开回合带）。预设里
    // 没有 `shell` 的不给（EG-2）：用不了任何命令，这两段没有意义。
    if reads && who.preset.tells(Fact::Guide) && last(&Block::Guide).is_none() {
        out.push_str(super::core_text::GUIDE);
    }
    // 预设关了「记忆」的也不交（2026-11-30；2026-11-28 起原来是「注入环境信息」里的「记忆的索引」）。
    if opening && !rescue && reads && who.preset.remembers() && last(&Block::Memory).is_none() {
        out.push_str(&memory::blocks(&who.paths.data, who.cwd));
    }
    if !rescue {
        let now = skills_now(log, who, doc(&mut config, who.paths));
        match last(&Block::Skills(None)) {
            None => {
                if let Some(listing) = &now {
                    push_block(&mut out, listing);
                }
            }
            Some(Block::Skills(was)) if *was != now => out.push_str(&pin::changed(now.as_deref())),
            _ => {}
        }
    }
    if let Some(blocks) = who.mcp {
        mcp_due(seen, blocks, &mut out);
    }
    if let Some(text) = model {
        out.push_str(&text);
        out.push('\n');
    }
    (!out.is_empty()).then_some(out)
}

/// 配置（读一次；读不了、没有的照空的）。
fn doc<'c>(config: &'c mut Option<crate::toml::Doc>, paths: &Paths) -> &'c crate::toml::Doc {
    config.get_or_insert_with(|| {
        crate::setup::config(paths)
            .ok()
            .flatten()
            .unwrap_or_default()
    })
}

/// 接上一块，末尾补一个换行。
fn push_block(out: &mut String, block: &str) {
    out.push_str(block);
    out.push('\n');
}

/// 这时的技能列表（[`crate::skills::listing`]，照预设开着的、要读文件的工具筛过；一个都没有的是 `None`）：指纹（旧程序
/// `skills/watch.rs`）和这个会话上一次量的一样的不再找，照上一次列出来的那一份；不一样的再找一遍（会话的头一轮照
/// [`crate::skills::look`]，先写好自带的那几个）。
fn skills_now(log: &Log, who: &Identity<'_>, doc: &crate::toml::Doc) -> Option<String> {
    let stamp = crate::skills::watch::Stamp::of(who.paths, doc);
    let mut cached = log.skills_stamp();
    if let Some((was, listing)) = cached.as_ref()
        && *was == stamp
    {
        return listing.clone();
    }
    let skills = match log.context_line(log.len()).is_none() {
        true => crate::skills::look(who.paths, doc).0,
        false => crate::skills::watch::again(who.paths, doc),
    };
    let reads = who.preset.allows("shell");
    let allowed: Vec<_> = skills
        .into_iter()
        .filter(|s| reads && who.preset.allows(&crate::skills::feature_id(&s.head.name)))
        .collect();
    let listing = crate::skills::listing(&allowed);
    *cached = Some((stamp, listing.clone()));
    listing
}

/// MCP 服务的说明：`now` 里每一块和有效历史里同一个服务最近的那一块不一样的带上；有效历史里还在、`now` 里没有了的服务说一句。
fn mcp_due(seen: &[Block], now: &[String], out: &mut String) {
    let named: Vec<(String, &String)> = now
        .iter()
        .filter_map(|block| Some((mcp_name(block.lines().next()?)?.to_owned(), block)))
        .collect();
    for (name, block) in &named {
        let was = seen.iter().find_map(|b| match b {
            Block::Mcp(n, was) if n == name => Some(was.as_deref()),
            _ => None,
        });
        if was != Some(Some(block.trim_end())) {
            push_block(out, block.trim_end());
        }
    }
    for b in seen {
        if let Block::Mcp(name, Some(_)) = b
            && !named.iter().any(|(n, _)| n == name)
        {
            out.push_str(&MCP_CLOSED.replace("{name}", name));
        }
    }
}

/// 回合里压缩过以后要补的那几块（旧程序压完照有效历史把环境、会话编号、模型查一遍，`refresh_facts`）：和压完的有效历史里最近的
/// 不一样的带上，记忆的目录除外（它是回合开始的）。都不用带的是 `None`。
pub fn refreshed(log: &Log, who: &Identity<'_>) -> Option<String> {
    if who.preset.is_bare() {
        return None;
    }
    due(log, &latest(log), who, false)
}

/// 同 [`refreshed`]，照「换掉了前 `upto` 行」的那一份有效历史比（那一条压缩还没记下：压完估的用量要算上它们，`turn/compact.rs`）。
pub fn refreshed_from(log: &Log, who: &Identity<'_>, upto: usize) -> Option<String> {
    if who.preset.is_bare() {
        return None;
    }
    due(log, &latest_from(log, upto, None), who, false)
}

/// 回合开始读过 MCP 服务以后（`turn.rs`）：工具面上的服务交的说明 `blocks` 和有效历史里的比，要带的几块（[`opened_record`]
/// 记成一条，排在这一轮头一句前面）。无功能的预设没有 MCP 服务。写不进日志的，下一个回合再比。
pub fn mcp_opened(log: &Log, blocks: &[String]) -> Option<String> {
    let seen = latest(log);
    let mut out = String::new();
    mcp_due(&seen, blocks, &mut out);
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
            if !found.iter().any(|b| b.same_kind(&block)) {
                found.push(block);
            }
        }
    }
    found
}

mod shells;
use shells::blocks;
pub(crate) use shells::pieces;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "facts/told.rs"]
mod told;

#[cfg(test)]
#[path = "facts/project_tests.rs"]
mod project_tests;

#[cfg(test)]
#[path = "facts/guide_tests.rs"]
mod guide_tests;
