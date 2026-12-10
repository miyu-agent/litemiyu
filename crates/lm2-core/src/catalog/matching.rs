//! 四层认模型（照 litemiyu `models/matching.rs`）：一家配好的供应商的一个模型，照先后对到目录里的一个条目，对上就停。
//!
//! 1. 手写指定：模型写了 `catalog = "cp/cm"` 的就是它；目录里没有的不往下猜。
//! 2. 供应商对上（[`recognize`]：手写的 `catalog`、编号、去掉分隔的编号、地址），在那一家里找一模一样的、规整以后一样的
//!    （[`second`]）。
//! 3. 整个目录里名字一模一样的。
//! 4. 规整以后取最长的前缀（在 `-` 处断开）；只有一段、没有数字的通用名只在正好相等时算。
//!
//! 第 3、4 层几家同名的：先取第 2 层认出的那一家，再取原厂（[`Vendors`]），都没有的取编号照字节排第一的，价格不借。
//!
//! 第 1、3、4 层要看整个目录，只在取目录的那一遍里流式地做（`take.rs`、`pick.rs`），答案存进缓存；第 2 层在认出的那一家的资料里
//! 做（取的那一遍和查的时候都照 [`second`]）。认一家照目录里每一家的清单（`local.rs`）。

use super::Info;

/// 规整一个模型名：取最后一个 `/` 后面的；转成小写；空格、`_`、`.`、`-` 连成的一串换成一个 `-`；去掉头尾的 `-`。
pub(super) fn normalize(name: &str) -> String {
    let last = name.rsplit('/').next().unwrap_or(name);
    let mut out = String::with_capacity(last.len());
    let mut gap = false;
    for c in last.chars() {
        if matches!(c, ' ' | '_' | '.' | '-') {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() {
            out.push('-');
        }
        gap = false;
        out.extend(c.to_lowercase());
    }
    out
}

/// 去掉 `-`、`_`、`.`、空格，转成小写。
pub(super) fn squeezed(id: &str) -> String {
    id.chars()
        .filter(|c| !matches!(c, '-' | '_' | '.' | ' '))
        .flat_map(char::to_lowercase)
        .collect()
}

/// 地址比较的写法：去掉末尾的 `/`，再去掉末尾的 `/v1`，协议和主机名转成小写。
pub(super) fn address(url: &str) -> String {
    let url = url.trim_end_matches('/');
    let url = url.strip_suffix("/v1").unwrap_or(url);
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    format!(
        "{}://{}{path}",
        scheme.to_ascii_lowercase(),
        host.to_ascii_lowercase()
    )
}

/// 认原厂的表（`resources/models/vendors.toml`）：家族的第一段 → 原厂在目录里的几个编号，照先后。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Vendors(pub(super) Vec<(String, Vec<String>)>);

pub(super) const VENDORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/models/vendors.toml"
));

impl Vendors {
    /// 出厂的那张表。读不了（不会：测试守着）的当空的。
    pub(super) fn shipped() -> Vendors {
        Vendors::parse(VENDORS).unwrap_or_default()
    }

    /// 读表：每一项是「名字 = [编号, …]」。
    pub(super) fn parse(text: &str) -> Result<Vendors, String> {
        let bad = |why: &str| format!("models/vendors.toml not readable: {why}");
        let doc = crate::toml::parse(text).map_err(|e| bad(&e.to_string()))?;
        let mut out = Vec::new();
        for (path, value) in doc.entries {
            let [name] = path.as_slice() else {
                return Err(bad("not a flat table"));
            };
            let crate::toml::Value::Array(ids) = value else {
                return Err(bad("not a list"));
            };
            let ids = ids
                .into_iter()
                .map(|id| match id {
                    crate::toml::Value::Str(s) => Ok(s),
                    _ => Err(bad("not a list of strings")),
                })
                .collect::<Result<Vec<_>, _>>()?;
            out.push((name.clone(), ids));
        }
        Ok(Vendors(out))
    }

    /// 这个条目落在表的哪一行：`family`（没有的用模型名）规整以后的第一段，去掉末尾的数字，同名的取第一行。
    pub(super) fn row(&self, family: Option<&str>, model: &str) -> Option<usize> {
        let normalized = normalize(family.unwrap_or(model));
        let first = normalized.split('-').next().unwrap_or_default();
        let stem = first.trim_end_matches(|c: char| c.is_ascii_digit());
        self.0.iter().position(|(name, _)| name == stem)
    }

    /// 这个条目的原厂：[`Vendors::row`] 那一行的编号。
    #[cfg(test)]
    pub(super) fn of(&self, family: Option<&str>, model: &str) -> &[String] {
        self.row(family, model)
            .map_or(&[], |row| self.0[row].1.as_slice())
    }
}

/// 供应商是怎么认出来的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// 手写的 `catalog`。
    Config,
    /// 编号一样（不分大小写）。
    Id,
    /// 去掉分隔以后一样。
    SimilarId,
    /// 地址一样。
    Url,
}

