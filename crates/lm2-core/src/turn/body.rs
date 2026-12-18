//! 一次请求的正文（七之二第 5 条、七之三第 1 条）：开头 + 一条条消息（逗号隔开）+ 结尾。先数字节再写，两遍都只用一块缓冲，
//! 不在内存里拼出整个请求体。
//!
//! 只编发请求那一刻日志里的前 `seen` 行（[`Body::new`]）：全屏界面里别的线程这时可能往日志里写插的话，两遍编的必须是同一截。
//! 撤掉的一轮、退回的排队话跳过（[`crate::store::Log::skips`]）。
//!
//! 先后照旧程序内核的 `History::ordered`（[`plan`]）：照每条回答带上了日志的前几行（[`crate::record::seen_of`]）切段，一段里
//! 回答在前，接着它的工具结果，再是别的（你说的话、回合没走完的那一句）照日志的先后。所以回答流式收着、工具跑着的时候插的话
//! （当场落盘，阶段 2 块一）挪到这一条回答和它的结果后面：OpenAI Chat 要工具的结果紧跟着调用它的那一条。人这一边挨着的几块
//! 并成一条 user（旧程序 `assemble/render.rs`，[`crate::record::chat::group`]）：连着说的几句话、回合被打断以后的那一句
//! （`core/turn-ended/`）和下一句话。
//!
//! 压缩以后（阶段 2 块三，[`crate::store::Log::checkpoint`]）：从被换掉的那几行后面编起，摘要那一块是人这一边的头一块（和后面
//! 挨着的并成一条）。清空的摘要不出字。摘要请求（[`Body::summary`]）编到要换掉的那一行为止，指令是人这一边的最后一块；隔离式的
//! 开头换成那一句 system、不带工具。环境说明不随摘要接上：压缩以后的头一句另带（`prompt::facts`，同旧程序每个回合开始查一遍）。

use std::io::{self, Write};

use crate::record::{self, Record};
use crate::store::Session;

use super::compact::texts;
use super::{Conn, Ends};

mod plan;

pub(super) use plan::{Counter, Lens, fill_lens};
use plan::{Part, Planner};

pub(super) struct Body<'a> {
    conn: &'a Conn,
    /// 这一次请求的开头、结尾（两遍照同一份：回合开始换了 MCP 的工具，这一次也不变）。
    ends: std::sync::Arc<Ends>,
    session: &'a Session,
    /// 编日志的前几行。
    seen: usize,
    /// 发请求那一刻要跳过的几段（[`crate::store::Log::skips`]）：两遍照同一份。
    skips: Vec<(usize, usize)>,
    buf: Vec<u8>,
    /// `buf` 里现在是第几行（同一行接着要用的不再读一遍）。
    loaded: Option<usize>,
    /// 从第几行起编（压缩换掉了前面的）。
    from: usize,
    /// 摘要那一块（JSON 字符串的原文）：人这一边的头一块。
    lead: Option<Vec<u8>>,
    /// 摘要请求的指令（JSON 字符串的原文）：人这一边的最后一块。
    last: Option<Vec<u8>>,
    /// 隔离式的摘要请求：换上的开头、结尾（OpenAI Chat 的；另两种接口照 [`texts::SYSTEM`] 另写开头、不带工具）。
    isolated: Option<(Vec<u8>, Vec<u8>)>,
    /// 在数字节（先报长度）：图的 base64 照文件大小算，不读文件。
    counting: bool,
    /// 人这一边并成一条的那几块（每次用完清空，不每条消息分配一次）。
    run: Vec<Part>,
    /// 压完补的那几行（`turn/refresh.rs`）：记在第几行、排在哪一句前面、字（JSON 字符串的原文）。
    facts: Option<(usize, Option<usize>, Vec<u8>)>,
    /// Anthropic 的思考块（CT-7a1）：照算数的那一次压缩记在第几行（[`crate::drivers::Frame::stale_upto`]），一个都不回传
    /// （[`crate::drivers::Frame::drop_thinking`]）。
    replay: (Option<u64>, bool),
    /// 数完长度时「不在了的 blob」变过几次（FL-7，[`Body::measured`]）。
    gone_at: Option<u64>,
}

