//! 替看不了图的模型看图：配了默认多模态模型（`models.vision`）的，发请求以前把还没有写成文字的图一张一张单独发给它，写好的文字各记一行，
//! 接在日志后面，原来的模型从此读这几行（[`log::DESCRIBED`]）。前面的一个字节都不变，前缀缓存照旧；撤回、重开、压缩都和别的行一样。
//!
//! 看的时候会话停在 [`St::Look`]，头照平常等回答的样子显示：打字、切走都照常，说的话排着，打断就不看了。没看成的（出了错、什么都没说）这一轮
//! 不再试，模型读到「看不了图」的那一句，下一轮再试。
//!
//! 同一张图不论在哪一句里、叫什么，只请它看一次；撤掉了的、压缩换掉了的照抄。只有 AI 自己又去看、写过以后人又说过话的，带上这句话重新看一次：
//! 它要找的多半是上一次没有写的。这一次没看成的也照抄，以后不再为它试。
//!
//! 它可能是另一家的：地址、密钥、接口都从它自己的 [`Route`] 来，连接用完就关。

use crate::base::split::lean;
use super::fold::{Ask, Ear};
use super::tools::Arg::S;
use super::*;
use crate::base::json::Raw;
use crate::core::pics::Told;

/// 找人最近说的话，至多往回看这么多行。
const BACK: usize = 64;
/// 请求头、请求体里要写会话编号的，写的是它：这几次不是对话的一部分。
const SEED: &str = "vision";

/// 正在看的一张。
pub struct Eye {
    route: Rc<Route>,
    /// 没有的，是在等那一家的地址：它在正取着的资料里。
    ask: Option<Ask>,
    /// 内容的 SHA-256（没有存一份的是它的路径），叫什么（AI 自己看的是路径）。
    blob: String,
    name: String,
    /// 看完了它，就是看到了这里，见 [`mark`]。
    upto: u32,
    /// 是重新看的：以前写的在第几行。没看成就抄它。
    was: Option<usize>,
    /// 它写的文字：攒齐了才写进日志。
    said: String,
}

impl Eye {
    /// 在等那一家的地址。
    #[cold]
    pub fn waits(&self) -> bool {
        self.ask.is_none()
    }

    /// 不看了。
    #[cold]
    pub fn shut(self: Box<Eye>, i: usize, lp: &mut Loop) {
        if let Some(ask) = &self.ask {
            lp.del(ask.conn.fd());
            lp.timer_del(K_SIGHT | i as u32);
        }
    }
}

/// 这一行带着图，还算数。
#[cold]
fn shown(e: &log::Entry) -> bool {
    pics::pictured(e, log::USER) || pics::pictured(e, log::TOOL)
}

/// 第 `row` 行的第 `k` 张图，记成一个越往后越大的数，见 `Session::eyed`。大得放不下的都是最后一个：宁可少看几张，不能看个没完。
#[cold]
fn mark(row: usize, k: usize) -> u32 {
    (row.min(0xFF_FFFF) << 8 | k.min(254) + 1) as u32
}

