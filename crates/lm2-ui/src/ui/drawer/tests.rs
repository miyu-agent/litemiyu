//! 画抽屉（蓝图「确认和提问的抽屉」第 2、3 条）：谁在问、标签、选中的那一项、编辑的光标、补充、「确认」页、
//! 文字画的框、放不下时钉住问题和按键提示。

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{fit, view};
use crate::config::Config;
use crate::drawer::{Asked, Drawer, Texts};

fn text(line: &ratatui::text::Line) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

fn lines(d: &Drawer, width: u16) -> Vec<String> {
    view(d, &texts(), &look(), width, false)
        .lines
        .iter()
        .map(text)
        .collect()
}

fn look() -> super::PreviewLook {
    Config::builtin().unwrap().layout.drawer_preview
}

fn texts() -> Texts {
    Texts::clone(&Config::builtin().unwrap().text().drawer)
}

fn press(d: &mut Drawer, code: KeyCode) {
    d.key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// 两道题：第一道 `n` 个选项（带说明），第二道没有短名。
fn asked(n: usize) -> Asked {
    let options: Vec<_> = (0..n)
        .map(|i| crate::json::json!({"label": format!("选项{i}"), "description": "说明"}))
        .collect();
    crate::json::from_value(crate::json::json!({
        "call_id": "c",
        "questions": [
            {"header": "甲", "question": "第一道？", "options": options},
            {"question": "第二道？"}
        ]
    }))
    .unwrap()
}

#[test]
fn it_shows_the_tabs_the_pointer_and_the_keys() {
    let d = Drawer::question(asked(2));
    let v = view(&d, &texts(), &look(), 60, false);
    let got: Vec<String> = v.lines.iter().map(text).collect();
    assert_eq!(
        got[0], " 甲   第二道？  确认",
        "当前那个反色（两边空一格），没有短名的写问题，最后是「确认」"
    );
    assert_eq!(got[2], "第一道？");
    assert_eq!(
        got[4], "› 1. 选项0",
        "选中的行首 ›，接序号（2026-10-27 项目主人）"
    );
    assert_eq!(got[5], "     说明", "说明和标题对齐");
    assert_eq!(got[6], "  2. 选项1");
    assert_eq!(
        got[8], "  3. 输入其他答案",
        "最后一项是「输入其他答案」，没有「不回答」"
    );
    assert_eq!(
        got.last().unwrap(),
        "↑/↓ 选择 · Enter 提交 · n 补充 · Esc ×2 取消 · ←/→ 换题"
    );
    assert_eq!(v.focus, (4, 5));
    assert_eq!((v.items[4], v.items[2]), (Some(0), None));
    // 序号暗色，选中那一行也是（2026-11-02 项目主人）；标题加粗、选中的品红。
    assert_eq!(v.lines[4].spans[1].content, "1. ");
    assert_eq!(v.lines[4].spans[1].style, crate::theme::dim());
    assert_eq!(v.lines[6].spans[1].style, crate::theme::dim());
    let label = &v.lines[4].spans[2];
    assert!(
        label
            .style
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD)
    );
    assert_eq!(label.style.fg, crate::theme::picked().fg);
}

#[test]
fn other_edits_in_place_and_the_keys_say_only_save_and_leave() {
    let mut d = Drawer::question(asked(1));
    press(&mut d, KeyCode::Down);
    press(&mut d, KeyCode::Enter);
    let v = view(&d, &texts(), &look(), 60, false);
    let (row, col) = v.cursor.expect("编辑时有光标");
    // 2026-11-27 项目主人：写字的地方在「输入其他答案」那一行下面、和标题对齐（原来标题换成写的字，断言的是同一行）。
    assert_eq!(text(&v.lines[row - 1]), "› 2. 输入其他答案");
    assert_eq!(
        text(&v.lines[row]),
        "     输入其他答案",
        "还没打字：暗色写提示"
    );
    assert_eq!(col, 5, "光标落在 › 和序号后面");
    assert_eq!(text(v.lines.last().unwrap()), "Enter 保存 · Esc 退出编辑");
    press(&mut d, KeyCode::Char('好'));
    let v = view(&d, &texts(), &look(), 60, false);
    let (row, col) = v.cursor.unwrap();
    assert_eq!((text(&v.lines[row]).as_str(), col), ("     好", 7));
    // 退出编辑：照写的字，不加「自定义：」（2026-10-20 项目主人）。
    press(&mut d, KeyCode::Esc);
    assert!(
        lines(&d, 60).contains(&"› 2. 好".to_string()),
        "{:?}",
        lines(&d, 60)
    );
}

