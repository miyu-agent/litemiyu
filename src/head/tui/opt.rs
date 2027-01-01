//! 界面的配置项，一行一项（写法见 [`opts`]）。每一项是什么、能写什么写在 `docs/配置.md` 里，测试对着它查。属于 head 层。

#[cfg(test)]
pub use crate::base::opt::Back;
use super::keys::{LIST, LOOSE, PANEL};
use super::term::Key::{self as K, Char};
use super::words::{self, EACH, ICON, LINE, LANG, SET, THREE, TIP, WORDS};
use crate::base::keys::{ALT, CTRL, MUST, SHIFT, all, one};
use crate::base::opt::{self, Kind::*, NO_COLOR, opts};

opts! {
    // 收着的一步，标题下面各预览几行。0 是那一块整个不排，也不为它读、不为它留东西。
    EXPAND = "tui.timeline_expand_thought", 0, Flag; // 思考直接铺开全文，和点开了一样；这时下一项只用于人收起的
    THOUGHT_ROWS = "tui.timeline_thought_rows", 10, Num(0, 60); // 思考的最后几行
    PREVIEW_ROWS = "tui.timeline_preview_rows", 0, Num(0, 60); // 命令原文的头几行
    OUTPUT_ROWS = "tui.timeline_output_rows", 0, Num(0, 60); // 前台命令输出的最后几行，在命令的预览下面，结束以后留着
    BACKGROUND_ROWS = "tui.timeline_background_rows", 10, Num(0, 60); // 后台命令输出的最后几行，同上
    FOLD = "tui.timeline_fold", 1, Flag; // 走完的步骤收成一行概要
    SHELL_ROWS = "tui.shell_rows", 10, Num(1, 1000); // 人自己运行的命令（`!`）：跑着时输出的最后几行，跑完以后头尾各几行
    WHEEL_ROWS = "tui.wheel_rows", 3, Num(1, 20);
    PAGE_PERCENT = "tui.page_percent", 50, Num(10, 100);
    STOP_AT_TOP = "tui.stop_at_answer_top", 1, Flag; // 正在写的回答比一屏长时停在它的开头
    TAB = "tui.tab", 4, Num(1, 16);

    // 版面，见 `Geo::of`。左边的留白至少 2 列：提示符画在里面。
    WIDTH_PERCENT = "tui.width_percent", 90, Num(30, 100);
    NARROW_BELOW = "tui.narrow_below", 20, Num(0, 1000);
    COMPACT_BELOW = "tui.compact_below", 100, Num(0, 1000);
    SIDE_GAP = "tui.side_gap", 2, Num(0, 10);
    COMPACT_SIDE_GAP = "tui.compact_side_gap", 1, Num(0, 10);
    PAD_LEFT = "tui.pad_left", 3, Num(2, 10);
    PAD_RIGHT = "tui.pad_right", 2, Num(0, 10);
    COMPACT_PAD_LEFT = "tui.compact_pad_left", 2, Num(2, 10);
    COMPACT_PAD_RIGHT = "tui.compact_pad_right", 1, Num(0, 10);
    BODY_INDENT = "tui.body_indent", 2, Num(0, 10);
    HOME_WIDTH = "tui.home_max_width", 80, Num(20, 1000);
    HOME_SESSIONS = "tui.home_sessions", 1, Flag; // 首页的输入框下面列不列最近的会话，见 app/recents.rs
    HOME_SESSION_ROWS = "tui.home_session_rows", 8, Num(1, 50); // 至多几个
    SIDEBAR_FROM = "tui.sidebar_from", 120, Num(0, 1000); // 窗口至少这么宽，右边才有侧边栏；0 是没有，见 app/side.rs
    SIDEBAR_WIDTH = "tui.sidebar_width", 38, Num(20, 200); // 它有多宽，不算和正文之间的竖线
    SIDEBAR_JUMPS = "tui.sidebar_jumps", 8, Num(0, 100); // 「跳转消息」至多几句，0 是没有这一段
    SIDEBAR_SESSIONS = "tui.sidebar_sessions", 8, Num(0, 100); // 「最近会话」至多几个，0 是没有这一段
    SIDEBAR_REFRESH_S = "tui.sidebar_refresh_s", 10, Num(1, 3600); // 列着的会话有在别的窗口里运行的，隔几秒再看一次

    // 输入框、列表和提示。
    MAX_ROWS = "tui.max_rows", 8, Num(1, 50);
    FOLD_LINES = "tui.paste_fold_lines", 10, Num(1, 1000);
    FOLD_CHARS = "tui.paste_fold_chars", 800, Num(1, 100_000);
    CLIP_S = "tui.clipboard_timeout_s", 3, Num(1, 60); // 按了粘贴的按键，读剪贴板至多等多久
    BAR_WIDTH = "tui.context_bar_width", 20, Num(1, 200); // 上下文的那一根条有几格，见 `meter::bar`
    MENU_ROWS = "tui.menu_rows", 5, Num(1, 50);
    SESSION_ROWS = "tui.session_rows", 10, Num(1, 50);
    MODEL_ROWS = "tui.guide_model_rows", 16, Num(1, 50); // 配置程序用的，主程序只认得它
    NAME_CHARS = "tui.session_name_chars", 200, Num(1, 1000); // `/rename` 起的名字最多几个字
    NAME_WIDTH = "tui.session_name_width", 36, Num(2, 1000); // 名字写在输入框右上角、会话列表里时最多占几列
    RETRY_S = "tui.session_retry_s", 5, Num(1, 3600); // 会话日志一时读不了，隔几秒自己再打开一次
    RETRIES = "tui.session_retries", 6, Num(0, 1000); // 至多试几次
    HANDOVER_MS = "tui.handover_ms", 3000, Num(0, 600_000); // 会话在别的窗口的后台，请它放手至多等多久；0 是不请
    CWD_WIDTH = "tui.session_cwd_width", 24, Num(8, 1000); // 会话列表里，工作目录长过几列的只写最后两层
    AGENT_ROWS = "tui.agent_rows", 5, Num(1, 50); // 输入框下面最多列几个子代理
    HISTORY_ROWS = "tui.history_rows", 0, Num(0, 50); // 输入历史和 `/jump` 的列表；0 是照窗口的高定
    HISTORY_PREVIEW = "tui.history_preview_rows", 6, Num(1, 50); // 它们的预览在列表下面时写几行
    JOB_ROWS = "tui.background_output_rows", 12, Num(1, 60); // 后台面板里展开的那一条，输出的最后几行
    JOB_TICK_MS = "tui.background_refresh_ms", 1000, Num(100, 60_000); // 面板开着、有在跑的时，用时隔多久走一格
    NOTICE_MS = "tui.notice_ms", 2000, Num(200, 60_000);
    CONFIRM_MS = "tui.confirm_quiet_ms", 300, Num(50, 2000); // 确认删除会话的那一下以后要安静这么久（补全出来的 `/delete` 以前也要），见 app/sessions.rs；按住时每秒不到四次的分不出来
    CONFIG_EXIT_MS = "tui.config_exit_ms", 2000, Num(500, 60_000); // 要退出时至多等配置程序这么久；它自己要等编辑器 200 毫秒，所以不能太短
    WEB = "features.web", 1, Flag; // 随程序装的 `web` 给不给 AI 用；`tool` 命令自己读，见 `env::web`，这里只认得它
    MODE = "tui.keys", 1, Text(words::MODE); // 操作方式：0 是方向键，1 是 Vim
    DOUBLE_CLICK_MS = "tui.double_click_ms", 400, Num(50, 5000);
    ESC_WINDOW_MS = "tui.esc_window_ms", 1500, Num(200, 60_000);
    ESC_WAIT_MS = "tui.esc_wait_ms", 30, Num(5, 1000);
    PASTE_GAP_MS = "tui.paste_gap_ms", 40, Num(5, 1000); // 没有标记的粘贴，两段隔多久以内算同一次（见 `term::Decoder::burst`）
    PASTE_END_MS = "tui.paste_end_ms", 1000, Num(100, 60000); // 粘贴停了多久还没有结束记号，就不再等（见 `term::Decoder::cut`）
    COLOR_RECHECK_S = "tui.color_recheck_s", 5, Num(0, 86_400); // 停了这么久再按键，重新问终端的颜色；0 是不问
    COLOR_WAIT_MS = "tui.color_wait_ms", 500, Num(0, 10_000); // 退出时终端还没有答完它的颜色，从问的时候起至多等这么久，见 `term::hear_out`

    // 动画和刷新。
    TICK_MS = "tui.animation_interval_ms", 120, Num(40, 1000);
    BLUR_TICK_MS = "tui.unfocused_animation_interval_ms", 1000, Num(40, 60_000); // 窗口没有焦点、没有回合在跑的时候
    FRAME_MS = "tui.frame_ms", 50, Num(16, 1000); // 核心的更新引起的重画最多这么勤（按键引起的马上画）
    SWEEP_MS = "pulse.sweep_ms", 3000, Num(200, 60_000);
    BAND = "pulse.band", 150, Num(10, 1000); // 亮光的半宽，百分之几个字
    PULSE_DIM = "pulse.dim", 85, Num(0, 100);
    LIFT = "pulse.lift", 35, Num(0, 100);
    DOTS = "pulse.dots", 3, Num(0, 10);
    QUIET_MS = "pulse.quiet_ms", 2000, Num(0, 3_600_000);
    // 最短比最长还大时照最短的（见 `Pulse::rand`）。
    DWELL_MIN_MS = "pulse.dwell_min_ms", 12_000, Num(1000, 3_600_000);
    DWELL_MAX_MS = "pulse.dwell_max_ms", 20_000, Num(1000, 3_600_000);
    IDLE_MIN_MS = "pulse.idle_min_ms", 30_000, Num(1000, 3_600_000);
    IDLE_MAX_MS = "pulse.idle_max_ms", 45_000, Num(1000, 3_600_000);
    LATER_S = "pulse.later_after_s", 30, Num(0, 86_400);
    LATEST_S = "pulse.latest_after_s", 90, Num(0, 86_400);

    // 历史和上限。改大了多占内存。
    HISTORY_KB = "tui.history_kb", 32, Num(0, 4096);
    SHARED = "tui.history_shared", 1, Flag; // 0 是只有看着的会话里输入过的，见 `App::own_history`
    ENTRY_KB = "tui.history_entry_kb", 64, Num(1, 1024);
    PASTE_MAX_MB = "tui.paste_max_mb", 1, Num(1, 64);
    COPY_MAX_MB = "tui.copy_max_mb", 1, Num(1, 64);
    OPENER = "tui.opener", 0, Text(LINE); // 打开链接用的程序，可以带参数；没有写的见 `app::OPENERS`
    CLEARED = "tui.cleared_drafts", 3, Num(2, 100); // 清空输入框以后，按 ↑ 找得回最近的几份；清一次最多收起两份，所以从 2 起

    // 颜色，默认是 Tokyo Night 深色。哪种角色用哪一项见 theme.rs。
    TEXT = "color.text", NO_COLOR, Color;
    DIM = "color.dim", 0x828bb8, Color;
    FAINT = "color.faint", 0x565f89, Color;
    HOVER = "color.hover", 0xa9b1d6, Color; // 鼠标停在上面的一步、一段里暗的字：比暗的亮，比普通文字暗
    ACCENT = "color.accent", 0x7aa2f7, Color;
    HEADING = "color.heading", NO_COLOR, Color;
    CODE = "color.code", 0x7dcfff, Color;
    LINK = "color.link", 0x6a8fd8, Color;
    QUOTE = "color.quote", like(DIM), Color;
    STRONG = "color.strong", 0xe5a07a, Color;
    EMPHASIS = "color.emphasis", 0xa9b1d6, Color;
    TABLE_HEAD = "color.table_head", like(ACCENT), Color;
    THOUGHT = "color.thought", 0x41a6b5, Color;
    THOUGHT_HOVER = "color.thought_hover", 0x6db3cb, Color;
    ERROR = "color.error", 0xf7768e, Color;
    GOOD = "color.good", 0x9ece6a, Color;
    WARN = "color.warn", 0xe0af68, Color;
    USER_BAR = "color.user_bar", like(ACCENT), Color;
    BORDER = "color.border", like(DIM), Color;
    PROMPT = "color.prompt", like(ACCENT), Color;
    MODEL = "color.model", NO_COLOR, Color;
    CHIP = "color.chip", 0xbb9af7, Color;
    CHIP_GROUND = "color.chip_ground", 0x3a3450, Color;
    PICKED_TEXT = "color.picked_text", 0x1a1b26, Color;
    PICKED = "color.picked", like(ACCENT), Color;
    SHADE = "color.shade", 0x292e42, Color;
    CODE_NUMBER = "color.code_number", 0xff9e64, Color;
    CODE_TYPE = "color.code_type", 0x2ac3de, Color;
    CODE_PROPERTY = "color.code_property", 0x73daca, Color;
    CODE_OPERATOR = "color.code_operator", 0x89ddff, Color;

    // 按键。记号见 keys.rs；另开一组按键（只在某个面板开着时有用的）加一个组的记号就行，不会和这里的算撞。
    NEWLINE = "keys.newline", all(&[on(SHIFT, K::Enter), on(ALT, K::Enter), on(CTRL, Char('j'))]), Key(LOOSE);
    TEXT_START = "keys.text_start", on(CTRL, Char('a')), Key(LOOSE);
    TEXT_END = "keys.text_end", on(CTRL, Char('e')), Key(LOOSE);
    WORD_LEFT = "keys.word_left", on(CTRL, K::Left), Key(LOOSE);
    WORD_RIGHT = "keys.word_right", on(CTRL, K::Right), Key(LOOSE);
    DELETE_WORD = "keys.delete_word", all(&[on(CTRL, Char('w')), on(CTRL, K::Back), on(ALT, K::Back)]), Key(LOOSE);
    STASH = "keys.stash", on(CTRL, Char('s')), Key(LOOSE);
    HISTORY = "keys.history", on(CTRL, Char('r')), Key(0);
    PASTE = "keys.paste", all(&[on(CTRL, Char('v')), on(ALT, Char('v'))]), Key(0); // 读剪贴板，图片也收；终端自己的粘贴另算
    EDITOR = "keys.editor", on(CTRL, Char('g')), Key(0); // 用外部编辑器写框里的话
    CLEAR = "keys.clear", on(CTRL, Char('c')), Key(MUST); // 也管中断
    QUIT = "keys.quit", on(CTRL, Char('d')), Key(MUST);
    REDRAW = "keys.redraw", on(CTRL, Char('l')), Key(0);
    SUSPEND = "keys.suspend", on(CTRL, Char('z')), Key(0);
    PAGE_UP = "keys.page_up", on(0, K::PgUp), Key(LOOSE);
    PAGE_DOWN = "keys.page_down", on(0, K::PgDn), Key(LOOSE);
    BOTTOM = "keys.bottom", on(CTRL, K::End), Key(0);
    EFFORT_UP = "keys.effort_up", on(SHIFT, K::Up), Key(0);
    EFFORT_DOWN = "keys.effort_down", on(SHIFT, K::Down), Key(0);
    LIST_UP = "keys.list_up", all(&[on(0, Char('k')), on(CTRL, Char('k'))]), Key(LIST);
    LIST_DOWN = "keys.list_down", all(&[on(0, Char('j')), on(CTRL, Char('j'))]), Key(LIST);
    LIST_FIND = "keys.list_search", on(0, Char('/')), Key(LIST);
    LIST_ONCE = "keys.list_session_only", all(&[on(0, Char('s')), on(CTRL, Char('s'))]), Key(LIST); // 选中的模型、思考强度只给当前会话用
    JOB_UP = "keys.background_up", all(&[on(0, Char('k')), on(CTRL, Char('k'))]), Key(PANEL);
    JOB_DOWN = "keys.background_down", all(&[on(0, Char('j')), on(CTRL, Char('j'))]), Key(PANEL);
    JOB_STOP = "keys.background_stop", on(0, Char('x')), Key(PANEL);

    LANGUAGE = "ui.language", 1, Text(LANG); // 存的是什么见 tx.rs；起来以后没有写的照系统的语言

    // 图标和用语。能写什么见 words.rs；默认是 0 的几段字，没有写的时候用 tx.rs 里的。
    THEME = "tui.theme_mode", 0, Text(words::LOOK); // 明暗：0 是跟随终端，1 是深色，2 是浅色
    FILL = "tui.theme_background", 1, Text(words::GROUND); // 铺不铺底色：0 是不铺，1 是不照终端的颜色画时才铺，2 是一直铺，见 `theme::wear`
    ICONS = "tui.icons", 1, Text(SET); // 0 是普通字符，1 是 Nerd Font；没有单独写的几个图标跟着它，下面写的是普通的那一套
    ICON_SHELL = "icon.shell", '$' as u32, Text(ICON);
    ICON_VIEW = "icon.view", '⚙' as u32, Text(ICON);
    ICON_TOOL = "icon.tool", '⚙' as u32, Text(ICON);
    ICON_THINK = "icon.think", '✳' as u32, Text(ICON);
    ICON_WAKEUP = "icon.wakeup", '◷' as u32, Text(ICON);
    ICON_JOB = "icon.background", '●' as u32, Text(ICON);
    ICON_ERROR = "icon.error", '✗' as u32, Text(ICON);
    ICON_SPINNER = "icon.spinner", 0, Text(EACH);
    ICON_QUEUED = "icon.queued", '·' as u32, Text(ICON);
    ICON_STEP_LINE = "icon.step_line", '│' as u32, Text(ICON);
    ICON_OMITTED = "icon.omitted", '⋮' as u32, Text(ICON);
    ICON_PROMPT = "icon.prompt", '❯' as u32, Text(ICON);
    ICON_STASH = "icon.stash", '▤' as u32, Text(ICON);
    ICON_USER_BAR = "icon.user_bar", '┃' as u32, Text(ICON);
    ICON_WAITING = "icon.waiting", '↳' as u32, Text(ICON);
    ICON_DONE = "icon.done", '▣' as u32, Text(ICON);
    ICON_BAR_FULL = "icon.bar_full", '▰' as u32, Text(ICON); // 上下文的那一根条里占了的、没占的一格
    ICON_BAR_EMPTY = "icon.bar_empty", '▱' as u32, Text(ICON);
    ICON_SEPARATOR = "icon.separator", 0, Text(LINE);
    ICON_SUM = "icon.sum", 'Σ' as u32, Text(ICON);
    ICON_BULLETS = "icon.bullets", 0, Text(THREE);
    ICON_FORK = "icon.fork", '⑂' as u32, Text(ICON);
    ICON_CURRENT = "icon.current", '●' as u32, Text(ICON);
    ICON_HERE = "icon.current_session", '❱' as u32, Text(ICON);
    ICON_UNSEEN = "icon.unseen_session", '●' as u32, Text(ICON);
    ICON_CHECKED = "icon.checked", '☑' as u32, Text(ICON);
    ICON_UNCHECKED = "icon.unchecked", '☐' as u32, Text(ICON);
    ICON_TICKED = "icon.ticked", '✓' as u32, Text(ICON);
    ICON_CARET = "icon.caret", '▏' as u32, Text(ICON);
    PULSE_WORDS = "pulse.words", 0, Text(WORDS);
    PULSE_LATER = "pulse.words_later", 0, Text(WORDS);
    PULSE_LATEST = "pulse.words_latest", 0, Text(WORDS);
    TIPS = "tui.tips", 0, Text(words::TIPS);
    HOME_TIP = "tui.home_tip", 0, Text(TIP);
}

