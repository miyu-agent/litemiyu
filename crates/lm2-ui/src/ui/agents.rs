//! 子代理状态行（Miyu 终端 `ui/agents.rs`，蓝图 `tui.md`「后台命令、子代理和侧边栏」第 6 条）：框下面那一行下面空一行，
//! `● 主会话`，每个子代理一行 `○ 名字  正在做什么…  token · 用时`。照主会话的任务表：在跑的，加上正在看的那个（报完了也
//! 留着，写它怎么结束的，「切进子会话」第 5 条）。正在看的那个会话实心圆，别的空心。焦点在这一块时，那一行前面品红的 `❯ `、
//! 字照常的颜色，别的行暗；指针停的那一行亮一档。窄窗口没有侧边栏，从这里进子会话（`app/agents.rs`）。
//!
//! 子代理自己又派的画成一棵树（TR-1，`jobs/tree.rs`，不限几层）：孩子的 `├`／`└` 落在父亲那个圆的那一列，父亲后面还有弟弟
//! 的，往下经过的各行在那一列画 `│`；主会话直接派的那一层前面没有线。缩进最多 [`indent_cap`] 层（窗口越窄越少），更深的
//! 不再往右挪，圆前面写层数（`5›`）。只展开主会话到正在看的那一个这一路，别的收着、名字后面写它直接派的在跑的有几个
//! 「（+N）」（TR-2，`jobs/tree.rs`）。
//!
//! 没有列着的子代理时这一块不占行，这里的代码不跑。

use std::time::Instant;

use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::rows::clip;
use crate::app::{AgentRow, Screen, Seen};
use crate::jobs::{Branch, Doing, Job};
use crate::{meter, theme};
use window::Window;

mod window;

/// 这一块占几行（连上面的空行）；没有列着的子代理是 0。子代理多于 `most` 个时一共 `most + 1` 行给子代理和提示行
/// （`window.rs`），滚到哪都一样多。
pub fn height(count: usize, most: usize) -> u16 {
    if count == 0 {
        return 0;
    }
    u16::try_from(2 + count.min(most) + usize::from(count > most)).unwrap_or(u16::MAX)
}

/// 树最多缩进几层（TR-1）：窗口每 12 列给一层，至少 1 层、至多 3 层，名字不会被缩进挤没。
fn indent_cap(width: u16) -> usize {
    (usize::from(width) / 12).clamp(1, 3)
}

/// 名字前面的连线（TR-1）：第 1 层没有；第 `d` 层前面 `d - 1` 格，各祖先那一列 `│ ` 或空着，最后一格 `├ `／`└ `。深过
/// `cap` 层的只画前面 `cap - 1` 格和最后那一格，圆前面写层数（交回第二样）。
fn branch_lead(branch: &Branch<'_>, cap: usize) -> (String, Option<usize>) {
    if branch.depth <= 1 {
        return (String::new(), None);
    }
    let units = branch.depth - 1;
    let shown = if units > cap { cap - 1 } else { units - 1 };
    let mut lead: String = branch
        .guides
        .iter()
        .take(shown)
        .map(|on| if *on { "│ " } else { "  " })
        .collect();
    lead.push_str(if branch.last { "└ " } else { "├ " });
    (lead, (units > cap).then_some(branch.depth))
}

