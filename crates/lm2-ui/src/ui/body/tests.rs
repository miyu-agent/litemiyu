//! 正文区：视口第一行露哪一行、点开的一块铺底色的范围。
use ratatui::layout::Rect;

use super::first_row;
use crate::body_view::BodyView;
use crate::transcript::Transcript;
use crate::ui::rows::Row;

fn rows(n: usize) -> crate::ui::row_cache::Rows {
    crate::ui::row_cache::Rows::of_blank(&[(n, None)])
}

#[test]
fn a_shaded_block_starts_at_the_bar_and_ends_two_past_the_text() {
    // 2026-09-30 项目主人：原来铺满正文区，两边超出字太多。正文区从第 10 列起、缩进 2 格，字从第 14 列起、宽 73。
    let area = Rect::new(10, 0, 80, 20);
    assert_eq!(super::shade_span(area, 2, 73), (12, 77));
}

#[test]
fn shrinking_content_does_not_pull_the_rows_back_down() {
    let area = Rect::new(0, 0, 10, 10);
    let mut view = BodyView::default();
    // 30 行露 10 行：跟着最新的，第一行是第 20 行。
    assert_eq!(
        first_row(
            &rows(30),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        20
    );
    // 思考的预览收起，少了 8 行：已经顶上去的不掉下来。
    assert_eq!(
        first_row(
            &rows(22),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        20
    );
    // 新的字来了，接着往下走。
    assert_eq!(
        first_row(
            &rows(35),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        25
    );
    // 撤销藏起了几轮，只剩 27 行：已经顶上去的不掉下来。
    assert_eq!(
        first_row(
            &rows(27),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        25
    );
    // 接着发出一句话，多了 4 行：不往回跳，照旧只往下走。
    view.follow();
    assert_eq!(
        first_row(
            &rows(31),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        25
    );
    // 滚上去看，再发一句话：回到最底下。
    view.top = Some(5);
    assert_eq!(
        first_row(
            &rows(31),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        5
    );
    view.follow();
    assert_eq!(
        first_row(
            &rows(36),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        26
    );
}

#[test]
fn a_cleared_screen_keeps_its_place_when_the_window_gets_wider() {
    // 2026-10-02 项目主人报：半屏时清过屏，最大化以后正文全空，滚一下才回来。清屏那一刻记的是第几行，窗口变宽、
    // 长段落折的行少了，那个行号落到了内容后面。
    let blank = rows(1).get(0).unwrap().to_row();
    let narrow = crate::ui::row_cache::Rows::of_chunks(
        &[
            (40, Some(0)),
            (1, None),
            (40, Some(1)),
            (1, None),
            (3, Some(2)),
        ],
        &blank,
    );
    let wide = crate::ui::row_cache::Rows::of_chunks(
        &[
            (10, Some(0)),
            (1, None),
            (10, Some(1)),
            (1, None),
            (3, Some(2)),
        ],
        &blank,
    );
    let mut view = BodyView::default();
    let half = Rect::new(0, 0, 40, 10);
    // 前两条以后清了屏：清屏那一行是第 81 行，第三条从第 82 行起，往下露。
    view.rows =
        crate::ui::row_cache::Rows::of_chunks(&[(40, Some(0)), (1, None), (40, Some(1))], &blank);
    view.area = half;
    view.clear();
    assert_eq!(
        first_row(
            &narrow,
            half,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        81
    );
    view.rows = narrow.clone();
    // 变宽：清屏那一行跟着第二条的末尾走，第三条照样露着。
    let max = Rect::new(0, 0, 80, 10);
    let first = first_row(&wide, max, &mut view, (true, false), &Transcript::default());
    assert_eq!(first, 21, "清屏那一行跟着第二条走");
    assert!(first < wide.len(), "不空着");
}

#[test]
fn opening_the_bottom_line_pushes_up_to_show_what_opened() {
    // 2026-10-02 项目主人报：最底下的撤销那一行点开以后什么都看不见。点开的那一行留在原位、展开的往下长，
    // 长到视口外面去了：要露出展开的内容，往上推，但被点的那一行不推出视口。
    use crate::ui::rows::Target;
    let mut all = rows(30);
    let mut v: Vec<Row> = (0..30).map(|i| all.get(i).unwrap().to_row()).collect();
    for row in &mut v[25..30] {
        row.target = Some(Target::Entry(5));
    }
    all = v.into();
    let area = Rect::new(0, 0, 10, 10);
    let mut view = BodyView::default();
    view.anchor = Some((Target::Entry(5), 9));
    assert_eq!(
        first_row(&all, area, &mut view, (true, false), &Transcript::default()),
        20,
        "展开的五行都露出来"
    );
    // 展开的比视口还高：被点的那一行顶到最上面为止。
    let mut tall: Vec<Row> = (0..40).map(|_| all.get(0).unwrap().to_row()).collect();
    for row in &mut tall[25..40] {
        row.target = Some(Target::Entry(5));
    }
    let tall: crate::ui::row_cache::Rows = tall.into();
    let mut view = BodyView::default();
    view.anchor = Some((Target::Entry(5), 9));
    view.top = Some(0);
    assert_eq!(
        first_row(
            &tall,
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        25
    );
}

#[test]
fn a_menu_opening_and_closing_does_not_leave_a_gap() {
    let tall = Rect::new(0, 0, 10, 10);
    let short = Rect::new(0, 0, 10, 5);
    let mut view = BodyView::default();
    assert_eq!(
        first_row(
            &rows(30),
            tall,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        20
    );
    // 命令列表打开，视口矮了 5 行：贴着底边，往上让。
    assert_eq!(
        first_row(
            &rows(30),
            short,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        25
    );
    // 列表关掉，视口又高了：内容跟着下来，不留空白。
    assert_eq!(
        first_row(
            &rows(30),
            tall,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        20
    );
}

#[test]
fn a_wider_window_rewraps_and_does_not_hold_the_old_row_numbers() {
    let narrow = Rect::new(0, 0, 40, 30);
    let wide = Rect::new(0, 0, 120, 60);
    let mut view = BodyView::default();
    assert_eq!(
        first_row(
            &rows(200),
            narrow,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        170
    );
    // 最大化：宽了，200 行折成 100 行，视口高了一倍。照最新的露满，不只剩一行。
    assert_eq!(
        first_row(
            &rows(100),
            wide,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        40
    );
}

#[test]
fn short_content_stays_at_the_top_when_the_view_gets_shorter() {
    let tall = Rect::new(0, 0, 10, 20);
    let short = Rect::new(0, 0, 10, 17);
    let mut view = BodyView::default();
    assert_eq!(
        first_row(
            &rows(3),
            tall,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        0
    );
    // 开始回答，运行状态行那一块长出来，视口矮了 3 行：放得下的照旧从第一行露起。
    assert_eq!(
        first_row(
            &rows(3),
            short,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        0
    );
}

#[test]
fn the_end_of_a_turn_lets_the_rows_settle_once() {
    let area = Rect::new(0, 0, 10, 10);
    let mut view = BodyView::default();
    assert_eq!(
        first_row(
            &rows(30),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        20
    );
    // 思考、工具收成一行，少了 8 行：回答进行中不动。
    assert_eq!(
        first_row(
            &rows(22),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        20
    );
    // 一轮结束：放开一次，上面的行补满空白。
    view.settle();
    assert_eq!(
        first_row(
            &rows(22),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        12
    );
}

#[test]
fn a_long_reply_stops_at_its_first_row_until_her_next_step() {
    let area = Rect::new(0, 0, 10, 10);
    let mut view = BodyView::default();
    // 她的正文（编号 7）从第 15 行起。
    view.reading = Some((7, 15));
    // 开头顶到第三行就停：最上面两行让给往上翻着时钉的那一行和它下面空的一行（`pinned.rs`，Miyu `b4aeb681`、`343bb02e`）。
    assert_eq!(
        first_row(
            &rows(20),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        10,
        "放得下：照旧跟着"
    );
    assert_eq!(
        first_row(
            &rows(25),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        13,
        "开头顶到第三行：停住"
    );
    assert_eq!(
        first_row(
            &rows(40),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        13,
        "后面的字在下面长"
    );
    // 她开始下一步：回到最底下接着跟。
    view.resume();
    assert_eq!(
        first_row(
            &rows(42),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        32
    );
    // 下一段正文长了，又停在它的开头。
    view.reading = Some((9, 44));
    assert_eq!(
        first_row(
            &rows(60),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        42
    );
}

#[test]
fn scrolled_back_to_the_bottom_the_same_reply_does_not_stop_again() {
    let area = Rect::new(0, 0, 10, 10);
    let mut view = BodyView::default();
    view.area = area;
    view.reading = Some((7, 15));
    view.first = first_row(
        &rows(30),
        area,
        &mut view,
        (true, false),
        &Transcript::default(),
    );
    assert_eq!(view.first, 13);
    // 人往下翻到底：跟着最新的，这一段不再停。
    while view.top.is_some() {
        view.page(true);
        view.first = first_row(
            &rows(30),
            area,
            &mut view,
            (true, false),
            &Transcript::default(),
        );
    }
    assert_eq!(
        first_row(
            &rows(36),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        26
    );
    // 人自己滚上去的：她开始下一步也不动。
    view.page(false);
    view.first = first_row(
        &rows(36),
        area,
        &mut view,
        (true, false),
        &Transcript::default(),
    );
    let kept = view.first;
    view.resume();
    assert_eq!(
        first_row(
            &rows(40),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        kept
    );
}

mod clear;
mod follow;
mod gaps;