#[test]
fn notes_show_under_the_options() {
    let mut d = Drawer::question(asked(1));
    press(&mut d, KeyCode::Char('n'));
    for c in "快".chars() {
        press(&mut d, KeyCode::Char(c));
    }
    let v = view(&d, &texts(), &look(), 60, false);
    let (row, _) = v.cursor.unwrap();
    assert_eq!(text(&v.lines[row]), "  补充  快");
}

#[test]
fn the_review_page_lists_every_answer() {
    let mut d = Drawer::question(asked(1));
    press(&mut d, KeyCode::Enter);
    press(&mut d, KeyCode::Right);
    assert!(d.on_review());
    let got = lines(&d, 60);
    assert_eq!(got[0], "甲 ✓  第二道？   确认 ", "「确认」反色，答过的带 ✓");
    assert_eq!(got[2], "甲：选项0");
    assert_eq!(got[3], "第二道？：未回答");
    assert_eq!(got.last().unwrap(), "Enter 提交 · Esc ×2 取消 · ←/→ 换题");
}

#[test]
fn a_tall_drawer_scrolls_the_options_and_pins_the_question_and_keys() {
    let mut d = Drawer::question(asked(12));
    for _ in 0..12 {
        press(&mut d, KeyCode::Down);
    }
    let full = view(&d, &texts(), &look(), 60, false);
    let keys = text(full.lines.last().unwrap());
    let mut scroll = 0;
    let v = fit(full, 10, &mut scroll);
    let got: Vec<String> = v.lines.iter().map(text).collect();
    assert_eq!(got.len(), 10);
    assert_eq!(got[9], keys, "按键提示钉在最下面");
    assert_eq!(got[2], "第一道？", "问题钉在上面，不滚走");
    assert!(
        got.contains(&"› 13. 输入其他答案".to_string()),
        "选中的那一项露出来"
    );
    assert!(scroll > 0);
}

#[test]
fn a_very_short_drawer_keeps_the_picked_option_before_the_blank_line() {
    // 2026-09-29 30×7 实测：抽屉只剩问题的最后一行、空行、按键提示，选项一行都没有（「窗口小的时候」第 3 条）。
    let d = Drawer::question(asked(4));
    let full = view(&d, &texts(), &look(), 60, false);
    let keys = text(full.lines.last().unwrap());
    let picked = full
        .lines
        .iter()
        .map(text)
        .find(|l| l.starts_with("› "))
        .unwrap();
    let fitted = |height: usize| -> Vec<String> {
        let mut scroll = 0;
        fit(view(&d, &texts(), &look(), 60, false), height, &mut scroll)
            .lines
            .iter()
            .map(text)
            .collect()
    };
    let three = fitted(3);
    assert_eq!(three.len(), 3);
    assert_eq!(three[1], picked, "先去空行，留一行选项：{three:?}");
    assert_eq!(three[2], keys);
    assert_eq!(fitted(2), [picked.clone(), keys], "再去问题");
    assert_eq!(
        fitted(1),
        std::slice::from_ref(&picked),
        "最后连按键提示也去掉"
    );
    // 四行起照旧：问题、选项、空行、按键提示。
    let four = fitted(4);
    assert_eq!((four[1].as_str(), four[2].as_str()), (picked.as_str(), ""));
}

#[test]
fn the_first_esc_turns_the_keys_line_into_a_warning() {
    use std::time::{Duration, Instant};
    let mut d = Drawer::question(asked(1));
    d.escape(Instant::now(), Duration::from_secs(60));
    let v = view(&d, &texts(), &look(), 60, false);
    let last = v.lines.last().unwrap();
    assert_eq!(text(last), "再按一次 Esc 取消");
    assert_eq!(last.style.fg, crate::theme::warn().fg);
}

mod field;
mod field_rows;
mod preview;

#[test]
fn multiple_draws_a_dim_submit_row_under_other() {
    // 2026-11-25 项目主人：多选的最后加一行「确定」，字小一点（终端里是暗色），不写序号、不带勾选框。
    let mut d = Drawer::question(
        crate::json::from_value(crate::json::json!({
            "call_id": "c",
            "questions": [{"question": "要哪几样？", "multiple": true,
                           "options": [{"label": "甲"}, {"label": "乙"}]}]
        }))
        .unwrap(),
    );
    let got = lines(&d, 40);
    let other = got.iter().position(|l| l.contains("输入其他答案")).unwrap();
    assert_eq!(got[other + 1], "  确定");
    let v = view(&d, &texts(), &look(), 40, false);
    let span = v.lines[other + 1].spans.last().unwrap();
    assert_eq!(span.style, crate::theme::dim());
    for _ in 0..3 {
        press(&mut d, KeyCode::Down);
    }
    let got = lines(&d, 40);
    assert_eq!(got[other + 1], "› 确定", "选中时行首同别的项");
}
