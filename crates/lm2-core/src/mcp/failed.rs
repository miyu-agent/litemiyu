//! 说不成的几种（照旧程序 `mcp/error.rs`），和一行一条的 JSON-RPC 2.0 的写法、认法（照旧程序 `mcp/wire.rs`）。

use std::fmt;

use super::json::J;

/// 一行最多多少字节：64 MiB。图片是 base64 写在一行里的，大一点的截图也装得下；再长的当这条连接坏了。
pub(crate) const LINE_LIMIT: usize = 64 * 1024 * 1024;

/// 调的一方停没停：交回 `true` 就不等了。要能在看着它的小线程上看（`Sync`）。
pub type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// 「没有这个方法」。
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;

/// 一次请求、一次握手没成。
#[derive(Debug, Clone, PartialEq)]
pub enum Failed {
    /// 断了：服务退出了、关了标准输出，读到一行太长，网址的会话过期了；这条连接不能再用。起不来、连不上也算。
    Closed,
    /// 等了限定的时间没回。
    TimedOut,
    /// 调的一方不等了（人停了这一轮）。
    Stopped,
    /// 服务回了 JSON-RPC 的错：错误码、原话、附带的。网址的服务回 HTTP 的错、连不上的，照 `-32000` 和一句原因交（同旧程序）。
    Rpc {
        code: i64,
        message: String,
        data: Option<J>,
    },
    /// 回了，但写法不对。
    Malformed(String),
    /// 两边没有共同的版本：服务列的那几个。
    NoCommonVersion(Vec<String>),
    /// 新时代的服务要客户端补信息再问一次：不支持。
    InputRequired,
    /// 网址的服务还没握上手就把 POST 拒了（`400`、`404`、`405`，回应体不是 JSON-RPC 的错）：照规范的向后兼容，可能是只会旧式
    /// HTTP+SSE 的服务（`sse.rs`），起服务的一方再那样试一次。
    Refused(u16),
}

impl fmt::Display for Failed {
    #[optimize(size)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failed::Closed => write!(f, "the MCP server closed the connection"),
            Failed::TimedOut => write!(f, "the MCP server did not answer in time"),
            Failed::Stopped => write!(f, "stopped waiting for the MCP server"),
            Failed::Rpc { code, message, .. } => write!(f, "MCP error {code}: {message}"),
            Failed::Malformed(problem) => write!(f, "malformed MCP answer: {problem}"),
            Failed::NoCommonVersion(offered) => write!(
                f,
                "no protocol version in common (the server offers {})",
                offered.join(", ")
            ),
            Failed::InputRequired => write!(f, "the MCP server asked for more input"),
            Failed::Refused(status) => {
                write!(f, "the MCP server refused the POST with HTTP {status}")
            }
        }
    }
}

impl std::error::Error for Failed {}

/// 服务发来的一条。
#[derive(Debug, PartialEq)]
pub(crate) enum Incoming {
    /// 对我们第 `id` 个请求的回应：成了的结果，或者错（原样）。
    Answer(u64, Result<J, J>),
    /// 服务反过来的请求：编号原样（回的时候照抄）、方法。
    Request(J, String),
    /// 通知：方法、参数。
    Notice(String, J),
    /// 认不出来的。
    Bad,
}

/// 把一条认成 [`Incoming`]。
#[optimize(size)]
pub(crate) fn parse(line: &[u8]) -> Incoming {
    match J::parse(line) {
        Ok(message) => sort(message),
        Err(_) => Incoming::Bad,
    }
}

/// 一条已经读成值的消息认成 [`Incoming`]。
#[optimize(size)]
pub(crate) fn sort(mut message: J) -> Incoming {
    if !message.is_object() {
        return Incoming::Bad;
    }
    let id = message.take("id");
    let method = message
        .take("method")
        .and_then(|m| m.as_str().map(str::to_owned));
    match (id, method) {
        (Some(id), Some(method)) => Incoming::Request(id, method),
        (None, Some(method)) => {
            Incoming::Notice(method, message.take("params").unwrap_or_else(J::obj))
        }
        (Some(id), None) => {
            let Some(id) = id.as_u64() else {
                return Incoming::Bad;
            };
            match (message.take("result"), message.take("error")) {
                (Some(result), None) => Incoming::Answer(id, Ok(result)),
                (None, Some(error)) => Incoming::Answer(id, Err(error)),
                _ => Incoming::Bad,
            }
        }
        (None, None) => Incoming::Bad,
    }
}

