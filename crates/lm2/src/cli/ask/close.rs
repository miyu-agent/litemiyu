//! `ask` 收尾（2026-11-27 帮手四十七）：还没报的后台命令整组停掉（记 `restarted`）、MCP 服务整组杀掉，
//! 更新 `meta.json`（日志不刷盘，2026-12-01 项目主人定）。这几样都可能卡住（停后台命令每张表最多等 10 秒，写盘在盘卡住时
//! 不带上限），所以交给另一条线程去做，这里最多等到期限：收到信号退的照总期限（`lm2_ui::signals::quit_by`，1 秒），照常说完的照 [`PLAIN`]。到点没做完的
//! 不等，照退：日志里已经写下的行都完整（每一行一次 `write`），没写成的 `meta.json` 下次照日志现算；后台命令、MCP 服务挂在
//! 看门的进程上，进程一没跟着没。

use lm2_core::mpsc;
use std::time::{Duration, Instant};

use lm2_core::store::Session;
use lm2_ui::signals::{Quit, quit_by};

/// 照常说完（没收到信号）的收尾最多等多久：同全屏界面原来的收尾期限（`core::CLOSING`）。
const PLAIN: Duration = Duration::from_secs(3);

/// 收尾那条线程的栈：停后台命令、写一个小文件，用不着默认的 2 MB。
const STACK: usize = 256 * 1024;

/// 收尾那条线程报回来的。
enum Closed {
    /// 停了几条还在跑的后台命令。
    Stopped(usize),
    /// 写 `meta.json` 的结果（错误是原话）。
    Saved(Result<(), String>),
}

/// 收尾：交回停了几条还在跑的（到点没停完的是 `None`）、写 `meta.json` 的结果（到点没写完的是 `None`）。
///
/// 开始收尾就上膛（`quit`）：从这以后再来一个信号直接退出，不等收尾。
pub fn close(
    mut session: Session,
    quit: Option<&Quit>,
) -> (Option<usize>, Option<Result<(), String>>) {
    let budget = match quit.is_some_and(Quit::signalled) {
        true => quit_by(),
        false => PLAIN,
    };
    let until = Instant::now() + budget;
    if let Some(quit) = quit {
        quit.arm();
    }
    let (tell, told) = mpsc::channel();
    let work = move || {
        let stopped = lm2_core::tools::stop_jobs();
        drop(tell.send(Closed::Stopped(stopped)));
        let saved = session.save_meta().map_err(|e| e.to_string());
        drop(tell.send(Closed::Saved(saved)));
        // 会话放在这条线程上，到点没做完的跟着进程一起没，不在主线程上析构。
        std::mem::forget(session);
    };
    let spawned = std::thread::Builder::new()
        .name("closing".into())
        .stack_size(STACK)
        .spawn(work);
    if spawned.is_err() {
        // 起不了线程的（内存不够）：后台命令照样停掉（每张表共用一个 10 秒的期限）。会话已经交给了那条没起来的线程、跟着它
        // 放掉了，这一次不写 `meta.json`（日志里写下的行都在）。
        return (Some(lm2_core::tools::stop_jobs()), None);
    }
    let (mut stopped, mut saved) = (None, None);
    while saved.is_none() {
        match told.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(Closed::Stopped(n)) => stopped = Some(n),
            Ok(Closed::Saved(result)) => saved = Some(result),
            Err(_) => break,
        }
    }
    (stopped, saved)
}
