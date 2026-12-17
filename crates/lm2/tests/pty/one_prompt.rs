//! 提示词只有一份（2026-11-30 项目主人：「自始至终都在编辑同一个提示词」）在伪终端里整条走一遍：首次引导接模型后面的「AI 提示词」
//! 那一步，回车开写几行字的大窗（照 Miyu 的大编辑浮窗：多行、回车换行、长行折行、上下左右和行尾、粘贴、中文和表情的宽度），写好
//! 就存成以后生效的全文，发给模型的系统提示以它开头；配置界面「提示词」那一行回车看到的是同一份全文，`d` 恢复成内置的；窗口窄到
//! 40 列、矮到 10 行时这个窗照样能写。样张照 `LITEMIYU_SHOTS` 存。key 是假的。

use crate::replies::says;
use crate::support::{Options, Session, served};

const DOWN: &[u8] = b"\x1b[B";
const UP: &[u8] = b"\x1b[A";
const END: &[u8] = b"\x1b[F";
const LEFT: &[u8] = b"\x1b[D";
const ESC: &[u8] = b"\x1b";

/// 配好了一家（指着 `base_url`）。
fn configured(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n"
    )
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

/// 第一次运行、已经配好一家（开头没走完：记号在），走到「AI 提示词」那一步。
fn opened_at_prompt(base_url: &str) -> (Session, Session) {
    let first = Session::launch(None, &[], &[]);
    first.wait_for("你喜欢的操作方式", "开头第一屏");
    let paths = crate::support::paths::Paths::under(first.data());
    std::fs::write(paths.config_file(), configured(base_url)).expect("写得进");
    first.press(ESC);
    assert!(first.wait_exit());
    let again = first.another(&[]);
    again.wait_for("你喜欢的操作方式", "记号在：还在开头，第一步是操作方式");
    again.press_enter();
    again.wait_for("你看到的是图标", "图标");
    again.press_enter();
    again.wait_for("已配置：fake/m1", "接模型");
    again.press_enter();
    again.wait_for("提示词是每次对话开头交给 AI", "AI 提示词那一步");
    (first, again)
}

