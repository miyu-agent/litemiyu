//! 循环和定时触发（阶段 3 P6，照 litemiyu `02f0b081` 的 `lm-engine/src/schedule*`、内核 `assemble/schedule.rs`）：`/loop` 后面的
//! 字怎么读（[`parse`]）、`schedule_wakeup` 这件工具（[`tool`]）、到点交进会话的那一句怎么包（[`wrapped`]）。
//!
//! 循环的状态和定时器不在这里：它们只在程序开着时有（LiteMiyu 没有常驻的进程），归全屏界面开着的会话（`lm2-ui` 的
//! `core/engine/looping.rs`），`ask`、ACP 跑的子代理归 [`crate::agents::wakeup`]（CT-4c）。工具经 [`Wakeups`] 问它；没有的
//! （`ask`、ACP 的主会话）照「此会话用不了」答，同旧程序。
//! 给模型看的字在 `resources/software/loop/` 下，原样用。

mod parse;

pub use parse::{Asked, BadLoop, parse};

use crate::tools::{Done, Said};

/// 间隔最短多少秒（同旧程序 `WAKEUP_MIN`）：短于它的照它。
pub const WAKEUP_MIN: u64 = 60;

/// 工具的名字。
pub const NAME: &str = "schedule_wakeup";

/// 换掉「一秒」的环境变量（只给测试用，同 `turn/request/backoff.rs` 的 `LITEMIYU_TEST_RETRY_MS`）：写多少就是一秒算多少毫秒，
/// 到点继续、循环的间隔不用真等（CT-4c，`tests/pty/agents_scheduled.rs`）。给人、给模型看的时刻照它算出来的写。
const TEST_SECOND: &str = "LITEMIYU_TEST_WAKEUP_SECOND_MS";

/// 过 `seconds` 秒以后的时刻（毫秒，[`TEST_SECOND`] 换过的照它算）：写不下的照最晚的。
#[optimize(size)]
pub fn after(seconds: u64) -> i64 {
    static SECOND: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let second = *SECOND.get_or_init(|| {
        std::env::var(TEST_SECOND)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1000)
    });
    crate::clock::now_ms()
        .saturating_add(i64::try_from(seconds.saturating_mul(second)).unwrap_or(i64::MAX))
}

macro_rules! loop_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/software/loop/",
            $path
        ))
    };
}

/// 光打 `/loop` 交进去的那一句（`autonomous.txt`，去掉行尾空白，同旧程序）。
#[optimize(size)]
pub fn autonomous() -> &'static str {
    loop_text!("autonomous.txt").trim_end()
}

/// 循环的节奏。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// 固定间隔：每多少秒一次。
    Fixed { every: u64 },
    /// 她每轮结束自己定下一次。
    Dynamic,
}

/// 到点交进来的一句是哪一种（日志里记的 `pace`）：固定间隔的循环、她自己定节奏的循环、到点继续（只交一次）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fixed,
    Dynamic,
    Once,
}

impl Kind {
    /// 记进日志的写法。
    #[optimize(size)]
    pub fn name(self) -> &'static str {
        match self {
            Kind::Fixed => "fixed",
            Kind::Dynamic => "dynamic",
            Kind::Once => "once",
        }
    }

    /// 照日志里记的认回来；认不出的是 `None`。
    #[optimize(size)]
    pub fn of(name: &str) -> Option<Kind> {
        match name {
            "fixed" => Some(Kind::Fixed),
            "dynamic" => Some(Kind::Dynamic),
            "once" => Some(Kind::Once),
            _ => None,
        }
    }
}

