//! 抽屉上的鼠标（帮手七十四，2026-11-28，审计第一批第 1 条）：多道题的提问答完最后一道、跳到「确认」页以后，下一帧画出来
//! 以前鼠标一动，原来拿上一帧选项页的行表去写 `cursor[tab]`，`tab` 等于页数，下标越界、发行版当场结束。

use ratatui::layout::Rect;

use crate::app::App;
use crate::config::Config;
use crate::core::{Asking, Core, Push, Update};
use crate::term::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

/// 开着一个提问抽屉的界面：`questions` 是题（JSON）。
fn asked(questions: crate::json::Value) -> App {
    let mut app = App::new(
        Config::builtin().expect("出厂的配置读得懂"),
        Core::new(|_| true),
    );
    app.core(Update::Ready("main".into()));
    let asked = crate::json::from_value(crate::json::json!({
        "call_id": "call_1_1",
        "questions": questions,
    }))
    .expect("事件读得懂");
    app.core(Update::Push(Push::Asking(Asking::Asked(asked))));
    assert!(app.talk.drawers.open(), "抽屉开着");
    app
}

/// 上一帧画的是选项页：抽屉那块在第 10 行起，第 2、3、4 行是第 0、1、2 项。
fn stale_rows(app: &mut App) -> Rect {
    let text = Rect::new(2, 10, 60, 8);
    app.screen.areas.text = text;
    app.screen.drawer_rows = vec![None, None, Some(0), Some(1), Some(2), None];
    text
}

fn at(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn moving_the_mouse_on_the_review_page_before_the_next_frame_does_not_crash() {
    let mut app = asked(crate::json::json!([
        {"header": "甲", "question": "第一道：删不删？👍🏽", "options": [{"label": "删掉"}, {"label": "保留"}]},
        {"header": "乙", "question": "第二道：留哪个？e\u{301}", "options": [{"label": "新的"}, {"label": "旧的"}]},
    ]));
    let text = stale_rows(&mut app);
    // 点两下第 0 项：两道都答了，跳到「确认」页（`tab == pages()`）。中间不画帧，行表还是选项页的。
    app.drawer_click(0);
    app.drawer_click(0);
    let d = app.talk.drawers.current.as_ref().expect("抽屉还开着");
    assert!(d.on_review(), "都答了到「确认」页");
    let cursor = d.cursor.clone();
    for row in text.y..text.bottom() {
        app.mouse(at(MouseEventKind::Moved, text.x + 3, row));
    }
    let d = app.talk.drawers.current.as_ref().expect("抽屉还开着");
    assert!(d.on_review(), "悬停不换页");
    assert_eq!(d.cursor, cursor, "「确认」页上悬停不挪任何一页的光标");
}

#[test]
fn hovering_with_rows_of_a_longer_page_keeps_the_cursor_on_an_item() {
    // 第一道三个选项（连「其他」四项），第二道一个选项（连「其他」两项）：答了第一道换到第二道，行表还是第一道的。
    let mut app = asked(crate::json::json!([
        {"question": "第一道", "options": [{"label": "一"}, {"label": "二"}, {"label": "三"}]},
        {"question": "第二道", "options": [{"label": "只有这个"}]},
    ]));
    let text = Rect::new(0, 3, 40, 8);
    app.screen.areas.text = text;
    app.screen.drawer_rows = vec![None, Some(0), Some(1), Some(2), Some(3)];
    app.drawer_click(0);
    let d = app.talk.drawers.current.as_ref().expect("抽屉还开着");
    assert_eq!(d.tab, 1, "换到第二道");
    for row in text.y..text.bottom() {
        app.mouse(at(MouseEventKind::Moved, 5, row));
        let d = app.talk.drawers.current.as_ref().expect("抽屉还开着");
        assert!(
            d.cursor[d.tab] < d.items(d.tab).len(),
            "光标落在这一页的某一项上：{:?}",
            d.cursor
        );
    }
    // 按下也一样：上一页的第 3 项在这一页没有，点了不动。
    app.mouse(at(MouseEventKind::Down(MouseButton::Left), 5, text.y + 4));
    assert!(app.talk.drawers.open(), "点了不存在的项不交");
}

/// 审计 LM-08（照它的例子改写）：`Ctrl+R` 开着时括号粘贴进 1000 个字的中文：下一帧给每一条历史排一遍，切截的内层不许是平方。
#[test]
fn pasting_a_long_paragraph_into_the_history_search_is_not_quadratic_per_frame() {
    use crate::input::Draft;
    use crate::term::event::{KeyCode, KeyEvent};
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    let mut app = App::new(
        Config::builtin().expect("出厂的配置读得懂"),
        Core::new(|_| true),
    );
    for i in 0..200 {
        app.typing.input.remember(Draft::plain(&format!(
            "第 {i} 次：帮我看看构建日志里链接器报的错，是不是静态库的顺序不对"
        )));
    }
    app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    assert!(app.typing.history.open, "Ctrl+R 开了列表");
    let paragraph = "我们在发布之前需要确认所有平台的安装包都已经上传完成并且校验和一致否则用户下载以后会报错👍🏽";
    let pasted: String = paragraph.chars().cycle().take(1000).collect();
    app.paste(&pasted);
    crate::fuzzy::PIECE_STEPS.with(|n| n.set(0));
    let mut buffer = Buffer::empty(Rect::new(0, 0, 100, 40));
    crate::ui::draw(&mut crate::ui::Frame::new(&mut buffer), &mut app);
    let steps = crate::fuzzy::PIECE_STEPS.with(std::cell::Cell::get);
    assert!(steps <= 200 * 1000 * 64, "画一帧切截的内层走了 {steps} 步");
}
