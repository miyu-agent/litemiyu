//! 不带泛型的 JSON 读写。
//!
//! 不用 serde 的派生：每种类型各展开一份读写代码，程序就大了。这里只有一份读法、一份写法，调用的一方照表读写：
//!
//! - [`Reader`]：流式的拉取式读法。从任何 [`BufRead`] 一个记号一个记号地读，读 6.9 MB 的模型目录也只用到嵌套深度那么多
//!   内存，外加最长的一个字符串。字符串（连键）解码进读法自己的一块缓冲，[`Reader::text`] 借出来看，下一个记号会盖掉它。
//! - [`Writer`]：往任何 [`Write`] 里写，字符串照 JSON 的规矩转义。不在内存里先拼出整份。
//!
//! 读法只认 RFC 8259 的 JSON：不认注释、尾逗号、单引号、`NaN`。数字原样交出字面（[`Reader::text`]），要什么类型由调用的一方
//! 换（[`Reader::u64`] 等）。字符串里的 `\uXXXX` 照 UTF-16 解（代理对拼成一个字），落单的代理换成 U+FFFD；字符串里的原始
//! 控制字符（U+0000～U+001F）算错。输入不是合法的 UTF-8 算错。嵌套超过 [`MAX_DEPTH`] 层算错。

use std::fmt;
use std::io;

pub mod raw;
mod reader;
mod writer;

pub use reader::Reader;
pub use writer::{Writer, escape, quote, quote_bytes};

/// 嵌套最多几层（对象、数组合起来数）。再深算 `Syntax` 错，防止恶意的输入撑大栈。
pub const MAX_DEPTH: usize = 128;

/// 解码缓冲超过这么大的，下一个记号开始时放掉，不一直攥着一块大内存。
pub(crate) const BIG_TEXT: usize = 64 * 1024;

/// 读到的一个记号。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    BeginObject,
    EndObject,
    BeginArray,
    EndArray,
    /// 对象里的一个键：文字在 [`Reader::text`]。后面跟着它的值。
    Key,
    /// 字符串：解码过的文字在 [`Reader::text`]。
    Str,
    /// 数字：原样的字面在 [`Reader::text`]。
    Number,
    True,
    False,
    Null,
}

/// 读写的错。
#[derive(Debug)]
pub enum Error {
    /// 底下的读写出错。
    Io(io::Error),
    /// 不是合法的 JSON：在第几个字节（从 0 数）、怎么不对。
    Syntax { at: u64, what: &'static str },
    /// 是合法的 JSON，但不是调用的一方要的类型（例如要数字读到字符串）。
    Type { at: u64, wanted: &'static str },
    /// 输入在一个值的中间就完了。
    Eof,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "读写 JSON 时出错：{e}"),
            Error::Syntax { at, what } => write!(f, "JSON 不合法（第 {at} 个字节）：{what}"),
            Error::Type { at, wanted } => {
                write!(f, "JSON 的类型不对（第 {at} 个字节）：要的是{wanted}")
            }
            Error::Eof => f.write_str("JSON 没有完就断了"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

pub(crate) fn syntax(at: u64, what: &'static str) -> Error {
    Error::Syntax { at, what }
}

#[cfg(test)]
mod tests;
