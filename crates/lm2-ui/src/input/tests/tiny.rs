//! 文字区很小时的鼠标（帮手七十四，2026-11-28，审计第一批第 7 条）：高 0 而不在第 0 行时（1 行高的终端、首页的框只露出一行），
//! 换下标那一句的 `clamp` 下界大于上界，发行版当场结束。每一种事件、每一处都不许崩。

use std::time::Duration;

use ratatui::layout::Rect;

use super::mouse;
use crate::input::InputBox;
use crate::term::event::{MouseButton, MouseEventKind};

const KINDS: [MouseEventKind; 6] = [
    MouseEventKind::Moved,
    MouseEventKind::Down(MouseButton::Left),
    MouseEventKind::Drag(MouseButton::Left),
    MouseEventKind::Up(MouseButton::Left),
    MouseEventKind::ScrollUp,
    MouseEventKind::ScrollDown,
];

fn spots(a: Rect) -> Vec<(u16, u16)> {
    let xs = [
        0,
        a.x.saturating_sub(1),
        a.x,
        a.right().saturating_sub(1),
        a.right(),
        u16::MAX,
    ];
    let ys = [
        0,
        a.y.saturating_sub(1),
        a.y,
        a.bottom().saturating_sub(1),
        a.bottom(),
        a.bottom() + 1,
        u16::MAX,
    ];
    xs.iter()
        .flat_map(|&x| ys.iter().map(move |&y| (x, y)))
        .collect()
}

/// 审计报告的原样：文字区 `(y=10, h=0)`，点在它上面一行（框露出来的那一行）。
#[test]
fn a_click_above_a_zero_high_text_area_does_not_crash() {
    let mut i = InputBox::new(8, Duration::from_millis(400));
    i.paste("第一行 👍🏽\n第二行 e\u{301}");
    i.place(Rect::new(2, 10, 40, 0));
    i.mouse(mouse(MouseEventKind::Down(MouseButton::Left), 5, 9), true);
    i.mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 5, 10), true);
    i.mouse(mouse(MouseEventKind::Up(MouseButton::Left), 5, 10), true);
}

#[test]
fn no_mouse_event_crashes_a_tiny_or_huge_text_area() {
    let text = "开头的中文 👩‍💻 e\u{301}\n".repeat(30) + "结尾的中文";
    for (x, y) in [(0, 0), (0, 1), (4, 9)] {
        for (w, h) in [
            (0, 0),
            (40, 0),
            (0, 3),
            (1, 1),
            (1, 0),
            (1, 30),
            (2000, 2),
            (6, 3000),
        ] {
            let area = Rect::new(x, y, w, h);
            for at in spots(area) {
                for kind in KINDS {
                    for inside in [true, false] {
                        let mut i = InputBox::new(8, Duration::from_millis(400));
                        i.paste(&text);
                        i.place(area);
                        i.mouse(
                            mouse(MouseEventKind::Down(MouseButton::Left), at.0, at.1),
                            inside,
                        );
                        i.mouse(mouse(kind, at.0, at.1), inside);
                        i.mouse(
                            mouse(MouseEventKind::Up(MouseButton::Left), at.0, at.1),
                            inside,
                        );
                    }
                }
            }
        }
    }
}
