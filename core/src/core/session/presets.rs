//! 会话里换预设，和 `/preset` 要列的几张。换了的从下一句话起算数，日志里记一行，重开会话时照最后一行还原（见 [`super::scan`]）。

use crate::base::split::lean;
use super::{Core, Hand, K_WAKE, Said, SessionId, St, keep, recall_facts, refresh};
use crate::base::{ev::Loop, fmt};
use crate::core::meta;
use crate::core::preset::{self, FULL};
use crate::core::{conf, edit, prompt};

/// `/preset` 列的一张。
pub struct Preset<'a> {
    pub name: &'a str,
    /// 会话正在用它；用着的和配置里现在写的不一样；配置里已经没有它。
    pub now: bool,
    pub edited: bool,
    pub gone: bool,
    /// 新会话默认用它。
    pub usual: bool,
}

/// 没有记着预设的，是全部功能。
const USED: &str = "{\"name\":\"full\"}";

/// 会话记着的那一格。
#[cold]
pub(super) fn worn(rest: &str, cut: usize) -> &str {
    if cut == 0 { USED } else { &rest[meta::PRESET.len()..cut] }
}

impl Core {
    /// 叫 `name` 的那一张；没有的是 `None`。
    #[cold]
    pub(super) fn wanted(&self, name: &str) -> Option<String> {
        preset::find(name, &self.conf.file("config.toml").unwrap_or_default())
    }

    /// 会话正在用的叫什么。
    #[cold]
    pub fn preset(&self, sid: SessionId) -> String {
        let s = &self.sessions[sid.0 as usize];
        preset::name(worn(&s.rest, s.cut))
    }

    /// 能用的几张叫什么，中间隔着 `gap`。
    #[lean]
    pub fn preset_names(&self, gap: &str) -> String {
        let (text, mut all) = (self.conf.file("config.toml").unwrap_or_default(), String::new());
        for n in preset::names(&text) {
            if preset::find(&n, &text).is_some() {
                let gap = if all.is_empty() { "" } else { gap };
                fmt::put(&mut all, &[gap, &n]);
            }
        }
        all
    }

    /// 自带的两张，再是配置里的几张，照名字排好交给 `f`；最后是会话用着的、配置里已经没有的。
    #[lean]
    pub fn presets(&self, sid: SessionId, f: &mut dyn FnMut(&Preset)) {
        let s = &self.sessions[sid.0 as usize];
        let (text, worn) = (self.conf.file("config.toml").unwrap_or_default(), worn(&s.rest, s.cut));
        let (own, usual) = (preset::name(worn), preset::name(&self.conf.preset));
        let mut names = preset::names(&text);
        if !own.is_empty() && !names.contains(&own) {
            names.push(own.clone());
        }
        for name in &names {
            let (now, found) = (*name == own, preset::find(name, &text));
            let gone = found.is_none();
            if gone && !now {
                continue;
            }
            let raw = found.as_deref().unwrap_or(worn);
            f(&Preset { name, now, edited: now && raw != worn, gone, usual: *name == if usual.is_empty() { FULL } else { &usual } });
        }
    }

    /// 会话空闲：没有在回答，也没有在压缩，换预设当场就换。
    pub(crate) fn steady(&self, sid: SessionId) -> bool {
        matches!(self.sessions[sid.0 as usize].st, St::Idle)
    }

    /// 换成叫 `name` 的那一张以前要不要问：真的换了一张，又有可以压缩的内容（模型服务的缓存从头算起）。没有这一张的是 `None`。
    #[lean]
    pub fn breaks(&mut self, sid: SessionId, name: &str) -> Option<bool> {
        let (raw, i) = (self.wanted(name)?, sid.0 as usize);
        let s = &mut self.sessions[i];
        // 已经在压的不问：缓存反正要断。正在回答的不重读日志：它一直是新的，还有一行没写完。
        let asks = raw != worn(&s.rest, s.cut) && s.hand.is_none() && (!matches!(s.st, St::Idle) || refresh(s, &mut self.io).is_ok());
        if asks && self.foldable(i, Hand { asked: String::new(), then: Some(Default::default()) }) {
            self.sessions[i].hand = None;
            return Some(true);
        }
        Some(false)
    }

