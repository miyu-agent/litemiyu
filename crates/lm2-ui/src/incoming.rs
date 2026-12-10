//! 主循环等的东西（从 `main.rs` 分出来）：终端的事件、引擎的消息；一条条交给界面。

use std::io;

use crate::term::event::Event;

use crate::app::App;
use crate::core::Update;
use crate::screen::Screen;

/// 主循环等的东西：终端的事件，或者引擎的消息。
pub enum Incoming {
    /// 终端的事件；读不了终端的是错误。
    Terminal(io::Result<Event>),
    /// 引擎的消息。
    Core(Update),
    /// 终端回了它的字色或者底色（`theme/answer.rs`）。
    Color(crate::theme::Which, crate::theme::Rgb),
    /// 要问终端认不认 kitty 键盘协议了（`reader.rs`）：这一刻主线程不在写终端。
    Keyboard(crate::reader::Ask),
    /// 收到了要结束的信号（编号，`term/signals.rs`）：主循环自己认（`run.rs`），不交给界面。
    Signal(i32),
    /// 设置页的子进程退出了（CF-1，`embed.rs`）：主循环接回终端（`run/inside.rs`），不交给界面。
    Embedded,
}

impl Incoming {
    /// 按了键、粘贴的：不等这一拍就画（`pacing.rs`）。
    pub fn urgent(&self) -> bool {
        matches!(self, Incoming::Terminal(Ok(event)) if crate::pacing::urgent(event))
    }
}

/// 引擎推来的一段字（`Push::Delta`）接到通道里排在最后、还没收走的那一条后面（[`lm2_core::mpsc::Sender::send_merging`]，
/// 审计 L-2）：两条都是同一个会话（同一种推法）同一块里的一段字才并；并不了的原样交回。界面办一段段的字只是接在那一块后面
/// （`transcript/blocks.rs`、`jobs/activity.rs`），主循环又是收完一批才画一帧，所以并不并画出来的一样。
pub fn merge(last: &mut Incoming, next: Incoming) -> Option<Incoming> {
    let Incoming::Core(mut after) = next else {
        return Some(next);
    };
    let Incoming::Core(before) = last else {
        return Some(Incoming::Core(after));
    };
    let joined = match (piece(before), piece(&mut after)) {
        (Some((k1, s1, i1, text)), Some((k2, s2, i2, more))) if (k1, s1, i1) == (k2, s2, i2) => {
            text.push_str(more);
            true
        }
        _ => false,
    };
    if joined {
        None
    } else {
        Some(Incoming::Core(after))
    }
}

/// 一段字：哪一种推法、哪个会话、哪一块，和字。
fn piece(update: &mut Update) -> Option<(u8, &str, u64, &mut String)> {
    use crate::core::Push::Delta;
    match update {
        Update::Push(Delta { index, text }) => Some((0, "", *index, text)),
        Update::PushOf {
            session,
            push: Delta { index, text },
        } => Some((1, session, *index, text)),
        Update::Child {
            session,
            push: Delta { index, text },
        } => Some((2, session, *index, text)),
        Update::ViewPush {
            session,
            push: Delta { index, text },
        } => Some((3, session, *index, text)),
        _ => None,
    }
}

/// 收一条：终端的事件、引擎的消息。终端换了大小的，屏幕先记下新的，下一帧整屏重写。
///
/// # Errors
///
/// 终端读不了了：没法再交互，主循环退出。
pub fn dispatch<W: io::Write>(
    app: &mut App,
    screen: &mut Screen<W>,
    message: Incoming,
) -> io::Result<()> {
    match message {
        Incoming::Terminal(Ok(event)) => {
            if let Event::Resize(width, height) = event {
                screen.resize(width, height);
                // 换了大小、缩放了字体：一格多少像素重新问（拖滚动条按像素算，审计 #067）。
                app.screen.pixel.cell = crate::pixel_mouse::cell();
            }
            app.handle(event);
        }
        Incoming::Terminal(Err(error)) => return Err(error),
        Incoming::Core(update) => app.core(update),
        Incoming::Color(which, rgb) => app.terminal_color(which, rgb),
        Incoming::Signal(_) | Incoming::Embedded => {}
        // 认得的打开（同 miyu-tui `main.rs` 的 `modes_on`）；退出、挂起、让出终端时关掉（`terminal.rs`）。
        Incoming::Keyboard(ask) => {
            if ask.answer() {
                crate::terminal::keyboard_on()?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Incoming, merge};
    use crate::core::{Push, Update};

    fn delta(session: &str, index: u64, text: &str) -> Incoming {
        Incoming::Core(Update::PushOf {
            session: session.to_owned(),
            push: Push::Delta {
                index,
                text: text.to_owned(),
            },
        })
    }

    fn texts(rx: &lm2_core::mpsc::Receiver<Incoming>) -> Vec<String> {
        rx.try_iter()
            .map(|m| match m {
                Incoming::Core(Update::PushOf {
                    push: Push::Delta { text, .. },
                    ..
                }) => text,
                _ => "（别的）".to_owned(),
            })
            .collect()
    }

    /// 审计 L-2：主循环没来收的时候，同一块里一段段的字并成一条（原来一段一条，一万段排一万条），字一个不少、先后不变。
    #[test]
    fn pieces_waiting_in_the_channel_join_into_one() {
        let (tx, rx) = lm2_core::mpsc::channel();
        let mut want = String::new();
        for i in 0..10_000 {
            let piece = format!("第{i}段字😀");
            want.push_str(&piece);
            assert!(tx.send_merging(delta("s1", 3, &piece), merge).is_ok());
        }
        assert_eq!(texts(&rx), [want], "一万段并成一条，接得一字不差");
    }

    #[test]
    fn only_the_same_block_of_the_same_session_joins() {
        let (tx, rx) = lm2_core::mpsc::channel();
        for m in [
            delta("s1", 0, "甲"),
            delta("s1", 1, "乙"),
            delta("s2", 1, "丙"),
            Incoming::Signal(15),
            delta("s2", 1, "丁"),
            delta("s2", 1, "🙂"),
        ] {
            assert!(tx.send_merging(m, merge).is_ok());
        }
        assert_eq!(texts(&rx), ["甲", "乙", "丙", "（别的）", "丁🙂"]);
        // 收走了的不再往里并：后来的另排一条。
        assert!(tx.send_merging(delta("s2", 1, "戊"), merge).is_ok());
        assert_eq!(texts(&rx), ["戊"]);
    }
}
