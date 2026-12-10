//! 焦点往下走和子代理状态行的按键、鼠标（Miyu 终端 `focus.rs`、`app/jobs.rs` 的 `jobs_key` 后半段，蓝图 `tui.md`「后台命令、
//! 子代理和侧边栏」第 2、6 条、「切进子会话」第 1、4 条）：输入框空着时按 `↓`，焦点先停在底栏的后台按钮上（有后台命令时），
//! `Enter` 才开后台面板，再 `↓` 到子代理状态行；`↑` 往回走，`←` `→` 在按钮之间换；状态行里 `Enter` 切进那个子代理的会话
//! （主会话那一行回主会话），焦点留在这一行；`x` 停掉选中的子代理；`Esc` 回输入框；别的键焦点回输入框，字照打进去。点一行同
//! `Enter`。
//!
//! 窄窗口没有侧边栏，从这里进子会话；宽窗口两处都能进（同 Miyu）。

use crate::term::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

use super::{AgentRow, App};
use crate::core::Command;
use crate::focus::{Button, Focus, Stops};

impl App {
    /// 按键先归框下面那一行的按钮、子代理状态行（Miyu `jobs_key`，面板那一半在 `keys.rs` 分给各个框）；归了它们返回 `true`。
    /// 输入框空着、没开列表时按 `↓`，焦点往下走。
    pub(super) fn focus_key(&mut self, key: KeyEvent, menu_open: bool) -> bool {
        self.settle_agents();
        let buttons = self.seen().footer_buttons();
        let stops = Stops {
            buttons: &buttons,
            agents: self.seen().agent_stops(),
        };
        let focus = self.typing.focus.settle(stops);
        self.typing.focus = match (focus, key.code) {
            (Focus::Input, KeyCode::Down) if self.typing.input.editor.is_empty() && !menu_open => {
                focus.down(stops)
            }
            (Focus::Input, _) => return false,
            (_, KeyCode::Down) => focus.down(stops),
            (_, KeyCode::Up) => focus.up(stops),
            (_, KeyCode::Left) => focus.side(stops, false),
            (_, KeyCode::Right) => focus.side(stops, true),
            (_, KeyCode::Esc) => Focus::Input,
            (Focus::Footer(Button::Background), KeyCode::Enter) => {
                self.open_jobs();
                focus
            }
            // 第 0 行回主会话，别的切进那个子代理的会话（「切进子会话」第 1、4 条）；焦点留在这一行
            // （2026-09-30 项目主人：原来切完回输入框）。
            (Focus::Agent(at), KeyCode::Enter) => {
                self.agent_row_picked(at);
                focus
            }
            // 选中的子代理按 x：停掉它（主会话那一行、报完了的不管）。
            (Focus::Agent(at), KeyCode::Char('x')) if at > 0 => {
                let listed = self.talk.jobs.listed(self.talk.viewing());
                let job = listed
                    .get(at - 1)
                    .filter(|j| j.ended.is_none())
                    .map(|j| j.id.clone());
                if let Some(job) = job {
                    self.link.core.send(Command::StopJob(job));
                }
                focus
            }
            // 别的键：焦点回输入框，字照打进去。
            _ => {
                self.typing.focus = Focus::Input;
                return false;
            }
        };
        self.anchor_agent();
        focus != Focus::Input || self.typing.focus != Focus::Input
    }

