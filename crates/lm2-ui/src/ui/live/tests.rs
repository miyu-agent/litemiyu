//! 快路径画出来的和同一刻整帧画出来的逐格一样（帮手一百一十五）：在快路径的每一帧上另画一份整帧逐格比，写给终端的字节
//! 也比；拿不准的那几种走整帧。

use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::{Clock, MARK};
use crate::app::App;
use crate::config::Config;
use crate::core::{Block, Core, EndReason, Push, Update};
use crate::screen::Screen;

/// 一扇窗：界面、两块写进内存的屏幕（一块走快路径，一块每帧整帧画）、快路径这一边屏幕上现在的样子、这一帧的时刻。
struct Rig {
    app: App,
    area: Rect,
    shown: Buffer,
    fast: Screen<Vec<u8>>,
    full: Screen<Vec<u8>>,
    at: Instant,
    /// 快路径走成了几帧、没走成（照旧整帧画）几帧。
    took: (usize, usize),
}

impl Rig {
    /// `width`×`height` 的窗；`sidebar` 关的照窄屏不分侧边栏。
    fn new((width, height): (u16, u16), sidebar: bool) -> Self {
        let mut config = Config::builtin().expect("出厂的配置读得懂");
        if !sidebar {
            config.layout.sidebar_from = u16::MAX;
        }
        let area = Rect::new(0, 0, width, height);
        Self {
            app: App::new(config, Core::idle()),
            area,
            shown: Buffer::empty(area),
            fast: Screen::new(Vec::new(), width, height),
            full: Screen::new(Vec::new(), width, height),
            at: Instant::now(),
            took: (0, 0),
        }
    }

    fn push(&mut self, push: Push) {
        self.app.core(Update::Push(push));
    }

    /// 你说一句、她回一段（一轮做完）。
    fn talk(&mut self, said: &str, answer: &str) {
        self.app.talk.transcript.user(said.to_owned(), Vec::new());
        self.push(Push::TurnStarted(1, None));
        self.push(Push::BlockStart {
            index: 0,
            block: Block::Text,
        });
        self.push(Push::Delta {
            index: 0,
            text: answer.to_owned(),
        });
        self.push(Push::BlockEnd(0));
        self.push(Push::TurnEnded(EndReason::Completed));
    }

    /// 你说一句，她还一个字都没回（正文末尾转着、运行状态行在走）。
    fn ask(&mut self, said: &str) {
        self.app.talk.transcript.user(said.to_owned(), Vec::new());
        self.push(Push::TurnStarted(2, None));
    }

    /// 整帧画一帧（主循环的样子），两块屏幕都写。
    fn draw(&mut self) {
        let mut buffer = Buffer::empty(self.area);
        let caret = super::frame(&mut buffer, &mut self.app, self.at);
        for screen in [&mut self.fast, &mut self.full] {
            screen
                .draw(|b| {
                    b.content.clone_from(&buffer.content);
                    caret
                })
                .expect("写进内存");
        }
        self.shown = buffer;
    }

    /// 过 `step` 以后到点的一帧：先试快路径（走不成的照主循环整帧画）；走成的，同一刻另画一份整帧逐格比、写给终端的字节比。
    fn tick(&mut self, step: Duration) {
        self.at += step;
        let Some(rows) = super::quick(&mut self.app, self.at) else {
            self.took.1 += 1;
            return self.draw();
        };
        self.took.0 += 1;
        let caret = self.app.screen.caret;
        let (fast_from, full_from) = (self.fast.out().len(), self.full.out().len());
        assert!(
            self.fast.rows(&rows, caret).expect("写进内存"),
            "屏幕画过、大小没变"
        );
        let width = usize::from(self.area.width);
        for (y, cells) in &rows {
            let at = usize::from(*y) * width;
            self.shown.content[at..at + width].clone_from_slice(cells);
        }
        // 同一刻整帧画一份：快路径留着的那一份放回去，接着走快路径的一串。
        let kept = std::mem::take(&mut self.app.screen.live);
        let mut whole = Buffer::empty(self.area);
        let whole_caret = super::frame(&mut whole, &mut self.app, self.at);
        self.app.screen.live = kept;
        assert_eq!(caret, whole_caret, "光标");
        same(&self.shown, &whole);
        self.full
            .draw(|b| {
                b.content.clone_from(&whole.content);
                whole_caret
            })
            .expect("写进内存");
        assert_eq!(
            String::from_utf8_lossy(&self.fast.out()[fast_from..]),
            String::from_utf8_lossy(&self.full.out()[full_from..]),
            "写给终端的字节"
        );
    }

