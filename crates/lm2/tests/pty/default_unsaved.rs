//! 回车「切换并设为默认」时默认写不进配置（PK-1，第 3 条）：`/model`、`/effort`、`/preset` 当前会话照常换过去，说「已切换，但默认
//! 没有保存：{原因}」，原因是给人看的话；不先说「已设为默认」，也不说「无法继续运行」。写不进的做法：开起来以后把配置所在的目录
//! 改成只读（同家目录只读）。数据在临时目录，供应商是本机的假服务器。

use std::os::unix::fs::PermissionsExt;

use lm2_testkit::Received;

use crate::replies::says;
use crate::support::paths::Paths;
use crate::support::{Session, served};

/// 一家、两个模型（`m1` 默认，三档思考程度），方向键。
fn config(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\n\n\
         [providers.fake.models.\"模型😀\"]\nwindow = 64000\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\nkeys = \"arrows\"\n"
    )
}

/// 配置所在的目录改成只读；放下时改回可写（测试中途失败也改回，临时目录才删得掉）。
struct ReadOnly(std::path::PathBuf);

impl ReadOnly {
    fn config_dir(session: &Session) -> ReadOnly {
        let file = Paths::under(session.data()).config_file();
        let dir = file.parent().expect("有上层").to_path_buf();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("改得了权限");
        ReadOnly(dir)
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        if std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755)).is_err() {}
    }
}

fn written(session: &Session) -> String {
    std::fs::read_to_string(Paths::under(session.data()).config_file()).expect("读得了")
}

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

/// 说「已切换，但默认没有保存」，原因是给人看的「权限不足」；没有先说设成了、没有「无法继续运行」。
fn says_not_saved(session: &Session) {
    session.wait_until("说了默认没有保存", |s| {
        s.screen().contains("已切换，但默认没有保存")
    });
    let screen = session.screen();
    assert!(screen.contains("权限不足"), "原因是给人看的话：\n{screen}");
    assert!(
        !screen.contains("设为默认")
            && !screen.contains("无法继续运行")
            && !screen.contains("os error"),
        "{screen}"
    );
}

#[test]
fn model_enter_on_a_read_only_config_switches_and_says_the_default_was_not_saved() {
    let server = served(vec![says(&["一。"]), says(&["二。"])]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句");
    session.press_enter();
    session.wait_done("一。", "第一轮");
    let read_only = ReadOnly::config_dir(&session);
    session.type_text("/model");
    session.press_enter();
    session.wait_until("列出两个", |s| s.screen().contains("2 个"));
    session.type_text("模型");
    session.wait_until("筛成一个", |s| s.screen().contains("1 个"));
    session.press_enter();
    says_not_saved(&session);
    session.type_text("第二句");
    session.press_enter();
    session.wait_done("二。", "第二轮");
    assert_eq!(
        model_of(&server.requests(), "第二句"),
        "模型😀",
        "当前会话照常换了"
    );
    drop(read_only);
    assert!(
        written(&session).contains("chat = \"fake/m1\""),
        "默认没写进去"
    );
}

#[test]
fn effort_enter_on_a_read_only_config_switches_and_says_the_default_was_not_saved() {
    let server = served(vec![says(&["一。"])]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句");
    session.press_enter();
    session.wait_done("一。", "第一轮");
    let read_only = ReadOnly::config_dir(&session);
    session.type_text("/effort");
    session.press_enter();
    session.wait_for("high", "列出几档");
    for _ in 0..3 {
        session.press(b"\x1b[B");
    }
    session.press_enter();
    says_not_saved(&session);
    session.wait_until("底栏写成 high", |s| {
        s.screen().lines().rev().take(3).any(|l| l.contains("high"))
    });
    drop(read_only);
    assert!(!written(&session).contains("effort ="), "默认没写进去");
}

/// 这一条在改以前红：`/preset` 回车不等写完就说「已切换并设为默认」，写不成的另报「无法继续运行」。
#[test]
fn preset_enter_on_a_read_only_config_does_not_claim_the_default_was_set() {
    let server = served(vec![says(&["一。"])]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    let read_only = ReadOnly::config_dir(&session);
    session.type_text("/preset");
    session.press_enter();
    session.wait_for("无功能", "列出自带的两个");
    session.press(b"\x1b[B");
    session.press_enter();
    says_not_saved(&session);
    drop(read_only);
    assert!(!written(&session).contains("default"), "默认预设没写进去");
}
