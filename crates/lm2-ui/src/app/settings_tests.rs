//! 清单丁 4（2026-11-28 帮手八十三）：关了配置界面、上一次还没写完（盘卡着），马上又开、又改一项、又关。原来新开的那一份自己起
//! 一条写线程，关掉时把上一条盖掉：两条线程同时改同一份 `config.toml`，第二件先写完就叫引擎换上新配置，第一件写完以后没人再叫，
//! 当前会话用不上第一件。现在新开的接着用上一条写线程，两件照先后写，都写完才叫一次。
//!
//! 卡盘的办法同 `ui/settings/tests/slow_disk.rs`：写线程每写一件以前等测试放行；不靠睡。

use lm2_core::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lm2_core::setup::Paths;

use super::App;
use crate::compat::config::Value;
use crate::compat::settings::Edit;
use crate::config::Config;
use crate::core::{Command, Core};
use crate::settings::writer::After;
use crate::settings::{Outcome, Settings};

/// 临时的数据目录：放下就删。
struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.0).is_err() {}
    }
}

fn reconfigured(sent: &mpsc::Receiver<Command>) -> usize {
    sent.try_iter()
        .filter(|c| matches!(c, Command::Reconfigure))
        .count()
}

#[test]
fn reopening_settings_while_the_last_write_is_stuck_queues_behind_it_写完才换() {
    let scratch = Scratch(crate::settings::test_root().join(format!(
        "litemiyu-ui-app-settings-{}-两次写😀",
        std::process::id()
    )));
    let paths = Paths::under(&scratch.0);
    std::fs::create_dir_all(&paths.config).unwrap();
    let config = paths.config_file();
    let (core, sent) = Core::recording();
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), core);
    // 第一次：改「预压缩」，写线程卡在盘上。
    let (open_gate, gate) = mpsc::channel::<()>();
    let gate = Arc::new(Mutex::new(gate));
    let mut first = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    first.writer.hold = Some(Arc::new(move || match gate.lock().unwrap().recv() {
        Ok(()) | Err(_) => {}
    }));
    let prepare = Edit::Set("compaction.prepare".into(), Value::Bool(false));
    first.save_edits(vec![prepare], None, After::Quiet).unwrap();
    app.settings = Some(Box::new(first));
    app.close_settings();
    assert!(app.writes.is_some(), "还没写完：留着接着写");
    // 马上又开、改另一项、关掉。
    app.settings_opened(Settings::at(paths.clone(), "zh", Outcome::Back));
    let thought = Edit::Set("tui.timeline_expand_thought".into(), Value::Bool(true));
    let second = app.settings.as_mut().expect("开着");
    second
        .save_edits(vec![thought], None, After::Quiet)
        .unwrap();
    app.close_settings();
    // 第一件还卡着：第二件排在它后面，也还没写；不叫引擎（叫了的话引擎读到的没有第一件）。
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        app.poll_closed_writes();
        std::thread::yield_now();
    }
    assert_eq!(
        reconfigured(&sent),
        0,
        "第一件还没写完就叫了引擎换配置：{:?}",
        std::fs::read_to_string(&config).ok()
    );
    // 放行两件，等写完。
    open_gate.send(()).unwrap();
    open_gate.send(()).unwrap();
    assert!(
        !app.finish_writes(Instant::now() + Duration::from_secs(20)),
        "二十秒写完"
    );
    app.poll_closed_writes();
    assert!(app.writes.is_none(), "都收完了");
    assert_eq!(reconfigured(&sent), 1, "两件都写完了才叫一次");
    let written = std::fs::read_to_string(&config).unwrap();
    assert!(
        written.contains("prepare = false") && written.contains("timeline_expand_thought = true"),
        "两件都落了盘：{written}"
    );
}

/// 画一帧，交回整屏的字。
fn screen(app: &mut App, width: u16, height: u16) -> String {
    let mut buffer =
        ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, width, height));
    crate::ui::draw(&mut crate::ui::Frame::new(&mut buffer), app);
    (0..height)
        .map(|y| {
            // 宽字占两格，后一格是空的：跳过它（同 `app/window/tests` 的 `draw`）。
            let mut row = String::new();
            let mut x = 0;
            while x < width {
                let symbol = buffer[(x, y)].symbol();
                row.push_str(symbol);
                let wide = unicode_width::UnicodeWidthStr::width(symbol);
                x += u16::try_from(wide.max(1)).unwrap_or(1);
            }
            row
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn press(
    app: &mut App,
    code: crate::term::event::KeyCode,
    modifiers: crate::term::event::KeyModifiers,
) {
    use crate::term::event::{Event, KeyEvent};
    app.handle(Event::Key(KeyEvent::new(code, modifiers)));
}

/// 清单己 3：开头的窗口太小时正中写「窗口太小」，按回车不往下走（原来一片空白、回车照样选了一项走到下一步）；窗口放大了照常；
/// 太小时 `Ctrl+D` 照样退出。
#[test]
fn a_window_too_small_says_so_and_ignores_keys_窗口太小() {
    use crate::term::event::{KeyCode, KeyModifiers};
    let scratch = Scratch(crate::settings::test_root().join(format!(
        "litemiyu-ui-app-settings-{}-太小",
        std::process::id()
    )));
    let paths = Paths::under(&scratch.0);
    std::fs::create_dir_all(&paths.config).unwrap();
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.opening_opened(Settings::at(paths, "zh", Outcome::Back));
    let step = |app: &App| {
        app.settings
            .as_ref()
            .and_then(|s| s.opening.as_ref())
            .map(|o| o.step)
    };
    let first = step(&app);
    assert!(first.is_some(), "在开头");
    let small = screen(&mut app, 30, 6);
    assert!(small.contains("窗口太小"), "写一句窗口太小：\n{small}");
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert!(step(&app) == first, "太小时按键不改状态");
    let big = screen(&mut app, 100, 30);
    assert!(!big.contains("窗口太小"), "放大了照常画");
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(step(&app) != first, "放大以后回车照常往下走");
    screen(&mut app, 12, 3);
    press(&mut app, KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert!(app.quit, "太小时 Ctrl+D 照样退出");
}

/// 清单己 3：开头碰上读不懂的 `config.toml` 时说清第几行、不进全屏（程序以非零退出）；只为配置来的打不开时说为什么。
#[test]
fn a_broken_config_or_unopenable_settings_stop_before_the_screen_读不懂就说清() {
    let scratch = Scratch(crate::settings::test_root().join(format!(
        "litemiyu-ui-app-settings-{}-写坏😀",
        std::process::id()
    )));
    let paths = Paths::under(&scratch.0);
    std::fs::create_dir_all(&paths.config).unwrap();
    std::fs::write(paths.config_file(), "[tui]\nkeys = \"vim\n").unwrap();
    let opened = Settings::at(paths, "zh", Outcome::Back);
    let said = super::settings_blocked(&opened, "zh", (false, true)).expect("开头不走了");
    assert!(
        said.contains("第 2 行") && said.contains("手动修正"),
        "{said}"
    );
    assert!(
        super::settings_blocked(&opened, "zh", (true, false)).is_none(),
        "`litemiyu config` 照旧进配置界面（只读地看，状态行说哪一行）"
    );
    let failed: Result<Settings, String> = Err("no such session".to_owned());
    assert_eq!(
        super::settings_blocked(&failed, "zh", (true, true)).as_deref(),
        Some("会话不存在"),
        "原话换成句子"
    );
    assert!(
        super::settings_blocked(&failed, "zh", (false, true)).is_none(),
        "第一次运行的照旧进对话、提示一句"
    );
}
