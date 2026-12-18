//! Android 上的重放（2026-12-04 帮手六十）：同 `replay.rs` 开头说的，另能接着读。`session/load` 照它从头读到尾；切进去看子代理
//! （约定第十五节，`children/agents/view.rs`）也照它：先从头读到这一刻，之后子代理每发一次请求、每一轮结束再接着读新写的几行。
//! 接着读时回答、工具结果现场已经流着报过了（`streamed` 是假的）：只记账（还没出结果的调用、轮号、用量明细），不再报；你说的话、
//! 回报、压缩、一轮收尾的 `usage_update` 照重放报。
//!
//! 一行怎么报同原来的 `Owner::replay`（Android 那一份搬到这里，电脑上的那一份留在 `replay.rs`、一字不动）。
//!
//! 分段重放（主线 PG-1，2026-12-10 帮手一百三十八）也照它读（`pages/resumed.rs`）：报出的每一条交给 [`Sink`]（发给编辑器、收进
//! `_litemiyu/session/history` 的回答、只读账不报），分段时每一条带上它那一轮的轮号（[`Replayer::row`]）。轮号照主线
//! `lm2_core::record::turns` 认（[`Opener`]，同每轮起点小表、撤回），不另数一遍。

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use lm2_core::jobs::Jobs;
use lm2_core::record::Record;
use lm2_core::record::read::Kind;
use lm2_core::store::Log;
use lm2_ui::json::Value;
use lm2_ui::remote::replayed;
use lm2_ui::remote::undo::Opener;
use lm2_ui::remote::usage::Book;

use super::super::rpc::{obj, put};
use super::super::session::Ctx;
use super::super::wire::{call_id, chunk, tool_call, tool_done};
use super::{marked, shown, timed};

/// 报出的一条交给谁。
pub enum Sink {
    /// 照通知发给编辑器（`session/load` 的重放、切进去看子代理）。
    Sent,
    /// 收进回答（`_litemiyu/session/history`）。
    Kept(Vec<Value>),
    /// 只记账、不报（分段重放读这一段前面的那些行：账、认回报的标题、攒着的回报照整份重放读到这里的样子）。
    Quiet,
}

/// 读到哪了、读的时候攒着的。
pub struct Replayer {
    ctx: Arc<Ctx>,
    session: String,
    cwd: PathBuf,
    blobs: PathBuf,
    /// 下一行从第几行读。
    pub next: usize,
    /// 回答里开了、还没见到结果的调用：报给编辑器的编号、工具名、参数原文、模型起的编号。
    calls: Vec<(String, String, String, String)>,
    buf: Vec<u8>,
    /// 这时在读的那一轮的轮号（[`Opener`] 认的）。
    opener: Option<u64>,
    turns: Opener,
    /// 报出去的调用开始的时刻（收尾的那一条照它算用时）。
    starts: Vec<(String, Option<u64>)>,
    /// 下一条结果的那一步开始跑的时刻（[`timed::ran`]）：回答落盘的那一刻，之后是同一次回答里上一条调用做完的那一刻（核心照回答
    /// 里的先后一条条跑，`lm2_core::turn` 的 `step::one`）。
    ran: Option<u64>,
    marks: marked::Marked,
    /// 报出的交给谁（新起的照通知发）。
    pub sink: Sink,
    /// 分段重放时这时读的那一轮的轮号：报出的每一条带上它（`_meta.litemiyu.turn`；`usage_update` 不带，那一格是这一轮的明细）。
    pub row: Option<u64>,
    /// 现场给内层调用编号用的行（[`Replayer::inner`]）：一轮里的（这一轮开头那一行，发过请求的是最近一次请求带上的行数），
    /// 闲着时连着的一批里头一条的行。
    lines_at: (Option<usize>, Option<usize>),
}

impl Replayer {
    /// 照会话 `session` 的编号报（工作目录 `cwd`、数据目录 `data`；`jobs` 是它的任务表，认回报的标题用），从第 `from` 行读起。
    pub fn new(
        ctx: &Arc<Ctx>,
        session: &str,
        (cwd, data): (&std::path::Path, &std::path::Path),
        jobs: Option<&Jobs>,
        from: usize,
    ) -> Replayer {
        Replayer {
            ctx: Arc::clone(ctx),
            session: session.to_owned(),
            cwd: cwd.to_path_buf(),
            blobs: data.join("blobs"),
            next: from,
            calls: Vec::new(),
            buf: Vec::new(),
            opener: None,
            turns: Opener::default(),
            starts: Vec::new(),
            ran: None,
            marks: marked::Marked::new(ctx, session, data, jobs),
            sink: Sink::Sent,
            row: None,
            lines_at: (None, None),
        }
    }

