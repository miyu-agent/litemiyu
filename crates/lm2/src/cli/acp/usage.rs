//! 用量明细（手机应用的约定「用量明细」，2026-12-03 帮手十九）：`usage_update` 另带 `_meta.litemiyu.session`（每一条）、
//! `_meta.litemiyu.turn`（一轮结束时那一条），`initialize` 声明 `_meta.litemiyu.usage = 1`。数和字都由 `lm2_ui::remote::usage`
//! 照终端界面的那一份算、写（本机的单元测试守着它和终端逐段相同）；这里是薄壳：把回合的事、读到的日志交给它，把它交回的
//! 接在 `usage_update` 上。
//!
//! 只有 Android 的程序编它（`mod.rs` 里 `cfg(target_os = "android")`）：电脑上的 ACP 不声明、不带这些（端到端测试守着）。

use std::cell::RefCell;

use lm2_core::turn;
use lm2_ui::json::Value;
use lm2_ui::remote::usage::Book;

use super::rpc::{Rpc, obj, put};
use super::session::{Ctx, Owner};

/// 约定的版本：`agentCapabilities._meta.litemiyu.usage`。
pub const VERSION: u64 = 1;

/// 握手的能力里加上 `_meta.litemiyu.usage`（已经有 `_meta.litemiyu` 的接在里面）。
pub fn declared(capabilities: &mut Value) {
    if capabilities["_meta"]["litemiyu"].is_null() {
        put(capabilities, "_meta", obj([("litemiyu", obj([]))]));
    }
    put(
        &mut capabilities["_meta"]["litemiyu"],
        "usage",
        VERSION.into(),
    );
}

/// 一个会话的账：照这个会话这时的模型（价格、窗口、压缩线）起一份，读日志、算子代理时照配置在 `paths` 下的价格给每一条记的模型
/// 取价（SU-1）；读不了终端的字（安装坏了）的没有。
pub fn book(
    ctx: &Ctx,
    (conn, paths): (&turn::Conn, &lm2_core::setup::Paths),
    reference: &str,
) -> Option<RefCell<Book>> {
    super::pages::resumed::fresh_book(
        ctx,
        conn.price.clone(),
        limits(conn),
        reference,
        Some(paths),
    )
}

/// 窗口、压缩线（token）。
pub fn limits(conn: &turn::Conn) -> (Option<u64>, Option<u64>) {
    (conn.window, turn::compact::line(conn))
}

/// `usage_update` 接上 `_meta.litemiyu`：`session` 每一条都带，`turn` 有的带（[`Book::meta`]）。
pub fn meta(update: &mut Value, book: &Book, turn: Option<Value>) {
    put(update, "_meta", book.meta(turn));
}

/// 窗口不知道的照样报（2026-12-03 帮手二十七）：规范要 `size`（必填的非负整数），给 0；`_meta.litemiyu.session.context.window`
/// 是 `null`，应用照它看出窗口不知道。电脑上的 ACP 照旧不报。
pub fn size(window: Option<u64>) -> u64 {
    window.unwrap_or(0)
}

/// 回合里报的那一条（上下文照账里记的这时装了多少；窗口不知道的 `size` 给 0，同 `Owner::usage`；[`Book::update`]，读旧日志时
/// `replay/resume.rs` 也照它报）。
pub fn report(rpc: &Rpc, session: &str, book: &Book, turn: Option<Value>) {
    rpc.update(session, book.update(turn));
}

impl Owner {
    /// 一轮结束了：带上这一轮的明细报一条 `usage_update`（派过子代理的先重算它们用掉的）。
    pub(super) fn turn_usage(&mut self, turn: Option<Value>) {
        // 闲下来了：订着等这个会话的各回一封「空了」（`session/peers.rs`）。
        self.peers_idle();
        // 闲下来了：循环欠着的补交、AI 没定下一次的定在 25 分钟后（`session/looping.rs`）。
        self.loop_settled();
        if let Some(book) = &self.book {
            let mut book = book.borrow_mut();
            if book.has_children() {
                book.children(&self.paths.data, self.session.log());
            }
        }
        self.turn = turn;
        self.usage();
    }

    /// 把日志重放给编辑器（`report` 的报，同 `replay`），每一轮结束的地方报一条带这一轮明细的 `usage_update`。`fresh` 的
    /// （开会话时）照日志从头记这个会话的账，再照日志算一次子代理用掉的（同终端重开会话）；不然（已经开着的再载入一次）另起
    /// 一份账只为报，这个会话的账不动。
    pub(super) fn replay_metered(&mut self, fresh: bool, report: bool) {
        let book = book(&self.ctx, (&self.conn, &self.paths), &self.model);
        let run = |book: Option<&RefCell<Book>>| self.replay(report, book);
        run(book.as_ref());
        if !fresh {
            return;
        }
        if let Some(book) = &book {
            book.borrow_mut()
                .children(&self.paths.data, self.session.log());
        }
        self.book = book;
    }

    /// 换了模型：以后照新的价格、窗口、压缩线。
    pub(super) fn repriced(&mut self) {
        if let Some(book) = &self.book {
            let (price, limits) = (self.conn.price.clone(), limits(&self.conn));
            book.borrow_mut().reprice(price, limits, &self.model);
        }
        // 分段重放取一段时照新的起账（`pages/resumed.rs`）。
        if self.ctx.rpc.kit(&self.id).is_some() {
            self.keep_kit();
        }
    }
}

/// 回合交来的事交给账；刚开始压缩的报一条 `state` 是 `compacting` 的。派了子代理的记下（一轮结束时重算它们用掉的）。
pub fn event(
    rpc: &Rpc,
    session: &str,
    (book, reference): (Option<&RefCell<Book>>, &str),
    e: &turn::Event<'_>,
) {
    let Some(book) = book else {
        return;
    };
    let mut book = book.borrow_mut();
    if let turn::Event::StepDone {
        said: Some(said), ..
    } = e
        && said.key == "agent/started"
    {
        book.spawned();
    }
    if book.event(e, reference) {
        report(rpc, session, &book, None);
    }
}
