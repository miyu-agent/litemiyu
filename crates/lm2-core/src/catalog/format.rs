//! 盘上那几样的写法（2026-12-01 帮手一百一十八）：一个模型的资料写成紧凑的 JSON（空的格不写），每个文件的头一行带格式的版本和
//! 「代」（`meta` 里记的那一代，对不上的当没有）。几样文件的名字、内容见 [`super`] 的说明。

use std::io;

use lm2_json::{Error, Reader, Token, Writer};

use super::{Info, Inputs, Reasoning};
use crate::price::{Price, Rates, Tier, USD};

/// 格式的版本：样子变了就加一，旧的当没有。
pub(super) const VERSION: u32 = 1;

/// 头一行：`<种类> <版本> <代>`，带编号的（一家的资料）后面再跟编号。
pub(super) fn header(kind: &str, generation: u64, id: Option<&str>) -> String {
    match id {
        Some(id) => format!("{kind} {VERSION} {generation} {id}\n"),
        None => format!("{kind} {VERSION} {generation}\n"),
    }
}

/// 头一行对不对：种类、版本、代（和带编号的那个编号）都对上的交回 `true`。
pub(super) fn header_ok(line: &str, kind: &str, generation: u64, id: Option<&str>) -> bool {
    line == header(kind, generation, id).trim_end_matches('\n')
}

fn opt_str(r: &mut Reader<'_>) -> Result<Option<String>, Error> {
    if r.null()? {
        Ok(None)
    } else {
        r.string().map(Some)
    }
}

fn opt_u64(r: &mut Reader<'_>) -> Result<Option<u64>, Error> {
    if r.null()? {
        Ok(None)
    } else {
        r.u64().map(Some)
    }
}

fn opt_f64(r: &mut Reader<'_>) -> Result<Option<f64>, Error> {
    if r.null()? {
        Ok(None)
    } else {
        r.f64().map(Some)
    }
}

fn opt_bool(r: &mut Reader<'_>) -> Result<Option<bool>, Error> {
    if r.null()? {
        Ok(None)
    } else {
        r.bool().map(Some)
    }
}

fn strings(r: &mut Reader<'_>) -> Result<Vec<String>, Error> {
    let mut out = Vec::new();
    r.array(&mut |r| r.string().map(|s| out.push(s)))?;
    Ok(out)
}

/// 读一个模型的资料（[`write_info`] 写的；没写的格是空的）。
pub(super) fn read_info(r: &mut Reader<'_>) -> Result<Info, Error> {
    let mut info = Info::default();
    r.object(&mut |k, r| {
        match k {
            "window" => info.window = opt_u64(r)?,
            "max_output" => info.max_output = opt_u64(r)?,
            "inputs" if r.peek()? != Some(Token::Null) => {
                let names = strings(r)?;
                info.inputs = Some(Inputs::of(names.iter().map(String::as_str)));
            }
            "tool_call" => info.tool_call = opt_bool(r)?,
            "reasoning" if r.peek()? != Some(Token::Null) => {
                let mut reasoning = Reasoning::default();
                r.object(&mut |k, r| match k {
                    "levels" => strings(r).map(|l| reasoning.levels = l),
                    "toggle" => r.bool().map(|t| reasoning.toggle = t),
                    _ => r.skip(),
                })?;
                info.reasoning = Some(reasoning);
            }
            "effort" => info.effort = opt_str(r)?,
            "npm" => info.npm = opt_str(r)?,
            "api" => info.api = opt_str(r)?,
            "price" if r.peek()? != Some(Token::Null) => info.price = Some(read_price(r)?),
            "name" => info.name = opt_str(r)?,
            "family" => info.family = opt_str(r)?,
            "status" => info.status = opt_str(r)?,
            "temperature" => info.temperature = opt_bool(r)?,
            "release_date" => info.release_date = opt_str(r)?,
            "interleaved" => info.interleaved = opt_str(r)?,
            _ => r.skip()?,
        }
        Ok(())
    })?;
    Ok(info)
}

/// 一段字当一个模型的资料读：读不懂的、后面还有别的的没有。
pub(super) fn info_from(text: &str) -> Option<Info> {
    let mut src = text.as_bytes();
    let mut r = Reader::new(&mut src);
    let info = read_info(&mut r).ok()?;
    r.finish().ok()?;
    Some(info)
}

fn read_rates(k: &str, r: &mut Reader<'_>, rates: &mut Rates) -> Result<bool, Error> {
    let slot = match k {
        "input" => &mut rates.input,
        "output" => &mut rates.output,
        "cache_read" => &mut rates.cache_read,
        "cache_write" => &mut rates.cache_write,
        _ => return Ok(false),
    };
    *slot = opt_f64(r)?;
    Ok(true)
}

