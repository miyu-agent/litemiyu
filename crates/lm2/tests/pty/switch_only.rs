//! `/model`、`/effort` 的框照 `/preset` 的规矩（PK-1，2026-12-05 项目主人：「回车是切换会话模型的同时切换默认模型，s 则是
//! 仅切换当前会话的，/effort 同理」）：回车换当前会话并设为默认，`Ctrl+S`（不能打字的框和 Vim 键位下没在搜索时 `s` 也行）只换
//! 当前会话；正在打搜索的字时 `s` 是字、`Ctrl+S` 照样是只切换；还没说过话时换的是接下来开的那个会话；应急模式里回车和只切换
//! 一样、提示行只写「Enter 切换」。换成了都不提示（2026-10-01 项目主人定）。数据在临时目录，供应商是本机的假服务器。

use std::ffi::OsString;

use lm2_testkit::Received;

use crate::replies::says;
use crate::support::paths::Paths;
use crate::support::{Session, served};

const CTRL_S: &[u8] = b"\x13";
const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";
const UP: &[u8] = b"\x1b[A";

/// 一家、三个模型：`m1`（默认的聊天模型，三档思考程度）、`m2`、中文带表情的 `深度😀`；`keys` 是按键模式。
fn config(base_url: &str, keys: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\n\n\
         [providers.fake.models.\"m2\"]\nwindow = 64000\n\n[providers.fake.models.\"深度😀\"]\nwindow = 32000\n\n\
         [models]\nchat = \"fake/m1\"\n\n[tui]\nkeys = \"{keys}\"\n"
    )
}

/// 配置文件现在的样子。
fn written(session: &Session) -> String {
    std::fs::read_to_string(Paths::under(session.data()).config_file()).expect("读得了")
}

/// 说 `text` 的那一次带工具的请求发给哪个模型。
fn model_of(requests: &[Received], text: &str) -> String {
    let body = requests
        .iter()
        .rev()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .find(|body| body.contains(text) && body.contains("\"tools\""))
        .unwrap_or_else(|| panic!("没有说「{text}」的那次请求"));
    let json: serde_json::Value = serde_json::from_str(&body).expect("请求体是 JSON");
    json["model"].as_str().unwrap_or_default().to_string()
}

fn say(session: &Session, text: &str, reply: &str) {
    session.type_text(text);
    session.press_enter();
    session.wait_done(reply, reply);
}

/// 开 `/model`，等它列全三个。
fn open_models(session: &Session, hint: &str) {
    session.type_text("/model");
    session.press_enter();
    session.wait_for(hint, "提示行");
    session.wait_until("列出三个模型", |s| s.screen().contains("3 个"));
}

fn footer(session: &Session, name: &str) {
    // 底栏：还没说过话的在输入框下面一行开头（`m2 fake`）；说过话的在最下面几行里（工作区的路径里可能也有 `lm2`，不算）。
    let at = format!("{name} ");
    session.wait_until(&format!("底栏写成 {name}"), |s| {
        let screen = s.screen();
        screen.lines().any(|l| l.trim_start().starts_with(&at))
            || screen
                .lines()
                .rev()
                .take(3)
                .any(|l| l.contains(name) && !l.contains("lm2"))
    });
}

/// `/effort` 的框里挪到第 `n` 行（第 0 行「默认」）：开框时停在现在用的那一档，先挪到顶。
fn row(session: &Session, n: usize) {
    for _ in 0..4 {
        session.press(UP);
    }
    for _ in 0..n {
        session.press(DOWN);
    }
}

