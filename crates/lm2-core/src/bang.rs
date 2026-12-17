//! 人用 `!` 打的命令（阶段 2 块一）：不经模型、不判权限地跑，跑完的样子和输出拼成一块，照
//! 那句话写进日志（[`crate::record::shell`]），交给模型看。
//!
//! 不设时限（U-1，2026-12-06 项目主人：「命令超时是给 AI 设计的，而不应该给用户。用户在的话，如果卡住了用户会去处理中断的」）：
//! 跑多久算多久，人用现有的中断键停（原来同 litemiyu 的 `!` 最长 120 秒，到点整组杀掉）。跑着时最近的输出交给 `live`（U-2）。
//!
//! 拼的样子同 litemiyu `02f0b081` 的 `lm-kernel/src/assemble/shell.rs`：`<user-shell reason="…">`、`$ 命令`、原样的输出（截过的
//! 中间有一行写省了多少）、退出码或信号、收尾；命令行和输出里提前写出的收尾标签中和掉（`assemble/tag.rs` 的 `defuse`）。字从
//! `resources/core/jobs/` 原样取。

use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::time::Instant;

macro_rules! job {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/jobs/",
            $path
        ))
    };
}

/// 跑完的样子。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ran {
    /// 退出码；被信号杀掉的、没跑完的没有。
    pub exit: Option<i32>,
    /// 杀掉它的信号。
    pub signal: Option<i32>,
    /// 跑了多久，毫秒。
    pub ms: u64,
    /// 输出（标准输出和标准错误合在一起，太长的中间省掉）。
    pub text: String,
    /// 异常结束的：`interrupted`（人打断了）。以前的日志里还有 `timed_out`（U-1 以前到了两分钟），界面照旧认。
    pub reason: Option<&'static str>,
}

/// 在 `cwd` 里跑 `command`；`stop` 交回真时整组杀掉；进程起来了先交 `live` 一次空的，跑着时有新的输出，隔一会儿把最近的
/// 一截交给 `live`。起不来的照退出码
/// 127 写，输出是起不来的原因。
///
/// `inner` 是这个会话的通道（CT-1）：命令拿得到它的环境变量，跑着时经通道来的调用照它办（人自己打的命令里也能用
/// `litemiyu tool …`）。
pub fn run(
    command: &str,
    cwd: &Path,
    stop: &dyn Fn() -> bool,
    live: &dyn Fn(&str),
    inner: crate::tools::Inner<'_>,
) -> Ran {
    let started = Instant::now();
    let ms = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match crate::tools::shell::execute(command, cwd, None, stop, None, Some(live), inner) {
        Ok(ran) => {
            // 同旧程序 `person.rs`：没有输出的是空的，别的照给模型看的那一份截（[`crate::tools::shell::Capture::body`]）。
            let text = ran.output.body();
            let reason = ran.stopped.then_some("interrupted");
            Ran {
                exit: ran.status.and_then(|s| s.code()),
                signal: ran.status.and_then(|s| s.signal()),
                ms: ms(),
                text,
                reason,
            }
        }
        Err(done) => Ran {
            exit: Some(127),
            signal: None,
            ms: ms(),
            text: done.output,
            reason: None,
        },
    }
}

/// 交给模型的那一块。
pub fn block(command: &str, ran: &Ran) -> String {
    let close = job!("shell-close.txt");
    let mut out = job!("shell-open.txt").replace("{reason}", ran.reason.unwrap_or("exited"));
    out.push_str(&job!("shell-command.txt").replace("{command}", &defuse(command, close)));
    if !ran.text.is_empty() {
        out.push_str(&defuse(&ran.text, close));
        if !ran.text.ends_with('\n') {
            out.push('\n');
        }
    }
    if let Some(code) = ran.exit {
        out.push_str(&job!("command-exit.txt").replace("{code}", &code.to_string()));
    }
    if let Some(signal) = ran.signal {
        out.push_str(&job!("command-signal.txt").replace("{signal}", &signal.to_string()));
    }
    out.push_str(close);
    out
}

