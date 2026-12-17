//! 提示词是空的、开头没写 system 那一条的请求（SY-3，OpenAI Chat）：头一条消息前面的逗号不写（从 `body.rs` 挪出来：那一份超了
//! 500 行）。

use std::io::{self, Write};

/// OpenAI Chat 的开头停在 `messages` 的 `[` 上（提示词是空的、没写 system 那一条，SY-3）。
pub(super) fn opens_bare(head: &[u8]) -> bool {
    head.ends_with(b"[")
}

/// 去掉头一条消息前面那个逗号的写法（SY-3）：`pending` 时头一次写进来的字节以逗号开头的，去掉它，以后照原样。编码器每一条消息
/// 先单写一个逗号，这里也照多次写的情况办。
pub(super) struct FirstComma<'a> {
    out: &'a mut dyn Write,
    pending: bool,
}

impl<'a> FirstComma<'a> {
    /// 写进 `out`；`bare` 的去掉头一个逗号。
    pub(super) fn over(out: &'a mut dyn Write, bare: bool) -> Self {
        FirstComma { out, pending: bare }
    }
}

impl Write for FirstComma<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.pending && !buf.is_empty() {
            self.pending = false;
            if buf[0] == b',' {
                self.out.write_all(&buf[1..])?;
                return Ok(buf.len());
            }
        }
        self.out.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}
