//! 经通道办的内层调用推给界面的那几条（CT-1d、CT-5，从 `relay.rs` 拆出来）。

use lm2_core::turn::Event;

use super::{human, status};
use crate::core::Push;

/// 一次内层调用推给界面的那一条（CT-1d）：`parent` 是外层调用的编号；人用 `!` 打的命令里的是空的，照 `shell`（那一条命令的序号）挂。
pub(in crate::core::engine) fn inner_push(
    parent: &str,
    shell: Option<u64>,
    (id, name, args): (&str, &str, &str),
    cwd: &str,
) -> Push {
    Push::Inner {
        call: parent.to_owned(),
        shell,
        id: id.to_owned(),
        name: name.to_owned(),
        args: args.to_owned(),
        cwd: cwd.to_owned(),
    }
}

/// 回合交出的内层调用的开始、跑完（CT-5）换成推给界面的那一条；别的事件是 `None`。`cancelled`：这时人打断了（跑完没成的照它算
/// 「被打断」）。
pub(in crate::core::engine) fn inner_event(
    e: &Event<'_>,
    shell: Option<u64>,
    cancelled: bool,
) -> Option<Push> {
    match *e {
        Event::Inner {
            parent,
            id,
            name,
            args,
            cwd,
        } => Some(inner_push(
            parent,
            shell,
            (id, name, args),
            // 不是 UTF-8 的目录日志里不记（`record::inner_pieces`），这里同样不交：看着和重开画得一样。
            cwd.and_then(std::path::Path::to_str).unwrap_or_default(),
        )),
        Event::InnerDone {
            parent,
            id,
            ok,
            output,
            said,
        } => Some(Push::InnerDone {
            call: parent.to_owned(),
            shell,
            id: id.to_owned(),
            status: status(ok, cancelled && !ok, said.map(|s| s.key)),
            text: output.to_owned(),
            said: said.map(human),
        }),
        _ => None,
    }
}
