//! 分段载入：长的会话，打开时只重放最近几轮，更早的由客户端一段一段来取；另有一份你说过的每一句，跳转用。方法、字段、错误照旧版的
//! （它的 docs/zh/guide/acp.md「给客户端开发者」）。属于 head 层。
//!
//! 轮号是开这一轮的那一行的行号加一。游标写成 `<代>.t<轮号>`，最后一轮以后是 `<代>.e<轮号>`；代是最后一次撤回、压缩、清空在第几行，会话只是变长的
//! 不变（[`Log::changed`]）。都照日志现算，不另留一张表。

use super::replay::{cell, row, words};
use super::{Chat, Server, kn, kv, rpc, tx, wire};
use super::phone;
use crate::base::fmt::{self, Arg::{N, S}};
use crate::base::json::Raw;
use crate::base::split::{apart, lean};
use crate::core::log::{self, Log};

/// 一次至多几轮，多要的照这么多给；没有写 `maxBytes` 的，一段至多大约多少字节。
const TURNS: u64 = 1000;
const BYTES: u64 = 4 << 20;
/// 列你说过的话，每一句留前几个字。
const PREVIEW: usize = 60;

/// 要几轮，大约多少字节：到了就在一轮的边界停，至少给一轮。
#[derive(Clone, Copy, PartialEq)]
pub struct Want(usize, u64);

/// 哪一格写得不对；空的是游标不能用了。
type Bad = &'static str;

#[lean]
fn want(v: Raw) -> Result<Want, Bad> {
    let some = #[cold] |v: Raw| v.as_u64().filter(#[cold] |&n| n >= 1);
    let turns = v.child("turns").and_then(some).ok_or("turns")?;
    let bytes = match v.child(apart!("cold", "maxBytes")) {
        Some(b) if b.0 != "null" => some(b).ok_or(apart!("cold", "maxBytes"))?,
        _ => BYTES,
    };
    Ok(Want(turns.min(TURNS) as usize, bytes))
}

/// `session/load` 的 `_meta.litemiyu.replay`；没有的是 `None`，整份重放。
#[lean]
pub fn wanted(p: Raw) -> Result<Option<Want>, Bad> {
    match p.child("_meta").and_then(#[cold] |m| m.child("litemiyu")?.child("replay")).filter(#[cold] |v| v.0 != "null") {
        Some(v) if v.is_object() => want(v).map(Some),
        Some(_) => Err("replay"),
        None => Ok(None),
    }
}

/// 会话的几轮：各从第几行起，和现在的代。
struct Turns<'a>(&'a Log, Vec<usize>, usize);

