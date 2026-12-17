//! 三种接口（阶段 2 块四）：OpenAI Chat（`openai-chat`）、Anthropic（`anthropic`）、OpenAI
//! Responses（`openai-responses`）。日志是中立的记录（[`crate::record`] 的模块文档），拼请求时由这一种接口的编码器边读日志边
//! 转换着写：先写进只数字节的计数器算出长度，再写一遍进连接；不在内存里拼出整个请求体。
//! 回答是 SSE 流，各接口的解码器一个事件一个事件地读，交出同一种 [`crate::openai::Piece`]、[`crate::openai::Reply`]。
//!
//! 请求的字节照 litemiyu 02f0b081 的 `lm-kernel/src/drivers/`（字段的先后、空的格写不写、思考的回写）。
//!
//! - [`Frame`]：请求里不从日志来的那几样（模型名、系统提示、工具、思考强度、输出上限）。
//! - [`Item`]、[`Items`]：日志里要写进这一次请求的几条，照先后（`turn/body.rs` 排好：跳过撤掉的、压缩换掉的，插的话挪到工具
//!   结果后面，摘要那一块并进头一句）。编码器可以走几遍（先排版、再数、再写）。
//! - [`Media`]：写图要的（模型看不看得了图、blob 在哪、是不是只数字节）。
//!
//! OpenAI Chat 的编码在 [`crate::record`]（阶段 1 起就有，平常的请求照每条记着的长度先报长度，`turn/body.rs`）；另两种在
//! [`anthropic`]、[`responses`]，整份照 [`write`] 写（先报长度时写进计数器）。

pub mod anthropic;
pub mod classify;
pub mod fitted;
pub mod gone;
pub mod media;
pub mod responses;

use std::io::{self, Write};
use std::path::Path;

/// 发给供应商、模型目录的请求带的 `User-Agent`（同旧程序 `http/client.rs` 的 `litemiyu/<版本>`）：档案另配了的（opencode）盖掉它。
pub const USER_AGENT: &str = concat!("litemiyu/", env!("CARGO_PKG_VERSION"));

/// 一种接口。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Driver {
    /// OpenAI 兼容的对话接口：`POST <base>/chat/completions`。
    #[default]
    Chat,
    /// Anthropic 的消息接口：`POST <base>/messages`。
    Anthropic,
    /// OpenAI 的 Responses 接口：`POST <base>/responses`。
    Responses,
}

impl Driver {
    /// 配置里 `driver` 的写法（同 litemiyu）。
    pub fn parse(name: &str) -> Option<Driver> {
        match name {
            "openai-chat" => Some(Driver::Chat),
            "anthropic" => Some(Driver::Anthropic),
            "openai-responses" => Some(Driver::Responses),
            _ => None,
        }
    }

    /// 配置里的写法；也是记录里 `kept` 的 `family`（这一家的私有数据只交回给这一家）。
    pub fn name(self) -> &'static str {
        match self {
            Driver::Chat => "openai-chat",
            Driver::Anthropic => "anthropic",
            Driver::Responses => "openai-responses",
        }
    }

    /// 请求发到供应商地址后面的这一截。
    pub fn path(self) -> &'static str {
        match self {
            Driver::Chat => "/chat/completions",
            Driver::Anthropic => "/messages",
            Driver::Responses => "/responses",
        }
    }

    /// 列模型发到地址后面的这一截（`GET`）。
    pub fn models_path(self) -> &'static str {
        match self {
            Driver::Anthropic => anthropic::MODELS_PATH,
            Driver::Chat | Driver::Responses => "/models",
        }
    }

    /// 带 key 的请求头（同 litemiyu：Anthropic 是 `x-api-key` 和 `anthropic-version`，别的是 `Authorization: Bearer`）。
    pub fn auth(self, key: Option<&str>) -> Vec<(&'static str, String)> {
        let mut headers = Vec::new();
        match self {
            Driver::Anthropic => {
                if let Some(key) = key {
                    headers.push(("x-api-key", key.to_owned()));
                }
                headers.push(("anthropic-version", anthropic::VERSION.to_owned()));
            }
            Driver::Chat | Driver::Responses => {
                if let Some(key) = key {
                    headers.push(("Authorization", format!("Bearer {key}")));
                }
            }
        }
        headers
    }
}

