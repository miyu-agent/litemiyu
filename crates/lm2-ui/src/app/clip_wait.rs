//! `Ctrl+V`、`Alt+V` 读剪贴板不挡界面（2026-11-28 帮手七十八，审计清单甲 4）：按下时记住在哪儿写字（[`Place`]），在一条用完
//! 就退的小线程上跑剪贴板的命令（`clipboard/grab.rs`），主循环照 [`POLL`] 的节拍醒来收；等的时候照常画（转圈、流式出字）。原来
//! 在界面线程上依次跑，剪贴板的主人（卡住的应用、远程桌面）不回话时整个界面冻住 3～9 秒。
//!
//! 等的时候按的键、粘贴先攒着（`jump.rs` 的 `hold`），读回来（收了、读不成）以后照先后补办：人看到的先后和 Miyu 终端（同步读，
//! 按下以后的键都排在收图后面）一样。原来这时照常办，紧接着的回车把那句不带图发了出去，图后来落进空了的输入框（帮手一百二十，
//! 2026-12-01）。攒满 `jump::HOLD` 还没读回来的不等了，照读不成说一句，攒着的补办。
//!
//! 读回来时：
//! - 按下时那一处还在（同一个会话的输入框、同一个抽屉的同一处、同一个列表、配置界面的同一格），贴在光标现在的位置（等的时候
//!   按的键攒着，光标还在按下时那里）。
//! - 换了地方（切了会话、关了抽屉、开关了列表、配置界面换了一格或者关了）：不贴，提示一句（`clipboard_moved`）。
//! - 还没读回来又按了一下：不另起一条，等前一下的结果。
//!
//! 首次引导、配置界面里也走这一条（原来它们不认这两个键，按了什么都不发生，2026-11-28 用户：首次引导里密钥粘贴不进去）：
//! 只收字，读到的照终端送来的粘贴（`Event::Paste`）交给配置界面，正在写的那一处收下。

use lm2_core::mpsc;
use std::time::{Duration, Instant};

use super::App;
use crate::clipboard::{self, Grabbed};
use crate::term::event::Event;

/// 在等剪贴板时主循环隔多久醒来收一次：只在等的时候醒（空闲时没有这一项）。剪贴板命令一般几毫秒就回。
pub(super) const POLL: Duration = Duration::from_millis(10);

/// 按下以后过了这么久还没读回来，说一句「正在读取剪贴板」（`clipboard_reading`，帮手一百三十五）：等的时候按的键攒着不上屏，
/// 原来什么都不说，像是卡住了。macOS 读图要起两次 `osascript`，剪贴板里的图要现转格式时更久；一般几十毫秒就回的不说，免得
/// 一闪而过。
pub(super) const TELL_AFTER: Duration = Duration::from_millis(300);

/// 读剪贴板那条线程的栈：起几个剪贴板命令、读它们的输出（读的那条另起，`clipboard/read.rs`），用不着默认的 2 MB。
const STACK: usize = 128 * 1024;

/// 按下 `Ctrl+V` 时在哪儿写字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    /// 配置界面（首次引导）的哪一格（[`crate::settings::Settings::paste_place`]）。
    Settings(crate::settings::PastePlace),
    /// 输入历史列表的搜索。
    History,
    /// 抽屉：哪一次调用的、第几页、在不在写字。
    Drawer(String, usize, bool),
    /// `/model`、会话列表的搜索。
    List(Option<super::Panel>),
    /// 这个会话的输入框。
    Input(Option<String>),
}

/// 在等的那一次。
pub struct Waiting {
    got: mpsc::Receiver<Grabbed>,
    place: Place,
    /// 那一处只收字。
    text_only: bool,
    /// 什么时候按下的：过了 [`TELL_AFTER`] 还没读回来的说一句。
    since: Instant,
    /// 说过「正在读取剪贴板」了：读回来时收掉。
    told: bool,
}

impl App {
    /// 现在在哪儿写字。
    fn clip_place(&self) -> Place {
        if let Some(settings) = &self.settings {
            return Place::Settings(settings.paste_place());
        }
        if self.typing.history.open {
            return Place::History;
        }
        if let Some(d) = self.talk.drawers.current.as_ref() {
            return Place::Drawer(d.call_id.clone(), d.tab, self.talk.drawers.editing());
        }
        if self.list_search_open() {
            return Place::List(self.boxes.panel.clone());
        }
        Place::Input(self.talk.transcript.session.clone())
    }

