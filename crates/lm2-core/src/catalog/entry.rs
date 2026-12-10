//! 读一个模型、一家供应商的几格（照 litemiyu `models/catalog.rs` 的 `RawProvider`、`RawModel`、`catalog/price.rs` 的 `RawCost`）：
//! 只读用得上的格，不认识的格跳过。用得上的格类型不对的（数是负的、该是字的写了数），这个模型（这一家）算坏的，读的一方
//! 跳过它；读法照样把这个值读完，后面的照常读。只有不是合法的 JSON 才是错。
//!
//! 写法照旧程序用 serde 读出来的样子：`null` 当没写；`env`、`tiers`、`values` 这几格写了 `null` 算坏（旧的是没有 `Option`
//! 的 `Vec`）；分档的 `tier`、思考强度的 `type` 是必有的。

use std::cell::Cell;

use lm2_json::{Error, Reader, Token};

use super::{Info, Inputs, Reasoning};
use crate::price::{Price, Rates, Tier, USD};

/// 下一个值：`null` 吃掉交回 `false`；是对象的逐个键交给 `each`，交回 `true`；别的记坏、跳过，交回 `false`。
pub(super) fn object<'a>(
    r: &mut Reader<'a>,
    bad: &Cell<bool>,
    each: &mut dyn FnMut(&str, &mut Reader<'a>) -> Result<(), Error>,
) -> Result<bool, Error> {
    match r.peek()? {
        Some(Token::Null) => r.next().map(|_| false),
        Some(Token::BeginObject) => r.object(each).map(|()| true),
        _ => {
            bad.set(true);
            r.skip().map(|()| false)
        }
    }
}

/// 下一个值是一串：`null` 吃掉交回 `false`；是数组的逐个交给 `each`，交回 `true`；别的记坏、跳过。
pub(super) fn array<'a>(
    r: &mut Reader<'a>,
    bad: &Cell<bool>,
    each: &mut dyn FnMut(&mut Reader<'a>) -> Result<(), Error>,
) -> Result<bool, Error> {
    match r.peek()? {
        Some(Token::Null) => r.next().map(|_| false),
        Some(Token::BeginArray) => r.array(each).map(|()| true),
        _ => {
            bad.set(true);
            r.skip().map(|()| false)
        }
    }
}

/// 一段字：`null` 是没有；不是字的记坏。
pub(super) fn text(r: &mut Reader<'_>, bad: &Cell<bool>) -> Result<Option<String>, Error> {
    match r.peek()? {
        Some(Token::Null) => r.next().map(|_| None),
        Some(Token::Str) => r.string().map(Some),
        _ => {
            bad.set(true);
            r.skip().map(|()| None)
        }
    }
}

/// 一串字（每个都得是字）：`null` 是没有。
pub(super) fn texts(r: &mut Reader<'_>, bad: &Cell<bool>) -> Result<Option<Vec<String>>, Error> {
    let mut out = Vec::new();
    let present = array(r, bad, &mut |r| {
        if let Some(t) = text(r, bad)? {
            out.push(t);
        } else {
            bad.set(true);
        }
        Ok(())
    })?;
    Ok(present.then_some(out))
}

/// 同 [`text`]，只是 `skim` 的不解码：是字的照样核对、跳过，交回一段空的字（建索引用不上这几格，只要知道坏没坏）。
fn word(r: &mut Reader<'_>, bad: &Cell<bool>, skim: bool) -> Result<Option<String>, Error> {
    if !skim {
        return text(r, bad);
    }
    match r.peek()? {
        Some(Token::Null) => r.next().map(|_| None),
        Some(Token::Str) => r.skip().map(|()| Some(String::new())),
        _ => {
            bad.set(true);
            r.skip().map(|()| None)
        }
    }
}

