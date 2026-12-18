//! 重问终端颜色的时机（`recolor.rs`）：焦点回来、空闲后的头一次按键、`/color`；上一轮没答完不叠着问；`/color` 那一行。
//! 时刻由测试给（[`Recolor::event`]），不睡。

use std::time::{Duration, Instant};

use super::{ANSWER_WAIT, IDLE, Outcome, Recolor};
use crate::config::Config;
use crate::core::Core;
use crate::incoming::Incoming;
use crate::term::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::theme::Which;

fn key(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

/// 启动那一轮问过、答完了（DA1 到了）的账。
fn started(at: Instant) -> Recolor {
    let mut recolor = Recolor::default();
    recolor.start(at);
    assert_eq!(recolor.heard(Which::Bg, true), None);
    assert_eq!(recolor.heard(Which::End, false), None, "启动那一轮不写行");
    recolor
}

/// 一轮答完：底色（换没换）、DA1。交回 `/color` 的结果。
fn answer(recolor: &mut Recolor, changed: bool) -> Option<Outcome> {
    assert_eq!(recolor.heard(Which::Palette(3), false), None);
    assert_eq!(recolor.heard(Which::Bg, changed), None);
    recolor.heard(Which::End, false)
}

#[test]
fn focus_coming_back_asks_but_not_while_a_round_is_unanswered() {
    let t0 = Instant::now();
    let mut recolor = Recolor::default();
    recolor.start(t0);
    // 启动那一轮还没答完：焦点来回抖不叠着问。
    recolor.event(&Event::FocusGained, t0 + Duration::from_millis(10));
    assert!(!recolor.take_wanted(), "启动那一轮没答完，不再问");
    answer(&mut recolor, false);
    recolor.event(&Event::FocusLost, t0 + Duration::from_millis(20));
    assert!(!recolor.take_wanted(), "失去焦点不问");
    recolor.event(&Event::FocusGained, t0 + Duration::from_millis(30));
    assert!(recolor.take_wanted(), "答完以后焦点回来，问");
    recolor.event(&Event::FocusGained, t0 + Duration::from_millis(40));
    assert!(!recolor.take_wanted(), "这一轮没答完，不叠着问");
    // 终端一直不答：过了等答话的时限，可以再问。
    recolor.event(
        &Event::FocusGained,
        t0 + Duration::from_millis(30) + ANSWER_WAIT,
    );
    assert!(recolor.take_wanted(), "等不到答话的那一轮不挡下一次");
}

#[test]
fn the_first_key_after_an_idle_spell_asks_and_keys_in_between_do_not() {
    let t0 = Instant::now();
    let mut recolor = started(t0);
    let mut at = t0;
    // 一直在打字（每次隔一秒）：不问。
    for c in "打字中🙂abc".chars() {
        at += Duration::from_secs(1);
        recolor.event(&key(c), at);
        assert!(
            !recolor.take_wanted(),
            "没空闲到 {IDLE:?} 的按键不问（{c}）"
        );
    }
    // 停了不到 IDLE：不问。
    at += IDLE - Duration::from_millis(1);
    recolor.event(&key('x'), at);
    assert!(!recolor.take_wanted(), "差一毫秒不到 IDLE");
    // 停够了：头一次按键问，接着的不问。
    at += IDLE;
    recolor.event(&key('y'), at);
    assert!(recolor.take_wanted(), "空闲以后的头一次按键问");
    answer(&mut recolor, false);
    recolor.event(&key('z'), at + Duration::from_millis(100));
    assert!(!recolor.take_wanted(), "紧接着的按键不问");
    // 松开键不算按键。
    let mut released = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE);
    released.kind = KeyEventKind::Release;
    recolor.event(&Event::Key(released), at + IDLE * 3);
    assert!(!recolor.take_wanted(), "松开不问");
}

#[test]
fn an_idle_key_right_after_a_focus_ask_does_not_ask_again() {
    let t0 = Instant::now();
    let mut recolor = started(t0);
    recolor.event(&key('a'), t0 + Duration::from_secs(1));
    // 离开很久，回来先得到焦点（问了一次），接着按键：刚问过，不再问。
    let back = t0 + Duration::from_secs(60);
    recolor.event(&Event::FocusGained, back);
    assert!(recolor.take_wanted());
    answer(&mut recolor, false);
    recolor.event(&key('b'), back + Duration::from_millis(500));
    assert!(!recolor.take_wanted(), "焦点回来时刚问过");
}

