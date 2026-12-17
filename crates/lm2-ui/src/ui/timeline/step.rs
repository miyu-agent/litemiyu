//! 时间线的一步：标题那一行（`图标 显示名 · 对象`）、收着时的预览、点开以后的全部内容
//! （蓝图 `tui.md`「时间线」第 3–9、11、12、14 条）。

use ratatui::style::Style;
use ratatui::text::Span;
use unicode_width::UnicodeWidthStr;

use super::super::diff_rows;
use super::super::rows::{Ctx, clip};
use super::lit;
use crate::config::{Body, ToolKind};
use crate::diff;
use crate::input::{pieces, tail_pieces};
use crate::meter;
use crate::theme;
use crate::transcript::{Step, StepKind, ToolState};

/// 一行：引子（预览的 `│ `、`⋮ `，点开内容的缩进，差异的行号）画出来、复制时不带；内容；是不是上一行折下来的。
pub struct Piece {
    /// 引子。
    pub lead: Option<Span<'static>>,
    /// 内容。
    pub content: Vec<Span<'static>>,
    /// 上一行折下来的。
    pub joined: bool,
    /// 链接：从内容开头算的起列、止列（不含）、地址。
    pub links: Vec<(u16, u16, String)>,
}

/// 这一步的字的样子：出错的整行红（竖线不跟着红，见 `rail`）；别的暗，悬停时变亮。
pub fn style(step: &Step, hovered: bool) -> Style {
    if step.failed() {
        theme::error()
    } else {
        lit(theme::dim(), hovered)
    }
}

/// 回报那一步的标题（Miyu `ui/timeline/step.rs::report_title`）：记号（完成绿、失败红、停掉暗、出了一批行强调色，同正文里单独的
/// 那一行 `report_rows.rs`），字照这一步的样子。
fn report_title(
    note: &crate::transcript::ReportNote,
    text: &str,
    style: Style,
    width: u16,
) -> Vec<Span<'static>> {
    use crate::transcript::MarkTone;
    let mark_style = match note.tone {
        MarkTone::Good => theme::good(),
        MarkTone::Bad => theme::error(),
        MarkTone::Quiet => theme::dim(),
        MarkTone::Accent => theme::accent(),
    };
    let room = usize::from(width).saturating_sub(note.mark.width());
    let clipped = clip(text, u16::try_from(room).unwrap_or(width));
    vec![
        Span::styled(note.mark.clone(), mark_style),
        Span::styled(clipped, style),
    ]
}

