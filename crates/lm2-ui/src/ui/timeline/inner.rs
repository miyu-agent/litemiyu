//! 外层 `shell` 那一步下面经通道办的内层调用（CT-5，`transcript/inner.rs`）：每一次照原生工具的样子写一行标题（「编辑 · a.txt ·
//! +2 -1」「查看 · p.png · 图片 2×2」「子代理 · j1 · 标题」）。
//!
//! 外层那一步分三种样子（CT-9a，[`look`]）：
//!
//! - **只调工具**（[`Look::Calls`]）：命令只是在调 `litemiyu tool …`（夹着 `echo`、`date`、heredoc 也算，`calls.rs`），会话也记下了
//!   这么多次内层调用。这一步显示成原生工具那样，不写命令原文：一次调用一行，和原生的步同一列（[`calls`]）。收着时就是这几行，
//!   多于预览的行数时最后一行写「⋮ 改了 N 个文件 · 调用了 M 次工具」（只数没列出来的）；点开时每一行下面接它自己的内容
//!   （编辑的差异、别的工具的输出），命令原文放在最后一行，灰字、只写第一行。
//! - **混着别的命令**（[`Look::Mixed`]）：标题照旧（短标题），收着时命令原文最多预览两行，下面接内层调用的标题，三步以内逐步写，
//!   多了收成一行「改了 N 个文件 · 调用了 M 次工具」；点开时命令、输出、内层调用（连同差异）在同一个框里，和图标后面的字对齐
//!   （[`rows`]，`mod.rs` 的 `opened`）。别的工具的输出已经在外层命令的输出里，不再写一遍。
//! - 没有内层调用的命令照原来画（[`Look::Plain`]）。

use ratatui::text::Span;

use super::super::diff_rows;
use super::super::rows::{Ctx, Row};
use super::step::{self, Piece};
use super::{INDENT, block, body_width, line};
use crate::config::ToolKind;
use crate::theme;
use crate::transcript::{Step, StepKind, ToolState};

/// 外层收着时最多逐步写几步；多了收成一行。
pub const LISTED: usize = 3;
/// 混着别的命令的，收着时命令原文最多预览几行（CT-9a）。
pub const MIXED_PREVIEW: usize = 2;

/// 外层那一步画成哪种样子（见模块说明）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Plain,
    Calls,
    Mixed,
}

/// 外层那一步画成哪种样子。只调工具要三样都对上：命令的结构只是在调 `litemiyu tool`（`calls.rs`）；跑完了的，会话记下的内层调用
/// （拆开的一个补丁算一次）正好是命令里调的次数（少了的，是有的调用没走到会话，例如项目里的工具、参数写错了，它们的输出只在命令
/// 的输出里），还在跑的不多于它；外层出错时，内层也有出错的（不然出错的是别处，要看命令的输出）；不是放到后台的命令。
pub fn look(outer: &Step, ctx: &Ctx) -> Look {
    let StepKind::Tool {
        name,
        state,
        parsed,
        ..
    } = &outer.kind
    else {
        return Look::Plain;
    };
    if *state == ToolState::Preparing
        || ctx.config.timeline.kinds.get(name) != Some(&ToolKind::Command)
    {
        return Look::Plain;
    }
    // 放到后台的命令：这一步的结果是「起了哪个后台任务」，内层调用以后才来，照混着的画，不藏起命令。
    let background = parsed["run_in_background"].as_bool() == Some(true);
    let shape = super::calls::shape(outer.arg("command").unwrap_or_default());
    let busy = outer.busy();
    let made = made(&outer.inner);
    let counted = if busy {
        made <= shape.calls
    } else {
        made == shape.calls
    };
    let blamed = !outer.failed() || outer.inner.iter().any(Step::failed);
    if shape.only && counted && blamed && !background {
        Look::Calls
    } else if !outer.inner.is_empty() || (busy && shape.calls > 0) {
        Look::Mixed
    } else {
        Look::Plain
    }
}

