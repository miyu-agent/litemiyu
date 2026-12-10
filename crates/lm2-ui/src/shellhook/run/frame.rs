//! 收消息、按键、画一帧（旧程序 `cli/shellhook/inline.rs` 的 `Run` 的后一半）。

use lm2_core::mpsc::RecvTimeoutError;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use super::super::paint;
use super::{DRAWER_SETTLE, INTERRUPTED, In, Run, sized};
use crate::app::inline::Shown;
use crate::core::Update;
use crate::incoming::Incoming;
use crate::term::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

impl Run {
    /// 等下一样（最晚到 `until`），连同已经到了的一起办；一帧的间隔里再到的也收齐（一段段推来的字不是每段画一帧）。
    #[optimize(size)]
    pub(super) fn wait(&mut self, until: Option<Instant>) {
        let limit = until.map_or(Duration::from_secs(3600), |until| {
            until.saturating_duration_since(Instant::now())
        });
        match self.rx.recv_timeout(limit) {
            Ok(message) => self.take(message),
            Err(RecvTimeoutError::Timeout) => return,
            Err(RecvTimeoutError::Disconnected) => {
                self.gone = true;
                return;
            }
        }
        let beat = Duration::from_millis(self.app.config.layout.frame_ms);
        let next = self.painted + beat;
        loop {
            let left = next.saturating_duration_since(Instant::now());
            let got = match left.is_zero() {
                true => self.rx.try_recv().ok(),
                false => self.rx.recv_timeout(left).ok(),
            };
            match got {
                Some(message) => self.take(message),
                None => return,
            }
            if left.is_zero() && self.gone {
                return;
            }
        }
    }

    /// 办一样。
    #[optimize(size)]
    pub(super) fn take(&mut self, message: In) {
        match message {
            In::Signal(true) => (self.quit, self.gone) = (true, true),
            In::Signal(false) => self.interrupt(),
            // 以前的前台收到退出码走了，它的控制线跟着关：不算。
            In::Gone(front) => self.gone |= front == self.front,
            // 办着一件的时候又来了一个前台：先收着，这一件办完再接它（已经收着一个的不要，它等不到回音会自己另起）。
            In::Front(ask) => {
                if self.next.is_none() {
                    self.next = Some(ask);
                }
            }
            In::App(Incoming::Terminal(Ok(event))) => self.key(event),
            // 终端读不了了：照前台不在了收场。
            In::App(Incoming::Terminal(Err(_))) => self.gone = true,
            In::App(Incoming::Core(update)) => {
                self.failed |= matches!(
                    update,
                    Update::Unsent { .. } | Update::Failed(_) | Update::Refused { .. }
                );
                self.restored |= matches!(update, Update::Undone { restore: true, .. });
                // 撤 AI 还没开始做事的那一轮，撤销成了（只有这一件撤销在路上）。
                let withdrawn = self.withdrawing.is_some()
                    && self.app.reverting_inline()
                    && matches!(update, Update::Undone { restore: false, .. });
                self.app.core(update);
                self.withdrawing_on(withdrawn);
            }
            In::App(Incoming::Color(which, rgb)) => self.app.terminal_color(which, rgb),
            // 这里不开 kitty 键盘协议（做答话时的输入行那一步再开）：照不认答。
            In::App(Incoming::Keyboard(_)) => {}
            // 这里的信号另有几条线程收（`run.rs` 的 `signals`），读按键的线程不交这一样。
            In::App(Incoming::Signal(_) | Incoming::Embedded) => {}
        }
    }

