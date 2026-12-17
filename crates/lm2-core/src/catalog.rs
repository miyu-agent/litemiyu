//! 模型目录：models.dev 的 `api.json`（约 6.9 MB，压缩着约 0.7 MB）不整份读进
//! 内存、也不整份留在盘上（2026-12-01 帮手一百一十八照项目主人的设计改回来）。取的时候请求压缩、边下边解边流式读一遍，只把用得到
//! 的抽出来存进 `<缓存>/models/`：
//!
//! - `catalog-meta.json`（[`META`]）：从哪取的、什么时候、`ETag`、这一代（[`meta`]）。写了它这一代才算成了。
//! - `catalog-providers.tsv`（[`PROVIDERS`]）：目录里每一家一行（编号、包名、地址、显示名、放 key 的环境变量、几个模型），约 31 kB。
//!   认一家（[`recognize`]）、配置界面列每一家（[`vendors`]、[`listed`]）照它。
//! - `catalog-p-<编号>-<散列>.tsv`：配置里每一家认出的那一家的全部模型，一行一个（名字、规整过的名字、资料的紧凑 JSON），几 kB 到
//!   一百多 kB。第 2 层、`/model` 列模型（[`provider_models`]）、配置界面列一家的模型（[`models_of`]）照它。
//! - `catalog-answers.tsv`（[`ANSWERS_FILE`]）：配置里的模型在第 2 层对不上的，第 1、3、4 层的答案（这几层要看整个目录，只在取的
//!   那一遍里算得出）。
//!
//! 都是缓存，不刷盘；每个文件头一行记着代，对不上 `meta` 的当没有。查一个模型（[`lookup`]、[`status`]）只读这几样；本地答不了的
//! （没有这一家的资料、没有这个模型的答案）是「本地没有」（[`Status::Missing`]），由界面那一头决定什么时候去取（[`fetch`]、
//! [`want::Want`]）。取的流程、什么时候取、配置怎么读在 [`fetch`]、[`meta`]；一遍里怎么抽在 `take.rs`、`pick.rs`。

use std::io::BufRead;
use std::path::{Path, PathBuf};

use crate::price::Price;

mod entry;
mod fetch;
mod fetch_types;
mod format;
mod listing;
mod local;
mod matching;
mod meta;
mod pick;
mod store;
mod take;
mod vendors;
mod want;

pub use fetch::{Got, extract, fetch, fetch_with};
pub use fetch_types::{Fetched, Held, How, Unfetched};
pub use listing::{Choice, MIN_WINDOW, featured, listed, recommend};
pub use local::{Status, block_file, reading};
pub use matching::How as Recognition;
pub use meta::{
    CONNECT, EVERY, LIMIT, Meta, RETRY, RETRY_EMPTY, TIMEOUT, due, fetched_at, next_try,
    on_this_machine, settings, wants_catalog,
};
pub use store::upgrade;
pub use vendors::{Recognized, Vendor, models_known, models_of, recognize, vendors};
pub use want::{Asked, Asking, Want};

/// `meta` 的文件名（在 `<缓存>/models/` 下）。
pub const META: &str = "catalog-meta.json";

/// 每一家一行的清单。
pub const PROVIDERS: &str = "catalog-providers.tsv";

/// 第 1、3、4 层的答案。
pub const ANSWERS_FILE: &str = "catalog-answers.tsv";

/// 几个进程之间排队取目录的锁。
pub const LOCK: &str = "catalog.lock";

