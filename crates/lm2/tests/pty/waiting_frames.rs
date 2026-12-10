//! 等模型出字的时候（帮手一百一十五，2026-12-01）：屏幕上只有转圈和用时在变。转圈走一格的间隔是配置页通用页的「动画刷新间隔」
//! （`tui.animation_interval_ms`，换到 `timeline.spinner_ms`；帮手一百二十六：项目主人定出厂 120 毫秒，上午先定过 200），用时在
//! 转圈走一格的那一帧跟着重画（帮手一百二十三：原来跳秒单独多画一帧）。前两条在配置里写 200（一秒五帧，原来的断言照旧），同时
//! 守着「配置里写了就照它」；第三条不写配置，照出厂的 120 转（帧数只量上限，出厂值看配置页，CI-3）；第四条在会话里打开配置页改这一项，不重启，转圈当场变慢。
//! 每一帧照旧只写变了的那一两行。

use std::time::{Duration, Instant};

use lm2_testkit::{Piece, Reply};

use crate::cli::serve;
use crate::replies::says;
use crate::support::Session;

/// 转圈的字形（`resources/tui/timeline.json`）。
const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";
const CTRL_U: &[u8] = b"\x15";

/// 一帧画完时屏幕上第一个转圈的字形是第几个。
fn glyph(frame: &str) -> Option<usize> {
    frame
        .chars()
        .find_map(|c| SPINNER.iter().position(|g| *g == c))
}

/// 同 `Session::start`，配置里另写「动画刷新间隔」（`None` 的不写，照出厂）。
fn start(base_url: &str, interval: Option<u64>) -> Session {
    let mut config = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n"
    );
    if let Some(ms) = interval {
        config.push_str(&format!("\n[tui]\nanimation_interval_ms = {ms}\n"));
    }
    Session::launch(Some(&config), &[], &[])
}

/// 模型等 5 秒才出第一个字的一轮。
fn slow_reply() -> Reply {
    Reply::stream(vec![
        Piece::Wait(Duration::from_secs(5)),
        Piece::Bytes(says(&["等到了，这是回答 🙂"]).into_bytes()),
    ])
}

/// 发一句，等正文末尾转起来，交回从那一刻起 `from_ms` 到 `to_ms` 毫秒之间画完的帧里转圈的字形（每一帧都要看得到转圈）。
fn spinning(session: &Session, said: &str, from_ms: u64, to_ms: u64) -> Vec<usize> {
    session.type_text(said);
    session.press_enter();
    session.wait_until("正文末尾转起来", |s| glyph(&s.screen()).is_some());
    let mark = session.mark();
    let from = Instant::now();
    session.wait_until("转够了", |_| {
        from.elapsed() >= Duration::from_millis(to_ms + 250)
    });
    let frames = session.timed_frames_since(mark);
    let steps: Vec<usize> = frames
        .iter()
        .filter(|(at, _)| {
            *at > from + Duration::from_millis(from_ms)
                && *at <= from + Duration::from_millis(to_ms)
        })
        .filter_map(|(_, f)| glyph(f))
        .collect();
    let all = frames
        .iter()
        .filter(|(at, _)| {
            *at > from + Duration::from_millis(from_ms)
                && *at <= from + Duration::from_millis(to_ms)
        })
        .count();
    assert_eq!(steps.len(), all, "每一帧都看得到转圈");
    steps
}

/// 转圈走了几格（挨着的两帧字形变了的次数）；挨着的两帧最多走一格。
fn moves(steps: &[usize]) -> usize {
    for pair in steps.windows(2) {
        let moved = (pair[1] + SPINNER.len() - pair[0]) % SPINNER.len();
        assert!(moved <= 1, "转圈跳了 {moved} 格：{steps:?}");
    }
    steps.windows(2).filter(|p| p[0] != p[1]).count()
}

