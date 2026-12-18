//! 撤回（手机应用的约定「撤回」，2026-12-03 帮手三十六）：`_litemiyu/session/undo` 撤掉点名的那一轮和它后面还没撤的，给「重新
//! 生成」「编辑」用。不另造一套：认一轮照终端重开会话以后 `/undo` 的那一份（`core::earlier_in`），日志里记的是同样的 `revert`
//! 标记（一轮一条，同连按几次 `/undo`），拼请求、重放、终端重开都照它跳过；停掉那几轮派出去的后台命令、子代理也照终端。改过的
//! 文件不改回（同终端）。
//!
//! 只有 Android 的程序（和本机的单元测试）编它；ACP 那一层（`lm2` 的 `cli/acp/undo.rs`）是薄壳。

use lm2_core::record::{self, read::Kind, read::Record};
use lm2_core::store::{Log, Session};

/// 要撤的一轮：轮号（开它的那一行的序号，从 1 数）、从日志的哪一行到哪一行（半开）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn {
    pub id: u64,
    pub from: usize,
    pub to: usize,
}

/// 撤不了：没有能撤的轮（`nothing_to_revert`）；点名的那一轮不在能撤的那几轮里（`unknown_turn`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    Nothing,
    UnknownTurn,
}

impl Refused {
    /// 约定里的固定代号（`data.reason`）。
    pub fn reason(self) -> &'static str {
        match self {
            Refused::Nothing => "nothing_to_revert",
            Refused::UnknownTurn => "unknown_turn",
        }
    }
}

/// 撤掉了什么：几轮的轮号（从早到晚），一起撤掉的压缩、清空各几次，停了几个后台命令、子代理（同终端撤回那一行的说明）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Undone {
    pub turns: Vec<u64>,
    pub compactions: u64,
    pub clears: u64,
    pub jobs: u64,
}

/// 撤到第 `target` 轮（`None` 是最后一轮）要撤的那几轮，从早到晚：从日志末尾往前一轮轮认还没撤的（同终端重开会话以后一次次
/// `/undo`），认到它为止。什么都不写。
///
/// # Errors
///
/// 一轮都认不出（新会话、全撤了、最后一轮是后台回报叫醒的）是 [`Refused::Nothing`]；认到头、认过了头都没有 `target` 的是
/// [`Refused::UnknownTurn`]。
pub fn plan(log: &Log, target: Option<u64>) -> Result<Vec<Turn>, Refused> {
    let mut at = log.len();
    let mut turns = Vec::new();
    loop {
        let Some((id, from, to)) = crate::core::earlier_in(log, at) else {
            return Err(match turns.is_empty() {
                true => Refused::Nothing,
                false => Refused::UnknownTurn,
            });
        };
        turns.push(Turn { id, from, to });
        match target {
            None => break,
            Some(t) if t == id => break,
            Some(t) if t > id => return Err(Refused::UnknownTurn),
            Some(_) => at = from,
        }
    }
    turns.reverse();
    Ok(turns)
}

/// 撤掉 `turns`（[`plan`] 交的那几轮）：数一起撤掉的压缩、清空，停掉这几轮派出去的后台命令（落盘以前，同终端），日志里每一轮记
/// 一条 `revert`（从晚到早，同连按几次 `/undo`；写在一起，写不进的一条都不留），拼请求、重放跳过这几段，再停掉派出去的子代理
/// （落了盘以后，同终端）。
///
/// # Errors
///
/// 写不进日志（这时一轮都没撤；停掉的后台命令不回来，同终端）。
pub fn revert(session: &Session, turns: &[Turn]) -> std::io::Result<Undone> {
    let log = session.log();
    let mut undone = Undone {
        turns: turns.iter().map(|t| t.id).collect(),
        ..Undone::default()
    };
    for t in turns {
        let (compactions, clears) = log.compactions_in(t.from, t.to);
        undone.compactions += compactions;
        undone.clears += clears;
        if let Some(j) = session.jobs() {
            undone.jobs += (j.undo(t.from, t.to) + j.agents_in(t.from, t.to)) as u64;
        }
    }
    let lines: Vec<Vec<u8>> = (turns.iter().rev())
        .map(|t| record::revert_by(t.id, &[(t.from, t.to)], None))
        .collect();
    log.append_all(&lines)?;
    // 照记的先后跳过（重开会话时 `store::open` 照标记认出来的也是这个次序）。
    for t in turns.iter().rev() {
        log.skip(t.from, t.to);
        if let Some(j) = session.jobs() {
            j.undo_agents(t.from, t.to);
        }
    }
    Ok(undone)
}

