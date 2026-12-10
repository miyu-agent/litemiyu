//! 工具那一步的输出不整份留在界面里（帮手三十四，2026-11-26；红线 7、9）：收着的一步只画标题，输出要点开才画，所以落了盘、
//! 没铺开的一步只记长度和指纹（[`Left`]），点开时照调用编号从日志读回来（`core/engine/outputs.rs`），收起来再放掉。
//!
//! - 刚交来的结果先整份留着（[`Fresh`]）：会话线程先把结果交给界面、再写日志，这一刻日志里还没有它。等同一个会话线程后面的
//!   推送来了（下一步的结果、下一次请求的块、这一轮结束……，[`proves_logged`]），日志里一定有了，才算能放。
//! - 能不能放照「画不画得到」：铺开着的一步（人点开的、配置里默认铺开的那一类）、只有一步的那一段被人点开了的，留着；
//!   别的放掉（`app/outputs.rs` 照配置判，交 [`Transcript::leave_outputs`]）。
//! - 读回来的是日志里那一份：以前的会话里读、写、改文件碰到子目录里的项目说明时，日志那一份后面多接了一截（以前 `lm2-core` 的
//!   `turn/below.rs` 接的，模型看得到、人看的那一步没有；2026-11-28 去掉了这个功能，以前的日志里照旧有）。放掉时记下人看到的那一份的长度和指纹，读回来以后头上那么长一截的指纹
//!   对得上就只留那一截，点开看到的和原来一字不差；对不上的（会话线程收尾时把结果换成了「重启了」那一句这类）照日志的画。

use std::hash::BuildHasher;

use super::Transcript;
use super::steps::{Segment, Step, StepKind, ToolState};
use crate::config::Timeline;

/// 放掉了输出的那一步记的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    /// 放掉的那一份多长（字节）：行缓存的指纹照它算，和没放时一样。
    pub len: usize,
    /// 那一份的指纹：读回来的照它认人看到的是哪一截。
    print: u64,
    /// 向引擎要了、还没到。
    pub asked: bool,
    /// 读不回来：为什么（点开写一句「会话暂时无法读取」）。
    pub lost: Option<String>,
}

/// 刚交来、还整份留着的一步：哪一条（[`super::Entry::id`]）的第几步，日志里有没有它了。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fresh {
    entry: u64,
    step: usize,
    logged: bool,
}

/// 读回来以后点开谁（[`Transcript::want`] 记下的）：点开的是那一步，还是只有这一步的那一段；配置里默认铺开的只补回字。
/// 人点的那两种带着点的那一刻它的第一行在屏幕的哪一行（`body_view.rs` 的 `anchor`）：点开时照它摆，不让它跳，同当场点开。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    /// 点开这一步。
    Step(Option<u16>),
    /// 点开这一步所在的那一段（只有它一步）。
    Segment(Option<u16>),
    /// 只补回字。
    Fill,
}

/// 要了、还没到的一次读回：第几段、哪个调用、这一段里同一个编号的第几个、到了以后做什么。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Want {
    piece: u32,
    call: String,
    nth: u32,
    then: Then,
}

/// 要了、还没到的读回。
#[derive(Debug, Default)]
pub(super) struct Wants(Vec<Want>);

/// 一次读回要发给引擎的：第几段、调用编号、这一段里同一个编号的第几个，日志里从第几行之后读到第几行（含）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub piece: u32,
    pub call: String,
    pub nth: u32,
    pub after: u64,
    pub upto: u64,
}

/// 输出的指纹：固定种子的快哈希（同 `screen.rs` 的行指纹，只认自己放掉的那一份）。
fn print(text: &str) -> u64 {
    foldhash::fast::FixedState::with_seed(0).hash_one(text)
}

impl Step {
    /// 输出多长（放掉了的照放掉时的长度）。
    pub fn output_len(&self) -> usize {
        match (&self.left, &self.kind) {
            (Some(left), _) => left.len,
            (None, StepKind::Tool { output, .. }) => output.len(),
            (None, _) => 0,
        }
    }

    /// 输出有没有字（只有空白的算没有）：放掉的都有字（空白的不放）。
    pub fn output_blank(&self) -> bool {
        match (&self.left, &self.kind) {
            (Some(_), _) => false,
            (None, StepKind::Tool { output, .. }) => output.trim().is_empty(),
            (None, _) => true,
        }
    }

    /// 放掉了输出的记的；整份在手上的是 `None`。
    pub fn left(&self) -> Option<&Left> {
        self.left.as_deref()
    }

