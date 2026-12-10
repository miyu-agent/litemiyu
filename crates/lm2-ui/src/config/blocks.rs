//! 输入框里文件块上写的字（`text/<语言>.json` 的 `file_block`，Miyu 终端 `attach.file`、`attach.folder`）：`Ctrl+V` 收成文件块时
//! 才读（贴图片粘不了时的几句提示也在这一格，LM-28），别的字表不带它（设计第七节「守红线要做的」第 1 条）。原来和 `@` 文件列表的字放在一格（`mention`），LM-2 砍了 `@` 以后
//! 单留这两句。

use super::{Config, localize, texts};

texts! {
    /// 文件块上写的。
    #[derive(Debug, Clone)]
    pub struct FileBlockTexts {
        /// 文件收成的块上写的：`{name}` 文件名（Miyu 终端 `attach.file`）。
        pub file: String,
        /// 目录收成的块上写的：`{name}` 目录名（Miyu 终端 `attach.folder`）。
        pub folder: String,
        /// 剪贴板里的图片超过上限（5 MB，或者最长边 2000 像素）、没有收时的提示（2026-12-08 项目主人定的那一句，PX-1）。
        pub over_limit: String,
        /// 贴进来的图片暂存不下来时的提示：`{reason}` 系统的原话。
        pub unstaged: String,
        /// 复制的图片文件超了上限、改成文件块时的提示：`{name}` 文件名。
        pub file_over_limit: String,
        /// 附了图片、这时的模型看不了图时的提示。
        pub unseen: String,
    }
}

texts! {
    @shared
    /// 只读 `file_block` 那一格的外壳：同一份 JSON，别的格不管。
    pub struct Only {
        /// 文件块上的字。
        pub file_block: FileBlockTexts,
    }
}

impl Config {
    /// 文件块上的字：每次调都照语言读一遍（只在 `Ctrl+V` 收文件块时调）。
    ///
    /// # Errors
    ///
    /// 编进程序的那一份读不懂（安装坏了才会有，测试守着）。
    pub fn file_block_texts(&self) -> Result<FileBlockTexts, String> {
        localize::text(&self.language)?
            .parse::<Only>()
            .map(|only| only.file_block)
    }
}
