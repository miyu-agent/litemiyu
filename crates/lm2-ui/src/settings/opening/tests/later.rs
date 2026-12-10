//! 开头的测试，后一半：Ctrl+C、要不要问模型名、接好以后不再说一遍（从 `settings/opening/tests.rs` 拆出来，500 行的门禁）。

use super::*;

/// 开头里 `Ctrl+C` 退出程序（同 Miyu 的引导）。
#[test]
fn ctrl_c_in_the_opening_quits() {
    let scratch = Scratch::new("ctrlc");
    let (mut settings, _paths) = opened(&scratch, None);
    let ctrl = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(key(&mut settings, ctrl), Outcome::Quit);
}

/// 列不出模型时要不要人给模型名，逐种照 Miyu 核心 `miyu-session/src/route/probe.rs` 的 `need_model`（配置 七）：列到了一个都没有、
/// 列不到又不是认证错、又没有能拿来发一句的模型（连不上、等到时限的照这一回有没有能发的分）要；认证错、推不出这一家、发了那一句没成的
/// 不要，照没通办。
#[test]
fn a_model_name_is_asked_for_exactly_where_miyu_core_says_need_model() {
    use crate::compat::providers::probe::Outcome;
    let scratch = Scratch::new("need-model");
    let (mut settings, _paths) = opened(&scratch, None);
    let cases = [
        (Outcome::Listed(0), false, true),
        (Outcome::NotFound, false, true),
        (Outcome::Status(500), false, true),
        (Outcome::Garbled, false, true),
        (Outcome::Cut, false, true),
        (Outcome::Other("tls".into()), false, true),
        (Outcome::Connect("refused".into()), false, true),
        (Outcome::Timeout(30), false, true),
        (Outcome::Connect("refused".into()), true, false),
        (Outcome::Timeout(30), true, false),
        (Outcome::Auth(401), false, false),
        (Outcome::Auth(403), true, false),
        (Outcome::Config("no key".into()), false, false),
        (
            Outcome::Request {
                model: "m".into(),
                why: "bad".into(),
            },
            true,
            false,
        ),
        (Outcome::BadUrl, false, false),
    ];
    for (outcome, sendable, asks) in cases {
        let opening = settings.opening.as_mut().unwrap();
        opening.step = Step::Model;
        opening.model.phase = Phase::Testing(super::super::Form::default());
        opening.model.sendable = sendable;
        opening.model.warn = None;
        assert!(settings.opening_tested(&outcome, &[]), "{outcome:?}");
        let Phase::Form(form) = phase(&settings) else {
            panic!("{outcome:?}：回到填的那一屏，得到 {:?}", phase(&settings));
        };
        assert_eq!(
            form.needs_model, asks,
            "{outcome:?}（有能发的模型：{sendable}）要不要模型名"
        );
        assert_eq!(
            form.failed, !asks,
            "{outcome:?}：要模型名的不算没通，别的多一行「仍然保存」"
        );
    }
}

/// 画出来的一整屏（120×40），一行一行。
fn drawn(settings: &Settings) -> String {
    let mut buffer = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 120, 40));
    crate::ui::draw_settings(&mut crate::ui::Frame::new(&mut buffer), settings);
    (0..40)
        .map(|y| {
            // 宽字后面那一格是空的：跳过，同终端上看到的。
            let mut line = String::new();
            let mut skip = false;
            for x in 0..120 {
                let symbol = buffer[(x, y)].symbol();
                if !std::mem::take(&mut skip) {
                    line.push_str(symbol);
                    skip = unicode_width::UnicodeWidthStr::width(symbol) > 1;
                }
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 第二十六趟（验收时报的）：接模型那一步试通了（「✓ 连接成功，找到 N 个模型」），后台列模型那一句「X 连接成功，已获取
/// N 个模型」不再写在下面（同一个意思；Miyu 引导这一屏只有上面那一句）；出错的照写；回到选一家那一屏照旧写（那一屏没有上面那句）。
#[test]
fn a_connected_model_step_does_not_say_the_background_list_again() {
    let base = serve(|_| http("200 OK", r#"{"data":[{"id":"m-a"},{"id":"m-b"}]}"#));
    let scratch = Scratch::new("said-once");
    let (mut settings, _paths) = opened(&scratch, None);
    to_model(&mut settings);
    custom_form(&mut settings, &base);
    press(&mut settings, KeyCode::Enter);
    tested(&mut settings);
    assert!(matches!(phase(&settings), Phase::Models(_)));
    // 后台列到了（打开开头时拉的、导入完拉的，到得晚的也一样）：状态行记着这一句。
    let listed = "local 连接成功，已获取 2 个模型".to_string();
    settings.status = Some((listed.clone(), crate::settings::Tone::Good));
    let screen = drawn(&settings);
    assert!(screen.contains("✓ 连接成功，找到 2 个模型"), "{screen}");
    assert!(!screen.contains(&listed), "同一个意思不写两遍：\n{screen}");
    settings.status = Some((
        "正在获取 local 的模型列表…".into(),
        crate::settings::Tone::Busy,
    ));
    assert!(!drawn(&settings).contains("正在获取"), "在忙的那一句也不写");
    settings.status = Some(("保存失败：盘满了".into(), crate::settings::Tone::Bad));
    assert!(drawn(&settings).contains("保存失败：盘满了"), "出错的照写");
    // Esc 回选一家那一屏：上面没有连接成功那一句，状态行照写。
    settings.status = Some((listed.clone(), crate::settings::Tone::Good));
    press(&mut settings, KeyCode::Esc);
    assert!(matches!(phase(&settings), Phase::List));
    assert!(drawn(&settings).contains(&listed), "选一家那一屏照写");
}