/// 一段字写成 JSON 字符串的原文（带引号）。
pub(super) fn literal(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 2);
    // 写进 Vec 不会出错。
    let _ = lm2_json::Writer::new(&mut out).string(text);
    out
}

impl<'a> Body<'a> {
    /// 平常的请求：编前 `seen` 行，照其中最近一次还算数的压缩、清空。
    pub(super) fn new(conn: &'a Conn, session: &'a Session, seen: usize) -> Body<'a> {
        let checkpoint = session.log().checkpoint(seen);
        let from = checkpoint.map_or(0, |c| c.upto);
        let lead = checkpoint
            .filter(|c| !c.clear)
            .and_then(|c| read(session, c.line))
            .map(|rec| literal(&texts::checkpoint(&rec.summary, &rec.notes)));
        let facts = checkpoint
            .and_then(|c| crate::prompt::refreshed_after(session.log(), c.line, seen))
            .map(|(line, text, before)| (line, before, literal(&text)));
        let compacted = checkpoint.filter(|c| !c.clear).map(|c| c.line as u64);
        Body {
            conn,
            ends: conn.ends(),
            session,
            seen,
            skips: session.log().skips(),
            buf: Vec::new(),
            loaded: None,
            from,
            lead,
            last: None,
            isolated: None,
            counting: false,
            run: Vec::new(),
            facts,
            replay: (compacted, false),
            gone_at: None,
        }
    }

    /// 压完以后的请求（还没记下那一条压缩）：从第 `upto` 行起编前 `seen` 行，摘要那一块是 `summary`（[`texts::checkpoint`]）。
    pub(super) fn compacted(
        conn: &'a Conn,
        session: &'a Session,
        seen: usize,
        upto: usize,
        summary: String,
    ) -> Body<'a> {
        let mut body = Body::new(conn, session, seen);
        body.from = upto;
        body.lead = Some(literal(&summary));
        body
    }

    /// 估压完的用量时先算上要补的那几行（`compact.rs`，那一条还没记下）：排在触发这一轮的第 `before` 行前面；没有那一句的
    /// （回答过了）不在这里排，调的一方另算。
    pub(super) fn with_facts(mut self, text: &str, before: Option<usize>) -> Self {
        self.facts = before.map(|b| (usize::MAX, Some(b), literal(text)));
        self
    }

    /// 摘要请求：编到第 `upto` 行以前（照那以前的压缩），指令 `instruction` 接在最后；`isolated` 的开头换成那一句 system、不带工具。
    pub(super) fn summary(
        conn: &'a Conn,
        session: &'a Session,
        upto: usize,
        instruction: &str,
        isolated: bool,
    ) -> Body<'a> {
        // 照现在算数的那一次压缩（它那一条可能记在 `upto` 后面：上一次留的尾巴又压一回），只编到 `upto`。
        let mut body = Body::new(conn, session, session.len());
        body.seen = upto.max(body.from);
        body.last = Some(literal(instruction));
        if isolated {
            body.isolated = Some(texts::isolated(
                &conn.model,
                conn.temperature,
                conn.effort(),
                conn.compat.toggle.as_ref(),
                conn.max_output
                    .map(|limit| (crate::turn::conn::limit_field(&conn.base), limit)),
            ));
        }
        body
    }

    /// 截短重试的摘要请求（`compact/summary.rs`）：第 `cut` 行以前的不编；没有摘要那一块的，`truncated` 当人这一边的头一块。
    /// 截掉了最前面的消息的，后面的思考块的签名都对不上了，一个都不回传（CT-7a1）。
    pub(super) fn cut_at(mut self, cut: usize, truncated: Option<Vec<u8>>) -> Self {
        self.replay.1 |= cut > self.from;
        self.from = self.from.max(cut);
        self.lead = self.lead.take().or(truncated);
        self
    }

    /// 读第 `i` 行进 `buf`：已经在里面的不再读。
    fn load(&mut self, i: usize) -> io::Result<()> {
        if self.loaded != Some(i) {
            self.loaded = None;
            self.session.read(i, &mut self.buf)?;
            self.loaded = Some(i);
        }
        Ok(())
    }

    /// 排这一次请求的先后（[`Planner`]）：先把长度缓存补到 `seen`（每一行是什么、哪几条回答是晚到的都记在那里，排的时候不读
    /// 日志）。
    fn planner(&mut self) -> io::Result<Planner<'a>> {
        drop(fill_lens(
            self.conn,
            self.session,
            self.seen,
            &mut self.buf,
        )?);
        self.loaded = None;
        Ok(Planner::new(
            self.conn,
            self.from..self.seen,
            self.skips.clone(),
            self.lead.is_some(),
            self.last.is_some(),
            self.facts.as_ref().map(|f| (f.0, f.1)),
        ))
    }

    /// 写人这一边并成一条的那几块（`self.run`，带前面的逗号），写完清空。
    fn human(&mut self, out: &mut dyn Write) -> io::Result<()> {
        out.write_all(b",")?;
        let run = std::mem::take(&mut self.run);
        let done = self.human_run(&run, out);
        self.run = run;
        self.run.clear();
        done
    }

    fn human_run(&mut self, run: &[Part], out: &mut dyn Write) -> io::Result<()> {
        let media = self.conn.media(self.counting);
        let mut users = run.iter().filter_map(|p| match p {
            Part::User(i) => Some(*i),
            _ => None,
        });
        let (first, more) = (users.next(), users.next().is_some());
        // 只有一句话（前后最多接摘要那一块、指令）：照它自己的拼法写（长度缓存照的就是它），不另分配。
        if let Some(only) = first.filter(|_| {
            !more
                && run
                    .iter()
                    .all(|p| matches!(p, Part::User(_) | Part::Lead | Part::Last))
        }) {
            self.load(only)?;
            let before = self.lead.as_deref().filter(|_| run[0] == Part::Lead);
            let after = self
                .last
                .as_deref()
                .filter(|_| run.last() == Some(&Part::Last));
            record::openai_chat_around(&self.buf, before, after, &media, out)?;
            return Ok(());
        }
        let mut lines: Vec<Vec<u8>> = Vec::new();
        for p in run {
            if let Part::User(i) = p {
                let mut line = Vec::new();
                self.session.read(*i, &mut line)?;
                lines.push(line);
            }
        }
        let ended: Vec<Vec<u8>> = run
            .iter()
            .filter_map(|p| match p {
                Part::Ended(i) => Some(plan::ended_text(self.conn, *i)),
                Part::Opened(i, _) => Some(self.opened(*i)),
                _ => None,
            })
            .collect();
        let empty: &[u8] = br#""""#;
        let (mut lines_at, mut ended_at) = (lines.iter(), ended.iter());
        let parts: Vec<record::chat::Part<'_>> = run
            .iter()
            .filter_map(|p| match p {
                Part::Lead => Some(record::chat::Part::Text(
                    self.lead.as_deref().unwrap_or(empty),
                )),
                Part::Last => Some(record::chat::Part::Text(
                    self.last.as_deref().unwrap_or(empty),
                )),
                Part::Ended(_) | Part::Opened(..) => {
                    ended_at.next().map(|t| record::chat::Part::Text(t))
                }
                Part::Facts(_) => self.facts.as_ref().map(|f| record::chat::Part::Text(&f.2)),
                Part::User(_) => lines_at.next().map(|l| record::chat::Part::Said(l)),
                Part::Model(_) | Part::Missing(_) => None,
            })
            .collect();
        record::chat::group(&parts, &media, out)
    }

    /// 一串工具结果后面挪出来的图（OpenAI Chat，[`record::chat::moved`]）：`lines` 是这一串里带着图的几行；模型看不了图的、没有
    /// 的什么都不写。写的带前面的逗号。
    fn moved(&mut self, lines: &mut Vec<usize>, out: &mut dyn Write) -> io::Result<()> {
        let media = self.conn.media(self.counting);
        if lines.is_empty() || !media.sees {
            lines.clear();
            return Ok(());
        }
        let mut images = Vec::new();
        for i in lines.drain(..) {
            let mut line = Vec::new();
            self.session.read(i, &mut line)?;
            images.extend(record::tool_images(&line)?);
        }
        out.write_all(b",")?;
        record::chat::moved(&images, &media, out)
    }

    /// 照排好的先后一条条写：回答、工具结果一行一条；人这一边挨着的几块并成一条。
    fn encode(&mut self, out: &mut dyn Write) -> io::Result<()> {
        let bare = opens_bare(self.ends().0);
        out.write_all(self.ends().0)?;
        // 开头没有 system 那一条的（SY-3）：每一条消息前面都带逗号，头一条的那个去掉（[`FirstComma`]）。
        let mut first = FirstComma::over(out, bare);
        let out: &mut dyn Write = &mut first;
        let mut plan = self.planner()?.peekable();
        let mut called = false;
        let mut pictures = Vec::new();
        while let Some(part) = plan.next() {
            if part.is_line() {
                called |= plan::is_result(self.conn, part);
                self.load_part(part)?;
                out.write_all(b",")?;
                record::openai_chat(&self.buf, &self.conn.media(self.counting), out)?;
                if let Part::Model(i) = part
                    && plan::images_at(self.conn, i)
                {
                    pictures.push(i);
                }
                if !plan.peek().is_some_and(|p| plan::is_result(self.conn, *p)) {
                    self.moved(&mut pictures, out)?;
                }
                continue;
            }
            self.run.push(part);
            while let Some(&next) = plan.peek().filter(|p| !p.is_line()) {
                plan.next();
                self.run.push(next);
            }
            self.human(out)?;
        }
        if self.buf.capacity() > 1 << 20 {
            self.buf = Vec::new();
            self.loaded = None;
        }
        let tail = self.ends().1;
        if self.no_tools_but_called(called) && tail.first() == Some(&b']') {
            // 结尾以收起 `messages` 的那个 `]` 开头，空的 `tools` 接在它后面（同 `rebuild` 写工具的位置）。
            out.write_all(b"]")?;
            out.write_all(EMPTY_TOOLS)?;
            return out.write_all(&tail[1..]);
        }
        out.write_all(tail)
    }

    /// 一件工具都没有（无功能的会话）、排进这一次请求的历史里却有工具调用（模型硬调过）的：要补一个空的 `tools`（同旧程序
    /// `openai_chat/wire.rs` 的 `listed`；另两种接口在各自的编码器里照 `called` 补）。隔离式的摘要请求照它自己的结尾。
    fn no_tools_but_called(&self, called: bool) -> bool {
        called && self.isolated.is_none() && &*self.ends.tools == "[]"
    }

    /// 估用量（`estimate.rs`，旧程序内核的数法）：照排好的先后，每一条消息里有几个字节的字，回答、工具结果另带它在日志里的
    /// 行号。人这一边并成一条的几块合起来数（中间接的换行不算，同旧程序在内核的请求上数）。
    pub(super) fn words(&mut self) -> io::Result<Vec<(Option<usize>, u64)>> {
        let plan = self.planner()?;
        let mut out: Vec<(Option<usize>, u64)> = Vec::new();
        let mut run: Option<u64> = None;
        let lens = self.conn.lens.borrow();
        let literal = super::estimate::literal;
        for part in plan {
            let words = match part {
                Part::Model(_) | Part::Missing(_) => {
                    if let Some(sum) = run.take() {
                        out.push((None, sum));
                    }
                    out.push(match part {
                        Part::Model(i) => (Some(i), u64::from(lens.4[i])),
                        _ => (None, literal(&self::literal(plan::NO_RESULT))),
                    });
                    continue;
                }
                Part::User(i) => u64::from(lens.4[i]),
                Part::Lead => self.lead.as_deref().map_or(0, literal),
                Part::Last => self.last.as_deref().map_or(0, literal),
                Part::Ended(i) => literal(&plan::ended_text(self.conn, i)),
                Part::Facts(_) => self.facts.as_ref().map_or(0, |f| literal(&f.2)),
                Part::Opened(i, _) => literal(&self.opened(i)),
            };
            *run.get_or_insert(0) += words;
        }
        if let Some(sum) = run {
            out.push((None, sum));
        }
        Ok(out)
    }

    /// 请求的开头、结尾：隔离式的摘要请求换上的那一份，别的照 [`Conn`] 的。
    fn ends(&self) -> (&[u8], &[u8]) {
        match &self.isolated {
            Some((head, tail)) => (head, tail),
            None => (&self.ends.head, &self.ends.tail),
        }
    }
}