/// 标题那一行：图标（出错的换成叉）、显示名、对象、结果那一句；编辑后面跟 `· +3 -3`。`width` 是能写几列，
/// 太长截掉加 `…`。另交回对象那一截的链接（读取、编辑、写入的路径，文件真在的；列从内容开头算）。
pub fn title(
    step: &Step,
    style: Style,
    width: u16,
    ctx: &Ctx,
) -> (Vec<Span<'static>>, Vec<(u16, u16, String)>) {
    // 一轮进行中来的回报（Miyu 发版前 check 21）：记号照原来那一行的颜色，字暗，悬停变亮。
    if let StepKind::Report { note, text, .. } = &step.kind {
        return (report_title(note, text, style, width), Vec::new());
    }
    let text = ctx.config.text();
    // 对象在 `label` 里的哪一截（字节）、打开时交的路径。
    let mut path = None;
    let (label, extra) = match &step.kind {
        StepKind::Thought { .. } => {
            let word = if step.busy() {
                &text.thinking
            } else {
                &text.thought
            };
            let mut label = format!(
                "{word}{}{}",
                crate::sheet::sep(),
                meter::seconds(step.elapsed(crate::ui::live::now))
            );
            // 接着写估的 token 数，只写数字（2026-10-24 项目主人定：「12.3k 1M 1B 这样子」）；想完的也写（2026-10-26 项目
            // 主人）。只给加密思考、没有原文的模型没字可估，不写。
            let tokens = step.thought_tokens();
            if tokens > 0 {
                label.push_str(&crate::sheet::sep());
                label.push_str(&meter::short(tokens));
            }
            (label, Vec::new())
        }
        StepKind::Tool {
            name, state, said, ..
        } => {
            let face = ctx.human.tool(name);
            let shown = ctx
                .human
                .step_name(name, &step.display, ctx.config.language.code());
            // 结果那一句带了来源（`human.fields.via`，核心 2026-10-19）：接在名字后面「网络搜索（Exa）」。
            let via = said
                .as_ref()
                .and_then(|s| s.fields.iter().find(|(f, _)| f.as_str() == "via"))
                .map(|(_, v)| v.trim())
                .filter(|v| !v.is_empty());
            let shown = match via {
                Some(via) => text.via.replace("{name}", &shown).replace("{via}", via),
                None => shown,
            };
            if *state == ToolState::Preparing {
                (super::spaced::spaced(&text.prepare, &shown), Vec::new())
            } else {
                let kind = kind(step, ctx);
                let subject = match kind {
                    Some(ToolKind::Command) => step.arg("description"),
                    // 留言的发给谁、消息开头另写（`message.rs`）。
                    Some(ToolKind::Message) => None,
                    _ => face
                        .and_then(|f| f.subject.as_deref())
                        .and_then(|k| step.arg(k)),
                };
                // 执行命令有短标题的只写短标题（发版前 check 60）。
                let titled = kind == Some(ToolKind::Command)
                    && subject.is_some_and(|s| !s.trim().is_empty());
                let mut label = if titled { String::new() } else { shown };
                // 派子代理：名字后面先写任务编号（`派子代理 · j10 · 描述`）。
                let job = said
                    .as_ref()
                    .filter(|_| kind == Some(ToolKind::Agent))
                    .and_then(|s| s.fields.iter().find(|(f, _)| f.as_str() == "job"))
                    .map(|(_, v)| v.clone());
                if let Some(job) = job {
                    label.push_str(&crate::sheet::sep());
                    label.push_str(&job);
                }
                if kind == Some(ToolKind::Message) {
                    label.push_str(&crate::sheet::sep());
                    label.push_str(&super::message::title(step, ctx));
                }
                if let Some(subject) = subject {
                    label.push_str(&crate::sheet::sep().repeat(usize::from(!titled)));
                    // 发给别的会话的（C-5，`to` 是会话编号）：写「会话 短编号」，不写整个编号。
                    if crate::session_id::looks_like_session(subject) {
                        let id = crate::session_id::short(subject);
                        label.push_str(&text.on_session.replace("{id}", &id));
                    } else {
                        let at = label.len();
                        label.push_str(&crate::local::home_short(subject));
                        if ctx.config.timeline.path_tools.contains(name)
                            && let Some(file) = crate::local::existing(subject)
                        {
                            path = Some((at, label.len(), file));
                        }
                    }
                }
                // 对着别的会话的（核心 C-4 起 `history` 能翻别的会话）：再跟一格「会话 短编号」（第 8 条）。
                if let Some(session) = step.arg(&ctx.config.timeline.session_arg) {
                    let id = crate::session_id::short(session);
                    label.push_str(&crate::sheet::sep());
                    label.push_str(&text.on_session.replace("{id}", &id));
                }
                // `apply_patch` 拆出来的一个文件（CT-5，`transcript/inner.rs`）：新建、删掉、改名写出来。
                let op = match step.arg(crate::transcript::inner::OP) {
                    Some("add") => Some(text.patch_added.clone()),
                    Some("delete") => Some(text.patch_deleted.clone()),
                    Some(_) => step.arg(crate::transcript::inner::FROM).map(|from| {
                        text.patch_moved
                            .replace("{from}", &crate::local::home_short(from))
                    }),
                    None => None,
                };
                if let Some(op) = op {
                    label.push_str(&crate::sheet::sep());
                    label.push_str(&op);
                }
                // 别的工具后面跟结果那一句（「读取 · src · 12 项」）；命令有预览，编辑有加减的行数，不写；留言只有没发出去的写为什么。
                let says = kind.is_none() || (kind == Some(ToolKind::Message) && step.failed());
                if says
                    && let Some(said) = said
                    && let Some(text) = ctx.human.say(said)
                {
                    label.push_str(&crate::sheet::sep());
                    label.push_str(&text);
                }
                // 出错、被拒的编辑没改成：不写加减的行数，和收起那一行一个算法（第 12、17 条；2026-10-13 验收 T-101：
                // 原来照参数写绿的 `+1`、红的 `-0`，整行红里夹着绿字，看着像写成了）。
                let extra = if kind == Some(ToolKind::Edit) && !step.failed() {
                    counts(step)
                } else {
                    Vec::new()
                };
                (label, extra)
            }
        }
        // 上面已经交回。
        StepKind::Report { .. } => (String::new(), Vec::new()),
    };
    // 图标取当前那一套（蓝图「图标」）。
    let icons = &ctx.config.icons;
    let icon = match &step.kind {
        _ if step.failed() => &icons.error,
        StepKind::Thought { .. } | StepKind::Report { .. } => &icons.think,
        StepKind::Tool { name, .. } => icons.tool_in(name),
    };
    let icon = format!("{icon} ");
    let room = usize::from(width)
        .saturating_sub(extra.iter().map(Span::width).sum::<usize>() + icon.width());
    let clipped = clip(&label, u16::try_from(room).unwrap_or(width));
    let links = path
        .and_then(|(start, end, file)| {
            path_link(&label, &clipped, (start, end), icon.width(), file)
        })
        .into_iter()
        .collect();
    let mut spans = vec![Span::styled(icon, style), Span::styled(clipped, style)];
    spans.extend(extra);
    (spans, links)
}

