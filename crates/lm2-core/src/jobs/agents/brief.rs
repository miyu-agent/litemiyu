//! [`super::peek`]、[`latest`] 照原文拆的回答那一行。整条的读法读不懂的（拆不开、该是字符串的不是字符串）交回 `None`，同原来一样整行跳过；只核结构
//! 和要解的那几格，不核别的格（输出、参数）里的转义和 UTF-8：日志是程序自己写的，写了一半的行拆不开，照样跳过。

use lm2_json::raw::{elements, fields};

fn string(v: &[u8]) -> Option<String> {
    if v.first() != Some(&b'"') {
        return None;
    }
    let mut src = v;
    lm2_json::Reader::new(&mut src).string().ok()
}

/// 回答有没有字（`text` 是不空的 JSON 字符串；原文不是 `""` 的字符串解出来一定不空），和它的调用（编号、工具名）。
pub(super) fn assistant(line: &[u8]) -> Option<(bool, Vec<(String, String)>)> {
    let (mut text, mut calls) = (None, None);
    fields(line, &mut |key, v| {
        match key {
            "text" => text = Some(v),
            "calls" => calls = Some(v),
            _ => {}
        }
        Ok(())
    })
    .ok()?;
    let said = match text {
        None => false,
        Some(v) if v.first() == Some(&b'"') => v.len() > 2,
        Some(_) => return None,
    };
    let mut out = Vec::new();
    if let Some(raw) = calls {
        let mut bad = false;
        elements(raw, &mut |call| {
            let (mut id, mut name) = (None, None);
            fields(call, &mut |key, v| {
                match key {
                    "id" => id = Some(v),
                    "name" => name = Some(v),
                    _ => {}
                }
                Ok(())
            })?;
            let id = id.map_or(Some(String::new()), string);
            let name = name.map_or(Some(String::new()), string);
            match (id, name) {
                (Some(id), Some(name)) => out.push((id, name)),
                _ => bad = true,
            }
            Ok(())
        })
        .ok()?;
        if bad {
            return None;
        }
    }
    Some((said, out))
}

/// 从后往前读日志里自己的那一段，最多读这么多字节（XM-1）：`jobs output` 读子代理最近的回答，不为它整份读几十 MB 的日志。
const LATEST_BYTES: usize = 8 << 20;

/// 子会话最近一条有字的回答（同 [`super::peek`] 的 `reply`）：从后往前找，读满 [`LATEST_BYTES`] 还没找到的当没有。
pub fn latest(log: &crate::store::Log) -> Option<String> {
    let mut buf = Vec::new();
    let mut read = 0;
    for i in (log.base()..log.len()).rev() {
        if read > LATEST_BYTES {
            return None;
        }
        if log.read(i, &mut buf).is_err() {
            continue;
        }
        read += buf.len();
        if buf.starts_with(br#"{"k":"assistant""#) && assistant(&buf).is_some_and(|(said, _)| said)
        {
            let rec = crate::record::read::Record::parse(&buf, false).ok()?;
            return Some(rec.text);
        }
    }
    None
}

/// 子会话一共用了多少 token（每次回答的输入加输出，同界面子代理状态行的数法，SA-1a）：从后往前加，读满 [`LATEST_BYTES`] 就停，
/// 交回加到的；没读到的那一截不算。界面切回会话、引擎手上没有它的账时照它补。
pub fn used(log: &crate::store::Log) -> u64 {
    let mut buf = Vec::new();
    let (mut read, mut sum) = (0, 0u64);
    for i in (log.base()..log.len()).rev() {
        if read > LATEST_BYTES {
            break;
        }
        if log.read(i, &mut buf).is_err() {
            continue;
        }
        read += buf.len();
        if !buf.starts_with(br#"{"k":"assistant""#) {
            continue;
        }
        if let Ok(rec) = crate::record::read::Record::parse(&buf, true) {
            sum = sum.saturating_add(rec.usage.input.saturating_add(rec.usage.output));
        }
    }
    sum
}
