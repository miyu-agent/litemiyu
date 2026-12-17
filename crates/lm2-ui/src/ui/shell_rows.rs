//! 你用 `!` 打的命令（蓝图 `tui.md`「人自己跑命令 `!`」第 4 条，排期第 21 条）：竖线照你说的话，「! 命令行」强调色；下面一块
//! 输出（暗色，长的只留头尾，中间写省了几行）；跑着时末尾转圈，跑完一行暗字「退出码 0 · 1.2s」，非 0 的、被信号杀的、超时的
//! （U-1 以前的日志里才有）红字，被打断、程序退出过没跑完的暗字。
//!
//! 跑着时转圈那一行上面是最近的输出（U-2，`Push::ShellLive`）：洗过（转义序列去掉、回车覆盖的只留最后一段、制表符展开，同
//! 后台面板的 `jobs/clean.rs`），照宽度折行，只留最后 [`LIVE`] 行，暗色。引擎隔 100 毫秒、有新输出才交一次。
//!
//! 跑完的那一段同样洗过再画（U-5：原来只去掉控制字，颜色转义剩下 `[32m`、回车覆盖的进度和下一行连在一起）。只改画法，
//! 交给模型的原文（`<user-shell>`）一个字节不动。被打断时还没有输出的，写一行「没有输出」。

use ratatui::style::Style;
use ratatui::text::Span;

use super::rows::{Ctx, Row};
use crate::core::ShellRan;
use crate::input::wrap_words;
use crate::theme;
use crate::transcript::{Entry, Shell};

/// 输出留头尾各几行。
const KEEP: usize = 10;

/// 跑着时最近的输出画几行（U-2）。
const LIVE: usize = 10;

/// 排成的行。
pub fn rows(entry: &Entry, shell: &Shell, ctx: &Ctx) -> Vec<Row> {
    let bar = Span::styled(ctx.config.layout.user_bar.clone(), theme::user_bar());
    let line = |content: Vec<Span<'static>>| ctx.row(bar.clone(), content);
    let mut out = vec![line(Vec::new())];
    let width = ctx.width.saturating_sub(2).max(1);
    let command = entry.text.trim_matches('\n');
    for (n, l) in wrap_words(command, width).iter().enumerate() {
        let lead = if n == 0 { "! " } else { "  " };
        out.push(line(vec![
            Span::styled(lead, theme::accent()),
            Span::styled(command[l.start..l.end].to_string(), theme::accent()),
        ]));
    }
    match &shell.ran {
        Some(ran) => {
            out.extend(output(ran, ctx).into_iter().map(|s| line(vec![s])));
            let (text, style) = status(ran, ctx);
            out.push(line(vec![Span::styled(text, style)]));
        }
        None if !entry.queued => {
            if let Some(text) = &shell.live {
                out.extend(live(text, ctx).into_iter().map(|s| line(vec![s])));
            }
            let running = &ctx.config.text().shell.running;
            let spin = super::live::spin(&ctx.config.timeline.spinner, theme::dim(), |_| {
                format!(" {running}")
            });
            out.push(line(vec![spin]));
        }
        None => {}
    }
    // 命令里经通道办的内层调用（CT-1d、CT-5）：照原生工具的样子一步一行（同外层 `shell` 那一步下面的标题），暗色。这一块点不开，
    // 不收成一行。
    let width = ctx.width.saturating_sub(4).max(1);
    for step in &shell.inner.0 {
        out.push(line(super::timeline::inner_title(step, width, ctx)));
    }
    out.push(line(Vec::new()));
    out
}

/// 输出，一行一段：洗过（[`crate::jobs::clean::clean`]，同跑着时）、照宽度折行；多于头尾各 [`KEEP`] 行的中间写省了几行。
/// 被打断时还没有输出的写「没有输出」。
fn output(ran: &ShellRan, ctx: &Ctx) -> Vec<Span<'static>> {
    let dim = |s: String| Span::styled(s, theme::dim());
    let text = crate::jobs::clean::clean(&ran.text, ctx.config.layout.tab);
    let text = text.trim_end_matches('\n');
    if text.trim().is_empty() {
        return match ran.reason.as_deref() {
            Some("interrupted") => vec![dim(ctx.config.text().shell.no_output.clone())],
            _ => Vec::new(),
        };
    }
    let width = ctx.width.max(1);
    let lines: Vec<String> = wrap_words(text, width)
        .iter()
        .map(|l| text[l.start..l.end].to_string())
        .collect();
    if lines.len() <= 2 * KEEP {
        return lines.into_iter().map(dim).collect();
    }
    let skipped = lines.len() - 2 * KEEP;
    let note = ctx
        .config
        .text()
        .omitted
        .replace("{count}", &skipped.to_string());
    let mut out: Vec<Span<'static>> = lines[..KEEP].iter().cloned().map(dim).collect();
    out.push(dim(note));
    out.extend(lines[lines.len() - KEEP..].iter().cloned().map(dim));
    out
}

/// 跑着时最近的输出（U-2）：洗过、折行，最后 [`LIVE`] 行，暗色。末尾的空行不画。
fn live(text: &str, ctx: &Ctx) -> Vec<Span<'static>> {
    let clean = crate::jobs::clean::clean(text, ctx.config.layout.tab);
    let clean = clean.trim_end_matches('\n');
    if clean.trim().is_empty() {
        return Vec::new();
    }
    let width = ctx.width.max(1);
    let lines: Vec<String> = wrap_words(clean, width)
        .iter()
        .map(|l| clean[l.start..l.end].to_string())
        .collect();
    let skip = lines.len().saturating_sub(LIVE);
    lines
        .into_iter()
        .skip(skip)
        .map(|l| Span::styled(l, theme::dim()))
        .collect()
}

/// 跑完那一行：写什么、什么颜色。
fn status(ran: &ShellRan, ctx: &Ctx) -> (String, Style) {
    let words = &ctx.config.text().shell;
    let elapsed = crate::meter::seconds(std::time::Duration::from_millis(
        ran.duration_ms.unwrap_or_default(),
    ));
    match (ran.reason.as_deref(), ran.exit, ran.signal) {
        (Some("timed_out"), ..) => (words.timed_out.clone(), theme::error()),
        (Some("interrupted"), ..) => (words.interrupted.clone(), theme::dim()),
        (Some("aborted"), ..) => (words.aborted.clone(), theme::dim()),
        (_, Some(code), _) => (
            words
                .exited
                .replace("{code}", &code.to_string())
                .replace("{elapsed}", &elapsed),
            if code == 0 {
                theme::dim()
            } else {
                theme::error()
            },
        ),
        (_, None, Some(signal)) => (
            words
                .signal
                .replace("{signal}", &signal.to_string())
                .replace("{elapsed}", &elapsed),
            theme::error(),
        ),
        _ => (words.aborted.clone(), theme::dim()),
    }
}
