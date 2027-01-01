//! 一行一句的 JSON-RPC 2.0（base 层）：从 fd 里一行一行地读，认出一句说的是什么，把回答、错误、通知写成一行。
//! 只管写法，不认识哪一个方法。编辑器那一头和会话之间的通道都用它。

use crate::base::split::lean;
use super::fmt::{self, Arg, Arg::N, Arg::S};
use super::json::{self, Raw};
use super::sys::{self, Fd};
use super::fsx;

/// 不是 JSON。
pub const PARSE: i32 = -32700;
/// 是 JSON，不是一句请求；或者眼下不能办。
pub const INVALID: i32 = -32600;
/// 没有这个方法。
pub const NO_METHOD: i32 = -32601;
/// 参数不对。
pub const PARAMS: i32 = -32602;
pub const INTERNAL: i32 = -32603;
/// 现在接不了，隔一小会儿再来。
pub const BUSY: i32 = -32001;
/// 说的那样东西不存在（ACP 用它说没有这个会话）。
pub const NOT_FOUND: i32 = -32002;

/// 从 fd 里一行一行地读。
pub struct Lines {
    buf: Vec<u8>,
    /// 前面这么多个字节里没有换行，不用再看。
    at: usize,
    /// 一行最多多少字节；0 是不限。
    most: usize,
    /// 太长的一行还没有完，到下一个换行为止都丢掉。
    skip: bool,
}

impl Lines {
    #[cold]
    pub fn new(most: usize) -> Lines {
        Lines { buf: Vec::new(), at: 0, most, skip: false }
    }

    /// 能读了，读一次。交回假的是对方关了，或者读不下去：剩下的半行也算一行。
    #[lean]
    pub fn fill(&mut self, fd: Fd) -> bool {
        let have = self.buf.len();
        // 一行越长，一次读得越多。
        self.buf.resize(have + have.clamp(4096, 1 << 16), 0);
        let got = sys::read(fd, &mut self.buf[have..]);
        let open = got > 0 || got < 0 && matches!(fsx::errno(), sys::EAGAIN | sys::EINTR);
        self.buf.truncate(have + got.max(0) as usize);
        if !open && have > 0 {
            self.buf.push(b'\n');
        }
        open
    }