/// 对象那一截截完以后还露着的列（`clip` 截掉的部分、`…` 不算）；一列都不露的不算链接。
fn path_link(
    label: &str,
    clipped: &str,
    (start, end): (usize, usize),
    icon: usize,
    file: String,
) -> Option<(u16, u16, String)> {
    let shown = if clipped == label {
        clipped.width()
    } else {
        clipped
            .width()
            .saturating_sub(crate::sheet::ellipsis().width())
    };
    let from = label[..start].width();
    let to = label[..end].width().min(shown);
    (to > from).then(|| {
        let col = |w: usize| u16::try_from(icon + w).unwrap_or(u16::MAX);
        (col(from), col(to), file)
    })
}

/// 编辑、写入的 `· +3 -3`：照参数排出来的差异数（点开过的，和点开以后画的是同一份；比一次记在那一步上，`step_cache.rs`）。
/// 补丁删掉的文件只写删了几行（`· -3`，CT-9a）：前面已经写了「已删除」，`+0` 不带信息。
fn counts(step: &Step) -> Vec<Span<'static>> {
    let (added, removed) = step.diff_counts().unwrap_or((0, 0));
    if added + removed == 0 {
        return Vec::new();
    }
    if step.arg(crate::transcript::inner::OP) == Some("delete") && added == 0 {
        return vec![
            Span::styled(crate::sheet::sep(), theme::dim()),
            Span::styled(format!("-{removed}"), theme::removed()),
        ];
    }
    vec![
        Span::styled(crate::sheet::sep(), theme::dim()),
        Span::styled(format!("+{added}"), theme::added()),
        Span::raw(" "),
        Span::styled(format!("-{removed}"), theme::removed()),
    ]
}