const fn on(mods: u8, key: K) -> u32 {
    one(mods, key.code())
}

/// 没有单独写的颜色跟着另一项：值里有这一位，低 8 位是第几项。
const LIKE: u32 = 1 << 30;

const fn like(o: Opt) -> u32 {
    LIKE | o as u32
}

impl Opt {
    /// 这一项是什么颜色（[`NO_COLOR`] 是用终端自己的）；没有单独写的取它跟着的那一项。每换一种样式取一次。
    pub fn color(self) -> u32 {
        let c = self.get();
        if c & LIKE == 0 { c } else { opt::load(&NOW[c as u8 as usize]) }
    }
}

#[cfg(test)]
pub fn item(key: &str, val: &str) -> Result<(), opt::Why> {
    opt::set(&TABLE, key, val).map(drop)
}

/// 从默认值起，照真的读法读几行（行号从 1 数）；交回没有收下的几处。
#[cfg(test)]
pub fn config(lines: &[(&str, &str)]) -> Vec<opt::Bad> {
    let (mut at, mut bad) = (super::keys::Lines::default(), Vec::new());
    opt::reset(&TABLE);
    // 测试认的是普通字符的图标：没有写用哪一套的，替它写明。
    ICONS.set(0);
    for (line, &(key, val)) in (1..).zip(lines) {
        if let Err(why) = at.item(line, key, val) {
            bad.push(opt::Bad { line, key: key.into(), why });
        }
    }
    at.settle(&mut bad);
    bad
}