#[test]
fn while_waiting_for_the_first_word_the_spinner_steps_five_times_a_second_等第一个字一秒五帧() {
    let server = serve(vec![slow_reply()]);
    let session = start(&server.base_url, Some(200));
    session.wait_for("❯", "输入框");
    session.type_text("等一等再回答 😀");
    session.press_enter();
    session.wait_until("正文末尾转起来", |s| glyph(&s.screen()).is_some());
    let mark = session.mark();
    let from = Instant::now();
    session.wait_until("转了两秒半", |_| {
        from.elapsed() >= Duration::from_millis(2500)
    });
    let frames = session.timed_frames_since(mark);
    let window: Vec<&(Instant, String)> = frames
        .iter()
        .filter(|(at, _)| {
            *at > from + Duration::from_millis(250) && *at <= from + Duration::from_millis(2250)
        })
        .collect();
    // 两秒：转圈 10 格，一共约 10 帧（帮手一百一十五那时用时跳秒另画，约 12 帧）；原来 80 毫秒一格，约 27 帧。
    assert!(
        (7..=16).contains(&window.len()),
        "两秒里画了 {} 帧（只算还在等的）",
        window.len()
    );
    let steps: Vec<usize> = window.iter().filter_map(|(_, f)| glyph(f)).collect();
    assert_eq!(steps.len(), window.len(), "每一帧都看得到转圈");
    // 挨着的两帧，转圈最多往前走一格（每一帧都走一格由下一条测试查）。
    for pair in steps.windows(2) {
        let moved = (pair[1] + SPINNER.len() - pair[0]) % SPINNER.len();
        assert!(moved <= 1, "转圈跳了 {moved} 格：{steps:?}");
    }
    assert!(
        steps.windows(2).filter(|p| p[0] != p[1]).count() >= 6,
        "转起来了：{steps:?}"
    );
    session.wait_for("等到了，这是回答", "回答");
    session.wait_until("回完不转了", |s| glyph(&s.screen()).is_none());
}

/// 帮手一百二十三：等第一个字时没有只为运行状态行（用时跳秒）单独多画的帧，挨着的两帧转圈都正好走一格；用时照旧在跳。
#[test]
fn while_waiting_every_frame_steps_the_spinner_等的时候每一帧转圈都走一格() {
    let server = serve(vec![slow_reply()]);
    let session = start(&server.base_url, Some(200));
    session.wait_for("❯", "输入框");
    session.type_text("等一等再回答 😀");
    session.press_enter();
    session.wait_until("正文末尾转起来", |s| glyph(&s.screen()).is_some());
    let mark = session.mark();
    let from = Instant::now();
    session.wait_until("用时跳到 3 秒", |s| s.screen().contains("3s"));
    let frames = session.timed_frames_since(mark);
    let window: Vec<&(Instant, String)> = frames
        .iter()
        .filter(|(at, _)| *at > from + Duration::from_millis(250))
        .collect();
    let steps: Vec<usize> = window.iter().filter_map(|(_, f)| glyph(f)).collect();
    assert_eq!(steps.len(), window.len(), "每一帧都看得到转圈");
    assert!(steps.len() >= 6, "等了一秒多：{steps:?}");
    for pair in steps.windows(2) {
        let moved = (pair[1] + SPINNER.len() - pair[0]) % SPINNER.len();
        assert_eq!(moved, 1, "挨着的两帧转圈走了 {moved} 格：{steps:?}");
    }
    session.wait_for("等到了，这是回答", "回答");
}