/// 一个模型的资料，照目录。价格是每一百万 token 的价（[`Price`]）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// 窗口：`limit.context` 和 `limit.input` 里小的那个；0 当没写。
    pub window: Option<u64>,
    /// 最大输出：`limit.output`；0 当没写。
    pub max_output: Option<u64>,
    /// 能收的输入（`modalities.input`）里认得的几种；没写的没有。
    pub inputs: Option<Inputs>,
    /// 能不能调工具（`tool_call`）。
    pub tool_call: Option<bool>,
    /// 思考强度的档位和开关（`reasoning_options`）。
    pub reasoning: Option<Reasoning>,
    /// 默认的一档：取了档位的那一项写了 `default` 的（规整过）。
    pub effort: Option<String>,
    /// AI SDK 的包名：模型自己的 `provider.npm`，没写的照那一家的 `npm`。
    pub npm: Option<String>,
    /// 那一家的地址（`api`）。
    pub api: Option<String>,
    /// 价格（`cost`）。第 3、4 层照字节序挑的那一家的不借，是空的（[`Matched::price`]）。
    pub price: Option<Price>,
    /// 显示名。
    pub name: Option<String>,
    /// 家族。
    pub family: Option<String>,
    /// `deprecated`、`beta` 这类。
    pub status: Option<String>,
    /// 能不能调温度：没写的当能调。
    pub temperature: Option<bool>,
    /// 发布日期，原样。
    pub release_date: Option<String>,
    /// 交错思考写回哪个字段（`interleaved` 写成 `{"field": …}` 的那个字段名）。
    pub interleaved: Option<String>,
    /// 对上的是目录里的哪一条、第几层。
    pub matched: Matched,
}

impl Info {
    /// 看得了图：能收的输入里有 `image`（测试用）。
    #[cfg(test)]
    pub fn sees_images(&self) -> bool {
        self.inputs.is_some_and(|inputs| inputs.has("image"))
    }
}

/// 对上的条目。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Matched {
    /// 目录里的供应商编号。
    pub provider: String,
    /// 目录里的模型名。
    pub model: String,
    /// 第几层对上的：1 手写指定，2 认出的那一家，3 一模一样的名字，4 最长的前缀。
    pub layer: u8,
    /// 价格借没借：第 3、4 层照字节序挑的不借。
    pub price: bool,
}

/// 思考强度：`effort` 的几档（`none`、`disabled` 读成 `off`，重复的只留第一个）、有没有开关（`toggle`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reasoning {
    pub levels: Vec<String>,
    pub toggle: bool,
}

/// 认得的几种输入，照这个先后。
const KINDS: [&str; 5] = ["text", "image", "pdf", "audio", "video"];

/// 一个模型能收的输入里认得的几种：`text`、`image`、`pdf`、`audio`、`video`，几个开关。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inputs(u8);

impl Inputs {
    /// 照写了的几种算，不认识的不理。
    pub fn of<'a>(written: impl IntoIterator<Item = &'a str>) -> Inputs {
        let mut bits = 0;
        for name in written {
            if let Some(at) = KINDS.iter().position(|kind| *kind == name) {
                bits |= 1 << at;
            }
        }
        Inputs(bits)
    }

    /// 能收 `kind` 这一种。
    pub fn has(self, kind: &str) -> bool {
        KINDS
            .iter()
            .position(|known| *known == kind)
            .is_some_and(|at| self.0 & (1 << at) != 0)
    }

    /// 能收的几种，照固定的先后。
    pub fn names(self) -> impl Iterator<Item = &'static str> {
        KINDS
            .iter()
            .enumerate()
            .filter(move |(at, _)| self.0 & (1 << at) != 0)
            .map(|(_, kind)| *kind)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// 查哪一个模型：配置里的供应商编号、模型名，供应商写的 `catalog`（目录里那一家的编号），模型写的 `catalog`
/// （`"<目录里的供应商>/<目录里的模型>"`），供应商的地址。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Query<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub provider_catalog: Option<&'a str>,
    pub model_catalog: Option<&'a str>,
    pub base_url: Option<&'a str>,
}

/// 查在用的模型（照旧程序的四层认）。本地没有目录、目录里没有、本地答不了的都交回 `None`（本地答不了的要不要去取，看
/// [`status`]）。
pub fn lookup(cache: &Path, q: &Query<'_>) -> Option<Info> {
    match status(cache, q) {
        Status::Known(info) => info,
        Status::Missing => None,
    }
}

/// 查一个模型：本地答得了的交回答案，答不了的是 [`Status::Missing`]。没人看着的应急模式照「目录里没有」办（不去取）。
pub fn status(cache: &Path, q: &Query<'_>) -> Status {
    if crate::rescue::on() && !crate::rescue::attended() {
        return Status::Known(None);
    }
    local::with(cache, |local| match local {
        Some(local) => local.lookup(q),
        None => Status::Missing,
    })
}