/// 请求里不从日志来的那几样。
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame<'a> {
    /// 模型名。
    pub model: &'a str,
    /// 系统提示；不带的是 `None`。
    pub system: Option<&'a str>,
    /// 工具说明：OpenAI Chat 的写法的原文（[`crate::prompt::TOOLS`]：`[{"type":"function","function":{…}},…]`），别的接口照它
    /// 换成自己的写法；不带工具的（摘要请求）是 `None`。
    pub tools: Option<&'a str>,
    /// 这一次用的思考强度（[`crate::models`] 照会话、配置定好的、这个模型有的那一档）；没有的不写。
    pub effort: Option<&'a str>,
    /// 输出上限（模型资料里的）；没有的照这种接口的规矩（Anthropic 一定要写，写保守值）。
    pub max_output: Option<u64>,
    /// 温度（配置里这个模型写的 `temperature`，[`crate::models::Facts::temperature`] 查过这个模型收得了）；没有的不写。
    /// Anthropic 开着思考（档位、`on`）的不写（[`temperature_of`]）。
    pub temperature: Option<f64>,
    /// 这个模型会思考（施工 PH-1）：模型资料里有思考档位（[`crate::models::Facts::levels`] 不空）。只有 Responses 认它：没定强度
    /// （或者是 `on`）时也要加密的思考（`include`），好原样回传；不发 `reasoning`，发给不会思考的模型会报错。另两种接口不认，
    /// 有没有都编出同样的字节。
    pub thinks: bool,
    /// 压缩留下的尾巴（CT-7a1，只有 Anthropic 认）：请求带上的日志行数（`seen`）不超过它的回答是压缩以前产生的，签名绑的前缀
    /// 已经换掉，思考块不回传。没有压缩的是 `None`。
    pub stale_upto: Option<u64>,
    /// 一个思考块都不回传（CT-7a1，只有 Anthropic 认）：签名对不上被拒以后再发的那一次、摘要请求截掉了最前面的消息的。
    pub drop_thinking: bool,
}

/// 温度写成一个顶层字段 `,"temperature":<数>`（同旧程序 `drivers.rs` 的 `write_temperature`）：数照 Rust 最短的十进制写法
/// （`0.5`、`1`）。没有的什么都不写。
///
/// # Errors
///
/// 写 `out` 出的错。
pub fn write_temperature(
    out: &mut dyn std::io::Write,
    temperature: Option<f64>,
) -> std::io::Result<()> {
    match temperature {
        Some(t) => write!(out, ",\"temperature\":{t}"),
        None => Ok(()),
    }
}

/// 这一次 Anthropic 的请求带不带温度（同旧程序 `anthropic/effort.rs` 的 `temperature`）：开着思考（档位、`on`）的只能用默认的
/// 温度，带了别的整个请求被拒，不带；没有思考强度、`off` 的照配置的带。
pub fn temperature_of(frame: &Frame<'_>) -> Option<f64> {
    match frame.effort {
        None | Some("off") => frame.temperature,
        Some(_) => None,
    }
}

/// 写图要的。
#[derive(Clone, Copy, Debug)]
pub struct Media<'a> {
    /// 这个模型看得了图：看不了的换成占位的那一句（[`media::omitted`]）。
    pub sees: bool,
    /// blob 存在哪（`<数据目录>/blobs`，[`media::blob_path`]）。
    pub blobs: &'a Path,
    /// 只数字节（先报长度）：图的 base64 照文件大小算，不读文件。
    pub counting: bool,
    /// OpenAI Chat 的 assistant 怎么写回思考（[`crate::models::Replay`]，照这一家的档案、目录；别的接口不看它）。
    pub replay: crate::models::Replay,
}

/// 请求里的一条，照先后。
#[derive(Clone, Copy, Debug)]
pub struct Item<'a> {
    /// 日志的一行（原文，`user`、`assistant`、`tool` 三种之一）；`None` 是只有 `before`、`after` 拼成的一条你说的话（压缩以后
    /// 头一条不是你说的话时，摘要那一块自己成一条）。
    pub line: Option<&'a [u8]>,
    /// 是你说的话的，并在前面的一段字（JSON 字符串的原文，带引号）：压缩的摘要那一块、环境说明。中间照 [`crate::record`] 的
    /// 拼法接换行。别的种类没有。
    pub before: Option<&'a [u8]>,
    /// 是你说的话的，并在后面的一段字（摘要请求的指令）。
    pub after: Option<&'a [u8]>,
}

