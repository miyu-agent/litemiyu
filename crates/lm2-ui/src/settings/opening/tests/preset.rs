//! 开头的「选择预设」那一步（2026-11-30）：用户身份后面、完成前面；「使用默认预设」是全部功能，本来就是的什么都不写；「新建
//! 自定义预设」开预设页的填名字的窗，取消的什么都不变，建好、它的窗关了以后设成默认预设；重走开头时默认预设不是全部功能的，
//! 第一行「保留现在的默认预设」，光标停在它上面，回车不改；空格看这一行的预设（只看）。

use super::*;
use crate::settings::opening::preset::PresetRow;
use crate::settings::{Popup, Target, Window};

/// 从接模型那一步（已经配好一家）走到选择预设那一步。
fn to_preset(settings: &mut Settings) {
    to_model(settings);
    press(settings, KeyCode::Enter);
    assert_eq!(step(settings), Step::Prompt);
    press(settings, KeyCode::Down);
    press(settings, KeyCode::Enter);
    assert_eq!(step(settings), Step::Profile);
    for _ in 0..3 {
        press(settings, KeyCode::Down);
    }
    press(settings, KeyCode::Enter);
    assert_eq!(step(settings), Step::Preset, "用户身份后面是选择预设");
}

/// 配好了一家，默认预设是自己建的「写代码」。
const CUSTOM_DEFAULT: &str = "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n[models]\nchat = \"fake/m1\"\n\n[sessions]\ndefault = \"写代码\"\n\n[presets.\"写代码\"]\nunlisted = \"off\"\n\n[presets.\"写代码\".features]\nshell = true\n";

#[test]
fn the_default_preset_is_used_without_writing_anything() {
    let scratch = Scratch::new("preset-full");
    let (mut settings, paths) = opened(&scratch, Some(CONFIGURED));
    to_preset(&mut settings);
    assert_eq!(settings.preset_rows(), [PresetRow::Full, PresetRow::New]);
    press(&mut settings, KeyCode::Esc);
    assert_eq!(step(&settings), Step::Profile, "Esc 回用户身份");
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Preset);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Done);
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(!config.contains("[sessions]"), "本来就是全部功能：{config}");
}

#[test]
fn a_second_run_keeps_the_default_preset_unless_told_otherwise() {
    let scratch = Scratch::new("preset-keep");
    let (mut settings, paths) = opened(&scratch, Some(CUSTOM_DEFAULT));
    to_preset(&mut settings);
    assert_eq!(
        settings.preset_rows(),
        [PresetRow::Keep, PresetRow::Full, PresetRow::New]
    );
    assert_eq!(settings.opening.as_ref().unwrap().preset, 0, "停在「保留」");
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Done);
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(config.contains("default = \"写代码\""), "没改：{config}");
    let opening = settings.opening.take().unwrap();
    assert!(
        settings.opening_summary(&opening).ends_with("预设 写代码"),
        "{}",
        settings.opening_summary(&opening)
    );
    settings.opening = Some(opening);
    // 回到这一步选「使用默认预设」：改回全部功能。
    settings.opening.as_mut().unwrap().step = Step::Preset;
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Done);
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(config.contains("default = \"full\""), "{config}");
}

#[test]
fn a_new_preset_is_named_then_becomes_the_default() {
    let scratch = Scratch::new("preset-new");
    let (mut settings, paths) = opened(&scratch, Some(CONFIGURED));
    to_preset(&mut settings);
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    assert!(matches!(
        settings.popup,
        Some(Popup {
            window: Window::Edit(_),
            target: Target::PresetNew(None),
        })
    ));
    // 填名字的窗里取消：回到这一步，什么都不变。
    press(&mut settings, KeyCode::Esc);
    assert!(settings.popup.is_none());
    assert!(settings.presets.is_none());
    assert_eq!(step(&settings), Step::Preset);
    let before = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(!before.contains("[presets"), "{before}");
    // 再来：填名字，开这个预设的窗，挑一项，关窗。
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "写代码😀");
    press(&mut settings, KeyCode::Enter);
    assert!(settings.preset_window_open(), "建好就开它的窗");
    assert_eq!(step(&settings), Step::Preset);
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Char(' '));
    press(&mut settings, KeyCode::Esc);
    assert!(!settings.preset_window_open());
    assert_eq!(step(&settings), Step::Done, "关窗以后进完成那一屏");
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(config.contains("[presets.\"写代码😀\"]"), "{config}");
    assert!(
        config.contains("default = \"写代码😀\""),
        "设成默认预设：{config}"
    );
}

#[test]
fn space_shows_the_preset_and_closes_it_again() {
    let scratch = Scratch::new("preset-view");
    let (mut settings, _paths) = opened(&scratch, Some(CONFIGURED));
    to_preset(&mut settings);
    press(&mut settings, KeyCode::Char(' '));
    let Some((form, _)) = settings.preset_form() else {
        panic!("开了只看的窗")
    };
    assert!(form.view);
    assert_eq!(form.name, "full");
    press(&mut settings, KeyCode::Char(' '));
    assert!(!settings.preset_window_open());
    assert!(settings.presets.is_none());
    assert_eq!(step(&settings), Step::Preset, "只看不改，还在这一步");
}

/// 新建的预设设成默认预设以后，写完才进完成那一屏（同配色那一步、Miyu 等 `config.set` 回来；帮手一百二十，2026-12-01）：原来排给
/// 写线程就进了完成那一屏，盘上还没有那一项（端到端 `opening_preset` 偶尔红就是读到了这时的盘）。卡盘的办法同 `slow_disk.rs`：
/// 写线程每写一件以前问一下口子，卡着的等测试放行；不靠睡。
#[test]
fn the_done_screen_waits_until_the_default_preset_is_written() {
    use lm2_core::mpsc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let scratch = Scratch::new("preset-stuck");
    let (mut settings, paths) = opened(&scratch, Some(CONFIGURED));
    to_preset(&mut settings);
    let stuck = Arc::new(AtomicBool::new(false));
    let (open_gate, gate) = mpsc::channel::<()>();
    let gate = Arc::new(Mutex::new(gate));
    let blocking = Arc::clone(&stuck);
    settings.writer.hold = Some(Arc::new(move || {
        if blocking.load(Ordering::SeqCst) {
            match gate.lock().unwrap().recv() {
                Ok(()) | Err(_) => {}
            }
        }
    }));
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "只读🔒");
    press(&mut settings, KeyCode::Enter);
    assert!(settings.preset_window_open(), "建好就开它的窗");
    // 盘卡住，关窗：设成默认预设那一件排给写线程。
    stuck.store(true, Ordering::SeqCst);
    settings.handle(&Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    assert_eq!(step(&settings), Step::Preset, "还没写完：停在这一步");
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(!config.contains("default = \"只读🔒\""), "{config}");
    // 在写的时候别的键不认。
    settings.handle(&Event::Key(KeyEvent::new(
        KeyCode::Enter,
        KeyModifiers::NONE,
    )));
    assert_eq!(step(&settings), Step::Preset, "在写：回车不认");
    stuck.store(false, Ordering::SeqCst);
    open_gate.send(()).unwrap();
    settings.flush_writes();
    assert_eq!(step(&settings), Step::Done, "写完了进完成那一屏");
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(config.contains("default = \"只读🔒\""), "{config}");
}
