//! 删会话、关会话：开着的先停下、放开它的日志，要删的文件交给写盘线程删（见 [`meta::erase`]）。

use crate::base::split::lean;
use std::io::{Error, ErrorKind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use super::{Core, K_KICK, K_TIME, K_WAKE, NOBODY, Session, SessionId, St, closed, unkeep};
use crate::base::ev::{self, Loop};
use crate::base::{disk, fmt, fsx};
use crate::core::log::Log;
use crate::core::meta;

/// 一个会话删得怎么样了：还没删完的是 `None`；有没有留下别的文件，或者为什么没删成。
pub type Erasing = Arc<Mutex<Option<Result<bool, Error>>>>;

impl Core {
    /// 删掉编号是 `id` 的会话，删得怎么样看 [`Core::erased`]。开着的连后台命令、挂着的定时一起停掉；它的 [`SessionId`] 从此是一个空的会话，
    /// 头不能还显示着它。有回合在跑的不删。
    #[cold]
    pub fn erase(&mut self, id: &str, lp: &mut Loop) {
        self.part_with(id, true, lp);
    }

    /// 同 [`Core::erase`]，只放开，文件都留着：排着的写完、锁放掉了才算好。没有开着的也算好了。
    #[cold]
    pub fn put_away(&mut self, id: &str, lp: &mut Loop) {
        self.part_with(id, false, lp);
    }

    /// 放开没有读成的会话 `id`：没有往里写过什么，不用等，也不留下结果（留下的话，以后删同一个会话时会当成已经删好了）。
    #[cold]
    #[inline(never)]
    pub fn drop_unread(&mut self, id: &str, lp: &mut Loop) {
        drop(self.release(id, lp));
    }

    /// 放开一句话都没有说过的空会话，`but` 除外：硬盘上没有它们，列不出来，也没有人回得去。
    #[lean]
    pub fn drop_blank(&mut self, but: SessionId, lp: &mut Loop) {
        let blank = #[cold] |&(i, s): &(usize, &Session)| i != but.0 as usize && s.id != NOBODY && !s.sub && !s.opened && s.log.len() == 0 && matches!(s.st, St::Idle);
        let ids: Vec<String> = self.sessions.iter().enumerate().filter(blank).map(#[cold] |(_, s)| s.id.clone()).collect();
        ids.iter().for_each(#[cold] |id| self.drop_unread(id, lp));
    }

    #[lean]
    fn part_with(&mut self, id: &str, wipe: bool, lp: &mut Loop) {
        if self.erasing.iter().any(#[cold] |e| e.0 == id) {
            return;
        }
        let done = Erasing::default();
        let mine = done.clone();
        self.erasing.push((id.into(), done));
        let put = #[cold] move |r| *mine.lock().unwrap_or_else(PoisonError::into_inner) = Some(r);
        match self.free(id, lp) {
            Ok(held) => {
                let dir = self.session_dir(id);
                disk::task(Box::new(#[cold] move || {
                    put(if wipe { meta::erase(&dir, held) } else { drop(held); Ok(false) })
                }));
            }
            Err(e) => {
                put(Err(e));
                ev::poke();
            }
        }
    }

    /// 放开会话 `id`，和它派的、派的再派的里面开着的几个。有一个还有回合在跑，就一个都不放。
    #[lean]
    fn free(&mut self, id: &str, lp: &mut Loop) -> Result<Vec<Arc<disk::Out>>, Error> {
        let mut held: Vec<Arc<disk::Out>> = Vec::new();
        let mut ids = vec![id.to_owned()];
        ids.extend((0..self.sessions.len()).filter(|&i| self.sessions[i].id != id && self.under(&self.sessions[i].id, id)).map(|i| self.sessions[i].id.clone()));
        if ids.iter().any(|id| self.running(id)) {
            return Err(ErrorKind::ResourceBusy.into());
        }
        for id in &ids {
            held.extend(self.release(id, lp)?);
        }
        Ok(held)
    }

    /// 编号是 `at` 的会话就是 `id`，或者是它派的子代理、它派的再派的：删 `id` 的时候一起删。
    #[lean]
    pub fn under(&self, at: &str, id: &str) -> bool {
        let mut at = at.to_owned();
        // 至多几层；`meta.json` 手改成互相派的也停得下来。
        for _ in 0..99 {
            if at == id {
                return true;
            }
            // 刚派的，`meta.json` 可能还没有写进去：开着的照内存里的。
            let up = match self.sessions.iter().find(|s| s.id == at) {
                Some(s) => s.origin().map(|o| o.parent),
                None => meta::read(&self.session_dir(&at), false).and_then(|(m, _)| m.parent()),
            };
            let Some(up) = up else { break };
            at = up;
        }
        false
    }

    /// 停下会话 `id`，它的位置换上一个空的，留给下一个（见 [`Core::seat`]），交回它的日志（锁在它手里）；没有开着的是 `None`。它、它派的子代理
    /// 还在做的不停，交回 `ResourceBusy`。
    #[lean]
    pub(super) fn release(&mut self, id: &str, lp: &mut Loop) -> Result<Option<Arc<disk::Out>>, Error> {
        // 编号要拿去拼路径。
        if !fmt::is_uuid(id) {
            return Err(ErrorKind::NotFound.into());
        }
        let Some(i) = self.sessions.iter().position(|s| s.id == id) else { return Ok(None) };
        if self.running(id) || !self.orphan(i as u32, lp) {
            return Err(ErrorKind::ResourceBusy.into());
        }
        self.read_out(i as u32);
        // 编号不能挪，所以留一个空的在那里。子代理的，头没有拿过它的编号：在末尾的直接收走，不然派过几十个就常驻几十格，每格还占一个描述符。
        let kid = self.sessions[i].sub && !self.sessions[i].opened;
        // 有默认还没有写完的先留着，见 [`Core::seat`]：写完了要照编号告诉它。
        let last = kid && i + 1 == self.sessions.len() && self.saving.iter().all(#[cold] |x| x.0.0 as usize != i);
        let blank = if last { None } else { Some(Session::new(NOBODY, PathBuf::new(), PathBuf::new(), String::new(), Log::nowhere()?, St::Idle)) };
        self.stop_jobs(SessionId(i as u32), (0, u32::MAX), None, lp);
        // 它的定时器不能到了下一个会话头上。
        [K_KICK, K_TIME, K_WAKE].iter().for_each(#[cold] |k| lp.timer_del(k | i as u32));
        self.forget(i, lp);
        unkeep(i, &mut self.sessions[i], lp);
        self.shut(i, lp);
        self.dismiss(i as u32);
        self.viewed.retain(#[cold] |&w| w as usize != i);
        let old = match blank {
            Some(mut blank) => {
                blank.sub = kid;
                core::mem::replace(&mut self.sessions[i], blank)
            }
            None => self.sessions.remove(i),
        };
        // 还有默认要写的不收，见 [`Core::seat`]。
        while let Some(k) = self.sessions.len().checked_sub(1)
            && let s = &self.sessions[k]
            && s.id == NOBODY
            && s.sub
            && self.saving.iter().all(#[cold] |x| x.0.0 as usize != k)
        {
            self.sessions.pop();
        }
        self.sessions.shrink_to_fit();
        self.uncarry(id, &old.dir);
        Ok(Some(old.log.out()))
    }

    /// 有会话在删，或者删完了还没有交回。
    pub fn erasing(&self) -> bool {
        !self.erasing.is_empty()
    }

    /// 删完了的，照先后：哪个会话，有没有留下别的文件，或者为什么没删成（空的是有回合在跑）。只交回一次；还有在删的，等它删完一起交。
    #[lean]
    pub fn erased(&mut self) -> Vec<(String, Result<bool, String>)> {
        let take = #[cold] |e: &Erasing| e.lock().unwrap_or_else(PoisonError::into_inner).take();
        if self.erasing.iter().any(#[cold] |e| e.1.lock().unwrap_or_else(PoisonError::into_inner).is_none()) {
            return Vec::new();
        }
        let why = #[cold] |e: Error| match (e.kind(), closed(e.kind())) {
            (ErrorKind::ResourceBusy, _) => String::new(),
            (_, Some(why)) => why.into(),
            _ => fsx::strerror(e.raw_os_error().unwrap_or(0)),
        };
        core::mem::take(&mut self.erasing).into_iter().filter_map(#[cold] |(id, e)| Some((id, take(&e)?.map_err(why)))).collect()
    }
}