/// 照 `want` 要的，本地有没有缺的：没有目录、配好的哪一家认出的那一家没有资料、哪个模型答不了。
pub fn missing(cache: &Path, want: &Want) -> bool {
    local::with(cache, |local| {
        let Some(local) = local else {
            return true;
        };
        let lacks = want.providers.iter().any(|p| {
            local
                .recognize(&p.provider, p.base_url.as_deref(), p.catalog.as_deref())
                .is_some_and(|(row, _)| local.block(&row.id).is_none())
        });
        lacks
            || want
                .models
                .iter()
                .any(|m| local.lookup(&m.query()) == Status::Missing)
    })
}

/// 认出的那一家在目录里列了哪些模型，照名字的字节排（`/model` 在供应商报不出自己的列表时列它们）。认不出、没有目录、本地
/// 没有那一家的资料的是空的。
pub fn provider_models(cache: &Path, q: &Query<'_>) -> Vec<String> {
    provider_models_known(cache, q).unwrap_or_default()
}

/// 同 [`provider_models`]；本地答不了的（没有目录、认出的那一家没有资料）是 `None`。
pub fn provider_models_known(cache: &Path, q: &Query<'_>) -> Option<Vec<String>> {
    local::with(cache, |local| {
        let local = local?;
        let Some((row, _)) = local.recognize(q.provider, q.base_url, q.provider_catalog) else {
            return Some(Vec::new());
        };
        let block = local.block(&row.id)?;
        let mut names: Vec<String> = block.names().map(|(n, _)| n.to_owned()).collect();
        names.sort();
        names.dedup();
        Some(names)
    })
}

/// 这个模型能给的思考档位（旧 `effort::offered`）：`switchable` 是这一家能照开关关思考（档案写了开关）。目录有开关、能开关
/// 的多一档 `off`（在最前面），只有开关的是 `off`、`on`；没有的是空的。
pub fn levels(info: &Info, switchable: bool) -> Vec<String> {
    info.reasoning
        .as_ref()
        .and_then(|reasoning| entry::offered(reasoning, switchable))
        .unwrap_or_default()
}

/// 缓存里那一份目录是哪一代（没有的没有）：会话照它看目录换没换（换了下一轮重算窗口、价格）。304 不换代。
pub fn generation(cache: &Path) -> Option<u64> {
    Meta::read(&dir(cache)).map(|meta| meta.generation)
}

/// 不联网，把一份目录的正文（不压缩的 JSON）照 `want` 抽、写进缓存 `cache`，同取到以后的那一段一模一样（测试、量尺备缓存用，
/// 盘上留下的和真取一次一样）。
///
/// # Errors
///
/// 读不懂、一家都没有、写不进。
pub fn take_in(
    cache: &Path,
    source: &str,
    body: &mut dyn BufRead,
    want: &Want,
) -> Result<Got, Unfetched> {
    let taken = take::pass(&mut lm2_json::Reader::new(body), want)
        .map_err(|e| Unfetched::NotCatalog(format!("catalog not readable: {e}")))?;
    if taken.rows.is_empty() {
        return Err(Unfetched::NotCatalog("catalog has no providers".to_owned()));
    }
    let blocks: Vec<store::Written<'_>> = taken
        .blocks
        .iter()
        .map(|b| store::Written {
            id: &b.id,
            npm: &b.npm,
            api: &b.api,
            models: &b.models,
        })
        .collect();
    store::write(
        &dir(cache),
        &taken.rows,
        &blocks,
        &taken.answers,
        source,
        None,
    )
    .map_err(|e| Unfetched::Write(e.to_string()))?;
    Ok(Got {
        fetched: Some(Fetched::Replaced),
        held: None,
        extra: taken.extra,
    })
}

/// 缓存目录 `cache` 下的模型目录的那一处（`<缓存>/models`）。
pub fn dir(cache: &Path) -> PathBuf {
    cache.join("models")
}

#[cfg(test)]
mod oracle;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_disk;

#[cfg(test)]
mod tests_fetch;

#[cfg(test)]
mod tests_get;

#[cfg(test)]
mod tests_lookup;

#[cfg(test)]
mod tests_oracle;

#[cfg(test)]
mod tests_server;

#[cfg(test)]
mod tests_skim;
