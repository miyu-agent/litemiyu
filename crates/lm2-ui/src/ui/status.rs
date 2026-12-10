//! 输入框上面的一块（蓝图 `tui.md`「运行状态行和排队的消息」「提示」）：回答进行中是一个词（从词库挑，`pulse.rs`）
//! 连着一到三个点（跟着流光轮换，点那一段占满三格），空一格是这一轮的用时，词、点、用时一起被流光扫，再是重试；
//! 下面是排队的消息；提示是浮在上面的小框。

use crate::ui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use unicode_width::UnicodeWidthStr;

use super::rows::clip;
use crate::app::Seen;
use crate::config::Dots;
use crate::theme;

/// 画那一行：从词库挑的词连着一到三个点，空一格写这一轮的用时，再写重试。`pulse` 记着这一轮换到了哪个词。
pub fn draw(frame: &mut Frame, area: Rect, seen: &Seen, pulse: &mut crate::pulse::Pulse) {
    let transcript = &seen.talk.transcript;
    if transcript.running.is_none() {
        return;
    }
    // 这一帧的「现在」（`live.rs`：运行状态行的时间都从这里取，快路径照它重画这一行）。
    let now = super::live::pulse();
    let (Some(start), Some(ran)) = (transcript.running, transcript.ran(now)) else {
        return;
    };
    let line = pulse_line(
        (start, ran, now),
        seen.talk.transcript.beat(),
        seen.talk.transcript.retry.as_deref(),
        pulse,
        seen.config,
    );
    frame.render_widget(Paragraph::new(line), area);
}

/// 运行状态行的那一行：这一轮从 `start` 起跑、到 `now` 跑了 `ran`（等人确认、答题的不算，Miyu `17f15122`，
/// `transcript/waited.rs`）、出过 `beat` 件事，在重试的带着给人看的那一句。
pub fn pulse_line(
    (start, ran, now): (std::time::Instant, std::time::Duration, std::time::Instant),
    beat: usize,
    retry: Option<&str>,
    pulse: &mut crate::pulse::Pulse,
    config: &crate::config::Config,
) -> Line<'static> {
    let word = pulse
        .word_after(start, ran, beat, now, &config.pulse)
        .to_string();
    let layout = &config.layout;
    // 流光照 Miyu 工作区那一档的颜色（`theme::shimmer_base`）：真彩色、问到了终端颜色的照字节算渐变，别的加粗、变暗。
    let base = theme::shimmer_base();
    // 换了词，亮光从头扫（`tui.md`「运行状态行和排队的消息」第 1 条）。
    let t = pulse
        .shown()
        .map_or(0.0, |s| now.saturating_duration_since(s).as_secs_f64());
    // 词、点、用时是同一道亮光扫过的一截：点那一段一直占满三格（`swept`），用时空一格紧跟着，换了长短不一的词跟着走，
    // 点轮换时不左右跳（2026-12-01 项目主人：「流光没有覆盖到时间文字」「一直留着最大字符串的宽度」）。
    let clock = crate::meter::clock(ran.as_secs());
    let shown = swept(&word, &layout.dots, t, layout.shimmer.sweep_seconds);
    let chars: Vec<char> = format!("{shown} {clock}").chars().collect();
    let mut spans: Vec<Span> = chars
        .iter()
        .enumerate()
        .map(|(i, c)| {
            Span::styled(
                c.to_string(),
                theme::shimmer_on(base, i, chars.len(), t, &layout.shimmer),
            )
        })
        .collect();
    if let Some(retry) = retry {
        spans.push(Span::styled(crate::sheet::sep(), theme::dim()));
        spans.push(Span::styled(retry.to_string(), theme::warn()));
    }
    Line::from(spans)
}

/// 被流光扫的那一截：词后面接着点，同一道亮光一路扫过去；点的个数跟着流光轮换，一趟亮光轮一圈，
/// 没写满的格子留空，长度不变（`tui.md`「运行状态行和排队的消息」第 2 条）。`t` 是这个词换上以后过了几秒。
pub(super) fn swept(word: &str, dots: &Dots, t: f64, sweep: f64) -> String {
    let count = dots.count.max(1);
    let phase = if sweep > 0.0 {
        t.rem_euclid(sweep) / sweep
    } else {
        0.0
    };
    // 一趟分成 `count` 段，第几段就写几个点。
    let shown = ((phase * count as f64) as usize).min(count - 1) + 1;
    let gap = " ".repeat((count - shown) * dots.mark.width());
    format!("{word}{}{gap}", dots.mark.repeat(shown))
}