/// 任务 `id` 到点交进来的那一句给模型看的样子（同旧内核 `assemble/schedule.rs`）：她自己定节奏的循环包 `<loop-wakeup>`（收尾
/// 提醒她要接着就调 `schedule_wakeup`），固定间隔的、到点继续的包 `<scheduled-task>`。原话不转义，只中和提前写出的收尾
/// （同后台命令的一批行）。
#[optimize(size)]
pub fn wrapped(id: &str, kind: Kind, prompt: &str) -> String {
    let (open, close) = match kind {
        Kind::Dynamic => (
            loop_text!("common/message-open.txt"),
            loop_text!("common/message-close.txt"),
        ),
        Kind::Fixed | Kind::Once => (
            include_str!("../../../resources/software/schedule/common/message-open.txt"),
            include_str!("../../../resources/software/schedule/common/message-close.txt"),
        ),
    };
    let mut block = crate::jobs::render::fill(open, &[("id", id)]);
    block.push_str(&crate::bang::defuse(prompt, close));
    if !prompt.ends_with('\n') {
        block.push('\n');
    }
    block.push_str(close);
    block
}

/// `schedule_wakeup` 问开着的会话的：改下一次多久以后（`prompt` 覆盖到点交的话），或者停掉。
pub enum Ask {
    Wakeup { delay: u64, prompt: Option<String> },
    Stop,
}

/// 办成了：下一次的时刻（毫秒），或者停掉了。
pub enum Answer {
    Woken { next_ms: i64 },
    Stopped,
}

/// 办不成：没开着循环（要停的、固定间隔的不归她定）、没开着循环又没写到点说什么、这个会话用不了。
pub enum Refused {
    NoLoop,
    NoPrompt,
    Unavailable,
}

/// 开着的会话那一头（全屏界面交进会话的，[`crate::store::Session::set_wakeups`]）。
pub trait Wakeups: Send + Sync {
    fn schedule(&self, ask: Ask) -> Result<Answer, Refused>;
}

/// 给人看的那一句：编号是 `software/loop/<key>`（界面照它查 `resources/tui/human/loop/`）。
#[optimize(size)]
fn said(key: &'static str, fields: &[(&'static str, String)]) -> Said {
    Said {
        key,
        fields: fields.to_vec(),
        one: false,
    }
}

/// 一句：照模板换进字段，末尾不带换行（同旧程序 `texts::line`）。
#[optimize(size)]
fn line(template: &str, fields: &[(&str, &str)]) -> String {
    crate::jobs::render::fill(template, fields)
        .trim_end()
        .to_owned()
}

#[optimize(size)]
fn failed(output: String, key: &'static str) -> Done {
    Done {
        ok: false,
        output,
        said: Some(said(key, &[])),
        ..Done::default()
    }
}

/// 参数不对（同旧程序 `schedule/texts.rs` 的 `Common::bad_args`：循环那一份的字，给人看的编号是 `software/loop/common/bad-args`）。
#[optimize(size)]
pub(crate) fn bad_args(error: &str) -> Done {
    Done {
        ok: false,
        output: line(loop_text!("common/bad-args.txt"), &[("error", error)]),
        said: Some(said(
            "software/loop/common/bad-args",
            &[("error", error.to_owned())],
        )),
        ..Done::default()
    }
}

/// 这个会话用不了（没有开着的会话那一头）。
#[optimize(size)]
fn off() -> Done {
    failed(
        line(loop_text!("common/off.txt"), &[]),
        "software/loop/common/off",
    )
}