fn read_price(r: &mut Reader<'_>) -> Result<Price, Error> {
    let mut price = Price::of(Rates::default(), USD);
    r.object(&mut |k, r| {
        if read_rates(k, r, &mut price.rates)? {
            return Ok(());
        }
        match k {
            "reasoning" => price.reasoning = opt_f64(r)?,
            "currency" => price.currency = r.string()?,
            "tiers" => r.array(&mut |r| {
                let mut tier = Tier {
                    size: 0,
                    rates: Rates::default(),
                };
                r.object(&mut |k, r| {
                    if k == "size" {
                        tier.size = r.u64()?;
                    } else if !read_rates(k, r, &mut tier.rates)? {
                        r.skip()?;
                    }
                    Ok(())
                })?;
                price.tiers.push(tier);
                Ok(())
            })?,
            "over_200k" if r.peek()? != Some(Token::Null) => {
                let mut over = Rates::default();
                r.object(&mut |k, r| {
                    if !read_rates(k, r, &mut over)? {
                        r.skip()?;
                    }
                    Ok(())
                })?;
                price.over_200k = Some(over);
            }
            _ => r.skip()?,
        }
        Ok(())
    })?;
    Ok(price)
}

fn put_str(w: &mut Writer<'_>, k: &str, v: Option<&str>) -> io::Result<()> {
    match v {
        Some(v) => {
            w.key(k)?;
            w.string(v)
        }
        None => Ok(()),
    }
}

fn put_u64(w: &mut Writer<'_>, k: &str, v: Option<u64>) -> io::Result<()> {
    match v {
        Some(v) => {
            w.key(k)?;
            w.u64(v)
        }
        None => Ok(()),
    }
}

fn put_f64(w: &mut Writer<'_>, k: &str, v: Option<f64>) -> io::Result<()> {
    match v {
        Some(v) => {
            w.key(k)?;
            w.f64(v)
        }
        None => Ok(()),
    }
}

fn put_bool(w: &mut Writer<'_>, k: &str, v: Option<bool>) -> io::Result<()> {
    match v {
        Some(v) => {
            w.key(k)?;
            w.bool(v)
        }
        None => Ok(()),
    }
}

fn put_rates(w: &mut Writer<'_>, rates: &Rates) -> io::Result<()> {
    put_f64(w, "input", rates.input)?;
    put_f64(w, "output", rates.output)?;
    put_f64(w, "cache_read", rates.cache_read)?;
    put_f64(w, "cache_write", rates.cache_write)
}

/// 写一个模型的资料（不带对上的是哪一条）：空的格不写。
pub(super) fn write_info(w: &mut Writer<'_>, info: &Info) -> io::Result<()> {
    w.begin_object()?;
    put_u64(w, "window", info.window)?;
    put_u64(w, "max_output", info.max_output)?;
    if let Some(inputs) = info.inputs {
        w.key("inputs")?;
        w.begin_array()?;
        for name in inputs.names() {
            w.string(name)?;
        }
        w.end_array()?;
    }
    put_bool(w, "tool_call", info.tool_call)?;
    if let Some(reasoning) = &info.reasoning {
        w.key("reasoning")?;
        w.begin_object()?;
        w.key("levels")?;
        w.begin_array()?;
        for level in &reasoning.levels {
            w.string(level)?;
        }
        w.end_array()?;
        w.key("toggle")?;
        w.bool(reasoning.toggle)?;
        w.end_object()?;
    }
    put_str(w, "effort", info.effort.as_deref())?;
    put_str(w, "npm", info.npm.as_deref())?;
    put_str(w, "api", info.api.as_deref())?;
    if let Some(price) = &info.price {
        w.key("price")?;
        w.begin_object()?;
        put_rates(w, &price.rates)?;
        put_f64(w, "reasoning", price.reasoning)?;
        w.key("currency")?;
        w.string(&price.currency)?;
        if !price.tiers.is_empty() {
            w.key("tiers")?;
            w.begin_array()?;
            for tier in &price.tiers {
                w.begin_object()?;
                w.key("size")?;
                w.u64(tier.size)?;
                put_rates(w, &tier.rates)?;
                w.end_object()?;
            }
            w.end_array()?;
        }
        if let Some(over) = &price.over_200k {
            w.key("over_200k")?;
            w.begin_object()?;
            put_rates(w, over)?;
            w.end_object()?;
        }
        w.end_object()?;
    }
    put_str(w, "name", info.name.as_deref())?;
    put_str(w, "family", info.family.as_deref())?;
    put_str(w, "status", info.status.as_deref())?;
    put_bool(w, "temperature", info.temperature)?;
    put_str(w, "release_date", info.release_date.as_deref())?;
    put_str(w, "interleaved", info.interleaved.as_deref())?;
    w.end_object()
}

/// 一个模型的资料写成一段字。
pub(super) fn info_text(info: &Info) -> String {
    let mut out = Vec::with_capacity(256);
    // 写进内存：不会出错。
    let _ = write_info(&mut Writer::new(&mut out), info);
    String::from_utf8(out).unwrap_or_default()
}

/// 一段字写成 JSON 的字符串（带引号、转义过，不会有制表符、换行）。
pub(super) fn quoted(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len() + 2);
    let _ = Writer::new(&mut out).string(text);
    String::from_utf8(out).unwrap_or_default()
}
