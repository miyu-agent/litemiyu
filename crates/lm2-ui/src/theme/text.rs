//! 回答里 Markdown 和代码着色的字色（从 `theme/mod.rs` 拆出来，门禁每个文件不超过 500 行；做法没改）。

use ratatui::style::{Modifier, Style};

use super::fg;

/// 回答里 Markdown 的标题：只加粗，和正文同色。一级标题另加下划线（`markdown/mod.rs`）。
pub const fn md_title() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

/// Markdown 的粗体：加粗。
pub fn md_bold() -> Style {
    fg(|p| p.md_bold).add_modifier(Modifier::BOLD)
}

/// Markdown 的斜体：斜体。
pub fn md_italic() -> Style {
    fg(|p| p.md_italic).add_modifier(Modifier::ITALIC)
}

/// 行内代码。
pub fn md_code() -> Style {
    fg(|p| p.md_code)
}

/// 链接的标题：加粗，平时就带下划线（UL-1，2026-12-04 项目主人定：有的配色里链接和加粗同色，下划线是最通用的「能点」）。
pub fn md_link() -> Style {
    fg(|p| p.md_link).add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
}

/// 链接的地址（裸地址、标题后面 ` <地址>` 里的地址）：同链接的标题，平时就带下划线（UL-1：凡是点了会打开的都带）。
pub fn md_url() -> Style {
    fg(|p| p.md_url).add_modifier(Modifier::UNDERLINED)
}

/// 图片。
pub fn md_image() -> Style {
    fg(|p| p.md_image)
}

/// 引用的字：斜体。
pub fn md_quote() -> Style {
    fg(|p| p.md_quote).add_modifier(Modifier::ITALIC)
}

/// 回答里 `<mark>` 高亮的字。
pub fn md_mark() -> Style {
    fg(|p| p.md_mark)
}

/// 表头：加粗。
pub fn md_table_head() -> Style {
    fg(|p| p.md_table_head).add_modifier(Modifier::BOLD)
}

/// 列表的记号（`•`、数字、`☐`）：强调色，和字分开层次。
pub fn md_list() -> Style {
    accent()
}

/// 行内公式。
pub fn md_math() -> Style {
    fg(|p| p.md_math)
}

/// 好消息：压好了的 `●`。
pub fn good() -> Style {
    fg(|p| p.good)
}

/// 强调色：面板的横线和标题、运行状态行的词。
pub fn accent() -> Style {
    fg(|p| p.accent)
}

/// 代码的关键字。
pub fn code_keyword() -> Style {
    fg(|p| p.code_keyword)
}

/// 代码的函数名。
pub fn code_function() -> Style {
    fg(|p| p.code_function)
}

/// 代码的字符串。
pub fn code_string() -> Style {
    fg(|p| p.code_string)
}

/// 代码的数字。
pub fn code_number() -> Style {
    fg(|p| p.code_number)
}

/// 代码的注释。
pub fn code_comment() -> Style {
    fg(|p| p.code_comment)
}

/// 代码里的类型：内建类型、大写开头的名字。
pub fn code_type() -> Style {
    fg(|p| p.code_type)
}

/// 代码里的常量：`true`、`None`、全大写的名字。
pub fn code_constant() -> Style {
    fg(|p| p.code_constant)
}

/// 代码里的键、属性名。
pub fn code_property() -> Style {
    fg(|p| p.code_property)
}

/// 代码里的运算符。
pub fn code_operator() -> Style {
    fg(|p| p.code_operator)
}

/// 代码里的宏、属性、装饰器、shell 变量。
pub fn code_macro() -> Style {
    fg(|p| p.code_macro)
}

/// shell 命令的参数。
pub fn code_parameter() -> Style {
    fg(|p| p.code_parameter)
}
