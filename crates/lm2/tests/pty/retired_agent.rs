//! 「把别的 agent 当模型」去掉以后（RM-1，2026-12-05 项目主人定）：配置里还留着 `driver = "acp"` 的那一家，程序照常起来，别的
//! 供应商、别的配置照常用；第一句话以后的提示点名它，配置界面主菜单最下面写明为什么、怎么办，`/model` 里没有它；会话的模型正好
//! 是它的，`ask` 以 5 退出并说明白，不发请求。去掉了的确认时限 `permission.confirm.timeout` 照写错的配置项提示（不当退役的悄悄
//! 收下）。数据根、家目录都在临时目录里，模型是本机的假服务器。

use crate::cli::{Home, Input, json, serve};
use crate::replies::says;
use crate::support::{Options, Session, served};

/// 以前文档里那样写的一家（名字、命令里带中文和表情）。
const ACP: &str = "[providers.claude]\nname = \"Claude 🐚\"\ndriver = \"acp\"\ncommand = [\"npx\", \"代理😀\"]\n\
                   args = [\"--flag\"]\nenv = { PLAIN = \"字\" }\n\n[providers.claude.models.\"default\"]\n";

/// 本机的假服务器那一家（`fake/m1`）加上 [`ACP`] 那一家；默认模型是 `chat`，`more` 接在最后。
fn config(base_url: &str, chat: &str, more: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n{ACP}\n[models]\nchat = \"{chat}\"\n\n{more}"
    )
}

/// 去掉空白接起来（窄的窗口里折行；比的时候去掉空白接起来看）。
fn joined(screen: &str) -> String {
    screen.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 去掉了的确认时限、一项照常起作用的配置（用户身份的名字，进请求的 system）。
const MORE: &str = "[permission.confirm]\ntimeout = 60\n\n[profile]\nname = \"小林🐚\"\n";

#[test]
fn an_acp_provider_is_disabled_with_the_reason_and_the_rest_keeps_working() {
    let server = served(vec![says(&["在。🙂"])]);
    let text = config(&server.base_url, "fake/m1", MORE);
    // 宽一点：提示放不下时会截掉前面点名的字。
    let wide = Options {
        cols: Some(200),
        ..Options::default()
    };
    let session = Session::launch_with(Some(&text), &[], &[], &wide);
    session.wait_for("❯", "输入框");
    session.type_text("在吗");
    session.press_enter();
    session.wait_for("在。🙂", "别的供应商照常回答");
    session.wait_for(
        "以下内容无效，已忽略：配置项 providers.claude.driver、permission.confirm.timeout。详情请查看 /config",
        "提示点名停用的那一家和去掉了的确认时限",
    );
    let received = server.received();
    let first = String::from_utf8_lossy(&received[0]);
    assert!(first.contains("小林🐚"), "别的配置照常起作用：{first}");
    // `/model` 里没有它。
    session.type_text("/model");
    session.press_enter();
    let screen = session.wait_for("─ 模型", "模型列表");
    assert!(screen.contains("m1"), "{screen}");
    assert!(
        !screen.contains("Claude") && !screen.contains("claude"),
        "停用的那一家不列：\n{screen}"
    );
    drop(session);
    // 配置界面主菜单最下面：哪一项、为什么、怎么办。
    let settings = Session::launch_with(
        Some(&text),
        &[],
        &["config"],
        &Options {
            cols: Some(100),
            rows: Some(45),
            ..Options::default()
        },
    );
    settings.wait_for("● 配置", "主菜单");
    let listed = [
        "config.toml 中的配置项 providers.claude.driver 无效，已忽略（这个版本不再支持 driver = \"acp\"（把别的 agent 当作模型），\
         这个供应商已停用。请改用普通的供应商；如果想继续使用那个 agent，可以通过提供兼容接口的网关，把它作为普通供应商接入）",
        "config.toml 中的配置项 permission.confirm.timeout 无效，已忽略（没有这个配置项）",
    ];
    settings.wait_until("主菜单最下面两项都列出来", |s| {
        let all = joined(&s.screen());
        listed.iter().all(|line| all.contains(&joined(line)))
    });
    let screen = settings.screen();
    assert!(
        !screen.contains("command") && !screen.contains("providers.claude.args"),
        "这一家另有的几格不另列：\n{screen}"
    );
}

#[test]
fn ask_on_the_acp_provider_exits_5_and_says_why_without_a_request() {
    let server = serve(vec![]);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&config(&server.base_url, "claude/default", ""));
    let out = home.run(&["ask", "在吗😀"], Input::Null);
    assert_eq!(out.code, Some(5), "{out:?}");
    assert_eq!(out.stdout, "");
    assert!(
        out.stderr.contains(
            "没有可用的模型：供应商 \"claude\" 使用的 driver = \"acp\" 在这个版本中已不再支持：把别的 agent 当作模型的功能已移除，\
             这个供应商已停用。请改用普通的供应商；如果想继续使用那个 agent，可以通过提供兼容接口的网关，把它作为普通供应商接入"
        ),
        "{}",
        out.stderr
    );
    // `--format json`：分类照旧是 `no_model`，原话是英文的那一句（同别的用不上的模型）。
    let out = home.run(&["ask", "--format", "json", "在吗"], Input::Null);
    assert_eq!(out.code, Some(5), "{out:?}");
    let value = json(out.stdout.trim());
    assert_eq!(value["exit"], 5, "{value}");
    assert_eq!(value["reason"], "no_model", "{value}");
    assert!(
        value
            .to_string()
            .contains("which this version no longer supports"),
        "{value}"
    );
    assert!(server.talks().is_empty(), "不发请求");
    // 点名别的供应商的模型照常说。
    let other = serve(vec![
        crate::cli::stream(says(&["在。"])),
        crate::cli::stream(says(&["标题"])),
    ]);
    home.write_config(&config(&other.base_url, "claude/default", ""));
    let out = home.run(&["ask", "--model", "fake/m1", "在吗"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "在。\n");
}