#[test]
fn model_enter_sets_the_default_and_ctrl_s_switches_only_this_session() {
    let server = served(vec![says(&["一。"]), says(&["二。"]), says(&["三。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "arrows")), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, "头一句", "一。");
    // `Ctrl+S`：只换这个会话（中文带表情的名字），默认不动，不提示。
    open_models(
        &session,
        "↑/↓ 选择 · Enter 设默认 · Ctrl+S 只切换 · Esc 关闭",
    );
    session.type_text("深度");
    session.wait_until("筛成一个", |s| s.screen().contains("1 个"));
    session.press(CTRL_S);
    session.wait_until("窗关了", |s| !s.screen().contains("─ 模型"));
    footer(&session, "深度😀");
    say(&session, "第二句", "二。");
    assert_eq!(model_of(&server.requests(), "第二句"), "深度😀");
    assert!(
        written(&session).contains("chat = \"fake/m1\""),
        "默认没动：\n{}",
        written(&session)
    );
    // 回车：换这个会话，也设为默认。
    open_models(&session, "Enter 设默认");
    session.type_text("m2");
    session.wait_until("筛成一个", |s| s.screen().contains("1 个"));
    session.press_enter();
    session.wait_until("窗关了", |s| !s.screen().contains("─ 模型"));
    say(&session, "第三句", "三。");
    assert_eq!(model_of(&server.requests(), "第三句"), "m2");
    assert!(
        written(&session).contains("chat = \"fake/m2\""),
        "设成了默认：\n{}",
        written(&session)
    );
    let screen = session.screen();
    assert!(
        !screen.contains("已切换") && !screen.contains("默认没有保存"),
        "换成了不提示：\n{screen}"
    );
}

#[test]
fn before_the_first_words_ctrl_s_picks_the_model_of_the_session_about_to_start() {
    let server = served(vec![says(&["一。"]), says(&["新的。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "arrows")), &[], &[]);
    session.wait_for("❯", "输入框");
    open_models(&session, "Ctrl+S 只切换");
    session.type_text("m2");
    session.wait_until("筛成一个", |s| s.screen().contains("1 个"));
    session.press(CTRL_S);
    session.wait_until("窗关了", |s| !s.screen().contains("─ 模型"));
    footer(&session, "m2");
    say(&session, "头一句", "一。");
    assert_eq!(
        model_of(&server.requests(), "头一句"),
        "m2",
        "开会话照选的开"
    );
    assert!(written(&session).contains("chat = \"fake/m1\""), "默认没动");
    // 新会话照默认的。
    session.type_text("/new");
    session.press_enter();
    footer(&session, "m1");
    say(&session, "新会话的一句", "新的。");
    assert_eq!(model_of(&server.requests(), "新会话的一句"), "m1");
}

#[test]
fn with_vim_keys_s_switches_only_unless_typing_a_search_where_it_is_a_letter() {
    let server = served(vec![says(&["一。"]), says(&["二。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "vim")), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, "头一句", "一。");
    open_models(
        &session,
        "/ 搜索 · j/k 选择 · Enter 设默认 · s 只切换 · Esc 关闭",
    );
    // 搜索里 `s` 是字：筛不出来，框还开着。
    session.type_text("/s");
    session.wait_until("搜 s", |s| {
        s.screen().contains("0 个") || s.screen().contains("无匹配")
    });
    assert!(session.screen().contains("─ 模型"), "框还开着");
    session.press(ESC);
    session.wait_until("回到三个", |s| s.screen().contains("3 个"));
    // 不在搜索里：`j` 挪到 m2，`s` 只切换。
    session.type_text("j");
    session.type_text("s");
    session.wait_until("窗关了", |s| !s.screen().contains("─ 模型"));
    footer(&session, "m2");
    assert!(written(&session).contains("chat = \"fake/m1\""), "默认没动");
    // 搜索里 `Ctrl+S` 也是只切换（它不是字）。
    open_models(&session, "s 只切换");
    session.type_text("/深度");
    session.wait_until("筛成一个", |s| s.screen().contains("1 个"));
    session.press(CTRL_S);
    session.wait_until("窗关了", |s| !s.screen().contains("─ 模型"));
    footer(&session, "深度😀");
    say(&session, "第二句", "二。");
    assert_eq!(model_of(&server.requests(), "第二句"), "深度😀");
    assert!(written(&session).contains("chat = \"fake/m1\""), "默认没动");
}

#[test]
fn effort_enter_sets_the_models_default_and_s_or_ctrl_s_only_this_session() {
    let server = served(vec![says(&["一。"]), says(&["二。"])]);
    let session = Session::launch(Some(&config(&server.base_url, "arrows")), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, "头一句", "一。");
    let open = |session: &Session| {
        session.type_text("/effort");
        session.press_enter();
        session.wait_for("↑/↓ 选择 · Enter 设默认 · s 只切换 · Esc 关闭", "提示行");
        session.wait_for("high", "列出几档");
    };
    // `s`：只换这个会话（第 3 档 high），配置不动。
    open(&session);
    row(&session, 3);
    session.type_text("s");
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
    footer(&session, "high");
    assert!(
        !written(&session).contains("effort ="),
        "默认没动：\n{}",
        written(&session)
    );
    // `Ctrl+S` 同 `s`。
    open(&session);
    row(&session, 1);
    session.press(CTRL_S);
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
    footer(&session, "low");
    assert!(!written(&session).contains("effort ="));
    // 回车：换这个会话，也记成这个模型默认的思考程度。
    open(&session);
    row(&session, 2);
    session.press_enter();
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
    footer(&session, "medium");
    session.wait_until("写进配置", |s| {
        written(s).contains("effort = \"medium\"")
    });
    let text = written(&session);
    let table = text
        .find("[providers.fake.models.\"m1\"]")
        .expect("有 m1 那一节");
    let at = text.find("effort = \"medium\"").expect("写了");
    let next = text[table + 1..]
        .find("\n[")
        .map_or(text.len(), |n| table + 1 + n);
    assert!(table < at && at < next, "写在 m1 那一节里：\n{text}");
    say(&session, "第二句", "二。");
    // 「默认」上回车（CT-9c，2026-12-14 项目主人）：会话不再自己定，配置里给 m1 记的那一档也删掉。
    let before = written(&session);
    open(&session);
    row(&session, 0);
    session.press_enter();
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
    session.wait_until("配置里那一档删了", |s| {
        !written(s).contains("effort =")
    });
    assert_eq!(
        written(&session),
        before.replace("effort = \"medium\"\n", ""),
        "只删了那一行"
    );
    let screen = session.screen();
    assert!(!screen.contains("默认没有保存"), "{screen}");
}

#[test]
fn in_rescue_mode_enter_and_ctrl_s_both_switch_for_this_run_only() {
    let root = super::rescue::Root::new("switch-only");
    let one = served(vec![says(&["一号。"]), says(&["新会话。"])]);
    let data = root.at("data");
    let file = Paths::under(&data).config_file();
    std::fs::create_dir_all(file.parent().expect("有上层")).expect("建得了");
    std::fs::write(&file, config(&one.base_url, "arrows")).expect("写得进");
    root.freeze("data");
    let before = root.bytes();
    let env = vec![
        ("LITEMIYU_HOME".to_string(), OsString::from(&data)),
        ("HOME".to_string(), root.at("nohome").into()),
        ("LITEMIYU_TEST_KEY".to_string(), OsString::from("sk-test")),
    ];
    let session = super::rescue::launch(&root, env);
    session.wait_for("应急模式", "输入框上边框的标记");
    session.type_text("/model");
    session.press_enter();
    session.wait_for(
        "↑/↓ 选择 · Enter 切换 · Esc 关闭",
        "应急模式的提示行不写设默认",
    );
    session.type_text("m2");
    session.wait_until("筛出 m2", |s| s.screen().contains("m2"));
    session.press(CTRL_S);
    session.wait_until("窗关了", |s| !s.screen().contains("─ 模型"));
    footer(&session, "m2");
    say(&session, "头一句", "一号。");
    // 同回车：这一次运行里新开的会话也照它。
    session.type_text("/new");
    session.press_enter();
    footer(&session, "m2");
    say(&session, "新会话的一句", "新会话。");
    session.type_text("/effort");
    session.press_enter();
    session.wait_for(
        "↑/↓ 选择 · Enter 切换 · Esc 关闭",
        "思考程度的提示行也只写切换",
    );
    session.press(ESC);
    // 等框关了再按 Ctrl+D：紧跟着 Esc 的字节会被认成 Alt 加那个键。
    session.wait_until("框关了", |s| !s.screen().contains("─ 思考程度"));
    assert_eq!(root.bytes(), before, "一个字节没变");
    session.press(b"\x04");
    assert!(session.wait_exit(), "Ctrl+D 好好退出");
}

#[test]
fn effort_enter_default_applies_and_shows_in_new_session_while_s_does_not_leak() {
    let server = served(vec![says(&["一。"]), says(&["二。"]), says(&["三。"])]);
    let config = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"org/m-1.5\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\n\n\
         [models]\nchat = \"fake/org/m-1.5\"\n\n[tui]\nkeys = \"arrows\"\n",
        server.base_url
    );
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    let open = |session: &Session| {
        session.type_text("/effort");
        session.press_enter();
        session.wait_for("high", "列出几档");
    };
    let effort_shown = |session: &Session, level: &str| {
        let want = format!("org/m-1.5 fake · {level}");
        session.wait_until(&format!("底栏写成 {want}"), |s| {
            s.screen().contains(&want)
        });
    };
    // 还没说话时按 `s` 只切换当前会话（low），接着 `/new` 不该带进新会话。
    open(&session);
    row(&session, 1);
    session.type_text("s");
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
    effort_shown(&session, "low");
    session.type_text("/new");
    session.press_enter();
    say(&session, "第一句", "一。");
    let first_body = server
        .received()
        .into_iter()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .find(|b| b.contains("第一句"))
        .expect("第一句请求");
    assert!(
        !first_body.contains("\"reasoning_effort\":\"low\""),
        "还没说话时 s 选的不能带进 /new 后的新会话：{first_body}"
    );
    // 回车设为默认（high）。
    open(&session);
    row(&session, 3);
    session.press_enter();
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
    effort_shown(&session, "high");
    session.wait_until("写进配置", |s| written(s).contains("effort = \"high\""));
    // 再用 `s` 临时切到 low，然后用 `s` 切回「默认」（只这个会话，CT-9c 起回车会删掉配置里的那一档）：底栏应立刻回到默认 high。
    open(&session);
    row(&session, 1);
    session.type_text("s");
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
    effort_shown(&session, "low");
    open(&session);
    row(&session, 0);
    session.type_text("s");
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
    effort_shown(&session, "high");
    // 新建会话：说话前底栏就应显示默认 high，说话后请求带着 high 且底栏仍显示 high。
    session.type_text("/new");
    session.press_enter();
    effort_shown(&session, "high");
    say(&session, "新会话一句", "二。");
    effort_shown(&session, "high");
    let second_body = server
        .received()
        .into_iter()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .find(|b| b.contains("新会话一句"))
        .expect("新会话请求");
    assert!(
        second_body.contains("\"reasoning_effort\":\"high\""),
        "新会话请求应带上默认 high：{second_body}"
    );
}