    /// 照几种间隔走 `secs` 秒左右（跨过转圈的每一格、用时的整秒）。
    fn run(&mut self, secs: u64) {
        let steps = [70, 130, 200, 200, 1000, 400, 199, 1, 800];
        let mut spent = 0;
        while spent < secs * 1000 {
            for ms in steps {
                self.tick(Duration::from_millis(ms));
                spent += ms;
            }
        }
    }
}

/// 两块缓冲逐格一样：字、前景、背景、修饰；不一样的说出第一格和那两行。
fn same(fast: &Buffer, whole: &Buffer) {
    let width = usize::from(whole.area.width);
    for (i, (a, b)) in fast.content.iter().zip(&whole.content).enumerate() {
        let looks = |c: &ratatui::buffer::Cell| (c.symbol().to_owned(), c.fg, c.bg, c.modifier);
        if looks(a) != looks(b) {
            let line = |buf: &Buffer| {
                let y = i / width;
                buf.content[y * width..(y + 1) * width]
                    .iter()
                    .map(ratatui::buffer::Cell::symbol)
                    .collect::<String>()
            };
            panic!(
                "第 {} 行第 {} 列：快路径 {:?}，整帧 {:?}\n快路径：{}\n整帧：  {}",
                i / width,
                i % width,
                looks(a),
                looks(b),
                line(fast),
                line(whole)
            );
        }
    }
}

/// 正文里的字：中文、表情结尾。
const SAID: &str = "看看这个目录里都有什么文件，顺便数一数有几行 😀";
const ANSWER: &str = "好的。目录里有 `src/main.rs` 和 `README.md` 两个文件，一共 120 行。\n\n- 第一条：中文和表情 🙂\n- 第二条：宽字 中文中文中文 🎉";

/// 等她的第一个字：每一种窗口、侧边栏开关，快路径都走得成，每一帧都和整帧一样。
#[test]
fn waiting_for_the_first_word_draws_the_same_as_whole_frames_等第一个字逐格一样() {
    for (size, sidebar) in [((80, 24), false), ((160, 45), true), ((160, 45), false)] {
        let mut rig = Rig::new(size, sidebar);
        rig.talk("先说一句 🙂", ANSWER);
        rig.ask(SAID);
        rig.at = Instant::now();
        rig.draw();
        rig.run(4);
        let (fast, whole) = rig.took;
        assert!(
            fast >= 4 * whole.max(1),
            "{size:?} 侧边栏 {sidebar}：快路径 {fast} 帧、整帧 {whole} 帧"
        );
    }
}

/// 运行状态行换了长短不一的词（帮手一百二十一）：用时跟着词走，那一帧画出来的没有旧位置留下的字；词不换的帧照旧走快路径。
#[test]
fn the_clock_follows_a_longer_or_shorter_word_without_leftovers_换词时用时跟着走() {
    use crate::ui::status::tests_pulse::{ZH, zh_config};
    for size in [(80, 24), (160, 45)] {
        let mut rig = Rig::new(size, true);
        rig.app.config = zh_config();
        rig.ask(SAID);
        rig.at = Instant::now();
        rig.draw();
        let (short, long, again) = ZH;
        let mut seen = Vec::new();
        for _ in 0..60 {
            rig.tick(Duration::from_millis(100));
            let area = rig.app.screen.areas.pulse;
            // 照格子读这一行：宽字后面那一格跳过。
            let mut row = String::new();
            let mut x = area.left();
            while x < area.right() {
                let symbol = rig.shown[(x, area.y)].symbol();
                row.push_str(symbol);
                x += u16::try_from(unicode_width::UnicodeWidthStr::width(symbol).max(1))
                    .unwrap_or(1);
            }
            let row = row.trim_end();
            let word = [long, short, again]
                .into_iter()
                .find(|w| row.starts_with(w))
                .unwrap_or_else(|| panic!("{size:?}：{row:?}"));
            // 点那一段三格（点在前、空格在后），空一格，再是用时，后面什么都没有。
            let rest: Vec<char> = row[word.len()..].chars().collect();
            let dots: String = rest.iter().take(3).collect();
            let clock: String = rest.iter().skip(4).collect();
            assert!([".  ", ".. ", "..."].contains(&dots.as_str()), "{row:?}");
            assert_eq!(rest.get(3), Some(&' '), "{row:?}");
            let digits = clock.strip_suffix('s').unwrap_or_default();
            assert!(
                !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()),
                "{size:?}：用时后面不留旧的字：{row:?}"
            );
            if seen.last() != Some(&word) {
                seen.push(word);
            }
        }
        assert_eq!(seen, [short, long, again], "{size:?}：短、长、短各换过");
        assert!(rig.took.0 > rig.took.1, "{size:?}：快路径 {:?}", rig.took);
    }
}

