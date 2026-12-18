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

/// 删一整张表（删一家供应商、一个模型，2026-12-03 帮手十四）：下面的每一格都删，认不认识都删；有表头的、点号连着写的、整个写成
/// 行内表的都算；删完空着的表头（本来就空的也算）一起删，有注释的留着；别的表一个字节不动。
#[test]
fn dropping_a_table_takes_every_line_under_it() {
    let drop = |text: &str, key: &str| apply(text, Change::Drop(&path(key)));
    let text = "# 我的配置\n[providers.gone]\nbase_url = \"http://x\"\nweird = 1\n\n\
                [providers.gone.models.\"m2\"]\nname = \"模型二🙂\"\nwindow = \"很大\"\n\n\
                [providers.gone.models.\"空的\"]\n\n\
                [providers.kept]\nbase_url = \"http://y\"\ngone.extra = 2\n\n\
                [models]\nchat = \"gone/m2\"\n";
    assert_eq!(
        drop(text, "providers.gone"),
        Ok(
            "# 我的配置\n[providers.kept]\nbase_url = \"http://y\"\ngone.extra = 2\n\n\
            [models]\nchat = \"gone/m2\"\n"
                .to_owned()
        ),
        "别家里同名的一段、指着它的默认模型不动"
    );
    let model = vec![
        "providers".to_owned(),
        "gone".to_owned(),
        "models".to_owned(),
        "m2".to_owned(),
    ];
    assert_eq!(
        apply(text, Change::Drop(&model)),
        Ok(text.replace(
            "[providers.gone.models.\"m2\"]\nname = \"模型二🙂\"\nwindow = \"很大\"\n\n",
            ""
        )),
        "删一个模型只删它那一张"
    );
    assert_eq!(
        drop(
            "[providers]\ngone.base_url = \"x\"\nkept = { base_url = \"y\" }\n",
            "providers.gone"
        ),
        Ok("[providers]\nkept = { base_url = \"y\" }\n".to_owned()),
        "点号连着写的"
    );
    assert_eq!(
        drop(
            "[providers]\ngone = { base_url = \"x\" }\n[ui]\nlanguage = \"zh\"\n",
            "providers.gone"
        ),
        Ok("[ui]\nlanguage = \"zh\"\n".to_owned()),
        "整个写成行内表的；删空的表头一起删"
    );
    assert_eq!(
        drop(
            "[providers.gone]\n# 以后再用\nbase_url = \"x\"\n",
            "providers.gone"
        ),
        Ok("[providers.gone]\n# 以后再用\n".to_owned()),
        "有注释的表头留着（同删一项）"
    );
    assert_eq!(
        drop("[ui]\nx = 1\n", "providers.gone"),
        Ok("[ui]\nx = 1\n".to_owned())
    );
    assert_eq!(
        drop("[[providers.gone]]\nx = 1\n", "providers.gone"),
        Err(Blocked)
    );
    assert_eq!(
        apply("[ui]\nx = 1\n", Change::Drop(&[])),
        Err(Blocked),
        "不删整份"
    );
}

/// 搬一整张表（改一家供应商的编号，2026-12-03 帮手十五）：认不认识的都搬，值照原来的字（跨行的数组也是）；旧的照删一整张表删，
/// 有注释的表头留着；新的下面已经有值的、套在一起的、表的数组、写在更上面一层行内表里的放不进去。
#[test]
fn moving_a_table_takes_every_line_under_it_to_the_new_one() {
    let mv = |text: &str, from: &str, to: &str| apply(text, Change::Move(&path(from), &path(to)));
    let text = "# 我的配置\n[providers.old]\nbase_url = \"http://x\"   # 行尾注释\nweird = 1\nlist = [\n  \"a\",\n  \"b🙂\",\n]\n\n\
                [providers.old.models.\"m2\"]\n# 手写的备注\nname = \"模型二🙂\"\nwindow = \"很大\"\n\n\
                [providers.kept]\nbase_url = \"http://y\"\n\n\
                [models]\nchat = \"old/m2\"\n";
    assert_eq!(
        mv(text, "providers.old", "providers.new"),
        Ok("# 我的配置\n[providers.old.models.\"m2\"]\n# 手写的备注\n\n\
            [providers.kept]\nbase_url = \"http://y\"\n\n\
            [models]\nchat = \"old/m2\"\n\n\
            [providers.new]\nbase_url = \"http://x\"\nweird = 1\nlist = [\n  \"a\",\n  \"b🙂\",\n]\n\n\
            [providers.new.models.m2]\nname = \"模型二🙂\"\nwindow = \"很大\"\n"
            .to_owned()),
        "别家、指着它的默认模型不动"
    );
    assert_eq!(
        mv(
            "[providers]\nold.base_url = \"x\"\nkept = { base_url = \"y\" }\n",
            "providers.old",
            "providers.new"
        ),
        Ok(
            "[providers]\nkept = { base_url = \"y\" }\n\n[providers.new]\nbase_url = \"x\"\n"
                .to_owned()
        ),
        "点号连着写的"
    );
    assert_eq!(
        mv(
            "[providers]\nold = { base_url = \"x\" }\n[ui]\nlanguage = \"zh\"\n",
            "providers.old",
            "providers.new"
        ),
        Ok("[providers]\nnew = { base_url = \"x\" }\n[ui]\nlanguage = \"zh\"\n".to_owned()),
        "整个写成行内表的"
    );
    assert_eq!(
        mv(
            "[providers.old]\nx = 1\n\n[providers.new]\n",
            "providers.old",
            "providers.new"
        ),
        Ok("[providers.new]\nx = 1\n".to_owned()),
        "新的只有空表头的接进去"
    );
    assert_eq!(
        mv("[ui]\nx = 1\n", "providers.old", "providers.new"),
        Ok("[ui]\nx = 1\n".to_owned())
    );
    for (text, from, to) in [
        (
            "[providers.old]\nx = 1\n[providers.new]\ny = 2\n",
            "providers.old",
            "providers.new",
        ),
        (
            "[[providers.old.list]]\nx = 1\n",
            "providers.old",
            "providers.new",
        ),
        (
            "[providers.old]\nx = 1\n[[providers.new.list]]\ny = 2\n",
            "providers.old",
            "providers.new",
        ),
        (
            "[providers.old]\nx = 1\n",
            "providers.old",
            "providers.old.sub",
        ),
        (
            "[providers.old.sub]\nx = 1\n",
            "providers.old.sub",
            "providers.old",
        ),
        (
            "providers = { old = { x = 1 } }\n",
            "providers.old",
            "providers.new",
        ),
    ] {
        assert_eq!(mv(text, from, to), Err(Blocked), "{text}");
    }
}
