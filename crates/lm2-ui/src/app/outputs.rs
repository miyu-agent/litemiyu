//! 工具那一步的输出：画不到的放掉，点开时先从日志读回、到了再点开（`transcript/output.rs`，帮手三十四，2026-11-26）。
//!
//! 点开的那一下不先翻过去：读回到之前屏幕上照旧是收着的样子，到了那一下才点开、当场画，所以不会有一帧画着空的内容。读不回来
//! 的照样点开，内容是一句「会话暂时无法读取，请稍后重试」。

use super::App;
use crate::core::{Command, Update};
use crate::transcript::output::{self, Then};
use crate::ui::rows::Target;

impl App {
    /// 日志里有了的那几步，画不到输出的放掉（照配置判铺开没有）。
    pub(super) fn leave_outputs(&mut self) {
        let timeline = &self.config.timeline;
        self.talk
            .transcript
            .leave_outputs(&|segment, step| output::shown(segment, step, timeline));
    }

    /// 人点开一步（或者只有一步的那一段），它的输出放掉了：向引擎要，交回 `true`（这一下先不点开，到了再点开）。收起、整份在手上
    /// 的、要不了的交回 `false`，照常办。
    pub(super) fn open_output_first(&mut self, target: Target) -> bool {
        // 点的那一刻它在屏幕的哪一行（`body_view.rs` 记下、下一帧照它摆）：这一下不点开，留到点开那一帧再摆。
        let anchor = self
            .screen
            .view
            .anchor
            .filter(|(t, _)| *t == target)
            .map(|(_, y)| y);
        let timeline = &self.config.timeline;
        let entries = &self.talk.transcript.entries;
        let (i, j, then) = match target {
            Target::Step(i, j) => {
                let step = entries
                    .get(i)
                    .and_then(|e| e.segment.as_ref())
                    .and_then(|s| s.steps.get(j));
                match step {
                    Some(step) if !step.opened(timeline) => (i, j, Then::Step(anchor)),
                    _ => return false,
                }
            }
            Target::Segment(i) => match entries.get(i).and_then(|e| e.segment.as_ref()) {
                Some(segment) if segment.steps.len() == 1 && !segment.expanded(timeline.fold) => {
                    (i, 0, Then::Segment(anchor))
                }
                _ => return false,
            },
            Target::Entry(_) | Target::Details(..) => return false,
        };
        let asked = self.ask_output(i, j, then);
        if asked {
            self.screen.view.anchor = None;
        }
        asked
    }

    /// 第 `i` 条第 `j` 步的输出放掉了：向引擎要（`then` 是到了以后做什么）。交回要没要。
    fn ask_output(&mut self, i: usize, j: usize, then: Then) -> bool {
        let Some(session) = self.talk.transcript.session.clone() else {
            return false;
        };
        let Some(ask) = self.talk.transcript.want(i, j, then) else {
            return false;
        };
        // 同读回放掉的段排进 `wanted`：画完这一帧交给引擎（`run.rs`）。
        self.talk.wanted.push(Command::ToolOutput {
            session,
            piece: ask.piece,
            call: ask.call,
            nth: ask.nth,
            after: ask.after,
            upto: ask.upto,
        });
        true
    }

    /// 配置里默认铺开的那一类（`timeline.expand`），在配置页里刚打开、读回来的段里放掉了输出的：向引擎要回来（人没点，
    /// 不等它到了再画）。默认的配置都不铺开，什么都不做。
    pub(super) fn want_shown_outputs(&mut self) {
        let timeline = &self.config.timeline;
        if !(timeline.expand.command || timeline.expand.edit) {
            return;
        }
        let mut due = Vec::new();
        for (i, entry) in self.talk.transcript.entries.iter().enumerate() {
            let Some(segment) = entry.segment.as_ref() else {
                continue;
            };
            for (j, step) in segment.steps.iter().enumerate() {
                if step.left().is_some_and(|l| !l.asked && l.lost.is_none())
                    && output::shown(segment, step, timeline)
                {
                    due.push((i, j));
                }
            }
        }
        for (i, j) in due {
            self.ask_output(i, j, Then::Fill);
        }
    }

    /// 要的输出到了（`Update::ToolOutput`）：是屏幕上这一份正文的，补回去、照要的时候说的点开，当场画。别的会话的（换过会话、
    /// 切进切出子会话以后才到的）不要：停放起来的那一份要过的都不算要过了（`Transcript::forget_asked`）。
    pub(super) fn output_update(&mut self, update: Update) {
        let Update::ToolOutput {
            session,
            piece,
            call,
            nth,
            text,
        } = update
        else {
            return;
        };
        if self.talk.transcript.session.as_deref() != Some(session.as_str()) {
            return;
        }
        let Some((i, j, then)) = self.talk.transcript.output_back(piece, &call, nth, text) else {
            return;
        };
        // 照点的那一刻摆好它（同当场点开的那一帧）。
        match then {
            Then::Step(Some(y)) => self.screen.view.anchor = Some((Target::Step(i, j), y)),
            Then::Segment(Some(y)) => self.screen.view.anchor = Some((Target::Segment(i), y)),
            Then::Step(None) | Then::Segment(None) | Then::Fill => {}
        }
        self.screen.draw_now = true;
    }
}
