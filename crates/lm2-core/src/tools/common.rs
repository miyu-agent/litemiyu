//! 文件工具共用的（2026-11-27 帮手四十一，照旧程序 `basesystem/common.rs`、`common/shown.rs`、`common/similar.rs`）：几件都要说的
//! 几句（`software/basesystem/common/`），结果里的路径怎么写（[`Shown`]），找不到时同一个目录里相近的名字（[`missing`]），照 serde
//! 的规矩读参数（[`Typed`]）。参数不对的那半句（CT-18）是 `common/arg-*.txt` 的客观陈述：哪一格、要什么、给的是什么，不带解析器的
//! 词和位置。原来还有改之前核对模型看过的内容（`stale`、`not_read`），只有 `write`、`edit` 用，CT-3b 跟着删了。
//!
//! 出错的几句里的路径是模型给的原样（同旧程序）；成了的那一句、相近的名字照 [`Shown`] 写。

use std::path::{Path, PathBuf};

use super::json::{self, Node, Val};
use super::{Done, failed, said, say};

/// 一次的输出最多多少字节：`view` 读文件到了就停在那一条，说从哪接。
pub(super) const OUTPUT_BYTES: usize = 64 * 1024;

/// 对象 `node` 里的一格（同名的取头一个）。
#[cfg(test)]
pub(super) fn field<'a>(node: &'a Node, key: &str) -> Option<&'a Node> {
    match &node.v {
        Val::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

/// 结果里的路径怎么写给模型看（旧程序 `Shown`）：在（换成真实位置的）工作目录里的写相对路径，就是工作目录的写 `.`，别的写绝对的。
pub(super) struct Shown {
    cwd: Option<PathBuf>,
}

impl Shown {
    pub(super) fn here(cwd: &Path) -> Shown {
        let home = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from);
        Shown {
            cwd: crate::fs::resolve(cwd, home.as_deref(), &cwd.to_string_lossy()).ok(),
        }
    }

    pub(super) fn path(&self, real: &Path) -> String {
        if let Some(rest) = self
            .cwd
            .as_deref()
            .and_then(|cwd| real.strip_prefix(cwd).ok())
        {
            return if rest.as_os_str().is_empty() {
                ".".to_owned()
            } else {
                rest.to_string_lossy().into_owned()
            };
        }
        real.to_string_lossy().into_owned()
    }
}

/// 没有这个文件或目录：模型给的是 `path`，换成的真实位置是 `real`。同一个目录里有相近的名字，一个一行列在后面，照 `shown` 写；
/// 给人看的只带第一个（旧程序 `Common::missing`）。
pub(super) fn missing(path: &str, real: &Path, shown: &Shown) -> Done {
    let mut text = say(text!("common/missing.txt"), &[("path", path)]);
    let near: Vec<String> = similar(real).iter().map(|p| shown.path(p)).collect();
    for near in &near {
        text.push_str(&say(text!("common/similar.txt"), &[("path", near)]));
    }
    let human = match near.first() {
        Some(first) => said(
            "common/missing-similar",
            &[("path", path.to_owned()), ("similar", first.clone())],
        ),
        None => said("common/missing", &[("path", path.to_owned())]),
    };
    failed(text, human)
}

/// 读 `path` 的时候出错了（旧程序 `Common::failed`）。
pub(super) fn read_failed(path: &str, error: &dyn std::fmt::Display) -> Done {
    let error = error.to_string();
    failed(
        say(
            text!("common/failed.txt"),
            &[("path", path), ("error", &error)],
        ),
        said(
            "common/failed",
            &[("path", path.to_owned()), ("error", error)],
        ),
    )
}

/// 写 `path` 的时候出错了（旧程序 `Common::write_failed`）。
pub(super) fn write_failed(path: &str, error: &dyn std::fmt::Display) -> Done {
    let error = error.to_string();
    failed(
        say(
            text!("common/write-failed.txt"),
            &[("path", path), ("error", &error)],
        ),
        said("common/write-failed", &[("error", error)]),
    )
}

