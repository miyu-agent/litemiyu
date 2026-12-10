//! 正文区：最新那段回答算不算还在看（长过视口时停在它的开头，`tui.md`「正文」第 1 条）。从 `ui/body.rs` 拆出来（那一份到了
//! 500 行，2026-11-30 帮手九十六）。

/// 最新的那段回答（编号、第一行、还在不在写、占几行）算不算在看：在写的算；写完了的，上一帧（`view.latest`、`view.first`）
/// 它的开头还露着、这一帧又比上一帧长了（同一个字宽 `width` 下，`view.latest_rows`）才算（`tui.md`「正文」第 1 条：后到的图、
/// 卡片把它撑高时停住）。
///
/// 只是又画了一帧的不算（2026-11-30 帮手九十六）：一口气整段到的回答，开头落在视口最上面两行里时，头一帧照旧跟着最新的，
/// 原来随便哪一帧重画（改窗口大小、读回放掉的段、到点的计时器）都照「上一帧开头露着」把它停回开头，正文离开了最底下、
/// 收尾那一行在看不见的地方。窗口变宽变窄重折出来的行数也不算撑高。
pub(super) fn still_reading(
    view: &crate::body_view::BodyView,
    latest: Option<(u64, usize, bool, usize)>,
    width: u16,
) -> Option<(u64, usize)> {
    let (id, start, writing, len) = latest?;
    let seen = view
        .latest
        .is_some_and(|(was, top)| was == id && top >= view.first);
    let grown = view
        .latest_rows
        .is_some_and(|(was_width, was_len)| was_width == width && len > was_len);
    (writing || (seen && grown)).then_some((id, start))
}
