//! 记忆和技能的列表什么时候交给模型（内容见 [`memory`]、[`skills`]）：由谁开的回合都算，在开回合的那一句前面。会话里只记着带过的那一份的指纹
//! （[`Session::told`]）。
//!
//! - 记忆：模型看得到的历史里还没有的才带。后来 AI 改了不再交一遍，请求的前面一字不变；压缩以后再读一遍，变了的才再带。
//! - 技能：每个回合都看一遍，和带过的不一样就交一份完整的。
//!
//! 要读盘，所以会话先停在 [`St::Read`]，在临时的线程里读，说的话排着；读好了照平常说，这时才写进日志。压缩把带过的抄进检查点。

use super::*;
use crate::base::split::{boot, lean};
use crate::core::{memory, skills};

/// 多久还没有读好，排着的话才显示出来：平常不到一毫秒，显示了又收掉，界面会跳一下。
const SHOWN_MS: u64 = 100;

/// 读好的记忆、技能的列表；没有去读的是空的。
pub type Shelf = [String; 2];

/// 读的线程交回的：[`Shelf`] 的两样，读不成的几个技能（见 [`skills::list`]）。
type Read = [String; 3];

/// 正在读的那一次，读的线程也拿着一份。
#[derive(Default)]
pub struct Reading {
    since: u64,
    text: Mutex<Option<Read>>,
}

impl Reading {
    /// 在临时的线程里走的。
    #[boot("turn")]
    #[inline(never)]
    fn put(&self, read: impl FnOnce() -> Read) {
        #[cfg(any(test, feature = "testing"))]
        drop(crate::testkit::HOLD.lock());
        let text = read();
        *self.text.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
    }

    /// 读了好一会儿了。
    #[boot("turn")]
    #[inline(never)]
    pub fn slow(&self) -> bool {
        fmt::mono_ms() - self.since >= SHOWN_MS
    }
}

#[boot("turn")]
#[inline(never)]
fn read(mark: Option<&str>, data: &Path, cwd: &Path, home: Option<PathBuf>, write: bool, list: Option<skills::Search>) -> Read {
    let mut odd = String::new();
    [mark.map_or_else(String::new, |mark| memory::read(data, cwd, home, mark, write)), list.map_or_else(String::new, |s| skills::list(&s, &mut odd)), odd]
}

/// 日志里带着的一份 `text`，`k` 同 [`Session::told`]：去掉标签的原文、指纹。记忆写着的文件夹不在现在的数据目录里的不算带过，两样都是空的。
#[boot("turn")]
#[inline(never)]
pub(super) fn had(k: usize, text: &str, dir: &Path) -> (String, u64) {
    let (text, print) = if k > 0 { let text = skills::bare(text); (text, memory::print(text)) } else { (text, memory::given(text, dir)) };
    (if print > 0 { text.into() } else { String::new() }, print)
}

impl Session {
    /// 开回合的这一句前面可能要带什么，还没有读。
    fn lacks(&self, c: &Conf) -> bool {
        self.off & preset::SHELL == 0 && self.shelf[0].len() + self.shelf[1].len() == 0 && (c.memory.is_some() || !c.skills.as_os_str().is_empty())
    }

    /// 读好了的接在这一句的 `context` 后面；和带过的一样的不带。技能的列表没有带过、也一个都没有的，不用说。带了的，人敲的话（照 `tail` 认）前面写明
    /// 从这里起是他说的，见 [`prompt::WORDS_OF_USER`]。
    #[boot("turn")]
    #[inline(never)]
    pub(super) fn recall(&mut self, tail: &str, context: &mut String) {
        let before = context.len();
        let [mut text, list] = core::mem::take(&mut self.shelf);
        if !text.is_empty() {
            let was = core::mem::replace(&mut self.told[0], memory::print(&text));
            if was != self.told[0] {
                text.insert_str(0, context);
                *context = text;
            }
            self.stale = false;
        }
        let (was, print) = (self.told[1], memory::print(&list));
        let [mut open, mut body, mut close] = [""; 3];
        if !list.is_empty() && was != print && (was > 0 || list != skills::NONE) {
            if was > 0 {
                [open, close] = [skills::CHANGED, skills::CLOSE];
            }
            (body, self.told[1]) = (&list, print);
        }
        let typed = tail.is_empty() || tail.starts_with(PASTED) || tail.starts_with(IMAGES);
        let mark = if typed && !self.sub && context.len() + body.len() > before { prompt::WORDS_OF_USER } else { "" };
        fmt::put(context, &[open, body, close, mark]);
    }
}

impl Core {
    /// 会话 `i` 空着，要开一个回合：先要读记忆、技能的去读，这一句由调用的一方排进 `pending`、`notes`。交回 true 的是现在就能开，正在读的、正忙着的不能。
    #[inline(never)]
    pub(super) fn gate(&mut self, i: usize) -> bool {
        let s = &self.sessions[i];
        if matches!(s.st, St::Idle) && s.lacks(&self.conf) {
            self.read_up(i, true);
        }
        matches!(self.sessions[i].st, St::Idle)
    }

    /// 同 [`Core::gate`]，就地读好。
    pub(super) fn gate_now(&mut self, i: usize) {
        if self.sessions[i].lacks(&self.conf) {
            self.read_up(i, false);
        }
    }

