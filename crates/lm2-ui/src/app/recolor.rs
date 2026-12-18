//! 终端的配色变了，界面跟着变：启动时问过一次终端的颜色（`run.rs`），以后在这几个时候再问一次：
//! - 终端窗口重新得到焦点（`?1004` 报的 `FocusGained`，进全屏时打开，`terminal.rs`）；
//! - 空闲了 [`IDLE`] 以后的头一次按键（不离开终端就换了配色的，例如用快捷键换壁纸；tmux 没开 `focus-events` 的也靠它）；
//! - `/color`。
//!
//! 都只是再写一次同一句问话（`theme::ask`，主循环写，`run.rs`）；回话照启动时那一条路认、换色、记下（`colors.rs`），答的和
//! 现在用的一样的什么都不做、不重画。上一轮还没答完（问句最后那一句 DA1 还没到）的不再问，免得焦点来回抖时叠着问；过了
//! [`ANSWER_WAIT`] 还没答完的当它不会答了。
//!
//! 不为它定时醒：空闲时什么都不看，按键来了才看一眼上一次按键、上一次问是什么时候。
//!
//! 终端颜色变化的通知（`?2031`）不开：kitty 只在终端配置的底色深浅翻转时才通知（读它的源码 `window.py`），换一张同样是深色的
//! 壁纸不通知；有焦点和空闲后按键两条就够了。

use std::time::{Duration, Instant};

use crate::term::event::{Event, KeyEventKind};
use crate::theme::Which;
use crate::transcript::Kind;

/// 两次按键隔了这么久，后一次按键时重问颜色。换配色的那一下（按快捷键、等换壁纸的工具把终端的颜色设好、看一眼）手离开键盘
/// 总有几秒；再短，平常打字停一下就要问一次（问一次是二十来句转义、终端一口气回，花销很小，但没必要）。
pub const IDLE: Duration = Duration::from_secs(5);

/// 问了这么久还没答完（DA1 没到）的，当终端不会答了：下一次可以再问。终端答话通常在几毫秒到几十毫秒；问键盘协议时等 DA1 也是
/// 最多两秒（`term/source.rs`）。
pub const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// 重问颜色的账。
#[derive(Debug, Default)]
pub struct Recolor {
    /// 这个进程自己问过终端颜色（全屏界面、不是设置页的子进程、不是 shell 集成）：只有这样才重问。
    live: bool,
    /// 要问：主循环办完这一批写出问句（[`Recolor::take_wanted`]）。
    wanted: bool,
    /// 问了、还没答完的那一轮。
    round: Option<Round>,
    /// 上一次按键的时刻。
    key_at: Option<Instant>,
    /// 上一次问的时刻（答没答完都算）。
    asked_at: Option<Instant>,
    /// 颜色真的换了、`/color` 写了一行：屏幕要重画（主循环取走，[`Recolor::take_repaint`]）。
    pub repaint: bool,
}

/// 问出去的一轮。
#[derive(Debug, Clone, Copy)]
struct Round {
    /// 什么时候问的。
    at: Instant,
    /// 是 `/color` 问的：答完了在正文里写一行。
    command: bool,
    /// 这一轮终端答了底色（问的最后一个颜色）。
    heard: bool,
    /// 这一轮答的颜色和原来的不一样。
    changed: bool,
}

/// `/color` 那一轮的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// 终端的配色换了，界面换了。
    Changed,
    /// 和原来一样。
    Same,
    /// 终端不答颜色。
    Silent,
}

impl Round {
    fn new(at: Instant, command: bool) -> Round {
        Round {
            at,
            command,
            heard: false,
            changed: false,
        }
    }
}

impl Recolor {
    /// 进了全屏、写出了启动时那一句问话（`run.rs`）：从此重问；启动这一轮没答完以前不再问。
    pub fn start(&mut self, now: Instant) {
        self.live = true;
        self.round = Some(Round::new(now, false));
        self.asked_at = Some(now);
    }

