//! 删掉了的三件文件工具（`read`、`write`、`edit`，CT-3b 2026-12-14）的参数写法：旧日志里还有它们的调用，界面、命令行、ACP 照
//! 规整过的参数画文件名和改动（[`super::canonical`]，规整在 [`super::shape`]），所以几格的名字、别名、种类留在这里，和它们当年的
//! 读法一样（旧程序的 `Args`、`Edits`、`Change`）。

use super::common::{Kind, Typed, Want};
use super::json::Val;

const fn want(
    name: &'static str,
    aliases: &'static [&'static str],
    kind: Kind,
    required: bool,
) -> Want {
    Want {
        name,
        aliases,
        kind,
        required,
    }
}

/// `read` 的几格。
pub(super) const READ: [Want; 3] = [
    want("file_path", &["path", "filePath"], Kind::Str, true),
    want("offset", &[], Kind::I64, false),
    want("limit", &[], Kind::I64, false),
];

/// `write` 的几格。
pub(super) const WRITE: [Want; 2] = [
    want("file_path", &["path", "filePath"], Kind::Str, true),
    want("content", &[], Kind::Str, true),
];

/// `edit` 参数对象的几格：`edits` 之外，照 Claude Code 写在顶层的一处也认。
pub(super) const EDIT: [Want; 5] = [
    want("file_path", &["path", "filePath"], Kind::Str, true),
    want("edits", &[], Kind::Any, false),
    want("old_string", &["oldString", "oldText"], Kind::Str, false),
    want("new_string", &["newString", "newText"], Kind::Str, false),
    want("replace_all", &["replaceAll"], Kind::Bool, false),
];

/// `edit` 的 `edits` 里一处的几格。
pub(super) const CHANGE: [Want; 3] = [
    want("old_string", &["oldString", "oldText"], Kind::Str, true),
    want("new_string", &["newString", "newText"], Kind::Str, true),
    want("replace_all", &["replaceAll"], Kind::Bool, false),
];

/// 一次 `edit` 的参数照它当年的读法读不读得懂（serde 的规矩，[`Typed`]）：`edits` 是一串、每一项都读得懂，或者写成一个读得懂的
/// 对象（旧程序 `#[serde(untagged)] enum Edits`）；没写 `edits` 的照顶层那几格。
pub(super) fn edit_readable(typed: &Typed) -> bool {
    let Ok(got) = typed.read(&typed.root, &EDIT) else {
        return false;
    };
    let Some(node) = got[1] else {
        return true;
    };
    let one = |n| typed.read(n, &CHANGE).is_ok();
    let many = match &node.v {
        Val::Arr(items) => items.iter().all(one),
        _ => false,
    };
    many || one(node)
}