/// 最多列几个相近的名字；改几个字以内算相近；名字短于、长于这么多个字的不照改几个字算。
const MOST: usize = 3;
const EDITS: usize = 2;
const SHORTEST: usize = 4;
const LONGEST: usize = 128;

/// 真实的位置 `missing` 不存在：它所在的目录里，和它的名字相近的几个，越近的越前，一样近的照名字排（旧程序 `similar::names`）。
fn similar(missing: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (missing.parent(), missing.file_name()) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let wanted = name.to_string_lossy().to_lowercase();
    let mut near: Vec<(usize, String)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            closeness(&wanted, &name.to_lowercase()).map(|score| (score, name))
        })
        .collect();
    near.sort();
    near.into_iter()
        .take(MOST)
        .map(|(_, name)| dir.join(name))
        .collect()
}

fn closeness(wanted: &str, name: &str) -> Option<usize> {
    if wanted == name {
        return Some(0);
    }
    if stem(wanted) == stem(name) {
        return Some(1);
    }
    let (a, b) = (wanted.chars().count(), name.chars().count());
    if a.min(b) < SHORTEST || a.max(b) > LONGEST {
        return None;
    }
    edits(wanted, name).map(|count| 1 + count)
}

fn stem(name: &str) -> &str {
    match name.rfind('.') {
        Some(at) if at > 0 => &name[..at],
        _ => name,
    }
}

fn edits(a: &str, b: &str) -> Option<usize> {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > EDITS {
        return None;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(ca != cb));
            diagonal = above;
        }
    }
    let count = row[b.len()];
    (count <= EDITS).then_some(count)
}

/// 参数照旧程序的 serde 读（[`json`]）：读出来的对象。
pub(super) struct Typed {
    pub root: Node,
}

/// 一格要的种类：参数不对时说这一格要什么（[`Kind::wanted`]）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Str,
    I64,
    /// 不是负数的整数（`shell` 的 `timeout`）。
    U64,
    Bool,
    /// 不在这里核对（`edits`）。
    Any,
    /// 一个字、只许这几个（`jobs` 的 `action`）。
    Variant(&'static [&'static str]),
    /// 整数，也认写成字的整数（旧程序 `basesystem/common/integer.rs` 的 `integer`：`history`、`sessions` 的几格）。
    Integer,
}

impl Kind {
    /// 参数不对的那半句里这一格要什么（CT-18）。
    fn wanted(self) -> String {
        match self {
            Kind::Str => "a string".to_owned(),
            Kind::I64 | Kind::Integer => "an integer".to_owned(),
            Kind::U64 => "a non-negative integer".to_owned(),
            Kind::Bool => "true or false".to_owned(),
            Kind::Any => "any value".to_owned(),
            Kind::Variant(names) => one_of(names),
        }
    }

    fn fits(self, v: &Val) -> bool {
        match (self, v) {
            (Kind::Any, _)
            | (Kind::Str | Kind::Variant(_), Val::Str(_))
            | (Kind::Bool, Val::Bool(_)) => true,
            (Kind::I64, Val::Num(raw)) => raw.parse::<i64>().is_ok(),
            (Kind::U64, Val::Num(raw)) => raw.parse::<u64>().is_ok(),
            (Kind::Integer, Val::Num(raw)) => raw.parse::<i64>().is_ok(),
            (Kind::Integer, Val::Str(text)) => text.trim().parse::<i64>().is_ok(),
            _ => false,
        }
    }
}

/// 一格：名字、也认的别名、种类、必须写（写了 `null` 的照没写，必须写的报种类不对）。
pub(super) struct Want {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub kind: Kind,
    pub required: bool,
}

