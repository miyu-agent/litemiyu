//! 帮手：和本程序一起运行的另一个程序，AI 的命令之间留得住状态的事由它来办。这里不认识它办什么。
//!
//! 命令从会话的门连进来要它（`_yujian/aide`），这边没有就起一个，把那条连接整条交过去，自己的一份关掉，以后两边说什么都不经过这里。
//! 一个 [`Core`] 至多一个，所有的会话共用。和它之间只有一对套接字，所以：
//! - 本程序不管怎么没的，它都读到头，该退出了；
//! - 它没了，这边写不进去，下一次再起一个。它自己可以随时退出：交过去了没有人收的那条连接会断开，命令再来要一次。
//!
//! 每一行以 [`HEAD`] 开头：排满了，一行可能只写进去一半，那一半连同它的连接作废，由下一行的开头收尾，见 [`Sent::Part`]。
//! 每交一条连接，跟着一行：`{"dir":"会话的目录","preset":会话记着的那一格}`。配置重新读过了，另说一行 `{"config":true}`，没有连接跟着。环境变量是本程序的，一条都不去掉。
//!
//! 上层开会话时可以带来一格原文（[`Core::carry`]），会话开着的时候留在内存里，里面可能有密钥，不写进日志、`meta.json`。它的命令要帮手时，那一行后面多两格：
//! `"given":原文,"from":"带来它的会话的目录"`；它派的子代理用同一格。换了、会话关了，另说一行 `{"gone":"那个目录"}`。

use crate::base::split::lean;
use super::{Core, SessionId};
use super::presets::worn;
use crate::base::door::{HEAD, Sent, offer, pair};
use crate::base::{ev, sys};
use crate::core::tools::{Arg::S, fill, shell::Prog};
use std::ffi::{CStr, CString};
use std::path::Path;


/// 连同会话的目录、预设的一行最长多少：再长的，macOS 上空着也写不完。
const LINE: usize = Core::GIVEN + 1800;

/// 会话 `id` 手上的一格，见 [`Core::carry`]。
pub(super) struct Given {
    id: String,
    cell: String,
    mark: &'static CStr,
}

impl Core {
    /// [`Core::carry`] 的一格最长多少字节。那一行要一次写完，macOS 的一对连接里只放得下 8 kB。
    pub const GIVEN: usize = if cfg!(target_os = "macos") { 6 << 10 } else { 64 << 10 };

    /// 把 [`Core::callers`] 里第 `k` 条连接交给帮手，不等。它没了的另起一个，起不来的是 [`Sent::Gone`]；它一时收不过来的不动它，命令自己再来要。
    #[lean]
    pub(super) fn assist(&mut self, k: usize) -> Sent {
        let c = &self.callers[k];
        let s = &self.sessions[c.session as usize];
        let mut line = fill("\x1e{\"dir\":\"@\",\"preset\":%", &[S(&s.dir.to_string_lossy()), S(worn(&s.rest, s.cut))]);
        if let Some((g, i)) = self.carried(c.session as usize) {
            line += &fill(",\"given\":%,\"from\":\"@\"", &[S(&g.cell), S(&self.sessions[i].dir.to_string_lossy())]);
        }
        line += "}\n";
        let (fd, mut line) = (sys::raw(&c.line), line.into_bytes());
        if line.len() > LINE {
            return Sent::Gone;
        }
        let mut give = #[cold] |to: &Option<sys::Pipe>| to.as_ref().map_or(Sent::Gone, #[cold] |a| offer(sys::raw(a), &mut line, fd));
        let sent = give(&self.aide);
        if sent != Sent::Gone {
            return sent;
        }
        self.aide = self.conf.aide.and_then(#[cold] |at| start(at().into_os_string().into_encoded_bytes())); // 新的起好了旧的才关：`Loop::lend` 认的是号，先关的话两个会同号
        give(&self.aide)
    }

    /// 有一件事告诉帮手，一行，以 [`HEAD`] 开头。没有起过的、不听了的、真的排满了的不管。
    #[cold]
    pub(super) fn tell(&self, line: &str) {
        if let Some(a) = self.aide.as_ref().map(sys::raw) {
            // 不等。也不先问写不写得下：有一条长的没读走，系统就说不能写，可是这几十个字节放得下。
            ev::nonblock(a);
            sys::send(a, line.as_bytes());
        }
    }

    /// 会话 `s` 开着的时候带着上层给的这一格 `cell`（一份 JSON，一行），换掉以前的；空的是不带。带着的时候，它和它派的子代理起的命令多一个环境变量
    /// `mark`（`名字=值`，值里不能有密钥），命令看到它才来问。太长的（[`Core::GIVEN`]）、里面有 [`HEAD`] 的不收，是假。
    #[lean]
    pub fn carry(&mut self, s: SessionId, cell: &str, mark: &'static CStr) -> bool {
        let s = &self.sessions[s.0 as usize];
        let (id, dir, fits) = (s.id.clone(), s.dir.clone(), cell.len() <= Core::GIVEN && !cell.as_bytes().contains(&HEAD));
        let new = if fits { cell } else { "" };
        if self.given.iter().any(#[cold] |g| g.id == id && g.cell == new) {
            return fits;
        }
        self.uncarry(&id, &dir);
        if !new.is_empty() {
            self.given.push(Given { id, cell: new.into(), mark });
        }
        fits
    }

    /// 会话 `id`（目录是 `dir`）不带着了：换了、关掉了。
    #[lean]
    pub(super) fn uncarry(&mut self, id: &str, dir: &Path) {
        let Some(k) = self.given.iter().position(#[cold] |g| g.id == id) else { return };
        self.given.swap_remove(k);
        // 都没有了的，下一条命令起不再叫 [`Core::mark`]。
        if let Some(p) = &mut self.prog {
            p.mark = c"";
        }
        self.tell(&fill("\x1e{\"gone\":\"@\"}\n", &[S(&dir.to_string_lossy())]));
    }

    /// 会话 `i` 用的那一格，和它在哪个会话手上：自己的，没有的照派它的那一个，一层一层往上，只看开着的。
    #[lean]
    fn carried(&self, mut i: usize) -> Option<(&Given, usize)> {
        for _ in 0..99 {
            let s = &self.sessions[i];
            if let Some(g) = self.given.iter().find(#[cold] |g| g.id == s.id) {
                return Some((g, i));
            }
            let up = s.origin()?.parent;
            i = self.sessions.iter().position(#[cold] |s| s.id == up)?;
        }
        None
    }

    /// 会话 `i` 要起命令了：它带着一格的，命令多设那个环境变量，没有的不设。谁都没有带过的不用叫。
    #[cold]
    #[inline(never)]
    pub(super) fn mark(&mut self, i: usize) {
        let mark = self.carried(i).map_or(c"", #[cold] |g| g.0.mark);
        self.prog.get_or_insert_with(#[cold] || Prog::find(&self.conf.shell, self.conf.env)).mark = mark;
    }
}

/// 起在 `at` 的那个程序：标准输出是通往这边的连接，另两个标准流接空设备。它什么时候没的由 [`sys::reap`] 收。
#[cold]
fn start(at: Vec<u8>) -> Option<sys::Pipe> {
    let (Some(ours), Some(theirs)) = pair() else { return None };
    sys::spawn(&CString::new(at).ok()?, &[], &#[cold] |_| true, &[], Some((c".", [0, sys::raw(&theirs), 0]))).ok()?.loose(false);
    Some(ours)
}
