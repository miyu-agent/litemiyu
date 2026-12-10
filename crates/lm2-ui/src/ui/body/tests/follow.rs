//! 跟着最新的回答走（2026-11-30 帮手九十六）：一口气整段到的回答，重画一帧、视口变矮一行、窗口变宽变窄都不停回它的开头；
//! 人按 Ctrl+End、自己滚回最底下以后接着跟，不再停回开头；人自己往上滚了的，新来的字不把视口拉走。在写的、后到的图把它撑高的
//! 照旧停在开头（`tui.md`「正文」第 1 条）。
//!
//! 每一帧照 `ui/body.rs` 的 `draw` 的先后：先算还在不在看（[`still_reading`]），再记下这一帧的最新那段，再定第一行。

use ratatui::layout::Rect;

use super::super::{first_row, still_reading};
use crate::body_view::BodyView;
use crate::transcript::Transcript;
use crate::ui::row_cache::Rows;

/// 最新那段回答的编号。
const REPLY: u64 = 7;

/// 画一帧：上面 `before` 行是别的，最新那段回答从第 `before` 行起、占 `len` 行，`writing` 是还在写。交回第一行露的是第几行。
fn frame(view: &mut BodyView, area: Rect, (before, len, writing): (usize, usize, bool)) -> usize {
    let rows = Rows::of_blank(&[(before, Some(1)), (len, Some(REPLY as usize))]);
    let latest = Some((REPLY, before, writing, len));
    view.reading = still_reading(view, latest, area.width);
    view.latest = Some((REPLY, before));
    view.latest_rows = Some((area.width, len));
    let first = first_row(&rows, area, view, (true, false), &Transcript::default());
    view.first = first;
    view.rows = rows;
    first
}

#[test]
fn a_whole_reply_that_just_fits_keeps_following_on_every_redraw() {
    // 帮手七十的 `follow.py`：40 轮里 2～3 轮答完以后正文离开了最底下。一口气整段到的回答（写完了才画到），开头落在视口第二行，
    // 头一帧照旧跟着；原来随便下一帧（改窗口大小的重画、读回放掉的段、计时器）都照「上一帧开头露着」把它停回开头，收尾那一行
    // 落到看不见的地方。
    let area = Rect::new(0, 0, 40, 10);
    let mut view = BodyView::default();
    // 39 行露 10 行：最底下第一行是第 29 行，回答从第 30 行起。
    for redraw in 0..4 {
        assert_eq!(frame(&mut view, area, (30, 9, false)), 29, "第 {redraw} 帧");
        assert_eq!(view.top, None, "第 {redraw} 帧还跟着最新的");
    }
    // 视口矮了一行（运行状态行、面板）：贴着底边走，不停回开头。
    let short = Rect::new(0, 0, 40, 9);
    assert_eq!(frame(&mut view, short, (30, 9, false)), 30);
    assert_eq!(view.top, None, "视口变矮还跟着");
    // 窗口变窄、回答重折多了一行：重折的不算撑高。
    let narrow = Rect::new(0, 0, 39, 9);
    assert_eq!(frame(&mut view, narrow, (30, 10, false)), 31);
    assert_eq!(view.top, None, "重折以后还跟着");
    assert_eq!(frame(&mut view, area, (30, 9, false)), 29);
    assert_eq!(view.top, None, "改回来还跟着");
}

#[test]
fn a_reply_that_grows_while_its_top_shows_still_stops_at_its_start() {
    let area = Rect::new(0, 0, 40, 10);
    // 在写的：放得下时跟着，长过视口停在开头（上面让两行给钉着的那一行）。
    let mut view = BodyView::default();
    assert_eq!(frame(&mut view, area, (30, 5, true)), 25);
    assert_eq!(frame(&mut view, area, (30, 12, true)), 28, "长过视口：停住");
    assert!(view.auto && view.top == Some(28));
    // 写完了的：后到的图把它撑高（同一个宽度下多了几行），开头还露着，也停在开头（2026-10-02 项目主人报的 mermaid）。
    let mut view = BodyView::default();
    assert_eq!(frame(&mut view, area, (30, 5, false)), 25);
    assert_eq!(frame(&mut view, area, (30, 12, false)), 28, "图撑高：停住");
    assert!(view.auto);
}

#[test]
fn ctrl_end_above_a_whole_reply_goes_to_the_bottom() {
    // 帮手七十的长剧本：滚轮往上翻过最新那段的开头再按 Ctrl+End，23 次里 5 次停在那段回答的开头（「跳转到底部」还在）。
    let area = Rect::new(0, 0, 40, 10);
    let mut view = BodyView::default();
    assert_eq!(frame(&mut view, area, (30, 40, false)), 60);
    while view.first >= 30 {
        view.page(false);
        frame(&mut view, area, (30, 40, false));
    }
    assert_eq!(view.top, Some(view.first), "翻上去了");
    view.follow();
    assert_eq!(
        frame(&mut view, area, (30, 40, false)),
        60,
        "Ctrl+End 到最底下"
    );
    assert_eq!(view.top, None);
    assert_eq!(
        frame(&mut view, area, (30, 40, false)),
        60,
        "下一帧也在最底下"
    );
}

#[test]
fn scrolled_up_stays_put_while_she_writes_and_follows_again_once_back_at_the_bottom() {
    let area = Rect::new(0, 0, 40, 10);
    for back in ["Ctrl+End", "滚轮滚回底"] {
        let mut view = BodyView::default();
        assert_eq!(frame(&mut view, area, (30, 5, true)), 25);
        // 回答还短的时候人往上翻了半屏：后面的字来了，看着的地方不动。
        view.page(false);
        assert_eq!(frame(&mut view, area, (30, 5, true)), 20);
        for len in [20, 40, 60] {
            assert_eq!(
                frame(&mut view, area, (30, len, true)),
                20,
                "{back}：往上翻着，长到 {len} 行也不动"
            );
            assert_eq!(view.top, Some(20));
        }
        if back == "Ctrl+End" {
            view.follow();
        } else {
            while view.top.is_some() {
                view.page(true);
                frame(&mut view, area, (30, 60, true));
            }
        }
        assert_eq!(
            frame(&mut view, area, (30, 60, true)),
            80,
            "{back}：到最底下"
        );
        // 回到底以后接着跟，不再停回这段的开头。
        for len in [62, 70, 90] {
            assert_eq!(
                frame(&mut view, area, (30, len, true)),
                30 + len - 10,
                "{back}：回到底以后长到 {len} 行，接着跟"
            );
            assert_eq!(view.top, None);
        }
    }
}
