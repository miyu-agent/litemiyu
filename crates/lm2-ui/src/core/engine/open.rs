//! 打开旧会话（阶段 2 块二，T7、T9、T10；旧程序 `core/engine/sessions.rs` 的 `open_old`）：先开成它（别的窗口开着的、打不开的
//! 照实报，正在说话的照旧），开成了再把正在说话的那个换下去（在忙的留在后台接着跑，闲着的关掉），交「打开了」，从头补发它的
//! 日志。日志中间坏了一行的只读地补发坏行以前的（不拿锁、日志一个字节都不动），之后要会话办的一律照 `session_read_only` 拒。
//!
//! 补发一条条读日志、读成推送、一块块交给界面（[`Update::Replayed`]），界面办完一块回一声才交下一块（最多两块在路上）：
//! 不把整段日志读进内存，也不攒整份推送；界面一路办一路放掉底下几屏以外的段（`app/window.rs`）。

use lm2_core::mpsc;
use lm2_core::price::bill::Prices;

use lm2_core::record::Record;
use lm2_core::store::{self, Log, OpenError};

mod agents;
mod earlier;
mod flight;

use super::live::{Live, Unopened};
use super::meter::Tally;
use super::replay::Replay;
use super::{Engine, Push, Update};
use crate::core::Deliver;
pub(super) use flight::Flight;

/// 一块交几条推送。
const BATCH: usize = 512;

/// 只读打开的会话（日志中间坏了一行）：编号、坏行以前的日志。
pub(super) struct View {
    pub id: String,
    pub log: Log,
}

impl Engine {
    /// 打开旧会话 `id`。`view_broken` 的日志中间坏了一行时只读打开，不是的照打不开报。
    pub(super) fn open_old(&mut self, id: String, view_broken: bool) {
        // 应急模式不开磁盘上的会话（同旧程序；会话列表也不列，`app/sessions.rs`）。
        if lm2_core::rescue::on() {
            let why = Unopened::Other("rescue mode opens no saved sessions".to_owned());
            return self.open_failed(&why);
        }
        self.reap();
        // 这个窗口里本来就开着的（正在说话的、留在后台的）：照它接上，不重新载入（载入会撞上自己拿着的锁）。
        let mine = match self.live.take() {
            Some(live) if live.id() == id => Some(live),
            other => {
                self.live = other;
                let at = self.parked.iter().position(|p| p.id() == id);
                at.map(|at| self.parked.remove(at))
            }
        };
        let fresh = mine.is_none();
        let opened = match mine {
            Some(live) => Ok(live),
            None => match Live::resume(&self.deliver, &id, &self.kids) {
                // 别的窗口拿着（阶段 3 P5）：留在那边后台的请它放手，放开了再开；那边正显示着的、等不到的照旧报。
                Err(Unopened::Store(OpenError::Taken))
                    if lm2_core::setup::Paths::from_env()
                        .is_ok_and(|paths| super::handover::take_over(&paths.data, &id)) =>
                {
                    Live::resume(&self.deliver, &id, &self.kids)
                }
                other => other,
            },
        };
        let live = match opened {
            Ok(live) => live,
            Err(Unopened::Store(OpenError::Broken { line, upto })) if view_broken => {
                return self.view_broken(id, line, upto);
            }
            Err(why) => return self.open_failed(&why),
        };
        self.leave();
        live.mute(true);
        // 照会话自己记着的编号交（同它的推送带的，[`gated`]）。
        let _ = (self.deliver)(Update::Opened(live.id().to_owned()));
        // 推送都经它的闸：补发完以前关着（这时会话线程交的照样不画，T10 切回来的那一轮接着跑）。
        let title = live.title();
        if !title.is_empty() {
            push_now(&self.deliver, Push::Title { title, named: true });
        }
        live.tell_model_to(&self.deliver);
        let busy = live.busy();
        let upto = live.log().len();
        // 账：新载入的照日志重算（每一条照它记的模型的价，SU-1）；本来就开着的（留在后台的）照它一直记着的。
        let tally = fresh.then(|| live.tally(true));
        let prices = tally.as_ref().map(|t| t.prices(live.ctx().paths().clone()));
        let mut read = upto;
        match replay(
            &self.deliver,
            live.log(),
            (upto, busy),
            !busy,
            (tally, prices),
        ) {
            Ok((Some(tally), end)) => {
                live.set_tally(tally);
                read = end;
            }
            Ok((None, end)) => read = end,
            Err(message) => {
                push_now(&self.deliver, Push::Clock(None));
                let _ = (self.deliver)(Update::Failed(message));
            }
        }
        // 用的模型、思考强度再交一次：补发里照日志交了会话定过的每一档（`Push::EffortSet`），最后停在哪一档不一定是下一次
        // 请求用的（后来换回了「默认」的、换到没有那一档的模型的），底栏照会话线程这时的写。
        live.tell_model_to(&self.deliver);
        let _ = (self.deliver)(Update::Meter {
            session: live.id().to_owned(),
            meter: Box::new(live.tally(false).meter()),
        });
        // 记着的模型没了、退回了默认（C-103）：补发完写一行为什么。
        live.tell_replaced(&self.deliver);
        // 以前派的子代理用掉的照它们的日志另算一份交给界面（C-104，不等它）：切回来的（留在后台的）也算，界面换会话时清掉了
        // 这一次运行里推来的那一份。
        let paths = lm2_core::setup::Paths::from_env().ok();
        if let Some(paths) = &paths {
            let priced = live.tally(true);
            let prices = priced.prices(live.ctx().paths().clone());
            earlier::tell(
                &self.deliver,
                &paths.data,
                (live.id(), live.log()),
                (priced, prices),
            );
        }
        // 先补读补发期间新落盘的行，再在闸的锁内补交刚落盘的尾行与进行中、还没落盘的请求推送并开闸（BG-1）。
        let read = catch_up(&self.deliver, live.log(), read);
        live.open_gate(&self.deliver, read);
        // 子代理状态行（SA-1a）：照任务表补各子代理在不在跑、用了多少 token，排在补读的后面。
        agents::tell(
            &self.deliver,
            &live,
            &self.kids,
            paths.as_ref().map(|p| p.data.as_path()),
        );
        // 最后一轮是有计划地停下的（关窗口时、交给这个窗口时在跑，阶段 3 P5）：接着做完它。
        if fresh && super::handover::resumes(live.log()) {
            live.hand(super::live::Job::Resume);
        }
        // 预设、循环（阶段 3 P7、P6）：钉着哪个、认不认 `/loop`、循环这一刻的样子。
        let _ = (self.deliver)(Update::Loops(live.loops()));
        let _ = (self.deliver)(Update::LoopNow(live.looping_now()));
        self.live = Some(live);
        self.tell_preset();
    }

