//! 上一帧画出来的（蓝图 `app.md` 的 `screen` 块）：各块位置、正文的视口、光标、抽屉和面板每一行是第几项、鼠标在哪、
//! 按着的是哪一块，和画的时候要的启动时刻、随机数。画的时候填，鼠标、点击照它认。

use std::time::Instant;

use ratatui::layout::Position;

use super::Grab;
use crate::body_view::BodyView;
use crate::ui::Areas;

/// 上一帧画出来的。
pub struct Screen {
    /// 上一帧各块的位置。
    pub areas: Areas,
    /// 拖滚动条时按像素报鼠标（`pixel_mouse.rs`）；上一帧整个终端几列、几行也记在这里（`pixel.size`，同 Miyu）。
    pub pixel: crate::pixel_mouse::PixelMouse,
    /// 这一帧当急的画，不等下一拍（会话补完换上来；`main.rs` 取走）。
    pub draw_now: bool,
    /// 正文区：滚到哪、悬在哪、选了哪。
    pub view: BodyView,
    /// 这一帧的光标停在哪、显不显示；画的时候填，画完 `main` 写出去（蓝图「每一帧」）。
    pub caret: crate::caret::Caret,
    /// 抽屉每一行是第几项（点哪一行点中哪一项）；上一帧排出来的。
    pub drawer_rows: Vec<Option<usize>>,
    /// 后台面板每一行是第几条命令（点哪一行点中哪一条）；上一帧排出来的。
    pub panel_rows: Vec<Option<usize>>,
    /// 鼠标最后在哪一格；还没动过是 `None`。
    pub pointer: Option<Position>,
    /// 按着鼠标时是哪一块的。
    pub grab: Option<Grab>,
    /// 程序启动的时刻：转圈照它算第几帧。落下的拍子不追的时候往后挪（`ui/live.rs` 的 `pace`）。
    pub started: Instant,
    /// 上一帧转圈转到第几格（`pace` 用）；还没画过的是 `None`。
    pub spun: Option<u128>,
    /// 主循环要画的这一帧的时刻（`run.rs` 填，[`Screen::clock`] 取走）：填了的，转圈那一段字带记号（`ui/live.rs`）。
    pub at: Option<Instant>,
    /// 随时间变的画面留给快路径的（`ui/live.rs`）。
    pub live: crate::ui::live::Live,
    /// 压缩那一行的进度条一顿一顿地追，停多久、追几格要的随机数。
    pub rng: crate::rng::Rng,
    /// 运行状态行换到了哪个词（`pulse.rs`）。
    pub pulse: crate::pulse::Pulse,
    /// 侧边栏「跳转消息」每一行跳到哪（常驻的条目，或者放掉的段里的一句），照 `areas.jumps` 从上往下；上一帧排出来的。
    pub jumps: Vec<super::Spot>,
    /// 侧边栏「文件修改」每一行是第几个文件（「还有 N 个」那一行是第一个没列出来的），照 `areas.files` 从上往下；上一帧
    /// 排出来的。
    pub files: Vec<usize>,
    /// 「文件修改」那一页上一帧画成什么样（`ui/files_page.rs`）。
    pub files_page: crate::ui::FilesFrame,
    /// 正文顶上钉着的是哪一条你说的话（条目编号，`ui/pinned.rs`）；没钉时是 `None`。
    pub pinned: Option<u64>,
    /// 侧边栏「最近会话」每一行是哪个会话，照 `areas.recent` 从上往下；上一帧排出来的。
    pub recent: Vec<String>,
    /// 侧边栏从第几行露起（Miyu 排期第 14 条：内容比侧边栏高时滚轮滚它，画的时候照一共多高限住）。
    pub side_top: u16,
    /// 侧边栏的选区和上一帧写了字的行（`side_select.rs`）。
    pub side_select: crate::side_select::SideSelect,
    /// 子代理状态行每一行是什么，照 `areas.agent_rows` 从上往下；上一帧排出来的（`ui/agents.rs`）。
    pub agent_rows: Vec<AgentRow>,
    /// 子代理状态行的窗口从第几个子代理画起（子代理多于 `layout.agent_rows` 时这一块能滚，`ui/agents/window.rs`）：画的时候
    /// 限住，滚轮、点提示行改它。
    pub agent_top: usize,
    /// 上一帧要摆进窗口里的那一个子代理（编号）和一共列着几个：换了才滚到看得见它，没换的照 `agent_top` 画（滚轮滚开了
    /// 不跳回来）。
    pub agent_aim: (Option<String>, usize),
}

impl Screen {
    /// 这一帧的钟（`ui/live.rs`）：主循环填了时刻的照它、带记号；没填的（测试直接画）照现在。`spin_ms` 是转圈的间隔。
    pub fn clock(&mut self, spin_ms: u64) -> crate::ui::live::Clock {
        let at = self.at.take();
        let now = at.unwrap_or_else(Instant::now);
        crate::ui::live::pace(&mut self.started, &mut self.spun, now, spin_ms);
        crate::ui::live::Clock {
            now,
            started: self.started,
            spin_ms,
            marks: at.is_some(),
        }
    }
}

/// 子代理状态行能点的一行（`ui/agents.rs`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentRow {
    /// 主会话：点了回主会话。
    Main,
    /// 一个子代理，切到它的会话（编号；没有会话的是空的，点了不切）。
    Agent(String),
    /// 「上面还有 N 个」：点了往上翻一页。
    Above,
    /// 「还有 N 个」：点了往下翻一页。
    Below,
}

impl Screen {
    /// 刚起来：什么都还没画。
    pub fn new() -> Self {
        Self {
            areas: Areas::default(),
            pixel: crate::pixel_mouse::PixelMouse::default(),
            view: BodyView::default(),
            caret: crate::caret::Caret::default(),
            drawer_rows: Vec::new(),
            panel_rows: Vec::new(),
            pointer: None,
            grab: None,
            draw_now: false,
            jumps: Vec::new(),
            files: Vec::new(),
            files_page: crate::ui::FilesFrame::default(),
            pinned: None,
            recent: Vec::new(),
            side_top: 0,
            side_select: crate::side_select::SideSelect::default(),
            agent_rows: Vec::new(),
            agent_top: 0,
            agent_aim: (None, 0),
            started: Instant::now(),
            spun: None,
            at: None,
            live: crate::ui::live::Live::default(),
            rng: crate::rng::Rng::from_clock(),
            pulse: crate::pulse::Pulse::new(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(1, |d| d.subsec_nanos().into()),
            ),
        }
    }
}
