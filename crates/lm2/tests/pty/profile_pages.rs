//! 用户身份（2026-11-28）在伪终端里整条走一遍：开头的「用户身份」那一步（刚到、填了一半、写几行字的窗、跳过以后的下一步），
//! 填了的进系统提示的 `<user>` 那一块；配置界面的「提示词」页（空的、填了的、正在写「具体描述」）。中文、英文各一套样张
//! （`LITEMIYU_SHOTS`）。key 是假的。

use crate::replies::says;
use crate::support::{Session, served};

const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";

/// 配好了一家（指着 `base_url`），后面接上 `more`。
fn configured(base_url: &str, more: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n{more}"
    )
}

/// 起一个第一次运行的（开头没走完：记号在）、已经配好一家的，交回走到「已配置」那一屏的那一个。`english` 的系统语言是英文
/// （`LANG`，界面语言跟随系统）。
fn opened_at_model(base_url: &str, english: bool) -> (Session, Session) {
    let first = Session::launch(None, &[], &[]);
    first.wait_for("你喜欢的操作方式", "开头第一屏");
    let paths = crate::support::paths::Paths::under(first.data());
    std::fs::write(paths.config_file(), configured(base_url, "")).expect("写得进");
    first.press(ESC);
    assert!(first.wait_exit());
    let options = crate::support::Options {
        env: if english {
            vec![("LANG", "en_US.UTF-8")]
        } else {
            Vec::new()
        },
        ..crate::support::Options::default()
    };
    let again = first.another_with(&[], &options);
    again.wait_for(
        if english {
            "How do you like to move around?"
        } else {
            "你喜欢的操作方式"
        },
        "记号在：还在开头，第一步是操作方式",
    );
    again.press_enter();
    again.wait_for(
        if english {
            "Icons"
        } else {
            "你看到的是图标"
        },
        "图标",
    );
    again.press_enter();
    again.wait_for(
        if english {
            "Already set up: fake/m1"
        } else {
            "已配置：fake/m1"
        },
        "接模型",
    );
    again.press_enter();
    // AI 提示词那一步（2026-11-30）：不改，挪到「下一步」回车。
    again.wait_for(
        if english {
            "The prompt is the text given"
        } else {
            "提示词是每次对话开头交给 AI"
        },
        "AI 提示词",
    );
    again.press(DOWN);
    again.press_enter();
    (first, again)
}

/// 以 `said` 结尾的那一条用户消息（连前面带的几块）。
fn said_for(server: &crate::support::Served, said: &str) -> Option<String> {
    server.received().iter().find_map(|body| {
        let value: serde_json::Value = serde_json::from_slice(body).ok()?;
        let messages = value["messages"].as_array()?;
        messages
            .iter()
            .filter_map(|m| m["content"].as_str())
            .find(|c| c.ends_with(said))
            .map(str::to_owned)
    })
}

