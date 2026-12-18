//! Android 上的分段重放（2026-12-10 帮手一百三十八，主线 PG-1 约定第八节）：一段照 Android 的整份重放的读法报
//! （`replay/resume.rs` 的 `Replayer`：图报成 `resource_link`、思考和工具带时刻、回报重放成叫醒那一行、压缩和清空照现场、
//! 每一轮收尾报一条带明细的 `usage_update`），不照主线的 `Lines`。轮的范围、轮号同主线（每轮起点小表），报出来的每一条和整份
//! 重放里同一段的那几条一样，只是多带 `_meta.litemiyu.turn`（`usage_update` 不带：它的 `_meta.litemiyu.turn` 本来就是这一轮的
//! 明细，约定「用量明细」）。
//!
//! 一段里的东西和这一段前面的日志有关：用量明细的累计、压缩了几次，回报的标题照派它的那一步认（可能在很早的一轮里），一轮里
//! 没被带上的回报在下一轮（叫醒的一轮）开头才发。所以先从日志开头只记账地读到这一段前面（不报、工具的结果不读输出），再一轮
//! 一轮读、报：同一个 `Replayer` 从头读到尾，报出来的就是整份重放的那几条（单元测试守着）。代价是取更早的一段时要把它前面的
//! 日志再读一遍（只记账）。
//!
//! 只在 Android 的程序里编。单元测试（`resumed/tests.rs`）也只在编 Android 的测试时编，在模拟器上跑：`lm2_ui::remote` 只在
//! Android 上编（不加 cargo feature），电脑上 `lm2` 的测试拿不到它。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lm2_core::jobs::Jobs;
use lm2_core::setup::{Paths, Price};
use lm2_ui::json::Value;
use lm2_ui::remote::usage::Book;

use super::super::replay::resume::{Replayer, Sink};
use super::super::rpc::obj;
use super::super::session::{Ctx, State, state};
use super::{Pages, Picked, Refused, Want, want};

#[cfg(test)]
mod tests;

/// 照 Android 的读法重放一段要的、会话这时的样子（会话线程上记下，换了模型时重记；同每轮起点小表一起放在 `Rpc` 里）：主线程上
/// 取一段时照它起账、认回报的标题。
pub struct Kit {
    pub session: String,
    pub data: PathBuf,
    pub jobs: Option<Arc<Jobs>>,
    /// 价格、窗口和压缩线、模型（起用量明细的账，同 `usage::book`）。
    pub price: Option<Price>,
    pub limits: (Option<u64>, Option<u64>),
    pub model: String,
    /// 配置在哪（账照每一条记的模型取价，SU-1）；单元测试里没有。
    pub paths: Option<Paths>,
    /// 会话在不在答一句（在答的，取到末尾的一段不照「读完了」收尾：那一轮还在流式）。
    pub state: Arc<Mutex<State>>,
}

/// 一份新账（`usage::book` 也照它起）：照 `price` 算金额，窗口、压缩线 `limits`，模型 `model`；给了 `paths` 的读日志、算子代理时
/// 照每一条记的模型取价（SU-1，同终端重开会话）。读不了终端的字的没有。
pub fn fresh_book(
    ctx: &Ctx,
    price: Option<Price>,
    limits: (Option<u64>, Option<u64>),
    model: &str,
    paths: Option<&Paths>,
) -> Option<RefCell<Book>> {
    let words = ctx.usage.clone()?;
    let mut book = Book::new(words, price.clone(), limits);
    book.reprice(price, limits, model);
    if let Some(paths) = paths {
        book.priced_by(paths.clone());
    }
    Some(RefCell::new(book))
}

impl Pages {
    /// 载入时重放最近的一段（`want` 要的）：报的发给编辑器，`book` 记这一次读到的账；交回回答里 `_meta.litemiyu.history` 那一格。
    pub fn latest_resumed(
        &self,
        (ctx, kit): (&Arc<Ctx>, Option<Arc<Kit>>),
        cwd: &Path,
        want: Want,
        book: Option<&RefCell<Book>>,
    ) -> Value {
        let picked = {
            let table = self.caught_up();
            let end = table.starts().len();
            self.backward(&table, end, want)
        };
        self.resumed((ctx, kit), cwd, &picked, (Sink::Sent, true), book);
        obj([
            ("before", picked.before.into()),
            ("more", picked.more.into()),
        ])
    }