/// 提示：圆角细边框的小框，底边压在 `bottom` 那一行，框里的字从 `text_x` 起（和输入框里的字左对齐），
/// 左右各空一格。浮着，先把底下的格子清掉再画（`tui.md`「提示」）。字有好几行的（扩展办的斜杠命令的回执，核心 X-14
/// 下）照行数长高，一行一行各自截，宽照最宽的一行；上面放不下的只露最后几行。框占的那几行整行清掉（`row` 是主列的左右，
/// 2026-11-02 项目主人报：框左边露出时间线的转圈、右边露出被盖住的那一步，看着框错了位）。
pub fn toast(
    frame: &mut Frame,
    (text_x, row): (u16, (u16, u16)),
    bottom: u16,
    max_width: u16,
    seen: &Seen,
) {
    let Some(notice) = &seen.typing.notice else {
        return;
    };
    let room = max_width.saturating_sub(4);
    let raw: Vec<&str> = notice.text.lines().collect();
    let last = raw.len().saturating_sub(1);
    let lines: Vec<String> = raw
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let tail = if i == last { notice.tail.as_str() } else { "" };
            fitted(line, tail, room)
        })
        .collect();
    let lines = if lines.is_empty() {
        vec![fitted("", &notice.tail, room)]
    } else {
        lines
    };
    let width = lines.iter().map(|l| l.width()).max().unwrap_or(0);
    let width = u16::try_from(width).unwrap_or(0) + 4;
    let wanted = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let Some(area) = toast_area(text_x, bottom, width, wanted, frame.area()) else {
        return;
    };
    let shown = usize::from(area.height.saturating_sub(2));
    let lines: Vec<Line> = lines[lines.len() - shown.min(lines.len())..]
        .iter()
        .map(|l| Line::raw(l.clone()))
        .collect();
    let (left, right) = row;
    let rows = Rect::new(left, area.y, right.saturating_sub(left), area.height);
    let cleared = rows.intersection(frame.area()).union(area);
    theme::claim(frame.buffer_mut(), cleared);
    let block = Block::bordered()
        .border_set(crate::sheet::read(|s| s.frame.toast.set()))
        .border_style(theme::notice_border(notice.good));
    let inner = Rect::new(
        area.x + 2,
        area.y + 1,
        area.width.saturating_sub(4),
        area.height.saturating_sub(2),
    )
    .intersection(area);
    frame.render_widget(block, area);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// 提示框里写的：放得进 `width` 列的照原样；放不下的截 `text` 加 `…`，后面的 `tail` 整个留着；`tail` 自己都放不下的整句截
/// （同 miyu-tui `ui/status.rs`）。
fn fitted(text: &str, tail: &str, width: u16) -> String {
    let room = usize::from(width);
    let tail_width = tail.width();
    if tail_width >= room {
        return clip(&format!("{text}{tail}"), width);
    }
    let rest = u16::try_from(room - tail_width).unwrap_or(width);
    format!("{}{tail}", clip(text, rest))
}

/// 提示的框放在哪：`lines` 行字加上下边框高，底边在 `bottom` 那一行；上面放不下的少露几行，一行都放不下就不画，
/// 不往下盖到输入框上（`tui.md`「窗口小的时候」第 2 条）。
fn toast_area(text_x: u16, bottom: u16, width: u16, lines: u16, screen: Rect) -> Option<Rect> {
    let above = bottom.checked_sub(screen.y)?;
    let lines = lines.max(1).min(above.checked_sub(1)?);
    if lines == 0 {
        return None;
    }
    let top = bottom - lines - 1;
    Some(Rect::new(text_x.saturating_sub(2), top, width, lines + 2).intersection(screen))
}

