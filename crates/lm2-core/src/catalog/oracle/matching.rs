//! 旧的四层认模型（2026-12-01 以前 `catalog/matching.rs` 原样搬来，照名字索引查，只给对拍用）。

use std::io;
use std::path::Path;

#[allow(unused_imports)]
use super::super::matching::How;
use super::index::{self, Model, Provider};

/// 规整一个模型名：取最后一个 `/` 后面的；转成小写；空格、`_`、`.`、`-` 连成的一串换成一个 `-`；去掉头尾的 `-`。
pub(in crate::catalog) fn normalize(name: &str) -> String {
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
pub(in crate::catalog) fn squeezed(id: &str) -> String {
    id.chars()
        .filter(|c| !matches!(c, '-' | '_' | '.' | ' '))
        .flat_map(char::to_lowercase)
        .collect()
}

/// 地址比较的写法：去掉末尾的 `/`，再去掉末尾的 `/v1`，协议和主机名转成小写。
pub(in crate::catalog) fn address(url: &str) -> String {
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
pub(in crate::catalog) struct Vendors(Vec<(String, Vec<String>)>);

const VENDORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/models/vendors.toml"
));

impl Vendors {
    /// 出厂的那张表。读不了（不会：测试守着）的当空的。
    pub(in crate::catalog) fn shipped() -> Vendors {
        Vendors::parse(VENDORS).unwrap_or_default()
    }

    /// 读表：每一项是「名字 = [编号, …]」。
    pub(in crate::catalog) fn parse(text: &str) -> Result<Vendors, String> {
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

    /// 这个条目的原厂：`family`（没有的用模型名）规整以后的第一段，去掉末尾的数字，查表。
    pub(in crate::catalog) fn of(&self, family: Option<&str>, model: &str) -> &[String] {
        let normalized = normalize(family.unwrap_or(model));
        let first = normalized.split('-').next().unwrap_or_default();
        let stem = first.trim_end_matches(|c: char| c.is_ascii_digit());
        self.0
            .iter()
            .find(|(name, _)| name == stem)
            .map_or(&[], |(_, ids)| ids.as_slice())
    }
}

/// 一家配好的供应商在目录里是哪一家，和那一家的几格。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::catalog) struct Recognized {
    pub provider: String,
    pub how: How,
    pub npm: String,
    pub api: String,
}

/// 认一家配好的供应商：编号 `id`、地址 `base_url`、手写的 `catalog`（`written`）。先对上的算：手写的（目录里没有的当认
/// 不出，不往下认）、编号一样、去掉 `-`、`_`、`.`、空格以后一样、地址一样（去掉末尾的 `/`、`/v1`，协议和主机名不分
/// 大小写）。几家都对上的取编号照字节排第一的。
pub(in crate::catalog) fn recognize(
    index: &Path,
    id: &str,
    base_url: Option<&str>,
    written: Option<&str>,
) -> io::Result<Option<Recognized>> {
    let similar = squeezed(id);
    let at = base_url.map(address);
    // 每一种认法各留编号最小的一家。
    let mut best: [Option<Recognized>; 4] = Default::default();
    let mut keep = |slot: usize, how: How, p: &Provider<'_>| {
        let better = best[slot]
            .as_ref()
            .is_none_or(|kept| p.id < kept.provider.as_str());
        if better {
            best[slot] = Some(Recognized {
                provider: p.id.to_owned(),
                how,
                npm: p.npm.to_owned(),
                api: p.api.to_owned(),
            });
        }
    };
    index::scan(
        index,
        &mut |p| {
            if let Some(written) = written {
                if p.id == written {
                    keep(0, How::Config, p);
                }
                return;
            }
            if p.id.eq_ignore_ascii_case(id) {
                keep(1, How::Id, p);
            }
            if p.squeezed == similar {
                keep(2, How::SimilarId, p);
            }
            if !p.address.is_empty() && at.as_deref() == Some(p.address) {
                keep(3, How::Url, p);
            }
        },
        &mut |_| {},
    )?;
    Ok(best.into_iter().flatten().next())
}

/// 对上的条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::catalog) struct Hit {
    pub provider: String,
    pub model: String,
    /// 第几层对上的：1 到 4。
    pub layer: u8,
    /// 价格借不借：第 1、2 层借；第 3、4 层是认出的那一家、原厂的借，照字节序挑的不借。
    pub price: bool,
    /// 那一条在原文里从第几个字节起、多长。
    pub start: u64,
    pub len: u64,
    /// 那一家的包名、地址（索引里没写的是空的）。
    pub npm: String,
    pub api: String,
}

/// 对目录的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::catalog) enum Found {
    Matched(Hit),
    /// 手写指定的条目目录里没有：不往下猜。
    Missing(String),
    Nothing,
}

/// 一个候选：索引里的一行拷出来。
#[derive(Debug, Clone)]
struct Seen {
    provider: String,
    model: String,
    family: String,
    start: u64,
    len: u64,
    npm: String,
    api: String,
}