    /// `_litemiyu/session/history`（同电脑上的 `Pages::history`，照 Android 的读法报）：交回回答的 `result`。
    pub fn history_resumed(
        &self,
        (ctx, kit): (&Arc<Ctx>, Option<Arc<Kit>>),
        cwd: &Path,
        params: &Value,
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
        let book = kit
            .as_ref()
            .and_then(|k| fresh_book(ctx, k.price.clone(), k.limits, &k.model, k.paths.as_ref()));
        // 取到了末尾、会话闲着的：照整份重放读完了那样收尾（攒着的回报发出去、没收尾的那一轮照打断报明细）。
        let busy = kit.as_ref().is_some_and(|k| state(&k.state).busy);
        let end = !picked.more_after && !busy;
        let sink = (Sink::Kept(Vec::new()), end);
        let updates = self.resumed((ctx, kit), cwd, &picked, sink, book.as_ref());
        Ok(obj([
            ("updates", Value::Array(updates)),
            ("before", picked.before.into()),
            ("after", picked.after.into()),
            ("more", picked.more.into()),
            ("moreAfter", picked.more_after.into()),
        ]))
    }

    /// 照选好的一段报（见开头）：只记账地读到这一段前面，再一轮一轮读、报，每一条带上它那一轮的轮号；`end` 的照整份重放读完了
    /// 那样收尾。报的交给 `sink`，交回收进来的（[`Sink::Kept`]）。没记下 [`Kit`] 的什么都不报。
    fn resumed(
        &self,
        (ctx, kit): (&Arc<Ctx>, Option<Arc<Kit>>),
        cwd: &Path,
        picked: &Picked,
        (sink, end): (Sink, bool),
        book: Option<&RefCell<Book>>,
    ) -> Vec<Value> {
        let (Some(kit), Some(&(_, first, _))) = (kit, picked.rows.first()) else {
            return Vec::new();
        };
        let log = &self.log;
        let mut rep = Replayer::new(ctx, &kit.session, (cwd, &kit.data), kit.jobs.as_deref(), 0);
        rep.sink = Sink::Quiet;
        rep.lines(log, first, (true, true), book);
        rep.sink = sink;
        for &(turn, _, to) in &picked.rows {
            rep.row = Some(turn);
            rep.lines(log, to, (true, true), book);
        }
        if end {
            rep.flush();
            rep.finish(true, book);
        }
        match rep.sink {
            Sink::Kept(out) => out,
            Sink::Sent | Sink::Quiet => Vec::new(),
        }
    }
}

impl super::super::session::Owner {
    /// 照这时的样子记下 [`Kit`]（载入、取一段、换了模型时）。
    pub(in crate::cli::acp) fn keep_kit(&self) {
        let kit = Kit {
            session: self.id.clone(),
            data: self.paths.data.clone(),
            jobs: self.session.jobs().cloned(),
            price: self.conn.price.clone(),
            limits: super::super::usage::limits(&self.conn),
            model: self.model.clone(),
            paths: Some(self.paths.clone()),
            state: Arc::clone(&self.state),
        };
        self.ctx.rpc.set_kit(&self.id, Some(Arc::new(kit)));
    }

    /// 带 `replay` 载入（同电脑上的 `serve.rs` 的 `latest`，照 Android 的读法报）：每轮起点小表没建的照日志建，以后现场更新带
    /// 轮号，重放最近一段；交回回答里 `_meta.litemiyu.history` 那一格。`fresh` 的是开会话时：这一次读到的账留作会话的用量明细的
    /// 账，再照日志算一次子代理用掉的（同整份重放的 `replay_metered`）。
    pub(in crate::cli::acp) fn latest_metered(&mut self, want: Want, fresh: bool) -> Value {
        let ctx = Arc::clone(&self.ctx);
        let pages = match ctx.rpc.pages(&self.id) {
            Some(pages) => pages,
            None => {
                let pages = Pages::build(self.session.log(), true);
                ctx.rpc.set_pages(&self.id, Some(Arc::clone(&pages)));
                pages
            }
        };
        self.keep_kit();
        pages.set_live(true);
        self.paged = true;
        let limits = super::super::usage::limits(&self.conn);
        let book = fresh_book(
            &ctx,
            self.conn.price.clone(),
            limits,
            &self.model,
            Some(&self.paths),
        );
        let kit = ctx.rpc.kit(&self.id);
        let history = pages.latest_resumed((&ctx, kit), &self.cwd, want, book.as_ref());
        if fresh {
            if let Some(book) = &book {
                (book.borrow_mut()).children(&self.paths.data, self.session.log());
            }
            self.book = book;
        }
        history
    }
}
