//! 底栏写的思考程度和下一次请求真用的是同一档（2026-12-21 报的：默认模型 m1 是 medium，还没说话时用 `/model` 按 `s` 换到
//! 配置里记着 high 的 m2，底栏写成「m2 · medium」，说了一句才变成「m2 · high」）。换模型（`s`、`Ctrl+S`、回车）、换回
//! 「默认」那一档、`/new`、重开会话以后，底栏当场写下一次请求会用的那一档，不用等说一句。数据在临时目录，供应商是本机的假服务器。

use lm2_testkit::Received;

use crate::replies::says;
use crate::support::{Session, served};

const CTRL_S: &[u8] = b"\x13";
const DOWN: &[u8] = b"\x1b[B";
const UP: &[u8] = b"\x1b[A";

/// 一家、三个模型，各自在配置里记着默认的思考程度：`m1`（默认的聊天模型）medium，`m2` high，`m3` 只有 high、max 两档、
/// 记着 max（`m1` 的 low、medium 它都没有）。`keys` 是按键模式。
fn config(base_url: &str, keys: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\neffort = \"medium\"\n\n\
         [providers.fake.models.\"m2\"]\nwindow = 64000\nreasoning = [\"low\", \"medium\", \"high\"]\neffort = \"high\"\n\n\
         [providers.fake.models.\"m3\"]\nwindow = 32000\nreasoning = [\"high\", \"max\"]\neffort = \"max\"\n\n\
         [models]\nchat = \"fake/m1\"\n\n[tui]\nkeys = \"{keys}\"\n"
    )
}

/// 底栏那一行：输入框下边框（`╰`）下面那一行。
fn footer(session: &Session) -> String {
    let screen = session.screen();
    let lines: Vec<&str> = screen.lines().collect();
    lines
        .iter()
        .rposition(|l| l.contains('╰'))
        .and_then(|at| lines.get(at + 1))
        .map(|l| (*l).to_string())
        .unwrap_or_default()
}

/// 等底栏写成「`model` fake · `effort`」。
fn shows(session: &Session, model: &str, effort: &str) {
    let want = format!("{model} fake · {effort}");
    session.wait_until(&format!("底栏写成「{want}」"), |s| {
        footer(s).trim_start().starts_with(&want)
    });
}

/// 说 `text` 的那一次带工具的请求：发给哪个模型、带的思考程度。
fn sent(requests: &[Received], text: &str) -> (String, String) {
    let body = requests
        .iter()
        .rev()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .find(|body| body.contains(text) && body.contains("\"tools\""))
        .unwrap_or_else(|| panic!("没有说「{text}」的那次请求"));
    let json: serde_json::Value = serde_json::from_str(&body).expect("请求体是 JSON");
    let field = |name: &str| json[name].as_str().unwrap_or_default().to_string();
    (field("model"), field("reasoning_effort"))
}

fn say(session: &Session, text: &str, reply: &str) {
    session.type_text(text);
    session.press_enter();
    session.wait_done(reply, reply);
}

/// 方向键模式下开 `/model`、搜 `name`（只剩一个）、按 `key`（回车设默认，`Ctrl+S` 只切换），等框关上。
fn pick_model(session: &Session, name: &str, key: &[u8]) {
    session.type_text("/model");
    session.press_enter();
    session.wait_until("列出三个模型", |s| s.screen().contains("3 个"));
    session.type_text(name);
    session.wait_until("筛成一个", |s| s.screen().contains("1 个"));
    session.press(key);
    session.wait_until("模型的框关了", |s| !s.screen().contains("─ 模型"));
}

/// 开 `/effort`，挪到第 `n` 行（第 0 行「默认」），按 `s` 只换这个会话，等框关上。
fn pick_effort(session: &Session, n: usize) {
    session.type_text("/effort");
    session.press_enter();
    // 列出来了看框的标题带上了模型的名字（底栏本来就写着档位，不能等档位的字）。
    session.wait_until("列出几档", |s| s.screen().contains("─ 思考程度 · "));
    for _ in 0..4 {
        session.press(UP);
    }
    for _ in 0..n {
        session.press(DOWN);
    }
    session.type_text("s");
    session.wait_until("思考程度的框关了", |s| {
        !s.screen().contains("─ 思考程度")
    });
}