    /// 放掉输出：只记长度和指纹。还没结果的、只有空白的不放（空白的点开照样画那几个空行，不值得读回）。
    fn leave_output(&mut self) {
        let StepKind::Tool { output, state, .. } = &mut self.kind else {
            return;
        };
        if self.left.is_some() || !matches!(state, ToolState::Done(_)) || output.trim().is_empty() {
            return;
        }
        let text = std::mem::take(output);
        self.left = Some(Box::new(Left {
            len: text.len(),
            print: print(&text),
            asked: false,
            lost: None,
        }));
    }

    /// 读回来的输出：头上放掉时那么长的一截指纹对得上的只留那一截（人看到的那一份），对不上的照日志的整份。
    fn take_back(&mut self, mut text: String) {
        let Some(left) = self.left.take() else {
            return;
        };
        if text.len() > left.len
            && text.is_char_boundary(left.len)
            && print(&text[..left.len]) == left.print
        {
            text.truncate(left.len);
            text.shrink_to_fit();
        }
        if let StepKind::Tool { output, .. } = &mut self.kind {
            *output = text;
        }
    }
}

/// 这一推送来了，同一个会话线程前面交的工具结果一定都写进日志了：下一步的结果、下一次请求（发出去、出块、出错、重试）、
/// 这一轮结束。
pub(super) fn proves_logged(push: &crate::core::Push) -> bool {
    use crate::core::Push;
    matches!(
        push,
        Push::ToolResult { .. }
            | Push::BlockStart { .. }
            | Push::Sent { .. }
            | Push::CallFailed(_)
            | Push::Retry { .. }
            | Push::TurnEnded(_)
    )
}

/// 这一步现在画不画得到它的输出（照配置）：铺开着的；只有它一步、那一段被人点开了的。
pub fn shown(segment: &Segment, step: &Step, timeline: &Timeline) -> bool {
    step.opened(timeline) || (segment.steps.len() == 1 && segment.open == Some(true))
}

impl Transcript {
    /// 第 `i` 条的第 `j` 步刚交来了结果（整份留着）：记下，等能放了再放。
    pub(super) fn fresh_output(&mut self, i: usize, j: usize) {
        if let Some(entry) = self.entries.get(i) {
            self.fresh.push(Fresh {
                entry: entry.id,
                step: j,
                logged: false,
            });
        }
    }

    /// 前面交来的结果都写进日志了（[`proves_logged`]）。
    pub(super) fn outputs_logged(&mut self) {
        for fresh in &mut self.fresh {
            fresh.logged = true;
        }
    }

    /// 第 `i` 条里的几步日志里都有了、要看看能不能放（人收起了它、读回来放回去的段）。
    pub fn recheck_outputs(&mut self, i: usize) {
        let Some(entry) = self.entries.get(i) else {
            return;
        };
        let id = entry.id;
        let steps = entry.segment.as_ref().map_or(0, |s| s.steps.len());
        for j in 0..steps {
            self.fresh.push(Fresh {
                entry: id,
                step: j,
                logged: true,
            });
        }
    }

    /// 日志里有了的那几步，画不到输出的放掉（`shown` 照配置判）。没有要看的直接回。
    pub fn leave_outputs(&mut self, shown: &dyn Fn(&Segment, &Step) -> bool) {
        if !self.fresh.iter().any(|f| f.logged) {
            return;
        }
        let (due, keep): (Vec<Fresh>, Vec<Fresh>) = std::mem::take(&mut self.fresh)
            .into_iter()
            .partition(|f| f.logged);
        self.fresh = keep;
        // 照条目编号分好，从正文末尾往前找，找齐了就停：交来的结果都是最近几条的（原来每次从头看整份正文、每条再对一遍，
        // 打开几万轮的会话是平方的，CI-1b）。
        let mut by_entry: std::collections::HashMap<u64, Vec<usize>> =
            std::collections::HashMap::new();
        for f in &due {
            by_entry.entry(f.entry).or_default().push(f.step);
        }
        for entry in self.entries.iter_mut().rev() {
            if by_entry.is_empty() {
                break;
            }
            let Some(steps) = by_entry.remove(&entry.id) else {
                continue;
            };
            let Some(segment) = entry.segment.as_mut() else {
                continue;
            };
            for j in steps {
                let leave = segment
                    .steps
                    .get(j)
                    .is_some_and(|step| !shown(segment, step));
                if leave && let Some(step) = segment.steps.get_mut(j) {
                    step.leave_output();
                }
            }
        }
    }