/// 同 [`texts`]，`skim` 的每个字照 [`word`] 只核对、不解码。
fn words(r: &mut Reader<'_>, bad: &Cell<bool>, skim: bool) -> Result<Option<Vec<String>>, Error> {
    if !skim {
        return texts(r, bad);
    }
    let present = array(r, bad, &mut |r| {
        if word(r, bad, true)?.is_none() {
            bad.set(true);
        }
        Ok(())
    })?;
    Ok(present.then(Vec::new))
}

/// 非负整数：`null` 是没有；负的、带小数点的、不是数的记坏。
fn whole(r: &mut Reader<'_>, bad: &Cell<bool>) -> Result<Option<u64>, Error> {
    match r.peek()? {
        Some(Token::Null) => r.next().map(|_| None),
        Some(Token::Number) => match r.u64() {
            Ok(v) => Ok(Some(v)),
            Err(Error::Type { .. }) => {
                bad.set(true);
                Ok(None)
            }
            Err(e) => Err(e),
        },
        _ => {
            bad.set(true);
            r.skip().map(|()| None)
        }
    }
}

/// 一个数：`null` 是没有；不是数的记坏。
fn number(r: &mut Reader<'_>, bad: &Cell<bool>) -> Result<Option<f64>, Error> {
    match r.peek()? {
        Some(Token::Null) => r.next().map(|_| None),
        Some(Token::Number) => match r.f64() {
            Ok(v) => Ok(Some(v)),
            Err(Error::Type { .. }) => {
                bad.set(true);
                Ok(None)
            }
            Err(e) => Err(e),
        },
        _ => {
            bad.set(true);
            r.skip().map(|()| None)
        }
    }
}

/// 开关：`null` 是没有；不是布尔的记坏。
fn flag(r: &mut Reader<'_>, bad: &Cell<bool>) -> Result<Option<bool>, Error> {
    match r.peek()? {
        Some(Token::Null) => r.next().map(|_| None),
        Some(Token::True | Token::False) => r.bool().map(Some),
        _ => {
            bad.set(true);
            r.skip().map(|()| None)
        }
    }
}

/// 有控制字符（`char::is_control`：换行、`ESC`、C1 这些）：目录是从网上取来的外来数据，编号、模型名里有它的跳过。
pub(super) fn controlled(text: &str) -> bool {
    text.chars().any(char::is_control)
}

/// 去掉控制字符：给人看的字（显示名、地址这些）画到终端上，控制字符能改屏幕。去掉以后是空的当没写。
pub(super) fn clean(text: String) -> Option<String> {
    let text = if controlled(&text) {
        text.chars().filter(|c| !c.is_control()).collect()
    } else {
        text
    };
    (!text.is_empty()).then_some(text)
}