/// 侧边栏里「最近会话」：当前这个在跑、另一个窗口里的也在跑，两处都转圈。
#[test]
fn spinners_in_the_sidebar_follow_the_same_clock_侧边栏的转圈() {
    let mut rig = Rig::new((160, 45), true);
    rig.app.talk.transcript.session = Some("s-当前".to_owned());
    let other = crate::compat::session::Listed {
        id: "s-别的".to_owned(),
        title: "另一个窗口 🐍".to_owned(),
        cwd: "/项目".to_owned(),
        last_active: crate::time::Timestamp::from_unix_millis(0).expect("零点"),
        turns: 3,
        preview: String::new(),
        open: true,
        busy: true,
    };
    rig.app.talk.recent.listed = Some(vec![other]);
    rig.talk("头一句 😀", ANSWER);
    rig.ask(SAID);
    rig.at = Instant::now();
    rig.draw();
    let spinner = &rig.app.config.timeline.spinner;
    let side = rig.app.screen.areas.sidebar;
    let marks = (side.top()..side.bottom())
        .filter(|&y| {
            (side.left()..side.right())
                .any(|x| spinner.iter().any(|g| rig.shown[(x, y)].symbol() == g))
        })
        .count();
    assert_eq!(marks, 2, "侧边栏两处在转");
    rig.run(3);
    assert!(rig.took.0 > rig.took.1, "快路径 {:?}", rig.took);
}

/// 时间线里有一步在跑（槽里转圈）、正文长过视口（往下跟着最新的）。
#[test]
fn a_running_step_in_a_long_transcript_时间线里在跑的一步() {
    for size in [(80, 24), (160, 45)] {
        let mut rig = Rig::new(size, true);
        for n in 0..6 {
            rig.talk(&format!("第 {n} 句：{SAID}"), ANSWER);
        }
        rig.ask("跑一下命令 🚀");
        rig.push(Push::BlockStart {
            index: 0,
            block: Block::ToolCall("shell".to_owned()),
        });
        rig.push(Push::Delta {
            index: 0,
            text: "{\"command\":\"ls -la 目录\"}".to_owned(),
        });
        rig.push(Push::BlockEnd(0));
        rig.push(Push::Calls(vec!["c1".to_owned()]));
        rig.at = Instant::now();
        rig.draw();
        rig.run(3);
        assert!(rig.took.0 > rig.took.1, "{size:?}：快路径 {:?}", rig.took);
    }
}

/// 拿不准的走整帧：在想（标题里「思考中 · 3s」的用时照 `live::now` 取），快路径一帧都不走。
#[test]
fn other_moving_things_fall_back_to_whole_frames_别的随时间变的走整帧() {
    let mut rig = Rig::new((160, 45), true);
    rig.ask(SAID);
    rig.push(Push::BlockStart {
        index: 0,
        block: Block::Reasoning,
    });
    rig.push(Push::Delta {
        index: 0,
        text: "想一想 🤔".to_owned(),
    });
    rig.at = Instant::now();
    rig.draw();
    rig.run(2);
    assert_eq!(rig.took.0, 0, "在想：{:?}", rig.took);
}

/// 写给终端的字节里没有转圈的记号：整帧画完记号都收掉了（`wide.rs`）。
#[test]
fn the_mark_never_reaches_the_cells_written_out_记号不出缓冲() {
    let mut rig = Rig::new((160, 45), true);
    rig.ask(SAID);
    rig.at = Instant::now();
    rig.draw();
    assert!(
        rig.shown
            .content
            .iter()
            .all(|c| !c.modifier.intersects(MARK)),
        "整帧"
    );
    rig.run(1);
    assert!(
        rig.shown
            .content
            .iter()
            .all(|c| !c.modifier.intersects(MARK)),
        "快路径"
    );
}

/// 转圈出厂走一格 120 毫秒（`timeline.spinner_ms`；2026-12-01 上午先从 80 降到 200，项目主人看过以后定通用页加「动画刷新间隔」、
/// 出厂 120），等模型时主循环照它醒。
#[test]
fn the_spinner_steps_every_120_ms_转圈一百二十毫秒一格() {
    let mut rig = Rig::new((80, 24), false);
    assert_eq!(rig.app.config.timeline.spinner_ms, 120);
    rig.ask(SAID);
    let (ticks, others) = rig.app.deadlines();
    let due = ticks.expect("在跑：照节拍醒");
    let left = due.saturating_duration_since(Instant::now());
    assert!(left <= Duration::from_millis(120), "{left:?}");
    let since = due
        .saturating_duration_since(rig.app.screen.started)
        .as_millis();
    assert_eq!(since % 120, 0, "醒在转圈的下一格：{since} 毫秒");
    assert_eq!(others, None, "别的不用醒");
    let at = |ms: u64| Clock {
        now: rig.at + Duration::from_millis(ms),
        started: rig.at,
        spin_ms: 120,
        marks: false,
    };
    assert_eq!(
        (at(119).index(), at(120).index(), at(1000).index()),
        (0, 1, 8)
    );
}

