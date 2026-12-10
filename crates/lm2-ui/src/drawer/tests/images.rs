//! 抽屉里写字的地方贴图（2026-11-28 项目主人：回答的时候要能贴图）：「其他」、补充里收图片块，块上从 `[图片 1]` 起照先后
//! 编号；交出去时字里留着块上的字，图片块的文件另交（[`Answer::images`]）；没写进回答的（「其他」写了却选了别的、`Esc` 清掉的
//! 补充）不交。

use std::path::PathBuf;

use super::*;

const LABEL: &str = "[图片 {n}]";

fn shot(name: &str) -> PathBuf {
    PathBuf::from(format!("/staged/{name}.png"))
}

#[test]
fn images_go_where_the_cursor_is_and_are_numbered_through_the_drawer() {
    let mut d = Drawer::question(two());
    assert!(!d.attach_image(shot("x"), LABEL), "没在编辑不收");
    assert!(!d.has_images());
    // 第一道写「其他」：一张图；补充：一张图。
    d.key(key(KeyCode::Down));
    d.key(key(KeyCode::Down));
    d.key(key(KeyCode::Enter));
    typed(&mut d, "看 ");
    assert!(d.attach_image(shot("a"), LABEL));
    typed(&mut d, " 这里");
    d.renumber(LABEL);
    assert_eq!(d.typed[0], "看 [图片 1] 这里");
    d.key(key(KeyCode::Enter));
    assert_eq!(d.tab, 1, "单选的「其他」写好就答了这一道，到下一道");
    d.key(key(KeyCode::Left));
    d.key(key(KeyCode::Char('n')));
    assert!(d.attach_image(shot("b"), LABEL));
    d.renumber(LABEL);
    assert_eq!(d.notes[0], "[图片 2]", "补充里的接着「其他」往下数");
    d.key(key(KeyCode::Enter));
    // 第二道（能多选）：勾一个，「其他」里两张。
    d.key(key(KeyCode::Right));
    d.key(key(KeyCode::Char(' ')));
    for _ in 0..3 {
        d.key(key(KeyCode::Down));
    }
    d.key(key(KeyCode::Enter));
    assert!(d.attach_image(shot("c"), LABEL));
    assert!(d.attach_image(shot("d"), LABEL));
    d.renumber(LABEL);
    assert_eq!(d.typed[1], "[图片 3][图片 4]");
    d.key(key(KeyCode::Enter));
    d.key(key(KeyCode::Right));
    assert!(d.on_review());
    let got = answers(d.key(key(KeyCode::Enter)));
    assert_eq!(got[0].text.as_deref(), Some("看 [图片 1] 这里"));
    assert_eq!(got[0].notes.as_deref(), Some("[图片 2]"));
    assert_eq!(
        got[0].images,
        [shot("a"), shot("b")],
        "写的字的在前，补充的在后"
    );
    assert_eq!(got[1].picked, ["甲"]);
    assert_eq!(got[1].text.as_deref(), Some("[图片 3][图片 4]"));
    assert_eq!(got[1].images, [shot("c"), shot("d")]);
}

#[test]
fn images_left_out_of_the_answer_are_not_handed_in() {
    // 「其他」里贴了图、按 `Esc` 留着，却选了第一项：这一道的回答里没有写的字，图也不交。
    let mut d = Drawer::question(asked());
    d.key(key(KeyCode::Char('3')));
    assert!(d.attach_image(shot("a"), LABEL));
    d.key(key(KeyCode::Esc));
    assert!(d.has_images(), "「其他」的字留着");
    // 补充里贴了又 `Esc`：清掉。
    d.key(key(KeyCode::Char('n')));
    assert!(d.attach_image(shot("b"), LABEL));
    d.key(key(KeyCode::Esc));
    assert_eq!(d.notes[0], "");
    let got = answers(d.key(key(KeyCode::Char('1'))));
    assert!(got[0].text.is_none() && got[0].images.is_empty(), "{got:?}");
}
