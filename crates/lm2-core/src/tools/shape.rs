//! 参数规整成标准写法（2026-11-27 帮手五十三）：`view` 和旧日志里的 `read`、`write`、`edit`（CT-3b 删了这三件，旧调用照旧规整，
//! 界面照它画）为了迁就各家模型，认好几种写法（别名 `path`、
//! `filePath`、`oldString`、`oldText`、`newString`、`newText`、`replaceAll`；`edit` 顶层写一处的、`edits` 写成一个对象的）。
//! 认得的写法在这里换成标准的那一种：别名换成标准的字段名，`edit` 顶层写的一处收进 `edits` 数组，`edits` 是一个对象的包成数组；
//! 几格的名字、别名、种类只照各件工具自己的那一份（`view::WANTS`，删掉的三件在 [`super::removed`]），不另列。
//!
//! 照参数格式修正（[`super::json::repair`]）只认标准的位置；别的位置上写成字的布尔、整数（别名下的、顶层写一处的、`edits` 是对象
//! 里的、`edits` 外面多写的顶层 `replace_all`）在这里照那一格的种类还原，还原的范围同 [`super::json::restore`]。
//!
//! 只规整读得懂的：规整以前先照工具的读法（[`super::common::Typed`]，`edit` 照 [`super::removed::edit_readable`]）读一遍，读不懂的（缺字段、
//! 种类真不对、同一格标准名和别名都写了）原样交回，报错照旧。规整只换写法，改哪几处、哪一格算数和规整以前一样：`edits` 在的时候
//! 顶层写的那一处本来就不算数，规整时去掉。

use super::common::{Kind, Typed, Want};
use super::json::{self, Node, Val};

/// 一件工具的几格：顶层的、`edits` 里一处的（只有 `edit` 有）。没有别名、没有别的写法的工具不在这里。
fn tables(name: &str) -> Option<(&'static [Want], &'static [Want])> {
    match name {
        "read" => Some((&super::removed::READ, &[])),
        "view" => Some((&super::view::WANTS, &[])),
        "write" => Some((&super::removed::WRITE, &[])),
        "edit" => Some((&super::removed::EDIT, &super::removed::CHANGE)),
        _ => None,
    }
}

/// 顶层写一处时的几格（`removed::EDIT` 里 `edits` 后面那三格的标准名）。
const ONE: [&str; 3] = ["old_string", "new_string", "replace_all"];

// 测试里数参数的原文被整份抄、整份解了几个字节（这里抄树、[`super::Args::parse`] 解几格）：文件工具标准写法的参数一个都不抄
// （审计 L-4，`tests.rs` 的 `a_big_write_is_not_copied_on_the_way_in`）。
#[cfg(test)]
thread_local! {
    pub(super) static COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 把参数（已经照参数格式修正过的）规整成标准写法：交回规整过的值；本来就是标准写法的、读不懂的是 `None`。
pub(super) fn canonical(name: &str, node: &Node) -> Option<Node> {
    let (top, each) = tables(name)?;
    // 没有别名、没有要还原的格（`read`、`write` 平常的写法）：本来就是标准写法，交回同下面走完一样是 `None`，不抄一份树、
    // 再写两遍原文来比（审计 L-4，2026-12-04：32 MB 的 `write` 参数在这里同时多拿四份）。
    if each.is_empty() && standard(node, top) {
        return None;
    }
    #[cfg(test)]
    COPIED.with(|c| c.set(c.get() + node.end.saturating_sub(node.start)));
    let mut c = node.clone();
    restore(&mut c, top);
    if let Some(edits) = edits_mut(&mut c) {
        match &mut edits.v {
            Val::Arr(items) => items.iter_mut().for_each(|item| restore(item, each)),
            Val::Obj(_) => restore(edits, each),
            _ => {}
        }
    }
    let text = json::text(&c.v);
    let typed = Typed::of(&text)?;
    let readable = match name {
        "edit" => super::removed::edit_readable(&typed),
        _ => typed.read(&typed.root, top).is_ok(),
    };
    if !readable {
        return None;
    }
    rename(&mut c, top);
    if name == "edit" {
        gather(&mut c, each);
    }
    (json::text(&c.v) != json::text(&node.v)).then_some(c)
}

/// 对象 `node` 里没有别名，也没有 [`restore`] 会还原的格：[`restore`]、[`rename`] 什么都不改。不是对象的同样什么都不改。
fn standard(node: &Node, wants: &[Want]) -> bool {
    let Val::Obj(fields) = &node.v else {
        return true;
    };
    fields.iter().all(|(key, value)| {
        let Some(want) = wants
            .iter()
            .find(|w| w.name == key || w.aliases.contains(&key.as_str()))
        else {
            return true;
        };
        let restored = match (&value.v, declared(want.kind)) {
            (Val::Str(text), Some(kind)) => json::restore(kind, text.trim()).is_some(),
            _ => false,
        };
        want.name == key && !restored
    })
}

/// 对象里的 `edits`（写了 `null` 的不算）。
fn edits_mut(node: &mut Node) -> Option<&mut Node> {
    let Val::Obj(fields) = &mut node.v else {
        return None;
    };
    fields
        .iter_mut()
        .find(|(k, v)| k == "edits" && v.v != Val::Null)
        .map(|(_, v)| v)
}

/// 一格要的种类在参数格式里叫什么（[`json::restore`] 认的）；字、什么都行的不还原。
fn declared(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Bool => Some("boolean"),
        Kind::I64 | Kind::U64 => Some("integer"),
        // 几个固定的字里挑一个的（`jobs` 的 `action` 之类）本来就是字，不还原。
        // 写成字的整数（`Kind::Integer`）本来就认，不还原。
        Kind::Str | Kind::Any | Kind::Variant(_) | Kind::Integer => None,
    }
}

