//! `Ctrl+Enter`：不等这一轮结束，打断当前的回答，把还没发出的排着的话（包括正在打的）马上发出去（`tui.md`「按键」，WD-2、
//! AF-4）。全屏界面（`keys.rs`）和 shell 集成（SH-7，`shellhook/run/frame.rs`）用这同一份。

use super::super::App;
use crate::core::Command;
use crate::input::Action;
use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

impl App {
    /// 在回答时按了 `Ctrl+Enter`，输入框照回车办过了、交回 `action`：有字的先交（排进队）；还有没随哪一次请求发出的排着的话，
    /// 打断这一轮、马上发。没有排着的（输入框也是空的）什么都不做，不当打断用；正在切换会话的不打断（[`App::switching`]）。
    /// 交这一句和发打断之间引擎可能已经把这一句落了盘、撤掉重发带上了它：被打断的请求带上了、还没回字的也接着发（`carried`，
    /// AF-4），不然这一句留在被打断的这一轮里没人回应。
    pub(in crate::app) fn send_now(&mut self, action: Action) {
        if let Action::Submit(text) = action {
            self.submit(text);
        }
        if self.talk.transcript.unsent_queued() && !self.switching() {
            self.link.core.send(Command::Interrupt {
                send: true,
                carried: true,
            });
        }
    }

    /// shell 集成里回答时按了 `Ctrl+Enter`（SH-7）：同全屏。输入框里是斜杠命令、`!` 命令的不交（同回车插话，
    /// [`App::interject_inline`]），只为已经排着的话打断；没在回答的什么都不做。
    pub fn send_now_inline(&mut self) {
        if !self.answering_inline() {
            return;
        }
        let text = self.typing.input.editor.text().trim_start();
        let command = text.starts_with('/') || self.typing.input.shell();
        let action = match text.is_empty() || command {
            true => Action::None,
            false => self
                .typing
                .input
                .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        };
        self.send_now(action);
    }
}
