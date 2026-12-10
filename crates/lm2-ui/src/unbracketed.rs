//! 终端不括起来的粘贴（LM-71）：认得括号粘贴的终端把粘进来的字括在 `ESC [200~`、`ESC [201~` 中间，`term` 交出一个
//! `Event::Paste`；不认得的终端（有的串口、多路复用器、少见的终端）把字一个个当按键送，换行就是回车键，每一行都会被当成
//! 一句发出去。
//!
//! 这里照「一口气到的」认：读按键的线程（`reader.rs`）把不用等就读得到的事件收成一批交给 [`Bursts::end`]。一批里全是打字
//! 的键（字、回车、`Tab`、`Ctrl+J`），并且有一个回车后面还跟着字的，是粘贴：合成一个 `Event::Paste` 交出去，和认得括号粘贴
//! 的终端一样，输入框、抽屉、配置界面照它们收粘贴的规矩办。人打字时一个键一批，回车单独到，照旧是按键。
//!
//! 没有换行的一批（或者只在最后有一个回车）里字多到人打不出来的（[`LONG`] 个以上，又不是按住一个键连出来的），也是粘贴：
//! 单行的密钥、地址就是这样到的。配置界面里光标停在一格上、还没按 `Enter` 编辑时，一个个按键的字全丢，Vim 按键模式下字里的
//! `j`、`k` 还会挪光标，最后的回车落到别的格上（2026-11-28 实测：首次引导的密钥没贴进去，「接口」被换成了别的）。最后的回车
//! 照旧是一个回车键，跟在粘贴后面（脚本、`tmux send-keys` 打一句话再按回车的，照旧发出去；首次引导里是写好这一格）。单行的
//! 粘贴后面隔不到 [`GAP`] 单独到的一个回车也是回车键，不接进粘贴（几行的粘贴照旧接）。
//!
//! 认不准的一种：一批里先是字、最后是回车（输入法上屏和回车一起到；机器卡住时打的字攒成一批；也可能是粘贴被分成了几段，
//! 这一段正好断在回车后面）。这一批先留 [`GAP`]：这期间又到了打字的键，是粘贴；没有，照按键交出去，回车照旧发送。粘贴被分
//! 成几段时，认成粘贴以后隔不到 [`GAP`] 到的下一段接在后面，合成同一个 `Event::Paste`。

use std::time::{Duration, Instant};

use crate::term::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

/// 一批和下一批隔不到这么久，算同一口气到的。终端、伪终端把一大段粘贴分几次送时，两段之间远不到这么久；人在字后面按回车、
/// 粘贴完再按回车，都远不止这么久。
///
/// 原来是 10 毫秒（2026.11.3 的旧版也是），机器一卡、SSH 丢包时一段粘贴的两截隔得比它久，前一截末尾的回车被当成发送
/// （清单丁 5）。2026-11-28 帮手八十三放宽到 40 毫秒，依据：本机的伪终端一段 64 KiB 的粘贴
/// 分 8 到 18 截送，两截之间最多隔 1.7 毫秒（挤满一个核时也是），比这长的停顿来自终端程序、SSH 和网络，量不到，门槛留宽一些；
/// 人打字时单独到的回车不经这里等（[`Bursts::settle`]），只有和字到成一批的回车（输入法上屏连回车）多等这么久。
pub const GAP: Duration = Duration::from_millis(40);

/// 没有换行的一批里有这么多个字，人打不出来：是粘贴（输入法一次上屏的一串、机器卡住时攒成一批的字都到不了这么多；按住一个
/// 键连出来的不算，见 [`long`]）。最短的密钥也远比它长。
pub const LONG: usize = 16;

/// 一个事件在粘贴里算什么。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Piece {
    /// 一个字（连 `Tab`）。
    Char(char),
    /// 回车：`\r`。
    Enter,
    /// `Ctrl+J`：`\n`（终端照原样送换行时 `term` 读成它）。
    LineFeed,
    /// 松开的键：不算字，也不打断粘贴。
    Release,
    /// 不是打字的键（方向键、带 `Ctrl`、`Alt` 的、`Esc`）和别的事件。
    Other,
}

