//! 取目录交回的几种（从 `fetch.rs` 拆出来，2026-12-01 帮手一百一十八）。

use super::meta::LIMIT;

/// 取到了什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetched {
    /// 拿到了新的，抽好换上了（同一个进程、别的进程刚取到、要的都有了的也算）。
    Replaced,
    /// 和缓存里的一样（304）。
    NotModified,
}

/// 两种取法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// 本地没有要的东西：不带 `ETag`，要拿到正文。轮到了先看要的有没有了（别人刚取过），有了的不 GET。
    Need,
    /// 本地有、旧了：带上次的 `ETag`，304 只改时刻。轮到了先看这中间别人取过没有，取过的不 GET。
    Refresh,
}

/// 留着的一份正文（收到的原样）：配置界面开着的时候从里面再抽别的几家（[`super::extract`]）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub bytes: Vec<u8>,
    /// 是 gzip 压缩着的。
    pub gzip: bool,
}

/// 没取到的原因。写成字（`Display`）是一句原话。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfetched {
    /// 连不上服务器（连同 TLS 出错）：原话。
    Connect(String),
    /// 连接、整个下载等到时限也没完（连同等别的进程取完）。
    Timeout,
    /// 服务器回的不是 2xx 也不是 304：状态码。
    Status(u16),
    /// 超过 [`LIMIT`]（收到的、解出来的哪个超了都算）。
    TooLarge,
    /// 下载到一半断了。
    Cut,
    /// 回的不是一份目录：读不懂、解压出错、一家供应商都没有、压缩的写法不认得、304 了缓存里却没有。原话。
    NotCatalog(String),
    /// 写不进缓存目录：系统的原话。
    Write(String),
    /// 被取消了（旧程序没有这一种：它的取消是丢掉整个任务）。
    Cancelled,
    /// 别的：原话。
    Other(String),
}

impl std::fmt::Display for Unfetched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unfetched::Connect(why) | Unfetched::NotCatalog(why) | Unfetched::Other(why) => {
                f.write_str(why)
            }
            Unfetched::Write(why) => write!(f, "cache not written: {why}"),
            Unfetched::Timeout => f.write_str("timed out"),
            Unfetched::Status(status) => write!(f, "HTTP {status}"),
            Unfetched::TooLarge => write!(f, "body over {LIMIT} bytes"),
            Unfetched::Cut => f.write_str("cut off"),
            Unfetched::Cancelled => f.write_str("cancelled"),
        }
    }
}
