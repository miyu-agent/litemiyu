//! CT-9c（2026-12-14 项目主人）：`/effort` 第一行改名「默认」（英文 `Default`），意思是供应商自己的默认。在这一行上回车：
//! 这个会话不再自己定，配置里给这个模型记的那一档（`providers.<id>.models.<model>.effort`）也删掉，别的字节不动，之后的请求
//! 不带思考程度；`s` 只让这个会话回到默认，配置一个字节不动。模型分级的一档（`@normal`）删的是它填的那个模型的那一项。
//! 原来回车设过一档以后再也回不到「不指定」，只能手改配置。数据在临时目录，供应商是本机的假服务器。

use crate::replies::says;
use crate::support::paths::Paths;
use crate::support::{Session, served};

const DOWN: &[u8] = b"\x1b[B";
const UP: &[u8] = b"\x1b[A";

/// 一家、模型 `m1`（三档思考程度，配置里记着 `high`），另带一个中文表情名字的模型、一行注释（删的时候都不能动）。`chat` 是
/// 默认的聊天模型那一行，`language` 是界面语言。
fn config(base_url: &str, chat: &str, language: &str) -> String {
    format!(
        "# 我的配置😀\r\n[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\neffort = \"high\"\n\
         name = \"一号🙂\"\n\n[providers.fake.models.\"深度😀\"]\nwindow = 32000\n\n\
         [models]\n{chat}\n\n[ui]\nlanguage = \"{language}\"\n\n[tui]\nkeys = \"arrows\"\n"
    )
}

/// 配置文件现在的样子。
fn written(session: &Session) -> String {
    std::fs::read_to_string(Paths::under(session.data()).config_file()).expect("读得了")
}

fn say(session: &Session, text: &str, reply: &str) {
    session.type_text(text);
    session.press_enter();
    session.wait_done(reply, reply);
}

/// 说 `text` 的那一次请求的请求体。
fn body_of(bodies: &[Vec<u8>], text: &str) -> String {
    bodies
        .iter()
        .rev()
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .find(|b| b.contains(text))
        .unwrap_or_else(|| panic!("没有说「{text}」的那次请求"))
}

/// 开 `/effort`，等它列出几档，挪到第 `n` 行（第 0 行「默认」）。
///
/// 列出来了看框的标题：模型列表载完以前标题只写「思考程度」、框里写「正在加载模型…」，载完了标题带上模型的名字。不能等
/// `high` 这个字：底栏本来就写着「m1 fake · high」，一开框就算等到了，慢的机器上按键、断言都落在载完以前。
fn open_at(session: &Session, n: usize) {
    session.type_text("/effort");
    session.press_enter();
    session.wait_until("列出几档", |s| {
        let screen = s.screen();
        screen.contains("─ 思考程度 · ") || screen.contains("─ Thinking effort · ")
    });
    for _ in 0..4 {
        session.press(UP);
    }
    for _ in 0..n {
        session.press(DOWN);
    }
}

/// 开 `/status` 看思考程度那一格写没写 `high`，再关上。
fn status_has(session: &Session, high: bool) {
    session.type_text("/status");
    session.press_enter();
    let screen = session.wait_for("会话 ID", "状态框");
    assert_eq!(screen.contains("思考 high"), high, "{screen}");
    session.press(b"\x1b");
    session.wait_until("Esc 关", |s| !s.screen().contains("会话 ID"));
}

fn closed(session: &Session) {
    session.wait_until("窗关了", |s| {
        let screen = s.screen();
        !screen.contains("─ 思考程度") && !screen.contains("─ Thinking effort")
    });
}

#[test]
fn enter_on_default_removes_the_models_level_and_requests_carry_none() {
    let server = served(vec![says(&["一。"]), says(&["二。"]), says(&["三。"])]);
    let text = config(&server.base_url, "chat = \"fake/m1\"", "zh");
    let session = Session::launch(Some(&text), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, "头一句", "一。");
    let first = body_of(&server.received(), "头一句");
    assert!(
        first.contains("\"reasoning_effort\":\"high\""),
        "配置里记着 high：{first}"
    );
    // `/status` 这时写着配置的那一档。
    status_has(&session, true);
    // 第一行叫「默认」，现在跟着它（会话没自己定）。
    open_at(&session, 0);
    let screen = session.screen();
    assert!(screen.contains("● 默认"), "{screen}");
    assert!(!screen.contains("继承默认设置"), "{screen}");
    session.press_enter();
    closed(&session);
    session.wait_until("配置里那一档删了", |s| {
        !written(s).contains("effort =")
    });
    assert_eq!(
        written(&session),
        text.replace("effort = \"high\"\n", ""),
        "只删了那一行，别的字节不动"
    );
    say(&session, "第二句", "二。");
    let second = body_of(&server.received(), "第二句");
    assert!(
        !second.contains("reasoning_effort"),
        "请求里不带思考程度：{second}"
    );
    // 底栏不写一档（同不带 effort 时），`/status` 也不写。
    session.wait_until("底栏不写思考程度", |s| {
        let screen = s.screen();
        let footer: Vec<&str> = screen.lines().rev().take(3).collect();
        footer.iter().any(|l| l.contains("fake")) && !footer.iter().any(|l| l.contains("· high"))
    });
    status_has(&session, false);
    // 新会话照新配置：也不带。
    session.type_text("/new");
    session.press_enter();
    say(&session, "新会话一句", "三。");
    let third = body_of(&server.received(), "新会话一句");
    assert!(!third.contains("reasoning_effort"), "{third}");
}

#[test]
fn s_on_default_only_leaves_this_session_and_never_touches_the_config() {
    let server = served(vec![says(&["one."]), says(&["two."])]);
    let text = config(&server.base_url, "chat = \"fake/m1\"", "en");
    let session = Session::launch(Some(&text), &[], &[]);
    session.wait_for("❯", "输入框");
    // `s` 选 low，只这个会话。
    open_at(&session, 1);
    session.type_text("s");
    closed(&session);
    say(&session, "first", "one.");
    assert!(body_of(&server.received(), "first").contains("\"reasoning_effort\":\"low\""));
    // 再 `s` 选「Default」：会话回到跟着配置的 high，配置一个字节不动。
    open_at(&session, 0);
    let screen = session.screen();
    assert!(screen.contains("  Default"), "英文的第一行：{screen}");
    assert!(!screen.contains("Inherit default"), "{screen}");
    session.type_text("s");
    closed(&session);
    say(&session, "second", "two.");
    let second = body_of(&server.received(), "second");
    assert!(
        second.contains("\"reasoning_effort\":\"high\""),
        "回到配置的 high：{second}"
    );
    assert_eq!(written(&session), text, "配置一个字节不动");
}

#[test]
fn a_tier_clears_the_level_of_the_model_it_points_at() {
    let server = served(vec![says(&["一。"]), says(&["二。"])]);
    let text = config(
        &server.base_url,
        "chat = \"@normal\"\nnormal = \"fake/m1\"",
        "zh",
    );
    let session = Session::launch(Some(&text), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, "头一句", "一。");
    assert!(body_of(&server.received(), "头一句").contains("\"reasoning_effort\":\"high\""));
    open_at(&session, 0);
    session.press_enter();
    closed(&session);
    session.wait_until("m1 那一档删了", |s| !written(s).contains("effort ="));
    assert_eq!(
        written(&session),
        text.replace("effort = \"high\"\n", ""),
        "删的是 @normal 填的 m1 那一项，别的不动"
    );
    say(&session, "第二句", "二。");
    let second = body_of(&server.received(), "第二句");
    assert!(!second.contains("reasoning_effort"), "{second}");
}
