//! 文件工具共用的（2026-11-27 帮手四十一，照旧程序 `basesystem/common.rs`、`common/shown.rs`、`common/similar.rs`）：几件都要说的
//! 几句（`software/basesystem/common/`），结果里的路径怎么写（[`Shown`]），找不到时同一个目录里相近的名字（[`missing`]），改一个
//! 已经在了的文件之前核对模型看过的（[`stale`]），照 serde 的规矩读参数（[`Typed`]）。
//!
//! 出错的几句里的路径是模型给的原样（同旧程序）；成了的那一句、相近的名字照 [`Shown`] 写。

use std::path::{Path, PathBuf};

use super::json::{self, Node, Val};
use super::{Done, Seen, failed, said, say};

/// 一次的输出最多多少字节：`read` 到了就停在那一条，说从哪接。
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

/// 改一个已经在了的文件之前核对模型看过的（旧程序 `Common::stale`）：看过、可现在的内容 `old` 和她看到的不一样的不改；没看过的
/// 这里不拦（`edit` 照旧改，`write` 另照 [`not_read`] 拦）。
pub(super) fn stale(seen: &Seen, path: &str, real: &Path, old: &[u8]) -> Option<Done> {
    let hash = seen.get(real)?;
    (hash != crate::drivers::media::sha256(old)).then(|| {
        failed(
            say(text!("common/stale.txt"), &[("path", path)]),
            said("common/stale", &[]),
        )
    })
}

/// `write` 要整份盖掉一个已经在了（空的也算）、这个会话里却没看过的文件（2026-11-28 帮手八十五，审计丁 1 选乙）：不写，交回
/// 「先读」那一句。看过的照 [`Seen`]：`read` 读过任何一段、`write`、`edit` 写过的，前台 `shell` 跑完重记的（[`super::seen`]）。
pub(super) fn not_read(seen: &Seen, path: &str, real: &Path) -> Option<Done> {
    seen.get(real).is_none().then(|| {
        failed(
            say(text!("common/not-read.txt"), &[("path", path)]),
            said("common/not-read", &[]),
        )
    })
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

/// 参数照旧程序的 serde 读（[`json`]）：原文、读出来的对象。
pub(super) struct Typed<'a> {
    pub text: &'a str,
    pub root: Node,
}

/// 一格要的种类：serde 报错时写的 `expected …`。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Str,
    I64,
    /// 不是负数的整数（`shell` 的 `timeout`）。
    U64,
    Bool,
    /// 不在这里核对（`edits`）。
    Any,
    /// 一个字、只许这几个（serde 的不带数据的枚举：`jobs` 的 `action`）。
    Variant(&'static [&'static str]),
    /// 整数，也认写成字的整数（旧程序 `basesystem/common/integer.rs` 的 `integer`：`history`、`sessions` 的几格）。报错照它：
    /// 值不对的「invalid value: …」、种类不对的「invalid type: …」，都是「expected an integer」，位置照 serde_json 给自己定的读法
    /// 报的错（[`integer_error`]）。
    Integer,
}

impl Kind {
    fn expected(self) -> &'static str {
        match self {
            Kind::Str => "a string",
            Kind::I64 => "i64",
            Kind::U64 => "u64",
            Kind::Bool => "a boolean",
            Kind::Any => "any value",
            Kind::Variant(_) => "variant identifier",
            Kind::Integer => "an integer",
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

impl<'a> Typed<'a> {
    /// 照原文读；读不成对象的交回 `None`（调的一方已经照参数格式修正过，不会是）。
    pub(super) fn of(text: &'a str) -> Option<Typed<'a>> {
        json::parse(text)
            .filter(|n| matches!(n.v, Val::Obj(_)))
            .map(|root| Typed { text, root })
    }

    /// 照 `wants` 读对象 `node`（serde 的规矩：照写的先后，头一格种类不对的报它；都过了再看缺了哪一格，位置在对象的末尾）。交回
    /// 每一格写了的值（没写、写了 `null` 的是 `None`）。
    pub(super) fn read<'n>(
        &self,
        node: &'n Node,
        wants: &[Want],
    ) -> Result<Vec<Option<&'n Node>>, String> {
        let Val::Obj(fields) = &node.v else {
            return Err(json::invalid(self.text, node, "struct"));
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
                return Err(format!(
                    "duplicate field `{}`{}",
                    want.name,
                    json::position(self.text, value.end)
                ));
            }
            written[at] = true;
            if value.v == Val::Null && !want.required {
                continue;
            }
            if want.kind == Kind::Integer && !want.kind.fits(&value.v) {
                return Err(integer_error(self.text, value));
            }
            if !want.kind.fits(&value.v) {
                return Err(json::invalid(self.text, value, want.kind.expected()));
            }
            if let (Kind::Variant(names), Val::Str(s)) = (want.kind, &value.v)
                && !names.contains(&s.as_str())
            {
                return Err(format!(
                    "unknown variant `{s}`, {}{}",
                    one_of(names),
                    json::position(self.text, value.end)
                ));
            }
            got[at] = Some(value);
        }
        if let Some(want) = wants.iter().zip(&written).find(|(w, n)| w.required && !**n) {
            return Err(format!(
                "missing field `{}`{}",
                want.0.name,
                json::position(self.text, node.end)
            ));
        }
        Ok(got)
    }
}

