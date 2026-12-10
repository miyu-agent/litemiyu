//! 重新添加配置里已经有表的同名模型（MM-2，2026-12-05）：文档教的「以前按 `n` 加的、供应商报得出列表时不显示的，在设置页重新添加
//! 一次」只该补上 `added = true`，表单没动的格子一格不碰（原来把能收的输入改写成只收文字，图片那一项丢了）。供应商报不出列表时
//! 旧表本来就列着，同名的照旧不收（`taken`）。另补 MM-1 没测的一点：给带 `added` 的模型改资料，标记不丢。

use crate::term::event::KeyCode;

use super::super::apply::apply;
use super::super::forms::{self, Field, Val};
use super::{Popup, Scratch, config, open, popup, press, typed, written};
use crate::compat::config::Value;
use crate::compat::settings::Edit;

/// 一张没标记的旧表：能收文字和图片、窗口、最大输出、思考程度、温度都写了，还有一项设置页不认识的。
fn old_table(name: &str) -> String {
    format!(
        "[providers.fake]\nbase_url = \"http://127.0.0.1:9/v1\"\nkey = {{ secret = \"fake\" }}\n\n\
         [providers.fake.models.\"{name}\"]\ninputs = [\"text\", \"image\"]\nwindow = 32000\nmax_output = 8000\n\
         effort = \"high\"\ntemperature = 0.5\nunknown_leaf = \"留着😀\"\n\n[models]\nchat = \"fake/only-listed\"\n"
    )
}

/// 存下的供应商列表：报得出列表，列表里没有那张旧表的模型。
fn reported(paths: &lm2_core::setup::Paths) {
    let lists = paths.model_cache().join("providers");
    std::fs::create_dir_all(&lists).unwrap();
    std::fs::write(
        lists.join("fake.json"),
        r#"{"fetched":"2026-12-05T00:00:00.000Z","models":[{"id":"only-listed"}]}"#,
    )
    .unwrap();
}

/// 一张表的几格：键的最后一段到值。
type Table = Vec<(String, Value)>;

/// 这张表在配置里的几格。
fn table(paths: &lm2_core::setup::Paths, name: &str) -> Table {
    let quoted = format!("providers.fake.models.\"{name}\".");
    let bare = format!("providers.fake.models.{name}.");
    written(paths)
        .into_iter()
        .filter_map(|(key, value)| {
            let leaf = key
                .strip_prefix(&quoted)
                .or_else(|| key.strip_prefix(&bare))?;
            Some((leaf.to_string(), value))
        })
        .collect()
}

fn readd(tag: &str, name: &str) -> (Table, Table, String) {
    // 各条测试各用自己的临时目录（同名的会被另一条删掉）。
    let scratch = Scratch::new(tag);
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), old_table(name)).unwrap();
    reported(&paths);
    let before = table(&paths, name);
    let mut settings = open(paths.clone());
    press(&mut settings, KeyCode::Char('n'));
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, name);
    press(&mut settings, KeyCode::Enter);
    press(&mut settings, KeyCode::Char('s'));
    assert!(popup(&settings).is_none(), "存成了关窗");
    (before, table(&paths, name), config(&paths))
}

fn check(tag: &str, name: &str) {
    let (before, after, text) = readd(tag, name);
    let mut want = before.clone();
    want.push(("added".to_string(), Value::Bool(true)));
    want.sort_by(|a, b| a.0.cmp(&b.0));
    let mut got = after;
    got.sort_by(|a, b| a.0.cmp(&b.0));
    eprintln!("重加以前：{before:?}\n重加以后：{got:?}");
    assert_eq!(got, want, "原来的几格一格不变，只多了 added");
    assert!(
        text.contains("unknown_leaf = \"留着😀\""),
        "不认识的那一项留着：{text}"
    );
}

#[test]
fn readding_an_old_unmarked_model_only_marks_it() {
    check("readd-ascii", "old-one");
}

#[test]
fn readding_an_old_model_with_a_chinese_and_emoji_name_only_marks_it() {
    check("readd-cjk", "旧的模型😀");
}

/// 报不出列表的那一家：旧表本来就列着，同名的照旧不收，配置不变。
#[test]
fn readding_a_listed_model_is_refused_and_changes_nothing() {
    let scratch = Scratch::new("readd-listed");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), old_table("old-one")).unwrap();
    let before = config(&paths);
    let mut settings = open(paths.clone());
    press(&mut settings, KeyCode::Char('n'));
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "old-one");
    press(&mut settings, KeyCode::Enter);
    press(&mut settings, KeyCode::Char('s'));
    assert!(
        matches!(popup(&settings), Some(Popup::Form(_))),
        "不收，窗还开着"
    );
    assert_eq!(config(&paths), before);
}

/// 给带 `added` 的模型改窗口：只改窗口那一格，`added` 不动（MM-1 没测的）。
#[test]
fn editing_a_marked_model_keeps_the_mark() {
    let scratch = Scratch::new("edit-marked");
    let paths = scratch.paths();
    let text = old_table("中转😀").replace("unknown_leaf", "added = true\nunknown_leaf");
    std::fs::write(paths.config_file(), text).unwrap();
    reported(&paths);
    let settings = open(paths.clone());
    let models = settings.models.as_ref().unwrap();
    let all = written(&paths);
    let mut form = forms::model(&models.data, &all, "fake", Some("中转😀"));
    let row = form
        .rows
        .iter_mut()
        .find(|r| r.field == Field::Window)
        .unwrap();
    row.val = Val::Text {
        text: "64000".into(),
        secret: false,
    };
    let applied = apply(&form, &models.data, &all).expect("收");
    assert_eq!(applied.edits.len(), 1, "只改了窗口：{:?}", applied.edits);
    assert!(
        matches!(&applied.edits[0], Edit::Set(key, Value::Int(64000)) if key.ends_with(".window")),
        "{:?}",
        applied.edits
    );
}
