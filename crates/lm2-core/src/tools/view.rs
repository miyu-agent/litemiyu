//! `view`（CT-2，2026-12-14）：看一个文件。clitools 里原生的工具只有 `shell`、`view`、`schedule_wakeup`，`view` 是「感知」那一件：
//! 图片交回图片本身（看不了图的模型照 `read` 现在的做法转述），文字文件原样交回、带行号、可以分页，二进制的、太大的图照 `read`
//! 的说。读法整个用 `read` 的（[`read::at`]），只是参数叫 `path`；CT-3 删掉 `read` 以后它是唯一读文件的原生工具。
//!
//! 以后加 PDF、音频：在 [`view`] 里照开头的几个字节认出来、交给各自的读法，认不出来的照旧交给 [`read::at`]。

use std::path::Path;

use super::common::{self, Kind, Typed, Want};
use super::{Args, Done, bad_args, failed, read, said, say};

/// 参数的几格，别名也是这一份（[`super::shape`] 照它规整）：`read` 的 `file_path` 这些写法也认。
pub(super) const WANTS: [Want; 3] = [
    Want {
        name: "path",
        aliases: &["file_path", "filePath"],
        kind: Kind::Str,
        required: true,
    },
    Want {
        name: "offset",
        aliases: &[],
        kind: Kind::I64,
        required: false,
    },
    Want {
        name: "limit",
        aliases: &[],
        kind: Kind::I64,
        required: false,
    },
];

pub(super) fn view(args: &Args, cwd: &Path, stop: &dyn Fn() -> bool) -> Result<Done, Done> {
    let typed = Typed::of(&args.raw).ok_or_else(|| super::not_an_object("view"))?;
    let got = typed.read(&typed.root, &WANTS).map_err(|e| bad_args(&e))?;
    let path = common::text(got[0]).unwrap_or_default();
    let window = read::window(common::integer(got[1]), common::integer(got[2]));
    read::at(path, window, cwd, stop)
}

/// `view` 交回了这个模型收不了的种类（CT-9h，`turn/dispatch.rs`）：换成一句客观的话，算出错；交回的内容、记下读过的文件都不要
/// （模型没看到它）。没交回图的（文字、目录、出错的）照原样。
pub(crate) fn untaken(done: Done) -> Done {
    if done.images().is_empty() {
        return done;
    }
    failed(
        say(text!("view/untaken.txt"), &[]),
        said("view/untaken", &[]),
    )
}

#[cfg(test)]
mod tests;
