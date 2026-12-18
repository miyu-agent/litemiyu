//! 分段重放（PG-1，2026-12-09 项目主人定）：`session/load` 带 `params._meta.litemiyu.replay = {"turns": N}` 的只重放最近 N 轮，
//! 更早的（或者从某一轮往后的）照 `_litemiyu/session/history` 一段段取，`_litemiyu/session/spoken` 列你说过的每一句（跳转用）。
//! 没带这一格的照旧整份重放（`replay.rs`），一个字节都不变。
//!
//! 为此打开时顺手建一张每轮起点的小表（[`Pages`] 拿着的 `lm2_core::record::turns::Table`，PG-2a 挪进核心）：日志里每一轮从第几行
//! 开始，一轮 4 字节（3000 轮约 12 kB），只在内存里，会话关掉、歇下就放；之后新写的行要用时接着读（[`Pages::caught_up`]）。认一轮
//! 照 `lm2_core::record::turns`（同撤回认的轮号：开这一轮的那一行的序号）。第 k 轮的范围是它的头一行到下一轮的头一行以前，第一轮从日志的第一行起；一轮里的东西不会被切开。
//!
//! 游标是给客户端的不透明的字：编进会话的「代」（日志里撤回、恢复、退回、压缩、清空的记录一共几条，凡是会让「哪一轮从哪一行
//! 开始」变的事都会多一条）和轮号。代对不上、轮号不在表里的游标回 `-32602`、`data.reason = "stale_cursor"`。会话只是往后长了的，
//! 旧游标照样能用。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use lm2_core::record::Record;
use lm2_core::record::turns::Table;
use lm2_core::store::Log;
use lm2_ui::json::Value;

#[cfg(target_os = "android")]
pub(super) mod resumed;
mod serve;

pub(super) use serve::paged;

#[cfg(not(target_os = "android"))]
use super::replay::{Lines, range};
use super::rpc::{obj, put};
#[cfg(not(target_os = "android"))]
use crate::cli::ask::steps::Human;

/// 方法名：取一段、列你说的话。
pub const HISTORY: &str = "_litemiyu/session/history";
pub const SPOKEN: &str = "_litemiyu/session/spoken";

/// 一次最多几轮（多要的照这么多给，`more` 照实）。
pub const MAX_TURNS: u64 = 1000;

/// 一段报文合起来大约多少字节（没给 `maxBytes` 的照它）：到了就在轮的边界停，至少给一轮。
pub const BYTES: u64 = 4 * 1024 * 1024;

/// 列你说的话时每一句留前几个字。
const PREVIEW: usize = 60;

/// 要几轮、大约多少字节。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Want {
    pub turns: usize,
    pub bytes: u64,
}

/// 参数不对、游标失效。
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// 参数不对（哪一格）。
    Bad(&'static str),
    Stale,
}

/// `{"turns": N, "maxBytes": M}`：`turns` 是不小于 1 的整数（大过 [`MAX_TURNS`] 的照它），`maxBytes` 可以不给（照 [`BYTES`]），
/// 给的是不小于 1 的整数。
pub fn want(value: &Value) -> Result<Want, Refused> {
    let turns = value["turns"].as_u64().filter(|&n| n >= 1);
    let turns = turns.ok_or(Refused::Bad("turns"))?.min(MAX_TURNS) as usize;
    let bytes = match &value["maxBytes"] {
        Value::Null => BYTES,
        given => given
            .as_u64()
            .filter(|&n| n >= 1)
            .ok_or(Refused::Bad("maxBytes"))?,
    };
    Ok(Want { turns, bytes })
}

/// `session/load` 要的：`params._meta.litemiyu.replay` 没有的是 `None`（整份重放）。
pub fn wanted(params: &Value) -> Result<Option<Want>, Refused> {
    match &params["_meta"]["litemiyu"]["replay"] {
        Value::Null => Ok(None),
        given if given.is_object() => want(given).map(Some),
        _ => Err(Refused::Bad("replay")),
    }
}

