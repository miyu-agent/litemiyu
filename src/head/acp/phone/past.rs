//! 载入旧会话时，把日志报成和当时现场一样的样子：一样的标记，另带每一步的时刻。普通的几种行仍由 [`replay::row`] 写。属于 head 层。

use super::*;
use crate::base::json;

/// 报到了哪里。
pub struct Past {
    /// 应用看得懂压缩的进度。
    folds: bool,
    turns: Vec<usize>,
    /// 结果还没有见到的几次调用：报给应用的编号，模型起的。
    calls: Vec<(String, String)>,
    /// 其中这一条回答的从什么时候起；上一条回答、上一个结果是什么时候写下的。
    asked: u64,
    last: u64,
    /// 连着的几条回报并成一条报，前面的已经带上了：到第几行为止。
    upto: usize,
}

/// 日志第 `i` 行是什么时候写的；很早以前的没有，是 0。
#[cold]
pub fn when(log: &Log, i: usize) -> u64 {
    json::Raw(core::str::from_utf8(&cell(log, i, "at")).unwrap_or_default()).as_u64().unwrap_or(0)
}

/// 文件 `path` 的 `file://` 地址。
#[lean]
fn uri(path: &str) -> String {
    let mut out = String::from("file://");
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            let hex = #[cold] |n: u8| char::from_digit(n as u32, 16).unwrap_or('0').to_ascii_uppercase();
            out.extend(['%', hex(b >> 4), hex(b & 15)]);
        }
    }
    out
}

/// 日志第 `i` 行人说的话写成内容块，一块交一次：先是字，再是图，一张一块。存成文件的只写它在哪，文件已经不在了的不写大小。发来的时候，图的名字填在字里
/// （见 [`Server::pictures`]），这里去掉：原样再发一遍，会再填一次。
#[lean]
pub fn blocks(log: &Log, i: usize, f: &mut dyn FnMut(&str)) {
    let (mut said, mut links) = (replay::words(log, i, log::said_in(log.entries()[i].flags)), Vec::new());
    json::Raw(&log.images(i)).each(&mut #[cold] |im| {
        let name = text(im, "name");
        let mark = ["[", &name, "]"].concat();
        // 人可能写过一样的几个字。应用的图都在字的后面，填的是最后一处。
        if let Some(at) = said.rfind(&mark) {
            let from = said[..at].strip_suffix('\n').map_or(at, str::len);
            said.replace_range(from..at + mark.len(), "");
        }
        let path = log.image(i, &name).unwrap_or_default();
        let mut link = fmt::fill("{\"type\":\"resource_link\",\"uri\":\"%\",\"name\":\"@\",\"mimeType\":\"@\"", &[S(&uri(&path)), S(&name), S(&text(im, "type"))]);
        if let Ok(m) = std::fs::metadata(&path) {
            link += &fmt::fill(",\"size\":%", &[N(m.len())]);
        }
        links.push(link + "}");
    });
    if !said.is_empty() {
        f(&fmt::fill("{\"type\":\"text\",\"text\":\"@\"}", &[S(&said)]));
    }
    links.iter().for_each(#[cold] |l| f(l));
}

impl Past {
    #[cold]
    pub fn new(log: &Log, folds: bool) -> Past {
        Past { folds, turns: log.turns(), calls: Vec::new(), asked: 0, last: 0, upto: 0 }
    }

    /// 又多了几行。
    #[cold]
    pub fn grow(&mut self, log: &Log) {
        self.turns = log.turns();
    }

