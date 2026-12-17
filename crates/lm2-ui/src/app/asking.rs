//! 读回的问人接到正文上（蓝图「确认和提问的抽屉」开头一段、第 6、7 条；核心 D-2）：问的几道题记下，读到回答时在正文里写
//! 「你回答了 N 个问题」那一块；旧日志里问过人的确认（要人确认的那一套 2026-12-05 去掉了，RM-1）不允许的在正文末尾写那一行。
//! 2026-12-14 起模型不再问人（CT-3b 删了 `ask_user`），只有读回旧会话时才有这几条，不开抽屉、不能再答。

use super::App;
use crate::core::{Asking, Push, Update};
use crate::drawer::{Answered, Asked, Decided, Report};
use crate::transcript::{Kind, MarkTone};

impl App {
    /// 先看一眼引擎的消息：问人的几条归这里（交回 `true`，不再往下走）；工具有了结果的了结它的那一问（照常往下走）。
    pub(super) fn asking_update(&mut self, update: &Update) -> bool {
        match update {
            Update::Push(push) => {
                // 主会话等人的那几段不算进用时（Miyu `17f15122`，`transcript/waited.rs`）。
                if let Push::Asking(asking) = push {
                    self.talk.transcript.person_asked(asking);
                }
                let owner = self.talk.main_session().unwrap_or_default();
                self.asking_push_from(&owner, false, push)
            }
            _ => false,
        }
    }

    /// `owner` 是问的会话的整个编号，`child` 是子代理那边的（答了的结果不写进主会话的正文）。
    pub(super) fn asking_push_from(&mut self, owner: &str, child: bool, push: &Push) -> bool {
        match push {
            Push::Asking(asking) => {
                self.asking(owner, child, asking);
                true
            }
            Push::ToolResult { call_id, .. } => {
                self.talk.asks.settle(owner, call_id);
                false
            }
            // 新的一轮：调用编号不保证跨轮唯一（假模型、一些本机的模型服务每一轮都用 `call_1`），上一轮了结过的编号这一轮
            // 再问照常记（帮手三十四：原来重开会话以后第二轮的「不允许」那一行不见了）。
            Push::TurnStarted(..) => {
                self.talk.asks.new_turn(owner);
                false
            }
            _ => false,
        }
    }

    fn asking(&mut self, owner: &str, child: bool, asking: &Asking) {
        match asking {
            Asking::Asked(asked) => self.talk.asks.asked(owner, Asked::of(asked)),
            // 旧日志里问过人的确认：记下问过，定了再写。
            Asking::Approval(asked) => self.talk.asks.asked_before(owner, &asked.call_id),
            Asking::Answered(answered) => {
                let answered = Answered::of(answered);
                let asked = self.talk.asks.settle(owner, &answered.call_id);
                // 子代理那边答的不往主会话的正文写（Miyu `answered` 的 `asked.filter(|_| session.is_none())`）。
                if let Some(asked) = asked.filter(|_| !child) {
                    let texts = &self.config.text().drawer;
                    let report = crate::drawer::report(&asked, &answered, texts);
                    write(&mut self.talk.transcript, report, self.config.text());
                }
            }
            Asking::Decided(decided) => {
                let asked = self.talk.asks.decided(owner, &decided.call_id);
                if asked
                    && !child
                    && let Some(d) = Decided::of(decided)
                {
                    let all = self.config.text();
                    write(
                        &mut self.talk.transcript,
                        crate::drawer::denied(&d, &all.drawer),
                        all,
                    );
                }
            }
        }
    }
}

/// 在 `transcript` 末尾写一问了结以后留下的（第 6 条）：回答不进时间线，另起一块照你说的话的样子画（`ui/answered_rows.rs`，
/// 2026-10-26 项目主人定）；不允许的照后台任务结束的那一行画；允许了的不留。
fn write(
    transcript: &mut crate::transcript::Transcript,
    report: Report,
    all: &crate::config::Texts,
) {
    let texts = &all.drawer;
    match report {
        Report::Answers(count, lines) => {
            let head = texts.answered_head.replace("{n}", &count.to_string());
            let text = std::iter::once(head)
                .chain(lines)
                .collect::<Vec<_>>()
                .join("\n");
            transcript.note(Kind::Answered, text);
        }
        // 照后台任务结束的那一行画（Miyu `job_line(JobMark::Failed, …)`）：红 `✗` 打头、字暗，理由多行的点开看全文
        // （`ui/report_rows.rs`）。
        Report::Denied(text, full) => {
            let mark = all.jobs.fail_mark.clone();
            transcript.marked_line(mark, MarkTone::Bad, text, full);
        }
        Report::Nothing => return,
    }
    // 记在这一轮名下：撤掉这一轮时跟着藏，恢复时跟着回来（第二十六趟）。
    transcript.tie_last_to_turn();
}

#[cfg(test)]
mod tests;
