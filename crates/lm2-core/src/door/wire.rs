//! 通道上一问一答的写法（CT-1）：命令那一头（`lm2` 的 `tool` 子命令）和会话那一头（[`super::Door`]）共用这一份。
//!
//! 一条连接只问一次。问：`LMT2`、令牌、要做的事（`list`、`call`、`agent`、`dirs`）、名字各占一行，接着一行写命令那一头的工作目录有
//! 多少字节、后面是它的原样字节（CT-9b；空的是没给），再一行写参数原文有多少字节，后面是参数原文。`LMT1`（CT-9b 以前的写法，没有
//! 工作目录那一段）照旧认：程序文件在会话开着时换成了新版的，两头的写法可能不同。
//! 答：一行状态（一个字母，[`Status`]）、一行字节数，后面是那么多字节。问完不关写的一头：会话那一头照「读得到东西」认出命令那一头
//! 已经不在了（被杀掉、被中断），好叫内层的调用停下。

use std::io::{self, BufRead, Read, Write};

/// 问的第一行。
const MAGIC: &str = "LMT2";
/// CT-9b 以前的问的第一行（没有工作目录那一段）。
const MAGIC_OLD: &str = "LMT1";
/// 工作目录最长多少字节。
const CWD_MAX: usize = 64 << 10;
/// 令牌、名字这类一行字最长多少字节。
const LINE_MAX: usize = 4096;
/// 参数原文最长多少字节。
pub const ARGS_MAX: usize = 64 << 20;

/// 要做的事。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// 交回这个会话允许的命令的说明（工具说明数组的原文）。
    List,
    /// 调一件工具。
    Call,
    /// 派一个子代理、等它的报告（CT-1c，`tool agent`）：参数同 `subagent` 工具，答的是报告那一块。
    Agent,
    /// 交回 tools 目录（CT-4，[`crate::tooldir`]）的两处和缓存目录，一行一处：项目级、全局级、缓存目录，再加随程序装的目录（CT-10，
    /// 没装的是空行）和那里面开着的几件的名字（空格隔开）。命令那一头自己找、自己跑 `--help`（会话线程不等这些程序）。
    Dirs,
}

/// 答的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// 工具跑成了：后面是交给模型的那一份结果。
    Ok,
    /// 工具报错：后面同样是交给模型的那一份结果。
    Failed,
    /// 这个会话没有这件命令（没有、不允许）。
    Unknown,
    /// 会话已经结束。
    Ended,
    /// 排着的调用太多。
    Busy,
}

impl Status {
    fn letter(self) -> u8 {
        match self {
            Status::Ok => b'o',
            Status::Failed => b'f',
            Status::Unknown => b'u',
            Status::Ended => b'e',
            Status::Busy => b'b',
        }
    }

    fn of(letter: &str) -> Option<Status> {
        Some(match letter {
            "o" => Status::Ok,
            "f" => Status::Failed,
            "u" => Status::Unknown,
            "e" => Status::Ended,
            "b" => Status::Busy,
            _ => return None,
        })
    }
}

