//! `schedule_wakeup` 的参数怎么读（阶段 3 P6；跑在 [`crate::schedule::tool`]）。从 `tools.rs` 挪出来：那一份超了 500 行。

use lm2_json::Reader;

use super::common::{Kind, Want, serde_error, want};
use super::{Args, Done, Port};

/// `schedule_wakeup` 的参数（同旧程序 `schedule/wakeup.rs` 的 `Args`，都能不写）。
pub(super) fn run(arguments: &str, args: &Args, port: Option<&Port<'_>>) -> Result<Done, Done> {
    // 照旧程序的 serde 读（C-8、C-307：`delay_seconds` 是 i64，`prompt`、`reason` 是字，`stop` 是布尔）：种类不对的照它报参数不对，
    // 不当没写。旧程序这件工具报参数不对用循环那一份的 `common/bad-args`。
    const WANTS: [Want; 4] = [
        want("delay_seconds", Kind::I64, false),
        want("prompt", Kind::Str, false),
        want("reason", Kind::Str, false),
        want("stop", Kind::Bool, false),
    ];
    if let Some(why) = serde_error(crate::schedule::NAME, arguments, &WANTS) {
        return Err(crate::schedule::bad_args(&why));
    }
    let mut delay = args
        .num("delay_seconds")
        .map(|n| i64::try_from(n).unwrap_or(i64::MAX));
    // 负的照最短的（`Args` 只认非负的整数）：另读一遍原文。
    if delay.is_none()
        && let Some(n) = negative(arguments, "delay_seconds")
    {
        delay = Some(n);
    }
    let port = port.and_then(|p| p.wakeups).map(|w| &**w);
    Ok(crate::schedule::tool(
        delay,
        args.str("prompt"),
        args.str("reason"),
        args.flag("stop"),
        port,
    ))
}

/// 参数 `key` 写成负的整数时的值。
fn negative(arguments: &str, key: &str) -> Option<i64> {
    let mut found = None;
    let mut src = arguments.as_bytes();
    let mut r = Reader::new(&mut src);
    let _ = r.object(&mut |k, r| match (k == key, r.peek()?) {
        (true, Some(lm2_json::Token::Number)) => r.i64().map(|n| found = Some(n)),
        _ => r.skip(),
    });
    found
}
