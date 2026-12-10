//! 改一项、加一项（有表、没表、点号连着的、行内表）、删一项（表空了连表头删、有注释的留），只动那一项（前后字节比），换行照
//! 原文件，放不进去的报出来。断言照搬 litemiyu `02f0b081` 的 `lm-kernel/src/config/edit/tests.rs`（值在这里先写成 TOML 的样子；
//! 新文件的 `#:schema` 那一行 LiteMiyu 不写，那一条照它的原文造一份开头）；最后几条是这里另加的（密钥文件平铺、行内表的引用）。

use super::{Blocked, Change, apply};

/// `"zh"` 写成 TOML 的样子。
const ZH: &str = "\"zh\"";

fn path(key: &str) -> Vec<String> {
    key.split('.').map(str::to_owned).collect()
}

fn set(text: &str, key: &str, value: &str) -> String {
    apply(text, Change::Set(&path(key), value)).expect("放得进去")
}

fn unset(text: &str, key: &str) -> String {
    apply(text, Change::Unset(&path(key))).expect("删得掉")
}

#[test]
fn a_value_is_changed_in_place_and_nothing_else_moves() {
    let text = "# 我的设置\n\n[ui]\nlanguage   =  \"en\"   # 自己改的\nlangauge = 1\n\n[log]\nlevel = \"info\"\n";
    assert_eq!(
        set(text, "ui.language", ZH),
        "# 我的设置\n\n[ui]\nlanguage   =  \"zh\"   # 自己改的\nlangauge = 1\n\n[log]\nlevel = \"info\"\n",
        "注释、空格、不认识的键都照原样"
    );
    assert_eq!(
        set(
            "[permission]\nstart_read_only = false\n",
            "permission.start_read_only",
            "true"
        ),
        "[permission]\nstart_read_only = true\n"
    );
}

#[test]
fn a_new_key_goes_after_the_last_key_of_its_table() {
    let text = "[ui]\n# 先放着\ntheme = \"dark\"\n# 表尾的注释\n\n[log]\nlevel = \"info\"\n";
    assert_eq!(
        set(text, "ui.language", ZH),
        "[ui]\n# 先放着\ntheme = \"dark\"\nlanguage = \"zh\"\n# 表尾的注释\n\n[log]\nlevel = \"info\"\n"
    );
    let empty = "[ui] # 空的\n\n[log]\nlevel = \"info\"\n";
    assert_eq!(
        set(empty, "ui.language", ZH),
        "[ui] # 空的\nlanguage = \"zh\"\n\n[log]\nlevel = \"info\"\n",
        "表里还没有键的，接在表头后面"
    );
}

#[test]
fn a_missing_table_is_opened_at_the_end_after_a_blank_line() {
    assert_eq!(
        set("[log]\nlevel = \"info\"\n", "ui.language", ZH),
        "[log]\nlevel = \"info\"\n\n[ui]\nlanguage = \"zh\"\n"
    );
    assert_eq!(
        set("[log]\nlevel = \"info\"", "ui.language", ZH),
        "[log]\nlevel = \"info\"\n\n[ui]\nlanguage = \"zh\"\n",
        "最后一行没有换行的先补上"
    );
    assert_eq!(
        set("[log]\nlevel = \"info\"\n\n", "ui.language", ZH),
        "[log]\nlevel = \"info\"\n\n[ui]\nlanguage = \"zh\"\n",
        "已经空着一行的不再空"
    );
    assert_eq!(set("", "ui.language", ZH), "[ui]\nlanguage = \"zh\"\n");
    assert_eq!(
        set("[ui.theme]\nname = 1\n", "ui.language", ZH),
        "[ui.theme]\nname = 1\n\n[ui]\nlanguage = \"zh\"\n",
        "只因为子表才有的表没有表头：开一张"
    );
}

#[test]
fn dotted_keys_and_inline_tables_are_written_the_way_they_already_are() {
    assert_eq!(
        set("ui.langauge = \"x\"\n", "ui.language", ZH),
        "ui.langauge = \"x\"\nui.language = \"zh\"\n"
    );
    assert_eq!(
        set("ui.language = \"en\" # 点号\n", "ui.language", ZH),
        "ui.language = \"zh\" # 点号\n"
    );
    assert_eq!(
        set("ui = { theme = \"dark\" }\n", "ui.language", ZH),
        "ui = { theme = \"dark\", language = \"zh\" }\n"
    );
    assert_eq!(
        set("ui = {}\n", "ui.language", ZH),
        "ui = { language = \"zh\" }\n"
    );
    assert_eq!(
        unset(
            "ui = { language = \"en\", theme = \"dark\" }\n",
            "ui.language"
        ),
        "ui = { theme = \"dark\" }\n"
    );
    assert_eq!(
        unset(
            "ui = { theme = \"dark\", language = \"en\" }\n",
            "ui.language"
        ),
        "ui = { theme = \"dark\" }\n"
    );
    assert_eq!(
        unset("ui.language = \"en\"\nx = 1\n", "ui.language"),
        "x = 1\n"
    );
}