/// 对象 `node` 里照 `wants` 认得的几格（标准名、别名），写成字的照那一格的种类还原。
fn restore(node: &mut Node, wants: &[Want]) {
    let Val::Obj(fields) = &mut node.v else {
        return;
    };
    for (key, value) in fields {
        let Some(kind) = wants
            .iter()
            .find(|w| w.name == key || w.aliases.contains(&key.as_str()))
            .and_then(|w| declared(w.kind))
        else {
            continue;
        };
        if let Val::Str(text) = &value.v
            && let Some(restored) = json::restore(kind, text.trim())
        {
            value.v = restored;
        }
    }
}

/// 对象 `node` 里的别名换成标准的字段名（读得懂的才到这里：同一格不会标准名、别名都写了）。
fn rename(node: &mut Node, wants: &[Want]) {
    let Val::Obj(fields) = &mut node.v else {
        return;
    };
    for (key, _) in fields {
        if let Some(want) = wants.iter().find(|w| w.aliases.contains(&key.as_str())) {
            want.name.clone_into(key);
        }
    }
}

fn node(v: Val) -> Node {
    Node {
        v,
        start: 0,
        end: 0,
    }
}

/// `edit`：`edits` 是一个对象的包成数组，每一处的别名换掉，顶层写的那一处不算数、去掉；没有 `edits`、顶层写了一处的收进
/// `edits` 数组（照旧程序 `edit` 的读法：`old_string`、`new_string` 都是字才算一处）。
fn gather(root: &mut Node, each: &[Want]) {
    if let Some(edits) = edits_mut(root) {
        if matches!(edits.v, Val::Obj(_)) {
            let one = std::mem::replace(edits, node(Val::Null));
            *edits = node(Val::Arr(vec![one]));
        }
        if let Val::Arr(items) = &mut edits.v {
            items.iter_mut().for_each(|item| rename(item, each));
        }
        if let Val::Obj(fields) = &mut root.v {
            fields.retain(|(k, _)| !ONE.contains(&k.as_str()));
        }
        return;
    }
    let Val::Obj(fields) = &mut root.v else {
        return;
    };
    let text = |name: &str| {
        fields
            .iter()
            .any(|(k, v)| k == name && matches!(v.v, Val::Str(_)))
    };
    if !(text("old_string") && text("new_string")) {
        return;
    }
    let mut one = Vec::new();
    fields.retain(|(k, v)| {
        if ONE.contains(&k.as_str()) {
            if v.v != Val::Null {
                one.push((k.clone(), v.clone()));
            }
            return false;
        }
        k != "edits"
    });
    fields.push((
        "edits".to_owned(),
        node(Val::Arr(vec![node(Val::Obj(one))])),
    ));
}

#[cfg(test)]
mod tests;
