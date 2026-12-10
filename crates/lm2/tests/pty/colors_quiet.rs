//! 终端不答颜色时用出厂的 Tokyo Night（TH-1，2026-12-07 项目主人：「Tokyo Night 是拿不到颜色时才用」）：问颜色的那一句最后
//! 跟着 DA1，DA1 答了、颜色没答的就是不答颜色的终端。真彩色、铺底色的换成 Tokyo Night；不铺底色的、不是真彩色的照旧是出厂的
//! 16 色那一套（字让终端自己画，任何底上都读得清）。答颜色的终端从头到尾不出现 Tokyo Night（不闪）。

use crate::colors::TOKYO;
use crate::support::{Options, Session, contains, served};

/// Tokyo Night（出厂深色那一套）的提示符颜色（和强调色同色，`builtin.rs` 的 `NIGHT`）。
const NIGHT_PROMPT: vt100::Color = vt100::Color::Rgb(0x7a, 0xa2, 0xf7);
/// 同一个颜色写成真彩色的字色。
const NIGHT_PROMPT_BYTES: &[u8] = b"38;2;122;162;247";
/// Tokyo Night 深色那一套的底。
const NIGHT_GROUND: vt100::Color = vt100::Color::Rgb(0x1a, 0x1b, 0x26);
/// 照 Tokyo Night 的终端颜色生成的那一套里提示符的颜色（`colors.rs` 的 `PROMPT`）。
const GENERATED_PROMPT: vt100::Color = vt100::Color::Rgb(252, 122, 146);

/// 只答 DA1、不答颜色的终端；`truecolor` 的设上 `COLORTERM=truecolor`。
fn quiet(truecolor: bool) -> Options {
    Options {
        env: if truecolor {
            vec![("COLORTERM", "truecolor")]
        } else {
            Vec::new()
        },
        attributes: true,
        ..Options::default()
    }
}

/// 写了 `[tui]` 里 `tui` 这几行的配置（同 `Session::start_with` 那一份）。
fn config(base_url: &str, tui: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\n{tui}\n"
    )
}

#[test]
fn a_truecolor_terminal_that_answers_no_colors_gets_tokyo_night() {
    let server = served(Vec::new());
    let session = Session::start_with(&server.base_url, &[], &quiet(true));
    session.wait_for("❯", "输入框");
    session.wait_until("提示符换成 Tokyo Night 的蓝", |s| {
        s.fg_of("❯") == Some(NIGHT_PROMPT)
    });
    let (_, ground) = session.cell(0, 0).expect("左上角有一格");
    assert_eq!(ground, NIGHT_GROUND, "铺 Tokyo Night 的底");
    // 打字照常，DA1 的回话没漏进输入框。
    session.type_text("你好🙂");
    let screen = session.wait_for("❯ 你好🙂", "打的字");
    assert!(
        !screen.contains("62;22"),
        "DA1 的回话漏进了输入框：\n{screen}"
    );
    assert!(
        !session.state().join("terminal-colors").exists(),
        "没答颜色：不记"
    );
}

#[test]
fn an_answering_terminal_never_flashes_tokyo_night_and_still_gets_the_keyboard_protocol() {
    let server = served(Vec::new());
    let options = Options {
        env: vec![("COLORTERM", "truecolor")],
        answer: Some(("c0c0/caca/f5f5", "1a1a/1b1b/2626")),
        sixteen: Some(TOKYO),
        attributes: true,
        keyboard: Some(true),
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.wait_until("提示符换成生成的颜色", |s| {
        s.fg_of("❯") == Some(GENERATED_PROMPT)
    });
    // 颜色后面跟着的 DA1 不让问键盘协议的那一头认错：认得的终端照样打开协议。
    session.wait_for_raw(b"\x1b[>1u", "认得的终端打开键盘协议");
    session.type_text("hi");
    session.wait_for("❯ hi", "打的字");
    assert!(
        !contains(&session.raw(), NIGHT_PROMPT_BYTES),
        "答颜色的终端上画过 Tokyo Night 的提示符（闪了）"
    );
}

#[test]
fn without_background_fill_a_quiet_terminal_keeps_the_sixteen_color_names() {
    let server = served(Vec::new());
    let session = Session::launch_with(
        Some(&config(&server.base_url, "theme_background = false")),
        &[],
        &[],
        &quiet(true),
    );
    session.wait_for("❯", "输入框");
    // DA1 到了、主线程办完了：打的字上了屏以后再看。
    session.type_text("hi");
    session.wait_for("❯ hi", "打的字");
    assert_eq!(
        session.fg_of("❯"),
        Some(vt100::Color::Idx(4)),
        "不铺底色：字写 16 色的名字，终端自己画"
    );
    assert!(
        !contains(&session.raw(), NIGHT_PROMPT_BYTES),
        "没换成 Tokyo Night"
    );
}

#[test]
fn a_quiet_terminal_without_truecolor_keeps_the_sixteen_color_names() {
    let server = served(Vec::new());
    let session = Session::start_with(&server.base_url, &[], &quiet(false));
    session.wait_for("❯", "输入框");
    session.type_text("hi");
    session.wait_for("❯ hi", "打的字");
    assert_eq!(
        session.fg_of("❯"),
        Some(vt100::Color::Idx(4)),
        "不是真彩色：Tokyo Night 画不准，照旧是 16 色的名字"
    );
}
