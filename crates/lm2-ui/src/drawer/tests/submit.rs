//! 能多选的最后一行「确定」（2026-11-25 项目主人）。

use super::*;

/// 能多选的一道：甲、乙、丙。
fn multiple() -> Asked {
    crate::json::from_value(crate::json::json!({
        "call_id": "c1",
        "questions": [{"question": "要哪几样？", "multiple": true,
                       "options": [{"label": "甲"}, {"label": "乙"}, {"label": "丙"}]}]
    }))
    .unwrap()
}

#[test]
fn multiple_ends_with_a_submit_row_that_hands_the_answer_in() {
    // 2026-11-25 项目主人：在「其他」上回车写完、空格勾别的，再回车又进了编辑，只能挪到别的项上才交得了。
    let mut d = Drawer::question(multiple());
    assert_eq!(
        d.items(0),
        vec![
            Item::Choice(0),
            Item::Choice(1),
            Item::Choice(2),
            Item::Other,
            Item::Submit
        ]
    );
    for _ in 0..3 {
        d.key(key(KeyCode::Down));
    }
    d.key(key(KeyCode::Enter));
    typed(&mut d, "丁");
    assert_eq!(d.key(key(KeyCode::Enter)), Step::Stay);
    assert_eq!(d.editing, None);
    // 「其他」上回车照旧进编辑（不改原来的按键）；Esc 退出来，字留着。
    d.key(key(KeyCode::Enter));
    assert_eq!(d.editing, Some(Edit::Other));
    d.key(key(KeyCode::Esc));
    d.key(key(KeyCode::Char('1')));
    assert_eq!(
        d.key(key(KeyCode::Char('5'))),
        Step::Stay,
        "「确定」不写序号，数字选不到"
    );
    for _ in 0..4 {
        d.key(key(KeyCode::Down));
    }
    assert_eq!(d.current(), Some(Item::Submit));
    let got = answers(d.key(key(KeyCode::Enter)));
    assert_eq!(got[0].picked, vec!["甲".to_string()]);
    assert_eq!(got[0].text.as_deref(), Some("丁"));
}

#[test]
fn single_choice_has_no_submit_row() {
    let d = Drawer::question(asked());
    assert!(!d.items(0).contains(&Item::Submit));
}