impl Typed {
    /// 照原文读；读不成对象的交回 `None`（调的一方已经照参数格式修正过，不会是）。
    pub(super) fn of(text: &str) -> Option<Typed> {
        json::parse(text)
            .filter(|n| matches!(n.v, Val::Obj(_)))
            .map(|root| Typed { root })
    }

    /// 照 `wants` 读对象 `node`（serde 的规矩：照写的先后，头一格种类不对的报它；都过了再看缺了哪一格）。交回每一格写了的值（没写、
    /// 写了 `null` 的是 `None`）。不认的格不管。报的那一句见 [`arg_takes`]、[`arg_missing`]、[`arg_twice`]。`node` 不是对象的（[`super::shape`]
    /// 读里层的那几格时会遇到）说它要一个对象。
    pub(super) fn read<'n>(
        &self,
        node: &'n Node,
        wants: &[Want],
    ) -> Result<Vec<Option<&'n Node>>, String> {
        let Val::Obj(fields) = &node.v else {
            return Err(arg_takes(
                "arguments",
                "an object",
                &given(Kind::Any, &node.v),
            ));
        };
        let mut got: Vec<Option<&Node>> = vec![None; wants.len()];
        let mut written = vec![false; wants.len()];
        for (key, value) in fields {
            let Some(at) = wants
                .iter()
                .position(|w| w.name == key || w.aliases.contains(&key.as_str()))
            else {
                continue;
            };
            let want = &wants[at];
            if written[at] {
                return Err(arg_twice(want.name));
            }
            written[at] = true;
            if value.v == Val::Null && !want.required {
                continue;
            }
            let unknown = matches!((want.kind, &value.v), (Kind::Variant(names), Val::Str(s)) if !names.contains(&s.as_str()));
            if !want.kind.fits(&value.v) || unknown {
                return Err(arg_takes(
                    want.name,
                    &want.kind.wanted(),
                    &given(want.kind, &value.v),
                ));
            }
            got[at] = Some(value);
        }
        if let Some(want) = wants.iter().zip(&written).find(|(w, n)| w.required && !**n) {
            return Err(arg_missing(want.0.name));
        }
        Ok(got)
    }
}

/// 照旧程序的 serde 读一件工具的参数（同 [`serde_error`]），读得过的交回每一格写了的值（没写、写了 `null` 的是 `None`）；不是一个
/// JSON 对象的交回 `wants` 那么多个 `None`（`tools.rs` 先拦）。
pub(super) fn serde_read(
    name: &str,
    arguments: &str,
    wants: &[Want],
) -> Result<Vec<Option<Node>>, String> {
    let nothing = || vec![None; wants.len()];
    let Some(text) = super::repaired(name, arguments) else {
        return Ok(nothing());
    };
    let Some(typed) = Typed::of(&text) else {
        return Ok(nothing());
    };
    typed
        .read(&typed.root, wants)
        .map(|got| got.into_iter().map(|n| n.cloned()).collect())
}

/// 写成数或者写成字的整数（[`Kind::Integer`] 那一格读过以后的值）。
pub(super) fn lenient(node: Option<&Node>) -> Option<i64> {
    match node.map(|n| &n.v) {
        Some(Val::Num(raw)) => raw.parse().ok(),
        Some(Val::Str(text)) => text.trim().parse().ok(),
        _ => None,
    }
}

/// 可以写哪几个的那半句（CT-18）。
fn one_of(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    match quoted.as_slice() {
        [one] => one.clone(),
        [a, b] => format!("{a} or {b}"),
        all => format!("one of {}", all.join(", ")),
    }
}

/// 给的值怎么写进参数不对的那半句（CT-18）：只许几个字的那一格写字本身，别的带上种类；太长的字截到 [`SHOWN_CHARS`] 个。
fn given(kind: Kind, v: &Val) -> String {
    match v {
        Val::Str(s) => {
            let mut shown: String = s.chars().take(SHOWN_CHARS).collect();
            if shown.len() < s.len() {
                shown.push('…');
            }
            match kind {
                Kind::Variant(_) => format!("`{shown}`"),
                _ => format!("the string `{shown}`"),
            }
        }
        Val::Num(raw) => format!("the number `{raw}`"),
        Val::Bool(b) => format!("`{b}`"),
        Val::Null => "`null`".to_owned(),
        Val::Arr(_) => "an array".to_owned(),
        Val::Obj(_) => "an object".to_owned(),
    }
}

