//! 排版要用的几样资料：代码怎么着色、公式怎么转写、要写的几个字。

use crate::config::texts;

use super::{Languages, ScriptTable};

texts! {
    /// Markdown 里要写的几个字（`text/zh.json` 的 `markdown`）。
    #[derive(Debug, Clone)]
    pub struct Labels {
        /// 图片那一行的开头：`[图片: `。
        pub image: String,
        /// `<details>` 没写 `<summary>` 时的标题。
        pub details: String,
        /// `<details>` 标题前面的记号：收着的、展开着的（后面带一格空）。
        pub details_marks: [String; 2],
        /// 无序列表的记号：第一层、第二层、第三层起。
        pub bullets: [String; 3],
    }
}

/// 排版要用的几样。
pub struct Kit<'a> {
    /// 代码着色照哪种语言认什么（`code.json`）。
    pub languages: &'a Languages,
    /// `<sup>`、`<sub>` 的上下标字符（`scripts.json`）：排到这两种标签时才读。
    pub scripts: &'a ScriptTable,
    /// 要写的几个字。
    pub labels: &'a Labels,
    /// 制表位几列（`layout.json` 的 `output.tab`）：进排版以前展开（`tabs.rs`）。
    pub tab: usize,
    /// 用链接语法写的链接（`[标题](地址)`、`<a href>`）标题后面画不画 ` <地址>`（MD-1，2026-12-03 项目主人定）：程序收不到
    /// 点击的地方画（shell 集成印在终端里的回答），全屏界面不画，只画标题，悬停时底栏写地址（`ui/footer/address.rs`）。
    /// 标题看不见的（空的、只有空白、零宽的字）两种都画地址；图片、裸地址、`<地址>`、独占一行的「标题 (地址)」两种一个样。
    pub addresses: bool,
}
