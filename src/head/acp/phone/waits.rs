//! 会话正忙的时候人说的话：同终端里的 `Enter`、`Ctrl+Enter` 和点一下收回，等着的到了哪里报一声。属于 head 层。

use super::*;
use session::{bad, given, refuse};
use words::phone::say;

/// 还没有写进对话的几句的编号，照先后；编到了第几号。核心里排着的最后几句就是它们。
#[derive(Default)]
pub struct Waits {
    pub all: Vec<u32>,
    last: u32,
    /// `all` 的头一句说的时候日志有几行：它们写下的那一行不会更早。
    from: usize,
    /// 报过写进了对话的，各在第几行：硬盘写不进去的，后来还会退回来。留到再有一轮结束。
    pub gave: Vec<(u32, usize)>,
}

/// 编号写成 `m1`。
#[cold]
fn named(n: u32) -> String {
    fmt::fill("\"m%\"", &[N(n as u64)])
}

/// 几句到了哪里：写进了第 `turn` 轮，0 是没有送出去、还给人。
#[lean]
fn told(session: &str, which: &[u32], turn: usize, out: &mut Vec<u8>) {
    note("_litemiyu/session/said", session, out);
    out.extend_from_slice(b",\"messages\":[");
    for (i, &n) in which.iter().enumerate() {
        out.extend_from_slice(if i > 0 { b"," } else { b"" });
        out.extend_from_slice(named(n).as_bytes());
    }
    out.push(b']');
    kv(out, "state", if turn > 0 { "delivered" } else { "returned" });
    if turn > 0 {
        kn(out, apart!("cold", "turn"), turn as u64);
    }
    out.extend_from_slice(b"}}\n");
}

