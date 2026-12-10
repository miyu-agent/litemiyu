//! 模型分级（MP-1）在 `/model` 里：三档永远排最前，中文界面写 `@旗舰`、`@普通`、`@轻量`，暗字写这一档填的模型，没填的写
//! 「未设置」、选不了（提示到哪里填）；在一档上回车，这个会话就用这一档（请求发给那一档填的模型、那一家），底栏只写 `@旗舰`，
//! 回答末尾那一行写真用的模型，默认对话模型记成 `@flagship`。会话选着的那一档被清掉以后，说话照「未设置模型」报，不换别的。

use lm2_testkit::Received;

use crate::replies::says;
use crate::support::{Session, served};

fn config(fake: &str, other: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{fake}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n\
         [providers.other]\ndriver = \"openai-chat\"\nbase_url = \"{other}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.other.models.\"big\"]\nwindow = 200000\n\n\
         [models]\nchat = \"fake/m1\"\nflagship = \"other/big\"\n\n[tui]\nkeys = \"arrows\"\n"
    )
}

fn model_of(requests: &[Received], text: &str) -> Option<String> {
    let body = requests
        .iter()
        .rev()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .find(|body| body.contains(text) && body.contains("\"tools\""))?;
    let json: serde_json::Value = serde_json::from_str(&body).expect("请求体是 JSON");
    Some(json["model"].as_str().unwrap_or_default().to_string())
}

#[test]
fn the_tiers_lead_the_model_list_and_a_filled_one_carries_the_session() {
    let fake = served(vec![says(&["甲的回答"])]);
    let other = served(vec![says(&["乙的回答"]), says(&["乙又答了"])]);
    let session = Session::launch(Some(&config(&fake.base_url, &other.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("/model");
    session.press_enter();
    session.wait_for("─ 模型", "窗开了");
    let screen = session.wait_for("未设置", "没填的那两档写着");
    let at = |what: &str| {
        screen
            .find(what)
            .unwrap_or_else(|| panic!("没有「{what}」：\n{screen}"))
    };
    assert!(
        at("@旗舰") < at("@普通") && at("@普通") < at("@轻量") && at("@轻量") < at("m1"),
        "三档排在最前：\n{screen}"
    );
    assert!(
        screen.contains("flagship · other/big"),
        "填了的写编号和模型：\n{screen}"
    );
    // 没填的选不了：提示到哪里填，窗还开着。
    // 个数只数模型，三档不算：筛到只剩一档时写「0 个」。
    session.type_text("普通");
    session.wait_until("筛成一档", |s| {
        s.screen().contains("0 个") && !s.screen().contains("flagship")
    });
    session.press_enter();
    session.wait_for("@普通 未设置模型", "不换，提示为什么");
    assert!(session.screen().contains("─ 模型"), "窗还开着");
    // 填了的：回车换过去。
    for _ in 0..2 {
        session.press(b"\x7f");
    }
    session.type_text("旗舰");
    session.wait_until("筛成一档", |s| {
        s.screen().contains("0 个") && !s.screen().contains("normal")
    });
    session.press_enter();
    session.wait_until("窗关了", |s| !s.screen().contains("─ 模型"));
    session.wait_until("底栏写 @旗舰", |s| s.screen().contains("@旗舰"));
    session.type_text("用旗舰说一句");
    session.press_enter();
    let screen = session.wait_done("乙的回答", "这一轮答完");
    assert_eq!(
        model_of(&other.requests(), "用旗舰说一句").as_deref(),
        Some("big"),
        "请求发给乙、写那一档的模型"
    );
    assert_eq!(model_of(&fake.requests(), "用旗舰说一句"), None, "甲没收到");
    assert!(
        screen.contains("other/big"),
        "回答末尾那一行写真用的模型：\n{screen}"
    );
    let footer: Vec<&str> = screen.lines().rev().take(3).collect();
    assert!(
        footer.iter().any(|l| l.contains("@旗舰")) && !footer.iter().any(|l| l.contains("big")),
        "底栏只写那一档：\n{footer:?}"
    );
    let file = crate::support::paths::Paths::under(session.data()).config_file();
    let written = std::fs::read_to_string(&file).expect("读得到");
    assert!(
        written.contains("chat = \"@flagship\""),
        "默认记成那一档：\n{written}"
    );
    // 清掉那一档：会话不换别的模型，说话照「未设置模型」报。
    std::fs::write(&file, written.replace("flagship = \"other/big\"\n", "")).expect("写得进");
    session.type_text("/exit");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let again = session.another(&[]);
    again.wait_for("❯", "输入框");
    again.type_text("清掉以后说一句");
    again.press_enter();
    again.wait_for("@旗舰 未设置模型", "照那一档没填报");
    assert_eq!(
        model_of(&fake.requests(), "清掉以后说一句"),
        None,
        "不悄悄换成别的模型"
    );
}