/// 测预览的：思考十五行、命令十行（默认是十行、不预览）。拿着它，同 [`Back`]。
#[cfg(test)]
pub fn previews() -> Back {
    THOUGHT_ROWS.set(15);
    PREVIEW_ROWS.set(10);
    Back
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::opt::Kind;

    /// `docs/配置.md` 里界面的每一项都和表里一样，没有多的。会话的标题归核心管。
    #[test]
    fn every_item_is_in_the_docs_with_its_range_and_default() {
        let mine = |key: &str| ["ui.", "tui.", "pulse.", "color.", "keys.", "icon.", "features."].iter().any(|p| key.starts_with(p)) && key != "tui.session_title_chars";
        let say = |i: usize| match TABLE.spec[i] {
            (Kind::Text(_), _) => super::super::words::written(Opt::nth(i).unwrap()),
            (_, c) if c & LIKE == 0 => color_text(c),
            (_, c) => format!("和 {} 相同", TABLE.names.lines().nth((c ^ LIKE) as usize).unwrap()),
        };
        assert_eq!(opt::against_docs(&TABLE, mine, say), [""; 0]);
    }

    fn color_text(c: u32) -> String {
        if c == NO_COLOR { "none".into() } else { format!("#{c:06x}") }
    }

    /// 默认值都在自己的上下限里，写成配置收得下，收下以后还是那个值。
    #[test]
    fn every_default_can_be_written() {
        let _back = Back;
        for (name, &(kind, def)) in TABLE.names.lines().zip(TABLE.spec) {
            let val = match kind {
                Kind::Num(..) | Kind::Time(_) => def.to_string(),
                Kind::Flag => (def != 0).to_string(),
                Kind::Color if def & LIKE != 0 => continue,
                Kind::Color => color_text(def),
                // 见 keys_tests.rs、words_tests.rs。
                Kind::Key(_) | Kind::Text(_) => continue,
            };
            assert_eq!(item(name, &val), Ok(()), "{name}");
        }
        assert!(TABLE.now.iter().zip(TABLE.spec).all(|(now, spec)| opt::load(now) == spec.1));
        assert_eq!(item("tui.max_rowz", "1"), Err(opt::Why::Unknown));
    }
}