/// 带着 `said` 的对话请求的系统提示。
fn system_for(server: &crate::support::Served, said: &str) -> Option<String> {
    server.received().iter().find_map(|body| {
        let value: serde_json::Value = serde_json::from_slice(body).ok()?;
        let messages = value["messages"].as_array()?;
        messages
            .iter()
            .any(|m| m["content"].as_str().is_some_and(|c| c.ends_with(said)))
            .then(|| {
                messages[0]["content"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            })
    })
}

#[test]
fn the_opening_asks_for_the_profile_and_it_reaches_the_model() {
    let server = served(vec![says(&["在。"]); 4]);
    let (_first, session) = opened_at_model(&server.base_url, false);
    session.wait_for("AI 怎么认识你", "用户身份那一步");
    session.wait_for("跳过 →", "三格都空着写「跳过」");
    session.shot("opening-profile-arrive-zh");
    // 用户名称：一行字的编辑窗。
    session.press_enter();
    session.wait_for("Enter 保存", "编辑窗");
    session.type_text("小林 Lin😀");
    session.press_enter();
    session.wait_for("下一步 →", "填了一格以后写「下一步」");
    // 期望回复语言：选择窗，第二行「简体中文」。
    session.press(DOWN);
    session.press_enter();
    session.wait_for("其他…", "回复语言的选择窗");
    session.press(DOWN);
    session.press_enter();
    session.wait_for("简体中文", "选好了");
    session.shot("opening-profile-half-zh");
    // 具体描述：写几行字的窗，Enter 换行，Esc 写好。
    session.press(DOWN);
    session.press_enter();
    session.wait_for("Esc 完成", "写几行字的窗");
    session.type_text("写 Rust 的独立开发者");
    session.press_enter();
    session.type_text("喜欢先看结论");
    session.wait_for("喜欢先看结论", "第二行");
    session.shot("opening-profile-sheet-zh");
    session.press(ESC);
    session.wait_for(
        "写 Rust 的独立开发者 喜欢",
        "格子里一行写（换行写成空格，长的截掉）",
    );
    session.press(DOWN);
    session.press_enter();
    // 选择预设那一步（2026-11-30）：使用默认预设（本来就是全部功能，什么都不写）。
    session.wait_for("预设决定 AI 可以使用的功能", "选择预设那一步");
    session.press_enter();
    session.wait_for("按 Enter 开始对话", "完成那一屏");
    session.shot("opening-after-profile-zh");
    session.press_enter();
    session.wait_for(&session.work_shown(), "对话界面");
    session.type_text("你好");
    session.press_enter();
    session.wait_for("在。", "她回了");
    session.wait_until("请求到了", |_| system_for(&server, "你好").is_some());
    let system = system_for(&server, "你好").expect("刚等到");
    // 首次引导写好了那一句提示词（SY-2），系统提示就是它（SY-1）；用户身份那一块在头一句前面（本机、版本两行后面、环境那一行前面）。
    assert_eq!(system, lm2_core::prompt::own::STARTER);
    let said = said_for(&server, "你好").expect("刚等到");
    assert!(
        said.contains(
            ".\n<user>\nname: 小林 Lin😀\nabout: 写 Rust 的独立开发者\n喜欢先看结论\npreferred_reply_language: 简体中文\n</user>\n<env "
        ),
        "{said}"
    );
    // 配置界面的「提示词」页：四页里的第四页。
    session.type_text("/config");
    session.wait_for("/config", "打的命令");
    session.press_enter();
    session.wait_for("Enter 进入", "主菜单");
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("◉ 提示词", "提示词页");
    session.wait_for("用户提示词", "两组");
    session.shot("settings-prompts-filled-zh");
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("Esc 完成", "写几行字的窗");
    session.shot("settings-prompts-editing-zh");
    session.press(ESC);
}

#[test]
fn in_english_the_profile_step_can_be_skipped_and_the_prompts_page_is_empty() {
    let server = served(vec![says(&["ok"]); 2]);
    let (_first, session) = opened_at_model(&server.base_url, true);
    session.wait_for("How the AI knows you", "profile step");
    session.wait_for("Skip →", "all empty: skip");
    session.shot("opening-profile-arrive-en");
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    // 选择预设那一步（2026-11-30）：使用默认预设（本来就是全部功能，什么都不写）。
    session.wait_for(
        "A preset decides which features the AI can use",
        "选择预设那一步",
    );
    session.press_enter();
    session.wait_for("Press Enter to start chatting", "done");
    session.shot("opening-after-profile-en");
    session.press_enter();
    session.wait_for(&session.work_shown(), "chat");
    let paths = crate::support::paths::Paths::under(session.data());
    let config = std::fs::read_to_string(paths.config_file()).unwrap_or_default();
    assert!(
        !config.contains("profile"),
        "skipping writes nothing: {config}"
    );
    session.type_text("hi");
    session.press_enter();
    session.wait_for("ok", "reply");
    session.wait_until("request", |_| system_for(&server, "hi").is_some());
    let system = system_for(&server, "hi").expect("just waited");
    assert!(!system.contains("<user>"), "{system}");
    session.type_text("/config");
    session.wait_for("/config", "typed");
    session.press_enter();
    session.wait_for("Enter open", "menu");
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("User prompt", "prompts page");
    session.shot("settings-prompts-empty-en");
    // 写一格（全角、半角、表情混着），再截一屏。
    session.press(DOWN);
    session.press_enter();
    session.type_text("Alex 小林😀");
    session.press_enter();
    session.wait_for("Alex 小林😀", "saved");
    session.press(DOWN);
    session.press(DOWN);
    session.press_enter();
    session.type_text("Indie dev, 独立开发");
    session.wait_for("Indie dev", "typing");
    session.shot("settings-prompts-editing-en");
    session.press(ESC);
    session.wait_for("Indie dev, 独立开发", "written");
    session.shot("settings-prompts-filled-en");
}