/// 一个请求，带结尾的换行。
#[optimize(size)]
pub(crate) fn request(id: u64, method: &str, params: J) -> Vec<u8> {
    line(
        J::obj()
            .with("jsonrpc", J::str_of("2.0"))
            .with("id", J::Num(id.to_string()))
            .with("method", J::str_of(method))
            .with("params", params),
    )
}

/// 一个通知，带结尾的换行。
#[optimize(size)]
pub(crate) fn notice(method: &str, params: J) -> Vec<u8> {
    line(
        J::obj()
            .with("jsonrpc", J::str_of("2.0"))
            .with("method", J::str_of(method))
            .with("params", params),
    )
}

/// 回服务反过来的请求：`ping` 回空的，别的回「没有这个方法」（同旧程序：采样、根目录、补信息这些都不支持）。
#[optimize(size)]
pub(crate) fn answer(id: J, method: &str) -> Vec<u8> {
    let message = J::obj().with("jsonrpc", J::str_of("2.0")).with("id", id);
    line(match method {
        "ping" => message.with("result", J::obj()),
        _ => message.with(
            "error",
            J::obj()
                .with("code", J::Num(METHOD_NOT_FOUND.to_string()))
                .with("message", J::str_of("Method not found")),
        ),
    })
}

/// 服务回的错：错误码、原话、附带的；写法不对的照写法不对报。
#[optimize(size)]
pub(crate) fn rpc(error: &J) -> Failed {
    match (error.get("code").and_then(J::as_i64), error.text("message")) {
        (Some(code), Some(message)) => Failed::Rpc {
            code,
            message: message.to_owned(),
            data: error.get("data").cloned(),
        },
        _ => Failed::Malformed(format!(
            "an error without code or message: {}",
            error.to_text()
        )),
    }
}

/// 写成一行：JSON 里的换行都转义过，不会断开。
#[optimize(size)]
fn line(value: J) -> Vec<u8> {
    let mut bytes = Vec::new();
    value.write(&mut bytes);
    bytes.push(b'\n');
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_an_answer_a_request_or_a_notice() {
        assert_eq!(
            parse(br#"{"jsonrpc":"2.0","id":3,"result":{"ok":true}}"#),
            Incoming::Answer(3, Ok(J::obj().with("ok", J::Bool(true))))
        );
        assert!(matches!(
            parse(br#"{"jsonrpc":"2.0","id":4,"error":{"code":-1,"message":"x"}}"#),
            Incoming::Answer(4, Err(_))
        ));
        assert_eq!(
            parse(br#"{"jsonrpc":"2.0","id":"a","method":"ping"}"#),
            Incoming::Request(J::str_of("a"), "ping".into())
        );
        assert_eq!(
            parse(br#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#),
            Incoming::Notice("notifications/tools/list_changed".into(), J::obj())
        );
        for bad in [
            &b"[]"[..],
            b"nope",
            br#"{"id":"x","result":1}"#,
            br#"{"id":1}"#,
            b"{}",
        ] {
            assert_eq!(
                parse(bad),
                Incoming::Bad,
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    #[test]
    fn what_we_write_is_one_line_each() {
        let sent = request(7, "tools/call", J::obj().with("text", J::str_of("a\nb")));
        assert_eq!(
            sent,
            b"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/call\",\"params\":{\"text\":\"a\\nb\"}}\n"
        );
        assert_eq!(
            answer(J::str_of("s1"), "ping"),
            b"{\"jsonrpc\":\"2.0\",\"id\":\"s1\",\"result\":{}}\n"
        );
        assert!(
            String::from_utf8(answer(J::Num("2".into()), "roots/list"))
                .unwrap()
                .contains("-32601")
        );
        assert_eq!(
            notice("notifications/initialized", J::obj())
                .iter()
                .filter(|b| **b == b'\n')
                .count(),
            1
        );
    }
}
