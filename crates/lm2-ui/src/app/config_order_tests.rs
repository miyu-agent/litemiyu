//! 关了配置界面、配置还没写完盘的时候发出去的话（帮手一百二十，2026-12-01）：原来当场交给引擎，排在「换配置」（`Reconfigure`）
//! 前面，改了地址以后紧接着的一句发到了旧地址（端到端测试 `reconfigure::a_new_address_saved_in_the_settings_is_used_by_the_next_sentence`
//! 偶尔红就是它）。现在先排着，写完、叫引擎换上以后照先后发；写不进的照样发（用盘上那一份），说一句没存上。
//!
//! 卡盘的办法同 `settings_tests.rs`：写线程每写一件以前等测试放行；不靠睡。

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
use crate::term::event::{Event, KeyCode, KeyEvent, KeyModifiers};

/// 临时的数据目录：放下就删。
struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.0).is_err() {}
    }
}

/// 一个卡着写线程的场面：配置界面改了一项（写线程停在口子上），交回界面、引擎收到的、放行的口子。`opening` 的是第一次运行的
/// 开头。
struct Stuck {
    app: App,
    sent: mpsc::Receiver<Command>,
    gate: mpsc::Sender<()>,
    paths: Paths,
    _scratch: Scratch,
}

fn stuck(name: &str, opening: bool) -> Stuck {
    let scratch = Scratch(crate::settings::test_root().join(format!(
        "litemiyu-ui-app-order-{}-{name}-先后😀",
        std::process::id()
    )));
    let paths = Paths::under(&scratch.0);
    std::fs::create_dir_all(&paths.config).unwrap();
    let (core, sent) = Core::recording();
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), core);
    let (open_gate, gate) = mpsc::channel::<()>();
    let gate = Arc::new(Mutex::new(gate));
    let opened = Settings::at(paths.clone(), "zh", Outcome::Back);
    if opening {
        app.opening_opened(opened);
    } else {
        app.settings_opened(opened);
    }
    let settings = app.settings.as_mut().expect("开着");
    settings.writer.hold = Some(Arc::new(move || match gate.lock().unwrap().recv() {
        Ok(()) | Err(_) => {}
    }));
    let prepare = Edit::Set("compaction.prepare".into(), Value::Bool(false));
    settings
        .save_edits(vec![prepare], None, After::Quiet)
        .unwrap();
    Stuck {
        app,
        sent,
        gate: open_gate,
        paths,
        _scratch: scratch,
    }
}

impl Stuck {
    /// 关配置界面（开头走完也是这一下），还在写。
    fn close(&mut self) {
        self.app.close_settings();
        assert!(self.app.writes.is_some(), "还没写完");
    }

    /// 在输入框里打一句、回车。
    fn say(&mut self, text: &str) {
        self.app.typing.input.paste(text);
        self.app.handle(Event::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        )));
        assert!(self.app.typing.input.editor.is_empty(), "发出去了，不等盘");
    }

    /// 引擎到现在收到的，照先后，每样取个名字。
    fn heard(&self) -> Vec<String> {
        self.sent
            .try_iter()
            .map(|c| {
                format!("{c:?}")
                    .split([' ', '(', '{'])
                    .next()
                    .unwrap_or_default()
                    .to_string()
            })
            .collect()
    }

    /// 放行，照主循环的样子一拍拍收（`finish_writes` 会把写完的结果扔掉，收不到「没存上」），收完为止，最多二十秒。
    fn finish(&mut self) {
        self.gate.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while self.app.writes.is_some() {
            assert!(Instant::now() < until, "二十秒没写完");
            self.app.poll_closed_writes();
            std::thread::yield_now();
        }
    }
}

/// `heard` 里 `first` 在 `then` 前面，两样都有。
fn before(heard: &[String], first: &str, then: &str) -> bool {
    let at = |name: &str| heard.iter().position(|h| h == name);
    matches!((at(first), at(then)), (Some(a), Some(b)) if a < b)
}

#[test]
fn a_sentence_said_while_the_closed_settings_still_write_goes_after_the_reconfigure() {
    let mut s = stuck("say", false);
    s.close();
    s.say("again再说😀");
    let early = s.heard();
    assert!(
        !early.iter().any(|h| h == "Send"),
        "还没写完：先排着 {early:?}"
    );
    s.finish();
    let late = s.heard();
    assert!(
        before(&late, "Reconfigure", "Send"),
        "换上新配置以后才发：{late:?}"
    );
}

#[test]
fn a_write_that_fails_still_sends_the_sentence_and_says_the_settings_were_not_saved() {
    let mut s = stuck("fails", false);
    // 配置的地方被一个目录占着：写不进。
    std::fs::create_dir_all(s.paths.config_file()).unwrap();
    s.close();
    s.say("写不进也要发出去🙂");
    s.finish();
    let heard = s.heard();
    assert!(heard.iter().any(|h| h == "Send"), "照样发出去了：{heard:?}");
    assert!(
        !heard.iter().any(|h| h == "Reconfigure") || before(&heard, "Reconfigure", "Send"),
        "叫了换配置的，排在这句前面：{heard:?}"
    );
    let notice = s.app.typing.notice.as_ref().map(|n| n.text.clone());
    let head = s
        .app
        .config
        .text()
        .settings_not_saved
        .split("{why}")
        .next()
        .unwrap_or_default()
        .to_string();
    assert!(
        notice.as_deref().is_some_and(|n| n.starts_with(&head)),
        "说了没存上：{notice:?}"
    );
}