#[test]
fn a_removed_key_takes_its_line_and_an_emptied_table_its_header() {
    let text = "[ui]\nlanguage = \"en\" # 行尾\ntheme = 1\n";
    assert_eq!(unset(text, "ui.language"), "[ui]\ntheme = 1\n");
    let middle = "[log]\nlevel = \"info\"\n\n[ui]\nlanguage = \"en\"\n\n[permission]\nstart_read_only = true\n";
    assert_eq!(
        unset(middle, "ui.language"),
        "[log]\nlevel = \"info\"\n\n[permission]\nstart_read_only = true\n",
        "表空了连表头删，前后几张表不动"
    );
    let commented = "[ui]\n# 以后再定\nlanguage = \"en\"\n";
    assert_eq!(
        unset(commented, "ui.language"),
        "[ui]\n# 以后再定\n",
        "里面有注释的，表头留着"
    );
    let unknown = "[ui]\nlanguage = \"en\"\nweird = 1\n";
    assert_eq!(unset(unknown, "ui.language"), "[ui]\nweird = 1\n");
    assert_eq!(
        unset("[ui]\ntheme = 1\n", "ui.language"),
        "[ui]\ntheme = 1\n",
        "没写的删了还是原样"
    );
}

#[test]
fn a_new_file_starts_with_the_schema_line_and_set_then_unset_goes_back() {
    let fresh = "#:schema ../state/config/config.schema.json\n";
    let written = set(fresh, "ui.language", ZH);
    assert_eq!(
        written,
        "#:schema ../state/config/config.schema.json\n\n[ui]\nlanguage = \"zh\"\n"
    );
    assert_eq!(unset(&written, "ui.language"), fresh, "改了再删回到原样");
}

#[test]
fn line_endings_follow_the_file() {
    let text = "[ui]\r\nlanguage = \"en\"\r\n";
    assert_eq!(
        set(text, "log.level", "\"debug\""),
        "[ui]\r\nlanguage = \"en\"\r\n\r\n[log]\r\nlevel = \"debug\"\r\n"
    );
    assert_eq!(
        set(text, "ui.theme", ZH),
        "[ui]\r\nlanguage = \"en\"\r\ntheme = \"zh\"\r\n"
    );
    assert_eq!(unset(text, "ui.language"), "");
}

#[test]
fn values_are_written_as_toml_strings() {
    let odd = crate::toml::quoted("a\"b\\c");
    assert_eq!(
        set("[ui]\nlanguage = \"en\"\n", "ui.language", &odd),
        "[ui]\nlanguage = \"a\\\"b\\\\c\"\n"
    );
}

#[test]
fn what_cannot_be_placed_is_blocked() {
    for text in [
        "ui = \"zh\"\n",
        "[[ui]]\nlanguage = \"en\"\n",
        "[ui.language]\nx = 1\n",
        "ui = [1]\n",
    ] {
        assert_eq!(
            apply(text, Change::Set(&path("ui.language"), ZH)),
            Err(Blocked),
            "{text:?}"
        );
    }
    assert_eq!(
        apply("[ui\n", Change::Set(&path("ui.language"), ZH)),
        Err(Blocked),
        "读不懂的字不改"
    );
}

/// 这里另加的：密钥文件平铺（只有一段的键接在最后一个键后面，还没有键的放在第一个表头前面）；引用写成行内表，换掉的是整个
/// 行内表；带引号的一段照原样认。
#[test]
fn flat_keys_inline_references_and_quoted_segments() {
    assert_eq!(set("", "deepseek", "\"sk-1\""), "deepseek = \"sk-1\"\n");
    assert_eq!(
        set("# 我的密钥\na = \"x\" # 行尾\n", "b", "\"y\""),
        "# 我的密钥\na = \"x\" # 行尾\nb = \"y\"\n"
    );
    assert_eq!(set("[t]\nx = 1\n", "a", "2"), "a = 2\n[t]\nx = 1\n");
    assert_eq!(unset("a = \"x\"\nb = \"y\"\n", "a"), "b = \"y\"\n");
    let text = "[providers.dev]\nkey = { env = \"DEV_KEY\" } # 原来的\nbase_url = \"http://x\"\n";
    assert_eq!(
        set(text, "providers.dev.key", "{ secret = \"dev\" }"),
        "[providers.dev]\nkey = { secret = \"dev\" } # 原来的\nbase_url = \"http://x\"\n"
    );
    let model = vec![
        "providers".to_owned(),
        "dev".to_owned(),
        "models".to_owned(),
        "deepseek-v4.1".to_owned(),
        "window".to_owned(),
    ];
    let quoted = "[providers.dev.models.\"deepseek-v4.1\"]\nwindow = 1\n";
    assert_eq!(
        apply(quoted, Change::Set(&model, "2")),
        Ok("[providers.dev.models.\"deepseek-v4.1\"]\nwindow = 2\n".to_owned())
    );
    assert_eq!(
        apply("", Change::Set(&model, "3")),
        Ok("[providers.dev.models.\"deepseek-v4.1\"]\nwindow = 3\n".to_owned())
    );
}
