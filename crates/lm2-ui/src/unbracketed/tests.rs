//! `unbracketed.rs` 的测试（2026-11-28 挪出来：那个文件过了 500 行）。

use std::time::{Duration, Instant};

use crate::term::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::{Bursts, GAP};

/// 一串字照终端送的样子读成按键：`\r` 是回车，`\n` 是 `Ctrl+J`，`\t` 是 `Tab`。
fn keys(text: &str) -> Vec<Event> {
    text.chars()
        .map(|c| {
            let key = match c {
                '\r' => KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                '\n' => KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL),
                '\t' => KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
                c if c.is_uppercase() => KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT),
                c => KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
            };
            Event::Key(key)
        })
        .collect()
}

fn paste(text: &str) -> Vec<Event> {
    vec![Event::Paste(text.into())]
}

#[test]
fn lines_arriving_in_one_burst_are_one_paste() {
    let now = Instant::now();
    let mut bursts = Bursts::default();
    assert!(
        bursts.end(keys("第一行\r第二行\r第三行"), now).is_empty(),
        "先留着"
    );
    assert_eq!(bursts.until(), Some(now + GAP));
    assert_eq!(bursts.release(), paste("第一行\n第二行\n第三行"));
    assert_eq!(bursts.until(), None);
    // 照原样送 `\r\n` 的、只送 `\n` 的；最后的换行留在粘贴里；`Tab` 是字。
    bursts.end(keys("a\r\nb\r\n"), now);
    assert_eq!(bursts.release(), paste("a\nb\n"));
    bursts.end(keys("a\nb\n\nc"), now);
    assert_eq!(bursts.release(), paste("a\nb\n\nc"));
    bursts.end(keys("\tx\ry"), now);
    assert_eq!(bursts.release(), paste("\tx\ny"));
    bursts.end(keys("Ab\r\rc"), now);
    assert_eq!(bursts.release(), paste("Ab\n\nc"));
}

#[test]
fn typing_one_key_at_a_time_passes_at_once() {
    let now = Instant::now();
    let mut bursts = Bursts::default();
    for c in ["你", "好", "\r"] {
        assert_eq!(bursts.end(keys(c), now), keys(c));
        assert_eq!(bursts.until(), None);
    }
    // 输入法一次上屏一串字（没有回车）：照按键，不等。
    assert_eq!(bursts.end(keys("你好世界"), now), keys("你好世界"));
    assert_eq!(bursts.until(), None);
    // 不是打字的键：照原样，哪怕和回车、字一起到。
    let mut arrows = keys("ab\rc");
    arrows.insert(
        1,
        Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
    );
    assert_eq!(bursts.end(arrows.clone(), now), arrows);
    let alt = vec![Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT))];
    assert_eq!(bursts.end(alt.clone(), now), alt);
    assert_eq!(bursts.until(), None);
}

#[test]
fn text_then_enter_waits_a_moment_and_is_still_keys() {
    let now = Instant::now();
    let mut bursts = Bursts::default();
    assert!(bursts.end(keys("你好\r"), now).is_empty());
    assert_eq!(bursts.until(), Some(now + GAP));
    // 到点没有下文：照按键交出去，回车照旧发送。
    assert_eq!(bursts.release(), keys("你好\r"));
    // 等着的时候来了不是打字的键：先交留着的，再交它。
    bursts.end(keys("x\r"), now);
    let up = vec![Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE))];
    let mut both = keys("x\r");
    both.extend(up.clone());
    assert_eq!(bursts.end(up, now + Duration::from_millis(1)), both);
    assert_eq!(bursts.until(), None);
    // 过了点才来的字：前一批照按键，这一批另算。
    bursts.end(keys("y\r"), now);
    let mut late = keys("y\r");
    late.extend(keys("z"));
    assert_eq!(bursts.end(keys("z"), now + GAP * 2), late);
}

#[test]
fn a_paste_split_into_pieces_is_joined() {
    let now = Instant::now();
    let soon = now + Duration::from_millis(3);
    let mut bursts = Bursts::default();
    // 断在回车后面。
    assert!(bursts.end(keys("第一行\r"), now).is_empty());
    assert!(bursts.end(keys("第二行"), soon).is_empty());
    assert_eq!(bursts.until(), Some(soon + GAP));
    assert_eq!(bursts.release(), paste("第一行\n第二行"));
    // 认成粘贴以后的下一段，哪怕只是一个回车、几个字。
    bursts.end(keys("a\rb"), now);
    bursts.end(keys("\r"), soon);
    bursts.end(keys("cd"), soon + Duration::from_millis(3));
    assert_eq!(bursts.release(), paste("a\nb\ncd"));
    // 粘贴以后过了点才按的回车：照按键。
    bursts.end(keys("a\rb"), now);
    let late = now + GAP * 2;
    let mut out = paste("a\nb");
    out.extend(keys("\r"));
    assert_eq!(bursts.end(keys("\r"), late), out);
    assert_eq!(bursts.until(), None);
}

