//! 第一次运行的开头（配置 六：照 Miyu 引导重写）：几步的先后、`Esc`、操作方式和图标写进配置、接模型那一步
//! （自定义的一家照填的试、选模型、排给写线程存、存完才往下走；试不通的「仍然保存」；点名模型的真发一句）、完成那一屏。
//! 假服务器全在本机（`127.0.0.1`），key 是假的。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use crate::term::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use lm2_core::setup::Paths;

use super::{Phase, Row, Slot, Step};
use crate::settings::{Outcome, Settings};

/// 一眼看得出是假的 key。
const FAKE: &str = "sk-FAKE-opening-0000-not-real";

/// 临时的数据目录，用完删掉。
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = crate::settings::test_root()
            .join(format!("litemiyu-opening-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn paths(&self) -> Paths {
        let paths = Paths::under(&self.0);
        std::fs::create_dir_all(&paths.config).unwrap();
        paths
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.0).is_err() {}
    }
}

/// 配好了一家、主对话的模型是它。
const CONFIGURED: &str = "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n[models]\nchat = \"fake/m1\"\n";

fn key(settings: &mut Settings, key: KeyEvent) -> Outcome {
    let outcome = settings.handle(&Event::Key(key));
    // 写盘在写线程里：按完等排着的写完，下面照盘上的查。
    settings.flush_writes();
    outcome
}

fn press(settings: &mut Settings, code: KeyCode) -> Outcome {
    key(settings, KeyEvent::new(code, KeyModifiers::NONE))
}

fn typed(settings: &mut Settings, text: &str) {
    for c in text.chars() {
        press(settings, KeyCode::Char(c));
    }
}

fn opened(scratch: &Scratch, config: Option<&str>) -> (Settings, Paths) {
    let paths = scratch.paths();
    // 界面语言钉成中文：不写的话是「跟随系统」，照跑测试那台机器的 `LANG` 定（2026-11-19 头一趟 CI 红在这）。
    let config = format!("{}\n[ui]\nlanguage = \"zh\"\n", config.unwrap_or_default());
    std::fs::write(paths.config_file(), config).unwrap();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.start_opening();
    (settings, paths)
}

fn step(settings: &Settings) -> Step {
    settings.opening.as_ref().unwrap().step
}

fn phase(settings: &Settings) -> &Phase {
    &settings.opening.as_ref().unwrap().model.phase
}

/// 起一个本机的假服务器：每个连接读完请求、照 `reply(请求头)` 回一份就关。交回 `http://…/v1`。
fn serve(reply: fn(&str) -> String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::Builder::new()
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    return;
                };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && matches!(stream.read(&mut byte), Ok(1)) {
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                if stream.write_all(reply(&head).as_bytes()).is_err() {}
            }
        })
        .expect("起得了线程");
    base
}

fn http(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// 等在试的那一家试完（最多十秒，照节拍收，同主循环）。
fn tested(settings: &mut Settings) {
    let until = Instant::now() + Duration::from_secs(10);
    while matches!(phase(settings), Phase::Testing(_)) {
        assert!(Instant::now() < until, "十秒没试完");
        settings.poll_probe();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 从第一步走到接模型那一步（两下回车：Vim、图标）。
fn to_model(settings: &mut Settings) {
    for _ in 0..2 {
        press(settings, KeyCode::Enter);
    }
    assert_eq!(step(settings), Step::Model);
}

/// 先后：操作方式、图标、模型、AI 提示词……完成（没有语言、配色方案两步，项目主人 2026-12-08）；第一步 `Esc` 退出，记号留着。
#[test]
fn the_steps_go_in_miyus_order_and_esc_on_the_first_quits_leaving_the_mark() {
    let scratch = Scratch::new("order");
    let (mut settings, paths) = opened(&scratch, None);
    let opening = settings.opening.as_ref().unwrap();
    assert_eq!(opening.step, Step::Keys, "第一步是操作方式");
    assert_eq!(opening.keys.selected, 1, "操作方式出厂停在 Vim");
    assert!(super::super::startup::opening_mark(&paths).exists());
    assert_eq!(press(&mut settings, KeyCode::Esc), Outcome::Quit);
    assert!(super::super::startup::opening_mark(&paths).exists());
}

/// 操作方式、图标照选的写；`Esc` 一步步回去，第一步再 `Esc` 退出。
#[test]
fn keys_and_icons_are_written_and_esc_walks_back() {
    let scratch = Scratch::new("keys");
    let (mut settings, paths) = opened(&scratch, None);
    assert_eq!(step(&settings), Step::Keys);
    press(&mut settings, KeyCode::Char('k'));
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Icons);
    press(&mut settings, KeyCode::Char('j'));
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Model);
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(config.contains("keys = \"arrows\""), "{config}");
    assert!(config.contains("icons = \"plain\""), "{config}");
    // Esc 一步步回去，回到第一步再 Esc 退出。
    press(&mut settings, KeyCode::Esc);
    assert_eq!(step(&settings), Step::Icons);
    press(&mut settings, KeyCode::Esc);
    assert_eq!(step(&settings), Step::Keys);
    assert_eq!(press(&mut settings, KeyCode::Esc), Outcome::Quit);
}

/// 开头不问界面语言、配色方案（项目主人 2026-12-08）：一路走完，配置里只多人选了的几项，`ui.language`、明暗、铺底色照旧不写
/// （语言跟随系统、配色跟随终端）。
#[test]
fn the_opening_writes_no_language_and_no_theme() {
    let scratch = Scratch::new("no-language-theme");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), CONFIGURED).unwrap();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.start_opening();
    to_model(&mut settings);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Prompt, "接模型后面是 AI 提示词");
    press(&mut settings, KeyCode::Esc);
    assert_eq!(step(&settings), Step::Model, "Esc 回接模型");
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(!config.contains("language"), "{config}");
    assert!(!config.contains("theme_"), "{config}");
}