/// 无功能的会话里历史有调用时补在结尾前面的那一截（[`Body::no_tools_but_called`]）。
const EMPTY_TOOLS: &[u8] = br#","tools":[]"#;

/// 读第 `line` 行的记录；读不了、读不懂的是 `None`。
fn read(session: &Session, line: usize) -> Option<Record> {
    let mut buf = Vec::new();
    session.read(line, &mut buf).ok()?;
    Record::parse(&buf, false).ok()
}

impl lm2_net::Body for Body<'_> {
    fn len(&mut self) -> io::Result<u64> {
        self.measured()
    }
    fn write_to(&mut self, out: &mut dyn Write) -> io::Result<()> {
        self.sent(out)
    }
}

impl Body<'_> {
    fn counted(&mut self) -> io::Result<u64> {
        if self.conn.driver != crate::drivers::Driver::Chat {
            let mut c = Counter(0);
            self.generic(true, &mut c)?;
            return Ok(c.0);
        }
        // 照排好的先后数：一行一条的照记着的长度（不读日志），人这一边并起来的几块（少见）当场编一遍数。
        let mut total = (self.ends().0.len() + self.ends().1.len()) as u64;
        let ends_only = total;
        let mut plan = self.planner()?.peekable();
        self.counting = true;
        let mut counted = Ok(());
        let mut called = false;
        let mut pictures = Vec::new();
        while let Some(part) = plan.next() {
            called |= plan::is_result(self.conn, part);
            let single = match part {
                Part::Model(i) => Some(Ok(u64::from(self.conn.lens.borrow().1[i]))),
                Part::Missing(k) => Some(self.missing_len(k)),
                Part::User(i) if plan.peek().is_none_or(|p| p.is_line()) => {
                    Some(Ok(u64::from(self.conn.lens.borrow().1[i])))
                }
                _ => None,
            };
            if let Some(len) = single {
                match len {
                    Ok(len) => total += len,
                    Err(e) => {
                        counted = Err(e);
                        break;
                    }
                }
                if part.is_line() {
                    if let Part::Model(i) = part
                        && plan::images_at(self.conn, i)
                    {
                        pictures.push(i);
                    }
                    let more = plan.peek().is_some_and(|p| plan::is_result(self.conn, *p));
                    if !more && !pictures.is_empty() {
                        let mut c = Counter(0);
                        counted = self.moved(&mut pictures, &mut c);
                        if counted.is_err() {
                            break;
                        }
                        total += c.0;
                    }
                }
                continue;
            }
            self.run.push(part);
            while let Some(&next) = plan.peek().filter(|p| !p.is_line()) {
                plan.next();
                self.run.push(next);
            }
            let mut c = Counter(0);
            counted = self.human(&mut c);
            if counted.is_err() {
                break;
            }
            total += c.0;
        }
        self.counting = false;
        counted?;
        // 开头没有 system 那一条的：头一条消息前面的逗号不写（同 [`Body::encode`]）。每一条消息都以逗号开头，数到了消息就有它。
        if opens_bare(self.ends().0) && total > ends_only {
            total -= 1;
        }
        if self.no_tools_but_called(called) {
            total += EMPTY_TOOLS.len() as u64;
        }
        Ok(total)
    }
    fn written(&mut self, out: &mut dyn Write) -> io::Result<()> {
        if self.conn.driver != crate::drivers::Driver::Chat {
            return self.generic(false, out);
        }
        self.encode(out)
    }
}

mod bare;
use bare::{FirstComma, opens_bare};
mod generic;
mod shape;
pub(super) mod shells;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_limits;

#[cfg(test)]
mod tests_images;
#[cfg(test)]
mod tests_inner;

#[cfg(test)]
mod tests_orphan;
#[cfg(test)]
mod tests_undo;