    /// 结果还没有见到的几次调用，和从什么时候跑起：前一行写下的时候。
    #[cold]
    pub fn running(&self) -> impl Iterator<Item = (String, u64)> {
        self.calls.iter().map(#[cold] |c| (c.0.clone(), self.last))
    }

    /// 报会话 `c` 的日志的第 `i` 行；`count` 是报过几次压缩。
    #[lean]
    pub(in crate::head::acp) fn row(&mut self, core: &Core, c: &Chat, i: usize, out: &mut Vec<u8>, count: &mut u32) {
        let (log, id) = (core.log(c.sid), &c.id);
        let (e, from) = (log.entries()[i], out.len());
        let next = self.turns.partition_point(#[cold] |&t| t <= i);
        let start = next.checked_sub(1).map_or(0, #[cold] |n| self.turns[n]);
        let turn = fmt::fill(apart!("cold", "\"turn\":%"), &[N(start as u64 + 1)]);
        match e.kind {
            log::USER if pages::said(e.kind, e.flags) => blocks(log, i, &mut #[cold] |block| {
                wire::update(id, "user_message_chunk", out);
                out.extend_from_slice(fmt::fill(",\"content\":%%", &[S(block), S(wire::SHUT)]).as_bytes());
                meta(out, &turn);
            }),
            log::USER if sent(e.kind, e.flags) && i >= self.upto => {
                if let Some(text) = charge(core, c.sid, i) {
                    wire::write_json(id, &Update::UserMessageChunk { text: &text }, out);
                    return meta(out, &turn);
                }
                let (causes, text, upto) = causes(core, c.sid, i, false);
                self.upto = upto;
                wire::write_json(id, &Update::UserMessageChunk { text: &text }, out);
                // 开头的几行是它们的，叫起来的就是这一轮；不然是半路上到的。
                let own = log.entries()[start..i].iter().all(#[cold] |e| e.kind == log::OTHER || sent(e.kind, e.flags));
                meta(out, &fmt::fill("%,\"woke\":{%%}", &[S(&turn), S(&causes), S(if own { "" } else { ",\"inTurn\":true" })]));
            }
            log::ASSISTANT => {
                replay::row(log, i, (id, &c.cwd), &mut self.calls, out);
                let [open, thought, said] = words::phone::moments(core, c.sid, i);
                (self.asked, self.last) = (said, when(log, i));
                if self.last > 0 {
                    each(out, from, &mut #[cold] |kind| match kind {
                        "agent_thought_chunk" => fmt::fill("\"startedAt\":%,\"endedAt\":%,\"tookMs\":%", &[N(open), N(thought), N(thought.saturating_sub(open))]),
                        "tool_call" => fmt::fill("\"startedAt\":%", &[N(said)]),
                        _ => String::new(),
                    });
                }
            }
            log::TOOL => {
                replay::row(log, i, (id, &c.cwd), &mut self.calls, out);
                let (at, ran) = (when(log, i), self.last);
                if at > 0 && ran > 0 {
                    self.last = at;
                    meta(out, &fmt::fill("\"startedAt\":%,\"endedAt\":%,\"tookMs\":%,%", &[N(self.asked), N(at), N(at.saturating_sub(self.asked)), S(&took("ran", ran, at))]));
                }
            }
            log::COMPACT => {
                let (near, manual) = (log.near(i, true), log.near(i, false).after("\"trigger\":\"auto\"").is_none());
                let [before, after] = ["\"before\":", "\"after\":"].map(#[cold] |key| near.number(key).unwrap_or(0));
                if after == 0 {
                    return result(id, tx::CLEARED.get(), "clear", "cleared", None, out);
                }
                if self.folds {
                    *count += 1;
                    for (how, done) in [("in_progress", None), ("completed", Some((before, after, false)))] {
                        folding(id, *count, how, "", out);
                        meta(out, &folded(manual, done));
                    }
                }
                if manual {
                    result(id, &compacted(before, after), "compact", "compacted", Some((before, after)), out);
                }
            }
            _ => {}
        }
        // 一轮的末尾：它的明细。停下过又接着做的只在最后写一次；正在进行的还没有。
        let to = self.turns.get(next).copied().unwrap_or(log.len());
        let last = (start..to).rfind(#[cold] |&r| log.entries()[r].kind == log::END).unwrap_or(to - 1);
        let open = to == log.len() && core.busy(c.sid) && log.entries()[last].kind != log::END;
        if i == last && next > 0 && log.entries()[start].kind == log::USER && !open {
            let (used, size, _) = core.usage(c.sid);
            wire::update(id, "usage_update", out);
            kn(out, "used", used);
            kn(out, "size", size);
            out.extend_from_slice(b",\"_meta\":{\"litemiyu\":{");
            usage::turn(core, c.sid, (start, to), out);
            out.extend_from_slice(b"}}");
            out.extend_from_slice(wire::SHUT.as_bytes());
        }
    }
}

/// `out` 从第 `from` 个字节起的几条更新，照种类各多带几格；`f` 交回空的不带。
#[lean]
fn each(out: &mut Vec<u8>, from: usize, f: &mut dyn FnMut(&str) -> String) {
    let lines = out.split_off(from);
    for line in lines.split_inclusive(#[cold] |&b| b == b'\n') {
        out.extend_from_slice(line);
        // 种类写在更新的头一格。
        let key = b"\"sessionUpdate\":\"";
        let kind = fmt::find(line, key).map_or(&[][..], #[cold] |at| &line[at + key.len()..]);
        let kind = kind.split(#[cold] |&b| b == b'"').next().unwrap_or_default();
        let more = f(core::str::from_utf8(kind).unwrap_or_default());
        if !more.is_empty() {
            meta(out, &more);
        }
    }
}

/// 同 `pages` 里的 `render`：报会话 `c` 的第 `rows.0` 轮起、第 `rows.1` 轮以前的几轮。交回还要它报的几轮，没有了；不是手机的是 `None`。
#[lean]
pub(in crate::head::acp) fn render(core: &Core, c: &Chat, rows: (usize, usize), (out, folds, count): (&mut Vec<u8>, bool, &mut u32), bare: bool) -> Option<(usize, usize)> {
    if !on() {
        return None;
    }
    let log = core.log(c.sid);
    let mut past = Past::new(log, folds);
    for t in rows.0..rows.1 {
        let from = out.len();
        let (a, b) = (if t == 0 { log.top() } else { past.turns[t] }, past.turns.get(t + 1).copied().unwrap_or(log.len()));
        (a..b).for_each(#[cold] |i| past.row(core, c, i, out, count));
        pages::tag(out, from, &c.id, past.turns[t] + 1, bare);
    }
    Some((rows.1, rows.1))
}