/// 已经有主对话模型：「已配置：fake/m1」「使用」「更换」；使用到 AI 提示词，更换回选一家。
#[test]
fn a_configured_chat_model_asks_use_it_or_choose_another() {
    let scratch = Scratch::new("ready");
    let (mut settings, _paths) = opened(&scratch, Some(CONFIGURED));
    to_model(&mut settings);
    assert!(matches!(phase(&settings), Phase::Ready(true)));
    assert_eq!(
        settings.opening.as_ref().unwrap().model.chat.as_deref(),
        Some("fake/m1")
    );
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Prompt);
    press(&mut settings, KeyCode::Esc);
    assert_eq!(step(&settings), Step::Model);
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    assert!(matches!(phase(&settings), Phase::List));
    let rows = &settings.opening.as_ref().unwrap().model.rows;
    assert!(rows.contains(&Row::More) && rows.contains(&Row::Custom));
    press(&mut settings, KeyCode::Esc);
    assert!(
        matches!(phase(&settings), Phase::Ready(true)),
        "有主对话模型的 Esc 回「已配置」"
    );
}

/// 到「自定义…」填一家：选一家那一屏一直往下到底就是它（`Row::Custom`）。
fn custom_form(settings: &mut Settings, base: &str) {
    for _ in 0..40 {
        press(settings, KeyCode::Down);
    }
    press(settings, KeyCode::Enter);
    let Phase::Form(form) = phase(settings) else {
        panic!("{:?}", phase(settings));
    };
    assert_eq!(
        form.slots(),
        [
            Slot::Id,
            Slot::Name,
            Slot::Url,
            Slot::Driver,
            Slot::Key,
            Slot::Test
        ]
    );
    // ID 空着（照地址自动起）、显示名称空着；地址。
    press(settings, KeyCode::Down);
    press(settings, KeyCode::Down);
    press(settings, KeyCode::Enter);
    settings.handle(&Event::Paste(base.to_string()));
    press(settings, KeyCode::Enter);
    // 接口照出厂的 OpenAI 兼容；密钥。
    press(settings, KeyCode::Down);
    press(settings, KeyCode::Down);
    press(settings, KeyCode::Enter);
    typed(settings, FAKE);
    press(settings, KeyCode::Enter);
    press(settings, KeyCode::Down);
}

