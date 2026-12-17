//! `litemiyu tool <名> --参数 值 …` 的参数照工具的参数格式拼成 JSON 对象的原文（CT-1）。
//!
//! 不带参数名的值（CT-13）照说明里参数的先后依次填进还没写的参数（`tool jobs output j1` 同 `--action output --id j1`），类型、
//! `-` 读标准输入的规矩同带参数名的；参数填满了还有多出来的算用法错。自带的、MCP 的、apply_patch 都照这一条；`tool agent` 的任务
//! 照它自己的（[`super::agent`]：只许一个，填 `--prompt`），在这以前换好。
//!
//! 唯一的不带参数名的值是一个 JSON 对象、对象的每个键都是这件命令的参数名时（CT-15，模型写的 `tool <名> '{"id":"x"}'`），整个
//! 对象当全部参数，同 `--json-args`。和上一条的冲突：头一个参数本来是字符串或对象、要交的值恰好是键全是参数名的对象时，照这一条
//! 算；要原样交这个值的写 `--<参数> <值>`。键不全是参数名的、空对象、不止一个值的、另写了带参数名的照上一条。
//!
//! CT-28：单独的 [`DASHES`] 表示参数名到此为止，后面的全部是不带参数名的值（`--` 开头的、`--json`、`-` 也一样：`-` 照旧读标准
//! 输入），照上面那一条依次填；`--` 以后的不照 CT-15 的整个对象算。要值的参数后面紧跟的 `--` 是那个参数的值（同 getopt），布尔的
//! 参数后面的 `--` 照分隔算。
//!
//! CT-18：拼不成的用法错末尾都接一句 `Run "$LITEMIYU_BIN" tool <名> --help`（[`pointed`]）；拼好以后、交给会话以前核对必填的
//! （[`required`]）和只许几个值的（[`choices`]），说哪个参数、能取哪些值。

use super::{BIN, Exit, Spec, kind_of, text_of, usage};

/// 参数名到此为止的记号（CT-28）。
pub(super) const DASHES: &str = "--";

/// 命令行上的参数照参数格式拼成 JSON 对象的原文；交回它和要不要 `--json` 输出。`stdin` 读标准输入（只许读一次）。
pub(super) fn arguments(
    spec: &Spec,
    rest: &[String],
    stdin: &mut dyn FnMut() -> Result<String, Exit>,
) -> Result<(String, bool), Exit> {
    build(spec, rest, stdin).map_err(|e| pointed(e, spec))
}

/// 用法错的那一句末尾接上怎么看这件命令的用法（CT-18）；已经说了的不再接。
fn pointed(Exit(code, text): Exit, spec: &Spec) -> Exit {
    if code != 2 || text.contains("--help") {
        return Exit(code, text);
    }
    let text = text.trim_end_matches('\n');
    Exit(code, format!("{text}. Run {BIN} {} --help\n", spec.name))
}

/// 必填的参数（工具说明里的 `required`）一件没写的算用法错（退出码 2，CT-9b）：原来交给会话，由工具报错、退出码 1，和说明里
/// 「2 用法错」对不上。`--json-args` 交的整份同样查。
pub(super) fn required(spec: &Spec, args: &str) -> Result<(), Exit> {
    let mut given: Vec<String> = Vec::new();
    let _ = lm2_json::raw::fields(args.as_bytes(), &mut |key, _| {
        given.push(key.to_owned());
        Ok(())
    });
    match spec
        .params
        .iter()
        .find(|p| p.required && !given.contains(&p.name))
    {
        Some(p) => Err(usage(format!(
            "--{} is required for {}. Run {BIN} {} --help",
            p.name, spec.name, spec.name
        ))),
        None => Ok(()),
    }
}