    /// 开不成：照原因报，正在说话的会话照旧。
    fn open_failed(&self, why: &Unopened) {
        let (taken, unavailable, message) = match why {
            Unopened::Store(OpenError::Taken | OpenError::ParentTaken(_)) => {
                (true, false, String::new())
            }
            Unopened::Store(OpenError::Missing) => (false, false, "no such session".to_owned()),
            Unopened::Store(e @ OpenError::Io(io)) => (false, e.passing(), io.to_string()),
            Unopened::Store(OpenError::Broken { line, .. }) => {
                (false, false, format!("session log broken at line {line}"))
            }
            Unopened::Other(message) => (false, false, message.clone()),
        };
        let _ = (self.deliver)(Update::OpenFailed {
            taken,
            unavailable,
            message,
        });
    }

    /// 日志中间第 `line` 行坏了：停下正在说话的那个，只读地补发坏行以前的 `upto` 行，交「只能看」。
    fn view_broken(&mut self, id: String, line: usize, upto: usize) {
        let paths = lm2_core::setup::Paths::from_env();
        let viewed = paths
            .clone()
            .map_err(Unopened::Other)
            .and_then(|paths| store::view(&paths.data, &id, upto).map_err(Unopened::Store));
        let (meta, log) = match viewed {
            Ok(viewed) => viewed,
            Err(why) => return self.open_failed(&why),
        };
        self.leave();
        let _ = (self.deliver)(Update::Opened(id.clone()));
        if !meta.title.is_empty() {
            push_now(
                &self.deliver,
                Push::Title {
                    title: meta.title,
                    named: true,
                },
            );
        }
        match replay(
            &self.deliver,
            &log,
            (upto, false),
            true,
            (
                Some(Tally::default()),
                paths.ok().map(|p| Tally::default().prices(p)),
            ),
        ) {
            Ok((tally, _)) => {
                let meter = Box::new(tally.unwrap_or_default().meter());
                let _ = (self.deliver)(Update::Meter {
                    session: id.clone(),
                    meter,
                });
            }
            Err(message) => {
                push_now(&self.deliver, Push::Clock(None));
                let _ = (self.deliver)(Update::Failed(message));
            }
        }
        let _ = (self.deliver)(Update::ReadOnly { line });
        self.view = Some(View { id, log });
    }
}

/// 会话线程往界面交的都经这道闸（[`Live::start`]）：`muted` 关着（留在后台、正在补发）的丢掉；推送带上会话的编号
/// （[`Update::PushOf`]，2026-11-28 帮手七十九，丁 2 第 3 处），界面照它认，切走了的那个会话的不画。改名的结果（改成了、没改成）
/// 和「`meta.json` 写好了」关着也交：`/rename 名字` 紧接着 `/new` 时会话留在后台写 `meta.json`，写不进去照样要告诉人，写好了
/// 「最近会话」照新名字重列（2026-11-30 帮手九十四）。
pub(super) fn gated(
    deliver: &Deliver,
    muted: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    flight: &std::sync::Arc<Flight>,
    session: String,
) -> Deliver {
    flight::gated(deliver, muted, flight, session)
}

/// 交一条推送（不经会话的闸）。
fn push_now(deliver: &Deliver, push: Push) {
    if !deliver(Update::Push(push)) {}
}

