//! 首次引导的「选择预设」那一步和各步的说明（2026-11-30）在伪终端里整条走一遍：用户身份后面是选择预设，说明照项目主人写的那两句；
//! 「新建自定义预设」开填名字的窗、再开这个预设的窗，关窗以后它成了默认预设，完成那一屏写它的名字；重走开头时默认预设不是全部
//! 功能的，第一行「保留现在的默认预设」写着它的名字，回车不改。整条引导里每一帧都没有「以后可以在…修改」「可以不填」这类话。
//! 样张照 `LITEMIYU_SHOTS` 存。key 是假的。

use crate::support::{Options, Session};

const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";

/// 配好了一家（假地址，这几条不说话），后面接上 `more`。
fn configured(more: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n{more}"
    )
}

/// 首次引导里不该出现的话（项目主人 2026-11-30：「以后可以在设置里修改」是废话；「可以不填」一律写成「可以跳过」）。
const NOT_SAID: [&str; 6] = [
    "以后可以",
    "可以不填",
    "都可以不填",
    "可以不改",
    "can change",
    "optional",
];

/// 第一次运行（开头没走完：记号在）、配置写成 `config`，从头走到选择预设那一步；`english` 的系统语言是英文（`LANG`，界面语言
/// 跟随系统）。
fn opened_at_preset(config: &str, english: bool) -> (Session, Session) {
    let first = Session::launch(None, &[], &[]);
    first.wait_for("你喜欢的操作方式", "开头第一屏");
    let paths = crate::support::paths::Paths::under(first.data());
    std::fs::write(paths.config_file(), config).expect("写得进");
    first.press(ESC);
    assert!(first.wait_exit());
    let options = Options {
        env: if english {
            vec![("LANG", "en_US.UTF-8")]
        } else {
            Vec::new()
        },
        ..Options::default()
    };
    let again = first.another_with(&[], &options);
    let say = |zh: &'static str, en: &'static str| if english { en } else { zh };
    again.wait_for(
        say("你喜欢的操作方式", "How do you like to move around?"),
        "记号在：还在开头，第一步是操作方式",
    );
    again.press_enter();
    again.wait_for(say("你看到的是图标", "Do you see icons"), "图标");
    again.press_enter();
    again.wait_for(say("已配置：fake/m1", "Already set up: fake/m1"), "接模型");
    again.press_enter();
    again.wait_for(
        say(
            "提示词是每次对话开头交给 AI",
            "The prompt is the text given",
        ),
        "AI 提示词",
    );
    again.press(DOWN);
    again.press_enter();
    again.wait_for(
        say("用户身份告诉 AI 你是谁", "Your profile tells the AI"),
        "用户身份",
    );
    for _ in 0..3 {
        again.press(DOWN);
    }
    again.press_enter();
    again.wait_for(
        say(
            "预设决定 AI 可以使用的功能",
            "A preset decides which features",
        ),
        "选择预设",
    );
    (first, again)
}

/// 从开头第一屏到现在画过的每一帧都没有 [`NOT_SAID`] 里的话。
fn nothing_needless(session: &Session) {
    for frame in session.frames_since(0) {
        for word in NOT_SAID {
            assert!(!frame.contains(word), "引导里不写「{word}」：\n{frame}");
        }
    }
}

#[test]
fn a_new_preset_made_in_the_opening_becomes_the_default() {
    let (_first, session) = opened_at_preset(&configured(""), false);
    // 说明比内容那一栏宽，折成两行：去掉每行两头的空白接起来看。
    session.wait_until("项目主人写的说明", |s| {
        let joined: String = s.screen().lines().map(str::trim).collect();
        joined.contains(
            "预设决定 AI 可以使用的功能，默认预设开启了全部功能。可以新建或编辑预设以专门应对不同的需求。",
        )
    });
    session.wait_for("使用默认预设", "第一项");
    session.wait_for("新建自定义预设", "第二项");
    assert!(
        !session.screen().contains("保留现在的默认预设"),
        "第一次运行没有「保留」"
    );
    session.shot("opening-preset-arrive-zh");
    // 空格看全部功能开了哪些（只看），空格关。CT-3 起列表里没有 shell（不单独开关），照第一项 `view`（CT-9b 起叫「多模态」）认。
    session.press(b" ");
    session.wait_for("[*] 多模态", "只看的预设窗");
    session.press(b" ");
    session.wait_until("关了", |s| !s.screen().contains("[*] 多模态"));
    session.press(DOWN);
    session.press_enter();
    session.wait_for("Enter 保存", "填名字的窗");
    // 先取消：回到这一步。
    session.press(ESC);
    session.wait_until("回到这一步", |s| !s.screen().contains("Enter 保存"));
    session.wait_for("新建自定义预设", "还在这一步");
    session.press_enter();
    session.wait_for("Enter 保存", "再开填名字的窗");
    session.type_text("只读😀");
    session.press_enter();
    session.wait_for("[*] 多模态", "建好就开它的窗");
    session.shot("opening-preset-form-zh");
    session.press(ESC);
    session.wait_for("按 Enter 开始对话", "关窗以后到完成那一屏");
    session.wait_for("预设 只读😀", "完成那一屏写默认预设");
    session.shot("opening-preset-done-zh");
    let paths = crate::support::paths::Paths::under(session.data());
    let config = std::fs::read_to_string(paths.config_file()).expect("有配置");
    assert!(config.contains("default = \"只读😀\""), "{config}");
    nothing_needless(&session);
}

#[test]
fn a_second_run_keeps_the_default_preset_it_already_has() {
    let more = "[sessions]\ndefault = \"web\"\n\n[presets.web]\nunlisted = \"off\"\n\n[presets.web.features]\nshell = true\n";
    let (_first, session) = opened_at_preset(&configured(more), false);
    session.wait_for("保留现在的默认预设  web", "第一行写着现在的默认预设");
    session.shot("opening-preset-keep-zh");
    session.press_enter();
    session.wait_for("预设 web", "完成那一屏写原来的默认预设");
    let paths = crate::support::paths::Paths::under(session.data());
    let config = std::fs::read_to_string(paths.config_file()).expect("有配置");
    assert!(config.contains("default = \"web\""), "没改：{config}");
    nothing_needless(&session);
}

#[test]
fn in_english_the_preset_step_uses_the_default_preset() {
    let (_first, session) = opened_at_preset(&configured(""), true);
    session.wait_for("Use the default preset", "first option");
    session.wait_for("Create a custom preset", "second option");
    session.shot("opening-preset-arrive-en");
    session.press_enter();
    session.wait_for("Press Enter to start chatting", "done");
    session.wait_for("Preset All features", "the summary names the preset");
    let paths = crate::support::paths::Paths::under(session.data());
    let config = std::fs::read_to_string(paths.config_file()).expect("has a config");
    assert!(!config.contains("[sessions]"), "nothing written: {config}");
    nothing_needless(&session);
}