    /// 主循环办完一条以后（`run.rs` 的 `deliver`）：屏幕要不要重画，交回以后记成不用了。
    pub fn take_repaint(&mut self) -> bool {
        std::mem::take(&mut self.repaint)
    }

    /// 主循环办完一批以后：要问的交回真，记成没有要问的了。
    pub fn take_wanted(&mut self) -> bool {
        std::mem::take(&mut self.wanted)
    }

    /// 要问一次：上一轮还没答完（[`ANSWER_WAIT`] 以内）的不再问，`/color` 的记在那一轮上，答完了照样写那一行。交回问没问。
    fn want(&mut self, now: Instant, command: bool) -> bool {
        if !self.live {
            return false;
        }
        if let Some(round) = self.round.as_mut()
            && now.saturating_duration_since(round.at) < ANSWER_WAIT
        {
            round.command |= command;
            return false;
        }
        self.round = Some(Round::new(now, command));
        self.asked_at = Some(now);
        self.wanted = true;
        true
    }

    /// 来了一个终端事件：重新得到焦点的问；按下的键离上一次按键过了 [`IDLE`]、离上一次问也过了 [`IDLE`] 的问。
    fn event(&mut self, event: &Event, now: Instant) {
        match event {
            Event::FocusGained => {
                self.want(now, false);
            }
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                let idle = self
                    .key_at
                    .is_some_and(|at| now.saturating_duration_since(at) >= IDLE);
                let asked_long_ago = self
                    .asked_at
                    .is_none_or(|at| now.saturating_duration_since(at) >= IDLE);
                self.key_at = Some(now);
                if idle && asked_long_ago {
                    self.want(now, false);
                }
            }
            _ => {}
        }
    }

    /// 终端回了一句颜色（`changed`：这一句让颜色换了）。一轮答完了（DA1 到了）交回 `/color` 那一轮的结果；别的是 `None`。
    pub fn heard(&mut self, which: Which, changed: bool) -> Option<Outcome> {
        let round = self.round.as_mut()?;
        round.changed |= changed;
        match which {
            Which::Bg => round.heard = true,
            Which::End => {
                let round = self.round.take()?;
                return round.command.then_some(match (round.heard, round.changed) {
                    (false, _) => Outcome::Silent,
                    (true, true) => Outcome::Changed,
                    (true, false) => Outcome::Same,
                });
            }
            Which::Fg | Which::Palette(_) => {}
        }
        None
    }
}

impl super::App {
    /// 一个终端事件来了（[`super::App::handle`] 先看它）：到了重问颜色的时候记下要问（[`Recolor::event`]）。
    pub(super) fn recolor_on(&mut self, event: &Event) {
        if self.recolor.live {
            self.recolor.event(event, Instant::now());
        }
    }

    /// `/color`：重问终端的颜色，答完了在正文里写一行（[`super::App::color_outcome`]）。不重问的（shell 集成、设置页）说一声。
    pub(super) fn recolor_command(&mut self) {
        if !self.recolor.live {
            let text = self.config.text_one("colors_unasked");
            self.talk.transcript.note(Kind::Note, text);
            return;
        }
        self.recolor.want(Instant::now(), true);
    }

    /// `/color` 那一轮答完了：正文里写一行。
    pub(super) fn color_outcome(&mut self, outcome: Outcome) {
        let text = self.config.text_one(match outcome {
            Outcome::Changed => "colors_changed",
            Outcome::Same => "colors_same",
            Outcome::Silent => "colors_silent",
        });
        self.talk.transcript.note(Kind::Note, text);
        self.recolor.repaint = true;
    }

    /// 进了全屏、写出了启动时问颜色的那一句（`run.rs`）。
    pub fn colors_asked(&mut self) {
        self.recolor.start(Instant::now());
    }

    /// 主循环办完一批以后：要重问颜色的交回真（主循环写出问句）。
    pub fn colors_wanted(&mut self) -> bool {
        self.recolor.take_wanted()
    }
}

#[cfg(test)]
#[path = "recolor_tests.rs"]
mod tests;
