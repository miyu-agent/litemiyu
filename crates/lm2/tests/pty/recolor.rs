//! 终端的配色变了，界面跟着变（`src/app/recolor.rs`）：进全屏时打开焦点报告（`?1004`），窗口重新得到焦点时重问颜色，答的换了
//! 照新的整屏重画、记下来，答的一样的不重画；`/color` 手动重问，正文里写一行结果。焦点报告在交出终端（外部编辑器、挂起、退出）
//! 以前关掉，回来再开，不让终端把 `ESC [ I` 送给别的程序。
//!
//! 伪终端不懂 `?1004`：这里照程序写出来的字节记它开着没有（[`focus_on`]），开着的才送焦点事件，同一个真的终端。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::colors::{TOKYO, TOKYO_RECORD};
use crate::support::{Options, Session, color_reply, contains, served};

const FOCUS_ON: &[u8] = b"\x1b[?1004h";
const FOCUS_OFF: &[u8] = b"\x1b[?1004l";
/// 终端报「窗口得到焦点了」。
const FOCUS_IN: &[u8] = b"\x1b[I";
/// 问颜色那一句的最后一截（问底色）。
const ASKED: &[u8] = b"\x1b]11;?";
/// 照 Tokyo Night 的 16 色生成的那一套里提示符的颜色（同 `colors.rs`）。
const TOKYO_PROMPT: vt100::Color = vt100::Color::Rgb(252, 122, 146);
/// 换成的另一套（Gruvbox 深色）。
const GRUVBOX: [&str; 16] = [
    "28/28/28", "cc/24/1d", "98/97/1a", "d7/99/21", "45/85/88", "b1/62/86", "68/9d/6a", "a8/99/84",
    "92/83/74", "fb/49/34", "b8/bb/26", "fa/bd/2f", "83/a5/98", "d3/86/9b", "8e/c0/7c", "eb/db/b2",
];

type Scheme = Arc<Mutex<Option<Vec<u8>>>>;

fn tokyo() -> Vec<u8> {
    color_reply("c0/ca/f5", "1a/1b/26", Some(TOKYO))
}

fn gruvbox() -> Vec<u8> {
    color_reply("eb/db/b2", "28/28/28", Some(GRUVBOX))
}

/// 起一个配色会变的终端（每问一次照 `scheme` 那时放着的回），真彩色。
fn start(
    scheme: &Scheme,
    env: Vec<(&'static str, &'static str)>,
) -> (Session, crate::support::Served) {
    let server = served(Vec::new());
    let mut all = vec![("COLORTERM", "truecolor")];
    all.extend(env);
    let options = Options {
        env: all,
        scheme: Some(Arc::clone(scheme)),
        // 问键盘协议的那一下当场答（不认得）：不然它等两秒才画的那一帧会混进「不画」的那几帧里。
        keyboard: Some(false),
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    (session, server)
}

/// 照程序写出来的字节看，终端的焦点报告现在开着没有：最后一次开在最后一次关之后。
fn focus_on(raw: &[u8]) -> bool {
    let last = |needle: &[u8]| raw.windows(needle.len()).rposition(|w| w == needle);
    match (last(FOCUS_ON), last(FOCUS_OFF)) {
        (Some(on), Some(off)) => on > off,
        (on, _) => on.is_some(),
    }
}

/// 问了几次颜色。
fn asked(session: &Session) -> usize {
    session
        .raw()
        .windows(ASKED.len())
        .filter(|w| *w == ASKED)
        .count()
}

/// 窗口得到焦点：焦点报告开着的终端才送 `ESC [ I`。
fn focus_in(session: &Session) {
    assert!(focus_on(&session.raw()), "全屏时焦点报告开着");
    session.press(FOCUS_IN);
}

/// 直接用 `scheme` 起来时提示符的颜色（对照）。
fn fresh_prompt(reply: Vec<u8>) -> vt100::Color {
    let scheme = Arc::new(Mutex::new(Some(reply)));
    let (session, _server) = start(&scheme, Vec::new());
    session.wait_until("照答的颜色画", |s| {
        matches!(s.fg_of("❯"), Some(vt100::Color::Rgb(..)))
    });
    session.fg_of("❯").expect("有提示符")
}

#[test]
fn focus_back_after_the_terminal_changed_colors_repaints_like_a_fresh_start() {
    let want = fresh_prompt(gruvbox());
    assert_ne!(want, TOKYO_PROMPT, "两套颜色挑出来的主色不一样");
    let scheme: Scheme = Arc::new(Mutex::new(Some(tokyo())));
    let (session, _server) = start(&scheme, Vec::new());
    session.wait_until("照 Tokyo Night 画", |s| {
        s.fg_of("❯") == Some(TOKYO_PROMPT)
    });
    let record = session.state().join("terminal-colors");
    session.wait_until("记下 Tokyo Night", |_| {
        std::fs::read_to_string(&record).ok().as_deref() == Some(TOKYO_RECORD)
    });
    assert!(contains(&session.raw(), FOCUS_ON), "进全屏时打开了焦点报告");
    // 换壁纸：终端换了配色。焦点回来以后问一次，照新的画、记下来。
    *scheme.lock().expect("锁得上") = Some(gruvbox());
    let before = asked(&session);
    focus_in(&session);
    session.wait_until("照新的配色画", |s| s.fg_of("❯") == Some(want));
    assert_eq!(asked(&session), before + 1, "焦点回来问了一次");
    session.wait_until("记下新的配色", |_| {
        std::fs::read_to_string(&record)
            .is_ok_and(|text| text.starts_with("#ebdbb2 #282828 #282828 #cc241d"))
    });
    // 铺的底色也换成了终端新的底。
    let (_, ground) = session.cell(0, 0).expect("左上角有一格");
    assert_eq!(ground, vt100::Color::Rgb(0x28, 0x28, 0x28));
    // 回话一个字都没漏进输入框。
    session.type_text("hi");
    let screen = session.wait_for("❯ hi", "打的字");
    assert!(!screen.contains("rgb"), "回话漏进了输入框：\n{screen}");
}

#[test]
fn focus_back_with_the_same_colors_draws_nothing() {
    let scheme: Scheme = Arc::new(Mutex::new(Some(tokyo())));
    let (session, _server) = start(&scheme, Vec::new());
    session.wait_until("照 Tokyo Night 画", |s| {
        s.fg_of("❯") == Some(TOKYO_PROMPT)
    });
    // 起来时的几帧（答颜色、问键盘协议）都画完：字节停了再记下这一刻。
    let mut last = (session.raw().len(), Instant::now());
    while last.1.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(50));
        let len = session.raw().len();
        if len != last.0 {
            last = (len, Instant::now());
        }
    }
    let mark = session.mark();
    let before = asked(&session);
    focus_in(&session);
    session.wait_until("焦点回来问了一次", |s| asked(s) == before + 1);
    // 回话到了、办完（没有能看见的效果，等一会儿）；再打一个字，看它以前有没有多画的帧。
    std::thread::sleep(Duration::from_millis(500));
    session.type_text("x");
    session.wait_for("❯ x", "打的字");
    let frames = session.frames_since(mark);
    assert!(
        frames.iter().all(|frame| frame.contains("❯ x")),
        "颜色一样：焦点回来和回话都不画帧，头一帧就是打的字（{} 帧）",
        frames.len()
    );
}