/// 自定义的一家：试的时候不写盘、key 只进请求头；列出模型选一个，排给写线程存（一家、key 进密钥文件、主对话的模型），存完才
/// 往下走；列到的模型名跟着存下。
#[test]
fn a_custom_provider_is_tested_before_anything_is_written_then_picked_and_saved() {
    let base = serve(|head| {
        assert!(head.contains(&format!("Bearer {FAKE}")), "key 进了请求头");
        http("200 OK", r#"{"data":[{"id":"m-a"},{"id":"m-b"}]}"#)
    });
    let scratch = Scratch::new("custom");
    let (mut settings, paths) = opened(&scratch, None);
    to_model(&mut settings);
    custom_form(&mut settings, &base);
    press(&mut settings, KeyCode::Enter);
    assert!(matches!(phase(&settings), Phase::Testing(_)), "在试");
    tested(&mut settings);
    assert!(
        !std::fs::read_to_string(paths.config_file()).is_ok_and(|c| c.contains("providers")),
        "试的时候不写盘"
    );
    let Phase::Models(models) = phase(&settings) else {
        panic!(
            "{:?} {:?}",
            phase(&settings),
            settings.opening.as_ref().unwrap().model.error
        );
    };
    assert_eq!(models.names, ["m-a", "m-b"]);
    assert_eq!(models.listed, 2);
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Prompt, "写完了往下走");
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(config.contains("[providers.local]"), "{config}");
    assert!(
        config.contains(&format!("base_url = \"{base}\"")),
        "{config}"
    );
    assert!(config.contains("key = { secret = \"local\" }"), "{config}");
    assert!(config.contains("chat = \"local/m-b\""), "{config}");
    assert!(!config.contains(FAKE), "明文不进配置");
    let secrets = std::fs::read_to_string(paths.secrets_file()).unwrap();
    assert!(secrets.contains(FAKE));
    let stored = crate::compat::providers::lists::stored(&paths);
    assert_eq!(
        stored.get("local").map(Vec::len),
        Some(2),
        "列到的模型名存下"
    );
    // AI 提示词那一步（2026-11-30）：不改，下一步。
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    // 用户身份那一步（2026-11-28）：跳过。
    assert_eq!(step(&settings), Step::Profile);
    for _ in 0..3 {
        press(&mut settings, KeyCode::Down);
    }
    press(&mut settings, KeyCode::Enter);
    // 选择预设那一步（2026-11-30）：使用默认预设（本来就是全部功能，什么都不写）。
    assert_eq!(step(&settings), Step::Preset);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Done);
    let opening = settings.opening.take().unwrap();
    assert_eq!(
        settings.opening_summary(&opening),
        "模型 local/m-b · 预设 全部功能"
    );
    settings.opening = Some(opening);
    assert_eq!(press(&mut settings, KeyCode::Enter), Outcome::Back);
    assert!(!super::super::startup::opening_mark(&paths).exists());
}

/// 试不通：红字「连接失败（获取模型列表）：…」，多一行「仍然保存」；没模型名的先要一个，填了照填的存。
#[test]
fn a_failed_test_says_why_and_save_anyway_asks_for_a_model_name() {
    let base = serve(|_| http("401 Unauthorized", r#"{"error":{"message":"bad key"}}"#));
    let scratch = Scratch::new("failed");
    let (mut settings, paths) = opened(&scratch, None);
    to_model(&mut settings);
    custom_form(&mut settings, &base);
    press(&mut settings, KeyCode::Enter);
    tested(&mut settings);
    let model = &settings.opening.as_ref().unwrap().model;
    assert_eq!(
        model.error.as_deref(),
        Some("连接失败（获取模型列表）：密钥无效或没有权限（HTTP 401）")
    );
    let Phase::Form(form) = &model.phase else {
        panic!("{:?}", model.phase);
    };
    assert!(form.slots().ends_with(&[Slot::Test, Slot::Anyway]));
    assert_eq!(form.slot(), Some(Slot::Key), "光标回到密钥");
    // 到「仍然保存」：没模型名的多一格模型名、黄字。
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    let model = &settings.opening.as_ref().unwrap().model;
    assert_eq!(model.warn.as_deref(), Some("请填写模型名后再保存"));
    let Phase::Form(form) = &model.phase else {
        panic!();
    };
    assert_eq!(form.slot(), Some(Slot::Model));
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "m-typed");
    press(&mut settings, KeyCode::Enter);
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Prompt);
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(config.contains("chat = \"local/m-typed\""), "{config}");
}

/// 列不出模型：多一格模型名（黄字）；填了再试，拿它真发一句（项目主人 2026-11-14），发不通的照原话说是发送请求没通。
#[test]
fn no_list_asks_for_a_model_name_and_the_named_model_is_really_sent_to() {
    let base = serve(|head| {
        if head.starts_with("GET") {
            http("404 Not Found", "{}")
        } else {
            http(
                "404 Not Found",
                r#"{"error":{"message":"model not found"}}"#,
            )
        }
    });
    let scratch = Scratch::new("named");
    let (mut settings, _paths) = opened(&scratch, None);
    to_model(&mut settings);
    custom_form(&mut settings, &base);
    press(&mut settings, KeyCode::Enter);
    tested(&mut settings);
    let model = &settings.opening.as_ref().unwrap().model;
    assert_eq!(
        model.warn.as_deref(),
        Some("未获取到模型列表，请填写模型名后重试")
    );
    let Phase::Form(form) = &model.phase else {
        panic!("{:?}", model.phase);
    };
    assert_eq!(form.slot(), Some(Slot::Model));
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "m-named");
    press(&mut settings, KeyCode::Enter);
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    tested(&mut settings);
    let model = &settings.opening.as_ref().unwrap().model;
    let error = model.error.clone().unwrap_or_default();
    assert!(error.starts_with("连接失败（发送请求）："), "{error}");
    assert!(error.contains("404"), "{error}");
}

mod later;
mod preset;
mod profile;
mod prompt;
mod shell;
