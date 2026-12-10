//! Ctrl+L、翻页、重排几帧、读到哪、选区跟着条目（从 `ui/body/tests.rs` 拆出来，门禁每个文件不超过 500 行；测试原样）。

use super::*;

#[test]
fn with_the_cap_the_end_of_a_turn_does_not_drop_the_rows() {
    let running = Rect::new(0, 0, 10, 10);
    let idle = Rect::new(0, 0, 10, 12);
    let mut view = BodyView::default();
    assert_eq!(
        first_row(
            &rows(13),
            running,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        3
    );
    // 一轮结束，运行状态行那一块收起，视口长高两行：开着封顶时不往下落，多出的两行空着。
    view.hold();
    assert_eq!(
        first_row(
            &rows(13),
            idle,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        3
    );
    assert_eq!(
        first_row(
            &rows(13),
            idle,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        3,
        "下一帧照旧不动"
    );
    // 没按住的：贴着底边落两行（命令列表关了、输入框变矮了照这样）。
    let mut view = BodyView::default();
    assert_eq!(
        first_row(
            &rows(13),
            running,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        3
    );
    assert_eq!(
        first_row(
            &rows(13),
            idle,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        1
    );
}

#[test]
fn ctrl_l_empties_the_view_and_keeps_the_rows() {
    let area = Rect::new(0, 0, 10, 10);
    let mut view = BodyView::default();
    view.rows = rows(30);
    view.clear();
    // 30 行全顶上去，视口是空的；往回滚还在。
    assert_eq!(
        first_row(
            &rows(30),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        30
    );
    // 新的字从空着的视口顶上往下长。
    assert_eq!(
        first_row(
            &rows(33),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        30
    );
    view.top = Some(0);
    assert_eq!(
        first_row(
            &rows(33),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        0
    );
}

#[test]
fn after_ctrl_l_a_shorter_view_does_not_push_new_rows_up() {
    let tall = Rect::new(0, 0, 10, 10);
    let short = Rect::new(0, 0, 10, 7);
    let mut view = BodyView::default();
    view.rows = rows(30);
    view.clear();
    assert_eq!(
        first_row(
            &rows(30),
            tall,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        30
    );
    // 发出一句话（4 行），运行状态行那一块长出来，视口矮了 3 行：还从清屏那一行露起，不切掉开头。
    assert_eq!(
        first_row(
            &rows(34),
            short,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        30
    );
    assert_eq!(
        first_row(
            &rows(35),
            short,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        30
    );
    // 一轮结束，那一块收起：照旧从清屏那一行露起。
    assert_eq!(
        first_row(
            &rows(35),
            tall,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        30
    );
    // 新的字多到放不下了，才贴着底边走。
    assert_eq!(
        first_row(
            &rows(45),
            short,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        38
    );
}

#[test]
fn page_keys_move_half_a_screen() {
    let area = Rect::new(0, 0, 10, 10);
    let mut view = BodyView::default();
    view.area = area;
    // 画的时候会把露出的第一行记进 `view.first`，这里照做。
    let draw = |view: &mut BodyView| {
        view.first = first_row(&rows(50), area, view, (true, false), &Transcript::default());
        view.first
    };
    assert_eq!(draw(&mut view), 40);
    view.page(false);
    assert_eq!(draw(&mut view), 35, "翻半屏");
    view.page(true);
    assert_eq!(draw(&mut view), 40);
    assert!(view.top.is_none(), "翻到底又跟着最新的");
}

#[test]
fn scrolling_after_ctrl_l_does_not_bring_the_rows_back() {
    let area = Rect::new(0, 0, 10, 10);
    let mut view = BodyView::default();
    view.rows = rows(30);
    view.clear();
    assert_eq!(
        first_row(
            &rows(30),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        30
    );
    // 往下滚：还是空的。
    view.top = Some(33);
    assert_eq!(
        first_row(
            &rows(30),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        30
    );
    // 往上滚三行：看得到之前的最后三行。
    view.top = Some(27);
    assert_eq!(
        first_row(
            &rows(30),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        27
    );
    // 滚回底：又是空的。
    view.top = Some(30);
    assert_eq!(
        first_row(
            &rows(30),
            area,
            &mut view,
            (true, false),
            &Transcript::default()
        ),
        30
    );
}

#[test]
fn a_relayout_spread_over_frames_does_not_strand_the_view_at_the_end() {
    // 2026-10-02 项目主人报：最大化以后内容闪一下就没了，只剩最后一行。长会话整份重排分几帧做，没排到的先用旧行
    // （窄的、行多），「只往下走」记住了那时的底边，排完行少了，视口停在末尾。
    let blank = rows(1).get(0).unwrap().to_row();
    let chunks = |a: usize, b: usize| {
        crate::ui::row_cache::Rows::of_chunks(
            &[
                (a, Some(0)),
                (1, None),
                (b, Some(1)),
                (1, None),
                (2, Some(2)),
            ],
            &blank,
        )
    };
    let mut view = BodyView::default();
    let half = Rect::new(0, 0, 40, 10);
    let max = Rect::new(0, 0, 80, 10);
    view.rows = chunks(40, 40);
    view.area = half;
    // 变宽的第一帧：最后一条排好了，前两条还是旧行。
    let mixed = chunks(40, 40);
    let first = first_row(
        &mixed,
        max,
        &mut view,
        (false, false),
        &Transcript::default(),
    );
    view.rows = mixed;
    assert_eq!(first, 84 - 10);
    // 下一帧排完了：行少了，照新的露最底下一截，不停在末尾。
    let done = chunks(10, 10);
    let first = first_row(&done, max, &mut view, (true, false), &Transcript::default());
    assert_eq!(first, 24 - 10, "露最底下一截");
}

#[test]
fn a_finished_reply_counts_as_read_only_while_its_top_was_showing() {
    // 2026-10-02 项目主人报：mermaid 画出来把回答顶上去。写完了的那段，上一帧开头还露着，后到的图把它撑高时停住；
    // 一口气整段到的（上一帧还没有它、开头已经在视口上面）照旧跟着最新的。
    // 2026-11-30 帮手九十六：「撑高」要写明——上一帧它占 6 行（字宽 40），这一帧 9 行。只是又画了一帧（行数没变）、窗口变宽变窄
    // 重折的，见下面后两条。
    let mut view = BodyView::default();
    view.first = 10;
    view.latest_rows = Some((40, 6));
    let still = |view: &BodyView, latest| super::super::still_reading(view, latest, 40);
    assert_eq!(
        still(&view, Some((7, 3, true, 9))),
        Some((7, 3)),
        "在写的一律算"
    );
    assert_eq!(
        still(&view, Some((7, 12, false, 9))),
        None,
        "上一帧还没有它"
    );
    view.latest = Some((7, 12));
    assert_eq!(still(&view, Some((7, 12, false, 9))), Some((7, 12)));
    view.latest = Some((7, 3));
    assert_eq!(
        still(&view, Some((7, 3, false, 9))),
        None,
        "开头早就顶出去了"
    );
    view.latest = Some((6, 12));
    assert_eq!(still(&view, Some((7, 12, false, 9))), None, "不是同一段");
    view.latest = Some((7, 12));
    assert_eq!(
        still(&view, Some((7, 12, false, 6))),
        None,
        "没长：只是又画了一帧（改窗口大小、读回放掉的段）"
    );
    assert_eq!(
        super::super::still_reading(&view, Some((7, 12, false, 9)), 30),
        None,
        "窗口变窄重折出来的行不算撑高"
    );
}

#[test]
fn a_selection_follows_its_entry_and_is_dropped_when_the_text_reflows() {
    // review C3（2026-10-11）：选区照行号记，上面的图加载好、一段收起、窗口变宽变窄以后反色漂到别处，复制到别的字。
    let blank = rows(1).get(0).unwrap().to_row();
    let of = |first: usize| {
        crate::ui::row_cache::Rows::of_chunks(&[(first, Some(0)), (1, None), (5, Some(1))], &blank)
    };
    let area = Rect::new(0, 0, 40, 30);
    let mut view = BodyView::default();
    view.rows = of(2);
    view.area = area;
    // 第二条的第 1、2 行：第 4、5 行。
    view.select = Some(((4, 3), (5, 8)));
    // 上面那条长了 3 行（图加载好）：选区跟着第二条往下挪 3 行，列不变。
    first_row(
        &of(5),
        area,
        &mut view,
        (true, false),
        &Transcript::default(),
    );
    assert_eq!(view.select, Some(((7, 3), (8, 8))));
    view.rows = of(5);
    // 窗口变窄：字重新折过，行列对不上了，选区不要了。
    first_row(
        &of(5),
        Rect::new(0, 0, 30, 30),
        &mut view,
        (true, false),
        &Transcript::default(),
    );
    assert_eq!(view.select, None);
}

#[test]
fn clearing_right_after_a_reply_that_fit_does_not_stop_at_its_start() {
    // 2026-10-16 项目主人报：刚起来的第一轮，回答一屏放得下，答完按 Ctrl+L，回答和收尾行还留着，再按一次才清干净。
    // 清屏以后视口要越过最新那段回答的开头，「长回答停在开头」照「上一帧开头还露着、还没停过」把它停住了。
    let blank = rows(1).get(0).unwrap().to_row();
    // 你说的话、思考、回答（编号 7，从第 8 行起）、收尾行：一共 16 行，20 行的视口放得下。
    let all = crate::ui::row_cache::Rows::of_chunks(
        &[
            (3, Some(0)),
            (1, None),
            (3, Some(1)),
            (1, None),
            (6, Some(2)),
            (1, None),
            (1, Some(3)),
        ],
        &blank,
    );
    let area = Rect::new(0, 0, 40, 20);
    let mut view = BodyView::default();
    assert_eq!(
        first_row(&all, area, &mut view, (true, false), &Transcript::default()),
        0
    );
    view.rows = all.clone();
    view.first = 0;
    view.latest = Some((7, 8));
    view.clear();
    // 下一帧：回答写完了、上一帧开头露着，又长了一行（后到的图），照 `still_reading` 算还在看。
    view.latest_rows = Some((40, 5));
    view.reading = super::super::still_reading(&view, Some((7, 8, false, 6)), 40);
    assert_eq!(view.reading, Some((7, 8)), "这一条的前提：算还在看");
    assert_eq!(
        first_row(&all, area, &mut view, (true, false), &Transcript::default()),
        all.len(),
        "一下就清干净，不停在回答的开头"
    );
}