/// 收着时标题下面的预览：思考滚最后几行（想完也留着）；命令预览命令本身的前 `rows` 行（平常是配置的 `preview_rows`，混着内层
/// 调用的是两行，CT-9a），放不下的写「⋮ 已省略 N 行」。每一行打头是 `│ `，和上下的连接线在同一列（`tui.md`「时间线」第 5、6 条）。
pub fn preview(step: &Step, style: Style, rows: usize, ctx: &Ctx) -> Vec<Piece> {
    let tl = &ctx.config.timeline;
    let width = ctx.width.saturating_sub(2).max(1);
    let bar = |style: Style| Some(Span::styled(format!("{} ", tl.line), style));
    let rail = if step.failed() { style } else { theme::dim() };
    match &step.kind {
        // 思考：滚着显示最后几行，想完也不收起（`tui.md`「时间线」第 5 条）。
        StepKind::Thought { text } => {
            // 还一个字都没有的（刚开始想、只有空白）只有标题，不画空的竖线（第 5 条）。
            if text.trim().is_empty() {
                return Vec::new();
            }
            // 首尾的空行不画：流到一半停在换行上时，不冒出一根空竖线。
            // 只折最后那几行：整段重折的时间跟着思考长度涨，做完的思考也每帧都画。
            thought_tail(text.trim(), ctx.config.layout.tab, width, tl.thought_rows)
                .into_iter()
                .map(|(l, joined)| Piece {
                    lead: bar(theme::dim()),
                    // 字用主题的 thought（青），和命令的预览分开；悬停时和别的步一起亮一档（第 5 条）。
                    content: vec![Span::styled(l, thought_text(style))],
                    joined,
                    links: Vec::new(),
                })
                .collect()
        }
        StepKind::Tool { .. } if kind(step, ctx) == Some(ToolKind::Command) => {
            // 参数还在流、命令还没有字的，不画预览：不然是一根空的竖线。
            let command = step.arg("command").unwrap_or_default();
            if command.is_empty() {
                return Vec::new();
            }
            // 屏上要和真正要跑的一样：看不见的字换成记号再排（发布前审查 T2-2，`tabs::shown`）。
            let lines = pieces(&crate::tabs::shown(command), width);
            let mut out: Vec<Piece> = lines
                .iter()
                .take(rows)
                .map(|(l, joined)| Piece {
                    // 竖线不跟着悬停变亮，出错时照旧红（`tui.md`「时间线」第 6、12 条）。
                    lead: bar(rail),
                    content: vec![Span::styled(l.clone(), style)],
                    joined: *joined,
                    links: Vec::new(),
                })
                .collect();
            let more = lines.len().saturating_sub(rows);
            if more > 0 {
                let note = ctx
                    .config
                    .text()
                    .omitted
                    .replace("{count}", &more.to_string());
                let mark = Span::styled(format!("{} ", tl.omitted), rail);
                out.push(Piece {
                    lead: Some(mark),
                    content: vec![Span::styled(note, style)],
                    joined: false,
                    links: Vec::new(),
                });
            }
            out
        }
        _ => Vec::new(),
    }
}

/// 思考最后 `rows` 行（同整段展开制表符以后的 `tail_pieces`）：从后往前一行行展开、折，够了就停，不把整段展开一遍
/// （帮手四十：流式时每帧都画）。展开只看这一行（制表位从行首数）；图格字去掉时会连着吃掉后面的换行，碰到的照原来整段展开。
pub(super) fn thought_tail(text: &str, tab: usize, width: u16, rows: usize) -> Vec<(String, bool)> {
    let mut groups = Vec::new();
    let mut have = 0;
    let mut lines = text.rsplit('\n').peekable();
    while let Some(line) = lines.next() {
        if have >= rows {
            break;
        }
        let before = lines.peek().copied().unwrap_or_default();
        if !crate::tabs::keeps_lines(line) || !crate::tabs::keeps_lines(before) {
            return tail_pieces(&crate::tabs::expand(text, tab), width, rows);
        }
        let folded = pieces(&crate::tabs::expand(line, tab), width);
        have += folded.len();
        groups.push(folded);
    }
    let all: Vec<(String, bool)> = groups.into_iter().rev().flatten().collect();
    let skip = all.len().saturating_sub(rows);
    all.into_iter().skip(skip).collect()
}

