//! 图形界面另外要向会话问的几样，终端的界面不用。

use std::fs::File;

use super::kids::{Halt, Kid};
use super::crew::Doing;
use super::{Core, Mate, SessionId, call_args, hush};
use crate::base::disk::Out;
#[cfg(target_os = "android")]
use crate::base::fsx;
use crate::base::ev::Loop;
use crate::base::{fmt, json};
use crate::base::split::{apart, lean};
use crate::core::tools::wakeup::Pace;
use crate::core::{conf, door, edit, jobs, log, preset};

/// 挂着的循环、定时。
pub struct Looped<'a> {
    pub id: u32,
    /// `fixed` 每隔这么多秒一次，`dynamic` 由模型定下一次，`once` 是模型自己约的一次。
    pub pace: &'static str,
    pub every: u64,
    pub prompt: &'a str,
    /// 做什么也由模型定，`prompt` 是程序写的。
    pub auto: bool,
    /// 下一次的毫秒时刻；0 是还没有定。
    pub at: u64,
    /// 交过几次。
    pub count: u32,
}

impl Core {
    /// 会话 `s` 挂着的循环、定时。
    #[lean]
    pub fn looped(&self, s: SessionId) -> Option<Looped<'_>> {
        let s = &self.sessions[s.0 as usize];
        let w = s.wake.as_ref()?;
        let (pace, every) = match w.pace {
            Pace::Once => (apart!("cold", "once"), 0),
            Pace::Every(ms) => ("fixed", ms / self.second_ms.max(1)),
            Pace::Own | Pace::Auto => ("dynamic", 0),
        };
        Some(Looped { id: w.id, pace, every, prompt: &w.prompt, auto: w.pace == Pace::Auto, at: w.at, count: w.given })
    }

    /// 会话 `s` 在跑的后台命令的编号，和它派的、还没有做完的子代理，前面是编号。做完了、正和人说话的也算，不知道做了多久。
    #[lean]
    pub fn at_work(&self, s: SessionId) -> (Vec<u32>, Vec<(u32, Mate<'_>)>) {
        let jobs = self.jobs.iter().filter(#[cold] |j| j.session == s.0).map(#[cold] |j| j.n).collect();
        let own = self.kids.iter().filter(#[cold] |k| k.parent == s.0 && (k.owed || k.hail > 0 || !self.still(k.at as usize))).map(#[cold] |k| {
            let (sid, (doing, busy, tool, said)) = (SessionId(k.at), self.doing(k));
            let ms = (k.owed && (busy || doing == Doing::Queued)).then(#[cold] || fmt::mono_ms() - k.t0);
            (k.n, Mate { sid, title: self.name(sid).unwrap_or(&k.title), fork: self.log(sid).forked(), depth: 1, folded: 0, doing, tool, said, busy, tokens: k.tokens, ms, over: false })
        });
        (jobs, own.collect())
    }

    /// 人切进去看一个子代理，它的会话是 `id`：开着的就是它；放开了的重新打开，不接着做（见 [`Core::shelve`]），读完以前 [`Core::loading`] 是真的。看着
    /// 的时候，它和派它的几层都不放开，撤掉了的除外。
    #[lean]
    pub fn watch(&mut self, id: &str, lp: &mut Loop) -> Result<SessionId, &'static str> {
        let open = self.sessions.iter().any(#[cold] |s| s.id == id);
        let sid = self.revive(id, lp)?;
        if !open {
            self.shelve(sid.0 as usize, lp);
        }
        if !self.viewed.contains(&sid.0) {
            self.viewed.push(sid.0);
        }
        Ok(sid)
    }

    /// 不看 `s` 了：做完了的当场放开，还在做的照平常。
    #[lean]
    pub fn unwatch(&mut self, s: SessionId, lp: &mut Loop) {
        let n = self.viewed.len();
        self.viewed.retain(#[cold] |&w| w != s.0);
        if self.viewed.len() == n {
            return;
        }
        self.mind(lp, &mut hush);
        let i = s.0 as usize;
        if let Some(own) = self.sessions.get(i).filter(#[cold] |own| own.sub && !own.opened)
            && !self.led(s)
        {
            let id = own.id.clone();
            self.drop_unread(&id, lp);
        }
    }

    /// 人要和会话 `s` 派的第 `n` 个说话：是哪个会话，放开了的重新打开，说完了照平常放开。停下了的、打不开的是 `None`。
    #[lean]
    pub fn address(&mut self, s: SessionId, n: u32, lp: &mut Loop) -> Option<SessionId> {
        let k = match self.kids.iter().position(#[cold] |k| k.parent == s.0 && k.n == n) {
            Some(k) => k,
            None => {
                let (id, title, false) = self.sent(s.0 as usize, n)? else { return None };
                let at = self.revive(&id, lp).ok()?;
                if !self.enroll(s.0 as usize, at.0, n, &title) {
                    return None;
                }
                self.kids.len() - 1
            }
        };
        let Kid { at, halt, .. } = self.kids[k];
        (halt == Halt::No).then_some(SessionId(at))
    }

    /// 打断会话 `s` 正在进行的一轮，不停掉它；等着的几句接着另开一轮说。交回有没有在进行的。
    #[lean]
    pub fn interrupt(&mut self, s: SessionId, lp: &mut Loop) -> bool {
        let on = self.busy(s);
        if on {
            self.cancel(s, lp);
            let own = &mut self.sessions[s.0 as usize];
            own.now = !own.pending.is_empty();
        }
        on
    }

    /// 会话 `id` 派的、派的再派的，还开着的里面有没有在做的。`lp` 是要停下它们：人直接说的那几轮不欠报告，[`Core::wind_down`] 停 `id` 时不管。
    #[lean]
    pub fn below(&mut self, id: &str, mut lp: Option<&mut Loop>) -> bool {
        let mut any = false;
        for i in 0..self.sessions.len() {
            let s = &self.sessions[i];
            if s.id != id && self.running(&s.id) && self.under(&s.id, id) {
                any = true;
                if let Some(lp) = &mut lp {
                    self.wind_down(SessionId(i as u32), lp);
                }
            }
        }
        any
    }

    /// 同 [`Core::halt_mate`]，做完了、正和人说话的也停：那样的不另报告。
    #[lean]
    pub fn halt_any(&mut self, s: SessionId, lp: &mut Loop) {
        if let Some(k) = self.kids.iter().position(#[cold] |k| k.at == s.0 && k.halt == Halt::No) {
            self.halt_kid(k, Halt::User, lp);
        }
    }

    /// 日志第 `line` 行的结果启动的那条后台命令：说明、原文；找不到的是空的。
    #[lean]
    pub fn job_call(&self, s: SessionId, line: u32) -> [String; 2] {
        let (log, mut said) = (&self.sessions[s.0 as usize].log, [const { String::new() }; 2]);
        let before = &log.entries()[..line as usize];
        // 认是第几个调用，同 [`Core::job_command`]。
        if let Some(a) = before.iter().rposition(#[cold] |e| e.kind == log::ASSISTANT) {
            let args = call_args(log, a, before[a..].iter().filter(#[cold] |e| e.kind == log::TOOL).count(), &mut [0; 4096]);
            for (out, key) in said.iter_mut().zip(["description", "command"]) {
                json::get(&args, &[key]).map(#[cold] |v| v.unescape_into(out));
            }
        }
        said
    }

    /// 日志第 `at` 行那条回报的正文后面的几格，写成一个 JSON 对象。只读行尾，正文多长都一样快。
    #[lean]
    pub fn job_ending(&self, s: SessionId, at: usize) -> String {
        let log = &self.sessions[s.0 as usize].log;
        let (len, mut n) = (log.line_len(at), log::NEAR);
        loop {
            n = len.min(n * 2);
            let mut raw = vec![0; n];
            log.read_part(at, len - n, &mut raw);
            // 字符串里的引号都转义了，认不错。
            let from = fmt::find(&raw, apart!("cold", "\",\"job\":").as_bytes());
            if from.is_none() && n < len {
                continue;
            }
            if let Some(from) = from {
                raw.drain(..=from);
                raw[0] = b'{';
            }
            return String::from_utf8(raw).unwrap_or_default();
        }
    }

    /// 日志第 `line` 行启动的那条后台命令一共输出了多少字节，和其中的最后一截，至多 `most` 个；文件没了的是 `None`。
    #[lean]
    pub fn job_tail(&self, s: SessionId, line: u32, most: u64) -> Option<(u64, Vec<u8>)> {
        let (path, mut buf) = (jobs::path(&self.sessions[s.0 as usize].dir, self.job_no(s, line) as u64), Vec::new());
        // 开它的办法同 [`jobs::recent`]；合成一个函数，电脑上的程序会变。
        let file = File::open(&path);
        #[cfg(target_os = "android")]
        let file = file.or_else(|e| fsx::held(path.as_ref()).ok_or(e));
        let (size, _) = Out::of(file.ok()?).ok()?.tail(most, &mut buf).ok()?;
        Some((size, buf))
    }

    /// 会话 `id` 有几封别的会话发来的信还没有读；开着的当场就收，不算。
    #[cold]
    pub fn mail(&self, id: &str) -> usize {
        if self.sessions.iter().any(#[cold] |s| s.id == id) { 0 } else { door::unread(&self.session_dir(id)) }
    }

    /// 能用的几张预设，新会话默认用的叫什么，配置里写着的默认叫什么（没有写的是空的）。
    #[lean]
    pub fn all_presets(&self) -> (Vec<String>, String, String) {
        let text = self.conf.file("config.toml").unwrap_or_default();
        let mut names = preset::names(&text);
        names.retain(#[cold] |n| preset::find(n, &text).is_some());
        let usual = preset::name(&self.conf.preset);
        (names, if usual.is_empty() { preset::FULL.into() } else { usual }, edit::get(&text, conf::DEFAULT).unwrap_or_default())
    }
}