#[test]
fn the_color_command_says_changed_same_or_silent() {
    let scheme: Scheme = Arc::new(Mutex::new(Some(tokyo())));
    let (session, _server) = start(&scheme, Vec::new());
    session.wait_until("照 Tokyo Night 画", |s| {
        s.fg_of("❯") == Some(TOKYO_PROMPT)
    });
    let run = |what: &str| {
        let before = asked(&session);
        session.type_text("/color");
        session.wait_for("❯ /color", "打的命令");
        session.press_enter();
        session.wait_until("问了一次", |s| asked(s) == before + 1);
        session.wait_for(what, what);
    };
    run("与当前使用的配色相同");
    *scheme.lock().expect("锁得上") = Some(gruvbox());
    run("配色已改变，界面已随之更新");
    assert_ne!(session.fg_of("❯"), Some(TOKYO_PROMPT), "照新的配色画了");
    // 终端不答颜色了（只答 DA1）。
    *scheme.lock().expect("锁得上") = None;
    run("终端没有回报它的配色");
}

#[test]
fn focus_reports_are_off_while_an_editor_has_the_terminal_and_on_again_after() {
    // 编辑器读一行，原样记下：焦点报告没关的话，终端送的 `ESC [ I` 会排在它读到的字前面。
    let editor = "touch ../editor-up; IFS= read -r line; printf '%s' \"$line\" > ../editor-got; :";
    let scheme: Scheme = Arc::new(Mutex::new(Some(tokyo())));
    let (session, _server) = start(&scheme, vec![("VISUAL", editor)]);
    let up = session.work().join("../editor-up");
    let got = session.work().join("../editor-got");
    let mark = session.mark();
    session.press(b"\x07");
    session.wait_until("编辑器起来", |_| up.exists());
    session.wait_until("让出终端时关掉焦点报告", |s| {
        contains(&s.raw()[mark..], FOCUS_OFF)
    });
    let on = focus_on(&session.raw());
    // 照一个真的终端：报告开着的，窗口这时得到焦点就送 `ESC [ I`。
    if on {
        session.press(FOCUS_IN);
    }
    session.type_text("ok\r");
    session.wait_until("编辑器读完", |_| got.exists());
    let line = std::fs::read_to_string(&got).expect("读得到");
    assert!(!on, "编辑器开着时焦点报告还开着");
    assert_eq!(line, "ok", "编辑器读到的只有人打的字");
    // 回来以后再开。
    session.wait_until("收回终端以后再打开焦点报告", |s| {
        focus_on(&s.raw())
    });
    session.type_text("hi");
    session.wait_for("❯ hi", "回来以后照常打字");
}

#[test]
fn focus_reports_are_off_while_suspended_and_after_exit() {
    let scheme: Scheme = Arc::new(Mutex::new(Some(tokyo())));
    let (session, _server) = start(&scheme, Vec::new());
    session.type_text("hi");
    session.wait_for("❯ hi", "打的字");
    // `Ctrl+Z`：伪终端里没有作业控制，挂起当场回来。退出全屏以前关、回来以后开。
    let mark = session.mark();
    session.type_text("\x1a");
    session.wait_until("挂起又回来", |s| {
        let after = &s.raw()[mark..];
        let at = |needle: &[u8]| after.windows(needle.len()).position(|w| w == needle);
        matches!(
            (at(FOCUS_OFF), at(b"\x1b[?1049l"), at(FOCUS_ON)),
            (Some(off), Some(left), Some(on)) if off < left && left < on
        )
    });
    session.wait_for("❯ hi", "回来以后整屏重画");
    // 退出：焦点报告关掉。
    session.press(b"\x7f\x7f");
    session.wait_until("输入框空了", |s| !s.screen().contains("❯ hi"));
    session.type_text("/exit");
    session.wait_for("❯ /exit", "打的命令");
    session.press_enter();
    assert!(session.wait_exit(), "正常退出");
    assert!(!focus_on(&session.raw()), "退出以后焦点报告关着");
}