    /// 焦点停在子代理上、列表变了（报完了、新派了、被停掉了、切了会话）：照记着的编号找回它那一行；它不在了，落到同一行
    /// 现在的那一个（原来的下一个；它是最后一个的落到上一个）；一个都不列了，回输入框。每一帧画之前、每次按键之前办
    /// （`ui::draw`、[`App::focus_key`]）；焦点不在子代理上的什么都不做。
    pub(crate) fn settle_agents(&mut self) {
        let Focus::Agent(at) = self.typing.focus else {
            return;
        };
        let listed = self.talk.jobs.listed(self.talk.viewing());
        if listed.is_empty() {
            self.typing.focus = Focus::Input;
            self.typing.agent_job = None;
            return;
        }
        // 主会话那一行（第 0 行）不认编号。
        let found = self
            .typing
            .agent_job
            .as_deref()
            .filter(|_| at > 0)
            .and_then(|id| listed.iter().position(|j| j.id == id))
            .map(|p| p + 1);
        let row = found.unwrap_or(at).min(listed.len());
        self.typing.focus = Focus::Agent(row);
        let id = row
            .checked_sub(1)
            .and_then(|i| listed.get(i))
            .map(|j| j.id.as_str());
        if self.typing.agent_job.as_deref() != id {
            self.typing.agent_job = id.map(str::to_owned);
        }
    }

    /// 焦点挪了：记下它停在哪个子代理上（主会话那一行、别处的不记）。
    fn anchor_agent(&mut self) {
        let id = match self.typing.focus {
            Focus::Agent(at) if at > 0 => self
                .talk
                .jobs
                .listed(self.talk.viewing())
                .get(at - 1)
                .map(|j| j.id.clone()),
            _ => None,
        };
        self.typing.agent_job = id;
    }

    /// 第 `at` 行（0 是主会话）：回主会话，或者切进那个子代理的会话。
    fn agent_row_picked(&mut self, at: usize) {
        if at == 0 {
            return self.leave_child();
        }
        let session = self
            .talk
            .jobs
            .listed(self.talk.viewing())
            .get(at - 1)
            .and_then(|j| j.session.clone());
        if let Some(session) = session {
            self.enter_child(session);
        }
    }

    /// 状态行上的鼠标：点一行同在那一行按 `Enter`，焦点不挪过来；点「上面还有 N 个」「还有 N 个」往那边翻一页；滚轮一格
    /// 滚一个（窗口的位置画的时候限住，`ui/agents/window.rs`）。交回归不归它。
    pub(super) fn agents_mouse(&mut self, mouse: MouseEvent, at: Position) -> bool {
        let area = self.screen.areas.agent_rows;
        if !area.contains(at) {
            return false;
        }
        // 抽屉开着：这几行照画（谁在问看得见），点了、滚了都没有反应，免得误点切走（DR-1）。
        if self.talk.drawers.open() {
            return true;
        }
        // 窗口里画了几个子代理：翻一页翻这么多（至少一个）。
        let page = self
            .screen
            .agent_rows
            .iter()
            .filter(|r| matches!(r, AgentRow::Agent(_)))
            .count()
            .max(1);
        let top = self.screen.agent_top;
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let row = usize::from(at.y.saturating_sub(area.y));
                match self.screen.agent_rows.get(row).cloned() {
                    Some(AgentRow::Main) => self.leave_child(),
                    Some(AgentRow::Agent(session)) if !session.is_empty() => {
                        self.enter_child(session);
                    }
                    Some(AgentRow::Above) => self.screen.agent_top = top.saturating_sub(page),
                    Some(AgentRow::Below) => self.screen.agent_top = top.saturating_add(page),
                    _ => {}
                }
            }
            // 滚轮在这一块上滚这个列表（原来在这里滚轮什么都不做）。
            MouseEventKind::ScrollDown => self.screen.agent_top = top.saturating_add(1),
            MouseEventKind::ScrollUp => self.screen.agent_top = top.saturating_sub(1),
            _ => {}
        }
        true
    }

    /// 状态行有在跑的子代理：每秒醒一次，用时跟着走。别的时候不醒。
    pub(super) fn agents_deadline(&self) -> Option<std::time::Instant> {
        let running = self.talk.jobs.agents().any(|j| j.ended.is_none());
        (running && !self.talk.blank())
            .then(|| std::time::Instant::now() + std::time::Duration::from_secs(1))
    }
}

#[cfg(test)]
mod scroll;
#[cfg(test)]
mod tests;