/// 从头补发 `log` 的前 `upto` 行：一行行读、读成推送、一块块交（[`Update::Replayed`]）。`follow` 的（留在后台、还在跑的会话）
/// 读完了日志又长了的接着读到不再长（会话线程这时交的推送关在闸后面，落了盘的照日志补上）。`close` 的读完了还在进行的那一轮
/// 照打断收尾（旧会话没收尾就关了窗口；还在跑的不收）。给了 `tally` 的一路把回答（和 `spent`）的用量加进去（给了 `prices` 的照每一条
/// 记的模型取价），交回加好的、读到了第几行为止。
/// 读不了的交回原因（交了的照样交过了）。
fn replay(
    deliver: &Deliver,
    log: &Log,
    (upto, follow): (usize, bool),
    close: bool,
    (tally, prices): (Option<Tally>, Option<Prices>),
) -> Result<(Option<Tally>, usize), String> {
    let wrap = |pushes, done| Update::Replayed { pushes, done };
    read_out(
        deliver,
        log,
        (0, upto, follow),
        (close, tally, prices),
        &wrap,
    )
}

/// 同 [`replay`]，从第 `from` 行读到不再长（切进子会话，阶段 3 P1：fork 的只读它自己的那一段），一块块照 `wrap` 交；交回读到了
/// 第几行为止。
pub(super) fn replay_with(
    deliver: &Deliver,
    log: &Log,
    (from, follow): (usize, bool),
    close: bool,
    wrap: &dyn Fn(Vec<Push>, mpsc::Sender<()>) -> Update,
) -> Result<usize, String> {
    read_out(
        deliver,
        log,
        (from, log.len(), follow),
        (close, None, None),
        wrap,
    )
    .map(|(_, end)| end)
}

/// 开闸以后（[`Engine::open_old`]）：日志比补发读到的 `read` 行长了的，补读新增的行，照补发交（读不了的交原因）。
fn catch_up(deliver: &Deliver, log: &Log, read: usize) -> usize {
    let upto = log.len();
    if upto <= read {
        return read;
    }
    let wrap = |pushes, done| Update::Replayed { pushes, done };
    match read_out(
        deliver,
        log,
        (read, upto, false),
        (false, None, None),
        &wrap,
    ) {
        Ok((_, end)) => end,
        Err(message) => {
            let _ = deliver(Update::Failed(message));
            read
        }
    }
}

/// 读到第几行为止、加好的账（[`read_out`]）。
type Read = (Option<Tally>, usize);

fn read_out(
    deliver: &Deliver,
    log: &Log,
    (from, upto, follow): (usize, usize, bool),
    (close, tally, prices): (bool, Option<Tally>, Option<Prices>),
    wrap: &dyn Fn(Vec<Push>, mpsc::Sender<()>) -> Update,
) -> Result<Read, String> {
    let mut replay = Replay::new(false);
    replay.tally = tally;
    replay.prices = prices;
    let mut batch = Vec::new();
    let mut line = Vec::new();
    let mut waiting: Option<mpsc::Receiver<()>> = None;
    let mut read = Ok(());
    let (mut from, mut upto) = (from, upto);
    'whole: while from < upto {
        for i in from..upto {
            if let Err(e) = log.read(i, &mut line) {
                read = Err(format!("session log not read: {e}"));
                break 'whole;
            }
            // 读不懂的（打开时核过，不会有）：跳过这一条。
            let parsed = Record::parse(&line, false);
            // 特别长的一行（大段粘贴、大的命令输出）解完就放掉，不和解出来的字、交给界面的推送同时留着（帮手一百四十一，P1）。
            if line.capacity() > 256 * 1024 {
                line = Vec::new();
            }
            if let Ok(rec) = parsed {
                replay.read(i, rec, &mut batch);
            }
            if batch.len() >= BATCH && !hand(deliver, wrap, &mut batch, &mut waiting) {
                return Ok((None, i + 1));
            }
        }
        from = upto;
        if follow {
            upto = log.len();
        }
    }
    if read.is_ok() {
        replay.finish(close, &mut batch);
        // 撤掉了的那一轮的用量补发时也收了：上下文那一格照还算数的几行再定一次（`context.rs`）。
        if let Some(used) = super::context::now(log, upto) {
            batch.push(Push::Context(used));
        }
    }
    hand(deliver, wrap, &mut batch, &mut waiting);
    read.map(|()| (replay.tally.take(), upto))
}

/// 交一块：等前一块办完了才往下读（最多两块在路上）。界面不收了的交回假。
fn hand(
    deliver: &Deliver,
    wrap: &dyn Fn(Vec<Push>, mpsc::Sender<()>) -> Update,
    batch: &mut Vec<Push>,
    waiting: &mut Option<mpsc::Receiver<()>>,
) -> bool {
    let (done, handled) = mpsc::channel();
    let pushes = std::mem::take(batch);
    if !deliver(wrap(pushes, done)) {
        return false;
    }
    if let Some(before) = waiting.replace(handled) {
        // 界面放下了（在退出）：不等。
        if before.recv().is_err() {}
    }
    true
}

#[cfg(test)]
mod tests;