/// 读到的一问。
#[derive(Debug)]
pub struct Request {
    pub token: String,
    pub op: Op,
    pub name: String,
    /// 命令那一头的工作目录（CT-9b）：经命令调的工具，相对路径照它算；没给的（`LMT1`、读不到）是 `None`，照会话的工作目录算。
    pub cwd: Option<std::path::PathBuf>,
    pub args: String,
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

/// 读一行（不含换行），最长 [`LINE_MAX`] 字节，要是 UTF-8。
fn line(r: &mut impl BufRead) -> io::Result<String> {
    let mut buf = Vec::new();
    r.take(LINE_MAX as u64 + 1).read_until(b'\n', &mut buf)?;
    if buf.pop() != Some(b'\n') {
        return Err(bad("line"));
    }
    String::from_utf8(buf).map_err(|_| bad("utf-8"))
}

/// 读一行字节数，再读那么多字节（最多 `max`）。
fn body(r: &mut impl BufRead, max: usize) -> io::Result<Vec<u8>> {
    let len: usize = line(r)?.parse().map_err(|_| bad("length"))?;
    if len > max {
        return Err(bad("too long"));
    }
    let mut out = vec![0; len];
    r.read_exact(&mut out)?;
    Ok(out)
}

/// 写一问（不带工作目录）。
///
/// # Errors
///
/// 写不进去。
pub fn write_request(
    w: &mut impl Write,
    token: &str,
    op: Op,
    name: &str,
    args: &str,
) -> io::Result<()> {
    write_request_in(w, (token, op, name), b"", args)
}

/// 写一问，带上命令那一头的工作目录 `cwd`（原样字节；空的是没给）。
///
/// # Errors
///
/// 写不进去。
pub fn write_request_in(
    w: &mut impl Write,
    (token, op, name): (&str, Op, &str),
    cwd: &[u8],
    args: &str,
) -> io::Result<()> {
    let op = match op {
        Op::List => "list",
        Op::Call => "call",
        Op::Agent => "agent",
        Op::Dirs => "dirs",
    };
    let mut out = format!("{MAGIC}\n{token}\n{op}\n{name}\n{}\n", cwd.len()).into_bytes();
    out.extend_from_slice(cwd);
    out.extend_from_slice(format!("{}\n", args.len()).as_bytes());
    out.extend_from_slice(args.as_bytes());
    w.write_all(&out)?;
    w.flush()
}

/// 读一问。
///
/// # Errors
///
/// 读不到、写法不对、太长。
pub fn read_request(r: &mut impl BufRead) -> io::Result<Request> {
    let with_cwd = match line(r)?.as_str() {
        MAGIC => true,
        MAGIC_OLD => false,
        _ => return Err(bad("magic")),
    };
    let token = line(r)?;
    let op = match line(r)?.as_str() {
        "list" => Op::List,
        "call" => Op::Call,
        "agent" => Op::Agent,
        "dirs" => Op::Dirs,
        _ => return Err(bad("op")),
    };
    let name = line(r)?;
    let cwd = match with_cwd {
        true => {
            use std::os::unix::ffi::OsStringExt;
            let raw = body(r, CWD_MAX)?;
            (!raw.is_empty()).then(|| std::path::PathBuf::from(std::ffi::OsString::from_vec(raw)))
        }
        false => None,
    };
    let args = String::from_utf8(body(r, ARGS_MAX)?).map_err(|_| bad("utf-8"))?;
    Ok(Request {
        token,
        op,
        name,
        cwd,
        args,
    })
}

/// 写一答。
///
/// # Errors
///
/// 写不进去（命令那一头已经不在了）。
pub fn write_answer(w: &mut impl Write, status: Status, body: &str) -> io::Result<()> {
    let mut out = Vec::with_capacity(body.len() + 24);
    out.push(status.letter());
    out.extend_from_slice(format!("\n{}\n", body.len()).as_bytes());
    out.extend_from_slice(body.as_bytes());
    w.write_all(&out)?;
    w.flush()
}

/// 读一答。
///
/// # Errors
///
/// 读不到（会话那一头断开了，令牌不对的也是）、写法不对。
pub fn read_answer(r: &mut impl BufRead) -> io::Result<(Status, String)> {
    let status = Status::of(&line(r)?).ok_or_else(|| bad("status"))?;
    let body = String::from_utf8(body(r, usize::MAX)?).map_err(|_| bad("utf-8"))?;
    Ok((status, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_and_an_answer_read_back_byte_for_byte() {
        let args = "{\"content\":\"中文\\n引号\\\"和表情😀\"}\r\n\u{0}尾";
        let mut buf = Vec::new();
        write_request(&mut buf, "abc.call_1", Op::Call, "write", args).expect("写得进");
        let got = read_request(&mut io::BufReader::new(&buf[..])).expect("读得出");
        assert_eq!(
            (
                got.token.as_str(),
                got.op,
                got.name.as_str(),
                got.args.as_str()
            ),
            ("abc.call_1", Op::Call, "write", args)
        );
        let mut buf = Vec::new();
        write_answer(&mut buf, Status::Failed, "错了😀\n").expect("写得进");
        let (status, body) = read_answer(&mut io::BufReader::new(&buf[..])).expect("读得出");
        assert_eq!((status, body.as_str()), (Status::Failed, "错了😀\n"));
    }

    /// 工作目录（CT-9b）原样带过去：中文、空格、换行、不是 UTF-8 的字节；空的是没给；`LMT1` 的照旧读得出、没有工作目录。
    #[test]
    fn the_working_directory_goes_along_byte_for_byte() {
        use std::os::unix::ffi::OsStrExt;
        for cwd in [
            &b"/tmp/\xe4\xb8\xad\xe6\x96\x87 \xe7\x9b\xae\xe5\xbd\x95/\xf0\x9f\x98\x80"[..],
            b"/a\nb",
            b"/bad\xff",
        ] {
            let mut buf = Vec::new();
            write_request_in(&mut buf, ("t", Op::Call, "apply_patch"), cwd, "{}").expect("写得进");
            let got = read_request(&mut io::BufReader::new(&buf[..])).expect("读得出");
            assert_eq!(
                got.cwd.as_deref().map(|p| p.as_os_str().as_bytes()),
                Some(cwd)
            );
            assert_eq!(got.args, "{}");
        }
        let mut buf = Vec::new();
        write_request(&mut buf, "t", Op::List, "", "").expect("写得进");
        assert_eq!(
            read_request(&mut io::BufReader::new(&buf[..]))
                .expect("读得出")
                .cwd,
            None
        );
        let old = b"LMT1\nt\ncall\njobs\n2\n{}";
        let got = read_request(&mut io::BufReader::new(&old[..])).expect("旧写法读得出");
        assert_eq!(
            (got.name.as_str(), got.cwd, got.args.as_str()),
            ("jobs", None, "{}")
        );
    }

    #[test]
    fn a_wrong_header_or_an_overlong_body_is_refused() {
        let mut r = io::BufReader::new(&b"LMT3\nt\ncall\nx\n0\n0\n"[..]);
        assert!(read_request(&mut r).is_err());
        let huge = format!("LMT1\nt\ncall\nx\n{}\n", ARGS_MAX + 1);
        assert!(read_request(&mut io::BufReader::new(huge.as_bytes())).is_err());
        let cut = b"LMT1\nt\ncall\nx\n5\nab";
        assert!(read_request(&mut io::BufReader::new(&cut[..])).is_err());
    }
}