/// 认一家时比的那几样：配好的一家的编号、地址、手写的 `catalog`。
pub(super) struct Asked<'a> {
    pub id: &'a str,
    pub similar: String,
    pub at: Option<String>,
    pub written: Option<&'a str>,
}

impl<'a> Asked<'a> {
    pub(super) fn new(id: &'a str, base_url: Option<&str>, written: Option<&'a str>) -> Asked<'a> {
        Asked {
            id,
            similar: squeezed(id),
            at: base_url.map(address),
            written,
        }
    }

    /// 目录里编号 `pid`、规整过的地址 `paddr`（没写的是空的）的这一家对得上哪几种认法（0 手写、1 编号、2 去掉分隔、3 地址）。
    pub(super) fn slots(&self, pid: &str, paddr: &str) -> [bool; 4] {
        if let Some(written) = self.written {
            return [pid == written, false, false, false];
        }
        [
            false,
            pid.eq_ignore_ascii_case(self.id),
            // 同 `squeezed(pid) == self.similar`，不为每一家分配一串字（`/model` 一次开框要认几百次）。
            pid.chars()
                .filter(|c| !matches!(c, '-' | '_' | '.' | ' '))
                .flat_map(char::to_lowercase)
                .eq(self.similar.chars()),
            !paddr.is_empty() && self.at.as_deref() == Some(paddr),
        ]
    }
}

/// 四种认法的名次。
pub(super) const HOWS: [How; 4] = [How::Config, How::Id, How::SimilarId, How::Url];

/// 认一家配好的供应商：照 `providers`（目录里每一家的编号、规整过的地址，照目录的先后）认。先对上的算：手写的（目录里没有的
/// 当认不出，不往下认）、编号一样、去掉 `-`、`_`、`.`、空格以后一样、地址一样（去掉末尾的 `/`、`/v1`，协议和主机名不分
/// 大小写）。几家都对上的取编号照字节排第一的。交回那一家在 `providers` 里的位置和怎么认出来的。
pub(super) fn recognize<'p>(
    providers: impl Iterator<Item = (&'p str, &'p str)>,
    asked: &Asked<'_>,
) -> Option<(usize, How)> {
    let mut best: [Option<(usize, &str)>; 4] = Default::default();
    for (at, (pid, paddr)) in providers.enumerate() {
        for (slot, hit) in asked.slots(pid, paddr).into_iter().enumerate() {
            if hit && best[slot].is_none_or(|(_, kept)| pid < kept) {
                best[slot] = Some((at, pid));
            }
        }
    }
    best.into_iter()
        .enumerate()
        .find_map(|(slot, kept)| kept.map(|(at, _)| (at, HOWS[slot])))
}

/// 规整以后的名字本身，和它在每个 `-` 处断开的前缀，从长到短；只有一段、没有数字的通用名只留正好是它本身的。
pub(super) fn prefixes(normalized: &str) -> Vec<&str> {
    std::iter::once(normalized)
        .chain(
            normalized
                .rmatch_indices('-')
                .map(|(at, _)| &normalized[..at])
                .filter(|prefix| !prefix.is_empty()),
        )
        .filter(|prefix| {
            let generic = !prefix.contains('-') && !prefix.chars().any(|c| c.is_ascii_digit());
            !generic || *prefix == normalized
        })
        .collect()
}

/// 第 2 层：认出的那一家的模型（`names` 照目录的先后，同一个名字写了几遍的都在）里，一模一样的（后写的算）、不然规整以后
/// 一样的（名字照字节排最小的，一样小的先写的算）。交回它在 `names` 里的位置。
pub(super) fn second<'n>(
    names: impl Iterator<Item = (&'n str, &'n str)>,
    model: &str,
) -> Option<usize> {
    let normalized = normalize(model);
    let (mut same, mut similar): (Option<usize>, Option<(usize, &str)>) = (None, None);
    for (at, (name, normal)) in names.enumerate() {
        if name == model {
            same = Some(at);
        } else if normal == normalized && similar.is_none_or(|(_, s)| name < s) {
            similar = Some((at, name));
        }
    }
    same.or(similar.map(|(at, _)| at))
}

/// 对上的一条：目录里哪一家、哪个模型、第几层、借不借价格，连同那一条的资料和那一家的包名、地址。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Hit {
    pub provider: String,
    pub model: String,
    pub layer: u8,
    pub price: bool,
    pub info: Info,
    pub npm: String,
    pub api: String,
}

impl Hit {
    /// 交出去的资料：模型没写包名的照那一家的，地址照那一家的，价格不借的去掉，记下对上的是哪一条。
    pub(super) fn into_info(self) -> Info {
        let mut info = self.info;
        info.npm = info.npm.or(Some(self.npm).filter(|s| !s.is_empty()));
        info.api = Some(self.api).filter(|s| !s.is_empty());
        if !self.price {
            info.price = None;
        }
        info.matched = super::Matched {
            provider: self.provider,
            model: self.model,
            layer: self.layer,
            price: self.price,
        };
        info
    }
}

#[cfg(test)]
#[path = "tests_matching.rs"]
mod tests;