    #[boot("turn")]
    #[inline(never)]
    fn read_up(&mut self, i: usize, wait: bool) {
        let (c, s) = (&self.conf, &mut self.sessions[i]);
        let home = c.env.and_then(|get| get("HOME")).filter(|h| !h.is_empty()).map(PathBuf::from);
        let some = |p: &Path| !p.as_os_str().is_empty();
        let mut list = None;
        if some(&c.skills) {
            let places = skills::places(&c.skills, home.as_deref());
            let preset = if s.cut > 0 { s.rest[meta::PRESET.len()..s.cut].into() } else { String::new() };
            list = Some(skills::Search { places, shipped: c.shipped, cache: c.cache.clone(), fresh: s.told[1] == 0, ephemeral: c.ephemeral, muted: c.muted.clone(), preset });
        }
        let mark = c.memory.filter(|_| (s.told[0] == 0 || s.stale) && s.off & preset::MEMORY == 0 && some(&c.data));
        if list.is_none() && mark.is_none() {
            return;
        }
        let (data, cwd, write) = (c.data.clone(), s.cwd.clone(), !c.ephemeral);
        let read = move || read(mark, &data, &cwd, home, write, list);
        if !wait {
            let [memory, list, _] = read();
            return s.shelf = [memory, list];
        }
        let to = Arc::new(Reading { since: fmt::mono_ms(), ..Reading::default() });
        s.st = St::Read(to.clone());
        // 多半只有这一句：先留好地方，`push` 就不用走少用的那一个。
        s.pending.reserve(1);
        // 叫醒放在最后：主线程一读到就放掉这一段代码，这里不能还走在里面。
        sys::aside(64 << 10, move || {
            to.put(read);
            drop(to);
            ev::poke();
        });
    }

    /// 说的话在等读记忆，还没有写进日志，马上就好：这时没有能接着的会话（[`Core::resumable`]），再过一会儿才有。读得久了的不算，见 [`Core::waiting`]。
    #[cold]
    pub fn opening(&self, s: SessionId) -> bool {
        matches!(&self.sessions[s.0 as usize].st, St::Read(r) if !r.slow())
    }

    /// 有读不成的技能，还没有说过。
    #[inline]
    pub fn odd(&self) -> bool {
        self.odd.as_ref().is_some_and(|o| !o.is_empty())
    }

    /// 读不成的几个技能，头一次读到的那几个，每个后面一个 `/`。只交回一次，以后再读到也不说了。
    #[cold]
    pub fn take_odd(&mut self) -> String {
        self.odd.as_mut().map(core::mem::take).unwrap_or_default()
    }

    /// 离开 [`St::Read`] 的只有这一处：读好了，或者人打断了（`cancel`）。两样都不是的什么都不做；交回 false 的，打断照平常的办。
    ///
    /// 读到的只给这时开的这一轮，接在它头一句的前面。没有开成的（话都收回去了、打断了），读到的不要了，说好等这一轮结束再换的几样当场换，见
    /// [`Core::settle`]：留到下一句的话，那时的预设、技能、记忆可能都不是这一份了。
    #[boot("turn")]
    #[inline(never)]
    pub(super) fn recalled(&mut self, i: usize, lp: &mut Loop, sink: Sink) -> bool {
        let s = &mut self.sessions[i];
        let St::Read(r) = &s.st else { return true };
        let got = r.text.lock().unwrap_or_else(PoisonError::into_inner).take();
        if got.is_none() && !s.cancel {
            return true;
        }
        s.st = St::Idle;
        if let Some([memory, list, odd]) = got {
            s.shelf = [memory, list];
            if !odd.is_empty() {
                self.odd.get_or_insert(odd);
            }
        }
        let s = &mut self.sessions[i];
        let sid = SessionId(i as u32);
        match s.pending.len() {
            _ if s.cancel => return self.unopened(i, lp, sink),
            0 if s.roused() => self.start_request(i, lp, sink),
            0 => _ = self.unopened(i, lp, sink),
            1 => {
                let said = s.pending.pop().unwrap_or_default();
                self.say(sid, said, lp);
            }
            // 几句一起说。
            _ => (#[cold] || {
                let said = core::mem::take(&mut self.sessions[i].pending);
                self.say_all(sid, said, lp);
            })(),
        }
        true
    }

    /// 读着的时候打断的，和话都收回去了的：没有写进日志的话还给人，这一轮没有开成。别处交进来的、没有地方还的（[`Core::keeps`]；
    /// 打断是为了马上发的不算）先写下开这一轮的那一句，照平常打断，它后面又说的照平常还，交回 false。
    #[lean]
    pub(super) fn unopened(&mut self, i: usize, lp: &mut Loop, sink: Sink) -> bool {
        let s = &mut self.sessions[i];
        s.st = St::Idle;
        if s.roused() {
            self.deliver(i, sink);
            return false;
        }
        if self.keeps && !s.now && !s.pending.is_empty() {
            let said = s.pending.remove(0);
            self.push_user(i, &said.text, &said.tail());
            return false;
        }
        s.cancel = false;
        s.leave("interrupted");
        // 同 [`Core::finish_turn`]，日志里不记这一轮。一句话都没有说过的，没有 `meta.json`。
        let write = s.due != 0 && s.log.len() > 0;
        let _ = refresh(s, &mut self.io);
        self.settle(i, lp);
        if write {
            write_meta(&mut self.sessions[i], &self.conf);
        }
        sink(SessionId(i as u32), &Update::TurnEnd { stop: StopReason::Cancelled, error: None });
        // 打断是为了马上发（[`Core::send_now`]）：不等记忆了，下一回合再带。先压缩、再换预设的已经开始压了：压完才轮到它们。
        let s = &self.sessions[i];
        if !s.pending.is_empty() && s.hand.is_none() {
            self.start_request(i, lp, sink);
        }
        true
    }
}
