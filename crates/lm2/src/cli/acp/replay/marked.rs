//! Android 上重放时补的两样（2026-12-04 帮手五十四，约定「核心经 ACP 补的几样（四续）」第十二、十三节），和现场同形：
//!
//! - 写进会话的回报（后台命令结束、子代理交回、子代理留言、监视的一批行）不再重放成你说的话，照现场 `_litemiyu/session/woke`
//!   的 `causes` 发一条带 `_meta.litemiyu.woke` 的 `user_message_chunk`（怎么认、怎么写在 [`lm2_ui::remote::replayed`]，本机的
//!   单元测试守着）。
//! - `/compact`、`/clear`、自动压缩在日志里那一条的位置补上现场发的那几条（[`notice::replayed`]）。
//!
//! 这一层是薄壳：把交回的交给 `resume.rs` 的 `Replayer`，由它发出去（或者收进分段重放的回答、只读账时丢掉，2026-12-10 帮手
//! 一百三十八）。

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use lm2_core::jobs::{Jobs, Listed};
use lm2_core::record::Record;
use lm2_ui::json::Value;
use lm2_ui::remote::replayed::Marks;

use super::super::compaction::notice;
use super::super::session::Ctx;

/// 一次重放用的：攒着的回报、任务表这一刻列出来的（认标题用）。
pub struct Marked {
    ctx: Arc<Ctx>,
    marks: Marks,
    listed: Vec<Listed>,
}

impl Marked {
    /// 重放会话 `session`（数据目录 `data`，别的会话的名字、父会话照它认）。
    pub fn new(ctx: &Arc<Ctx>, session: &str, data: &Path, jobs: Option<&Jobs>) -> Self {
        Marked {
            ctx: Arc::clone(ctx),
            marks: Marks::default().with_data(Some(data.to_path_buf()), parent(data, session)),
            listed: jobs.map(Jobs::list).unwrap_or_default(),
        }
    }

    /// 重放的是被停下的子代理自己的会话：它停下的原因（[`Marks::stopped`]）。
    pub fn stopped(&mut self, reason: Option<&str>) {
        self.marks.stopped(reason);
    }

    /// 读到（没跳过的）日志第 `line` 行：攒着的一组到头了的交回来先发；这一条是回报的由这里攒起来，交回真（调的一方不再照你说的
    /// 话发）。`turn` 是这一条重放带的轮号，`open` 是读到它以前已经在一轮里。终端界面的字读不出来（编进程序的坏了）的照原来，
    /// 交回假。
    pub fn read(
        &mut self,
        (line, rec): (usize, &Record),
        (turn, open): (Option<u64>, bool),
    ) -> (Option<Value>, bool) {
        let Some(words) = self.ctx.usage.as_deref() else {
            return (None, false);
        };
        let seq = line as u64 + 1;
        self.marks
            .read(words, (seq, rec), (turn, open), &self.listed)
    }

    /// 读一轮的收尾以前：下一条是不是叫醒的一轮的开头（[`Marks::next_opens`]）。
    pub fn next_opens(&mut self, opens: bool) {
        self.marks.next_opens(opens);
    }

    /// 读完了：还攒着的交回来发出去。
    pub fn finish(&mut self) -> Option<Value> {
        self.marks.finish()
    }

    /// 一条循环开着没有的记录：重开会话时补的「已停止」重放成一段系统说明（约定第二十节第七小节，字同终端那一行）。
    pub fn looped(&self, rec: &Record) -> Option<Value> {
        let said =
            (self.ctx.usage.as_deref()).and_then(|w| lm2_ui::remote::looping::closed(w, rec))?;
        let mut update = super::super::wire::chunk("agent_message_chunk", &said);
        super::super::rpc::put(&mut update, "_meta", notice::slash("loop", "closed", None));
        Some(update)
    }

    /// 一条压缩、清空的记录：交回现场发的那几条（结果那一句照核心起来时的语言，同现场）。
    pub fn compacted(&self, rec: &Record) -> Vec<Value> {
        let on = self.ctx.compaction.load(Ordering::SeqCst);
        let words = &self.ctx.words;
        let (before, after) = (rec.before.to_string(), rec.after.to_string());
        let said = |compacted: bool| match compacted {
            true => words.say("acp.compacted", &[("before", &before), ("after", &after)]),
            false => words.get("acp.cleared").to_owned(),
        };
        let mut id = notice::fresh_id;
        let sizes = (rec.before, rec.after);
        notice::replayed(&rec.trigger, sizes, on, &mut id, &said)
    }
}

/// 会话 `session` 的父会话（`meta.json` 的 `parent`；主会话、读不了的是 `None`）：重放子代理的会话时，父会话交代的、发来的话照原来的样子。
fn parent(data: &Path, session: &str) -> Option<String> {
    let path = lm2_core::store::root(data).join(session).join("meta.json");
    let meta: lm2_ui::json::Value =
        lm2_ui::json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    meta["parent"]
        .as_str()
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
}
