//! 画一帧：上面是正文，下面是圆角的输入框，框下面一行是用量。
//!
//! 版式照网页的聊天输入框：框居中、跟着窗口变宽，正文和框一样宽；框里只有文字，
//! 框下面一行左边是模型，右边是用量。

mod above;
mod agents;
mod frame;
pub use frame::Frame;
mod answered_rows;
pub(crate) mod body;
mod bottom_button;
mod compaction_rows;
mod diff_rows;
mod done_row;
pub(crate) mod effort_list;
pub mod estimate;
pub(crate) mod field;
mod files_page;
pub(crate) mod preset_list;
pub use files_page::FilesFrame;
pub(crate) mod footer;
mod foreign_rows;
pub mod help;
pub mod hint_keys;
mod history;
mod home;
mod input_box;
mod jobs_panel;
mod loop_tag;

mod layout;
pub mod live;
mod live_rows;
mod margins;
mod md_cache;
mod overlay;
mod panel;
mod panels;
mod pinned;

pub use history::{
    Room as HistoryRoom, index_at as history_index_at, lines as history_lines,
    list_rows as history_list_rows, side as history_side,
};
pub use menu::{index_at as menu_index_at, rows as menu_rows};
mod menu;
pub(crate) mod model_list;
mod recent;
mod report_rows;
pub mod row_cache;
pub mod rows;
mod session_list;
mod settings;
/// 画配置界面（开头的测试照整屏查，`settings/opening/tests.rs`）。
#[cfg(test)]
pub(crate) use settings::draw as draw_settings;
mod status;
pub(crate) mod status_box;
pub(crate) mod timeline;
pub use timeline::{release_on_fold, tail_rows};
// shell 集成借的几样（`app/inline.rs`）：抽屉排几行、画抽屉，输入框里的一行字。
pub(crate) use input_box::styled_line;

/// shell 集成（`shellhook/run/`）：开着的面板（`/model`、`/sessions` 这些）画成一块，`width` 宽、连边框最高 `most` 行；样子同全屏贴在输入框
/// 上面的那个框（圆角框，标题嵌在上边框、按键提示嵌在下边框，里面上下各空一行）。没有面板、面板还没有内容的是 `None`。
///
/// `keys` 是下边框写不写按键提示：整个印出来就完的（`/help`、`/status`）没有键可按，不写（坑 C6：提示只写 shell 里有的键）。
/// `dropped` 是提示里不写的那几个键（shell 里办不了的，例如 `/preset` 框里开配置界面的 `e`、`a`）。
pub(crate) fn panel_block(
    seen: &crate::app::Seen,
    (width, most): (u16, u16),
    keys: bool,
    dropped: &[&str],
) -> Option<ratatui::buffer::Buffer> {
    let inner = width.saturating_sub(4).max(1);
    let room = most.saturating_sub(2 + panel::PAD).max(1);
    let (mut chrome, lines, _) = panels::content(seen, inner, usize::from(room));
    match &mut chrome.hint {
        _ if !keys => chrome.hint = None,
        // 提示是「键 做什么」一段一段用「 · 」连起来的：`dropped` 里的那几个键的段不写。
        Some(hint) if !dropped.is_empty() => {
            let kept: Vec<&str> = hint
                .split(" · ")
                .filter(|part| !dropped.contains(&part.split(' ').next().unwrap_or_default()))
                .collect();
            *hint = kept.join(" · ");
        }
        _ => {}
    }
    if lines.is_empty() {
        return None;
    }
    let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let outer = Rect::new(0, 0, width, rows.saturating_add(2 + panel::PAD));
    let mut buffer = ratatui::buffer::Buffer::empty(outer);
    let text = Rect::new(2, 1 + panel::PAD / 2, inner, rows);
    panel::draw(&mut Frame::new(&mut buffer), outer, text, chrome, lines);
    Some(buffer)
}
mod shell_rows;
pub(crate) mod sidebar;
mod undo_rows;
// 累计那一段的写法 `total_text`：Android 上 ACP 报用量明细照同一份（`remote/usage.rs`）。
pub(crate) mod usage_cell;
mod user_rows;
pub mod wide;

#[cfg(test)]
mod test_support;

use ratatui::layout::Rect;