    /// 重放的是被停下的子代理自己的会话：它停下的原因（`agents/view`，帮手一百一十四）。
    pub fn stopped(&mut self, reason: Option<&str>) {
        self.marks.stopped(reason);
    }

    /// 还没出结果的调用里有没有报给编辑器的编号 `id` 的，有的交回工具名、参数原文。
    pub fn open_call(&self, id: &str) -> Option<(&str, &str)> {
        let c = self.calls.iter().find(|c| c.0 == id)?;
        Some((&c.1, &c.2))
    }

    /// 还没出结果的调用报给编辑器的编号。
    pub fn open_ids(&self) -> impl Iterator<Item = &str> {
        self.calls.iter().map(|c| c.0.as_str())
    }

    /// 报一条：分段的带上这一轮的轮号，交给 [`Replayer::sink`]。
    fn emit(&mut self, mut update: Value) {
        if let Some(turn) = self.row
            && update["sessionUpdate"].as_str() != Some("usage_update")
        {
            super::super::pages::tagged(&mut update, turn);
        }
        match &mut self.sink {
            Sink::Sent => self.ctx.rpc.update(&self.session, update),
            Sink::Kept(out) => out.push(update),
            Sink::Quiet => {}
        }
    }

    /// 只记账、不报的时候（[`Sink::Quiet`]）。
    fn quiet(&self) -> bool {
        matches!(self.sink, Sink::Quiet)
    }

    /// 读到第 `upto` 行（不含）：同 [`Replayer::lines`]，报的话最后把攒着的回报发出去（读到这一刻为止的收尾）。
    pub fn read(
        &mut self,
        log: &Log,
        upto: usize,
        (report, streamed): (bool, bool),
        book: Option<&RefCell<Book>>,
    ) {
        self.lines(log, upto, (report, streamed), book);
        if report {
            self.flush();
        }
    }

    /// 攒着的回报发出去。
    pub fn flush(&mut self) {
        if let Some(update) = self.marks.finish() {
            self.emit(update);
        }
    }

