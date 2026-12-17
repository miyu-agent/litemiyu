//! 派出去的后台命令报回来（阶段 3 P2，同旧程序 `cli/ask/drive.rs` 的 `settled`、`follow.rs` 的 `JobEnded`）：报回来一条当场印一行
//! 「……已回报」（一轮在跑的时候也是）；会叫醒她的，这一轮后面的请求带上了就算听到了，没带上的由它开下一轮。一轮说完了还有
//! 在跑的，印一行「等待……回报」（只印一次）接着等；都报完了收尾。Ctrl+C、SIGTERM、到了 `--timeout` 停下不等（收尾时还在跑的
//! 整组停掉，`end.jobs_stopped`）。

use lm2_core::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lm2_core::jobs::{Jobs, Notice, What};
use lm2_core::turn::{Cancel, End};

use super::out::{Out, Output};

/// 隔多久看一眼停没停下（信号经 `Cancel` 交来，不经这个通道）。
const POLL: Duration = Duration::from_millis(100);

/// 等完了接着做什么。
pub enum Next {
    /// 报回来的这一条（日志的第几行，从 1 数）叫醒了她：开下一轮。
    Turn(u64),
    /// 都报完了。
    Done,
    /// 停下了不等：打断、到了时限。
    Stopped(End),
}

/// 表交来的、还没听到的。
pub struct Reports {
    jobs: Arc<Jobs>,
    arrived: Receiver<Notice>,
    /// 会叫醒她、还没被哪一次请求带上的（日志的第几行，从 1 数）。
    woke: Vec<u64>,
    /// 印过「等待……回报」那一行了。
    waited: bool,
    /// 报过的子代理（阶段 3 P1）：又报的（父会话发话叫醒了它）不再印（同旧程序 `follow.rs` 照派出去的表认）。
    reported: Vec<String>,
}

impl Reports {
    pub fn new(jobs: Arc<Jobs>, arrived: Receiver<Notice>) -> Reports {
        Reports {
            jobs,
            arrived,
            woke: Vec::new(),
            waited: false,
            reported: Vec::new(),
        }
    }

    /// 一条报回来了：印「已回报」，会叫醒她的记下。
    fn take(&mut self, notice: &Notice, output: &mut dyn Output) {
        match &notice.what {
            What::Ended { reason, exit, .. } => {
                let title = self.jobs.title(&notice.job).unwrap_or_default();
                output.put(Out::JobReported(&notice.job, &title, reason, *exit));
            }
            What::Agent { text, .. } if !self.reported.contains(&notice.job) => {
                self.reported.push(notice.job.clone());
                let title = self.jobs.title(&notice.job).unwrap_or_default();
                output.put(Out::AgentReported(&notice.job, &title, text));
            }
            What::Agent { .. }
            | What::Lines { .. }
            | What::Message { .. }
            | What::Running { .. } => {}
        }
        if notice.wakes {
            self.woke.push(notice.seq);
        }
    }

    /// 回合里每交来一件事看一眼：报回来的当场印。发请求的时候带上了的不再算没听到。
    pub fn during(&mut self, seen: Option<u64>, output: &mut dyn Output) {
        while let Ok(notice) = self.arrived.try_recv() {
            self.take(&notice, output);
        }
        if let Some(seen) = seen {
            self.woke.retain(|&s| s > seen);
        }
    }

    /// 一轮说完了：有没听到的、等到报回来叫醒她的开下一轮；都报完了收尾；停下了不等。
    pub fn wait(
        &mut self,
        (cancel, deadline): (&Cancel, Option<Instant>),
        output: &mut dyn Output,
        serve: &mut dyn FnMut(),
    ) -> Next {
        loop {
            // 经通道排着的调用（CT-1，后台命令里发起的）：每一圈办掉。
            serve();
            // 先看还有几条在跑、再收交来的：看到 0 的时候回报都已经交过来了（`Jobs::running`），收完了就没有漏下的；先收再看的，
            // 中间刚结束的那一条的回报会落在收完以后、看到 0 以前，叫醒她的那一条就丢了。
            // 定了下一次醒来的子代理（CT-4c）也接着等：到点它自己接着做，最后那一份回报叫醒她。
            let scheduled = self.jobs.agents_scheduled();
            let running = self.jobs.running() + scheduled;
            self.during(None, output);
            if let Some(&first) = self.woke.first() {
                self.woke.clear();
                return Next::Turn(first);
            }
            if running == 0 {
                return Next::Done;
            }
            if !std::mem::replace(&mut self.waited, true) {
                let agents = self.jobs.agents_running() + scheduled;
                output.waiting(agents, running.saturating_sub(agents));
            }
            if cancel.is_cancelled() {
                return Next::Stopped(End::Interrupted);
            }
            let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
            if left == Some(Duration::ZERO) {
                return Next::Stopped(End::TimedOut);
            }
            match self
                .arrived
                .recv_timeout(left.map_or(POLL, |l| l.min(POLL)))
            {
                Ok(notice) => self.take(&notice, output),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
            }
        }
    }
}