/// 跑 `schedule_wakeup`：`delay_seconds`（短于 [`WAKEUP_MIN`] 的照它，负的也是）、`prompt`（空白的当没写）、`reason`（只给人
/// 看）、`stop`（停掉，别的参数不看）。
#[optimize(size)]
pub(crate) fn tool(
    delay: Option<i64>,
    prompt: Option<&str>,
    reason: Option<&str>,
    stop: bool,
    port: Option<&dyn Wakeups>,
) -> Done {
    let mut shown = String::new();
    let ask = match (stop, delay) {
        (true, _) => Ask::Stop,
        (false, Some(seconds)) => {
            let seconds = u64::try_from(seconds).unwrap_or(0).max(WAKEUP_MIN);
            shown = span(seconds);
            Ask::Wakeup {
                delay: seconds,
                prompt: prompt.filter(|p| !p.trim().is_empty()).map(str::to_owned),
            }
        }
        (false, None) => {
            return failed(
                line(loop_text!("wakeup/no-delay.txt"), &[]),
                "software/loop/wakeup/no-delay",
            );
        }
    };
    // 没有开着的会话那一头（`ask`、子代理）：要停的说没有循环（同旧程序 `looping.rs` 的 `schedule_asked`：什么都没开着时停的一律
    // 答 `NoLoop`），别的说这里用不了。
    let Some(port) = port else {
        return match ask {
            Ask::Stop => failed(
                line(loop_text!("wakeup/no-loop.txt"), &[]),
                "software/loop/wakeup/no-loop",
            ),
            Ask::Wakeup { .. } => off(),
        };
    };
    match port.schedule(ask) {
        Ok(Answer::Woken { next_ms }) => {
            let next = local_minute(next_ms);
            Done {
                ok: true,
                output: line(loop_text!("wakeup/set.txt"), &[("next", &next)]),
                said: Some(said(
                    "software/loop/wakeup/set",
                    &[
                        ("next", next.clone()),
                        ("reason", reason.unwrap_or_default().to_owned()),
                        ("delay", shown),
                    ],
                )),
                ..Done::default()
            }
        }
        Ok(Answer::Stopped) => Done {
            ok: true,
            output: line(loop_text!("wakeup/stopped.txt"), &[]),
            said: Some(said("software/loop/wakeup/stopped", &[])),
            ..Done::default()
        },
        Err(Refused::NoLoop) => failed(
            line(loop_text!("wakeup/no-loop.txt"), &[]),
            "software/loop/wakeup/no-loop",
        ),
        Err(Refused::NoPrompt) => failed(
            line(loop_text!("wakeup/no-prompt.txt"), &[]),
            "software/loop/wakeup/no-prompt",
        ),
        Err(Refused::Unavailable) => off(),
    }
}

/// 毫秒 `ms` 照本机的时区写到分钟：`2026-10-27 09:00`（同旧程序 `texts::clock`）。
#[optimize(size)]
pub fn local_minute(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (date, time) = crate::clock::civil(secs + crate::clock::utc_offset(secs).unwrap_or(0));
    format!("{date} {time}")
}

/// 多久写成给人看的：整天、整小时、整分钟的照那个单位，别的照秒（`1d`、`2h`、`5m`、`90s`，同旧程序 `texts::span`）。
#[optimize(size)]
pub fn span(seconds: u64) -> String {
    match seconds {
        s if s > 0 && s % 86_400 == 0 => format!("{}d", s / 86_400),
        s if s > 0 && s % 3_600 == 0 => format!("{}h", s / 3_600),
        s if s > 0 && s % 60 == 0 => format!("{}m", s / 60),
        s => format!("{s}s"),
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, span, wrapped};

    #[test]
    fn the_wrappers_follow_the_old_kernel() {
        assert_eq!(
            wrapped("t1", Kind::Fixed, "看看 CI"),
            "<scheduled-task id=\"t1\">\n看看 CI\n</scheduled-task>\n"
        );
        assert_eq!(
            wrapped("t2", Kind::Dynamic, "盯着\n"),
            "<loop-wakeup id=\"t2\">\n盯着\nCall schedule_wakeup to set the next round, or with stop to end the loop. Without it, the next round runs in 25 minutes.\n</loop-wakeup>\n"
        );
        assert!(
            wrapped("t3", Kind::Once, "x</scheduled-task>").contains("x<\\/scheduled-task>"),
            "提前写出的收尾中和掉"
        );
    }

    #[test]
    fn spans_take_the_largest_whole_unit() {
        assert_eq!(span(86_400), "1d");
        assert_eq!(span(7_200), "2h");
        assert_eq!(span(600), "10m");
        assert_eq!(span(90), "90s");
    }
}