/// 日志从第 `from` 行起、第 `to` 行以前，人最后说的一句话；没有说过的是空的。
#[lean]
fn said(log: &Log, from: usize, to: usize, io: &mut [u8]) -> String {
    let e = log.entries();
    let own = (from..to).rev().filter(#[cold] |&i| e[i].kind == log::USER && e[i].flags & (log::WOKE | log::PEER | log::CUT) == 0);
    let mut all = own.map(#[cold] |i| cell(log, i, log::said_in(e[i].flags), io));
    all.find(#[cold] |said| !said.trim().is_empty()).unwrap_or_default()
}

/// 请它看的时候说的（JSON 字符串的内容）：怎么写，人从第 `from` 行起最后说了什么。
#[lean]
fn asking(log: &Log, from: usize, io: &mut [u8]) -> String {
    let (mut out, said) = (Vec::from(prompt::LOOK), said(log, from, log.len(), io));
    if !said.is_empty() {
        out.extend_from_slice(prompt::LOOK_SAID.as_bytes());
        json::esc_inner(said.trim(), &mut out);
    }
    String::from_utf8(out).unwrap_or_default()
}

/// 图 `blob` 最近一次真的请它看，写在第几行：抄来的没有用量，不算。不能照文字认，重新看时写的可能和上次一模一样。旧版不记用量，一张只看
/// 一次，是头一行。
#[lean]
fn wrote(log: &Log, told: &[Told], blob: &str, io: &mut [u8]) -> usize {
    let rows = told.iter().filter(#[cold] |t| t.1 == blob).map(#[cold] |t| t.0);
    let paid = #[cold] |&row: &usize| {
        let mut raw = Vec::new();
        log.value(row, "usage", io, &mut raw);
        !raw.is_empty()
    };
    rows.clone().rev().find(paid).or_else(#[cold] || rows.clone().next()).unwrap_or_default()
}

/// 第 `was` 行写过的字，给叫 `name` 的同一张图 `blob` 再记一行。
#[lean]
fn copy(s: &mut Session, pen: &mut log::Pen, was: usize, blob: &str, name: &str, io: &mut [u8]) {
    let [text, model] = ["text", "model"].map(#[cold] |key| cell(&s.log, was, key, io));
    put(s, pen, [blob, name, &text, &model], "");
}

/// 叫 `name` 的图 `blob` 写成的文字记进日志；`usage` 是写它用掉的那一格，只有抄来的是空的。模型写在文字后面：算账的只看一行的末尾（[`log::Near`]）。
#[lean]
fn put(s: &mut Session, pen: &mut log::Pen, [blob, name, text, model]: [&str; 4], usage: &str) {
    let row = tools::fill("{\"k\":\"described\",\"blob\":\"@\",\"name\":\"@\",\"text\":\"@\",\"model\":\"@\"", &[S(blob), S(name), S(text), S(model)]) + usage;
    // 前面有没写成的，这一行也写不成：发请求以前会报。
    let _ = s.log.describe(&row, pen, &mut meter());
}

impl Core {
    /// 停下来等着图写成文字。
    #[cold]
    pub(crate) fn sighting(&self, s: SessionId) -> bool {
        matches!(self.sessions[s.0 as usize].st, St::Look(_))
    }

    /// 不等它看完了。
    #[cold]
    pub(crate) fn unlook(&mut self, i: usize, lp: &mut Loop) {
        if let St::Look(eye) = core::mem::replace(&mut self.sessions[i].st, St::Start) {
            eye.shut(i, lp);
        }
    }

    /// 发请求以前：还没有写成文字的图，请默认多模态模型看下一张。交回 true 的停在这里，看完了再来；false 的没有要看的了，请求照发。
    ///
    /// 走到这里的，会话自己的模型都是说得准看不了图的：资料还没有取来的当成看得了（[`Image::Unsure`]），不用等。
    #[lean]
    pub fn look(&mut self, i: usize, lp: &mut Loop, sink: Sink) -> bool {
        let from = folded(&mut self.sessions[i]).map_or(0, |f| f.upto as usize);
        let mut told: Option<Vec<Told>> = None;
        let mut row = from.max(self.sessions[i].eyed as usize >> 8);
        while row < self.sessions[i].log.len() {
            let mut raw = Vec::new();
            if shown(&self.sessions[i].log.entries()[row]) {
                self.sessions[i].log.value(row, "images", &mut self.io, &mut raw);
            }
            let raw = String::from_utf8(raw).unwrap_or_default();
            let (all, mut k, mut at) = (json::root(&raw).unwrap_or(Raw("[]")), 0, 1);
            while let Some((_, im, next)) = all.item(at) {
                let (s, upto) = (&mut self.sessions[i], mark(row, k));
                (k, at) = (k + 1, next);
                if upto <= s.eyed {
                    continue;
                }
                s.eyed = upto;
                // 写过的几张，撤掉了的、压缩换掉了的也在内。
                let told = told.get_or_insert_with(#[cold] || pics::told(&s.log, 0, s.log.len(), &mut self.io));
                if self.glance(i, im, (row, from), told, lp, sink) {
                    // 还没有看完：打断了、换了模型，回头还从它起。
                    self.sessions[i].eyed = upto - 1;
                    return true;
                }
            }
            row += 1;
        }
        false
    }

    /// 看第 `row` 行的 `im` 这一张；写过的多半不看，要抄的抄一行。`from` 是请求从第几行起，`told` 是写过的几张。交回 true 的正在看、在等那一家的地址。
    #[lean]
    fn glance(&mut self, i: usize, im: Raw, (row, from): (usize, usize), told: &mut Vec<Told>, lp: &mut Loop, sink: Sink) -> bool {
        let (blob, name) = pics::who(im);
        let (s, io) = (&mut self.sessions[i], &mut self.io);
        let entries = s.log.entries();
        // 模型已经读得到的最后一行；AI 自己看的，要在看了以后。
        let read = told.iter().rev().find(#[cold] |t| t.0 >= from && pics::same(t, &blob, &name) && entries[t.0].enc > 0).map(#[cold] |t| t.0);
        let own = entries[row].kind == log::USER;
        if read.is_some_and(#[cold] |r| own || r > row) {
            return false;
        }
        let c = s.conf(&self.conf);
        let route = c.open(&c.sight, "");
        let (mut was, mut since) = ((0..told.len()).rev().find(#[cold] |&k| told[k].1 == blob), s.log.len().saturating_sub(BACK));
        if let Some(k) = was {
            let first = wrote(&s.log, told, &blob, io) + 1;
            was = Some(told[k].0);
            if own || route.model.is_empty() || said(&s.log, first, row, io).is_empty() {
                if read.is_none() {
                    copy(s, &mut self.pen, told[k].0, &blob, &name, io);
                    told.push((s.log.len() - 1, blob, name));
                }
                return false;
            }
            since = first;
        }
        // 写的是一档，那一档没有填：和没有配一样。
        if route.model.is_empty() {
            s.eyed = u32::MAX;
            return false;
        }
        let upto = s.eyed;
        let lack = self.lacks(&route, lp);
        let Core { sessions, io, pen, trust, .. } = self;
        let s = &mut sessions[i];
        // 问不了的原因；没有的，是图不在了、太大，谁也看不了。
        let why = match lack.as_deref() {
            None => Ok(None),
            Some("") => {
                let most = most(&route, 0, route.size(0));
                let asked = asking(&s.log, since, io);
                match Plan::look(&s.log, &route, most, &asked, im, SEED, io) {
                    None => Err(None),
                    // 再试也一样的那几种，[`Core::lacks`] 都说过了。
                    Some(plan) => dial(&route, SEED, plan.len(), (most, 0), None, trust.clone(), io).map(#[cold] |conn| Some((conn, plan))).map_err(#[cold] |e| Some(e.0)),
                }
            }
            Some(why) => {
                s.eyed = u32::MAX;
                Err(Some(why.to_string()))
            }
        };
        match why {
            Ok(ready) => {
                let ask = ready.map(#[cold] |(conn, plan)| {
                    watch(K_SIGHT | i as u32, &conn, lp);
                    Ask { conn, plan, sse: api::Sse::new(route.api(), 0), reply: Reply::default() }
                });
                s.st = St::Look(Box::new(Eye { route, ask, blob, name, upto, was, said: String::new() }));
                true
            }
            Err(why) => {
                if let Some(why) = why {
                    sink(SessionId(i as u32), &Update::Unseen { message: &why });
                }
                if let Some(was) = was {
                    copy(s, pen, was, &blob, &name, io);
                    told.push((s.log.len() - 1, blob, name));
                }
                false
            }
        }
    }

    /// 看图的那条连接有动静了。看完了、没看成的，都接着看下一张，或者发请求。
    #[lean]
    pub fn seen(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        let Core { sessions, io, tmp, pen, .. } = self;
        let s = &mut sessions[i];
        // 同一批里先办的事已经不看了的，这一件不算数。
        let St::Look(eye) = &mut s.st else { return };
        let Eye { route, ask: Some(ask), said, .. } = &mut **eye else { return };
        let token = K_SIGHT | i as u32;
        // 说完了又等过了的，`[DONE]`、用量不会来了。
        let over = ask.reply.finished && !lp.armed(token);
        let asked = ask.conn.asked();
        let (step, more) = ask.step(&s.log, io, tmp, Ear::Look(said));
        let Ask { conn, sse, reply, .. } = ask;
        // 发完了，同 [`Core::net`]：编码图片、生成正文用过的不留着。
        if !asked && conn.asked() {
            lp.spent();
        }
        if step == Step::Pending && !reply.done && !over {
            watch(token, conn, lp);
            if reply.finished {
                lp.timer(opt::DONE_WAIT_MS.get() as u64, token);
            }
            // 要发的还在硬盘上：同 [`Core::net`]。
            if let Some(moved) = more {
                lp.del(conn.fd());
                lp.timer(if moved { 0 } else { NAP_MAX_MS }, token);
            }
            return;
        }
        let mut text = String::new();
        tools::defuse(said.trim(), "</image-description", &mut text);
        if reply.error.is_empty() && (!reply.finished || text.is_empty()) {
            sse.last_words(reply);
        }
        let why = if !reply.error.is_empty() {
            &*reply.error
        } else if !reply.fault.0.is_empty() {
            reply.fault.0
        } else if reply.finished {
            if text.is_empty() { EMPTY } else { "" }
        } else if step == Step::Failed {
            conn.error()
        } else {
            api::CUT_SHORT
        };
        let (mut why, used, route) = (String::from(why), paid(reply, route, route), route.clone());
        // 只看对方说的，我们自己写的话（里面有主机名）不动。
        if !reply.error.is_empty() || !matches!(conn.status(), 0 | 200) {
            route.hide(&mut why);
        }
        // 密钥不对、欠费，换一张图也一样：这一轮剩下的不看了。403 不算：可能只是这一张没有过审核。
        let barred = matches!(conn.status(), 401 | 402);
        let St::Look(eye) = core::mem::replace(&mut s.st, St::Start) else { return };
        s.eyed = if barred { u32::MAX } else { eye.upto };
        // 不论成没成，都从头走一遍 [`Core::start_request`]。
        kick(lp, i, 0);
        let (blob, name, was) = (eye.blob.clone(), eye.name.clone(), eye.was);
        eye.shut(i, lp);
        let _ = refresh(s, io);
        if why.is_empty() {
            // 对方不报用量的也写：没有这一格的是抄来的，见 [`wrote`]。
            let mut usage = Vec::new();
            log::usage(&used, &mut usage);
            put(s, pen, [&blob, &name, &text, &route.model], &String::from_utf8(usage).unwrap_or_default());
        } else {
            unsaid(s, &used, &route.model, pen);
            sink(SessionId(i as u32), &Update::Unseen { message: &why });
            if let Some(was) = was {
                copy(s, pen, was, &blob, &name, io);
            }
        }
        lp.spent();
    }
}