impl Seen {
    /// 模型 `m`，它那一家的包名、地址是 `home`。
    fn of(m: &Model<'_>, home: &(String, String)) -> Seen {
        Seen {
            provider: m.provider.to_owned(),
            model: m.name.to_owned(),
            family: m.family.to_owned(),
            start: m.start,
            len: m.len,
            npm: home.0.clone(),
            api: home.1.clone(),
        }
    }

    fn hit(&self, layer: u8, price: bool) -> Hit {
        Hit {
            provider: self.provider.clone(),
            model: self.model.clone(),
            layer,
            price,
            start: self.start,
            len: self.len,
            npm: self.npm.clone(),
            api: self.api.clone(),
        }
    }
}

/// 规整以后的名字本身，和它在每个 `-` 处断开的前缀，从长到短；只有一段、没有数字的通用名只留正好是它本身的。
fn prefixes(normalized: &str) -> Vec<&str> {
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

/// 照四层对一个模型：`recognized` 是这家在目录里是哪一家（[`recognize`]），`model` 是模型名，`written` 是模型手写的
/// `catalog`。
pub(in crate::catalog) fn find(
    index: &Path,
    vendors: &Vendors,
    recognized: Option<&str>,
    model: &str,
    written: Option<&str>,
) -> io::Result<Found> {
    let wanted = written.map(|w| w.split_once('/'));
    let normalized = normalize(model);
    let prefixes = prefixes(&normalized);
    let mut chosen: Option<Seen> = None;
    let (mut same, mut similar): (Option<Seen>, Option<Seen>) = (None, None);
    let (mut named, mut prefixed): (Vec<Seen>, Vec<(usize, Seen)>) = (Vec::new(), Vec::new());
    // 正在过的那一家的包名、地址：索引里一家的模型跟在它那一行后面。
    let home = std::cell::RefCell::new((String::new(), String::new()));
    index::scan(
        index,
        &mut |p| {
            let mut home = home.borrow_mut();
            home.0.clear();
            home.0.push_str(p.npm);
            home.1.clear();
            home.1.push_str(p.api);
        },
        &mut |m| {
            let home = &*home.borrow();
            if let Some(wanted) = wanted {
                if wanted == Some((m.provider, m.name)) {
                    chosen = Some(Seen::of(m, home));
                }
                return;
            }
            if Some(m.provider) == recognized {
                if m.name == model {
                    same = Some(Seen::of(m, home));
                } else if m.normalized == normalized
                    && similar.as_ref().is_none_or(|s| m.name < s.model.as_str())
                {
                    similar = Some(Seen::of(m, home));
                }
            }
            if m.name == model {
                named.push(Seen::of(m, home));
            }
            if let Some(at) = prefixes.iter().position(|p| *p == m.normalized) {
                prefixed.push((at, Seen::of(m, home)));
            }
        },
    )?;
    if let Some(written) = written {
        return Ok(match chosen {
            Some(seen) => Found::Matched(seen.hit(1, true)),
            None => Found::Missing(written.to_owned()),
        });
    }
    if let Some(seen) = same.or(similar) {
        return Ok(Found::Matched(seen.hit(2, true)));
    }
    if !named.is_empty() {
        return Ok(Found::Matched(pick(vendors, recognized, named, 3)));
    }
    let Some(longest) = prefixed.iter().map(|(at, _)| *at).min() else {
        return Ok(Found::Nothing);
    };
    let entries = prefixed
        .into_iter()
        .filter(|(at, _)| *at == longest)
        .map(|(_, seen)| seen)
        .collect();
    Ok(Found::Matched(pick(vendors, recognized, entries, 4)))
}

/// 几家同名挑哪家：认出的那一家；原厂（照条目照字节排的先后，取各自的原厂，第一个列了它的）；都没有的取第一个，价格
/// 不借。`entries` 不是空的；同一家同一个名字写了两遍的留后写的（同旧程序读进表时后写的盖掉先写的）。
fn pick(vendors: &Vendors, recognized: Option<&str>, mut entries: Vec<Seen>, layer: u8) -> Hit {
    entries.reverse();
    entries.sort_by(|a, b| (&a.provider, &a.model).cmp(&(&b.provider, &b.model)));
    entries.dedup_by(|later, kept| later.provider == kept.provider && later.model == kept.model);
    if let Some(seen) = entries
        .iter()
        .find(|seen| Some(seen.provider.as_str()) == recognized)
    {
        return seen.hit(layer, true);
    }
    let vendor = entries
        .iter()
        .flat_map(|seen| {
            let family = Some(seen.family.as_str()).filter(|f| !f.is_empty());
            vendors.of(family, &seen.model)
        })
        .find_map(|vendor| entries.iter().find(|seen| seen.provider == *vendor));
    match vendor {
        Some(seen) => seen.hit(layer, true),
        None => entries[0].hit(layer, false),
    }
}

/// 认出的那一家在目录里列了哪些模型，照名字的字节排，不重复。
pub(in crate::catalog) fn listed(index: &Path, provider: &str) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    index::scan(index, &mut |_| {}, &mut |m| {
        if m.provider == provider {
            out.push(m.name.to_owned());
        }
    })?;
    out.sort();
    out.dedup();
    Ok(out)
}