#[test]
fn the_opening_prompt_step_writes_the_one_prompt_in_the_big_window() {
    let server = served(vec![says(&["在。"]); 2]);
    let (_first, session) = opened_at_prompt(&server.base_url);
    // 首次引导开始时写上了那一句（SY-2，原来这里等的是内置的那一份「空（不添加任何内容）」）。
    session.wait_for("You are a helpful software engineer.", "写好的那一句");
    let paths = crate::support::paths::Paths::under(session.data());
    assert_eq!(
        std::fs::read_to_string(paths.config.join("prompt.md")).expect("开头就写了"),
        lm2_core::prompt::own::STARTER
    );
    session.wait_for("下一步 →", "不改的直接下一步");
    session.shot("opening-prompt-arrive-zh");
    session.press_enter();
    session.wait_for("Ctrl+G 外部编辑器", "写几行字的大窗");
    session.wait_for("You are a helpful software engineer.", "窗里是那一句");
    // 清空再写自己的（`Ctrl+U`）。
    session.press(b"\x15");
    session.wait_until("清空了", |s| {
        !s.screen().contains("helpful software engineer")
    });
    session.type_text("你是一个写 Rust 的助手。");
    session.press_enter();
    session.type_text("回答先给结论😀");
    session.wait_for("回答先给结论😀", "回车换行，第二行");
    // 上一行、行尾：接着写在第一行的末尾。
    session.press(UP);
    session.press(END);
    session.type_text("！");
    session.wait_for("你是一个写 Rust 的助手。！", "光标上下、行尾");
    session.press(DOWN);
    session.press(END);
    session.press(LEFT);
    session.type_text("和理由");
    session.wait_for("回答先给结论和理由😀", "光标左移（表情算一个字）");
    session.press(END);
    session.press_enter();
    // 一行比窗宽：折到下一行（中文一个字两列，折的地方不截断半个字）。
    let long = "长".repeat(70);
    session.type_text(&long);
    session.type_text("尾😀");
    session.wait_until("长行折行", |s| {
        let screen = s.screen();
        screen.contains(&"长".repeat(40))
            && screen
                .lines()
                .any(|l| l.contains("长尾😀") && !l.contains(&"长".repeat(60)))
    });
    session.paste("粘贴的第一行\n粘贴的第二行🙂");
    session.wait_for("粘贴的第二行🙂", "粘贴留着换行");
    session.shot("opening-prompt-sheet-zh");
    session.press(ESC);
    session.wait_until("窗关上", |s| !s.screen().contains("Ctrl+G 外部编辑器"));
    session.wait_for("你是一个写 Rust 的助手。！ 回答", "格子里一行写");
    let written = format!(
        "你是一个写 Rust 的助手。！\n回答先给结论和理由😀\n{long}尾😀粘贴的第一行\n粘贴的第二行🙂"
    );
    assert_eq!(
        std::fs::read_to_string(paths.config.join("prompt.md")).expect("存进去了"),
        written
    );
    session.shot("opening-prompt-written-zh");
    session.press(DOWN);
    session.press_enter();
    session.wait_for("AI 怎么认识你", "下一步是用户身份");
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    // 选择预设那一步（2026-11-30）：使用默认预设（本来就是全部功能，什么都不写）。
    session.wait_for("预设决定 AI 可以使用的功能", "选择预设那一步");
    session.press_enter();
    session.wait_for("按 Enter 开始对话", "完成那一屏");
    session.press_enter();
    session.wait_for(&session.work_shown(), "对话界面");
    session.type_text("你好");
    session.press_enter();
    session.wait_for("在。", "回了");
    session.wait_until("请求到了", |_| system_for(&server, "你好").is_some());
    let system = system_for(&server, "你好").expect("刚等到");
    assert_eq!(
        system, written,
        "系统提示就是这一份（SY-1：别的都在头一句前面）"
    );
    // 配置界面「提示词」那一行：回车看到的是同一份全文；`d` 恢复成内置的。
    session.type_text("/config");
    session.wait_for("/config", "打的命令");
    session.press_enter();
    session.wait_for("Enter 进入", "主菜单");
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("◉ 提示词", "提示词页");
    session.wait_for(
        "提示词        你是一个写 Rust 的助手。！ 回答",
        "这一行写着现在生效的",
    );
    session.press_enter();
    session.wait_for("Ctrl+G 外部编辑器", "同一个大窗");
    session.wait_for("粘贴的第二行🙂", "窗里是全文");
    session.shot("settings-prompt-sheet-zh");
    session.press(ESC);
    session.wait_until("窗关上", |s| !s.screen().contains("Ctrl+G 外部编辑器"));
    session.press(b"d");
    session.wait_for("恢复成内置的提示词？", "先问一句");
    session.shot("settings-prompt-reset-zh");
    session.press(LEFT);
    session.press_enter();
    session.wait_for("已恢复成内置的提示词，新会话开始使用", "恢复了");
    session.wait_for("提示词        空（不添加任何内容）", "跟着内置的那一份");
    assert!(!paths.config.join("prompt.md").exists());
}

#[test]
fn the_big_window_still_works_in_a_40_by_10_terminal() {
    let server = served(Vec::new());
    let options = Options {
        cols: Some(40),
        rows: Some(10),
        ..Options::default()
    };
    let session = Session::launch_with(
        Some(&configured(&server.base_url)),
        &[],
        &["config"],
        &options,
    );
    session.wait_for("配置", "配置界面");
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("◉ 提示词", "提示词页");
    session.press_enter();
    session.wait_for("Enter 换行", "写几行字的窗（窄的截掉后面的提示）");
    session.type_text("第一行");
    session.press_enter();
    session.type_text("第二行");
    session.press_enter();
    session.type_text("第三行很长很长很长很长很长很长很长很长结尾😀");
    // 只露两行：照光标滚，最后一行露着；第一行滚出去了。
    session.wait_until("照光标滚", |s| {
        let screen = s.screen();
        screen.contains("结尾😀") && !screen.contains("第一行")
    });
    session.shot("settings-prompt-sheet-40x10");
    session.press(ESC);
    session.wait_for("提示词已保存", "存了");
    let paths = crate::support::paths::Paths::under(session.data());
    assert_eq!(
        std::fs::read_to_string(paths.config.join("prompt.md")).expect("存进去了"),
        "第一行\n第二行\n第三行很长很长很长很长很长很长很长很长结尾😀"
    );
    // 「具体描述」也是这个窗。
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("Enter 换行", "具体描述也开这个窗");
    session.type_text("写 Rust 的🙂");
    session.wait_for("写 Rust 的🙂", "打的字");
    session.press(ESC);
    session.wait_until("存了", |_| {
        std::fs::read_to_string(paths.config_file()).is_ok_and(|c| c.contains("写 Rust 的🙂"))
    });
}
