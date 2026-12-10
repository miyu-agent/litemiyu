//! 按一下 `Ctrl+V` 要读的都在这里一次读完（2026-11-28 帮手七十八，审计清单甲 4）：剪贴板说它有哪几种只问一遍，照它读复制的
//! 文件（`files.rs`）或者图片（`image.rs`），没有图的再读字（`read.rs`）。原来文件、图片各问一遍种类，三样在界面线程上依次跑，
//! 剪贴板的主人不回话时界面冻住 3～9 秒；现在由调的一方放在一条用完就退的小线程上跑（`app/clip_wait.rs`）。

use super::files::{System, files_of, offered};
use super::image::{image_of, image_to};
use super::read::{Unreadable, read};

/// 一次读到的。
#[derive(Debug)]
pub struct Grabbed {
    /// 复制的文件：`text/uri-list` 那几行。
    pub files: Option<String>,
    /// 认得的图片（有图的不再读字）。
    pub image: Option<Pasted>,
    /// 字；读了图的是空的。
    pub text: Result<String, Unreadable>,
    /// 剪贴板说它有图（`image/` 开头的一种），读没读成、认不认得都算（SP-1：shell 集成里这时读不成也不退回 shell 自己的粘贴，
    /// 不然图片的字节会被插进命令行）。macOS 上不问种类，是假。
    pub pictured: bool,
}

impl Grabbed {
    /// 读的线程起不来、半路没了：当读不到。
    #[optimize(size)]
    pub fn failed() -> Grabbed {
        Grabbed {
            files: None,
            image: None,
            text: Err(Unreadable::Failed),
            pictured: false,
        }
    }
}

/// 剪贴板里的图：原始字节，或者直接写进了的那个文件（CF-2：Linux、BSD 上给了 `spool` 的，图不经这个进程的内存）。
#[derive(Debug)]
pub enum Pasted {
    /// 读进内存的（macOS 的 `osascript` 交十六进制、应急模式不写盘）。
    Bytes(Vec<u8>),
    /// 写进的文件（暂存的目录旁边，[`super::Staging::spool`]）。
    File(Spooled),
}

/// 剪贴板里的图直接写进的那个文件：放下时删掉（收下的已经改名走了，删不到也无妨）。贴不成的（超了上限、不是图、读到时输入的地方
/// 已经换了、主循环不收了）不用各处记着删。
#[derive(Debug)]
pub struct Spooled(std::path::PathBuf);

impl Spooled {
    /// 文件在哪。
    #[optimize(size)]
    pub fn path(&self) -> &std::path::Path {
        &self.0
    }

    /// 接管 `path` 这个文件：放下时删掉。
    #[optimize(size)]
    pub(crate) fn new(path: std::path::PathBuf) -> Self {
        Self(path)
    }
}

impl Drop for Spooled {
    #[optimize(size)]
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.0));
    }
}

/// 读剪贴板：`spool` 是图直接写进去的文件（给了的、不是 macOS 的才用）；`text_only` 的（抽屉的选项、历史搜索、配置界面这些只收字的地方）只读字。会等外部的命令（每个最多一会儿，
/// `read.rs`），不要在界面线程上调。
#[optimize(size)]
pub fn grab(text_only: bool, spool: Option<std::path::PathBuf>) -> Grabbed {
    let mut pictured = false;
    let (files, image) = if text_only {
        (None, None)
    } else if cfg!(target_os = "macos") {
        // macOS 不读复制的文件（Finder 另有一套，Miyu 也没做），图照 `osascript` 取。
        (None, super::image::mac_image(&System).map(Pasted::Bytes))
    } else {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        match offered(wayland, &System) {
            Some((cmd, types, how)) => {
                pictured = types.lines().any(|t| t.trim().starts_with("image/"));
                let files = files_of(cmd, &types, how, &System);
                // 复制的是文件的不当图（`image.rs` 的 `pick`）。
                let image = match spool {
                    Some(to) => image_to(cmd, &types, how, &System, &to)
                        .then(|| Pasted::File(Spooled::new(to))),
                    None => image_of(cmd, &types, how, &System).map(Pasted::Bytes),
                };
                (files, image)
            }
            None => (None, None),
        }
    };
    let text = match image {
        Some(_) => Ok(String::new()),
        None => read(),
    };
    Grabbed {
        files,
        image,
        text,
        pictured,
    }
}
