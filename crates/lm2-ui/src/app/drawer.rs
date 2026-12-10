//! 提问的抽屉接到程序上（蓝图 `tui.md`「确认和提问的抽屉」）：按键先归它、两下 `Esc` 取消、了结以后正文里留下结果。

use std::time::{Duration, Instant};

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

use super::App;
use crate::core::Command;
use crate::drawer::{Decided, Drawer, Outcome, Report, Step};
use crate::transcript::{Kind, MarkTone};

impl App {
    /// 抽屉开着时按键先归它，带 `Ctrl` 的照旧归外面（复制、退出），编辑时的编辑键除外（第 4 条）：`Ctrl+J` 换行，`Ctrl+A`
    /// 回到开头，`Ctrl+W`、`Ctrl+Backspace` 按词删，`Ctrl+←` `Ctrl+→` 按词跳，`Ctrl+H` 当退格（有的终端把退格键发成它，LM-72），同输入框（2026-11-27，`input/field.rs`）。
    /// 拿了交回 `true`。
    pub(super) fn drawer_key(&mut self, key: KeyEvent) -> bool {
        // PgUp、PgDn 归正文：翻上去看，抽屉让开（「确认和提问的抽屉」第 4a 条，2026-10-26 项目主人：原来翻不了页）。
        if !self.talk.drawers.open() || matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
            return false;
        }
        let editing = self.talk.drawers.editing()
            && matches!(
                key.code,
                KeyCode::Char('j' | 'a' | 'w' | 'h')
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Backspace
            );
        // `Ctrl+↑` `Ctrl+↓`、`Ctrl+J` `Ctrl+K` 滚预览（`drawer/keys.rs`）。
        let scroll = matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Char('j' | 'k')
        );
        if key.modifiers.contains(KeyModifiers::CONTROL) && !editing && !scroll {
            return false;
        }
        // 抽屉滑下去了、让开了（正文翻上去看，`body_view/slide.rs`）：这一下先回到最底下、抽屉回原位，不当答案用掉，免得
        // 看不见时按到「1」就选了（「确认和提问的抽屉」第 4a 条）。
        if self.screen.view.top.is_some() || self.screen.view.slide.by > 0 {
            self.screen.view.follow();
            return true;
        }
        let window = self.esc_window();
        let step = self
            .talk
            .drawers
            .current
            .as_mut()
            .map_or(Step::Stay, |d| match d.key(key) {
                Step::Escape => d.escape(Instant::now(), window),
                step => step,
            });
        self.drawer_step(step);
        true
    }

    /// 抽屉开着时粘贴：正在写的（「其他」、补充）插在光标处，大段的照输入框的规矩收成一块（2026-11-27）；没在编辑不收。
    pub(super) fn drawer_paste(&mut self, text: &str) {
        let rule = self.typing.input.paste_rule();
        if let Some(d) = self.talk.drawers.current.as_mut() {
            d.paste(text, rule);
        }
    }

    /// 鼠标在抽屉里按下：落在正在写的那几行字上的，光标挪过去（同输入框），交回 `true`；别处交回 `false`，照点中第几项算。
    pub(super) fn drawer_field_click(&mut self, at: ratatui::layout::Position) -> bool {
        self.talk
            .drawers
            .current
            .as_mut()
            .and_then(crate::drawer::Drawer::field_mut)
            .is_some_and(|field| field.click(at))
    }

    /// 点中抽屉的第几项。
    pub(super) fn drawer_click(&mut self, index: usize) {
        let step = self
            .talk
            .drawers
            .current
            .as_mut()
            .map_or(Step::Stay, |d| d.click(index));
        self.drawer_step(step);
    }

    /// 按过一下 `Esc` 的提示什么时候到点消失（主循环照它醒来重画）。
    pub(super) fn drawer_deadline(&self) -> Option<Instant> {
        let d = self.talk.drawers.current.as_ref()?;
        d.armed.map(|at| at + self.esc_window())
    }

    /// 到点了：按过一下 `Esc` 过了时限，提示换回按键提示。
    pub(super) fn drawer_tick(&mut self) {
        let window = self.esc_window();
        if let Some(d) = self.talk.drawers.current.as_mut()
            && !d.armed(Instant::now(), window)
        {
            d.armed = None;
        }
    }

    /// 两下 `Esc` 之间的时限：和别处的两下 `Esc` 一样。
    fn esc_window(&self) -> Duration {
        Duration::from_millis(self.config.layout.esc_window_ms)
    }

    /// 按了一下以后：了结的留下结果。
    fn drawer_step(&mut self, step: Step) {
        if let Step::Done(outcome) = step {
            self.settle_drawer(&outcome);
        }
    }

    /// 了结：交了的交给会话，正文的结果等会话推来回答再写（`asking.rs`）；取消的当场写（什么都不留，第 6 条），在回答时
    /// 顺带打断这一轮（第 5 条）。
    fn settle_drawer(&mut self, outcome: &Outcome) {
        let Some(drawer) = self.talk.drawers.finish() else {
            return;
        };
        // 贴的图（2026-11-28）：提问的一道一组；交给引擎的样子同说一句话附的图（暂存的截图交路径或字节）。
        let answer = match outcome {
            Outcome::Answered(a) => {
                let images = a
                    .answers
                    .iter()
                    .map(|one| self.attachments(one.images.clone()));
                Some((a.reply(), images.collect()))
            }
            Outcome::Cancelled => None,
        };
        match answer {
            Some((answer, images)) => self.link.core.send(Command::Answer {
                session: drawer.owner.clone(),
                call: drawer.call_id.clone(),
                answer,
                images,
            }),
            None => self.write_report(&drawer, outcome),
        }
        if *outcome == Outcome::Cancelled && self.talk.transcript.running.is_some() {
            self.link.core.send(Command::Interrupt {
                send: true,
                carried: false,
            });
        }
    }
}

impl App {
    /// 正文末尾写一问的结果（第 6 条）。
    pub(super) fn write_report(&mut self, drawer: &crate::drawer::Drawer, outcome: &Outcome) {
        report_into(
            &mut self.talk.transcript,
            drawer,
            outcome,
            self.config.text(),
        );
    }
}

/// 在 `transcript` 里写一问的结果：回答不进时间线，另起一块照你说的话的样子画（`ui/answered_rows.rs`，2026-10-26 项目
/// 主人定）。
pub(crate) fn report_into(
    transcript: &mut crate::transcript::Transcript,
    drawer: &Drawer,
    outcome: &Outcome,
    all: &crate::config::Texts,
) {
    write(transcript, drawer.report(outcome, &all.drawer), all);
}

/// 旧日志里问过人的确认定了（要人确认的那一套 2026-12-05 去掉了，RM-1）：不允许的在 `transcript` 末尾写一行，照后台任务
/// 结束的那一行画（第 6 条）；允许了的不留。
pub(crate) fn denied_into(
    transcript: &mut crate::transcript::Transcript,
    decided: &Decided,
    all: &crate::config::Texts,
) {
    write(transcript, crate::drawer::denied(decided, &all.drawer), all);
}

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