/// 一次请求要写的几条：能走几遍，每遍交的一样。
pub trait Items {
    /// 照先后把每一条交给 `each`；`each` 出了错就停下交回它。
    fn each(&mut self, each: &mut dyn FnMut(Item<'_>) -> io::Result<()>) -> io::Result<()>;
}

/// 照 `driver` 写一整份请求体（OpenAI Chat 以外的两种；OpenAI Chat 的平常请求在 `turn/body.rs` 照记着的长度写）。
///
/// # Errors
///
/// 读日志、读 blob 出的错，写进 `out` 出的错；日志里有读不懂的记录。
pub fn write(
    driver: Driver,
    frame: &Frame<'_>,
    media: &Media<'_>,
    items: &mut dyn Items,
    out: &mut dyn Write,
) -> io::Result<()> {
    match driver {
        Driver::Anthropic => anthropic::write(frame, media, items, out),
        Driver::Responses => responses::write(frame, media, items, out),
        Driver::Chat => Err(io::Error::other(
            "OpenAI Chat 的请求照 turn/body.rs 写（每条记着的长度）",
        )),
    }
}

/// 流断在半段 JSON 上（读不懂的那一段是流完了才冲出来的，后面没有空行）：照可以再来的错报（同旧程序三种接口的 `decode.rs`：
/// `Retryable`）；给人看的那一句照 `resources/tui/text/*.json` 的 `why` 换。
pub(crate) const CUT_JSON: &str = "流断在半段 JSON 上";
/// 没说完连接就关了（同旧程序三种接口的 `ending_error`：`Retryable`）：`流断了：没等到 …` 开头。
pub(crate) const ENDED_EARLY: &str = "流断了：";

/// 读不懂的一段（原话同旧程序，截到 200 个字）：`cut` 的是流完了才冲出来的，算流断在半段 JSON 上（可以再来），别的是流里有一段
/// 不是 JSON（`bad_stream`，2026-11-28 帮手四十九：原来照「后面流就完了」认，空行结束了的一整段也算成了半段）。
pub(crate) fn unreadable(data: &str, cut: bool) -> String {
    let clip: String = data.chars().take(200).collect();
    match cut {
        true => format!("{CUT_JSON}：{clip}"),
        false => format!("流里有一段不是 JSON：{clip}"),
    }
}

/// 读回答的 SSE（三种接口的解码器都从这里拿）：上限照 `lm2_net::Sse` 的默认（一行、一个事件 16 MiB，一次回答 64 MiB）；测试可以用
/// 环境变量 `LITEMIYU_TEST_SSE_LIMIT`（字节）把两样都换小，不真发几十 MB。
pub(crate) fn sse(body: &mut dyn io::BufRead) -> lm2_net::Sse<'_> {
    static LIMIT: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let limit = LIMIT.get_or_init(|| {
        std::env::var("LITEMIYU_TEST_SSE_LIMIT")
            .ok()
            .and_then(|v| v.parse().ok())
    });
    let sse = lm2_net::Sse::new(body);
    match *limit {
        Some(n) => sse.limits(n, n as u64),
        None => sse,
    }
}

/// 流超了上限（[`broke`] 交出的那两句、[`over`] 交出的那一句）：同样的请求再发，对方照样回这么大的一条，不重试（同旧程序
/// `sse::overflow_error`，照「其他」那一类收）。
pub(crate) fn too_big(e: &str) -> bool {
    e.starts_with("流里一条事件超过")
        || e.starts_with("一次回答超过")
        || e.starts_with("一次回答的内容超过")
}

/// 一次回答里攒下的内容（正文、思考、工具调用的参数，字节）最多多少：8 MiB（CAP-1，2026-12-04 协调人定）。上限是为了上游出
/// 毛病（一直吐字不停）时内存有界：真模型一次最多输出约 0.5 MB 的字，8 MiB 是它的十几倍。[`lm2_net::TOTAL_LIMIT`]（线上的
/// 字节，连同每个事件的 JSON 外壳，真流里外壳是字的 17～20 倍）那一道照留，管外壳特别大、内容却很少的流。
pub const CONTENT_LIMIT: u64 = 8 * 1024 * 1024;

/// 数着交给界面的每一小段内容（[`crate::openai::Piece`] 里的字）：三种接口的解码器把 `on` 套上它，每读完一个事件问 [`over`]。
pub(crate) fn counted<'a>(
    on: &'a mut dyn FnMut(crate::openai::Piece<'_>),
    seen: &'a std::cell::Cell<u64>,
) -> impl FnMut(crate::openai::Piece<'_>) + 'a {
    move |piece| {
        let n = match &piece {
            crate::openai::Piece::Reasoning(t) | crate::openai::Piece::Text(t) => t.len(),
            crate::openai::Piece::CallArgs { text, .. } => text.len(),
            crate::openai::Piece::Call { .. } => 0,
        };
        seen.set(seen.get().saturating_add(n as u64));
        on(piece);
    }
}

/// 攒下的内容到了 `limit` 字节：交回停这一轮的原话（同「一次回答超过」那一路收，[`too_big`]）；没到的交 `None`。
pub(crate) fn over(seen: u64, limit: u64) -> Option<String> {
    (seen >= limit).then(|| {
        format!(
            "一次回答的内容超过 {} MiB，不再往下读",
            limit / (1024 * 1024)
        )
    })
}

/// 读流时出的错交给请求那一头的原话：一行、一个事件、一次回答超了上限的照 `lm2_net::Sse` 的原话（「流里一条事件超过 16 MiB，
/// 不再往下读」这类，同旧程序；清单戊 2），别的是「读回答时出错：…」。前一种不重试（[`too_big`]），后一种照「流坏了」分。
pub(crate) fn broke(e: &io::Error) -> String {
    if lm2_net::Sse::too_big(e) {
        e.to_string()
    } else {
        format!("读回答时出错：{e}")
    }
}

/// 没说完连接就关了：没等到 `finish` 说的那一格，也没等到 `done` 说的那一条（原话同旧程序）。
pub(crate) fn ended_early(finish: &str, done: &str) -> String {
    format!("{ENDED_EARLY}没等到 {finish}，也没等到 {done}")
}

#[cfg(test)]
mod tests_content;

#[cfg(test)]
mod tests_shapes;

#[cfg(test)]
mod tests_nulls;

#[cfg(test)]
pub(crate) mod tests_fitted;
