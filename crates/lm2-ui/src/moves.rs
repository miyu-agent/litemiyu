//! 同一批收到的鼠标移动只办最后一个（2026-11-28 帮手八十七，S2）：终端开着 `?1003`，鼠标从窗口上划过一下就报几十个移动
//! 事件，主循环原来一个个办；悬停只看最后停在哪，中间那几个办了也白办，挂在悬停上的活（列表筛选、认指针下的是什么）跟着
//! 放大几十倍。
//!
//! 只合并**挨着的**几个移动（没按键的 `Moved`）：中间夹了别的（按键、点按、滚轮、拖动、引擎的消息）的，先把留着的那个移动
//! 办了再办它，先后不变。一批收完、画下一帧以前把留着的办掉（`run.rs`）。

use crate::incoming::Incoming;
use crate::term::event::{Event, MouseEventKind};

/// 留着的那一个移动。
#[derive(Default)]
pub struct Moves {
    held: Option<Incoming>,
}

impl Moves {
    /// 收到一条，交回现在要办的（照先后）：没按键的鼠标移动先留着、换掉前一个留着的，什么都不交回；别的先交回留着的那个
    /// 移动，再交回它自己。
    pub fn push(&mut self, message: Incoming) -> [Option<Incoming>; 2] {
        if moved(&message) {
            self.held = Some(message);
            return [None, None];
        }
        [self.held.take(), Some(message)]
    }

    /// 一批收完了：留着的那个移动（没有的是 `None`）。
    pub fn flush(&mut self) -> Option<Incoming> {
        self.held.take()
    }
}

/// 是没按键的鼠标移动。
fn moved(message: &Incoming) -> bool {
    matches!(message, Incoming::Terminal(Ok(Event::Mouse(m))) if m.kind == MouseEventKind::Moved)
}

#[cfg(test)]
mod tests {
    use super::Moves;
    use crate::incoming::Incoming;
    use crate::term::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };

    fn mouse(kind: MouseEventKind, column: u16) -> Incoming {
        Incoming::Terminal(Ok(Event::Mouse(MouseEvent {
            kind,
            column,
            row: 3,
            modifiers: KeyModifiers::NONE,
        })))
    }

    /// 一条事件写成一个词：哪一种、第几列。
    fn tag(message: &Incoming) -> String {
        match message {
            Incoming::Terminal(Ok(Event::Mouse(m))) => format!("{:?}@{}", m.kind, m.column),
            Incoming::Terminal(Ok(Event::Key(k))) => format!("{:?}", k.code),
            Incoming::Terminal(Ok(Event::Paste(text))) => format!("粘贴 {text}"),
            _ => "别的".to_string(),
        }
    }

    /// 一批照先后交进去，交回办了的（照先后）。
    fn run(batch: Vec<Incoming>) -> Vec<String> {
        let mut moves = Moves::default();
        let mut out = Vec::new();
        for message in batch {
            out.extend(moves.push(message).iter().flatten().map(tag));
        }
        out.extend(moves.flush().as_ref().map(tag));
        out
    }

    #[test]
    fn only_the_last_of_adjacent_moves_is_handled_and_the_order_stays() {
        let key = Incoming::Terminal(Ok(Event::Key(KeyEvent::new(
            KeyCode::Char('中'),
            KeyModifiers::NONE,
        ))));
        let batch = vec![
            mouse(MouseEventKind::Moved, 1),
            mouse(MouseEventKind::Moved, 2),
            mouse(MouseEventKind::Moved, 3),
            mouse(MouseEventKind::Down(MouseButton::Left), 3),
            mouse(MouseEventKind::Drag(MouseButton::Left), 4),
            mouse(MouseEventKind::Drag(MouseButton::Left), 5),
            mouse(MouseEventKind::Up(MouseButton::Left), 5),
            mouse(MouseEventKind::Moved, 6),
            key,
            mouse(MouseEventKind::Moved, 7),
            mouse(MouseEventKind::ScrollUp, 7),
            mouse(MouseEventKind::Moved, 8),
            Incoming::Terminal(Ok(Event::Paste("贴进来的字😀".into()))),
            mouse(MouseEventKind::Moved, 9),
            mouse(MouseEventKind::Moved, 10),
        ];
        assert_eq!(
            run(batch),
            vec![
                "Moved@3",
                "Down(Left)@3",
                "Drag(Left)@4",
                "Drag(Left)@5",
                "Up(Left)@5",
                "Moved@6",
                "Char('中')",
                "Moved@7",
                "ScrollUp@7",
                "Moved@8",
                "粘贴 贴进来的字😀",
                "Moved@10",
            ],
            "挨着的移动只留最后一个；点按、拖动、滚轮、按键、粘贴一个不少，先后不变"
        );
        assert!(run(Vec::new()).is_empty());
    }
}