    /// 按了 `Ctrl+V`、`Alt+V`：起一条线程读剪贴板，读回来由 [`App::poll_clipboard`] 贴。
    pub(super) fn paste_clipboard(&mut self) {
        if self.typing.clip.is_some() {
            return;
        }
        let place = self.clip_place();
        // 输入框、抽屉里答题时正在写字的收文件、图片；别处只收字。
        let text_only = !matches!(&place, Place::Input(_) | Place::Drawer(_, _, true));
        // 剪贴板里的图直接写进暂存的目录里的一个文件（CF-2），不经这个进程的内存；应急模式放内存里的不给。
        let spool = (!text_only).then(|| self.staging().spool()).flatten();
        let (send, got) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("clipboard".into())
            .stack_size(STACK)
            .spawn(move || {
                // 主循环不等了（已经退出）的不管。
                if send.send(clipboard::grab(text_only, spool)).is_err() {}
            });
        match spawned {
            Ok(_) => {
                self.typing.clip = Some(Waiting {
                    got,
                    place,
                    text_only,
                    since: Instant::now(),
                    told: false,
                });
            }
            Err(_) => {
                let note = self.unreadable(Some(clipboard::Unreadable::Failed), text_only);
                self.clip_note(note);
            }
        }
    }

    /// 在等剪贴板：主循环照 [`POLL`] 醒来（`deadline.rs`）。
    pub(super) fn clip_waiting(&self) -> bool {
        self.typing.clip.is_some()
    }

    /// 每一拍收一下：读回来了的贴到按下时那一处；那一处不在了的不贴、说一句。
    pub(super) fn poll_clipboard(&mut self) {
        let Some(waiting) = &mut self.typing.clip else {
            return;
        };
        let grabbed = match waiting.got.try_recv() {
            Ok(grabbed) => grabbed,
            Err(mpsc::TryRecvError::Empty) => {
                if !waiting.told && waiting.since.elapsed() >= TELL_AFTER {
                    waiting.told = true;
                    self.clip_reading(true);
                }
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Grabbed::failed(),
        };
        let Some(waiting) = self.typing.clip.take() else {
            return;
        };
        if waiting.told {
            self.clip_reading(false);
        }
        if self.clip_place() != waiting.place {
            let note = self.config.text().clipboard_moved.clone();
            return self.clip_note(note);
        }
        if matches!(waiting.place, Place::Settings(_)) {
            return match grabbed.text {
                Ok(text) if !text.is_empty() => self.settings_event(&Event::Paste(text)),
                read => {
                    let note = self.unreadable(read.err(), true);
                    self.clip_note(note);
                }
            };
        }
        if let Some(note) = self.paste_grabbed(grabbed, waiting.text_only) {
            self.clip_note(note);
        }
        // 收进来的图片块当场编好号：攒着的回车在下一帧画以前就补办（`jump.rs`），等不到画的时候编（原来发出去写成「[图片 0]」）。
        self.renumber_images();
    }

    /// 说「正在读取剪贴板」（`on`），或者读回来了、收掉还写着的那一句（别的话已经盖掉了它的不动）。写在哪儿同 [`App::clip_note`]；
    /// 输入框上面的那一句不到点消失，留到读回来。
    fn clip_reading(&mut self, on: bool) {
        let reading = self.config.text().clipboard_reading.clone();
        match (&mut self.settings, on) {
            (Some(settings), true) => {
                settings.status = Some((reading, crate::settings::Tone::Busy));
            }
            (Some(settings), false) => {
                if settings.status.as_ref().is_some_and(|(s, _)| *s == reading) {
                    settings.status = None;
                }
            }
            (None, true) => self.hint_until_key(reading),
            (None, false) => {
                if self
                    .typing
                    .notice
                    .as_ref()
                    .is_some_and(|n| n.text == reading)
                {
                    self.typing.notice = None;
                }
            }
        }
    }

    /// 读剪贴板没成的那一句：配置界面开着的写在它的状态行，不然写在输入框上面。
    fn clip_note(&mut self, note: String) {
        match &mut self.settings {
            Some(settings) => settings.status = Some((note, crate::settings::Tone::Bad)),
            None => self.hint(note, false),
        }
    }
}

#[cfg(test)]
mod tests {
    use lm2_core::mpsc;

    use super::{Place, Waiting};
    use crate::app::App;
    use crate::clipboard::{Grabbed, Unreadable};

    fn app() -> App {
        App::new(
            crate::config::Config::builtin().expect("出厂的配置读得懂"),
            crate::core::Core::idle(),
        )
    }

    /// 装作按下时在 `place`、只收字与否 `text_only`，交回往里送结果的那一头。
    fn waiting(app: &mut App, place: Place, text_only: bool) -> mpsc::Sender<Grabbed> {
        let (send, got) = mpsc::channel();
        app.typing.clip = Some(Waiting {
            got,
            place,
            text_only,
            since: std::time::Instant::now(),
            told: false,
        });
        send
    }

    fn text(t: &str) -> Grabbed {
        Grabbed {
            files: None,
            image: None,
            text: Ok(t.into()),
            pictured: false,
        }
    }

    fn notice(app: &App) -> Option<String> {
        app.typing.notice.as_ref().map(|n| n.text.clone())
    }