/// shell 集成的行内模式照同一个钟、同一个间隔转圈，不带记号。
#[test]
fn the_inline_mode_spins_on_the_same_clock_行内模式() {
    let mut rig = Rig::new((80, 24), false);
    rig.ask(SAID);
    let started = Instant::now();
    let glyphs = rig.app.config.timeline.spinner.clone();
    let at = |ms: u64| Clock {
        now: started + Duration::from_millis(ms),
        started,
        spin_ms: rig.app.config.timeline.spinner_ms,
        marks: false,
    };
    let laid = |clock: Clock| {
        rig.app
            .lay_inline(&crate::app::inline::Laying::default(), (0, None), 78, clock)
            .lines
    };
    // 照配置里的间隔挑时刻：一格以前、正好一格、两格多一点（原来照出厂 200 毫秒写死 199、200、450）。
    let spin = rig.app.config.timeline.spinner_ms;
    for (ms, want) in [(0, 0), (spin - 1, 0), (spin, 1), (spin * 2 + spin / 4, 2)] {
        let lines = laid(at(ms));
        let spun = lines
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| glyphs.iter().any(|g| s.content.starts_with(g.as_str())))
            .expect("行内也转圈");
        assert!(
            spun.content.starts_with(glyphs[want].as_str()),
            "{ms} 毫秒：{spun:?}"
        );
        assert!(!spun.style.add_modifier.intersects(MARK), "行内不带记号");
    }
}

/// 画的代码里不直接读钟：时间一律从 `live.rs` 取（不然快路径看不见它，会画错）。测试、`live.rs` 自己、排版的预算计时
/// （`row_cache`：量这一帧排了多久，不是画面上的时间）除外。
#[test]
fn drawing_code_reads_time_only_through_live_画的代码不直接读钟() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
    let mut found = Vec::new();
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("读得了目录") {
            let path = entry.expect("目录项").path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if path.is_dir() {
                if name != "tests" {
                    dirs.push(path);
                }
                continue;
            }
            let skip = name.starts_with("test")
                || name == "live.rs"
                || path.ends_with("row_cache/mod.rs")
                || !name.ends_with(".rs");
            if skip {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("读得了源码");
            let code = text
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap_or_default();
            for (n, line) in code.lines().enumerate() {
                let line = line.trim_start();
                let reads = [
                    "Instant::now",
                    "SystemTime::now",
                    "Timestamp::now",
                    ".elapsed()",
                ];
                if !line.starts_with("//") && reads.iter().any(|r| line.contains(r)) {
                    found.push(format!("{}:{}: {line}", path.display(), n + 1));
                }
            }
        }
    }
    assert!(found.is_empty(), "直接读钟的：\n{}", found.join("\n"));
}

/// 记号借的是 ratatui 的修饰里没有定义的一位（`MARK`）：哪天 ratatui 用上了这一位，这一条先红，到时候换一位。
#[test]
fn the_mark_is_not_one_of_the_real_modifiers() {
    assert!(!ratatui::style::Modifier::all().intersects(MARK));
}

/// CI-1（2026-12-10）：晚醒的一帧转圈只走一格，起点跟着往后挪；没晚的照钟算（换了间隔变小的也照钟）。
#[test]
fn a_late_frame_steps_the_spinner_only_once_晚醒的一帧只走一格() {
    let begun = Instant::now();
    let mut started = begun;
    let mut last = None;
    let ms = |n: u64| begun + Duration::from_millis(n);
    super::pace(&mut started, &mut last, ms(130), 120);
    assert_eq!((last, started), (Some(1), begun), "头一帧照钟");
    super::pace(&mut started, &mut last, ms(250), 120);
    assert_eq!((last, started), (Some(2), begun), "下一格照钟");
    // 晚了两格多：只走一格，起点挪后 240 毫秒，之后照挪过的起点对拍子。
    super::pace(&mut started, &mut last, ms(610), 120);
    assert_eq!((last, started), (Some(3), ms(240)));
    super::pace(&mut started, &mut last, ms(720), 120);
    assert_eq!((last, started), (Some(4), ms(240)));
    super::pace(&mut started, &mut last, ms(730), 120);
    assert_eq!((last, started), (Some(4), ms(240)), "同一格里再画一帧不动");
}
