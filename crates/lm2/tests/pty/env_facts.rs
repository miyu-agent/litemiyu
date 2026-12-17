//! 用户身份和预设的「注入环境信息」那一组（2026-11-28）：照真的程序、假模型、临时的数据目录走一遍。配置里写了用户身份的，系统
//! 提示里有 `<user>` 那一块；在 `/preset` 的框里编辑一个预设，移到「注入环境信息」那一组，空格关「用户身份」、`Ctrl+A` 全开全关，
//! 存了以后用它开新会话，再说一句：请求里没有那一块，别的照旧。中文、英文界面各一遍；宽窗口、80 列、60 列各截一屏
//! （`LITEMIYU_SHOTS`）。

use crate::replies::says;
use crate::support::{Options, Served, Session, served};

/// 假供应商、用户身份、一个全开的自定义预设 `cmd`，后面接上 `more`。
fn config(base_url: &str, more: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n\
         [profile]\nname = \"小林 Lin😀\"\npreferred_reply_language = \"简体中文\"\n\n\
         [presets.cmd]\nunlisted = \"on\"\n\n{more}"
    )
}

/// 带着 `said` 那句话的对话请求：系统提示（没有 system 那一条的是 `None`，SY-3）、那一句（连前面带的几块）。
fn request(server: &Served, said: &str) -> Option<(Option<String>, String)> {
    server.received().iter().find_map(|body| {
        let value: serde_json::Value = serde_json::from_slice(body).ok()?;
        let messages = value["messages"].as_array()?;
        let user = messages
            .iter()
            .filter_map(|m| m["content"].as_str())
            .find(|c| c.ends_with(said))?
            .to_owned();
        let system = messages
            .iter()
            .find(|m| m["role"] == "system")
            .map(|m| m["content"].as_str().unwrap_or_default().to_owned());
        Some((system, user))
    })
}

fn wait_request(session: &Session, server: &Served, said: &str) -> (Option<String>, String) {
    session.wait_until("对话的请求到了", |_| request(server, said).is_some());
    request(server, said).expect("刚等到")
}

fn written(session: &Session) -> String {
    let paths = crate::support::paths::Paths::under(session.data());
    std::fs::read_to_string(paths.config_file()).unwrap_or_default()
}

/// 预设的窗里标题那一行（预设名 `title`）右上角写着的编号：那一行头一个词是预设名、最后一个词是编号（光标在名字那一行时
/// 没有编号，是空的）。背后预设列表里的那一行（`┃ cmd`）不算。
fn at(session: &Session, title: &str) -> String {
    session
        .screen()
        .lines()
        .find_map(|line| {
            let mut words = line.split_whitespace();
            let first = words.next()?;
            let last = words.last()?;
            (first == title && last != title).then(|| last.to_owned())
        })
        .unwrap_or_default()
}

/// 在预设的窗里先按 `k` 回到名字那一行，再按 `j` 进左列、`l` 到右边那一列，再按 `j` 走到编号是 `id` 的那一项（每按一下等右上角
/// 换了）。
fn walk_to(session: &Session, title: &str, id: &str) {
    for _ in 0..30 {
        let now = at(session, title);
        if now.is_empty() {
            break;
        }
        session.press(b"k");
        session.wait_until("光标往上挪了", |s| at(s, title) != now);
    }
    session.press(b"j");
    session.wait_until("进了左列", |s| !at(s, title).is_empty());
    let before = at(session, title);
    session.press(b"l");
    session.wait_until("换到右列", |s| at(s, title) != before);
    for _ in 0..30 {
        let now = at(session, title);
        if now == id {
            return;
        }
        session.press(b"j");
        session.wait_until("光标往下挪了", |s| at(s, title) != now);
    }
    panic!("走不到 {id}：\n{}", session.screen());
}

/// 开 `/preset` 的框，选第三行（自带的两个后面的 `cmd`），按 `e` 开它的窗。
fn edit_cmd(session: &Session, list: &str, window: &str) {
    session.type_text("/preset");
    session.wait_for("/preset", "打的命令");
    session.press_enter();
    session.wait_for(list, "列表到了");
    session.press(b"jj");
    session.wait_for("❯ cmd", "停在 cmd 上");
    session.type_text("e");
    session.wait_for(window, "开了 cmd 的窗");
}