impl Turns<'_> {
    #[cold]
    fn of(log: &Log) -> Turns<'_> {
        Turns(log, log.turns(), log.changed())
    }

    /// 第 `k` 轮从哪一行到哪一行；头一轮从日志的开头（见 [`Log::top`]）算起。
    #[cold]
    fn rows(&self, k: usize) -> (usize, usize) {
        (if k == 0 { self.0.top() } else { self.1[k] }, self.1.get(k + 1).copied().unwrap_or(self.0.len()))
    }

    /// 指着第 `k` 轮的游标；过了最后一轮的指着它以后，一轮都没有的是 `e0`。
    #[lean]
    fn cursor(&self, k: usize) -> String {
        let (kind, row) = self.1.get(k).map_or_else(#[cold] || ("e", self.1.last().map_or(0, #[cold] |&r| r + 1)), #[cold] |&r| ("t", r + 1));
        fmt::fill(apart!("cold", "%.%%"), &[N(self.2 as u64), S(kind), N(row as u64)])
    }

    /// 游标指着第几轮。
    #[lean]
    fn find(&self, cursor: &str) -> Option<usize> {
        let (era, at) = cursor.split_once('.')?;
        let (past, row) = at.strip_prefix('t').map(#[cold] |n| (0, n)).or_else(#[cold] || Some((1, at.strip_prefix('e')?)))?;
        let row = fmt::parse_u64(row).filter(#[cold] |_| fmt::parse_u64(era) == Some(self.2 as u64))? as usize;
        if (past, row) == (1, 0) {
            return Some(0);
        }
        self.1.binary_search(&row.wrapping_sub(1)).ok().map(#[cold] |k| k + past)
    }

    /// 从第 `at` 轮往前（`back`，不含它）、往后取，交回从第几轮到第几轮。
    #[lean]
    fn pick(&self, at: usize, back: bool, Want(turns, most): Want) -> (usize, usize) {
        let (mut from, mut to, mut bytes) = (at, at, 0);
        while to - from < turns && if back { from > 0 } else { to < self.1.len() } {
            let (a, b) = self.rows(if back { from - 1 } else { to });
            bytes += (a..b).map(#[cold] |i| self.0.line_len(i) as u64 + 1).sum::<u64>();
            if to > from && bytes > most {
                break;
            }
            (from, to) = if back { (from - 1, to) } else { (from, to + 1) };
        }
        (from, to)
    }
}

/// `out` 从第 `from` 个字节起的几行里，会话 `id` 的更新都写上轮号。`bare` 是只留 `update` 那一格，用逗号隔开，写进数组里。
#[lean]
pub fn tag(out: &mut Vec<u8>, from: usize, id: &str, turn: usize, bare: bool) {
    let (mut head, lines) = (Vec::new(), out.split_off(from));
    wire::open(id, &mut head);
    for line in lines.split_inclusive(#[cold] |&b| b == b'\n') {
        match line.strip_suffix(wire::SHUT.as_bytes()).filter(#[cold] |_| line.starts_with(&head)) {
            Some(most) => {
                if bare && out.last() != Some(&b'[') {
                    out.extend_from_slice(b",");
                }
                if phone::on() {
                    out.extend_from_slice(if bare { b"" } else { &head });
                    phone::label(&most[head.len()..], turn, out);
                    out.extend_from_slice(if bare { b"}" } else { wire::SHUT.as_bytes() });
                    continue;
                }
                out.extend_from_slice(if bare { &most[head.len()..] } else { most });
                let shut = if bare { "" } else { "}}\n" };
                out.extend_from_slice(fmt::fill(",\"_meta\":{\"litemiyu\":{\"turn\":%}}}%", &[N(turn as u64), S(shut)]).as_bytes());
            }
            None => out.extend_from_slice(line),
        }
    }
}

/// 一句话的前 [`PREVIEW`] 个字，连着的空白合成一个空格。
#[lean]
fn preview(said: &str) -> String {
    let (mut out, mut n) = (String::new(), 0);
    for c in said.trim().chars() {
        let c = if c.is_whitespace() { ' ' } else { c };
        if n < PREVIEW && (c != ' ' || !out.ends_with(' ')) {
            out.push(c);
            n += 1;
        }
    }
    out.trim_end().into()
}

/// 会话现在的一轮，轮号；分段打开的，现场的更新要写。
#[cold]
pub fn turn(log: &Log) -> usize {
    log.turns().last().map_or(0, #[cold] |r| r + 1)
}

/// 报会话 `c` 第 `rows.0` 轮起、第 `rows.1` 轮以前的几轮，每一条写着轮号；`bare` 同 [`tag`]。
#[lean]
fn render(c: &Chat, turns: &Turns, rows: (usize, usize), out: &mut Vec<u8>, bare: bool) {
    let mut calls = Vec::new();
    for t in rows.0..rows.1 {
        let ((a, b), from) = (turns.rows(t), out.len());
        (a..b).for_each(#[cold] |i| row(turns.0, i, (&c.id, &c.cwd), &mut calls, out));
        tag(out, from, &c.id, turns.1[t] + 1, bare);
    }
}

impl Server {
    /// 打开时只重放最近的一段；交回回答里的 `history` 那一格。
    #[lean]
    pub fn latest(&mut self, k: usize, want: Want) -> String {
        let c = &self.desk.chats[k];
        let turns = Turns::of(self.core.log(c.sid));
        let at = turns.pick(turns.1.len(), true, want);
        let rows = at;
        let rows = phone::past::render(&self.core, c, at, (&mut self.desk.out, self.desk.folds, &mut self.desk.count), false).unwrap_or(rows);
        render(c, &turns, rows, &mut self.desk.out, false);
        fmt::fill(",\"_meta\":{\"litemiyu\":{\"history\":{\"before\":\"%\",\"more\":%}}}", &[S(&turns.cursor(at.0)), S(yes(at.0 > 0))])
    }

    /// 取一段（`_litemiyu/session/history`）：都写在回答里，不和正在进行的一轮混在一起。
    #[lean]
    pub fn history(&mut self, id: &str, p: Raw) {
        let Some(k) = self.find(p) else { return self.missing(id, p) };
        let turns = Turns::of(self.core.log(self.desk.chats[k].sid));
        let [before, from] = ["before", apart!("cold", "from")].map(#[cold] |key| p.child(key).filter(#[cold] |v| v.0 != "null"));
        let mut cursor = String::new();
        let found = want(p).and_then(#[cold] |want| {
            // 两个里给一个。
            let one = if before.is_some() { before.filter(#[cold] |_| from.is_none()) } else { from };
            one.filter(#[cold] |c| c.unescape_into(&mut cursor)).ok_or("before")?;
            Ok(turns.pick(turns.find(&cursor).ok_or("")?, before.is_some(), want))
        });
        let (a, b) = match found {
            Ok(at) => at,
            Err(field) => return self.refuse(id, field),
        };
        let out = &mut self.desk.out;
        rpc::reply(id, out);
        out.extend_from_slice(b"{\"updates\":[");
        let rows = (a, b);
        let rows = phone::past::render(&self.core, &self.desk.chats[k], rows, (out, self.desk.folds, &mut self.desk.count), true).unwrap_or(rows);
        render(&self.desk.chats[k], &turns, rows, out, true);
        let ends = [S(&turns.cursor(a)), S(&turns.cursor(b)), S(yes(a > 0)), S(yes(b < turns.1.len()))];
        out.extend_from_slice(fmt::fill("],\"before\":\"%\",\"after\":\"%\",\"more\":%,\"moreAfter\":%}}\n", &ends).as_bytes());
    }

    /// 参数不对、游标不能用了。
    #[lean]
    pub fn refuse(&mut self, id: &str, field: Bad) {
        let (why, data) = if field.is_empty() {
            (tx::STALE_CURSOR, apart!("cold", "{\"reason\":\"stale_cursor\"}").into())
        } else {
            (tx::BAD_PAGING, fmt::fill("{\"reason\":\"bad_value\",\"field\":\"%\"}", &[S(field)]))
        };
        rpc::fault(id, rpc::PARAMS, why.get(), &data, &mut self.desk.out);
    }

    /// 你说过的每一句（`_litemiyu/session/spoken`）。
    #[lean]
    pub fn spoken(&mut self, id: &str, p: Raw) {
        let Some(k) = self.find(p) else { return self.missing(id, p) };
        let turns = Turns::of(self.core.log(self.desk.chats[k].sid));
        let (log, out) = (turns.0, &mut self.desk.out);
        rpc::reply(id, out);
        out.extend_from_slice(b"{\"items\":[");
        for i in (log.top()..log.len()).filter(#[cold] |&i| said(log.entries()[i].kind, log.entries()[i].flags)) {
            // 头一轮从日志的开头算起。
            let t = turns.1.partition_point(#[cold] |&r| r <= i).saturating_sub(1);
            let Some(&row) = turns.1.get(t) else { continue };
            let mut n = 0;
            Raw(&log.images(i)).each(&mut #[cold] |_| n += 1);
            rpc::item(out);
            kv(out, "cursor", &turns.cursor(t));
            kn(out, apart!("cold", "turn"), row as u64 + 1);
            kv(out, "text", &preview(&words(log, i, log::said_in(log.entries()[i].flags))));
            kn(out, "attachments", n);
            // 旧的会话里可能没有时刻。
            let at = cell(log, i, "at");
            if !at.is_empty() {
                out.extend_from_slice(b",\"at\":");
                out.extend_from_slice(&at);
            }
            out.extend_from_slice(b"}");
        }
        out.extend_from_slice(apart!("cold", "]}}\n").as_bytes());
    }
}

/// 日志里的这一行是人说的，没有撤掉。
#[cold]
pub fn said(kind: u8, flags: u8) -> bool {
    kind == log::USER && flags & (log::CUT | log::WOKE | log::PEER) == 0
}

#[cold]
fn yes(is: bool) -> &'static str {
    if is { apart!("cold", "true") } else { "false" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_keeps_sixty_characters_and_joins_the_blanks() {
        let long = "中".repeat(59) + "🙂😀结尾";
        assert_eq!(preview(&long), "中".repeat(59) + "🙂");
        assert_eq!(preview("  第一行\n\n第二行\t🙂 "), "第一行 第二行 🙂");
        assert_eq!(preview(&("a ".repeat(29) + "ab c")), "a ".repeat(29) + "ab");
        assert_eq!([preview(""), preview(" \n")], [""; 2]);
    }
}
