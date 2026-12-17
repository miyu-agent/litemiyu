//! 子会话欠着父会话的回报（[`Duty`]，从 `agents.rs` 挪出来：那一份超了 500 行）。

use super::cut;
use crate::turn::End;

/// 子会话欠着父会话的回报（同旧程序内核 `kernel/session/report.rs` 的 `Duty`）：照进来的话、一轮怎么结束的一条条记。
#[derive(Debug, Default)]
pub struct Duty {
    /// 欠着一份：里面是欠着的这几轮里人发来过话没有。
    owed: Option<bool>,
    /// 这一轮里人发来过话。
    person: bool,
    /// 最近结束的那一轮怎么结束的。
    ended: Option<End>,
    /// 最近开的那一轮到现在最后说的话：最后一条有字的回答。
    answer: String,
    /// 给父会话留了言、等它回复（CT-3，[`Duty::asked`]）：下一份照 `waiting` 报，报完接着欠着。
    asked: bool,
    /// 这一轮结束时还定着下一次醒来（CT-4c，[`Duty::scheduled`]）：下一份照 `scheduled` 报，报完接着欠着。
    scheduled: bool,
    /// 照 `scheduled` 报过了、父会话后来没再发话：之后醒来的那几轮又定下一次的不再报，最后不再定的那一轮照 `done` 报。
    quiet: bool,
    /// 最近一次该报的时候还有在跑的（子代理、自己的后台命令、没看过的回报），这一份压着没交（CT-21 甲法，[`Duty::held`]）。
    held: bool,
}

impl Duty {
    /// 父会话发来的话进了日志（交代、留言）：欠一份（定时醒来的子代理照 `scheduled` 报过的，这一份照样报，[`Duty::scheduled`]）。
    pub fn from_parent(&mut self) {
        self.owed.get_or_insert(false);
        self.quiet = false;
    }

    /// 还欠着一份回报（父会话发来的话还没报）。
    pub fn owes(&self) -> bool {
        self.owed.is_some()
    }

    /// 人在子会话里说了一句（切进去说的）。
    pub fn from_person(&mut self) {
        self.person = true;
    }

    /// 开了一轮。
    pub fn started(&mut self) {
        self.answer.clear();
    }

    /// 这一轮又说完一次：有字的记下。
    pub fn replied(&mut self, text: &str) {
        if !text.trim().is_empty() {
            text.clone_into(&mut self.answer);
        }
    }

    /// 这一轮给父会话留了言、还没等到回复（CT-3，2026-12-14 项目主人定；[`crate::jobs::Jobs::agent_asked`]）：该报的时候照
    /// `waiting` 报（父会话不当成它做完了；前台等它的 `tool agent` 照它返回，不和父会话互相等），报完接着欠着回报，父会话回了话
    /// 它接着做，做完的那一份照平常交（作为一句别处来的话到父会话）。
    pub fn asked(&mut self) {
        self.asked = true;
    }

    /// 这一轮结束时还定着下一次醒来（CT-4c，2026-12-14 项目主人定：子代理也有 `schedule_wakeup`）：该报的时候照 `scheduled` 报
    /// （父会话不当成它做完了；前台等它的 `tool agent` 照它返回），报完接着欠着回报，到点它自己开下一轮，最后不再定下一次的那一轮
    /// 做完的那一份照平常交（作为一句别处来的话到父会话）。报过一次 `scheduled` 以后父会话没再发话的，中间那几轮又定下一次时
    /// 不再报（不然每醒一次就叫醒父会话一次）。
    pub fn scheduled(&mut self) {
        self.scheduled = true;
    }

    /// 上一次该报的时候还有在跑的、这一份还压着（CT-21 甲法）：闲下来时在跑的都没了、又没有叫醒它的（结束时不叫醒的命令），
    /// 跑它的那一头照 [`Duty::take`] 补交最后那一轮的回答。
    pub fn held(&self) -> bool {
        self.held && self.owed.is_some()
    }

    /// 这一轮结束了。
    pub fn ended(&mut self, end: End) {
        self.ended = Some(end);
        if let Some(person) = self.owed.as_mut() {
            *person |= self.person;
        }
        self.person = false;
    }

    /// 该报了就交回这一份（不再欠着）：欠着、自己派的都报完了（`waiting` 是还在跑的几个，加上交来了、这一轮还没看过的回报）、
    /// 最近那一轮不是被打断的。留了言等回复的（[`Duty::asked`]）照 `waiting` 报、还定着下一次醒来的（[`Duty::scheduled`]）照
    /// `scheduled` 报（两样都有的照 `scheduled`），都接着欠着。
    pub fn take(&mut self, waiting: usize) -> Option<crate::jobs::Report> {
        self.owed?;
        self.held = waiting > 0;
        if self.held {
            return None;
        }
        if matches!(self.ended, None | Some(End::Interrupted)) {
            return None;
        }
        let asked = std::mem::take(&mut self.asked);
        let scheduled = std::mem::take(&mut self.scheduled);
        if scheduled && !asked && self.quiet {
            return None;
        }
        self.quiet = scheduled;
        let person = match asked || scheduled {
            true => self.owed?,
            false => self.owed.take()?,
        };
        let (text, truncated) = cut(&self.answer);
        Some(crate::jobs::Report {
            reason: match (scheduled, asked) {
                (true, _) => "scheduled",
                (false, true) => "waiting",
                (false, false) => "done",
            },
            text,
            truncated,
            person,
            by_model: false,
        })
    }
}