impl Piece {
    fn of(event: &Event) -> Piece {
        let Event::Key(key) = event else {
            return Piece::Other;
        };
        if key.kind == KeyEventKind::Release {
            return Piece::Release;
        }
        match key.code {
            KeyCode::Char(c) if without_shift(key.modifiers).is_empty() => Piece::Char(c),
            KeyCode::Char('j') if key.modifiers == KeyModifiers::CONTROL => Piece::LineFeed,
            KeyCode::Enter if key.modifiers.is_empty() => Piece::Enter,
            KeyCode::Tab if key.modifiers.is_empty() => Piece::Char('\t'),
            _ => Piece::Other,
        }
    }

    fn newline(self) -> bool {
        matches!(self, Piece::Enter | Piece::LineFeed)
    }

    fn typed(self) -> bool {
        self != Piece::Other
    }
}

/// 留着的那一批。
enum Held {
    /// 没有留着的。
    None,
    /// 先是字、最后是回车的那一批：等 [`GAP`] 看后面还有没有字。
    Keys(Vec<Event>),
    /// 认成了粘贴：等 [`GAP`] 看后面还有没有下一段。
    Paste(String),
}

/// 一批批收终端的事件，认出不括起来的粘贴（见模块的说明）。
pub struct Bursts {
    held: Held,
    /// 留着的等到这一刻。
    until: Option<Instant>,
    /// 上一批照按键交出去的、全是打字的键的那一批是什么时候到齐的：下一批打头是回车时，看它是不是紧接着这一批（同一段粘贴
    /// 断在了回车前面）。
    typed_at: Option<Instant>,
}

impl Default for Bursts {
    fn default() -> Bursts {
        Bursts {
            held: Held::None,
            until: None,
            typed_at: None,
        }
    }
}

impl Bursts {
    /// 一批到齐了（`now` 是到齐的时刻）：交回现在就该交出去的事件，照先后；认不准的、认成粘贴的先留着，等到 [`Bursts::until`]
    /// 再 [`Bursts::release`]。
    pub fn end(&mut self, burst: Vec<Event>, now: Instant) -> Vec<Event> {
        if burst.is_empty() {
            return Vec::new();
        }
        let typed = burst.iter().all(|e| Piece::of(e).typed());
        let soon = self.until.is_some_and(|until| now <= until);
        let mut out = Vec::new();
        match std::mem::replace(&mut self.held, Held::None) {
            // 接着上一段的粘贴；单行的粘贴后面单独到的回车不接（模块的说明）。
            Held::Paste(mut text) if typed && soon && !lone_enter(&text, &burst) => {
                append(&mut text, &burst);
                return self.hold(Held::Paste(text), now, out);
            }
            // 先是字、最后是回车的那一批后面又到了字：连起来再认。
            Held::Keys(mut keys) if typed && soon => {
                keys.extend(burst);
                return self.settle(keys, now, out);
            }
            held => out.extend(release(held)),
        }
        self.until = None;
        if !typed {
            self.typed_at = None;
            out.extend(burst);
            return out;
        }
        // 打头的回车照旧是发送（人打完字按回车、紧接着又粘贴或者打了字，机器卡的时候会和后面的字到成一批），后面的另认。
        // 只有紧接着上一批打字的键（隔不到 [`GAP`]）到的，才是一段粘贴断在了回车前面，回车算换行。
        let mut burst = burst;
        let joined = self
            .typed_at
            .is_some_and(|at| now.saturating_duration_since(at) <= GAP);
        let first = burst.iter().position(|e| Piece::of(e) != Piece::Release);
        if !joined
            && let Some(first) = first
            && Piece::of(&burst[first]).newline()
        {
            let rest = burst.split_off(first + 1);
            out.extend(burst);
            self.typed_at = None;
            if rest.is_empty() {
                return out;
            }
            burst = rest;
        }
        self.settle(burst, now, out)
    }

    /// 留着的要等到什么时候；没有留着的是 `None`。
    pub fn until(&self) -> Option<Instant> {
        self.until
    }

    /// 留着的都交出去（到点了，或者要停下、要交别的话了）：认成粘贴的是一个 `Event::Paste`，别的照原样。
    pub fn release(&mut self) -> Vec<Event> {
        self.until = None;
        release(std::mem::replace(&mut self.held, Held::None))
    }