/// 报上来的那一条：还没说话，Vim 键位下 `/model` 里按 `s` 换到 m2，底栏当场写 m2 记着的 high；说一句照 high 发。
#[test]
fn s_before_the_first_words_shows_the_effort_the_picked_model_will_use() {
    let server = served(vec![says(&["一。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "vim")), &[], &[]);
    session.wait_for("❯", "输入框");
    shows(&session, "m1", "medium");
    session.type_text("/model");
    session.press_enter();
    session.wait_for("s 只切换", "提示行");
    session.wait_until("列出三个模型", |s| s.screen().contains("3 个"));
    session.type_text("j");
    session.type_text("s");
    session.wait_until("模型的框关了", |s| !s.screen().contains("─ 模型"));
    shows(&session, "m2", "high");
    say(&session, "头一句", "一。");
    assert_eq!(
        sent(&server.requests(), "头一句"),
        ("m2".to_string(), "high".to_string()),
        "底栏写的就是发出去的"
    );
    shows(&session, "m2", "high");
}

/// 回车（同时设为默认）那条路：还没说话时换到 m2，底栏当场写 high；`/new` 以后照新的默认 m2 写，还是 high。
#[test]
fn enter_before_the_first_words_shows_the_new_defaults_effort_and_new_keeps_it() {
    let server = served(vec![says(&["一。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "arrows")), &[], &[]);
    session.wait_for("❯", "输入框");
    shows(&session, "m1", "medium");
    pick_model(&session, "m2", b"\r");
    shows(&session, "m2", "high");
    session.type_text("/new");
    session.press_enter();
    session.wait_until("回到首页", |s| !s.screen().contains("/new"));
    shows(&session, "m2", "high");
    say(&session, "头一句", "一。");
    assert_eq!(
        sent(&server.requests(), "头一句"),
        ("m2".to_string(), "high".to_string())
    );
}

/// 说过话的会话里换模型：`Ctrl+S` 换到 m2 当场写 high；回车换到 m3 当场写 max，`/new` 以后照新的默认 m3 写 max（原来
/// 换了默认的聊天模型以后这一档被清掉，`/new` 的底栏只写模型、不写档位）。
#[test]
fn in_a_running_session_the_footer_follows_the_model_and_new_shows_the_new_default() {
    let server = served(vec![says(&["一。"]), says(&["二。"]), says(&["三。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "arrows")), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, "头一句", "一。");
    shows(&session, "m1", "medium");
    pick_model(&session, "m2", CTRL_S);
    shows(&session, "m2", "high");
    say(&session, "第二句", "二。");
    assert_eq!(
        sent(&server.requests(), "第二句"),
        ("m2".to_string(), "high".to_string())
    );
    pick_model(&session, "m3", b"\r");
    shows(&session, "m3", "max");
    session.type_text("/new");
    session.press_enter();
    session.wait_until("回到首页", |s| !s.screen().contains("二。"));
    shows(&session, "m3", "max");
    say(&session, "第三句", "三。");
    assert_eq!(
        sent(&server.requests(), "第三句"),
        ("m3".to_string(), "max".to_string())
    );
}

/// 还没说话时先用 `/effort` 给会话定了 low，再换到没有 low 这一档的 m3：下一次请求照 m3 记着的 max 发，底栏当场写 max
/// （原来还写着 low）。
#[test]
fn a_session_effort_the_picked_model_lacks_is_not_shown_before_the_first_words() {
    let server = served(vec![says(&["一。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "arrows")), &[], &[]);
    session.wait_for("❯", "输入框");
    pick_effort(&session, 1);
    shows(&session, "m1", "low");
    pick_model(&session, "m3", CTRL_S);
    shows(&session, "m3", "max");
    say(&session, "头一句", "一。");
    assert_eq!(
        sent(&server.requests(), "头一句"),
        ("m3".to_string(), "max".to_string())
    );
}

/// 还没说话时只切换到 m2、给会话定了 low，再在 `/effort` 里换回「默认」：底栏还是 m2，写它记着的 high（原来退回去写
/// 默认的聊天模型 m1 和它的 medium，说一句才变回 m2）。
#[test]
fn back_to_the_default_effort_before_the_first_words_keeps_the_picked_model() {
    let server = served(vec![says(&["一。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "arrows")), &[], &[]);
    session.wait_for("❯", "输入框");
    pick_model(&session, "m2", CTRL_S);
    shows(&session, "m2", "high");
    pick_effort(&session, 1);
    shows(&session, "m2", "low");
    pick_effort(&session, 0);
    shows(&session, "m2", "high");
    say(&session, "头一句", "一。");
    assert_eq!(
        sent(&server.requests(), "头一句"),
        ("m2".to_string(), "high".to_string())
    );
}

/// 还没说话时只切换到 m2，再在 `/effort` 的「默认」那一行上回车（删掉配置里给 m2 记的 high）：下一次请求不带思考
/// 程度，底栏当场只写「m2 fake」、不写档位。
#[test]
fn deleting_the_picked_models_default_effort_before_the_first_words_clears_the_footer() {
    let server = served(vec![says(&["一。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "arrows")), &[], &[]);
    session.wait_for("❯", "输入框");
    pick_model(&session, "m2", CTRL_S);
    shows(&session, "m2", "high");
    session.type_text("/effort");
    session.press_enter();
    session.wait_until("列出几档", |s| s.screen().contains("─ 思考程度 · "));
    for _ in 0..4 {
        session.press(UP);
    }
    session.press_enter();
    session.wait_until("思考程度的框关了", |s| {
        !s.screen().contains("─ 思考程度")
    });
    session.wait_until("底栏只写「m2 fake」", |s| {
        footer(s).trim() == "m2 fake"
    });
    say(&session, "头一句", "一。");
    assert_eq!(
        sent(&server.requests(), "头一句"),
        ("m2".to_string(), String::new()),
        "不带思考程度"
    );
}

/// 重开会话：上一回给会话定过 low、又换回了「默认」的，重开以后底栏写配置的 medium（原来照日志补发时停在 low，说一句
/// 才变）；下一句照 medium 发。
#[test]
fn a_reopened_session_shows_the_effort_it_went_back_to() {
    let server = served(vec![says(&["一。"]), says(&["二。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "arrows")), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, "头一句", "一。");
    pick_effort(&session, 1);
    shows(&session, "m1", "low");
    pick_effort(&session, 0);
    shows(&session, "m1", "medium");
    session.type_text("/exit");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let again = session.another(&["-c"]);
    again.wait_for("一。", "重开以后补发了上一回的");
    shows(&again, "m1", "medium");
    say(&again, "第二句", "二。");
    assert_eq!(
        sent(&server.requests(), "第二句"),
        ("m1".to_string(), "medium".to_string())
    );
}

/// 重开会话：上一回给会话定了 low、又换到没有 low 的 m3 的，重开以后底栏写 m3 记着的 max（原来照日志补发时写成 low）；
/// 下一句照 max 发。
#[test]
fn a_reopened_session_does_not_show_an_effort_its_model_lacks() {
    let server = served(vec![says(&["一。"]), says(&["二。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "arrows")), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, "头一句", "一。");
    pick_effort(&session, 1);
    shows(&session, "m1", "low");
    pick_model(&session, "m3", CTRL_S);
    shows(&session, "m3", "max");
    session.type_text("/exit");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let again = session.another(&["-c"]);
    again.wait_for("一。", "重开以后补发了上一回的");
    shows(&again, "m3", "max");
    say(&again, "第二句", "二。");
    assert_eq!(
        sent(&server.requests(), "第二句"),
        ("m3".to_string(), "max".to_string())
    );
}