/// 帮手一百二十六：没写配置的照出厂 120 毫秒一格转：两秒约 16～17 格，上限比 80 毫秒一格的约 25 帧少，出厂值不对就红。
///
/// CI-3（2026-12-10）：原来另有下限（至少 12 帧，比 200 毫秒一格的约 10 帧多），靠的是机器按时叫醒程序。GitHub 的 macOS 机器上
/// 进程常被晚叫醒几十到几百毫秒，两秒只画得出 11 帧（借来的 Mac 用后台优先级跑只有 7～9 帧）；晚醒只会让帧变少、变慢，转得
/// 慢是 200 毫秒一格还是晚醒，从帧数和时刻上分不出来。现在分两半量：转起来的样子只量晚醒改不了的那几样（两秒里最多 22 帧——
/// 程序不会比间隔转得快；挨着的两帧最多走一格；确实在转），出厂值本身照配置页上写的（没写配置时「动画刷新间隔」是 120，转圈
/// 照的就是它）。照间隔醒的时刻另有单元测试（`app/deadline.rs`），不靠机器快慢。
#[test]
fn the_spinner_steps_every_120_ms_by_default_出厂一百二十毫秒一格() {
    let server = serve(vec![slow_reply()]);
    let session = start(&server.base_url, None);
    session.wait_for("❯", "输入框");
    let steps = spinning(&session, "等一等再回答，照出厂的转 😀", 250, 2250);
    assert!(
        steps.len() <= 22,
        "两秒里画了 {} 帧：{steps:?}",
        steps.len()
    );
    assert!(moves(&steps) >= 3, "转起来了：{steps:?}");
    session.wait_for("等到了，这是回答", "回答");
    // 出厂值：配置里没写，配置页通用页上「动画刷新间隔」是 120（同下一条的走法）。
    session.type_text("/config");
    session.press_enter();
    session.wait_for("j/k 移动   Enter 进入", "主菜单");
    session.press_enter();
    session.wait_for("◉ 通用", "通用页");
    for _ in 0..5 {
        session.press(DOWN);
    }
    session.wait_for("┃ 动画刷新间隔", "光标到动画刷新间隔");
    let screen = session.screen();
    let row = screen
        .lines()
        .find(|l| l.contains("┃ 动画刷新间隔"))
        .expect("有这一行");
    assert_eq!(
        row.split_whitespace().last(),
        Some("120"),
        "出厂的动画刷新间隔：{row}"
    );
    let config =
        std::fs::read_to_string(crate::support::paths::Paths::under(session.data()).config_file())
            .expect("读得到配置");
    assert!(
        !config.contains("animation_interval_ms"),
        "配置里没写：{config}"
    );
}

/// 帮手一百二十六：会话里打开配置页，通用页「终端界面」那一组的「动画刷新间隔」改成 1000，不重启，回到对话再问一句，转圈当场
/// 变成一秒一格（两秒半里最多走四格；出厂 120 毫秒的约 20 格）。
#[test]
fn changing_the_animation_interval_in_the_config_page_takes_effect_at_once_改了当场生效() {
    let server = serve(vec![slow_reply()]);
    let session = start(&server.base_url, None);
    session.wait_for("❯", "输入框");
    session.type_text("/config");
    session.press_enter();
    session.wait_for("j/k 移动   Enter 进入", "主菜单");
    session.press_enter();
    session.wait_for("◉ 通用", "通用页");
    // 界面语言、默认预设、后台命令最长运行时间、侧边栏两项，再往下是它。
    for _ in 0..5 {
        session.press(DOWN);
    }
    session.wait_for("┃ 动画刷新间隔", "光标到动画刷新间隔");
    session.press_enter();
    session.press(CTRL_U);
    session.type_text("1000");
    session.press_enter();
    session.wait_for("已保存", "存上");
    let config =
        std::fs::read_to_string(crate::support::paths::Paths::under(session.data()).config_file())
            .expect("读得到配置");
    assert!(config.contains("animation_interval_ms = 1000"), "{config}");
    session.press(ESC);
    session.wait_for("j/k 移动   Enter 进入", "回主菜单");
    session.press(ESC);
    session.wait_until("回到对话", |s| !s.screen().contains("● 配置"));
    let steps = spinning(&session, "改慢了以后等一等 😀", 250, 2750);
    let moved = moves(&steps);
    assert!(
        (1..=4).contains(&moved),
        "两秒半里转圈走了 {moved} 格：{steps:?}"
    );
    session.wait_for("等到了，这是回答", "回答");
}