    /// 下一行；没有收全的是 `None`，空行跳过。太长的交回 [`INVALID`]，只报一次；不是 UTF-8 的交回 [`PARSE`]。
    #[lean]
    pub fn line(&mut self) -> Option<Result<String, i32>> {
        loop {
            let end = self.buf[self.at..].iter().position(#[cold] |&b| b == b'\n');
            let n = end.map_or(self.buf.len(), #[cold] |n| self.at + n);
            let (long, skipped) = (self.most > 0 && n > self.most, self.skip);
            self.skip = end.is_none() && (long || skipped);
            if end.is_none() && (!self.skip || n == 0) {
                self.at = n;
                return None;
            }
            // 整行直接交出去，不另拷一份：贴着图片的一行有几兆字节。
            let rest = self.buf.split_off(n + end.is_some() as usize);
            let line = core::mem::replace(&mut self.buf, rest);
            self.at = 0;
            match String::from_utf8(line) {
                _ if skipped => {}
                _ if long => return Some(Err(INVALID)),
                Err(_) => return Some(Err(PARSE)),
                Ok(line) if !line.trim().is_empty() => return Some(Ok(line)),
                _ => {}
            }
        }
    }
}

/// 一句请求，或者一条通知。
pub struct Call<'a> {
    /// 编号的原文，回答时照抄；通知没有编号，是空的。
    pub id: &'a str,
    /// 对方回答我们的一句没有方法，是空的。
    pub method: String,
    pub params: Raw<'a>,
}

/// 认出一句；认不出的交回错误码。
#[lean]
pub fn read(line: &str) -> Result<Call<'_>, i32> {
    let all = json::root(line).filter(#[cold] |_| json::valid(line)).ok_or(PARSE)?;
    let id = all.child("id").map_or("", #[cold] |id| id.0);
    let mut method = String::new();
    // 有的程序把斜杠写成 `\/`，所以要解开。
    let named = all.child("method").is_some_and(#[cold] |m| m.unescape_into(&mut method));
    if !named && (id.is_empty() || !all.is_object()) {
        return Err(INVALID);
    }
    Ok(Call { id, method, params: all.child("params").unwrap_or(Raw("null")) })
}

#[lean]
fn put(form: &str, args: &[Arg], out: &mut Vec<u8>) {
    out.extend_from_slice(fmt::fill(form, args).as_bytes());
}

/// 一句请求的回答，写到结果以前；后面接结果和 `}`、换行。
#[cold]
#[inline(never)]
pub fn reply(id: &str, out: &mut Vec<u8>) {
    put("{\"jsonrpc\":\"2.0\",\"id\":%,\"result\":", &[S(id)], out);
}

/// 一句请求没有办成：`code` 都是负数，`data` 是另外带的一个 JSON 值，可以没有。
#[lean]
pub fn fault(id: &str, code: i32, message: &str, data: &str, out: &mut Vec<u8>) {
    let and = if data.is_empty() { "" } else { ",\"data\":" };
    let form = "{\"jsonrpc\":\"2.0\",\"id\":%,\"error\":{\"code\":-%,\"message\":\"@\"%%}}\n";
    put(form, &[S(id), N(code.unsigned_abs() as u64), S(message), S(and), S(data)], out);
}

/// 一条通知，写到参数以前；后面接参数和 `}`、换行。
#[lean]
pub fn note(method: &str, out: &mut Vec<u8>) {
    put("{\"jsonrpc\":\"2.0\",\"method\":\"%\",\"params\":", &[S(method)], out);
}

/// 数组里的一个对象开了头：不是头一个的，前面有逗号。
#[cold]
pub fn item(out: &mut Vec<u8>) {
    out.extend_from_slice(if out.last() == Some(&b'}') { b",{" } else { b"{" });
}

#[cold]
fn key(out: &mut Vec<u8>, key: &str) {
    if out.last() != Some(&b'{') {
        out.push(b',');
    }
    json::esc(key, out);
    out.push(b':');
}

/// 对象里的一格：不是头一格的，前面有逗号。
#[cold]
pub fn kv(out: &mut Vec<u8>, name: &str, val: &str) {
    key(out, name);
    json::esc(val, out);
}

#[cold]
pub fn kn(out: &mut Vec<u8>, name: &str, n: u64) {
    key(out, name);
    fmt::u64(n, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn objects_in_a_list_are_told_apart_by_commas() {
        let mut out = b"[".to_vec();
        for name in ["甲", "乙😀"] {
            item(&mut out);
            kv(&mut out, "name", name);
            kn(&mut out, "n", 1);
            out.push(b'}');
        }
        assert_eq!(String::from_utf8(out).unwrap(), r#"[{"name":"甲","n":1},{"name":"乙😀","n":1}"#);
    }

    /// 照 `most` 收：`bits` 一段一段写进管道，写一段读一次，最后关掉。
    fn got(most: usize, bits: &[&[u8]]) -> Vec<Result<String, i32>> {
        let (r, mut w) = std::io::pipe().unwrap();
        let (r, mut lines, mut out) = (sys::Pipe::from(r), Lines::new(most), Vec::new());
        for bit in bits {
            w.write_all(bit).unwrap();
            assert!(lines.fill(sys::raw(&r)));
            out.extend(core::iter::from_fn(|| lines.line()));
        }
        drop(w);
        while lines.fill(sys::raw(&r)) {
            out.extend(core::iter::from_fn(|| lines.line()));
        }
        out.extend(core::iter::from_fn(|| lines.line()));
        assert!(lines.buf.is_empty());
        out
    }

    #[test]
    fn lines_come_out_whole_however_they_come_in() {
        let ok = |s: &str| Ok(s.to_owned());
        let text = "{\"中\":\"😀\"}\r\n\n  \n二\n三";
        let want = [ok("{\"中\":\"😀\"}\r\n"), ok("二\n"), ok("三\n")];
        assert_eq!(got(0, &[text.as_bytes()]), want);
        // 一个字节一个字节地来：中文和表情切在中间。
        assert_eq!(got(0, &text.as_bytes().chunks(1).collect::<Vec<_>>()), want);
        // 比一次读得多的一行。
        let long = "长😀".repeat(20_000);
        assert_eq!(got(0, &[&long.as_bytes()[..50_000], &long.as_bytes()[50_000..60_000], b"\n", b"x\n"][..]).last(), Some(&ok("x\n")));
        assert_eq!(got(0, &[]), []);
        assert_eq!(got(0, &["坏\n".as_bytes(), b"\xe4\xb8\n", "好\n".as_bytes()]), [ok("坏\n"), Err(PARSE), ok("好\n")]);
    }

    #[test]
    fn a_line_too_long_is_told_once_and_the_next_one_is_read() {
        let ok = |s: &str| Ok(s.to_owned());
        // 恰好到上限的收下，多一个字节的不收：一次来的、分几次来的、没有换行就关了的都一样。
        assert_eq!(got(4, &[b"1234\n12345\n6\n"]), [ok("1234\n"), Err(INVALID), ok("6\n")]);
        assert_eq!(got(4, &[b"1234", b"\n12", b"345", b"6789", "😀".as_bytes(), b"0\n6", b"\n"]), [ok("1234\n"), Err(INVALID), ok("6\n")]);
        assert_eq!(got(4, &[b"12345", b"67"]), [Err(INVALID)]);
        assert_eq!(got(4, &[b"1234"]), [ok("1234\n")]);
    }

    #[test]
    fn a_line_is_read_as_a_call() {
        let read = |s| read(s).map(|c| (c.id.to_owned(), c.method, c.params.0.to_owned()));
        let is = |id: &str, method: &str, params: &str| Ok((id.to_owned(), method.to_owned(), params.to_owned()));
        assert_eq!(read(r#"{"jsonrpc":"2.0","id":7,"method":"session/new","params":{"cwd":"/😀"}}"#), is("7", "session/new", r#"{"cwd":"/😀"}"#));
        assert_eq!(read(r#" { "method" : "session\/cancel" , "id" : "a\"中" } "#), is(r#""a\"中""#, "session/cancel", "null"));
        assert_eq!(read(r#"{"method":"m","id":null}"#), is("null", "m", "null"));
        assert_eq!(read(r#"{"method":"m"}"#), is("", "m", "null"));
        // 对方回答我们的。
        assert_eq!(read(r#"{"id":1,"result":{}}"#), is("1", "", "null"));
        for (line, code) in [("", PARSE), ("{", PARSE), ("{} {}", PARSE), ("{}", INVALID), ("[]", INVALID), ("1", INVALID), (r#"{"method":1}"#, INVALID), (r#"[{"id":1,"method":"m"}]"#, INVALID)] {
            assert_eq!(read(line), Err(code), "{line}");
        }
    }

    #[test]
    fn what_is_written_is_one_valid_line() {
        let mut out = Vec::new();
        fault("\"甲\"", INTERNAL, "坏了：\"%@\"\n😀", "", &mut out);
        fault("3", PARSE, "", "{\"a\":\"%\"}", &mut out);
        reply("null", &mut out);
        out.extend_from_slice(b"{");
        kv(&mut out, "甲", "\"😀");
        kn(&mut out, "n", 0);
        out.extend_from_slice(b"}}\n");
        note("session/update", &mut out);
        out.extend_from_slice(b"1}\n");
        let text = String::from_utf8(out).unwrap();
        assert!(text.lines().all(json::valid), "{text}");
        assert_eq!(text, "{\"jsonrpc\":\"2.0\",\"id\":\"甲\",\"error\":{\"code\":-32603,\"message\":\"坏了：\\\"%@\\\"\\n😀\"}}\n\
            {\"jsonrpc\":\"2.0\",\"id\":3,\"error\":{\"code\":-32700,\"message\":\"\",\"data\":{\"a\":\"%\"}}}\n\
            {\"jsonrpc\":\"2.0\",\"id\":null,\"result\":{\"甲\":\"\\\"😀\",\"n\":0}}\n\
            {\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":1}\n");
    }
}
