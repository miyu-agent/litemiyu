//! 在对话里开设置页删一家供应商（DP-1，2026-12-10 项目主人：删了一家以后指着它的默认模型还留着，「严重影响使用」）：问的窗说
//! 清谁在用它、删了会一并清空；删完状态行说清了哪几样；配置里指着它的默认对话模型、默认多模态模型一并清掉，指着别家的那一档
//! 不动；回到对话，还没开会话的底栏不再写那个模型，说话照「没有可用的模型」那一路说（不另造新的路）。正用着那一家的会话下一句
//! 也照这一路结束，`/new` 以后首页的底栏不留上一个会话的模型。

use crate::replies::says;
use crate::support::{Session, served};

const ESC: &[u8] = b"\x1b";

/// 两家：`fake` 只有模型分级的旗舰指着它，`other` 是默认对话模型和默认多模态模型。
fn config(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nadded = true\n\n\
         [providers.other]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.other.models.\"别家😀\"]\nadded = true\n\n\
         [models]\nchat = \"other/别家😀\"\nvision = \"other/别家😀\"\nflagship = \"fake/m1\"\n"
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

#[test]
fn deleting_a_provider_in_the_settings_clears_the_defaults_that_point_at_it() {
    let server = served(Vec::new());
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.wait_until("首页底栏写默认模型", |s| {
        footer(s).contains("别家😀")
    });
    session.type_text("/config");
    session.press_enter();
    session.wait_for("Enter 进入", "设置页的主菜单");
    session.wait_for("供应商、默认模型", "主菜单里那一项");
    session.type_text("jj");
    session.press_enter();
    session.wait_for(" 供应商  ·  默认模型", "进了供应商和模型");
    session.type_text("j");
    session.wait_for("┃ other", "选中 other");
    session.type_text("d");
    session.wait_for("删除供应商 other？", "先问");
    session.wait_for("正在使用", "说谁在用它");
    let asked = session.screen();
    session.type_text("h");
    session.press_enter();
    let file = crate::support::paths::Paths::under(session.data()).config_file();
    session.wait_until("这一家删掉了", |_| {
        std::fs::read_to_string(&file).is_ok_and(|text| !text.contains("providers.other"))
    });
    let text = std::fs::read_to_string(&file).expect("配置在");
    assert!(!text.contains("chat ="), "默认对话模型清掉：{text}");
    assert!(!text.contains("vision ="), "默认多模态模型清掉：{text}");
    assert!(
        text.contains("flagship = \"fake/m1\""),
        "指着别家的不动：{text}"
    );
    assert!(
        asked.contains("默认对话模型、默认多模态模型 正在使用，删除后将一并清空"),
        "问的时候说清删了会怎样：{asked}"
    );
    session.wait_for(
        "已删除，并已清空 默认对话模型、默认多模态模型",
        "删完说清连带清了什么",
    );
    session.press(ESC);
    session.wait_for("Enter 进入", "回主菜单");
    session.press(ESC);
    session.wait_until("回到对话", |s| {
        let screen = s.screen();
        screen.contains("❯") && !screen.contains("Enter 进入")
    });
    session.wait_until("底栏不再写删掉的模型", |s| {
        !footer(s).contains("别家😀")
    });
    session.type_text("在吗");
    session.press_enter();
    session.wait_for("没有可用的模型", "照没配模型那一路说");
    assert!(
        server.requests().iter().all(|r| r.method == "GET"),
        "只在后台列过模型，对话的请求一个都没发"
    );
}

#[test]
fn a_session_on_the_deleted_provider_ends_its_next_turn_and_new_leaves_the_footer_empty() {
    let server = served(vec![says(&["第一句的回答"])]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("你好");
    session.press_enter();
    session.wait_for("第一句的回答", "照 other 的模型答了");
    session.type_text("/config");
    session.press_enter();
    session.wait_for("Enter 进入", "设置页的主菜单");
    session.type_text("jj");
    session.press_enter();
    session.wait_for(" 供应商  ·  默认模型", "进了供应商和模型");
    session.type_text("j");
    session.wait_for("┃ other", "选中 other");
    session.type_text("d");
    session.wait_for("删除供应商 other？", "先问");
    session.type_text("h");
    session.press_enter();
    let file = crate::support::paths::Paths::under(session.data()).config_file();
    session.wait_until("这一家删掉了", |_| {
        std::fs::read_to_string(&file).is_ok_and(|text| !text.contains("providers.other"))
    });
    session.press(ESC);
    session.wait_for("Enter 进入", "回主菜单");
    session.press(ESC);
    session.wait_until("回到对话", |s| !s.screen().contains("Enter 进入"));
    session.type_text("再说一句");
    session.press_enter();
    session.wait_for(
        "没有可用的模型",
        "那一家没了、默认也清掉了：照没有可用的模型结束这一轮",
    );
    session.type_text("/new");
    session.press_enter();
    session.wait_until("首页的底栏不留上一个会话的模型", |s| {
        let line = footer(s);
        !line.contains("别家😀") && !s.screen().contains("第一句的回答")
    });
    let talks = server
        .requests()
        .iter()
        .filter(|r| r.method == "POST")
        .count();
    assert_eq!(talks, 1, "删了以后一个对话请求都没发");
}