/// 一个会话的每轮起点的小表，和读它的日志（同会话拿着的那一份）。主线程（取一段、列你说的话）、会话线程（载入、正在流式的这一轮
/// 带轮号）都用。
pub struct Pages {
    log: Arc<Log>,
    /// 这个会话是带 `replay` 打开的：现场的 `session/update` 也带轮号（[`Pages::tag_live`]）。
    live: AtomicBool,
    table: Mutex<Table>,
}

/// 选好的一段：每一轮的轮号、从哪一行到哪一行（半开），和前后还有没有。
struct Picked {
    rows: Vec<(u64, usize, usize)>,
    before: String,
    after: String,
    more: bool,
    more_after: bool,
}

impl Pages {
    /// 照日志 `log` 从头读一遍建表。
    pub fn build(log: &Arc<Log>, live: bool) -> Arc<Pages> {
        let pages = Pages {
            log: Arc::clone(log),
            live: AtomicBool::new(live),
            table: Mutex::new(Table::build(log)),
        };
        Arc::new(pages)
    }

    /// 带不带 `replay` 打开的（再载入一次时照新的改）。
    pub fn set_live(&self, live: bool) {
        self.live.store(live, Ordering::SeqCst);
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 接着读到日志现在的末尾。读到撤回、恢复、退回的（哪几行跳过变了）从头重建。
    fn caught_up(&self) -> MutexGuard<'_, Table> {
        let mut table = self.lock();
        table.catch_up(&self.log);
        table
    }

    /// 正在流式的这一轮：分段打开的会话的现场更新带上这一轮的轮号（表里最后一行；已经带了的不动）。
    pub fn tag_live(&self, update: &mut Value) {
        if !self.live.load(Ordering::SeqCst) || !update["_meta"]["litemiyu"]["turn"].is_null() {
            return;
        }
        let last = self.caught_up().starts().last().copied();
        if let Some(start) = last {
            tagged(update, u64::from(start) + 1);
        }
    }

    /// 载入时重放最近的一段（`want` 要的）：每一条交给 `out`，交回回答里 `_meta.litemiyu.history` 那一格。
    #[cfg(not(target_os = "android"))]
    pub fn latest(
        &self,
        want: Want,
        (cwd, human): (&std::path::Path, &Human),
        out: &mut dyn FnMut(Value),
    ) -> Value {
        let picked = {
            let table = self.caught_up();
            let end = table.starts().len();
            self.backward(&table, end, want)
        };
        self.render(&picked, (cwd, human), out);
        obj([
            ("before", picked.before.into()),
            ("more", picked.more.into()),
        ])
    }

    /// `_litemiyu/session/history`：`before` 取游标之前的，`from` 从游标那一轮起往后取。交回回答的 `result`。
    #[cfg(not(target_os = "android"))]
    pub fn history(
        &self,
        params: &Value,
        (cwd, human): (&std::path::Path, &Human),
    ) -> Result<Value, Refused> {
        let want = want(params)?;
        let (before, from) = (&params["before"], &params["from"]);
        let picked = {
            let table = self.caught_up();
            match (before.as_str(), from.as_str()) {
                (Some(cursor), None) if from.is_null() => {
                    let at = self.position(&table, cursor)?;
                    self.backward(&table, at, want)
                }
                (None, Some(cursor)) if before.is_null() => {
                    let at = self.position(&table, cursor)?;
                    self.forward(&table, at, want)
                }
                _ => return Err(Refused::Bad("before")),
            }
        };
        let mut updates = Vec::new();
        self.render(&picked, (cwd, human), &mut |u| updates.push(u));
        Ok(obj([
            ("updates", Value::Array(updates)),
            ("before", picked.before.into()),
            ("after", picked.after.into()),
            ("more", picked.more.into()),
            ("moreAfter", picked.more_after.into()),
        ]))
    }