    /// 第 `i` 条第 `j` 步的输出放掉了、还没要过：记下要了，交回要发给引擎的；整份在手上的、要过了的、读回要的位置不知道的
    /// 交回 `None`。
    pub fn want(&mut self, i: usize, j: usize, then: Then) -> Option<Ask> {
        let entry = self.entries.get(i)?;
        let piece = entry.piece;
        let step = entry.segment.as_ref()?.steps.get(j)?;
        let left = step.left.as_deref()?;
        let call = step.call_id.clone()?;
        // 配置里默认铺开的那几步每帧都看一遍：要过了的不再要（人点的照点一次要一次）。
        if left.asked && then == Then::Fill {
            return None;
        }
        let nth = self.nth_of(i, j, &call)?;
        let p = piece as usize;
        let after = self.first_seq(p).unwrap_or(0).saturating_sub(1);
        let upto = match p + 1 < self.pieces().len() {
            true => self
                .first_seq(p + 1)
                .map_or(u64::MAX, |s| s.saturating_sub(1)),
            false => u64::MAX,
        };
        if let Some(left) = self.step_left_mut(i, j) {
            left.asked = true;
            left.lost = None;
        }
        self.wants
            .0
            .retain(|w| !(w.call == call && w.piece == piece && w.nth == nth));
        self.wants.0.push(Want {
            piece,
            call: call.clone(),
            nth,
            then,
        });
        Some(Ask {
            piece,
            call,
            nth,
            after,
            upto,
        })
    }

    /// 要的那一步的输出到了（`Ok` 是日志里那一份，`Err` 是读不回来的原因）：补回去，照要的时候说的点开；交回那一步在第几条的
    /// 第几步、要的时候说的做什么，找不到的是 `None`。
    pub fn output_back(
        &mut self,
        piece: u32,
        call: &str,
        nth: u32,
        text: Result<String, String>,
    ) -> Option<(usize, usize, Then)> {
        let at = self
            .wants
            .0
            .iter()
            .position(|w| w.piece == piece && w.call == call && w.nth == nth);
        let then = at.map_or(Then::Fill, |at| self.wants.0.remove(at).then);
        let (i, j) = self.find_nth(piece, call, nth)?;
        let segment = self.entries[i].segment.as_mut()?;
        let step = &mut segment.steps[j];
        match text {
            Ok(text) => step.take_back(text),
            Err(why) => {
                if let Some(left) = step.left.as_deref_mut() {
                    left.asked = false;
                    left.lost = Some(why);
                }
            }
        }
        match then {
            Then::Step(_) => step.open = Some(true),
            Then::Segment(_) => segment.open = Some(true),
            Then::Fill => {}
        }
        // 点开了再收起来、要放掉时照常走 [`Transcript::leave_outputs`]。
        Some((i, j, then))
    }

    fn step_left_mut(&mut self, i: usize, j: usize) -> Option<&mut Left> {
        self.entries
            .get_mut(i)?
            .segment
            .as_mut()?
            .steps
            .get_mut(j)?
            .left
            .as_deref_mut()
    }

    /// 第 `i` 条第 `j` 步是它那一段里调用编号是 `call`、有了结果的第几个（日志里那一段的工具结果照同样的先后）。
    fn nth_of(&self, i: usize, j: usize, call: &str) -> Option<u32> {
        let piece = self.entries.get(i)?.piece;
        let mut n = 0u32;
        for k in self.span(piece as usize) {
            let Some(segment) = self.entries[k].segment.as_ref() else {
                continue;
            };
            for (m, step) in segment.steps.iter().enumerate() {
                if (k, m) == (i, j) {
                    return Some(n);
                }
                if done_call(step) == Some(call) {
                    n += 1;
                }
            }
        }
        None
    }

    /// [`Transcript::nth_of`] 反过来：第 `piece` 段里调用编号是 `call`、有了结果的第 `nth` 个在哪；那一段放掉了的找不到。
    fn find_nth(&self, piece: u32, call: &str, nth: u32) -> Option<(usize, usize)> {
        if !self.pieces().resident(piece as usize) {
            return None;
        }
        let mut n = 0u32;
        for k in self.span(piece as usize) {
            let Some(segment) = self.entries[k].segment.as_ref() else {
                continue;
            };
            for (m, step) in segment.steps.iter().enumerate() {
                if done_call(step) == Some(call) {
                    if n == nth {
                        return Some((k, m));
                    }
                    n += 1;
                }
            }
        }
        None
    }

    /// 读回来的段放回去时（[`Transcript::restore`]）、换了会话：要了还没到的都不要了。
    pub(super) fn forget_wants(&mut self) {
        self.wants.0.clear();
        for entry in &mut self.entries {
            for step in entry.segment.iter_mut().flat_map(|s| s.steps.iter_mut()) {
                if let Some(left) = step.left.as_deref_mut() {
                    left.asked = false;
                }
            }
        }
    }
}

/// 有了结果的工具那一步的调用编号。
fn done_call(step: &Step) -> Option<&str> {
    match &step.kind {
        StepKind::Tool {
            state: ToolState::Done(_),
            ..
        } => step.call_id.as_deref(),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