    /// 还没读回来时照常打字，读回来贴在光标那里；读回来以前又按一下不另起（还是那一次）。
    #[test]
    fn typing_goes_on_while_waiting_and_the_text_lands_at_the_cursor() {
        let mut app = app();
        let place = app.clip_place();
        let send = waiting(&mut app, place, false);
        app.poll_clipboard();
        assert!(app.clip_waiting(), "还没读回来：接着等");
        app.typing.input.paste("你好😀");
        // 又按了一下：已经在等的不另起（不会去跑剪贴板命令）。
        app.paste_clipboard();
        assert!(app.clip_waiting());
        send.send(text("、世界é")).expect("还在等");
        app.poll_clipboard();
        assert!(!app.clip_waiting());
        assert_eq!(app.typing.input.editor.text(), "你好😀、世界é");
    }

    /// 还没读回来时按的键攒着（同 Miyu 终端同步读：按下以后的键排在收进来的后面），读回来以后照先后补办（回车在端到端测试
    /// `paste_enter.rs` 里）。
    #[test]
    fn keys_pressed_while_waiting_come_after_what_is_read() {
        use crate::term::event::{Event, KeyCode, KeyEvent, KeyModifiers};
        let key = |c| Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        let mut app = app();
        app.typing.input.paste("看😀");
        let place = app.clip_place();
        let send = waiting(&mut app, place, false);
        app.handle(key('好'));
        app.handle(key('🎉'));
        assert_eq!(app.typing.input.editor.text(), "看😀", "还没读回来：键攒着");
        assert_eq!(app.held_events(), 2);
        send.send(text("、世界é")).expect("还在等");
        app.poll_clipboard();
        app.release_held();
        assert_eq!(app.held_events(), 0, "补办完了");
        assert_eq!(
            app.typing.input.editor.text(),
            "看😀、世界é好🎉",
            "读回来的在前、之后按的字在后"
        );
    }

    /// 过了 [`super::TELL_AFTER`] 还没读回来：说「正在读取剪贴板」，一直留着；读回来贴上以后收掉。刚按下的不说。
    #[test]
    fn a_slow_read_says_it_is_reading_and_the_note_goes_when_it_lands() {
        let mut app = app();
        let place = app.clip_place();
        let send = waiting(&mut app, place, false);
        app.poll_clipboard();
        assert_eq!(notice(&app), None, "刚按下：不说");
        let since = std::time::Instant::now()
            .checked_sub(super::TELL_AFTER)
            .expect("开机够久");
        if let Some(w) = app.typing.clip.as_mut() {
            w.since = since;
        }
        app.poll_clipboard();
        let reading = app.config.text().clipboard_reading.clone();
        assert_eq!(notice(&app), Some(reading.clone()));
        assert!(
            app.typing
                .notice
                .as_ref()
                .is_some_and(|n| n.until.is_none()),
            "不到点消失"
        );
        send.send(text("世界😀")).expect("还在等");
        app.poll_clipboard();
        assert_eq!(notice(&app), None, "读回来了：收掉");
        assert_eq!(app.typing.input.editor.text(), "世界😀");
        // 读不成的：照原因说，盖掉「正在读取」。
        let place = app.clip_place();
        drop(waiting(&mut app, place, false));
        if let Some(w) = app.typing.clip.as_mut() {
            w.since = since;
            w.told = true;
        }
        app.hint_until_key(reading);
        app.poll_clipboard();
        assert_eq!(
            notice(&app),
            Some(app.config.text().clipboard_unreadable.clone())
        );
    }

    /// 换了会话：读回来的不贴，说一句。
    #[test]
    fn a_read_that_comes_back_after_leaving_is_dropped_with_a_note() {
        let mut app = app();
        let send = waiting(&mut app, Place::Input(Some("别的会话".into())), false);
        send.send(text("密钥sk-")).expect("还在等");
        app.poll_clipboard();
        assert!(app.typing.input.editor.is_empty(), "没贴");
        assert_eq!(
            notice(&app),
            Some(app.config.text().clipboard_moved.clone())
        );
    }

    /// 读的线程没了、读不到的：照原因说；只收字的地方读到不是字的说「这里只能粘贴文字」。
    #[test]
    fn reads_that_fail_say_why() {
        let mut app = app();
        let place = app.clip_place();
        drop(waiting(&mut app, place.clone(), false));
        app.poll_clipboard();
        assert_eq!(
            notice(&app),
            Some(app.config.text().clipboard_unreadable.clone())
        );
        let send = waiting(&mut app, place, true);
        send.send(Grabbed {
            files: None,
            image: None,
            text: Err(Unreadable::NotText),
            pictured: false,
        })
        .expect("还在等");
        app.poll_clipboard();
        assert_eq!(
            notice(&app),
            Some(app.config.text().clipboard_text_only.clone())
        );
    }
}