#[test]
fn nothing_is_asked_where_colors_were_never_asked() {
    // shell 集成、设置页的子进程：没有 `start`。
    let mut recolor = Recolor::default();
    let t0 = Instant::now();
    recolor.event(&key('a'), t0);
    recolor.event(&Event::FocusGained, t0 + IDLE);
    recolor.event(&key('b'), t0 + IDLE * 3);
    assert!(!recolor.take_wanted());
    assert!(!recolor.want(t0 + IDLE * 4, true));
}

#[test]
fn the_color_command_reports_changed_same_and_silent() {
    let t0 = Instant::now();
    let mut recolor = started(t0);
    assert!(recolor.want(t0 + Duration::from_secs(1), true));
    assert_eq!(answer(&mut recolor, true), Some(Outcome::Changed));
    assert!(recolor.want(t0 + Duration::from_secs(2), true));
    assert_eq!(answer(&mut recolor, false), Some(Outcome::Same));
    // 终端只答 DA1、不答颜色。
    assert!(recolor.want(t0 + Duration::from_secs(3), true));
    assert_eq!(recolor.heard(Which::End, false), Some(Outcome::Silent));
    // 焦点问的那一轮不写行。
    recolor.event(&Event::FocusGained, t0 + Duration::from_secs(4));
    assert_eq!(answer(&mut recolor, true), None);
    // 正在问（焦点问的）时打 `/color`：不另问，这一轮答完照样写行。
    recolor.event(&Event::FocusGained, t0 + Duration::from_secs(5));
    assert!(recolor.take_wanted());
    assert!(!recolor.want(t0 + Duration::from_secs(5), true));
    assert!(!recolor.take_wanted());
    assert_eq!(answer(&mut recolor, false), Some(Outcome::Same));
}

fn app() -> super::super::App {
    super::super::App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle())
}

fn last_note(app: &super::super::App) -> String {
    app.talk
        .transcript
        .entries
        .last()
        .map(|e| e.text.clone())
        .unwrap_or_default()
}

#[test]
fn the_color_command_writes_one_line_in_the_transcript() {
    let mut app = app();
    let [unasked, changed, same, silent] = [
        "colors_unasked",
        "colors_changed",
        "colors_same",
        "colors_silent",
    ]
    .map(|k| app.config.text_one(k));
    for (got, key) in [
        (&unasked, "colors_unasked"),
        (&changed, "colors_changed"),
        (&same, "colors_same"),
        (&silent, "colors_silent"),
    ] {
        assert!(!got.is_empty() && got != key, "界面的字里有 {key}");
    }
    // 没问过颜色的地方：说明一句，不问。
    app.recolor_command();
    assert_eq!(last_note(&app), unasked);
    assert!(!app.colors_wanted());
    app.colors_asked();
    app.recolor.heard(Which::End, false);
    app.recolor_command();
    assert!(app.colors_wanted(), "/color 要主循环写出问句");
    for (outcome, want) in [
        (Outcome::Changed, &changed),
        (Outcome::Same, &same),
        (Outcome::Silent, &silent),
    ] {
        app.color_outcome(outcome);
        assert_eq!(&last_note(&app), want);
    }
}

#[test]
fn color_replies_and_focus_changes_do_not_by_themselves_redraw() {
    let app = app();
    for message in [
        Incoming::Color(Which::Palette(0), (1, 2, 3)),
        Incoming::Color(Which::Bg, (1, 2, 3)),
        Incoming::Color(Which::End, (0, 0, 0)),
        Incoming::Terminal(Ok(Event::FocusGained)),
        Incoming::Terminal(Ok(Event::FocusLost)),
    ] {
        assert!(app.quiet(&message), "不为它画一帧");
    }
    assert!(!app.quiet(&Incoming::Terminal(Ok(key('a')))), "按键照常画");
}