/// 记下了几次内层调用：拆开的一个补丁几个文件同一个编号，算一次。
fn made(inner: &[Step]) -> usize {
    let mut ids: Vec<&str> = Vec::new();
    for one in inner {
        if let Some(id) = one.call_id.as_deref()
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    }
    ids.len()
}

/// 只调工具的那一步（[`Look::Calls`]）：一次调用一行，和原生的步同一列；`slot` 是第一行左边那一格（转圈、排队的点）。`opened` 时
/// 每一行下面接它自己的内容，最后一行是命令原文（灰字）；整块铺底色。还没有内层调用的（刚开始跑）只写外层的标题。
pub(super) fn calls(
    outer: &Step,
    opened: bool,
    hovered: bool,
    slot: Span<'static>,
    ctx: &Ctx,
) -> Vec<Row> {
    let inner = &outer.inner;
    let tl = &ctx.config.timeline;
    let mut slot = Some(slot);
    let mut out = Vec::new();
    if inner.is_empty() {
        let (title, links) = step::title(outer, step::style(outer, hovered), ctx.width, ctx);
        let mut head = ctx.row(slot.take().unwrap_or_else(|| ctx.blank_slot()), title);
        head.links = links;
        return vec![head];
    }
    let cap = tl.preview_rows.max(1);
    let shown = if opened || inner.len() <= cap {
        inner.len()
    } else {
        cap - 1
    };
    for one in &inner[..shown] {
        let style = step::style(one, hovered);
        let (title, links) = step::title(one, style, ctx.width, ctx);
        let mut head = ctx.row(slot.take().unwrap_or_else(|| ctx.blank_slot()), title);
        head.links = links;
        out.push(head);
        if opened {
            let pieces = step::body(one, style, body_width(ctx), ctx);
            if !pieces.is_empty() {
                out.extend(block(pieces, ctx));
            }
        }
    }
    if shown < inner.len() {
        // 没列出来的几步收成一行：只数它们，不和上面列出来的重复。
        let text = folded(&inner[shown..], ctx);
        let mark = Span::styled(format!("{} ", tl.omitted), theme::dim());
        out.push(line(
            Piece {
                lead: Some(mark),
                content: vec![Span::styled(text, step::style(outer, hovered))],
                joined: false,
                links: Vec::new(),
            },
            ctx,
        ));
    }
    if opened {
        if out.last().is_some_and(|r| !r.plain.is_empty()) {
            out.push(blank(ctx));
        }
        out.push(command(outer, hovered, ctx));
        out.push(blank(ctx));
        for row in &mut out {
            row.shade = true;
        }
    }
    out
}

/// 只调工具的那一步点开时最后一行：命令原文的第一行，灰字，图标照 `shell`；多的行写「· 已省略 N 行」。
fn command(outer: &Step, hovered: bool, ctx: &Ctx) -> Row {
    let style = super::lit(theme::dim(), hovered);
    let shown = crate::tabs::shown(outer.arg("command").unwrap_or_default());
    let mut lines = shown.lines();
    let first = lines.next().unwrap_or_default().trim_end().to_owned();
    let more = lines.count();
    let mut label = first;
    if more > 0 {
        label.push_str(&crate::sheet::sep());
        label.push_str(
            &ctx.config
                .text()
                .omitted
                .replace("{count}", &more.to_string()),
        );
    }
    let StepKind::Tool { name, .. } = &outer.kind else {
        return blank(ctx);
    };
    let icon = format!("{} ", ctx.config.icons.tool_in(name));
    let room = ctx.width.saturating_sub(
        u16::try_from(unicode_width::UnicodeWidthStr::width(icon.as_str()) + 2).unwrap_or(0),
    );
    let clipped = super::super::rows::clip(&label, room);
    ctx.row(
        ctx.blank_slot(),
        vec![Span::styled(icon, style), Span::styled(clipped, style)],
    )
}