use crate::app::App;

use layout::text_width;
pub use layout::{Areas, areas};
pub(super) use layout::{above, box_width, list_text};

/// 画一帧。顺手把各块的位置记进 `app`，鼠标事件要用。
pub fn draw(frame: &mut Frame, app: &mut App) {
    live::begin(app.screen.clock(app.config.timeline.spinner_ms));
    app.screen.caret.begin();
    // 焦点停在子代理上、列表变了：先找回它（`app/agents.rs`）。
    app.settle_agents();
    if let Some(open) = &app.settings {
        if let Some(at) = settings::draw(frame, open) {
            app.screen.caret.put(at, true);
        }
        return;
    }
    // 「文件修改」那一页开着：整屏归它，对话不画（`files_page.rs`）。
    if app.files_open() {
        files_frame(frame, app);
        return;
    }
    let home = app.talk.home();
    // 不在首页、窗口够宽才分出侧边栏（`sidebar.rs`）；首页、窄屏的侧边栏宽是 0，那一栏的代码不跑。
    let (main, side) = if home {
        let area = frame.area();
        (area, Rect::new(area.right(), area.y, 0, area.height))
    } else {
        sidebar::split(frame.area(), &app.config.layout)
    };
    // 看得到侧边栏：「最近会话」旧了的向引擎要一份新的（`app/sessions.rs`）；看不到的不扫（设计第五节第 12 条）。
    if side.width > 0 {
        app.want_recent();
    }
    // 要改状态的先做完：换提示、斜杠命令列表（几个列表占同一个地方，开哪个照 `app/frame.rs`）。
    let crate::app::Lists { matches } = app.before_frame();
    let running = app.talk.transcript.running.is_some();
    let queued: Vec<String> = app
        .talk
        .transcript
        .queued()
        .map(|e| {
            let said = e.text.split_whitespace().collect::<Vec<_>>().join(" ");
            // 跑命令的写成「! 命令」（「人自己跑命令 `!`」第 2 条）。
            match e.shell {
                Some(_) => format!("! {said}"),
                None => said,
            }
        })
        .collect();
    let count = u16::try_from(queued.len()).unwrap_or(u16::MAX);
    // 输入框上面那一块（`above.rs`）：首页的框收窄了，照首页框里的字宽排。
    let above_width = if home {
        home::text_width(main.width, &app.config.layout)
    } else {
        text_width(main.width, &app.config.layout)
    };
    let above_lines = above::lines(app, above_width);
    let above_rows = u16::try_from(above_lines.len()).unwrap_or(u16::MAX);
    // 框里占几行：输入的字的行数。
    let box_rows = |w: u16| app.typing.input.rows(w);
    let layout_used = &app.config.layout;
    // 子代理状态行（`agents.rs`）：没有列着的子代理不占行；有的底栏往上让这么多行（同 Miyu）。首页没有子代理。
    let agent_rows = if home {
        0
    } else {
        let listed = app.talk.jobs.listed(app.talk.viewing()).len();
        agents::height(listed, app.config.layout.agent_rows)
    };
    let above_agents = Rect {
        height: main.height.saturating_sub(agent_rows),
        ..main
    };
    // 空会话是首页：整组上下居中（`tui.md`「空会话的首页」）。列表占几行交给 `place` 定位。
    let place = |menu_rows: u16| {
        if home {
            home::areas(main, &box_rows, layout_used, menu_rows, above_rows)
        } else {
            areas(
                above_agents,
                &box_rows,
                layout_used,
                menu_rows,
                (running, count),
                above_rows,
            )
        }
    };
    // 输入框上面的列表最多能占几行（连框）：放不下的由各列表自己瘦身（「窗口小的时候」第 1 条）。框里的几条照这一帧
    // 量出来的宽度排：首页的输入框窄一些（「斜杠命令列表」第 3 条）。
    let probe = place(u16::MAX);
    let room = probe.menu.height;
    let inner = panel::room(room);
    let width = probe.menu_text.width;
    // 整个终端几列几行：历史列表的框多高、预览放不放右边照它，鼠标认行时照上一帧的这一份（Miyu `29d8b1ec`、`741c4866`）。
    let area = frame.area();
    app.screen.pixel.size = (area.width, area.height);
    // 历史列表排成的行：占几行、画什么都照它（`history.rs` 的 `lines`）。
    let history_laid = if app.typing.history.open {
        let (list, _) = app.list_items();
        let found = app.typing.history.matches(&list);
        // 框的高度照全部历史和窗口定死，筛少了不缩（Miyu「输入历史列表」第 1 条「高度」，发版前 check 第 52 条）。
        let room = history::Room {
            width,
            max: usize::from(inner),
            screen: area.height,
            columns: area.width,
            total: list.len(),
        };
        history::lines(
            &app.typing.history,
            &found,
            room,
            &app.config,
            live::system(),
        )
    } else {
        Default::default()
    };
    // 帮助框（`/help`）放在这个位置（`panels.rs`）。由命令打开的框里上下各空一行（`panel::PAD`），放不下的不空；
    // 打字时弹的列表不空。
    let panel_open = app.boxes.panel.is_some();
    let pad = panel_open && inner > panel::PAD;
    let panel_room = if pad { inner - panel::PAD } else { inner };
    // 没开面板的不排：`panels::content` 这时交回的也是空的（标题、提示、行、行号都空），但它是个大函数，每一帧白走一趟、
    // 空闲时它的页也一直在内存里（2026-11-27 帮手五十四）。
    let (panel_chrome, panel_lines, panel_rows) = if panel_open {
        panels::content(&app.seen(), width, usize::from(panel_room))
    } else {
        Default::default()
    };
    let menu_shown = menu::rows(app.config.layout.menu_rows, inner);
    // 框里的几条，放得下框的加上上下两条边（`tui.md`「斜杠命令列表」第 3 条）。
    let items = if panel_open {
        panel_lines.len() + if pad { usize::from(panel::PAD) } else { 0 }
    } else if app.typing.history.open {
        history_laid.rows.len()
    } else {
        matches.as_ref().map_or(0, |m| m.len().min(menu_shown))
    };
    let menu_rows = panel::height(u16::try_from(items).unwrap_or(u16::MAX), room);
    let mut areas = place(menu_rows);
    if agent_rows > 0 {
        areas.agent_block =
            layout::agents_area(areas.footer, agent_rows, layout_used).intersection(main);
    }
    if pad {
        areas.menu_text = panel::padded(areas.menu_text);
    }
    // 正文的滚动条贴在这一栏最右边（`body_view.rs` 的 `bar_x`）。
    app.screen.view.bar_x = Some(main.right().saturating_sub(1));
    areas.sidebar = side;
    app.screen.areas = areas;
    app.screen.panel_rows = panel_rows;
    if home {
        let (seen, screen) = app.parts();
        sidebar::clear(screen);
        home::draw(frame, areas, &seen);
    } else {
        let (seen, screen) = app.parts();
        body::draw(frame, areas, &seen, screen);
        if side.width > 0 {
            sidebar::draw(frame, side, &seen, screen);
        } else {
            sidebar::clear(screen);
        }
    }
    let facts = input_box::Facts::of(&app.seen(), home);
    input_box::draw_box(
        frame,
        areas,
        (&app.config, facts),
        &mut app.typing.input,
        &mut app.screen,
    );
    // 上面那一块、运行状态行、排队的消息先画：输入框上面的框是覆盖层，开着时盖在它们上面（「斜杠命令列表」第 1 条）。
    frame.render_widget(ratatui::widgets::Paragraph::new(above_lines), areas.above);
    live::pulse_row(frame, areas.pulse, app);
    // 指针停在哪一条排队的话上：那一行后面写「点击撤回」（2026-10-22 项目主人定点那条撤回）。
    let hovered = app
        .screen
        .pointer
        .filter(|p| areas.queued.contains(*p))
        .map(|p| p.y - areas.queued.y)
        // 循环、定时触发交进来的（WD-1）、别的会话发来的（WD-2）退不回：不写「点击撤回」。
        .filter(|&row| {
            (app.talk.transcript.queued().nth(usize::from(row))).is_some_and(|e| e.withdrawable())
        });
    let look = status::Queued {
        mark: &app.config.layout.queued_mark,
        // 没有排队的话就用不到这句：不为它读整份界面上的字（`Config::text`）。
        hint: if queued.is_empty() {
            ""
        } else {
            &app.config.text().queued_withdraw
        },
        hovered,
    };
    status::queued(frame, areas.queued, &queued, &look);
    // 循环的下一次（Miyu 终端 `ui/goal_tag.rs::draw_line` 画在 `areas.goal`）：首页不写（同 Miyu「长期目标」第 5 条）；列表、
    // 面板后画，开着时盖在它上面；回到底部的按钮后画，也盖在它上面。
    // 没有循环的（`loop_tag::tag` 交回 `None`）不进那个函数（2026-11-27 帮手五十四，下同：冷的几样各成一个函数，排函数时
    // 排到不常用的地方，不和每一帧都走的挤在同几页里）。
    if !home && app.talk.looping.is_some() {
        loop_frame(frame, areas.goal, app);
    }
    let lists = crate::app::Lists { matches };
    let history = history_laid;
    // 命令列表、历史列表、面板一个都没开的不画（`overlay::draw` 里三样都不画，同上不白走一趟）。
    if lists.matches.is_some() || app.typing.history.open || app.boxes.panel.is_some() {
        overlay::draw(
            frame,
            app,
            areas,
            &lists,
            history,
            (panel_chrome, panel_lines),
        );
    }
    // 让给抽屉了（高是 0）的不画，也不留点得中的格子。
    let hits = if areas.footer.height == 0 {
        footer::Hits::default()
    } else {
        let seen = app.seen();
        footer::draw(frame, areas.footer, &seen, &app.screen)
    };
    app.screen.areas.usage_cell = hits.usage;
    app.screen.areas.compact = hits.compact;
    app.screen.areas.jobs_button = hits.jobs;
    if agent_rows > 0 {
        agents_frame(frame, areas.agent_block, app);
    }
    // 不在首页才有正文可翻。
    app.screen.areas.bottom = if home {
        Rect::default()
    } else {
        bottom_button::draw(frame, &app.seen(), &app.screen)
    };
    // 提示最后画，浮在正文上面；底边紧贴输入框，在回答时紧贴运行状态行（`tui.md`「提示」）；开着框时贴着框的上边，在框的
    // 上边框上面一行：`menu` 连着框，`menu.y` 就是上边框那一行，提示要清掉它占的整行，压上去上边框就整条没了（miyu-tui
    // `646ba492`，2026-11-10 项目主人报 /sessions 里删了会话弹的提示把列表的上边框弄没了）。
    let toast_bottom = if running && areas.pulse.height > 0 {
        areas.pulse.y.saturating_sub(1)
    } else {
        areas.body.bottom()
    };
    let toast_bottom = if areas.menu.height > 0 {
        toast_bottom.min(areas.menu.y.saturating_sub(1))
    } else {
        toast_bottom
    };
    status::toast(
        frame,
        (areas.text.x, (areas.body.x, areas.body.right())),
        toast_bottom,
        areas.text.width,
        &app.seen(),
    );
}

#[cfg(test)]
mod tests;

/// 「文件修改」那一页（`files_page.rs`）：整屏归它。
#[cold]
#[inline(never)]
#[optimize(size)]
fn files_frame(frame: &mut Frame, app: &mut App) {
    let (seen, screen) = app.parts();
    if let Some(page) = &seen.boxes.files_page {
        files_page::draw(frame, page, &seen, &mut screen.files_page);
    }
}

/// 循环的下一次（`loop_tag.rs`）。
#[cold]
#[inline(never)]
fn loop_frame(frame: &mut Frame, goal: Rect, app: &App) {
    if let Some(text) = loop_tag::tag(
        app.talk.looping.as_ref(),
        &app.config,
        (live::stamp(), crate::zone::local()),
    ) {
        let mark = &app.config.icons.loop_mark;
        loop_tag::draw(frame, goal, Rect::default(), (&text, mark));
    }
}

/// 子代理状态行（`agents.rs`）。
#[cold]
#[inline(never)]
#[optimize(size)]
fn agents_frame(frame: &mut Frame, area: Rect, app: &mut App) {
    let (seen, screen) = app.parts();
    agents::draw(frame, area, &seen, screen);
}