/// 每一行：空行、主会话（钉在最上面不滚）、「上面还有 N 个」、窗口里的子代理（名字、正在做什么各对齐成一列，用时和 token
/// 靠右）、「还有 N 个」（`window.rs`）。`focus` 是焦点在第几个（0 是主会话，`i` 是第 `i - 1` 个子代理），`hover` 是指针
/// 停在这一块的第几行（第 0 行是空行）。`agents` 是照树压平的一列（`jobs/tree.rs`）。
pub fn lines(
    seen: &Seen,
    agents: &[Branch<'_>],
    width: u16,
    (focus, hover): (Option<usize>, Option<usize>),
    window: Window,
    now: Instant,
) -> Vec<Line<'static>> {
    let words = &seen.config.text().jobs;
    let viewing = seen.talk.viewing();
    // 第 `row` 行（第 0 行是空行）的字：焦点所在的照常的颜色；悬停的亮一档（Miyu `theme::hover`）；焦点不在这一块时正在看的
    // 那一行照常；别的暗（Miyu 2026-09-30 项目主人：原来焦点那一行整行品红）。
    let style = |row: usize, focused: bool, viewed: bool| {
        if focused {
            Style::new()
        } else if hover == Some(row) {
            theme::hover()
        } else if viewed && focus.is_none() {
            Style::new()
        } else {
            theme::dim()
        }
    };
    // 每行前面两格：焦点所在的那一行写品红的 `❯ `。
    let lead = |focused: bool, style: Style| {
        if focused {
            Span::styled(crate::sheet::mark(|m| &m.pointer), theme::picked())
        } else {
            Span::styled("  ", style)
        }
    };
    // 提示行（「上面还有 N 个」「还有 N 个」）：不停焦点，照常暗、悬停亮。
    let hint = |row: usize, text: &str, count: usize| {
        let style = style(row, false, false);
        Line::from(vec![
            lead(false, style),
            Span::styled(text.replace("{count}", &count.to_string()), style),
        ])
    };
    let dot = |on: bool| if on { "●" } else { "○" };
    let main_focused = focus == Some(0);
    let main_style = style(1, main_focused, viewing.is_none());
    let mut out = vec![
        Line::raw(""),
        Line::from(vec![
            lead(main_focused, main_style),
            Span::styled(
                format!("{} {}", dot(viewing.is_none()), words.main),
                main_style,
            ),
        ]),
    ];
    if window.above_row {
        out.push(hint(out.len(), &words.more_above, window.start));
    }
    // 连线、圆、层数记号、名字一起算宽，对齐成一列（Miyu `label`）；fork 出来的名字前面接分叉记号（LM-18，照 Miyu 终端：
    // 2026-10-26 Miyu 项目主人）。照列着的全部算宽：滚的时候这一列不跟着跳。
    let cap = indent_cap(width);
    let head = |branch: &Branch<'_>, on: bool| {
        let job = branch.job;
        let fork = if job.fork {
            seen.config.icons.fork.as_str()
        } else {
            ""
        };
        let (lead, level) = branch_lead(branch, cap);
        let level = level.map_or_else(String::new, |d| format!("{d}› "));
        // 收着的（TR-2）：它直接派的、还在跑的有几个，名字后面写「（+N）」。
        let folded = match branch.folded {
            0 => String::new(),
            n => format!("（+{n}）"),
        };
        format!("{lead}{level}{} {fork}{}{folded}", dot(on), job.title)
    };
    let name_w = agents
        .iter()
        .map(|a| head(a, false).width())
        .max()
        .unwrap_or(0);
    let shown = agents.get(window.start..window.end).unwrap_or_default();
    for (i, branch) in shown.iter().enumerate() {
        let job = branch.job;
        let row = out.len();
        let focused = focus == Some(window.start + i + 1);
        // token 还是 0 的不写，只写用时（Miyu 2026-10-26 项目主人）。
        let clock = meter::clock(job.elapsed(now).as_secs());
        let stats = match job.activity.tokens {
            0 => clock,
            n => format!("{}{}{clock}", meter::short(n), crate::sheet::sep()),
        };
        let on = viewing.is_some() && job.session.as_deref() == viewing;
        let title = head(branch, on);
        let pad = " ".repeat(name_w.saturating_sub(title.width()));
        let name = format!("{title}{pad}");
        let room = usize::from(width).saturating_sub(2 + name.width() + 2 + stats.width() + 2);
        let what = match &job.ended {
            None => doing(seen, job),
            Some(_) => ended(job, seen.config, now),
        };
        let doing = clip(&what, u16::try_from(room).unwrap_or(0));
        let gap = room.saturating_sub(doing.width()) + 2;
        let style = style(row, focused, on);
        out.push(Line::from(vec![
            lead(focused, style),
            Span::styled(format!("{name}  {doing}{}", " ".repeat(gap)), style),
            Span::styled(stats, style),
        ]));
    }
    if window.below > 0 {
        out.push(hint(out.len(), &words.more, window.below));
    }
    out
}

/// 报完了还列着的（正在看它）：正在做什么那一列写它怎么结束的，照面板的写法去掉括号；完成的只写「完成」，用时在右边
/// （Miyu `ended`）。
fn ended(job: &Job, config: &crate::config::Config, now: Instant) -> String {
    if job.ended.as_ref().is_some_and(|e| e.reason == "done") {
        return config.text().jobs.finished.clone();
    }
    let (state, _) = super::jobs_panel::state(job, config, now);
    state.trim_matches(['（', '）']).to_string()
}

/// 子代理正在做什么（Miyu `notes.rs` 的 `doing`）：在想、在说，或者最新那一步「显示名 · 对象」；一轮没在跑的空着。
fn doing(seen: &Seen, job: &Job) -> String {
    let activity = &job.activity;
    if !activity.busy {
        return String::new();
    }
    let words = &seen.config.text().jobs;
    match &activity.doing {
        Doing::Nothing => String::new(),
        Doing::Thinking => words.doing_thinking.clone(),
        Doing::Replying => words.doing_replying.clone(),
        Doing::Tool { name, subject } => {
            let human = &seen.link.human;
            let mut out = human.step_name(name, &Default::default(), seen.config.language.code());
            if let Some(subject) = subject {
                out.push_str(&crate::sheet::sep());
                out.push_str(&crate::local::home_short(subject));
            }
            out
        }
    }
}