/// 点开的框里的一行空白。
fn blank(ctx: &Ctx) -> Row {
    ctx.led_row(ctx.blank_slot(), vec![Span::raw(INDENT)], Vec::new())
}

/// 外层那一步 `outer` 下面的几行：`opened` 是外层点开了，`hovered` 是鼠标在外层那一步上。
pub(super) fn rows(outer: &Step, opened: bool, hovered: bool, ctx: &Ctx) -> Vec<Row> {
    let inner = &outer.inner;
    if inner.is_empty() {
        return Vec::new();
    }
    if !opened && inner.len() > LISTED {
        let text = folded(inner, ctx);
        let style = step::style(outer, hovered);
        return vec![row(vec![Span::styled(text, style)], Vec::new(), ctx)];
    }
    let width = ctx.width.saturating_sub(indent(1)).max(1);
    let mut out = Vec::new();
    for one in inner {
        let style = step::style(one, hovered);
        let (title, links) = step::title(one, style, width, ctx);
        out.push(row(title, links, ctx));
        if opened && is_edit(one, ctx) && !one.failed() {
            out.extend(diff(one, ctx));
        }
    }
    out
}

/// 收成的那一行：改了几个文件（编辑成了的，照路径数）、调用了几次（拆开的一个补丁算一次）。
fn folded(inner: &[Step], ctx: &Ctx) -> String {
    let text = ctx.config.text();
    let count = |forms: &[String; 2], n: usize| {
        forms[usize::from(n != 1)].replace("{count}", &n.to_string())
    };
    let mut files: Vec<&str> = Vec::new();
    let mut calls: Vec<&str> = Vec::new();
    for one in inner {
        if let Some(id) = one.call_id.as_deref()
            && !calls.contains(&id)
        {
            calls.push(id);
        }
        if is_edit(one, ctx)
            && !one.failed()
            && let Some(path) = one.arg("file_path")
            && !files.contains(&path)
        {
            files.push(path);
        }
    }
    let mut parts = Vec::new();
    if !files.is_empty() {
        parts.push(count(&text.inner_files, files.len()));
    }
    parts.push(count(&text.inner_calls, calls.len()));
    parts.join(&crate::sheet::sep())
}

/// 编辑的一步（拆出来的一个文件）。
fn is_edit(one: &Step, ctx: &Ctx) -> bool {
    match &one.kind {
        StepKind::Tool { name, .. } => ctx.config.timeline.kinds.get(name) == Some(&ToolKind::Edit),
        _ => false,
    }
}

/// 编辑点开的差异，再缩进一层（行号、记号照原来的编辑）。
fn diff(one: &Step, ctx: &Ctx) -> Vec<Row> {
    let width = ctx.width.saturating_sub(indent(2)).max(1);
    let Some(diff) = one
        .arg("file_path")
        .and(crate::diff::from_args(match &one.kind {
            StepKind::Tool { parsed, .. } => parsed,
            _ => return Vec::new(),
        }))
    else {
        return Vec::new();
    };
    diff_rows::lines(&diff, width, ctx.config.layout.tab)
        .into_iter()
        .map(|(gutter, content)| {
            // 行号、记号是引子：画出来，复制时不带（同原来的编辑点开）。
            let lead = vec![Span::raw(INDENT.repeat(2)), gutter];
            let mut out = ctx.led_row(ctx.blank_slot(), lead, vec![content]);
            out.shade = true;
            out
        })
        .collect()
}

/// 一行，缩进到图标后面的字。
fn row(content: Vec<Span<'static>>, links: Vec<(u16, u16, String)>, ctx: &Ctx) -> Row {
    line(
        Piece {
            lead: Some(Span::raw(INDENT)),
            content,
            joined: false,
            links,
        },
        ctx,
    )
}

/// 缩进 `n` 层占几列。
fn indent(n: usize) -> u16 {
    u16::try_from(INDENT.len() * n).unwrap_or(u16::MAX)
}