/// 日志第 `from` 行起，头一句人说的话在第几行；开循环的那一句不算。核心还给人的几句（`back`）里有它的，没有写成。
#[lean]
pub fn person(log: &Log, from: usize, back: &[Said]) -> Option<usize> {
    let at = log.entries().iter().skip(from).position(#[cold] |e| pages::said(e.kind, e.flags) && !looped(e.kind, e.flags)).map(#[cold] |i| from + i);
    at.filter(#[cold] |&at| !holds(back, at))
}

/// 结束了的几轮 `ends` 各写在日志的第几行，从第 `from` 行起找。没有开成的、压缩没有压成的不写这一行：行数不够的，是不是停下的对不上的就是它。
#[lean]
pub fn closed(log: &Log, from: usize, ends: Vec<(StopReason, Option<String>)>) -> Vec<(StopReason, Option<String>, Option<usize>)> {
    if ends.is_empty() {
        return Vec::new();
    }
    let rows: Vec<usize> = (from..log.len()).filter(#[cold] |&i| log.entries()[i].kind == log::END).collect();
    let (mut at, mut left) = (rows.len().saturating_sub(ends.len()), ends.len());
    let mut all = Vec::new();
    for (stop, error) in ends {
        let cut = matches!(stop, StopReason::Cancelled);
        let row = rows.get(at).copied().filter(#[cold] |&i| left <= rows.len() - at || (cell(log, i, "reason") == b"\"interrupted\"") == cut);
        (at, left) = (at + row.is_some() as usize, left - 1);
        all.push((stop, error, row));
    }
    all
}

/// 还给人的几句里，有写在日志第 `at` 行的那一句。
#[cold]
fn holds(back: &[Said], at: usize) -> bool {
    back.iter().any(#[cold] |b| b.row as usize == at + 1)
}

impl Waits {
    /// 都不在等了，它们写在哪一行；`back` 是核心这时还给人的几句。没有写下的是 `None`。开这一轮的几句写下了、后来又说的退回来了的（记忆还没有
    /// 读完就停下），先报退回来的那几句：它们总在最后，核心一句一句地还。
    #[cold]
    pub fn at(&mut self, session: &str, log: &Log, back: &[Said], out: &mut Vec<u8>) -> Option<usize> {
        let off = back.iter().filter(#[cold] |b| b.row == UNSENT).count();
        let at = person(log, self.from, back).filter(#[cold] |_| off < self.all.len())?;
        if off > 0 {
            told(session, &self.all.split_off(self.all.len() - off), 0, out);
        }
        Some(at)
    }

    /// 都不在等了：写在第 `row.0` 行，在第 `row.1` 轮里；`None` 是没有送出去、还给人。
    #[lean]
    pub fn over(&mut self, session: &str, row: Option<(usize, usize)>, out: &mut Vec<u8>) {
        let all = core::mem::take(&mut self.all);
        told(session, &all, row.map_or(0, #[cold] |r| r.1), out);
        if let Some((row, _)) = row {
            self.gave.extend(all.into_iter().map(#[cold] |n| (n, row)));
        }
    }

    /// 核心还了几句。报过写进了对话的也在里面的（硬盘写不进去），再报一次退回来。
    #[lean]
    pub fn lost(&mut self, session: &str, back: &[Said], out: &mut Vec<u8>) {
        let off: Vec<u32> = self.gave.extract_if(.., #[cold] |x| holds(back, x.1)).map(#[cold] |x| x.0).collect();
        if !off.is_empty() {
            told(session, &off, 0, out);
        }
    }
}

impl Server {
    /// 说一句：正在想、在答的停下来带上它，跑着命令的等命令结束。`now` 是不等了，连同等着的马上发。
    #[lean]
    pub fn put_in(&mut self, id: &str, k: usize, p: Raw) {
        let (mut text, pics) = said(p);
        let (sid, empty) = (self.desk.chats[k].sid, text.trim().is_empty());
        let now = given(p, "now").map_or("false", #[cold] |n| n.0);
        let out = &mut self.desk.out;
        if !matches!(now, "true" | "false") {
            return bad(id, "now", "bad_value", "", out);
        }
        let now = now == "true";
        if empty && !now {
            return bad(id, "prompt", "bad_value", tx::PROMPT_EMPTY.get(), out);
        }
        if self.desk.chats[k].ask.is_none() && !self.core.busy(sid) {
            return refuse(id, rpc::INVALID, "idle", say::NOT_RUNNING.get(), out);
        }
        // 命令要等会话空了才办，不能当成一句话发给模型。
        if pics.is_empty() && (options::command(&text).is_some() || typed(&text).is_some() && self.core.loops(sid, "").is_ok()) {
            return refuse(id, rpc::INVALID, "command", tx::PROMPT_RUNNING.get(), out);
        }
        let mut name = String::from("null");
        if !empty {
            self.reread();
            // 发不出去的不停下正在说的。
            let lack = self.core.unready(Some(sid));
            if !lack.is_empty() {
                return failed(id, &lack, false, &mut self.desk.out);
            }
            let images = match self.pictures(sid, &mut text, &pics) {
                Ok(images) => images,
                Err((code, why)) => return self.desk.fault(id, code, &why),
            };
            if !images.is_empty() && self.core.blind(sid) {
                self.desk.notice(k, "warning", tx::BLIND.get());
            }
            let waits = &mut self.desk.chats[k].more.waits;
            if waits.all.is_empty() {
                waits.from = self.core.log(sid).len();
            }
            self.core.say(sid, Said { text, images, ..Said::default() }, &mut self.lp);
            waits.last += 1;
            waits.all.push(waits.last);
            name = named(waits.last);
        }
        let held = !self.core.waiting(sid).is_empty();
        if now {
            self.core.send_now(sid, &mut self.lp);
        }
        let state = if held && !now { "waiting" } else if held || !empty { "sent" } else { "none" };
        rpc::reply(id, &mut self.desk.out);
        self.desk.out.extend_from_slice(fmt::fill("{\"message\":%,\"state\":\"%\"}}\n", &[S(&name), S(state)]).as_bytes());
    }

    /// 收回还没有写进对话的一句。
    #[lean]
    pub fn unsay(&mut self, id: &str, k: usize, p: Raw) {
        let Desk { out, chats, .. } = &mut self.desk;
        let (c, mut name) = (&mut chats[k], String::new());
        if !p.child("message").is_some_and(#[cold] |m| m.unescape_into(&mut name)) {
            return bad(id, "message", "bad_value", "", out);
        }
        let (all, held) = (&mut c.more.waits.all, self.core.held(c.sid));
        // 排在前面的可能是开这一轮的那一句（还在读记忆）。几句已经接成了一句的，收不回其中一句。
        let at = name.strip_prefix('m').and_then(fmt::parse_u64).and_then(#[cold] |n| all.iter().position(#[cold] |&x| x as u64 == n));
        let at = at.filter(#[cold] |_| held >= all.len());
        if !at.is_some_and(#[cold] |at| self.core.unsay(c.sid, held - all.len() + at).is_some()) {
            return refuse(id, rpc::INVALID, "not_waiting", say::NOT_WAITING.get(), out);
        }
        at.map(#[cold] |at| all.remove(at));
        self.desk.done(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一次里结束了好几轮的，各是日志里的哪一行：从上一次看到的那一行往后找；没有写下结束的（没有开成，压缩没有压成）没有。
    #[test]
    fn every_turn_that_ended_has_its_own_row() {
        let dir = crate::base::fsx::test_dir("phone-ends");
        let rows = |all: &str| {
            let path = dir.join(all).with_extension("jsonl");
            let line = |c| match c {
                '话' => "{\"k\":\"user\",\"text\":\"😀\"}\n",
                '停' => "{\"k\":\"end\",\"reason\":\"interrupted\"}\n",
                '错' => "{\"k\":\"end\",\"reason\":\"error\",\"error\":\"坏了\"}\n",
                _ => "{\"k\":\"end\",\"reason\":\"stop\"}\n",
            };
            std::fs::write(&path, all.chars().map(line).collect::<String>()).unwrap();
            Log::open(&path, &mut crate::testkit::Enc::meter(false)).unwrap()
        };
        for (log, from, ends, want) in [
            ("话停话错话错", 0, "停错错", "1 3 5"),
            ("话停话完话错", 2, "完错", "3 5"),
            ("话停话错", 0, "停停错", "1 - 3"),
            ("话停话错", 2, "停错", "- 3"),
            ("话停", 1, "停错", "1 -"),
            ("话完", 2, "错", "-"),
            ("话停话错话错", 0, "错", "5"),
            ("话完", 0, "", ""),
        ] {
            let of = |c| match c {
                '停' => (StopReason::Cancelled, None),
                '错' => (StopReason::EndTurn, Some("坏了".into())),
                _ => (StopReason::EndTurn, None),
            };
            let got: Vec<_> = closed(&rows(log), from, ends.chars().map(of).collect()).into_iter().map(|e| e.2.map_or("-".into(), |n| n.to_string())).collect();
            assert_eq!(got.join(" "), want, "{log} {from} {ends}");
        }
    }
}
