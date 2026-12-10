//! 模板里中文紧挨着换进去的英文时补一个空格（2026-11-30 帮手一百零五，已知没修的第十条：外部 agent 那一步写成「准备Run touch
//! made」）。模板自己带着空格的（英文「Preparing {name}」）、换进去的是中文的，照原样。

use unicode_width::UnicodeWidthChar;

/// `template` 里的 `{name}` 换成 `name`：它前面紧挨着的是全角的字、`name` 以英文字母或数字开头的，中间补一个空格；后面同理。
pub fn spaced(template: &str, name: &str) -> String {
    let Some((before, after)) = template.split_once("{name}") else {
        return template.to_string();
    };
    let wide = |c: char| c.width() == Some(2);
    let latin = |c: char| c.is_ascii_alphanumeric();
    let lead = match before.chars().next_back().is_some_and(wide)
        && name.chars().next().is_some_and(latin)
    {
        true => " ",
        false => "",
    };
    let tail = match after.chars().next().is_some_and(wide)
        && name.chars().next_back().is_some_and(latin)
    {
        true => " ",
        false => "",
    };
    format!("{before}{lead}{name}{tail}{after}")
}

#[cfg(test)]
mod tests {
    use super::spaced;

    #[test]
    fn a_latin_name_next_to_chinese_gets_a_space() {
        assert_eq!(
            spaced("准备{name}", "Run touch made"),
            "准备 Run touch made"
        );
        assert_eq!(spaced("准备{name}", "编辑"), "准备编辑", "中文的照原样");
        assert_eq!(spaced("准备{name}", "「名字」🐚"), "准备「名字」🐚");
        assert_eq!(
            spaced("Preparing {name}", "Run"),
            "Preparing Run",
            "英文的照原样"
        );
        assert_eq!(spaced("{name}中", "x1"), "x1 中");
        assert_eq!(spaced("准备", "x"), "准备");
    }
}