/// 参数不对的那半句里给的字最多写几个字。
const SHOWN_CHARS: usize = 40;

/// 模板换上字段（不转义：这半句整个再填进 `common/bad-args.txt`，在那里转义一遍）。
fn plain(template: &str, fields: &[(&str, &str)]) -> String {
    let mut out = template.to_owned();
    for (k, v) in fields {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

/// 必须写的一格没写（CT-18，`common/arg-missing.txt`）。
pub(super) fn arg_missing(name: &str) -> String {
    plain(text!("common/arg-missing.txt"), &[("name", name)])
}

/// 一格写的不是要的（CT-18，`common/arg-takes.txt`）：`wanted` 是这一格要什么，`got` 是给的是什么。
pub(super) fn arg_takes(name: &str, wanted: &str, got: &str) -> String {
    plain(
        text!("common/arg-takes.txt"),
        &[("name", name), ("kind", wanted), ("got", got)],
    )
}

/// 同一格写了两遍（CT-18，`common/arg-twice.txt`）。
fn arg_twice(name: &str) -> String {
    plain(text!("common/arg-twice.txt"), &[("name", name)])
}

/// 写成字的值（`history` 自己读的几格用，CT-18）：同 [`Typed::read`] 里的写法。
pub(super) fn got_string(s: &str) -> String {
    given(Kind::Str, &Val::Str(s.to_owned()))
}

/// 照旧程序的 serde 读一件工具的参数（`shell`、`jobs`、`subagent`，同 [`Typed`]）：照参数格式修正以后读不过的交回参数不对的那半句
/// （[`Typed::read`]）；读得过的、不是一个 JSON 对象的是 `None`（后者 `tools.rs` 先拦）。
pub(super) fn serde_error(name: &str, arguments: &str, wants: &[Want]) -> Option<String> {
    let text = super::repaired(name, arguments)?;
    let typed = Typed::of(&text)?;
    typed.read(&typed.root, wants).err()
}

/// 一格（[`Want`]），没有别名。
pub(super) const fn want(name: &'static str, kind: Kind, required: bool) -> Want {
    Want {
        name,
        aliases: &[],
        kind,
        required,
    }
}

/// 一个字的值；不是字的是空的。
pub(super) fn text(node: Option<&Node>) -> Option<&str> {
    match node {
        Some(Node { v: Val::Str(s), .. }) => Some(s),
        _ => None,
    }
}

/// 一个整数的值。
pub(super) fn integer(node: Option<&Node>) -> Option<i64> {
    match node {
        Some(Node {
            v: Val::Num(raw), ..
        }) => raw.parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::closeness;

    #[test]
    fn near_names_are_scored_like_the_old_program() {
        assert_eq!(closeness("a.txt", "a.txt"), Some(0));
        assert_eq!(closeness("notes.md", "notes.txt"), Some(1));
        assert_eq!(closeness("a.tx", "a.txt"), Some(1), "主名一样");
        assert_eq!(closeness("a.txt", "b.txt"), Some(2), "照整个名字的长短算");
        assert_eq!(closeness("readme.md", "readme.mx"), Some(1));
        assert_eq!(closeness("notes.txt", "nates.txt"), Some(2));
        assert_eq!(closeness("a.b", "a.c"), Some(1), "主名一样的不看长短");
        assert_eq!(closeness("ab", "cd"), None, "太短的不照改几个字算");
        assert_eq!(closeness("config.jso", "config.json"), Some(1));
        assert_eq!(closeness("nope.txt", "nonl.txt"), Some(3));
    }
}