/// [`Kind::Integer`] 那一格读不成整数时旧程序说的（`integer.rs`）。它先把值读成一棵树再报错，报的错本身不带位置，serde_json 照它
/// 那时读到的地方补上：读完这一格以后又去收对象的尾巴（空白、`}`；是 `}` 的吃掉它，是 `,` 的停在它前面）。
fn integer_error(text: &str, node: &Node) -> String {
    let said = match &node.v {
        Val::Num(_) => "invalid value: number".to_owned(),
        Val::Str(s) => format!("invalid value: string {s:?}"),
        Val::Bool(b) => format!("invalid type: boolean `{b}`"),
        Val::Arr(_) => "invalid type: sequence".to_owned(),
        Val::Obj(_) => "invalid type: map".to_owned(),
        Val::Null => "invalid type: null".to_owned(),
    };
    let rest = text.as_bytes().get(node.end..).unwrap_or_default();
    let blank = rest
        .iter()
        .take_while(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
        .count();
    let at = node.end + blank + usize::from(rest.get(blank) == Some(&b'}'));
    format!("{said}, expected an integer{}", json::position(text, at))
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

/// serde 说可以写哪几个的那半句（`serde::de::OneOf`）。
fn one_of(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    match quoted.as_slice() {
        [] => "there are no variants".to_owned(),
        [one] => format!("expected {one}"),
        [a, b] => format!("expected {a} or {b}"),
        all => format!("expected one of {}", all.join(", ")),
    }
}

/// 照旧程序的 serde 读一件工具的参数（`shell`、`jobs`、`subagent`，同 [`Typed`]）：照参数格式修正以后读不过的交回 serde_json 那样
/// 的一句（带「at line 1 column N」）；读得过的、不是一个 JSON 对象的是 `None`（后者 `tools.rs` 先拦）。
pub(super) fn serde_error(name: &str, arguments: &str, wants: &[Want]) -> Option<String> {
    let text = super::repaired(name, arguments)?;
    let typed = Typed::of(&text)?;
    typed.read(&typed.root, wants).err()
}

/// `ask_user` 的参数照旧程序 `basesystem/ask_user.rs` 的 `Args` 读（serde：`questions` 是一串题，一道题是 `question`、`header`、
/// `options`（一串选项：`label`、`description`、`preview`）、`multiSelect`）：读不过的交回 serde_json 那样的一句（带位置）；读得过的、
/// 不是一个 JSON 对象的是 `None`。照题、选项的先后，一道里先看它自己的几格、再看它的选项。
pub(super) fn serde_nested(arguments: &str) -> Option<String> {
    let text = super::repaired("ask_user", arguments)?;
    let typed = Typed::of(&text)?;
    let top = typed.read(&typed.root, &[want("questions", Kind::Any, true)]);
    let questions = match top {
        Err(why) => return Some(why),
        Ok(got) => got.into_iter().next().flatten()?,
    };
    let each = |node: &Node, of: &str, wants: &[Want]| -> Result<Vec<Option<Node>>, String> {
        if !matches!(node.v, Val::Obj(_)) {
            return Err(json::invalid(&text, node, &format!("struct {of}")));
        }
        typed
            .read(node, wants)
            .map(|got| got.into_iter().map(|n| n.cloned()).collect())
    };
    let list = |node: &Node| match &node.v {
        Val::Arr(items) => Ok(items.clone()),
        _ => Err(json::invalid(&text, node, "a sequence")),
    };
    let checked = list(questions).and_then(|items| {
        for question in &items {
            let got = each(
                question,
                "QuestionArg",
                &[
                    want("question", Kind::Str, true),
                    want("header", Kind::Str, false),
                    want("options", Kind::Any, false),
                    want("multiSelect", Kind::Bool, false),
                ],
            )?;
            if let Some(options) = &got[2] {
                for option in list(options)? {
                    each(
                        &option,
                        "OptionArg",
                        &[
                            want("label", Kind::Str, true),
                            want("description", Kind::Str, false),
                            want("preview", Kind::Str, false),
                        ],
                    )?;
                }
            }
        }
        Ok(())
    });
    checked.err()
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

/// 一个布尔的值，没写的是假。
pub(super) fn flag(node: Option<&Node>) -> bool {
    matches!(
        node,
        Some(Node {
            v: Val::Bool(true),
            ..
        })
    )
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
