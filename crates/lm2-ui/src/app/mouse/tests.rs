//! 鼠标的几条。原来还有抽屉上的鼠标（帮手七十四，2026-11-28，审计第一批第 1 条），2026-12-14 随 `ask_user` 删了（CT-3b）。

use crate::app::App;
use crate::config::Config;
use crate::core::Core;
use crate::term::event::KeyModifiers;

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