    /// 全是打字的键的一批：照样子交出去或者留着。
    fn settle(&mut self, keys: Vec<Event>, now: Instant, mut out: Vec<Event>) -> Vec<Event> {
        let pieces: Vec<Piece> = keys.iter().map(Piece::of).collect();
        // 有一个回车后面还跟着字（或者又一个回车）：粘贴。
        let pasted = pieces
            .iter()
            .position(|p| p.newline())
            .is_some_and(|first| {
                pieces[first + 1..]
                    .iter()
                    .any(|p| p.newline() || matches!(p, Piece::Char(_)))
            });
        // 先是字、最后是回车：认不准，等一会儿（一长串字的，到点交出去时是粘贴加一个回车，见 [`release`]）。
        let trailing = pieces
            .iter()
            .rev()
            .find(|p| **p != Piece::Release)
            .is_some_and(|p| p.newline())
            && pieces.iter().any(|p| matches!(p, Piece::Char(_)));
        // 没有换行的一长串字：也是粘贴（模块的说明）。
        if pasted || (!trailing && long(&keys)) {
            let mut text = String::new();
            append(&mut text, &keys);
            return self.hold(Held::Paste(text), now, out);
        }
        if trailing {
            return self.hold(Held::Keys(keys), now, out);
        }
        self.typed_at = Some(now);
        out.extend(keys);
        out
    }

    fn hold(&mut self, held: Held, now: Instant, out: Vec<Event>) -> Vec<Event> {
        self.held = held;
        self.until = Some(now + GAP);
        out
    }
}

/// 留着的交出去的样子。
fn release(held: Held) -> Vec<Event> {
    match held {
        Held::None => Vec::new(),
        // 一长串字、最后是回车：字是粘贴，回车照旧是回车键。
        Held::Keys(mut keys) if long(&keys) => {
            let at = keys
                .iter()
                .rposition(|e| Piece::of(e).newline())
                .unwrap_or(keys.len());
            let enter = keys.split_off(at);
            let mut text = String::new();
            append(&mut text, &keys);
            let mut out = vec![pasted(&text)];
            out.extend(enter);
            out
        }
        Held::Keys(keys) => keys,
        Held::Paste(text) => vec![pasted(&text)],
    }
}

/// 留着的单行粘贴 `text` 后面到的这一批只是回车：是人（脚本）按的回车键，不是粘贴的一段。
fn lone_enter(text: &str, burst: &[Event]) -> bool {
    !text.contains(['\r', '\n'])
        && burst
            .iter()
            .all(|e| matches!(Piece::of(e), Piece::Enter | Piece::Release))
}

/// 粘贴：换行一律写成 `\n`，挨着的 `\r\n` 算一个（两段的交界正好在中间也一样）。
fn pasted(text: &str) -> Event {
    Event::Paste(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// 一批打字的键照终端送的字接在粘贴后面：回车是 `\r`，`Ctrl+J` 是 `\n`（交出去时再换，见 [`release`]）；松开的键不算。
fn append(text: &mut String, keys: &[Event]) {
    for key in keys {
        match Piece::of(key) {
            Piece::Char(c) => text.push(c),
            Piece::Enter => text.push('\r'),
            Piece::LineFeed => text.push('\n'),
            Piece::Release | Piece::Other => {}
        }
    }
}

/// 一批里的字有没有 [`LONG`] 个，又不全是同一个字（按住一个键不放、机器卡住时攒成一批的，照按键：Vim 按键模式下按住 `j`
/// 往下翻的照旧往下翻）。
fn long(keys: &[Event]) -> bool {
    let mut chars = keys.iter().filter_map(|e| match Piece::of(e) {
        Piece::Char(c) => Some(c),
        _ => None,
    });
    let Some(first) = chars.next() else {
        return false;
    };
    let (mut count, mut same) = (1, true);
    for c in chars {
        count += 1;
        same &= c == first;
    }
    count >= LONG && !same
}

/// 去掉 `Shift` 以后的修饰键（`term` 的修饰键没有 `difference`）。
fn without_shift(mut modifiers: KeyModifiers) -> KeyModifiers {
    modifiers.remove(KeyModifiers::SHIFT);
    modifiers
}

#[cfg(test)]
mod tests;