/// 只许几个值的参数（工具说明里的 `enum`）写了别的算用法错（CT-18）：说这个参数能取哪些值、给的是什么，接怎么看用法。原来交给
/// 会话，回的是解析库的原文（`unknown variant …`）。`--json-args` 交的整份同样查。MCP 的（名字带 `.`）照旧交给对方的服务，它回
/// 什么原样给模型；`tool agent` 不经这里（说明里的 `--model` 只列填了模型的档，别的档由会话说那一档没填模型，CT-5d）。
pub(super) fn choices(spec: &Spec, args: &str) -> Result<(), Exit> {
    if spec.name.contains('.') {
        return Ok(());
    }
    let mut wrong = None;
    let _ = lm2_json::raw::fields(args.as_bytes(), &mut |key, v| {
        if let Some(p) = spec.params.iter().find(|p| p.name == key)
            && !p.choices.is_empty()
            && wrong.is_none()
        {
            let given = text_of(v);
            if !p.choices.contains(&given) {
                wrong = Some((p, given));
            }
        }
        Ok(())
    });
    match wrong {
        Some((p, given)) => Err(usage(format!(
            "--{} takes one of: {}; got \"{given}\". Run {BIN} {} --help",
            p.name,
            p.choices.join(", "),
            spec.name
        ))),
        None => Ok(()),
    }
}

/// 会话交来的说明里只许几个值的参数补上也认的写法（[`lm2_core::tools::ALSO`]，CT-18：`jobs` 的 `read` 同 `output`），排在它同的
/// 那一个后面；`--help` 照它列出，[`choices`] 照它核对。
pub(super) fn also(specs: &mut [Spec]) {
    for (tool, param, alias, same) in lm2_core::tools::ALSO {
        let found = specs
            .iter_mut()
            .filter(|s| s.name == tool)
            .flat_map(|s| s.params.iter_mut())
            .find(|p| p.name == param);
        if let Some(p) = found
            && !p.choices.iter().any(|c| c == alias)
            && let Some(at) = p.choices.iter().position(|c| c == same)
        {
            p.choices.insert(at + 1, alias.to_owned());
        }
    }
}

/// [`arguments`] 的本体。
fn build(
    spec: &Spec,
    rest: &[String],
    stdin: &mut dyn FnMut() -> Result<String, Exit>,
) -> Result<(String, bool), Exit> {
    let mut read_stdin = false;
    let mut take_stdin = |what: &str| -> Result<String, Exit> {
        if std::mem::replace(&mut read_stdin, true) {
            return Err(usage(format!(
                "standard input can only be read once (again for {what})"
            )));
        }
        stdin()
    };
    let own_json = spec.params.iter().any(|p| p.name == "json");
    let mut json = false;
    let mut whole: Option<String> = None;
    let mut given: Vec<(String, String)> = Vec::new();
    let mut bare: Vec<&String> = Vec::new();
    let mut dashed = false;
    let mut i = 0;
    while i < rest.len() {
        let arg = &rest[i];
        i += 1;
        if arg == DASHES {
            bare.extend(&rest[i..]);
            dashed = true;
            break;
        }
        let Some(key) = arg.strip_prefix("--") else {
            bare.push(arg);
            continue;
        };
        if key == "json" && !own_json {
            json = true;
            continue;
        }
        if key == "json-args" {
            let Some(value) = rest.get(i) else {
                return Err(usage("--json-args needs a value".to_owned()));
            };
            i += 1;
            let value = match value.as_str() {
                "-" => take_stdin("--json-args")?,
                _ => value.clone(),
            };
            whole = Some(value);
            continue;
        }
        let Some(p) = spec
            .params
            .iter()
            .find(|p| p.name == key || p.name.replace('_', "-") == key)
        else {
            let names: Vec<String> = spec
                .params
                .iter()
                .map(|p| format!("--{}", p.name))
                .collect();
            return Err(usage(format!(
                "unknown parameter --{key} for {}. Parameters: {}",
                spec.name,
                match names.is_empty() {
                    true => "none".to_owned(),
                    false => names.join(", "),
                }
            )));
        };
        if given.iter().any(|(k, _)| *k == p.name) {
            return Err(usage(format!("--{} was given twice", p.name)));
        }
        let next = rest
            .get(i)
            .filter(|v| !(v.starts_with("--") && v.len() > 2));
        let raw = match (kind_of(p), next) {
            ("boolean", None) => "true".to_owned(),
            ("boolean", Some(v)) if v == "true" || v == "false" => {
                i += 1;
                v.clone()
            }
            ("boolean", Some(_)) => "true".to_owned(),
            (_, None) => {
                return Err(usage(format!("--{} needs a value", p.name)));
            }
            (kind, Some(v)) => {
                i += 1;
                let v = match v.as_str() {
                    "-" => take_stdin(&format!("--{}", p.name))?,
                    _ => v.clone(),
                };
                value(&p.name, kind, &v)?
            }
        };
        given.push((p.name.clone(), raw));
    }
    // 唯一的不带参数名的值是一个 JSON 对象、每个键都是参数名的（CT-15）：同 `--json-args` 交这个对象。
    if let [only] = bare[..]
        && !dashed
        && whole.is_none()
        && given.is_empty()
        && whole_object(spec, only)
    {
        whole = Some(only.clone());
        bare.clear();
    }
    for arg in bare {
        let Some(p) = spec
            .params
            .iter()
            .find(|p| !given.iter().any(|(k, _)| *k == p.name))
        else {
            return Err(usage(format!(
                "unexpected argument \"{arg}\" for {}. Run {BIN} {} --help",
                spec.name, spec.name
            )));
        };
        let v = match arg.as_str() {
            "-" => take_stdin(&format!("--{}", p.name))?,
            _ => arg.clone(),
        };
        let raw = value(&p.name, kind_of(p), &v)?;
        given.push((p.name.clone(), raw));
    }
    let args = match whole {
        Some(whole) => {
            if !given.is_empty() {
                return Err(usage(
                    "--json-args cannot be mixed with other parameters".to_owned(),
                ));
            }
            if !whole.trim_start().starts_with('{') {
                return Err(usage("--json-args must be one JSON object".to_owned()));
            }
            whole
        }
        None => {
            let mut out = Vec::new();
            let mut w = lm2_json::Writer::new(&mut out);
            let written = (|| {
                w.begin_object()?;
                for (k, v) in &given {
                    w.key(k)?;
                    w.raw(v)?;
                }
                w.end_object()
            })();
            if written.is_err() {
                return Err(usage("arguments could not be written".to_owned()));
            }
            String::from_utf8(out).unwrap_or_default()
        }
    };
    Ok((args, json))
}