#[test]
fn an_enter_that_starts_a_burst_still_sends() {
    // 打完字按回车、紧接着粘贴（或者机器卡住，回车和后面打的字到成一批）：打头的回车照旧发送，后面的另认。
    let now = Instant::now();
    let mut bursts = Bursts::default();
    assert_eq!(bursts.end(keys("你好"), now), keys("你好"));
    let later = now + Duration::from_millis(200);
    assert_eq!(bursts.end(keys("\r第一行\r第二行"), later), keys("\r"));
    assert_eq!(bursts.release(), paste("第一行\n第二行"));
    assert_eq!(
        bursts.end(keys("\rab"), later),
        keys("\rab"),
        "后面的字照按键"
    );
    assert_eq!(bursts.until(), None);
    // 紧接着上一批字（隔不到一小会儿）到的：同一段粘贴断在了回车前面，回车是换行。
    assert_eq!(bursts.end(keys("line1"), now), keys("line1"));
    let soon = now + Duration::from_millis(3);
    assert!(bursts.end(keys("\rline2"), soon).is_empty());
    assert_eq!(bursts.release(), paste("\nline2"));
}

/// 清单丁 5（2026-11-28 帮手八十三）：机器卡的时候一段粘贴的两截隔了二十几毫秒（原来的门槛是 10 毫秒）：照旧合成一次粘贴，
/// 前一截末尾的回车不发送。人打字时单独到的回车照旧当场交出去，不等。
#[test]
fn a_paste_split_by_a_stall_is_still_one_paste_卡了也是一次粘贴() {
    let now = Instant::now();
    let stalled = now + Duration::from_millis(25);
    let mut bursts = Bursts::default();
    assert!(bursts.end(keys("第一行😀\r"), now).is_empty(), "先留着");
    assert!(bursts.end(keys("第二行\r第三行"), stalled).is_empty());
    assert_eq!(bursts.release(), paste("第一行😀\n第二行\n第三行"));
    // 断在回车前面、隔了二十几毫秒：回车是换行。
    assert_eq!(bursts.end(keys("line1"), now), keys("line1"));
    assert!(bursts.end(keys("\rline2"), stalled).is_empty());
    assert_eq!(bursts.release(), paste("\nline2"));
    // 人打的：一个个键、单独的回车，当场交出去，不等。
    let human = now + Duration::from_secs(1);
    for (k, c) in ["你", "好", "\r"].into_iter().enumerate() {
        let at = human + Duration::from_millis(30) * u32::try_from(k).unwrap();
        assert_eq!(bursts.end(keys(c), at), keys(c), "第 {k} 个键当场交出去");
        assert_eq!(bursts.until(), None, "不等");
    }
}

#[test]
fn released_keys_neither_count_nor_break_a_paste() {
    let now = Instant::now();
    let mut bursts = Bursts::default();
    let mut burst = keys("a\rb");
    let mut up = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
    up.kind = KeyEventKind::Release;
    burst.insert(1, Event::Key(up));
    bursts.end(burst, now);
    assert_eq!(bursts.release(), paste("a\nb"));
    // 一个人按下、松开回车：照按键。
    let mut enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let press = Event::Key(enter);
    enter.kind = KeyEventKind::Release;
    let pair = vec![press, Event::Key(enter)];
    assert_eq!(bursts.end(pair.clone(), now), pair);
}

/// 单行的一长串（密钥）一口气到：粘贴；最后带回车的、后面紧接着单独到一个回车的，字是粘贴、回车照旧是回车键；中文、表情在
/// 开头、中间、结尾都原样。
#[test]
fn a_long_single_line_is_a_paste_and_its_last_enter_stays_a_key() {
    let now = Instant::now();
    let mut bursts = Bursts::default();
    let key = "sk-h78jkPaste0123456789abcdef";
    assert!(bursts.end(keys(key), now).is_empty(), "先留着");
    assert_eq!(bursts.until(), Some(now + GAP));
    assert_eq!(bursts.release(), paste(key));
    // 分两段到：接成一段。
    bursts.end(keys("sk-0123456789abcdef"), now);
    bursts.end(keys("ghij"), now + Duration::from_millis(3));
    assert_eq!(bursts.release(), paste("sk-0123456789abcdefghij"));
    // 最后带回车：先等一会儿，到点是粘贴加一个回车。
    assert!(bursts.end(keys(&format!("{key}\r")), now).is_empty());
    let mut out = paste(key);
    out.extend(keys("\r"));
    assert_eq!(bursts.release(), out);
    // 紧接着单独到的回车：先交粘贴，回车是回车键。
    bursts.end(keys(key), now);
    let mut out = paste(key);
    out.extend(keys("\r"));
    assert_eq!(bursts.end(keys("\r"), now + Duration::from_millis(2)), out);
    assert_eq!(bursts.until(), None);
    // 多字节的字。
    let wide = "密钥😀sk-中间é0123456789结尾钥";
    bursts.end(keys(wide), now);
    assert_eq!(bursts.release(), paste(wide));
    bursts.end(keys(&format!("{wide}\r")), now);
    let mut out = paste(wide);
    out.extend(keys("\r"));
    assert_eq!(bursts.release(), out);
}

/// 短的一串（输入法上屏）、按住一个键连出来的一长串：照按键。
#[test]
fn short_runs_and_one_held_key_stay_keys() {
    let now = Instant::now();
    let mut bursts = Bursts::default();
    let short = "一二三四五六七八九十abcde";
    assert_eq!(short.chars().count(), super::LONG - 1);
    assert_eq!(bursts.end(keys(short), now), keys(short));
    let held = "j".repeat(40);
    assert_eq!(bursts.end(keys(&held), now), keys(&held));
    assert_eq!(bursts.until(), None);
    bursts.end(keys("你好\r"), now);
    assert_eq!(bursts.release(), keys("你好\r"), "短的字加回车照旧是按键");
}