    /// 终端的一个事件。`Ctrl+C` 打断这一轮（照全屏：排着的话退回输入框），没有一轮在跑的、已经按过一下的不等了（坑
    /// P15）；抽屉开着的时候别的键归抽屉；没有抽屉的时候回车是插话，别的键归输入框。
    #[optimize(size)]
    pub(super) fn key(&mut self, event: Event) {
        let key = match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => key,
            Event::Paste(text) => return self.app.paste_inline(&text),
            Event::Resize(width, height) => {
                return self.size = sized(Some((width, height)), self.size);
            }
            _ => return,
        };
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && key.code == KeyCode::Char('c') {
            self.interrupt();
        } else if self.app.opens_settings_inline(key) {
            // 这个键在全屏里开配置界面（`/preset` 框里的编辑、新建、看详情）：shell 里没有，关框、说明一句。
            self.app.close_panel_inline();
            let said = match key.code {
                KeyCode::Char(' ') => &self.view_text,
                _ => &self.settings_text,
            };
            self.results.push(said.clone());
        } else if self.app.panel_inline().is_some() {
            self.app.panel_key_inline(key);
        } else if self.app.asking_inline() {
            // 抽屉还没画出来（刚开、没满那一小会儿）的时候按的键不算：人还没看到问的是什么。
            if self
                .asked
                .is_some_and(|since| since.elapsed() >= DRAWER_SETTLE)
            {
                self.app.drawer_key_inline(key);
            }
        } else if key.code == KeyCode::Enter && key.modifiers.is_empty() {
            self.app.interject_inline();
        } else if key.code == KeyCode::Enter && key.modifiers == KeyModifiers::CONTROL {
            // `Ctrl+Enter`：打断这一轮，排着的马上发（同全屏，SH-7）。认得出它要终端报得出带修饰键的回车（kitty 键盘协议，
            // 前台在原始模式里开着，`front.rs` 的 `Raw`）；报不出的终端里它就是回车，照插话办。
            self.app.send_now_inline();
        } else {
            self.app.type_inline(key);
        }
    }

    /// 按了一下 `Ctrl+C`：面板开着的只是不选了、关上它；在回答的打断这一轮（照全屏：排着的话退回输入框）；没有一轮
    /// 在跑的、已经按过一下的不等了（坑 P15）。
    ///
    /// AI 还没开始做事的（正文一个字没出、一个工具没调，只在等模型、只在想；照这一刻界面记下的认）：打断、等这一轮结束撤掉它，
    /// 这一句新开的会话连会话一起删掉（2026-12-02 帮手一百三十三，同全屏两下 `Esc` 的那条规矩，`app/inline/withdraw.rs`）。
    /// 从这一刻起到撤完不画：之后才到的字、调用跟着撤掉，印进滚动历史就收不回来了。
    #[optimize(size)]
    pub(super) fn interrupt(&mut self) {
        if self.app.panel_inline().is_some() {
            return self.app.close_panel_inline();
        }
        let again = std::mem::replace(&mut self.interrupted, true);
        match again || !self.app.answering_inline() {
            true => self.gone = true,
            false if self.app.withdraw_untouched_inline() => {
                self.withdrawing = Some(self.fresh);
                self.lead = self.printed == 0;
            }
            false => self.app.interrupt_inline(),
        }
    }

    /// 在撤 AI 还没开始做事的那一轮时，引擎的一条消息办完了：开轮时记下的那一句不放回输入框（shell 里会回到命令行上）；
    /// `withdrawn` 是撤销成了：记下（收尾照现在被打断的样子印「已中断」），这一句新开的会话删掉。撤完了、撤不成了（被拒、换了
    /// 会话）的不再拦着画：撤不成的这一轮照原来被打断的样子留着、画出来。
    #[optimize(size)]
    fn withdrawing_on(&mut self, withdrawn: bool) {
        let Some(fresh) = self.withdrawing else {
            return;
        };
        self.app.quiet_takeback_inline();
        if withdrawn {
            self.withdrawn = true;
            self.app.withdrawn_inline(fresh);
        }
        if !self.app.taking_back_inline() {
            self.withdrawing = None;
        }
    }

    /// 读按键的线程停下以后，它已经交过来、还没办的按键收下。
    #[optimize(size)]
    pub(super) fn drain_keys(&mut self) {
        while let Ok(message) = self.rx.try_recv() {
            if let In::App(Incoming::Terminal(Ok(event))) = message {
                self.key(event);
            }
        }
    }

    /// 画一帧：定下来的印进滚动历史，还会变的画在活动区（最多终端高减一行，露最新的那一截，坑 P4），最下面是抽屉或者
    /// 输入那几行。`last` 是收尾的那一帧：都印上去，不留活动区。写不进终端的没处可报。
    #[optimize(size)]
    pub(super) fn paint(&mut self, last: bool) {
        let (width, height) = self.size;
        // 这一帧的钟（`ui/live.rs`）：转圈和全屏界面同一个间隔（`timeline.spinner_ms`）；行内的不走快路径，不带记号。
        // 起点、上一帧那一格记在 `app.screen` 里（同全屏界面）。
        let (now, spin_ms) = (Instant::now(), self.app.config.timeline.spinner_ms);
        let screen = &mut self.app.screen;
        crate::ui::live::pace(&mut screen.started, &mut screen.spun, now, spin_ms);
        let clock = crate::ui::live::Clock {
            now,
            started: screen.started,
            spin_ms,
            marks: false,
        };
        // 每行前面两格槽，内容照终端宽减两格排（坑 P5）。
        let laid = self
            .app
            .lay_inline(&self.laying, self.mark, width.saturating_sub(2), clock);
        let total = laid.lines.len();
        let from = self.printed.min(total);
        let settled = match last {
            true => total,
            false => laid.settled.clamp(from, total),
        };
        let text = super::super::osc8::lines(width, &laid.lines[from..], &laid.links[from..]);
        let (now, changing) = text.split_at((settled - from).min(text.len()));
        let room = usize::from(height.saturating_sub(1)).max(1);
        let (below, caret) = match last {
            true => (Vec::new(), None),
            false => self.below(width, height),
        };
        // 最下面那一块先占地方（太高的只露它的上半截），剩下的给正文，露最新的那一截。
        let below = &below[..below.len().min(room)];
        let keep = room - below.len();
        let changing = &changing[changing.len().saturating_sub(keep)..];
        let live = [changing, below].concat();
        let caret = caret
            .filter(|(row, _)| *row < below.len())
            .map(|(row, column)| (changing.len() + row, column));
        drop(self.painter.frame(now, &live, caret));
        self.printed = settled;
        self.painted = Instant::now();
    }

    /// 活动区最下面的那一块：前面空一行；抽屉开着（开满了那一小会儿）的是抽屉，没开着、在回答的是排着的插话和输入那几行。
    /// 另交回光标停在这一块的第几行、第几列。什么都不用画的是空的。
    #[optimize(size)]
    pub(super) fn below(&mut self, width: u16, height: u16) -> (Vec<String>, paint::Caret) {
        let shown = self
            .asked
            .is_some_and(|since| since.elapsed() >= DRAWER_SETTLE);
        if shown && let Some((mut drawn, at)) = self.app.drawer_inline(width, (height / 2).max(5)) {
            let mut lines = vec![String::new()];
            lines.extend(paint::rendered(&mut drawn));
            return (lines, at.map(|(row, column)| (row + 1, column)));
        }
        // 斜杠命令开的面板：画在这里等人选。
        if self.app.panel_inline() == Some(Shown::Picked) {
            let Some(mut drawn) = self.app.panel_block_inline(width, (height / 2).max(8)) else {
                return (Vec::new(), None);
            };
            let mut lines = vec![String::new()];
            lines.extend(paint::rendered(&mut drawn));
            return (lines, None);
        }
        // 抽屉刚开、还没画出来：输入那几行也不画（按键这时归抽屉）。
        if self.app.asking_inline() || !self.app.answering_inline() {
            return (Vec::new(), None);
        }
        let (rows, (row, column)) = self.app.input_inline(self.mark.0, width);
        let mut lines = vec![String::new()];
        lines.extend(paint::lines(width, &rows));
        (lines, Some((row + 1, column)))
    }

    /// 收尾：没印过的照最后的样子印出来，擦掉活动区，界面要说的那一句提示印在后面；交回退出码。
    #[optimize(size)]
    pub(super) fn end(&mut self) -> u8 {
        // AI 还没开始做事就被打断、撤掉了的那一轮：它的收尾行跟着藏了，照现在被打断时的样子印一行「已中断」（前面空一行，和提示符
        // 那一行隔开；那一刻已经印过开头空行的不再空）。接着的会话里撤销说明那一行照全屏画在后面（`/restore` 恢复得了）。
        if std::mem::take(&mut self.withdrawn) {
            let width = self.size.0;
            let mut lines = match self.lead {
                true => vec![String::new()],
                false => Vec::new(),
            };
            let rows = self.app.interrupted_inline(width.saturating_sub(2));
            lines.extend(paint::lines(width, &rows));
            drop(self.painter.frame(&lines, &[], None));
        }
        self.paint(true);
        if std::mem::take(&mut self.restored) {
            self.results.push(self.restored_text.clone());
        }
        if !self.results.is_empty() {
            let mut lines = vec![String::new()];
            lines.extend(self.results.drain(..).map(|line| format!("  {line}")));
            drop(self.painter.frame(&lines, &[], None));
        }
        drop(self.painter.finish());
        if let Some(notice) = &self.app.typing.notice {
            let mut out = io::stdout().lock();
            drop(writeln!(out, "  {}{}", notice.text, notice.tail));
            drop(out.flush());
        }
        match (self.interrupted || self.gone, self.failed) {
            (true, _) => INTERRUPTED,
            (false, true) => 1,
            (false, false) => 0,
        }
    }
}