#[test]
fn the_profile_reaches_the_model_and_a_preset_can_switch_it_off() {
    let server = served(vec![says(&["在。"]); 6]);
    let session = Session::launch(Some(&config(&server.base_url, "")), &[], &[]);
    session.wait_for("❯", "输入框");
    // 全部功能：系统提示只有提示词（没有 `prompt.md`，是空的）；用户身份那一块在头一句前面，接在本机、版本两行后面（SY-1）。
    session.type_text("零");
    session.press_enter();
    session.wait_for("在。", "她回了");
    let (system, said) = wait_request(&session, &server, "零");
    assert_eq!(system, None, "提示词是空的不发 system 那一条（SY-3）");
    let user = "\nYou run in LiteMiyu ";
    let at = said.find(user).expect("有版本那一行");
    assert!(
        said.starts_with("The local machine runs ")
            && said[at..].contains(
                ".\n<user>\nname: 小林 Lin😀\npreferred_reply_language: 简体中文\n</user>\n<env time="
            ),
        "{said}"
    );
    // 编辑 cmd：到「注入环境信息」那一组，标题旁边写 8/8（2026-11-30 起「记忆的索引」并进了「记忆」那一组；EG-1 起多了「工具使用教学」）。
    edit_cmd(&session, "自带 · 默认", "注入环境信息  8/8");
    session.shot("preset-facts-wide-zh");
    walk_to(&session, "cmd", "env-profile");
    session.type_text(" ");
    session.wait_until("关了用户身份", |s| {
        written(s).contains("env-profile = false")
    });
    session.wait_for("注入环境信息  7/8", "少了一项");
    // `Ctrl+A`：有关着的，全开（去掉写的键）；再按全关；再按全开。2026-11-30 起同 Miyu 对整个窗（帮手一百零五）：全关时「记忆」
    // 也写 `false`，一共九项（EG-1 起这一组八项）。
    session.press(b"\x01");
    session.wait_until("全开了", |s| !written(s).contains("env-"));
    session.wait_for("注入环境信息  8/8", "全开");
    session.press(b"\x01");
    session.wait_for("注入环境信息  0/8", "全关");
    session.wait_until("全关写进了配置", |s| {
        written(s).matches("= false").count() == 9
    });
    session.press(b"\x01");
    session.wait_for("注入环境信息  8/8", "又全开");
    session.wait_until("又全开写进了配置", |s| !written(s).contains("env-"));
    // 最后只关「用户身份」，再关一项「时间」。
    session.type_text(" ");
    session.wait_until("关了用户身份", |s| {
        written(s).contains("env-profile = false")
    });
    walk_to(&session, "cmd", "env-time");
    session.type_text(" ");
    session.wait_until("关了时间", |s| written(s).contains("env-time = false"));
    session.wait_for("注入环境信息  6/8", "关了两项");
    session.shot("preset-facts-off-zh");
    // 回到框里，关框，用它开新会话（2026-11-30 起说过话的会话里 `s` 是当场换，那一路在 `presets/switch.rs`），说一句。
    session.press(b"\x1b");
    session.wait_for("❯ cmd", "回到了 /preset 的框");
    session.press(b"\x1b");
    session.wait_until("框关了", |s| !s.screen().contains("s 只切换"));
    session.type_text("/new cmd");
    session.wait_for("/new cmd", "打的字");
    session.press_enter();
    session.wait_until("新会话", |s| !s.screen().contains("零"));
    session.type_text("一");
    session.press_enter();
    session.wait_for("预设 cmd", "侧边栏写着这个会话的预设");
    let (system, said) = wait_request(&session, &server, "一");
    assert_eq!(system, None, "系统提示只有提示词（SY-1），空的不发（SY-3）");
    assert!(!said.contains("<user>") && !said.contains("小林"), "{said}");
    assert!(said.contains("The local machine runs") && said.contains("You run in LiteMiyu"));
    assert!(
        said.contains(".\n<env cwd=\""),
        "时间关了，只剩工作目录：{said}"
    );
    assert!(!said.contains("time=") && said.contains("<session id=") && said.contains("<model "));
}

#[test]
fn in_english_the_group_reads_injected_environment_and_narrow_windows_fit() {
    let server = served(vec![says(&["ok"]); 4]);
    let more = "[ui]\nlanguage = \"en\"\n";
    let session = Session::launch(Some(&config(&server.base_url, more)), &[], &[]);
    session.wait_for("❯", "input");
    edit_cmd(&session, "built-in · default", "Injected environment  8/8");
    session.wait_for("User identity", "the item names are in English");
    session.wait_for("Memory  1/1", "the memory group follows it");
    session.shot("preset-facts-wide-en");
    walk_to(&session, "cmd", "env-machine");
    session.type_text(" ");
    session.wait_until("operating system off", |s| {
        written(s).contains("env-machine = false")
    });
    session.wait_for("Injected environment  7/8", "one fewer");
    for (cols, name) in [(80, "preset-facts-80-en"), (60, "preset-facts-60-en")] {
        let narrow = session.another_with(
            &[],
            &Options {
                cols: Some(cols),
                ..Options::default()
            },
        );
        narrow.wait_for("❯", "input");
        edit_cmd(&narrow, "built-in · default", "Injected environment  7/8");
        narrow.shot(name);
        narrow.press(b"\x1b");
        narrow.press(b"\x1b");
    }
}