/// 读一个模型的格。坏了的（见模块的说明）交回 `None`，值照样读完。`npm` 是模型自己的 `provider.npm`，没写的由读的一方
/// 照那一家的补。
///
/// `skim` 是建索引用的（[`super::index::build`]，2026-11-28 帮手六十六）：索引只记家族，别的格只要知道坏没坏。这时除了
/// `family` 以外的字只核对、不解码（[`word`]），交回的 `Info` 里只有 `family` 作数；坏没坏和不 `skim` 时一样。
pub(super) fn model(r: &mut Reader<'_>, skim: bool) -> Result<Option<Info>, Error> {
    if r.peek()? != Some(Token::BeginObject) {
        r.skip()?;
        return Ok(None);
    }
    let bad = Cell::new(false);
    let mut info = Info::default();
    let (mut context, mut input, mut output) = (None, None, None);
    r.object(&mut |k, r| {
        match k {
            "name" => info.name = word(r, &bad, skim)?.and_then(clean),
            "family" => info.family = text(r, &bad)?.and_then(clean),
            "status" => info.status = word(r, &bad, skim)?.and_then(clean),
            "release_date" => info.release_date = word(r, &bad, skim)?.and_then(clean),
            "tool_call" => info.tool_call = flag(r, &bad)?,
            "temperature" => info.temperature = flag(r, &bad)?,
            "modalities" => {
                object(r, &bad, &mut |k, r| {
                    if k == "input" {
                        let names = words(r, &bad, skim)?;
                        info.inputs = names.map(|n| Inputs::of(n.iter().map(String::as_str)));
                        Ok(())
                    } else {
                        r.skip()
                    }
                })?;
            }
            "limit" => {
                object(r, &bad, &mut |k, r| {
                    match k {
                        "context" => context = whole(r, &bad)?,
                        "input" => input = whole(r, &bad)?,
                        "output" => output = whole(r, &bad)?,
                        _ => r.skip()?,
                    }
                    Ok(())
                })?;
            }
            "cost" => info.price = cost(r, &bad, skim)?,
            "reasoning_options" => (info.reasoning, info.effort) = reasoning(r, &bad, skim)?,
            "provider" => {
                object(r, &bad, &mut |k, r| {
                    if k == "npm" {
                        info.npm = word(r, &bad, skim)?.and_then(clean);
                        Ok(())
                    } else {
                        r.skip()
                    }
                })?;
            }
            // 不管写的是什么都不算坏：`skim` 的整个跳过。
            "interleaved" if skim => r.skip()?,
            "interleaved" => info.interleaved = interleaved(r)?,
            _ => r.skip()?,
        }
        Ok(())
    })?;
    info.window = match (context, input) {
        (Some(c), Some(i)) => Some(c.min(i)),
        (c, i) => c.or(i),
    }
    .filter(|w| *w > 0);
    info.max_output = output.filter(|o| *o > 0);
    Ok((!bad.get()).then_some(info))
}

/// `interleaved` 写成 `{"field": …}` 的那个字段名；`true` 和别的写法当没写，不算坏。
fn interleaved(r: &mut Reader<'_>) -> Result<Option<String>, Error> {
    if r.peek()? != Some(Token::BeginObject) {
        return r.skip().map(|()| None);
    }
    let mut field = None;
    r.object(&mut |k, r| {
        if k == "field" && r.peek()? == Some(Token::Str) {
            field = clean(r.string()?);
            Ok(())
        } else {
            r.skip()
        }
    })?;
    Ok(field)
}

/// 四项的价，交给 `each` 认不了的键。
fn rate<'a>(
    k: &str,
    r: &mut Reader<'a>,
    rates: &mut Rates,
    bad: &Cell<bool>,
) -> Result<bool, Error> {
    let slot = match k {
        "input" => &mut rates.input,
        "output" => &mut rates.output,
        "cache_read" => &mut rates.cache_read,
        "cache_write" => &mut rates.cache_write,
        _ => return Ok(false),
    };
    *slot = number(r, bad)?;
    Ok(true)
}

/// 目录里的 `cost`：美元。分档只认 `context`（按上下文），别的档不理。
fn cost(r: &mut Reader<'_>, bad: &Cell<bool>, skim: bool) -> Result<Option<Price>, Error> {
    let mut price = Price::of(Rates::default(), USD);
    let present = object(r, bad, &mut |k, r| {
        if rate(k, r, &mut price.rates, bad)? {
            return Ok(());
        }
        match k {
            "reasoning" => price.reasoning = number(r, bad)?,
            "context_over_200k" => {
                let mut over = Rates::default();
                if object(r, bad, &mut |k, r| {
                    if rate(k, r, &mut over, bad)? {
                        Ok(())
                    } else {
                        r.skip()
                    }
                })? {
                    price.over_200k = Some(over);
                }
            }
            "tiers" => {
                if r.peek()? == Some(Token::Null) {
                    bad.set(true);
                }
                array(r, bad, &mut |r| {
                    let mut rates = Rates::default();
                    let (mut kind, mut size) = (None, None);
                    let present = object(r, bad, &mut |k, r| {
                        if rate(k, r, &mut rates, bad)? {
                            return Ok(());
                        }
                        if k != "tier" {
                            return r.skip();
                        }
                        let tier = object(r, bad, &mut |k, r| {
                            match k {
                                "type" => kind = word(r, bad, skim)?,
                                "size" => size = whole(r, bad)?,
                                _ => r.skip()?,
                            }
                            Ok(())
                        })?;
                        if !tier {
                            bad.set(true);
                        }
                        Ok(())
                    })?;
                    match (present, kind, size) {
                        (false, ..) => bad.set(true),
                        (true, Some(kind), Some(size)) => {
                            if kind == "context" {
                                price.tiers.push(Tier { size, rates });
                            }
                        }
                        _ => bad.set(true),
                    }
                    Ok(())
                })?;
            }
            _ => r.skip()?,
        }
        Ok(())
    })?;
    Ok(present.then_some(price))
}

