//! lm2-json 自己的测试：共用的小工具在这里，各类测试分在几个文件里。

use std::io::{self, BufRead, Read};

use crate::{Error, Reader, Token};

mod appending;
mod callbacks;
mod catalog;
mod differential;
mod oracle;
mod read;
mod strings;
mod write;

/// 每次 `fill_buf` 只交 1 个字节的 [`BufRead`]，用来试缓冲边界上的毛病（多字节的字、`\u` 转义、数字都会被切开）。
///
/// `interrupt` 的每次要「重新填」的时候先报一次 `Interrupted`（照 `BufReader` 的样子：缓冲里还有字节的时候 `fill_buf`
/// 不再读，也就不会被打断）。
pub(crate) struct OneByte<'d> {
    data: &'d [u8],
    pos: usize,
    interrupt: bool,
    /// 这一个字节已经「读进缓冲」了。
    ready: bool,
}

impl<'d> OneByte<'d> {
    pub(crate) fn new(data: &'d [u8], interrupt: bool) -> OneByte<'d> {
        OneByte {
            data,
            pos: 0,
            interrupt,
            ready: false,
        }
    }
}

impl Read for OneByte<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.fill_buf()?.len().min(out.len());
        out[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for OneByte<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if !self.ready {
            self.ready = true;
            if self.interrupt {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
        }
        let end = (self.pos + 1).min(self.data.len());
        Ok(&self.data[self.pos..end])
    }

    fn consume(&mut self, n: usize) {
        assert!(
            n <= 1 && self.pos + n <= self.data.len(),
            "consume 超过了交出去的字节"
        );
        self.pos += n;
        if n > 0 {
            self.ready = false;
        }
    }
}

/// 把记号一个个读出来写成一行字，最后 `finish`。
pub(crate) fn dump_from(src: &mut dyn BufRead) -> Result<String, Error> {
    let mut r = Reader::new(src);
    let mut out = String::new();
    while let Some(t) = r.next()? {
        let s = match t {
            Token::BeginObject => "{".to_owned(),
            Token::EndObject => "}".to_owned(),
            Token::BeginArray => "[".to_owned(),
            Token::EndArray => "]".to_owned(),
            Token::Key => format!("k{:?}", r.text()),
            Token::Str => format!("s{:?}", r.text()),
            Token::Number => format!("n{}", r.text()),
            Token::True => "true".to_owned(),
            Token::False => "false".to_owned(),
            Token::Null => "null".to_owned(),
        };
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&s);
    }
    r.finish()?;
    Ok(out)
}

/// 从一块内存读，同时用每次 1 字节的读法（带和不带 `Interrupted`）再读两遍，三遍的结果（连错的种类）必须一样。
pub(crate) fn dump(data: &[u8]) -> Result<String, Error> {
    let mut s = data;
    let a = dump_from(&mut s);
    for interrupt in [false, true] {
        let b = dump_from(&mut OneByte::new(data, interrupt));
        assert_eq!(
            describe(&a),
            describe(&b),
            "每次 1 字节读（interrupt={interrupt}）和整块读的结果不一样：{data:?}"
        );
    }
    a
}

/// 结果的样子（错只比种类和位置、说明）。
pub(crate) fn describe(r: &Result<String, Error>) -> String {
    match r {
        Ok(s) => format!("ok {s}"),
        Err(Error::Io(e)) => format!("io {e}"),
        Err(Error::Syntax { at, what }) => format!("syntax {at} {what}"),
        Err(Error::Type { at, wanted }) => format!("type {at} {wanted}"),
        Err(Error::Eof) => "eof".to_owned(),
    }
}

pub(crate) fn is_syntax(r: &Result<String, Error>) -> bool {
    matches!(r, Err(Error::Syntax { .. }))
}

#[test]
fn one_byte_reader_itself() {
    let mut o = OneByte::new(b"ab", true);
    let mut v = Vec::new();
    // `read_to_end` 照规矩重试 Interrupted。
    o.read_to_end(&mut v).unwrap();
    assert_eq!(v, b"ab");
}

#[test]
fn error_display() {
    assert_eq!(
        Error::Syntax { at: 3, what: "x" }.to_string(),
        "JSON 不合法（第 3 个字节）：x"
    );
    assert_eq!(
        Error::Type {
            at: 0,
            wanted: "数组"
        }
        .to_string(),
        "JSON 的类型不对（第 0 个字节）：要的是数组"
    );
    assert_eq!(Error::Eof.to_string(), "JSON 没有完就断了");
    let e: Error = io::Error::other("坏了").into();
    assert_eq!(e.to_string(), "读写 JSON 时出错：坏了");
}

/// 底下的读法出的错（不是 Interrupted）原样交回来。
#[test]
fn io_error_passes_through() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("断了"))
        }
    }
    impl BufRead for Broken {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            Err(io::Error::other("断了"))
        }
        fn consume(&mut self, _: usize) {}
    }
    let mut b = Broken;
    let mut r = Reader::new(&mut b);
    assert!(matches!(r.next(), Err(Error::Io(e)) if e.to_string() == "断了"));
}
