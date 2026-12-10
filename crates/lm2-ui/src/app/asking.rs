//! 会话推来的提问接到抽屉上（蓝图「确认和提问的抽屉」开头一段、第 1、6、7 条；核心 D-2）：来了开抽屉、这次调用了结了收起；
//! 推来的回答写进正文；交了被拒的重新打开、弹一句。旧日志里问过人的确认（要人确认的那一套 2026-12-05 去掉了，RM-1）读回时
//! 不开抽屉，不允许的照旧在正文末尾写那一行。

use super::App;
use crate::core::{Asking, Push, Update};
use crate::drawer::{Answered, Asked, Decided, Drawer, Outcome};

impl App {
    /// 先看一眼引擎的消息：确认、提问归抽屉（交回 `true`，不再往下走）；工具有了结果的收起它的抽屉（照常往下走）。
    pub(super) fn asking_update(&mut self, update: &Update) -> bool {
        match update {
            Update::Push(push) => {
                // 主会话等人的那几段不算进用时（Miyu `17f15122`，`transcript/waited.rs`）。
                if let Push::Asking(asking) = push {
                    self.talk.transcript.person_asked(asking);
                }
                let owner = self.talk.main_session().unwrap_or_default();
                self.asking_push_from(&owner, None, push)
            }
            Update::AnswerRefused {
                call,
                reason,
                message,
            } => {
                // 已经答过、了结了：不说，抽屉照推送收（第 7 条）。别的重新打开、弹原话。
                let owner = self.talk.main_session().unwrap_or_default();
                if reason.as_deref() != Some("not_asking")
                    && let Some(drawer) = self.talk.asks.again(&owner, call)
                {
                    self.talk.drawers.reopen(drawer);
                    // 认得的原因照界面的短话写（`refusal_hints`，例如核心 YC-7 的 `id_reused`），认不得的照原因码。
                    let hint = reason
                        .as_deref()
                        .and_then(|r| self.config.text().refusal_hints.get(r).cloned())
                        .unwrap_or_else(|| message.clone());
                    self.hint(hint, false);
                }
                true
            }
            _ => false,
        }
    }

    /// `owner` 是问的会话的整个编号，`who` 是抽屉第一行写谁在问（子代理问的才有；有它的答了结果不写进主会话的正文）。
    pub(super) fn asking_push_from(
        &mut self,
        owner: &str,
        who: Option<String>,
        push: &Push,
    ) -> bool {
        match push {
            Push::Asking(asking) => {
                self.asking(owner, who, asking);
                true
            }
            Push::ToolResult { call_id, .. } => {
                self.talk.asks.settle(owner, call_id);
                self.talk.drawers.settle(owner, call_id);
                false
            }
            // 新的一轮：调用编号不保证跨轮唯一（假模型、一些本机的模型服务每一轮都用 `call_1`），上一轮了结过的编号这一轮
            // 再问照常开（帮手三十四：原来重开会话以后第二轮的「不允许」那一行不见了）。
            Push::TurnStarted(..) => {
                self.talk.asks.new_turn(owner);
                false
            }
            _ => false,
        }
    }

    fn asking(&mut self, owner: &str, who: Option<String>, asking: &Asking) {
        let mut drawer = match asking {
            Asking::Asked(asked) => Drawer::question(Asked::of(asked)),
            // 旧日志里问过人的确认：记下问过，定了再写（不开抽屉）。
            Asking::Approval(asked) => {
                self.talk.asks.asked_before(owner, &asked.call_id);
                return;
            }
            Asking::Answered(answered) => {
                let a = Answered::of(answered);
                let child = who.is_some();
                self.answered(owner, child, &a.call_id.clone(), &Outcome::Answered(a));
                return;
            }
            Asking::Decided(decided) => {
                let asked = self.talk.asks.decided(owner, &decided.call_id);
                self.talk.drawers.settle(owner, &decided.call_id);
                if asked
                    && who.is_none()
                    && let Some(d) = Decided::of(decided)
                {
                    super::drawer::denied_into(&mut self.talk.transcript, &d, self.config.text());
                }
                return;
            }
        };
        drawer.owner = owner.to_string();
        drawer.who = who;
        if self.talk.asks.asked(&drawer) {
            self.talk.drawers.push(drawer);
        }
    }

    /// 会话落了盘的回答：收起抽屉；主会话的在正文末尾写结果（第 6 条）。子代理（`child`）问的不往主会话的正文写（Miyu
    /// `answered` 的 `asked.filter(|_| session.is_none())`）。
    fn answered(&mut self, owner: &str, child: bool, call_id: &str, outcome: &Outcome) {
        let asked = self.talk.asks.settle(owner, call_id);
        self.talk.drawers.settle(owner, call_id);
        let Some(drawer) = asked.filter(|_| !child) else {
            return;
        };
        super::drawer::report_into(
            &mut self.talk.transcript,
            &drawer,
            outcome,
            self.config.text(),
        );
    }
}

#[cfg(test)]
mod tests;