#[test]
fn the_preset_list_asked_right_after_closing_comes_after_the_reconfigure_without_waiting() {
    let mut s = stuck("preset", false);
    s.close();
    let start = Instant::now();
    s.app.open_presets();
    // 界面不等盘：原来在这里等它写完（最多两秒）。
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
    s.finish();
    let heard = s.heard();
    assert!(
        before(&heard, "Reconfigure", "Presets"),
        "写完、换上以后才要列表：{heard:?}"
    );
}

#[test]
fn a_sentence_said_right_after_the_opening_finishes_goes_after_the_reconfigure() {
    let mut s = stuck("opening", true);
    s.close();
    s.say("开头走完了，说第一句🎉");
    s.finish();
    let heard = s.heard();
    assert!(
        before(&heard, "Reconfigure", "Send"),
        "开头存的配置换上以后才发：{heard:?}"
    );
}

/// `/new`（帮手一百二十，2026-12-01 第二批）：引擎那一头开新会话本身不读配置（第一句话时才开，那时照盘上的配置定模型、默认
/// 预设），可它跳到排着的那句话前面，那句就落进了新会话。照按下的先后：话、换配置以后的新会话。
#[test]
fn new_after_a_waiting_sentence_keeps_its_place_behind_the_reconfigure() {
    let mut s = stuck("new", false);
    s.close();
    s.say("旧会话里的话📝");
    s.app.new_session(None);
    let early = s.heard();
    assert!(
        !early.iter().any(|h| h == "Send" || h == "New"),
        "还没写完：都排着 {early:?}"
    );
    s.finish();
    let heard = s.heard();
    assert!(
        before(&heard, "Reconfigure", "Send") && before(&heard, "Send", "New"),
        "照先后：换配置、话、开新会话：{heard:?}"
    );
}

/// 切会话：开旧会话时照那一刻盘上的配置认它记着的模型（`core/engine/live.rs` 的 `resume` → `live/gone.rs`），认不出的退回默认、
/// 记进那个会话的日志。配置还没写完时切过去，刚加的供应商还认不出，就退回去了。
#[test]
fn switching_sessions_waits_for_the_new_settings() {
    let mut s = stuck("open", false);
    s.close();
    s.app.open_session("另一个会话🗂".to_owned());
    let early = s.heard();
    assert!(
        !early.iter().any(|h| h == "Open"),
        "还没写完：排着 {early:?}"
    );
    s.finish();
    let heard = s.heard();
    assert!(
        before(&heard, "Reconfigure", "Open"),
        "换上新配置以后才开：{heard:?}"
    );
}

/// `/preset` 里换预设：引擎照那一刻的配置文件找那一张（`core/engine/presets.rs` 的 `preset_switch`）。配置界面里刚改的预设还没
/// 写完时换过去，换上的是旧的那一张。
#[test]
fn switching_presets_waits_for_the_new_settings() {
    let mut s = stuck("preset-switch", false);
    s.close();
    s.app.switch_now("改过的预设✨".to_owned(), false);
    let early = s.heard();
    assert!(
        !early.iter().any(|h| h == "PresetSwitch"),
        "还没写完：排着 {early:?}"
    );
    s.finish();
    let heard = s.heard();
    assert!(
        before(&heard, "Reconfigure", "PresetSwitch"),
        "换上新配置以后才换预设：{heard:?}"
    );
}

/// 排着的时候打断、停下照旧当场交（盘卡着时也要停得下来）；排着的照先后、换配置在它们前面。（排着的那一条原来用的是只打
/// `/rename` 的 `Retitle`，MV-3 拿掉以后换成同样不带参数的 `Clear`。）
#[test]
fn interrupts_are_not_held_and_the_rest_keep_their_order() {
    let (core, sent) = Core::recording();
    core.hold();
    core.send(Command::Clear);
    core.send(Command::Interrupt {
        send: false,
        carried: false,
    });
    core.send(Command::Configure("fake/m1".to_owned()));
    let early: Vec<String> = sent.try_iter().map(|c| format!("{c:?}")).collect();
    assert_eq!(early.len(), 1, "只有打断当场交了：{early:?}");
    assert!(early[0].starts_with("Interrupt"), "{early:?}");
    core.send(Command::Reconfigure);
    core.release();
    let late: Vec<String> = sent
        .try_iter()
        .map(|c| {
            format!("{c:?}")
                .split([' ', '(', '{'])
                .next()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert_eq!(late, ["Reconfigure", "Clear", "Configure"], "照先后");
    core.send(Command::Clear);
    assert_eq!(sent.try_iter().count(), 1, "放了以后当场交");
}
