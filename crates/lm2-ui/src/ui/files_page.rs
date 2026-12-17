//! 画「文件修改」那一页（Miyu 终端 `ui/files_page.rs`，蓝图 `tui.md`「文件修改」第 2 条，`app/files_page.rs`）：够宽时左边差异、
//! 右边一栏完整的文件列表（宽同侧边栏，中间一根暗色竖线），窄的列表在上面、最多露几行；最下面一行按键提示。差异照这个会话
//! 里改它的每一步照先后接起来，中间一道暗色细线。

use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::Frame;
use super::settings::floating;
use crate::app::{FilesPage, Seen, Shown};
use crate::theme;
use crate::transcript::Changed;

/// 窄的时候列表最多露几行（连标题）。
const NARROW_LIST: u16 = 6;

/// 上一帧画成什么样：鼠标、键盘照它点、滚。
#[derive(Debug, Clone, Default)]
pub struct FilesFrame {
    /// 列表一个文件一行的那几行（不含标题）。
    pub list: Rect,
    /// 列表每一行是第几个文件。
    pub rows: Vec<usize>,
    /// 差异那一块。
    pub diff: Rect,
    /// 差异最多滚到第几行。
    pub most: usize,
}

/// 画一帧。
pub fn draw(frame: &mut Frame, page: &FilesPage, seen: &Seen, out: &mut FilesFrame) {
    let area = frame.area();
    let t = &seen.talk.transcript;
    let files = t.changed();
    *out = FilesFrame::default();
    if area.height < 3 || files.is_empty() {
        return;
    }
    let words = &seen.config.text().files;
    let hint = Rect::new(area.x, area.bottom() - 1, area.width, 1);
    let room = hint.width.saturating_sub(2);
    frame.render_widget(
        Paragraph::new(floating::hint_line_within(&words.hints, usize::from(room))),
        Rect::new(hint.x + 1, hint.y, room, 1),
    );
    let body = Rect::new(area.x, area.y, area.width, area.height - 1);
    let layout = &seen.config.layout;
    let (diff, list) = if body.width >= layout.sidebar_from {
        let side = layout.sidebar_width;
        let line: Vec<Line> = (0..body.height)
            .map(|_| Line::styled(crate::sheet::mark(|m| &m.side), theme::dim()))
            .collect();
        let x = body.right() - side - 1;
        frame.render_widget(Paragraph::new(line), Rect::new(x, body.y, 1, body.height));
        (
            Rect::new(
                body.x + 1,
                body.y,
                x.saturating_sub(body.x + 2),
                body.height,
            ),
            Rect::new(x + 2, body.y, side.saturating_sub(2), body.height),
        )
    } else {
        let h = NARROW_LIST.min(body.height / 2);
        (
            Rect::new(
                body.x + 1,
                body.y + h,
                body.width.saturating_sub(2),
                body.height - h,
            ),
            Rect::new(body.x + 1, body.y, body.width.saturating_sub(2), h),
        )
    };
    let selected = page.selected.min(files.len() - 1);
    draw_list(frame, list, (&files, selected), seen, out);
    let file = &files[selected];
    let lines = diff_lines(file, &page.changes(t, file.path), diff.width, seen);
    let height = usize::from(diff.height);
    out.most = lines.len().saturating_sub(height);
    let top = page.top.min(out.most);
    let shown: Vec<Line> = lines.into_iter().skip(top).take(height).collect();
    frame.render_widget(Paragraph::new(shown), diff);
    out.diff = diff;
}

/// 右边（窄的时候上面）的列表：标题一行（「文件修改 · N 个文件」），下面一个文件一行，选中的那一行铺底、左边竖条；放不下的
/// 跟着选中的滚。
fn draw_list(
    frame: &mut Frame,
    area: Rect,
    (files, selected): (&[Changed], usize),
    seen: &Seen,
    out: &mut FilesFrame,
) {
    if area.height == 0 {
        return;
    }
    let words = &seen.config.text().files;
    let count = words.count.replace("{n}", &files.len().to_string());
    let title = Line::from(vec![
        Span::styled(words.title.clone(), theme::side_title()),
        Span::styled(format!("{}{count}", crate::sheet::sep()), theme::dim()),
    ]);
    frame.render_widget(
        Paragraph::new(title),
        Rect::new(area.x, area.y, area.width, 1),
    );
    let room = usize::from(area.height - 1);
    let top = crate::menu::window(selected, files.len(), room);
    let rows: Vec<usize> = (top..files.len()).take(room).collect();
    for (n, &i) in rows.iter().enumerate() {
        let y = area.y + 1 + u16::try_from(n).unwrap_or(0);
        let row = Rect::new(area.x, y, area.width, 1);
        if i == selected {
            frame.buffer_mut().set_style(row, theme::row_focus());
        }
        frame.render_widget(
            Paragraph::new(super::sidebar::files::row(
                &files[i],
                area.width,
                &seen.config.text().patch_deleted,
            )),
            row,
        );
        // 行首两格是空白：竖条（没有颜色可靠的写箭头）画在字后面，不被那两格盖掉。
        if i == selected {
            floating::bar(frame, row);
        }
    }
    out.list = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        u16::try_from(rows.len()).unwrap_or(0),
    );
    out.rows = rows;
}

/// 左边的差异：头一行路径（加粗）和 `+a -r`（删掉了的写「已删除 · -r」，CT-9c），空一行，再是每一步的差异，两步之间一道暗色
/// 细线。还在读的、读不出来的那一处写一句暗色的字。
fn diff_lines(file: &Changed, changes: &[Shown], width: u16, seen: &Seen) -> Vec<Line<'static>> {
    let path = crate::local::home_short(file.path);
    let mut out = vec![
        Line::from(vec![
            Span::styled(path, theme::accent().add_modifier(Modifier::BOLD)),
            Span::styled(
                format!(
                    "  {}",
                    super::sidebar::files::counts(file, &seen.config.text().patch_deleted)
                ),
                theme::dim(),
            ),
        ]),
        Line::raw(""),
    ];
    let words = &seen.config.text().files;
    let tab = seen.config.layout.tab;
    let rule = crate::sheet::mark(|m| &m.rule).repeat(usize::from(width));
    for (i, change) in changes.iter().enumerate() {
        if i > 0 {
            out.push(Line::styled(rule.clone(), theme::faint()));
        }
        match change {
            Shown::Diff(diff) => out.extend(
                super::diff_rows::lines(diff, width, tab)
                    .into_iter()
                    .map(|(gutter, text)| Line::from(vec![gutter, text])),
            ),
            Shown::Loading => out.push(Line::styled(words.loading.clone(), theme::dim())),
            Shown::Unreadable => out.push(Line::styled(words.unreadable.clone(), theme::dim())),
        }
    }
    out
}