/// 开 `turn` 这一轮的那几句你说的话（从头一行起连着的 `user` 记录，同终端重做取的那几句）：清空、压缩单开的那一轮是空的。
/// 连着的那几条里写进会话的回报（后台任务的 `job`、别的会话、子代理来的 `from`）不是你说的话，跳过（重开会话补的「上次退出时
/// 已停止」算进下一句开的那一轮，见 [`opened_at`]；编辑框里不该出现它的原文）。
pub fn opening(log: &Log, turn: &Turn) -> Vec<Record> {
    let mut buf = Vec::new();
    let mut said = Vec::new();
    for i in turn.from..turn.to {
        let Some(rec) = log
            .read(i, &mut buf)
            .ok()
            .and_then(|()| Record::parse(&buf, false).ok())
        else {
            break;
        };
        if rec.kind != Kind::User {
            break;
        }
        // 到点交进来的（循环、定时触发）同回报不放回去；人敲 `/loop` 开的那一次放回人敲的那一行（同终端）。
        let woke = rec.woke.is_some() && rec.typed.is_none();
        if rec.job.is_none() && rec.from.is_none() && !woke {
            let mut rec = rec;
            if let Some(typed) = rec.typed.take() {
                rec.text = typed;
            }
            said.push(rec);
        }
    }
    said
}

/// 日志第 `before` 行起头一句你说的话开的那一轮的轮号（`session/prompt` 的回答、叫醒的一轮的 `started` 带它）：这一句没写进
/// 日志的是 `None`。认法同撤回、重放（`core::earlier_in`、[`Opener`]）：从这一句往前到上一轮的收尾为止，最早的那一句你说的话
/// 开了这一轮。所以上一轮收尾以后、这一句以前落的不叫醒的回报（重开会话补的「上次退出时已停止」、全部停下时停的）算进这一轮，
/// 轮号是那条回报的（2026-12-04 帮手七十：原来交的是这一句自己的，撤回认不得，回 `unknown_turn`）。
pub fn opened_at(log: &Log, before: usize) -> Option<u64> {
    let mut buf = Vec::new();
    let mut at = (before..log.len()).find(|&i| {
        log.read(i, &mut buf).is_ok()
            && Record::parse(&buf, true).is_ok_and(|rec| rec.kind == Kind::User)
    })?;
    let mut first = at;
    while at > 0 {
        at -= 1;
        let Some(rec) = log
            .read(at, &mut buf)
            .ok()
            .and_then(|()| Record::parse(&buf, true).ok())
        else {
            break;
        };
        match rec.kind {
            Kind::End => break,
            Kind::User => first = at,
            _ => {}
        }
    }
    Some(first as u64 + 1)
}

/// 叫醒的一轮的轮号（`_litemiyu/session/woke` 的 `started` 带它）：叫醒它的最早那一条回报在日志第 `first` 行（从 0 数）。认法同
/// [`opened_at`]：往前到上一轮的收尾为止，最早的那一条（不叫醒的回报、你说的话）开了这一轮。只是往前先碰到回答、工具的结果的，
/// 这一条回报落在上一轮进行中、那一轮后来的请求都没带上它：上一轮还没收尾，这一条自己开了叫醒的一轮（同重放认的，
/// `replayed.rs`；2026-12-05 帮手八十六：原来接着往前认到上一轮开头那一句，叫醒的一轮和上一轮同一个轮号）。
#[must_use]
pub fn woke_opened_at(log: &Log, first: usize) -> u64 {
    let mut buf = Vec::new();
    let mut opened = first;
    let mut at = first;
    while at > 0 {
        at -= 1;
        let Some(rec) = log
            .read(at, &mut buf)
            .ok()
            .and_then(|()| Record::parse(&buf, true).ok())
        else {
            break;
        };
        match rec.kind {
            Kind::End | Kind::Assistant | Kind::Tool => break,
            Kind::User => opened = at,
            _ => {}
        }
    }
    opened as u64 + 1
}

