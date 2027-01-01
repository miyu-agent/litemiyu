//! 在 herdr（一个窗口里管着好几个终端的程序）的窗格里：AI 工作中还是空闲、用什么命令接着这个会话，都报给它（同旧版）。属于 head 层。
//!
//! 报一次就是起一次它自己的命令，不等。同时只有一个，先后不会乱：它没有跑完的时候又变了的，等它结束（来了 `SIGCHLD`）再报那时的样子。

use std::path::Path;

use super::{App, fmt};
use crate::base::{ev, sys};

pub(super) struct Herdr {
    /// 它的命令在哪，在哪个窗格里。
    bin: String,
    pane: String,
    /// 恢复命令里本程序的名字；没有能用的是空的，不报恢复命令。
    name: String,
    /// 下一次的序号。比收到过的小的它不理：从起来时的毫秒数起，同一个窗格里后打开的才总比先打开的大。
    seq: u64,
    /// 上一次报的：是不是工作中，哪个会话（空的是没有能接着的）。
    told: Option<bool>,
    sid: String,
    child: Option<sys::Child>,
}

/// 人打的是哪个名字。herdr 要能在 `PATH` 里找到它，找到的要就是这个程序（`mi` 太短，别的程序也叫这个），而且只收这几种字的：有别的字的，它连状态一起拒绝（0.9.5 上试过）。
#[cold]
#[inline(never)]
fn typed() -> Option<String> {
    let first = std::env::args_os().next()?;
    let plain = #[cold] |n: &&str| n.bytes().all(#[cold] |b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    let name = Path::new(&first).file_name()?.to_str().filter(plain)?;
    let found = std::env::split_paths(&std::env::var_os("PATH")?).map(#[cold] |d| d.join(name)).find(#[cold] |f| f.is_file())?;
    let real = #[cold] |f: &Path| std::fs::canonicalize(f).ok();
    (real(&found)? == real(&std::env::current_exe().ok()?)?).then(#[cold] || name.into())
}

impl Herdr {
    /// 照它放在环境里的几样认；少了一样的不报。
    #[cold]
    #[inline(never)]
    pub(super) fn find() -> Option<Box<Herdr>> {
        let var = #[cold] |name| std::env::var(name).ok().filter(#[cold] |v| !v.is_empty());
        let (bin, pane) = (var("HERDR_BIN_PATH")?, var("HERDR_PANE_ID")?);
        Some(Box::new(Herdr { bin, pane, name: typed().unwrap_or_default(), seq: fmt::now_ms(), told: None, sid: String::new(), child: None }))
    }

    /// 起一次 `herdr pane <what>`，后面接着 `more` 和 `last`。给它的环境变量只有它自己的，和找得到它的文件要用的：别的里面可能有密钥。
    #[cold]
    #[inline(never)]
    fn call(&mut self, what: &str, more: &str, last: &str) {
        let mut line = String::new();
        fmt::put(&mut line, &["herdr pane ", what, " ", &self.pane, concat!(" --source custom:", home!(), " --agent ", own!(), " --seq ")]);
        fmt::num(self.seq, &mut line);
        self.seq += 1;
        line.push_str(more);
        self.child = sys::launch(self.bin.clone(), &line, last, &#[cold] |n| n == b"HOME" || n.starts_with(b"HERDR_") || n.starts_with(b"XDG_"));
    }

    /// 现在是不是工作中、哪个会话（没有能接着的是空的）：和上一次报的不一样才报。
    #[cold]
    #[inline(never)]
    fn tell(&mut self, working: bool, sid: String) {
        if self.told == Some(working) && self.sid == sid {
            return;
        }
        // 没有能接着的会话了：退还窗格，它才忘掉原来的恢复命令。退还了再报现在的样子。
        let forget = sid.is_empty() && !self.sid.is_empty();
        self.told = (!forget).then_some(working);
        if forget {
            self.call("release-agent", "", "");
        } else {
            let mut more = String::from(if working { " --state working" } else { " --state idle" });
            if !sid.is_empty() {
                more.push_str(" --agent-session-id");
                if !self.name.is_empty() {
                    fmt::put(&mut more, &[" ", &sid, " -- ", &self.name, " -s"]);
                }
            }
            self.call("report-agent", &more, &sid);
        }
        self.sid = sid;
    }

    /// 本程序要退出了，不等它的命令。`done`：人退出的，退还窗格。
    #[cold]
    pub(super) fn leave(mut self: Box<Self>, done: bool) {
        if done {
            // 还没跑完的那一次先强行结束：它要是在退还以后才报到，窗格里又写着有一个 AI。
            self.child = None;
            self.call("release-agent", "", "");
        }
        core::mem::forget(self);
    }
}

impl App {
    /// 循环里办完一批事件看一次，变了才报。正在换会话的，换好以前报的是屏幕上的那一个；切换进子代理的，报派出它的会话。收到信号要退出的，不等没跑完的
    /// 那一次：它报的可能是换以前的会话。后报的序号大，先后乱了也不要紧。
    #[cold]
    #[inline(never)]
    pub(super) fn report(&mut self) {
        let Some(h) = &mut self.herdr else { return };
        if ev::stopping() == 0 && h.child.as_mut().is_some_and(#[cold] |c| c.try_wait().is_none()) {
            return;
        }
        let on = self.core.boss(self.view.sid);
        let kept = self.core.resumable(on);
        // 头一句在等读记忆的，读好了有了会话再报：现在报一次没有会话的，恢复命令就要等它的命令跑完。
        if kept.is_none() && self.core.opening(on) {
            return;
        }
        h.tell(self.core.active(), kept.map_or_else(String::new, #[cold] |k| k.0));
    }
}