    /// 读到第 `upto` 行（不含），攒着的回报不收尾（分段重放一段段接着读）。`report` 假的只为记账（`session/resume`）；`streamed`
    /// 假的回答、工具结果不报（见开头）。
    pub fn lines(
        &mut self,
        log: &Log,
        upto: usize,
        (report, streamed): (bool, bool),
        book: Option<&RefCell<Book>>,
    ) {
        for i in self.next..upto {
            if log.read(i, &mut self.buf).is_err() {
                continue;
            }
            // 撤回跳过的行不报，花掉的照样记进用量明细的账（撤回不退钱，[`Book::skipped`]）。
            if log.skipped(i) {
                if let (Some(book), Ok(rec)) = (book, Record::parse(&self.buf, true)) {
                    book.borrow_mut().skipped(&rec);
                }
                continue;
            }
            // 只记账时工具的结果不读输出（日志里最大的那几行）：账、认标题都不看它（`lean.rs`、`jobs.rs` 的 `Scan`）。
            let light = !report || (self.quiet() && self.buf.starts_with(br#"{"k":"tool""#));
            let Ok(mut rec) = Record::parse(&self.buf, light) else {
                continue;
            };
            // 一行特别长的（大的命令输出）读完了不留着那一大块。
            if self.buf.capacity() > 256 * 1024 {
                self.buf = Vec::new();
            }
            self.line(log, i, &mut rec, (report, streamed), book);
        }
        self.next = self.next.max(upto);
    }

    /// 读第 `i` 行。
    fn line(
        &mut self,
        log: &Log,
        i: usize,
        rec: &mut Record,
        (report, streamed): (bool, bool),
        book: Option<&RefCell<Book>>,
    ) {
        // 用量明细的账读完把这一行原样还回来（`Book::read`），下面照旧拿它报。
        let turn = book.and_then(|b| b.borrow_mut().read(i, rec, !report));
        // 出错结束的一轮：明细里带上出错的原因（同现场 `session/prompt` 回的错误，2026-12-05 帮手七十二）。
        let turn = turn.map(|t| self.errored(rec, t));
        let open = self.opener.is_some();
        self.opener = self.turns.read(i, rec);
        self.track(i, rec, !open && self.opener.is_some());
        // 一轮的收尾：看一眼下一条是不是叫醒的一轮开头（这一轮里没被带上的回报是不是开它的那几条，`replayed.rs`）。看到日志的
        // 末尾为止，不管这一次读到哪（分段重放一段的末尾那一行也同整份重放看到下一条）。
        if report && rec.kind == Kind::End {
            self.marks
                .next_opens(replayed::opens_woke(log, i + 1, log.len()));
        }
        let marked = if report {
            let (sent, taken) = self.marks.read((i, rec), (self.opener, open));
            if let Some(update) = sent {
                self.emit(update);
            }
            taken
        } else {
            false
        };
        let quiet = self.quiet();
        match rec.kind {
            _ if !report => {}
            Kind::User if marked => {}
            Kind::Compact if !quiet => {
                for update in self.marks.compacted(rec) {
                    self.emit(update);
                }
            }
            Kind::Loop if !quiet => {
                if let Some(update) = self.marks.looped(rec) {
                    self.emit(update);
                }
            }
            Kind::User if !quiet => self.user(rec),
            Kind::Tool => self.done(rec, streamed),
            Kind::Inner => self.inner(i, rec, streamed),
            _ => {}
        }
        if report && rec.kind == Kind::Assistant {
            self.answer(i, rec, streamed);
        }
        if let (Some(book), Some(turn), true, false) = (book, turn, report, quiet) {
            let update = book.borrow().update(Some(turn));
            self.emit(update);
        }
    }

    /// 工具的结果：照开它的那次调用报（只记账的不报）。
    fn done(&mut self, rec: &Record, streamed: bool) {
        let at = self.calls.iter().position(|c| c.3 == rec.id);
        let (id, name, args, _) = at.map_or_else(
            || {
                (
                    rec.id.clone(),
                    rec.name.clone(),
                    String::new(),
                    String::new(),
                )
            },
            |at| self.calls.remove(at),
        );
        let started = self.starts.iter().position(|s| s.0 == id);
        let started = started.and_then(|at| self.starts.remove(at).1);
        // 这一步真跑的起止：开它的那次回答里的调用才算（找不到的没有开始跑的时刻）。
        let ran = at.and(self.ran);
        if at.is_some() {
            self.ran = rec.at;
        }
        if streamed && !self.quiet() {
            let done = tool_done(&self.cwd, (&id, &name, &args), rec.ok, &rec.output);
            // 发话的那一步同现场带上发给了谁（第十七节第五条，2026-12-05 帮手八十六：原来只有现场带）。
            let done = super::super::session::peers::tagged(&self.session, (&name, &args), done);
            let done = timed::ran(done, ran, rec.at);
            self.emit(timed::stamped(done, started, rec.at));
        }
    }

    /// 记下现场给内层调用编号用的行（`wire.rs`：一轮里照 `Wire` 的 `line`，闲着时照 `Idle` 的 `line`）：`opened` 是这一行开了一轮。
    fn track(&mut self, i: usize, rec: &Record, opened: bool) {
        let (turn, idle) = &mut self.lines_at;
        if rec.kind == Kind::Inner {
            if turn.is_none() && idle.is_none() {
                *idle = Some(i);
            }
            return;
        }
        *idle = None;
        if opened {
            *turn = Some(i);
        }
        match rec.kind {
            Kind::Assistant => *turn = rec.timing.as_ref().map(|t| t.seen as usize).or(*turn),
            Kind::End => *turn = None,
            _ => {}
        }
    }

    /// 经通道办的一次内层调用（CT-5，`k:"inner"`）：同现场（`wire.rs` 的 `started`、`done`）报一张 `tool_call` 和它的
    /// `tool_call_update`，不带时刻（现场也不带）。编号的行同现场：外层调用还没出结果的（前台的命令）是那次回答的行，别的（后台的
    /// 命令）照现场那时的行（[`Replayer::track`]）。结果是空的照给人看的那一句，发话的带上发给了谁。只记账的、接着读的不报。
    fn inner(&mut self, i: usize, rec: &Record, streamed: bool) {
        if !streamed || self.quiet() {
            return;
        }
        let open = self.calls.iter().find(|c| c.3 == rec.parent);
        let line = open
            .and_then(|c| c.0.split_once('/'))
            .map(|(l, _)| l.to_owned());
        let id = match line {
            Some(line) => format!("{line}/{}", rec.id),
            None => call_id(self.lines_at.0.or(self.lines_at.1).unwrap_or(i), &rec.id),
        };
        let (name, args) = (rec.name.as_str(), rec.args.as_str());
        // 补丁里的相对路径照调用时的目录补全（CT-9d）；没记的照会话的工作目录。
        let there = std::path::Path::new(&rec.cwd);
        let here = if there.is_absolute() {
            there
        } else {
            &self.cwd
        };
        let update = tool_call(&self.ctx.human, here, (&id, name, args));
        self.emit(update);
        let summary = (rec.said.as_ref())
            .and_then(|s| {
                let fields: Vec<(&str, &str)> = (s.fields.iter())
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                self.ctx.human.summary_of(&s.key, s.one, &fields)
            })
            .unwrap_or_default();
        let text = if rec.output.is_empty() {
            &summary
        } else {
            &rec.output
        };
        let done = tool_done(&self.cwd, (&id, name, args), rec.ok, text);
        let done = super::super::session::peers::tagged(&self.session, (name, args), done);
        self.emit(done);
    }

    /// 一次回答：思考、回答的字、开了的调用（只记账的只记下调用）。
    fn answer(&mut self, i: usize, rec: &mut Record, streamed: bool) {
        let emit = streamed && !self.quiet();
        if emit && !rec.reasoning.is_empty() {
            let thought = chunk("agent_thought_chunk", &rec.reasoning);
            let span = timed::thought(rec);
            let thought = timed::stamped(thought, span.map(|s| s.0), span.map(|s| s.1));
            self.emit(thought);
        }
        if emit && !rec.text.is_empty() {
            self.emit(chunk("agent_message_chunk", &rec.text));
        }
        // 头一条调用从回答落盘的那一刻开始跑（[`Replayer::done`]）。
        self.ran = if rec.calls.is_empty() { None } else { rec.at };
        // 每次调用开始写的时刻（第几次调用是第 2 + 几块）。
        let mut began = (2u64..)
            .zip(&rec.calls)
            .map(|(block, _)| timed::span(rec, block).map(|s| s.0))
            .collect::<Vec<_>>()
            .into_iter();
        for call in std::mem::take(&mut rec.calls) {
            let id = call_id(i, &call.id);
            let started = began.next().flatten();
            if emit {
                let update = tool_call(&self.ctx.human, &self.cwd, (&id, &call.name, &call.args));
                self.emit(timed::stamped(update, started, None));
            }
            self.starts.push((id.clone(), started));
            self.calls.push((id, call.name, call.args, call.id));
        }
    }

    /// 出错结束的那一轮（`end` 记了 `error`）的明细 `turn` 另带 `error`：`message` 照现场 `session/prompt` 回的错误那一句，
    /// `data.class` 是出错的分类。别的原样交回。
    fn errored(&self, rec: &Record, mut turn: Value) -> Value {
        if rec.kind != Kind::End || rec.reason != "error" {
            return turn;
        }
        let words = &self.ctx.words;
        let (class, message) =
            super::super::session::answers::replayed_failure(words, &rec.class, &rec.error);
        let error = obj([
            ("message", message.into()),
            ("data", obj([("class", class.into())])),
        ]);
        put(&mut turn, "error", error);
        turn
    }

    /// 你说的话（连同附的图），带上这一轮的轮号。
    fn user(&mut self, rec: &Record) {
        // 人敲 `/loop` 开的那一次照人敲的那一行（同终端）。
        let said = match &rec.shell {
            Some(shell) => shell.command.as_str(),
            None => rec.typed.as_deref().unwrap_or(&rec.text),
        };
        let opener = self.opener;
        let tagged = |mut update: Value| {
            if let Some(turn) = opener {
                super::super::pages::tagged(&mut update, turn);
            }
            update
        };
        if !said.is_empty() {
            self.emit(tagged(chunk("user_message_chunk", said)));
        }
        for image in &rec.images {
            if let Some(content) = shown(&self.blobs, image) {
                let mut update = obj([("sessionUpdate", "user_message_chunk".into())]);
                put(&mut update, "content", content);
                self.emit(tagged(update));
            }
        }
    }

    /// 日志读完了（会话载入、子代理不在跑时切进去）：读完还在进行的那一轮照打断收尾（同全屏界面打开旧会话），报它的明细。
    pub fn finish(&mut self, report: bool, book: Option<&RefCell<Book>>) {
        if let Some(book) = book {
            let turn = book.borrow_mut().replayed();
            if let (Some(turn), true) = (turn, report) {
                let update = book.borrow().update(Some(turn));
                self.emit(update);
            }
        }
    }
}

/// 照会话日志 `log` 从头报到尾（`session/load`）。
pub fn whole(at: &mut Replayer, log: &Log, report: bool, book: Option<&RefCell<Book>>) {
    at.read(log, log.len(), (report, true), book);
    at.finish(report, book);
}