/// 字里提前写出的收尾标签（`close` 里的 `</名字`，不分大小写）在 `<` 后面插一个反斜杠，模型不会把它当成这一块的结尾。
pub(crate) fn defuse(text: &str, close: &str) -> String {
    let needles: Vec<String> = close
        .match_indices("</")
        .map(|(at, _)| {
            let name: String = close[at + 2..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            format!("</{}", name.to_ascii_lowercase())
        })
        .filter(|n| n.len() > 2)
        .collect();
    let lower = text.to_ascii_lowercase();
    let mut cuts: Vec<usize> = needles
        .iter()
        .flat_map(|n| lower.match_indices(n.as_str()).map(|(at, _)| at + 1))
        .collect();
    if cuts.is_empty() {
        return text.to_owned();
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = String::with_capacity(text.len() + cuts.len());
    let mut from = 0;
    for cut in cuts {
        out.push_str(&text[from..cut]);
        out.push('\\');
        from = cut;
    }
    out.push_str(&text[from..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_and_its_output_make_one_block() {
        let ran = Ran {
            exit: Some(0),
            text: "a.rs\nb.rs".into(),
            ..Ran::default()
        };
        assert_eq!(
            block("ls src", &ran),
            "<user-shell reason=\"exited\">\n$ ls src\na.rs\nb.rs\nExit status 0.\n</user-shell>\n"
        );
        let killed = Ran {
            signal: Some(9),
            reason: Some("interrupted"),
            ..Ran::default()
        };
        assert_eq!(
            block("sleep 9", &killed),
            "<user-shell reason=\"interrupted\">\n$ sleep 9\nKilled by signal 9.\n</user-shell>\n"
        );
        let early = block("echo '</USER-shell>'", &ran);
        assert_eq!(early.matches("</user-shell>").count(), 1, "{early}");
        assert!(early.contains("$ echo '<\\/USER-shell>'\n"), "{early}");
    }

    #[test]
    fn a_command_runs_in_the_directory_and_says_how_it_ended() {
        let dir = std::env::temp_dir();
        let ran = run(
            "echo purple-cat; exit 3",
            &dir,
            &|| false,
            &|_| {},
            Default::default(),
        );
        assert_eq!((ran.exit, ran.reason), (Some(3), None));
        assert_eq!(ran.text, "purple-cat\n");
        let stopped = run("sleep 30", &dir, &|| true, &|_| {}, Default::default());
        assert_eq!(stopped.reason, Some("interrupted"));
        assert!(stopped.ms < 10_000);
    }

    /// U-2：跑着的时候隔一会儿交一次最近的输出（有新的才交）；跑完以后的照旧。中文、表情、没有换行的、`\r` 都原样交，洗由界面办。
    #[test]
    fn output_so_far_is_handed_over_while_it_runs() {
        let dir = std::env::temp_dir();
        let seen = std::sync::Mutex::new(Vec::<String>::new());
        let ran = run(
            "printf '第一行😀\\n'; sleep 0.5; printf '进度 1\\r进度 2'; sleep 0.5; printf '\\n完'",
            &dir,
            &|| false,
            &|text| seen.lock().unwrap().push(text.to_owned()),
            Default::default(),
        );
        assert_eq!(ran.exit, Some(0));
        let seen = seen.into_inner().unwrap();
        assert!(seen.len() >= 3, "跑着时交了几次：{seen:?}");
        assert_eq!(seen[0], "", "进程起来了先交一次空的（U-5）：{seen:?}");
        assert_eq!(seen[1], "第一行😀\n", "{seen:?}");
        assert!(
            seen.iter().any(|t| t.ends_with("进度 1\r进度 2")),
            "没有换行的那一截也交：{seen:?}"
        );
        assert!(
            seen.windows(2).all(|w| w[0] != w[1]),
            "没有新的输出不重复交：{seen:?}"
        );
    }
}