    /// 会话从下一句话起用叫 `name` 的那一张；正在回答、压缩的，等这一轮结束再换，见 [`Core::soon`]。`usual` 是也设为默认，写成了没有看
    /// [`Core::kept`]。选的就是正在用的、也没有改过的，会话不变，交回 false。
    #[lean]
    pub fn set_preset(&mut self, sid: SessionId, name: &str, usual: bool, lp: &mut Loop) -> bool {
        let Some(raw) = self.wanted(name) else { return false };
        if self.steady(sid) { self.wear(sid, raw, usual, lp) } else { self.wait(sid, raw, usual, false) }
    }

    /// 等着这一轮结束再换的那一张叫什么；没有的是空的。
    #[cold]
    pub fn soon(&self, sid: SessionId) -> String {
        self.later.iter().find(#[cold] |x| x.0 == sid).map_or(String::new(), #[cold] |x| preset::name(&x.1))
    }

    /// 等这一轮结束再换成 `raw`，原来等着的不算了；选的就是正在用的，等于不换。`fold` 是先压缩。默认的当场就设。交回和原来说好的变了没有。
    #[lean]
    fn wait(&mut self, sid: SessionId, raw: String, usual: bool, fold: bool) -> bool {
        let n = self.later.len();
        self.later.retain(#[cold] |x| x.0 != sid);
        let s = &mut self.sessions[sid.0 as usize];
        let had = self.later.len() < n || s.hand.as_mut().is_some_and(#[cold] |h| h.then.take().is_some());
        let new = raw != worn(&s.rest, s.cut);
        if new {
            s.due |= 1 << Core::LATER;
            self.later.push((sid, raw.clone(), fold));
        }
        if usual {
            self.usual(sid, Core::USUAL, raw);
        }
        new || had
    }

    /// 以后新开的会话用 `raw` 那一张。`kind` 见 [`Core::kept`]。
    #[lean]
    fn usual(&mut self, sid: SessionId, kind: usize, raw: String) {
        let name = preset::name(&raw);
        // 又选了默认的：正在删的写完了，默认不用再照文件里的。
        self.saving.iter_mut().for_each(#[cold] |x| x.3 = false);
        self.saving.push((sid, kind, Some(self.conf.save(conf::DEFAULT.into(), edit::quote(&name).unwrap_or_default())), false));
        self.conf.preset = if name == FULL { String::new() } else { raw };
    }

    /// 这一轮结束了、没有开成：读到了没有用上的记忆、技能不要了，换过的几样记进日志，等着的预设这时换。一句话都没有说过的不记，见 [`Core::adopt`]。
    #[cold]
    pub(super) fn settle(&mut self, i: usize, lp: &mut Loop) {
        let s = &mut self.sessions[i];
        s.shelf = Default::default();
        s.due &= !(1 << Core::LATER);
        if s.log.len() > 0 {
            super::pick::note(s, &mut self.pen);
        }
        self.change_over(i, lp);
    }

    /// 会话空下来了：等着的那一张这时换，说好先压缩的先压。
    #[lean]
    pub(super) fn change_over(&mut self, i: usize, lp: &mut Loop) {
        let Some(k) = self.later.iter().position(#[cold] |x| x.0.0 as usize == i) else { return };
        let (sid, raw, fold) = self.later.remove(k);
        if !fold || !self.squeeze(sid, Hand { asked: String::new(), then: Some((raw.clone(), false)) }, lp) {
            self.sessions[i].hand = None;
            self.after(sid, raw, false, lp);
        }
    }

    /// 首次引导里设了默认的：引导以前就开好了的这个会话也用它。命令行上写了别的预设的，照命令行。
    #[lean]
    pub fn guided(&mut self, sid: SessionId, lp: &mut Loop) {
        let s = &self.sessions[sid.0 as usize];
        if s.cut == 0 && s.log.len() == 0 && !self.conf.preset.is_empty() {
            self.wear(sid, self.conf.preset.clone(), false, lp);
        }
    }

    /// 会话换成新会话用的那一张。给 [`crate::Agent`]：有哪几件工具由用它的程序说了算，不看会话记着的。
    pub(crate) fn dress(&mut self, sid: SessionId, lp: &mut Loop) {
        self.wear(sid, self.conf.preset.clone(), false, lp);
    }

    /// 从配置里去掉叫 `name` 的那一张，写成了没有看 [`Core::kept`]。是默认的，以后新开的用全部功能。用着它的会话照自己记着的走；还没说过话的换成默认的。
    #[lean]
    pub fn drop_preset(&mut self, sid: SessionId, name: &str, lp: &mut Loop) {
        let gone = name.to_owned();
        let saving = self.conf.change(Box::new(#[cold] move |was| preset::dropped(was, &gone)));
        let usual = preset::name(&self.conf.preset) == name;
        if usual {
            self.conf.preset = self.conf.usual();
        }
        self.saving.push((sid, Core::DROPPED, Some(saving), usual));
        // 正在读记忆的，头一句已经说了，只是还没有写下。
        if self.preset(sid) == name && self.steady(sid) && self.sessions[sid.0 as usize].log.len() == 0 {
            let raw = if self.conf.preset.is_empty() { USED.into() } else { self.conf.preset.clone() };
            self.wear(sid, raw, false, lp);
        }
    }

    /// 先压缩，压完再换成叫 `name` 的那一张：反过来的话，压缩以前的内容还要照新的算一遍。正在回答的，等这一轮结束再做。没有可压的、正在压的
    /// 交回 false，什么都不做。
    #[lean]
    pub fn compact_then(&mut self, sid: SessionId, name: &str, usual: bool, lp: &mut Loop) -> bool {
        let Some(raw) = self.wanted(name) else { return false };
        if !self.steady(sid) {
            return !self.compacting(sid) && self.wait(sid, raw, usual, true);
        }
        self.squeeze(sid, Hand { asked: String::new(), then: Some((raw, usual)) }, lp)
    }

    /// 压完了：换。
    #[cold]
    pub(super) fn after(&mut self, sid: SessionId, raw: String, usual: bool, lp: &mut Loop) {
        self.wear(sid, raw, usual, lp);
        // 只换当前会话的，头也要说一声；正在写的默认写完了自己会说。
        if !usual {
            self.saving.push((sid, Core::PRESET, None, false));
        }
    }

    /// 交回会话真的换了没有。
    #[lean]
    fn wear(&mut self, sid: SessionId, raw: String, usual: bool, lp: &mut Loop) -> bool {
        let s = &mut self.sessions[sid.0 as usize];
        let new = raw != worn(&s.rest, s.cut);
        if new {
            keep(s, &raw);
            // 关着的几样，压缩的时候没有抄，模型那边已经没有了：又开了的要重新带。
            recall_facts(s, 0, s.log.len(), prompt::ALL_FACTS, &mut self.io);
            // 它到点会替人开一轮：关掉了就不能再开，压缩的时候到了点、还没交出去的也一样，其中人开循环的那一句还给人。模型那边照 `/stop`
            // 停掉的说（见 [`Core::start_request`]）。
            if preset::denied(s.off, "schedule_wakeup") {
                s.stilled();
                s.wake = None;
                for k in (0..s.notes.len()).rev() {
                    if s.notes[k].waking() {
                        let n = s.notes.remove(k);
                        if n.opens() {
                            s.back.push(Said::of(String::new(), &n.tail));
                        }
                    }
                }
                lp.timer_del(K_WAKE | sid.0);
            }
            // 一句话都没有说过的，头一行自己带着。
            if s.log.len() > 0 {
                self.adopt(sid.0 as usize, Core::PRESET);
            }
            self.unwake(sid.0 as usize, false);
        }
        if usual {
            self.usual(sid, if new { Core::PRESET } else { Core::USUAL }, raw);
        }
        new
    }
}
