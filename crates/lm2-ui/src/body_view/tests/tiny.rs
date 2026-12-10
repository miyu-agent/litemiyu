//! 正文区很小时的鼠标（帮手七十四，2026-11-28，审计第一批第 7 条）：高 0 而不在第 0 行时，滚动条那一列的 `clamp` 下界大于上界，
//! 发行版当场结束；宽 0 时拖选贴边的那一句也一样。每一种事件、每一处（区内、区外、边上）都不许崩。

use super::{row, view_of};
use crate::term::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

const KINDS: [MouseEventKind; 8] = [
    MouseEventKind::Moved,
    MouseEventKind::Down(MouseButton::Left),
    MouseEventKind::Drag(MouseButton::Left),
    MouseEventKind::Up(MouseButton::Left),
    MouseEventKind::ScrollUp,
    MouseEventKind::ScrollDown,
    MouseEventKind::Down(MouseButton::Right),
    MouseEventKind::Up(MouseButton::Right),
];

/// 区内、区外、四条边和它们外面一格，加上屏幕的四个角。
fn spots(a: Rect) -> Vec<(u16, u16)> {
    let xs = [
        0,
        a.x.saturating_sub(1),
        a.x,
        a.x + a.width / 2,
        a.right().saturating_sub(1),
        a.right(),
        a.right() + 1,
        u16::MAX,
    ];
    let ys = [
        0,
        a.y.saturating_sub(1),
        a.y,
        a.y + a.height / 2,
        a.bottom().saturating_sub(1),
        a.bottom(),
        a.bottom() + 1,
        u16::MAX,
    ];
    xs.iter()
        .flat_map(|&x| ys.iter().map(move |&y| (x, y)))
        .collect()
}

fn event(kind: MouseEventKind, (column, row): (u16, u16)) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

/// 高 0、宽 0、1 行、1 列、很宽、很高，各在第 0 行（列）和不在第 0 行（列）。
fn areas() -> Vec<Rect> {
    let mut out = Vec::new();
    for (x, y) in [(0, 0), (0, 1), (3, 1), (2, 7)] {
        for (w, h) in [
            (0, 0),
            (80, 0),
            (0, 5),
            (1, 1),
            (1, 0),
            (0, 1),
            (1, 40),
            (60, 1),
            (2000, 3),
            (5, 3000),
        ] {
            out.push(Rect::new(x, y, w, h));
        }
    }
    out
}

#[test]
fn no_mouse_event_crashes_a_tiny_or_huge_body() {
    // 内容放不下才有滚动条：中文、表情、组合字符的六十行。
    let rows = (0..60)
        .map(|i| row(&format!("第 {i} 行 你好世界 👩‍💻 e\u{301} done")))
        .collect::<Vec<_>>();
    for area in areas() {
        for at in spots(area) {
            for kind in KINDS {
                let mut v = view_of(rows.clone());
                v.area = area;
                v.mouse(event(kind, at));
                // 按住以后区变小了再拖、松开（回答开始、抽屉弹出、窗口被挤小）：照上一帧的区按下，照这一帧的区拖、松开。
                let mut v = view_of(rows.clone());
                v.area = Rect::new(area.x, area.y, area.width.max(10), area.height.max(10));
                v.mouse(event(
                    MouseEventKind::Down(MouseButton::Left),
                    (area.x + 1, area.y + 1),
                ));
                v.area = area;
                v.mouse(event(MouseEventKind::Drag(MouseButton::Left), at));
                v.mouse(event(kind, at));
                v.mouse(event(MouseEventKind::Up(MouseButton::Left), at));
            }
        }
    }
}

/// 审计报告的原样：正文区 `(y=1, h=0)`，在第 1 行松开。
#[test]
fn releasing_on_a_zero_high_body_below_the_top_row_does_not_crash() {
    let mut v = view_of(vec![row("你好")]);
    v.area = Rect::new(0, 1, 80, 0);
    v.mouse(event(MouseEventKind::Up(MouseButton::Left), (5, 1)));
    v.mouse(event(MouseEventKind::Drag(MouseButton::Left), (5, 1)));
}