/// 一个值照类型写成 JSON 的原文。
fn value(name: &str, kind: &str, v: &str) -> Result<String, Exit> {
    let wrong = || usage(format!("--{name} expects <{kind}>, got \"{v}\""));
    match kind {
        "string" => {
            let mut out = Vec::new();
            lm2_json::Writer::new(&mut out)
                .string(v)
                .map_err(|_| wrong())?;
            Ok(String::from_utf8(out).unwrap_or_default())
        }
        "integer" => v
            .trim()
            .parse::<i64>()
            .map(|n| n.to_string())
            .map_err(|_| wrong()),
        "number" => match v.trim().parse::<f64>() {
            Ok(n) if n.is_finite() && valid_json(v.trim()) => Ok(v.trim().to_owned()),
            _ => Err(wrong()),
        },
        _ if valid_json(v) => Ok(v.to_owned()),
        // 没写类型、写了几种的，不是 JSON 的当字符串。
        "array" | "object" | "null" => Err(wrong()),
        _ => value(name, "string", v),
    }
}

/// `text` 是一个不空的 JSON 对象，每个键都是 `spec` 的参数名（CT-15）。
fn whole_object(spec: &Spec, text: &str) -> bool {
    let text = text.trim();
    if !text.starts_with('{') || !valid_json(text) {
        return false;
    }
    let mut keys = 0;
    let mut all = true;
    let _ = lm2_json::raw::fields(text.as_bytes(), &mut |key, _| {
        keys += 1;
        all &= spec.params.iter().any(|p| p.name == key);
        Ok(())
    });
    keys > 0 && all
}

/// 是一段完整的 JSON。
fn valid_json(text: &str) -> bool {
    let mut src = text.as_bytes();
    let mut r = lm2_json::Reader::new(&mut src);
    r.skip().is_ok() && r.finish().is_ok()
}