/// 排队的消息：一条一行，暗色的记号加这句话，放不下截掉加 `…`（`tui.md`「运行状态行和排队的消息」第 5 条）。
pub fn queued(frame: &mut Frame, area: Rect, texts: &[String], look: &Queued) {
    let hint_w = u16::try_from(look.hint.width() + 2).unwrap_or(u16::MAX);
    let lines: Vec<Line> = texts
        .iter()
        .take(usize::from(area.height))
        .enumerate()
        .map(|(i, t)| {
            let text = format!("{}{t}", look.mark);
            if look.hovered != u16::try_from(i).ok() {
                return Line::styled(clip(&text, area.width), theme::dim());
            }
            // 指针停着的那一条：字亮一档，后面暗色写「点击撤回」。
            let room = area.width.saturating_sub(hint_w);
            Line::from(vec![
                Span::styled(clip(&text, room), theme::hover()),
                Span::raw("  "),
                Span::styled(look.hint.to_string(), theme::faint()),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

/// 排队那几行怎么画：前面的记号、悬停时后面写的字、指针停在第几行（在这一块里算）。
pub struct Queued<'a> {
    pub mark: &'a str,
    pub hint: &'a str,
    pub hovered: Option<u16>,
}

#[cfg(test)]
pub(crate) mod tests_pulse;

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::{Queued, clip, fitted, queued, swept, toast_area};
    use crate::config::Config;

    #[test]
    fn a_long_toast_keeps_its_tail_and_clips_the_words_before_it() {
        // 照 miyu-tui 同名测试：原文长了截原文，后面的那一截（`/rename` 没起成接的错）整个留着。
        let text = "用 write 工具在当前目录写 count.txt，内容是 3";
        let tail = " · 进行中 · 第 1 轮";
        let shown = fitted(text, tail, 30);
        assert!(shown.ends_with("… · 进行中 · 第 1 轮"), "{shown}");
        assert!(unicode_width::UnicodeWidthStr::width(shown.as_str()) <= 30);
        assert_eq!(fitted("短的", tail, 30), "短的 · 进行中 · 第 1 轮");
        assert_eq!(fitted("没有结尾的长长长长长长", "", 8), "没有结…");
        assert_eq!(fitted("结尾自己就放不下", tail, 6), "结尾…", "整句截");
    }

    #[test]
    fn the_queued_line_under_the_pointer_says_a_click_takes_it_back() {
        // 2026-10-22 项目主人：「不如直接点击那条消息撤回？」
        let mut buffer = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 40, 2));
        let texts = ["/sandbox clear".to_string(), "再看看".to_string()];
        let look = Queued {
            mark: "↳ ",
            hint: "点击撤回",
            hovered: Some(1),
        };
        queued(
            &mut crate::ui::Frame::new(&mut buffer),
            Rect::new(0, 0, 40, 2),
            &texts,
            &look,
        );
        let buf = &buffer;
        let row = |y| -> String {
            (0..40)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                .replace(' ', "")
        };
        assert_eq!(row(0), "↳/sandboxclear", "没停着的不写");
        assert!(
            row(1).starts_with("↳再看看") && row(1).ends_with("点击撤回"),
            "{}",
            row(1)
        );
    }

    #[test]
    fn a_long_toast_is_clipped_with_an_ellipsis() {
        assert_eq!(clip("没有结尾的长长长长长长", 8), "没有结…");
    }

    #[test]
    fn a_toast_without_three_rows_above_the_box_is_not_drawn() {
        let screen = Rect::new(0, 0, 30, 7);
        // 输入框在第 4 行起：底边压在第 3 行，框占第 1 到 3 行。
        assert_eq!(
            toast_area(5, 3, 12, 1, screen),
            Some(Rect::new(3, 1, 12, 3))
        );
        assert_eq!(
            toast_area(5, 2, 12, 1, screen),
            Some(Rect::new(3, 0, 12, 3))
        );
        // 30×7 的首页：输入框在最上面，框上面没有地方。
        assert_eq!(toast_area(5, 1, 12, 1, screen), None, "不往下盖到输入框上");
        assert_eq!(toast_area(5, 0, 12, 1, screen), None);
        // 好几行的照行数长高；上面放不下的少露几行（扩展办的斜杠命令的回执，核心 X-14 下）。
        assert_eq!(
            toast_area(5, 6, 12, 3, screen),
            Some(Rect::new(3, 2, 12, 5))
        );
        assert_eq!(
            toast_area(5, 3, 12, 4, screen),
            Some(Rect::new(3, 0, 12, 4))
        );
    }

    #[test]
    fn the_dots_are_swept_with_the_word_and_count_up_with_the_sweep() {
        let layout = Config::builtin().unwrap().layout;
        let (dots, sweep) = (&layout.dots, layout.shimmer.sweep_seconds);
        // 一趟轮一圈：一个、两个、三个，再回到一个；没写满的格子留空，长度不变。
        assert_eq!(swept("思考中", dots, 0.0, sweep), "思考中.  ");
        assert_eq!(
            swept("思考中", dots, sweep / 3.0 + 0.01, sweep),
            "思考中.. "
        );
        assert_eq!(
            swept("思考中", dots, sweep * 2.0 / 3.0 + 0.01, sweep),
            "思考中..."
        );
        assert_eq!(swept("思考中", dots, sweep + 0.01, sweep), "思考中.  ");
    }
}