/// 画这一块，记下能点的那几行（主会话那一行起）和每一行是什么（`screen.agent_rows`）。窗口照上一帧的位置画；要摆进窗口
/// 里的那一个（焦点在这一块时是焦点所在的子代理，不在时是正在看的那一个）换了、或者列表的长短变了的那一帧，滚到看得见它
/// （`window.rs`）。
pub fn draw(frame: &mut super::Frame, area: Rect, seen: &Seen, screen: &mut Screen) {
    screen.areas.agent_rows = Rect::default();
    screen.agent_rows.clear();
    if area.height == 0 {
        return;
    }
    let agents = seen.talk.jobs.tree(seen.talk.viewing());
    let most = seen.config.layout.agent_rows;
    let focus = match seen.focus() {
        crate::focus::Focus::Agent(i) => Some(i),
        _ => None,
    };
    let aim = match focus {
        Some(i) => i.checked_sub(1),
        None => seen.talk.viewing().and_then(|v| {
            agents
                .iter()
                .position(|b| b.job.session.as_deref() == Some(v))
        }),
    };
    let aimed = aim.and_then(|a| agents.get(a)).map(|b| b.job.id.as_str());
    let moved = screen.agent_aim.0.as_deref() != aimed || screen.agent_aim.1 != agents.len();
    if moved {
        screen.agent_aim = (aimed.map(str::to_owned), agents.len());
    }
    let window = window::window(agents.len(), most, screen.agent_top, aim.filter(|_| moved));
    screen.agent_top = window.start;
    // 第 0 行是空行，不记；提示行点了往那边翻一页。
    screen.agent_rows.push(AgentRow::Main);
    if window.above_row {
        screen.agent_rows.push(AgentRow::Above);
    }
    if let Some(shown) = agents.get(window.start..window.end) {
        screen.agent_rows.extend(
            shown
                .iter()
                .map(|b| AgentRow::Agent(b.job.session.clone().unwrap_or_default())),
        );
    }
    if window.below > 0 {
        screen.agent_rows.push(AgentRow::Below);
    }
    let rows = u16::try_from(screen.agent_rows.len()).unwrap_or(u16::MAX);
    let clickable = Rect {
        y: area.y + 1,
        height: rows.min(area.height.saturating_sub(1)),
        ..area
    };
    screen.areas.agent_rows = clickable;
    // 指针停在能点的那几行上：那一行亮一档（Miyu `screen.agents_hover`，第 0 行是空行）。抽屉开着时点不动，也不亮（DR-1）。
    let hover = screen
        .pointer
        .filter(|p| clickable.contains(*p) && !seen.talk.drawers.open())
        .map(|p| usize::from(p.y - area.y));
    let lines = lines(
        seen,
        &agents,
        area.width,
        (focus, hover),
        window,
        super::live::now(),
    );
    frame.render_widget(Paragraph::new(lines), area);
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    /// 树的连线和层数记号（TR-1）不在图标那几套里（`config/icons.rs` 的宽度守卫管不到它们）：这里守着各占一格，名字那一列
    /// 才对得齐。
    #[test]
    fn tree_marks_are_one_cell_each() {
        use unicode_width::UnicodeWidthStr;
        for mark in ["│", "├", "└", "›"] {
            assert_eq!(mark.width(), 1, "{mark:?}");
        }
    }

    use super::ended;
    use crate::config::Config;
    use crate::core::{ChildEnd, JobStart};
    use crate::jobs::Jobs;

    /// Miyu `ui/agents.rs::ended`：报完了还列着的那一行，完成的写「完成」，别的照后台面板的状态去掉括号，各写各的（原来一律
    /// 「已停止」）。
    #[test]
    fn a_reported_agent_says_how_it_ended() {
        let config = Config::builtin().unwrap();
        let t0 = Instant::now();
        let said = |reason: &str| {
            let mut jobs = Jobs::default();
            let start = JobStart {
                call_id: String::new(),
                job: "j1".into(),
                agent: true,
                title: "慢慢读".into(),
                session: Some("s1".into()),
                fork: false,
                at: None,
            };
            jobs.start(&start, "慢慢读".into(), t0);
            let end = ChildEnd {
                job: "j1".into(),
                session: "s1".into(),
                reason: reason.into(),
                text: String::new(),
                at: None,
            };
            let job = jobs
                .report(&end, t0 + Duration::from_secs(22))
                .unwrap()
                .clone();
            ended(&job, &config, t0 + Duration::from_secs(99))
        };
        assert_eq!(said("done"), "完成");
        assert_eq!(said("stopped"), "已停止");
        assert_eq!(said("undone"), "撤回时已停止");
        assert_eq!(said("aborted"), "上次退出时已停止");
    }
}