/// 点开以后的全部内容：思考是全部的字；命令是命令、空行、输出；编辑、写入是差异，不写结果那一句；别的是输出。
pub fn body(step: &Step, style: Style, width: u16, ctx: &Ctx) -> Vec<Piece> {
    // 制表符画不出来：先照制表位展开成空格（review C1）。
    let tab = ctx.config.layout.tab;
    let each = move |text: &str, style: Style| {
        pieces(&crate::tabs::expand(text, tab), width)
            .into_iter()
            .map(move |(l, joined)| Piece {
                lead: None,
                content: vec![Span::styled(l, style)],
                joined,
                links: Vec::new(),
            })
    };
    match &step.kind {
        StepKind::Thought { text } => each(text.trim(), theme::thought()).collect(),
        // 回报点开看的全文（子代理的报告、命令和它的输出），同正文里单独的那一行；行首的空格留着。
        StepKind::Report { note, .. } => {
            each(note.detail.trim_matches('\n'), Style::new()).collect()
        }
        StepKind::Tool {
            output,
            parsed,
            name,
            ..
        } => {
            // 照 `timeline.json` 的 `bodies` 画给人看的（留言）；出错的照下面画为什么。
            if !step.failed() && ctx.config.timeline.bodies.get(name) == Some(&Body::Message) {
                let wrap = |text: &str, style: Style| each(text, style).collect();
                return super::message::pieces(step, style, ctx, &wrap);
            }
            // 扩展工具交的三种通用形状（`shapes.rs`）：换掉结果的原文；出错的照下面画为什么。
            if !step.failed()
                && let Some(pieces) = step.detail.as_ref().and_then(|d| {
                    let wrap = |text: &str, style: Style| each(text, style).collect();
                    super::shapes::pieces(d, style, width, ctx, &wrap)
                })
            {
                return pieces;
            }
            // 出错、被拒的编辑没改成：点开写为什么（结果的字，红），不画差异——绿的 `+` 行看着像写进去了（第 12 条，
            // 2026-10-13 验收 T-101）。没给字的照旧画差异。
            let refused = step.failed() && !step.output_blank();
            let diff = (kind(step, ctx) == Some(ToolKind::Edit) && !refused)
                .then(|| diff::from_args(parsed))
                .flatten();
            if let Some(diff) = diff {
                return diff_rows::lines(&diff, width, tab)
                    .into_iter()
                    .map(|(gutter, content)| Piece {
                        lead: Some(gutter),
                        content: vec![content],
                        joined: false,
                        links: Vec::new(),
                    })
                    .collect();
            }
            // 派子代理：点开是交代的活，结果那一句已经在标题里了。
            if kind(step, ctx) == Some(ToolKind::Agent) {
                return each(step.arg("prompt").unwrap_or_default().trim(), style).collect();
            }
            let mut out = Vec::new();
            if kind(step, ctx) == Some(ToolKind::Command) {
                // 屏上要和真正要跑的一样（发布前审查 T2-2，`tabs::shown`）。
                let command = step.arg("command").unwrap_or_default();
                out.extend(each(&crate::tabs::shown(command), style));
                out.push(Piece {
                    lead: None,
                    content: Vec::new(),
                    joined: false,
                    links: Vec::new(),
                });
            }
            // 输出放掉了、从日志读不回来（`transcript/output.rs`）：写一句为什么，不留一块空白。命令的输出洗过再画（U-5，同
            // `!` 那一块，`jobs/clean.rs`：颜色转义去掉、回车覆盖的只留最后一段），交给模型的原文不动。
            match step.left().and_then(|left| left.lost.as_deref()) {
                Some(_) => out.extend(each(lost(ctx), theme::dim())),
                None if kind(step, ctx) == Some(ToolKind::Command) => {
                    out.extend(each(
                        crate::jobs::clean::clean(output, tab).trim_end(),
                        style,
                    ));
                }
                None => out.extend(each(output.trim_end(), style)),
            }
            out
        }
    }
}

/// 输出从日志读不回来时点开写的那一句：同会话一时读不了的那一句（「会话暂时无法读取，请稍后重试」）。
fn lost<'a>(ctx: &'a Ctx<'_>) -> &'a str {
    let texts = ctx.config.text();
    texts
        .refusal_hints
        .get("session_unavailable")
        .map_or("session_unavailable", String::as_str)
}

/// 预览左边竖线（和 `⋮`）的样子：出错的步只有字红，竖线照旧暗，和上下的连接线连成一条
/// （`tui.md`「时间线」第 12 条）；不出错的跟着这一步，悬停时一起变亮。
/// 这一步的工具算哪一类；思考、没登记的是 `None`。
fn kind(step: &Step, ctx: &Ctx) -> Option<ToolKind> {
    match &step.kind {
        StepKind::Tool { name, .. } => ctx.config.timeline.kinds.get(name).copied(),
        StepKind::Thought { .. } | StepKind::Report { .. } => None,
    }
}

/// 思考预览的字：平时用主题的 `thought`；悬停（`style` 亮了一档）时用同色系亮一档的 `thought_hover`。
fn thought_text(style: Style) -> Style {
    if style == theme::dim() {
        theme::thought()
    } else {
        theme::thought_hover()
    }
}
