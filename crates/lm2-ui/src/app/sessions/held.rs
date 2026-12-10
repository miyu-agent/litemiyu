//! 会话的进出里先后要对的几样（2026-11-28 帮手七十九，LM-22、丁 2）：`-c`、`-s` 起来时开好以前回车说的话排到补完以后发；
//! 切走了的会话还排在通道里的推送不画。不变式见 `child.rs` 的 `switching`。

use super::super::App;
use super::Opening;

/// 切走了的主会话至多记几个（[`App::leaving`]）：通道里排着的推送只会是刚切走的那一两个的。
const LEFT_KEPT: usize = 8;

impl App {
    /// 打开旧会话没补完时回车（`keys.rs` 的 `submit`）：开的时候还没有主会话的（`-c`、`-s` 起来时），这句话只可能进正在开的那个，
    /// 字留在输入框里排着，补完了照常发（[`App::send_held`]）；交回是不是排上了。原来照常发出去、先画进空的正文，开好那一下正文
    /// 换掉，这句话从屏幕上没了。
    pub(in crate::app) fn hold_until_open(&mut self, draft: &crate::input::Draft) -> bool {
        if self.talk.opening == Opening::None
            || !self.talk.open_blank
            || self.talk.entering.is_some()
        {
            return false;
        }
        self.typing.input.editor.set_draft(draft.clone());
        self.talk.held_send = Some(draft.clone());
        true
    }

    /// 补完了：排着的那一句还原样在输入框里的，照常发（改过了的不发，留给人自己按回车）。
    pub(in crate::app) fn send_held(&mut self) {
        let Some(held) = self.talk.held_send.take() else {
            return;
        };
        if self.talk.opening == Opening::None && self.typing.input.draft() == held {
            let draft = self.typing.input.editor.take_draft();
            self.submit(draft);
        }
    }

    /// 切走了主会话 `was`（`/new`、打开别的会话）：记下，通道里还排着的它的推送不画（[`App::left_behind`]）。
    pub(in crate::app) fn leaving(&mut self, was: Option<String>) {
        let Some(was) = was else {
            return;
        };
        let left = &mut self.talk.left;
        left.retain(|id| *id != was);
        left.push(was);
        if left.len() > LEFT_KEPT {
            left.remove(0);
        }
    }

    /// 会话线程推来的（`Update::PushOf`）是不是切走了的那个会话的，不画（2026-11-28 帮手七十九，丁 2 第 3 处）：主会话开着的，
    /// 不是它的都不画（切进子会话的看的是停放着的主会话的编号；子会话自己的推送另走 `Update::Child`）；还没开主会话的
    /// （`/new` 以后、第一句话以前）只认切走了的那几个。原来 `/new`、切会话时界面当场换了一份正文，引擎收到命令才关上旧会话的闸，
    /// 这之间通道里已经排着的旧会话的推送画进了新的那一份。
    pub(in crate::app) fn left_behind(&self, session: &str) -> bool {
        match self.talk.main_session() {
            Some(main) => main != session,
            None => self.talk.left.iter().any(|id| id == session),
        }
    }
}
