//! 还没说话就用 `/effort` 选了思考程度（帮手三十对着发行版查到的，这里是新写的、期望的字照发行版发出去的写）：头一句前面照
//! 开会话时的那一档先写模型那一行，记忆那几块后面再接一行换成的这一档；下一句不再带模型那一行。

use crate::replies::says;
use crate::support::{Session, served};

/// 一家、一个模型，有三档思考程度。
fn config(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\n\n[models]\nchat = \"fake/m1\"\n\n\
         [tui]\nkeys = \"arrows\"\n"
    )
}

/// 第 `n` 次请求里最后一条 user 的字。
fn last_user(bodies: &[Vec<u8>], n: usize) -> String {
    let json: serde_json::Value = serde_json::from_slice(&bodies[n]).expect("请求体是 JSON");
    let messages = json["messages"].as_array().expect("有 messages");
    let user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .expect("有 user");
    user["content"].as_str().unwrap_or_default().to_owned()
}

/// 环境那一行里的时间（`<env time="…"`）。
fn env_time(text: &str) -> Option<&str> {
    let at = text.find("<env time=\"")?;
    text[at + "<env time=\"".len()..].split('"').next()
}

/// 两句之间墙上的钟跨过十分钟一档的，下一句前面另带环境那一行（门禁里在整点红过，同 `switch_midturn.rs` 的做法）：时间真的
/// 换了档的那一行去掉再比；同一档里又带了的留着，断言照样红。
fn without_new_env(first: &str, mut next: String) -> String {
    let crossed = next.starts_with("<env time=\"") && env_time(&next) != env_time(first);
    if crossed && let Some(end) = next.find("/>") {
        let end = end + 2 + usize::from(next[end + 2..].starts_with('\n'));
        next.drain(..end);
    }
    next
}

#[test]
fn an_effort_picked_before_the_first_sentence_adds_a_second_model_line_to_it() {
    let server = served(vec![says(&["好的"]), says(&["又好了"])]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("/effort");
    session.press_enter();
    session.wait_for("high", "列出几档");
    for _ in 0..3 {
        session.press(b"\x1b[B");
    }
    // 只换这个会话（PK-1 以后回车还把它记成这个模型的默认，开会话时就是这一档，测不到「换成的那一档」）。
    session.type_text("s");
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
    session.type_text("想一想");
    session.press_enter();
    session.wait_for("好的", "答完");
    session.type_text("再想想");
    session.press_enter();
    session.wait_for("又好了", "第二句也答完");
    let bodies = server.received();
    let first = last_user(&bodies, 0);
    let opened = "<model provider=\"fake\" name=\"m1\" effort=\"default\"/>\n";
    let chosen = "<model provider=\"fake\" name=\"m1\" effort=\"high\"/>\n想一想";
    assert!(
        first.contains(opened) && first.ends_with(chosen),
        "头一句先写开会话时的那一档、最后接换成的这一档：{first}"
    );
    assert!(
        first.find(opened) < first.find("</memory>"),
        "开会话时的那一行在记忆那一块前面：{first}"
    );
    assert_eq!(
        without_new_env(&first, last_user(&bodies, 1)),
        "再想想",
        "下一句不再带模型那一行"
    );
}