/// 第 `turn` 轮撤过、没恢复（日志里有它的 `revert`，后来没有它的 `unrevert`）：撤回回 `unknown_turn` 时照它说「已经撤回了」还是
/// 「撤不到」（2026-12-04 帮手七十）。
pub fn was_undone(log: &Log, turn: u64) -> bool {
    let mut buf = Vec::new();
    let mut held = 0u32;
    for i in 0..log.len() {
        let Some(rec) = log
            .read(i, &mut buf)
            .ok()
            .and_then(|()| Record::parse(&buf, true).ok())
        else {
            continue;
        };
        let names = rec.turn.iter().chain(&rec.turns).any(|&t| t == turn);
        match rec.kind {
            Kind::Revert if names => held += 1,
            Kind::Unrevert if names => held = held.saturating_sub(1),
            _ => {}
        }
    }
    held > 0
}

/// 重放时认轮号（2026-12-10 帮手一百三十八：原来的 `track` 加 `Marks::opened` 换成主线 PG-1 的 `lm2_core::record::turns`，同分段
/// 重放的每轮起点小表，只留一种数法）：一行一行交没跳过的行，交回这一行在哪一轮里。一轮的收尾那一行、收尾以后到下一轮开始以前
/// 的行（撤回、换模型这类记录）不在一轮里。
#[derive(Debug, Default)]
pub struct Opener {
    turns: lm2_core::record::turns::Turns,
    now: Option<u64>,
}

impl Opener {
    /// 读到（没跳过的）第 `line` 行（从 0 数）`rec`：交回这一行所在那一轮的轮号。叫醒的一轮照开它的那条回报认（在这一行前面）。
    pub fn read(&mut self, line: usize, rec: &Record) -> Option<u64> {
        if let Some(start) = self.turns.read(line, rec) {
            self.now = Some(start as u64 + 1);
        }
        if rec.kind == Kind::End {
            self.now = None;
        }
        self.now
    }
}

/// 还有没有能恢复的撤回（同 [`restore`] 认的；循环到点时照它搁着，`looping.rs`）。
#[must_use]
pub fn restorable(session: &Session) -> bool {
    !crate::core::trailing(session).is_empty()
}

/// 恢复最近一次撤回（同终端 `/restore`，2026-12-04 帮手四十四）：能恢复的照终端重开会话以后认的那一份（`core::trailing`：日志
/// 末尾连着的几条 `revert`，减去恢复过的；中间隔着新的一轮、压缩、清空的就没有了），取最近的一次，记一条 `unrevert`、那几段不再
/// 跳过。交回恢复的那一轮的轮号、还能不能再恢复；没有能恢复的是 `None`。文件、停掉的任务不动（同终端）。
///
/// # Errors
///
/// 写不进日志（这时什么都没恢复）。
pub fn restore(session: &Session) -> std::io::Result<Option<(u64, bool)>> {
    let mut undone = crate::core::trailing(session);
    let Some((id, skips)) = undone.pop() else {
        return Ok(None);
    };
    let log = session.log();
    log.append(&record::unrevert(id, &skips))?;
    for &(from, to) in &skips {
        log.unskip(from, to);
    }
    Ok(Some((id, !undone.is_empty())))
}

/// 撤不了、参数不对时给人看的话（约定的固定代号 `reason`，`field` 是哪个字段）：语言照 `language`（不是中文的照英文）。
pub fn said(language: &str, reason: &str, field: &str) -> String {
    super::wire::said(language, reason, field)
}
