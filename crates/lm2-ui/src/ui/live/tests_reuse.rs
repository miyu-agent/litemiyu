//! 整帧留给快路径的那几块格子每帧接着用，不放掉再要（帮手一百二十三，2026-12-01）。
//!
//! 流式出字一秒二三十帧，每一帧都整帧画。原来每帧开头把上一帧留下的运行状态行（底下的、画成的两份）和有登记的那几行全部放掉，
//! 画的时候再照这一帧的大小一份份要回来。发版的程序用 musl 的分配器，这几块的大小档一组只占一页、单独向系统要：一组里的全放掉
//! 就整页还给系统，下一刻又要回来，流式出字时一帧多一两对 `mmap`/`munmap`。这里查的是「接着用」：留下的格子多过这一帧要的，
//! 照旧留着（窗口变窄了也不缩回去重要），同样大小的一帧接一帧不换地方。

use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::app::App;
use crate::config::Config;
use crate::core::{Block, Core, Push, Update};

/// 正文里流着的字：中文、表情结尾。
const PIECE: &str = "流式出字的一段，中文和宽字，结尾是表情 🙂";

/// 你说了一句、她正在一段段回（运行状态行在走），照 `width`×`height` 画一帧整帧，再接着流一段。
fn streamed(app: &mut App, (width, height): (u16, u16), at: Instant) {
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    super::frame(&mut buffer, app, at);
    app.core(Update::Push(Push::Delta {
        index: 0,
        text: PIECE.to_owned(),
    }));
}

/// 一块格子在哪、留着多大。
type Spot = (usize, usize);

/// 运行状态行两份格子、有登记的每一行：各自在哪、留着多大。
fn kept(app: &App) -> (Vec<Spot>, Vec<Spot>) {
    let live = &app.screen.live;
    let pulse = live.pulse.as_ref().expect("在流着，运行状态行画了");
    let pulse = [&pulse.under, &pulse.drawn]
        .iter()
        .map(|cells| (cells.as_ptr() as usize, cells.capacity()))
        .collect();
    let rows = live
        .rows
        .iter()
        .map(|(_, cells)| (cells.as_ptr() as usize, cells.capacity()))
        .collect();
    (pulse, rows)
}

#[test]
fn whole_frames_reuse_the_cells_kept_for_the_quick_path_整帧接着用留下的格子() {
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.talk
        .transcript
        .user("写一段长一点的说明 😀".to_owned(), Vec::new());
    app.core(Update::Push(Push::TurnStarted(1, None)));
    app.core(Update::Push(Push::BlockStart {
        index: 0,
        block: Block::Text,
    }));
    let mut at = Instant::now();
    let wide = (160, 45);
    streamed(&mut app, wide, at);
    let (pulse, rows) = kept(&app);
    assert!(!rows.is_empty(), "流着的时候也留下了运行状态行那几行");
    for _ in 0..20 {
        at += Duration::from_millis(33);
        streamed(&mut app, wide, at);
        let (now_pulse, now_rows) = kept(&app);
        assert_eq!(now_pulse, pulse, "运行状态行的两份格子一帧接一帧不换地方");
        assert_eq!(now_rows, rows, "有登记的那几行一帧接一帧不换地方");
    }
    // 窗口变窄：留下的比这一帧要的多，照旧留着（每帧照这一帧的大小重要的，只有这一帧那么大）。
    at += Duration::from_millis(33);
    streamed(&mut app, (80, 24), at);
    let (narrow_pulse, narrow_rows) = kept(&app);
    for ((_, before), (_, after)) in pulse.iter().zip(&narrow_pulse) {
        assert!(
            after >= before,
            "运行状态行的格子留着：原来 {before}，变窄以后 {after}"
        );
    }
    // 变窄以后多出来的行（原来没有的）才新要。
    let narrowest = rows.iter().map(|(_, cap)| *cap).min().unwrap_or(0);
    let reused = narrow_rows
        .iter()
        .filter(|(_, cap)| *cap >= narrowest)
        .count();
    assert!(
        reused >= rows.len().min(narrow_rows.len()),
        "有登记的行留着：原来 {rows:?}，变窄以后 {narrow_rows:?}"
    );
}