/// `reasoning_options`：第一个不空的 `effort` 的几档（规整过）、有没有 `toggle`；两样都没有的（只有 `budget_tokens` 的也是）
/// 没有。几级里写了 `null` 的不算一级。默认的一档照取了档位的那一项的 `default`（旧程序不读这一格；不是字的不理）。
fn reasoning(
    r: &mut Reader<'_>,
    bad: &Cell<bool>,
    skim: bool,
) -> Result<(Option<Reasoning>, Option<String>), Error> {
    let mut levels: Vec<String> = Vec::new();
    let mut default = None;
    let mut toggle = false;
    array(r, bad, &mut |r| {
        let (mut kind, mut values, mut chosen) = (None, Vec::new(), None);
        let present = object(r, bad, &mut |k, r| {
            match k {
                "type" => kind = word(r, bad, skim)?,
                "values" => {
                    if r.peek()? == Some(Token::Null) {
                        bad.set(true);
                    }
                    array(r, bad, &mut |r| {
                        if let Some(v) = word(r, bad, skim)? {
                            values.push(v);
                        }
                        Ok(())
                    })?;
                }
                "default" if skim => r.skip()?,
                "default" if r.peek()? == Some(Token::Str) => chosen = Some(r.string()?),
                _ => r.skip()?,
            }
            Ok(())
        })?;
        match kind.as_deref() {
            _ if !present => bad.set(true),
            None => bad.set(true),
            Some("toggle") => toggle = true,
            Some("effort") if levels.is_empty() && !values.is_empty() => {
                levels = effort_levels(&values);
                default = chosen.map(|c| normalize(&c).to_owned());
            }
            Some(_) => {}
        }
        Ok(())
    })?;
    let reasoning = (toggle || !levels.is_empty()).then_some(Reasoning { levels, toggle });
    Ok((reasoning, default))
}

/// 规整一档的名字：`none`、`disabled` 是关掉，读成 `off`；别的照原样（旧 `effort::normalize`）。
pub(super) fn normalize(name: &str) -> &str {
    match name {
        "none" | "disabled" => "off",
        other => other,
    }
}

/// 一串档位名规整好：每个照 [`normalize`]，重复的只留第一个，先后不变（旧 `effort::levels`）。
pub(super) fn effort_levels(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        let name = normalize(name);
        if !out.iter().any(|seen| seen == name) {
            out.push(name.to_owned());
        }
    }
    out
}

/// 目录里一个模型的思考强度，这一家能给的几档（旧 `effort::offered`）：`switchable` 是这一家能照开关关思考。目录有开关、
/// 能开关的，没有 `off` 的在最前面加一档 `off`，一档都没有的是 `off`、`on`；别的照目录的档位。一档都没有的没有。
pub(super) fn offered(reasoning: &Reasoning, switchable: bool) -> Option<Vec<String>> {
    let mut levels = reasoning.levels.clone();
    if reasoning.toggle && switchable {
        if levels.is_empty() {
            levels = vec!["off".to_owned(), "on".to_owned()];
        } else if !levels.iter().any(|level| level == "off") {
            levels.insert(0, "off".to_owned());
        }
    }
    (!levels.is_empty()).then_some(levels)
}