    /// `_litemiyu/session/spoken`：你说过的每一句（照先后，撤掉了的不列；回报、别的会话发来的、到点交进来的不算），每一句的
    /// 游标、轮号、前几个字、附了几样、时刻。只读你说的话那几行（不读成块）。
    pub fn spoken(&self) -> Value {
        let (starts, generation, end) = {
            let table = self.caught_up();
            (table.starts().to_vec(), table.generation(), table.seen())
        };
        let log = &self.log;
        let mut items = Vec::new();
        let mut buf = Vec::new();
        for i in 0..end {
            if log.skipped(i)
                || log.read(i, &mut buf).is_err()
                || !buf.starts_with(br#"{"k":"user""#)
            {
                continue;
            }
            let Ok(rec) = Record::parse(&buf, true) else {
                continue;
            };
            let woke = rec.woke.is_some() && rec.typed.is_none();
            if rec.job.is_some() || rec.peer.is_some() || rec.from.is_some() || woke {
                continue;
            }
            // 这一句在哪一轮：头一行不晚于它的最后一轮（第一轮从日志的第一行起）。
            let row = starts
                .partition_point(|&s| s as usize <= i)
                .saturating_sub(1);
            let Some(&start) = starts.get(row) else {
                continue;
            };
            let said = match (&rec.shell, &rec.typed) {
                (Some(shell), _) => shell.command.as_str(),
                (None, Some(typed)) => typed.as_str(),
                (None, None) => rec.text.as_str(),
            };
            let turn = u64::from(start) + 1;
            let mut item = obj([
                ("cursor", cursor(generation, false, turn).into()),
                ("turn", turn.into()),
                ("text", preview(said).into()),
                ("attachments", (rec.images.len() as u64).into()),
            ]);
            put(&mut item, "at", rec.at.map_or(Value::Null, Value::from));
            items.push(item);
            if buf.capacity() > 256 * 1024 {
                buf = Vec::new();
            }
        }
        obj([("items", Value::Array(items))])
    }

    /// 游标说的是表里的第几个位置（那一轮；`e` 的是那一轮之后）。代对不上、轮号不在表里的失效。
    fn position(&self, table: &Table, cursor: &str) -> Result<usize, Refused> {
        let (generation, rest) = cursor.split_once('.').ok_or(Refused::Stale)?;
        let generation: u64 = generation.parse().map_err(|_| Refused::Stale)?;
        let (end, id) = match rest.split_at_checked(1) {
            Some(("t", id)) => (false, id),
            Some(("e", id)) => (true, id),
            _ => return Err(Refused::Stale),
        };
        let id: u64 = id.parse().map_err(|_| Refused::Stale)?;
        if generation != table.generation() {
            return Err(Refused::Stale);
        }
        if end && id == 0 {
            return Ok(0);
        }
        let at = table.find(id).ok_or(Refused::Stale)?;
        Ok(at + usize::from(end))
    }

    /// 表里第 `at` 个位置的游标：那一轮的；过了最后一轮的是「最后一轮之后」（一轮都没有的是 `e0`）。
    fn cursor_at(table: &Table, at: usize) -> String {
        match table.starts().get(at) {
            Some(&start) => cursor(table.generation(), false, u64::from(start) + 1),
            None => {
                let last = table.starts().last().map_or(0, |&s| u64::from(s) + 1);
                cursor(table.generation(), true, last)
            }
        }
    }

    /// 第 `at` 个位置以前（不含）往前取：至多 `want.turns` 轮，合起来过了 `want.bytes` 就停（至少一轮）。
    fn backward(&self, table: &Table, at: usize, want: Want) -> Picked {
        let mut first = at;
        let mut bytes = 0u64;
        while first > 0 && at - first < want.turns {
            let (from, to) = table.bounds(first - 1);
            let size = self.log.bytes(from, to);
            if first < at && bytes + size > want.bytes {
                break;
            }
            bytes += size;
            first -= 1;
        }
        self.picked(table, (first, at))
    }

    /// 从第 `at` 个位置（含）往后取，同 [`Pages::backward`] 停。
    fn forward(&self, table: &Table, at: usize, want: Want) -> Picked {
        let mut last = at;
        let mut bytes = 0u64;
        while last < table.starts().len() && last - at < want.turns {
            let (from, to) = table.bounds(last);
            let size = self.log.bytes(from, to);
            if last > at && bytes + size > want.bytes {
                break;
            }
            bytes += size;
            last += 1;
        }
        self.picked(table, (at, last))
    }

    fn picked(&self, table: &Table, (first, last): (usize, usize)) -> Picked {
        let rows = (first..last)
            .map(|k| {
                let (from, to) = table.bounds(k);
                (u64::from(table.starts()[k]) + 1, from, to)
            })
            .collect();
        Picked {
            rows,
            before: Pages::cursor_at(table, first),
            after: Pages::cursor_at(table, last),
            more: first > 0,
            more_after: last < table.starts().len(),
        }
    }

    /// 照选好的一段报：一轮一轮读那几行（同整份重放的读法），每一条带上它那一轮的轮号。不拿着表的锁。Android 上照 Android 的
    /// 读法报（`resumed.rs`）。
    #[cfg(not(target_os = "android"))]
    fn render(
        &self,
        picked: &Picked,
        (cwd, human): (&std::path::Path, &Human),
        out: &mut dyn FnMut(Value),
    ) {
        let mut lines = Lines::new(cwd, human);
        for &(turn, from, to) in &picked.rows {
            range(&self.log, (from, to), &mut lines, &mut |mut update| {
                tagged(&mut update, turn);
                out(update);
            });
        }
    }
}

/// 游标：代、是不是「那一轮之后」、轮号。
fn cursor(generation: u64, end: bool, turn: u64) -> String {
    format!("{generation}.{}{turn}", if end { 'e' } else { 't' })
}

/// 更新里加上 `_meta.litemiyu.turn`（已经有 `_meta`、`_meta.litemiyu` 的接在里面）。
pub fn tagged(update: &mut Value, turn: u64) {
    if !update["_meta"].is_object() {
        put(update, "_meta", obj([]));
    }
    let meta = &mut update["_meta"];
    if !meta["litemiyu"].is_object() {
        put(meta, "litemiyu", obj([]));
    }
    put(&mut meta["litemiyu"], "turn", turn.into());
}

/// 一句话的前 [`PREVIEW`] 个字：连着的空白（换行）并成一个空格，照字切，不切坏字。
fn preview(said: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    for word in said.split_whitespace() {
        if count >= PREVIEW {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
            count += 1;
        }
        for c in word.chars() {
            if count >= PREVIEW {
                break;
            }
            out.push(c);
            count += 1;
        }
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::{Refused, preview, want};
    use lm2_ui::json::from_str;

    #[test]
    fn a_preview_keeps_sixty_characters_and_never_splits_one() {
        let long = "中".repeat(59) + "🙂😀结尾";
        let cut = preview(&long);
        assert_eq!(cut.chars().count(), 60);
        assert!(cut.ends_with('🙂'), "{cut}");
        assert_eq!(preview("  第一行\n\n第二行\t🙂 "), "第一行 第二行 🙂");
        assert_eq!(preview(""), "");
    }

    #[test]
    fn turns_must_be_positive_and_are_capped() {
        let parsed = |s: &str| want(&from_str(s).expect("是 JSON"));
        assert_eq!(parsed(r#"{"turns":0}"#), Err(Refused::Bad("turns")));
        assert_eq!(parsed(r#"{"turns":"3"}"#), Err(Refused::Bad("turns")));
        assert_eq!(parsed(r#"{}"#), Err(Refused::Bad("turns")));
        assert_eq!(
            parsed(r#"{"turns":2,"maxBytes":0}"#),
            Err(Refused::Bad("maxBytes"))
        );
        let w = parsed(r#"{"turns":99999}"#).expect("对");
        assert_eq!((w.turns, w.bytes), (1000, super::BYTES));
    }
}
