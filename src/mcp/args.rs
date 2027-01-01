//! 命令行上的参数照工具的参数格式拼成一个 JSON 对象，规矩照旧版：`--参数 值`（`_` 写成 `-` 也认）；不带名字的值照先后填进还空着的；只有一个值、它是
//! 一个键全是参数名的 JSON 对象的，当作全部参数；`--json-args` 交整个对象；`--` 以后全是值；`-` 是标准输入，只能读一次。
use super::book::text;
use crate::base::fmt::{self, Arg::S, fill};
use crate::base::json::{self, Raw};
use crate::base::split::lean;
use crate::head::line::stdin;

/// 工具的一个参数。
pub struct Param {
    pub name: String,
    /// 类型；几种都行的用 `|` 隔开，没有写的是空的。
    pub kind: String,
    pub must: bool,
    /// 只能写哪几个。
    pub only: Vec<String>,
    pub about: String,
    /// 装着别的东西的（对象、列表），格式的原文。
    pub shape: String,
}

/// 格式 `v` 指着别处的（`{"$ref":"#/$defs/…"}`），换成那一处；`all` 是整份格式。
#[lean]
fn at<'a>(all: Raw<'a>, v: Raw<'a>) -> Raw<'a> {
    let Some(to) = v.child("$ref") else { return v };
    let mut now = Some(all);
    for key in text(Some(to)).trim_start_matches("#/").split('/') {
        now = now.and_then(#[cold] |n| n.child(key));
    }
    now.unwrap_or(v)
}

/// 格式 `v` 收哪几种类型，接在 `out` 后面，`null` 不算。
#[lean]
fn kinds(all: Raw, v: Raw, deep: u32, out: &mut String) {
    let v = at(all, v);
    let mut add = #[cold] |k: &str| {
        if k != "null" && !k.is_empty() && !out.split('|').any(#[cold] |o| o == k) {
            fmt::put(out, &[if out.is_empty() { "" } else { "|" }, k]);
        }
    };
    if let Some(k) = v.child("type") {
        if k.0.starts_with('[') { k.each(&mut #[cold] |k| add(&text(Some(k)))) } else { add(&text(Some(k))) }
    }
    for key in ["anyOf", "oneOf", "allOf"] {
        if let Some(list) = v.child(key).filter(#[cold] |_| deep < 4) {
            list.each(&mut #[cold] |one| kinds(all, one, deep + 1, out));
        }
    }
}

/// 参数格式 `schema` 里的几个参数，照写的先后。
#[lean]
pub fn params(schema: Raw) -> Vec<Param> {
    let (mut out, mut must) = (Vec::new(), Vec::new());
    schema.child("required").unwrap_or(Raw("[]")).each(&mut #[cold] |r| must.push(text(Some(r))));
    schema.child("properties").unwrap_or(Raw("{}")).fields(&mut #[cold] |key, own| {
        let (v, mut name, mut kind) = (at(schema, own), String::new(), String::new());
        json::unescape(key, &mut name);
        kinds(schema, v, 0, &mut kind);
        let mut only = Vec::new();
        v.child("enum").unwrap_or(Raw("[]")).each(&mut #[cold] |e| only.push(if e.0.starts_with('"') { text(Some(e)) } else { e.0.into() }));
        let about = text(own.child("description").or_else(#[cold] || v.child("description")));
        let deep = kind.split('|').any(#[cold] |k| matches!(k, "object" | "array"));
        out.push(Param { must: must.contains(&name), kind, only, about, shape: if deep { v.0.into() } else { String::new() }, name });
    });
    out
}

/// 一个值写成 JSON。
#[lean]
fn value(p: &Param, v: &str) -> Result<String, String> {
    let string = #[cold] || {
        let mut out = Vec::new();
        json::esc(v, &mut out);
        String::from_utf8(out).unwrap_or_default()
    };
    let (word, whole) = (v.trim(), json::valid(v));
    let number = whole && word.starts_with(#[cold] |c: char| c == '-' || c.is_ascii_digit());
    let mut only_text = true;
    for kind in p.kind.split('|') {
        let fit = match kind {
            "string" | "" => continue,
            "integer" => number && !word.contains(['.', 'e', 'E']),
            "number" => number,
            "boolean" => matches!(word, "true" | "false"),
            "array" => whole && word.starts_with('['),
            "object" => whole && word.starts_with('{'),
            _ => whole,
        };
        only_text = false;
        if fit {
            return Ok(word.into());
        }
    }
    match &*p.kind {
        // 没有写类型的：是 JSON 就照它，不是的当一段字。
        "" if whole => Ok(word.into()),
        "" => Ok(string()),
        k if only_text || k.split('|').any(#[cold] |k| k == "string") => Ok(string()),
        k => Err(fill("--% expects <%>, got \"%\"", &[S(&p.name), S(k), S(v)])),
    }
}

/// 整份标准输入；不是 UTF-8 的字节换成 `\u{fffd}`。
#[lean]
fn whole() -> String {
    let (mut all, mut n) = (Vec::new(), 0);
    loop {
        all.resize(n + 4096, 0);
        let got = stdin(n, &mut all[n..]);
        n += got;
        if got == 0 {
            all.truncate(n);
            return String::from_utf8_lossy(&all).into_owned();
        }
    }
}

/// 命令行上写的几个拼成一个对象；`tool` 是这件工具在命令行上的名字。交回它，和要不要照 JSON 印（`--json`）。写得不对的交回为什么。
#[lean]
pub fn build(tool: &str, all: &[Param], rest: &[String]) -> Result<(String, bool), String> {
    let mut read = false;
    let mut take = #[cold] |v: &str| match v {
        "-" if core::mem::replace(&mut read, true) => Err(String::from("standard input can only be read once")),
        "-" => Ok(whole()),
        v => Ok(v.to_owned()),
    };
    let mut vals: Vec<Option<String>> = all.iter().map(#[cold] |_| None).collect();
    let (mut bare, mut given, mut json, mut dashed, mut k) = (Vec::new(), None, false, false, 0);
    while let Some(arg) = rest.get(k) {
        k += 1;
        if arg == "--" {
            bare.extend(&rest[k..]);
            dashed = true;
            break;
        }
        let Some(key) = arg.strip_prefix("--") else {
            bare.push(arg);
            continue;
        };
        let at = all.iter().position(#[cold] |p| p.name == key).or_else(#[cold] || all.iter().position(#[cold] |p| p.name.replace('_', "-") == key));
        // 单独的 `--` 是值；别的 `--` 开头的是下一个参数。
        let next = rest.get(k).filter(#[cold] |v| !v.starts_with("--") || v.len() == 2);
        let Some(at) = at else {
            match key {
                "json" => json = true,
                "json-args" => {
                    given = Some(take(rest.get(k).ok_or("--json-args needs a value")?)?);
                    k += 1;
                }
                _ => {
                    let mut why = fill("unknown parameter --% for %. Parameters:", &[S(key), S(tool)]);
                    all.iter().for_each(#[cold] |p| fmt::put(&mut why, &[" --", &p.name]));
                    return Err(if all.is_empty() { why + " none" } else { why });
                }
            }
            continue;
        };
        let p = &all[at];
        if vals[at].is_some() {
            return Err(fill("--% was given twice", &[S(&p.name)]));
        }
        vals[at] = Some(match next {
            // 开关可以不写值；后面不是真假的，是别的参数的。
            _ if p.kind == "boolean" && !next.is_some_and(#[cold] |v| matches!(&**v, "true" | "false")) => "true".into(),
            None => return Err(fill("--% needs a value", &[S(&p.name)])),
            Some(v) => {
                k += 1;
                value(p, &take(v)?)?
            }
        });
    }
    if let ([one], false, None, true) = (&bare[..], dashed, &given, vals.iter().all(Option::is_none)) {
        let (mut n, mut own) = (0, one.trim_ascii_start().starts_with('{') && json::valid(one));
        if own {
            json::root(one).unwrap_or(Raw("{}")).fields(&mut #[cold] |k, _| {
                n += 1;
                own &= all.iter().any(#[cold] |p| p.name == k);
            });
        }
        if own && n > 0 {
            given = Some((*one).clone());
            bare.clear();
        }
    }
    for v in bare {
        let at = vals.iter().position(Option::is_none).ok_or_else(#[cold] || fill("unexpected argument \"%\" for %", &[S(v), S(tool)]))?;
        vals[at] = Some(value(&all[at], &take(v)?)?);
    }
    let out = match given {
        Some(_) if vals.iter().any(Option::is_some) => return Err("--json-args cannot be mixed with other parameters".into()),
        Some(v) if !json::valid(&v) || !v.trim_ascii_start().starts_with('{') => return Err("--json-args must be one JSON object".into()),
        // 一句是一行：中间的换行只会是格式用的空白。
        Some(v) => v.trim().replace(['\n', '\r'], " "),
        None => {
            let mut out = Vec::from(*b"{");
            for (p, v) in all.iter().zip(&vals) {
                let Some(v) = v else { continue };
                out.extend_from_slice(if out.len() > 1 { b"," } else { b"" });
                json::esc(&p.name, &mut out);
                out.push(b':');
                out.extend(v.bytes().map(#[cold] |b| if b < b' ' { b' ' } else { b }));
            }
            out.push(b'}');
            String::from_utf8(out).unwrap_or_default()
        }
    };
    let root = json::root(&out).unwrap_or(Raw("{}"));
    for p in all.iter().filter(#[cold] |p| p.must) {
        let mut has = false;
        root.fields(&mut #[cold] |k, _| {
            let mut name = String::new();
            json::unescape(k, &mut name);
            has |= name == p.name;
        });
        if !has {
            return Err(fill("--% is required for %", &[S(&p.name), S(tool)]));
        }
    }
    Ok((out, json))
}
