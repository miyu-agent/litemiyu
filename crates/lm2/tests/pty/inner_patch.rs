//! 外层 `shell` 里经命令改的文件（CT-5）：模型在 shell 里用 `litemiyu tool apply_patch` 一次改四个文件（改、改名、删、新建），
//! 每个文件一行标题（同原来的编辑：「编辑 · 路径 · +1 -1」，改名、删掉、新建写出来；CT-9a 起命令只调工具的，收着时也逐个列、不写
//! 命令原文，原来收成一行「改了 4 个文件 · 调用了 1 次工具」），点开外层那一步，下面接着差异；只改一个文件的直接一行标题。侧边栏「文件修改」照它们记；撤回那一轮，
//! 那一轮改的文件不算了。重开会话照日志画得一样。中文、英文各一遍。

use crate::replies::{calls, says};
use crate::support::{Options, Session, served_by};

/// 侧边栏从第几列起（160 列宽、侧边栏 38 列）。
const SIDE: u16 = 160 - 38;

const FOUR: &str = concat!(
    "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Update File: a.txt\n",
    "@@ 第一行\n",
    "-第二行\n",
    "+第二行改了😀\n",
    " 结尾🙂\n",
    "*** Update File: b.txt\n",
    "*** Move to: c/b2.txt\n",
    "@@\n",
    "-old\n",
    "+new\n",
    "*** Delete File: gone.txt\n",
    "*** Add File: new/n.txt\n",
    "+新的一行\n",
    "+第二行😀\n",
    "*** End Patch\n",
    "EOF",
);

const ONE: &str = concat!(
    "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Update File: x.txt\n",
    "-x\n",
    "+y\n",
    "*** End Patch\n",
    "EOF",
);

fn shell(command: &str) -> String {
    calls(
        "shell",
        &serde_json::json!({"command": command, "description": "Patch"}).to_string(),
    )
}

fn answer(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let messages = v["messages"].as_array().cloned().unwrap_or_default();
    let tool = messages.last().is_some_and(|m| m["role"] == "tool");
    let said = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(|m| m["content"].to_string())
        .unwrap_or_default();
    match (said.contains("改四个"), said.contains("改一个"), tool) {
        (true, _, false) => shell(FOUR),
        (true, _, true) => says(&["改好了。"]),
        (_, true, false) => shell(ONE),
        (_, true, true) => says(&["又改好了。"]),
        _ => says(&["别的。"]),
    }
}

fn config(url: &str, english: bool) -> String {
    let ui = if english {
        "\n[ui]\nlanguage = \"en\"\n"
    } else {
        ""
    };
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\ntimeline_fold = false\n{ui}"
    )
}

/// 正文那一栏（侧边栏左边）。
fn body(session: &Session) -> String {
    session.columns(0, SIDE)
}

fn walk(english: bool) {
    let t = |zh: &'static str, en: &'static str| if english { en } else { zh };
    let options = Options {
        rows: Some(60),
        ..Options::default()
    };
    let files = [
        ("a.txt", "第一行\r\n第二行\r\n结尾🙂"),
        ("b.txt", "old\n"),
        ("gone.txt", "走了\n"),
        ("x.txt", "x\n"),
    ];
    let session = Session::launch_with(
        Some(&config(&served_by(answer), english)),
        &files,
        &[],
        &options,
    );
    session.wait_for("❯", "输入框");
    session.type_text("改四个");
    session.press_enter();
    session.wait_done("改好了。", "四个文件改完");
    // CT-9a：命令只调工具，收着时逐个列（原来收成一行「改了 4 个文件 · 调用了 1 次工具」），不写命令原文。
    let folded = t("编辑 · a.txt · +1 -1", "Edit · a.txt · +1 -1");
    session.wait_until("逐个列", |s| body(s).contains(folded));
    let screen = body(&session);
    assert!(
        !screen.contains("Begin Patch") && !screen.contains(t("改了 4 个文件", "Changed 4 files")),
        "收着时不写命令原文、不收成一行：\n{screen}"
    );
    session.shot(t("inner-patch-zh-folded", "inner-patch-en-folded"));
    // 点那一行：外层那一步点开，每个文件一行标题，下面接着差异。
    let row = session.row_of(0, folded).expect("a.txt 那一行");
    session.click(12, row);
    session.wait_until("点开了", |s| body(s).contains("- 第二行"));
    let open = body(&session);
    for want in [
        t("编辑 · a.txt · +1 -1", "Edit · a.txt · +1 -1"),
        t(
            "编辑 · c/b2.txt · 从 b.txt 改名 · +1 -1",
            "Edit · c/b2.txt · renamed from b.txt · +1 -1",
        ),
        t("编辑 · gone.txt · 已删除", "Edit · gone.txt · deleted"),
        t(
            "编辑 · new/n.txt · 新文件 · +2",
            "Edit · new/n.txt · new file · +2 -0",
        ),
        "- 第二行",
        "+ 第二行改了😀",
        "  结尾🙂",
        "1  + 新的一行",
        "2  + 第二行😀",
    ] {
        assert!(open.contains(want), "点开以后有「{want}」：\n{open}");
    }
    let line = |text: &str| open.lines().position(|l| l.contains(text));
    assert!(
        line(t("编辑 · a.txt", "Edit · a.txt")) < line("- 第二行")
            && line("- 第二行") < line(t("编辑 · c/b2.txt", "Edit · c/b2.txt")),
        "差异接在它那一步下面：\n{open}"
    );
    session.shot(t("inner-patch-zh-open", "inner-patch-en-open"));
    // 侧边栏「文件修改」照补丁记（一行写文件名、再写目录）。
    session.wait_until("侧边栏列出改过的文件", |s| {
        let side = s.columns(SIDE, 38);
        side.contains("a.txt") && side.contains("b2.txt c/") && side.contains("n.txt new/")
    });
    // 只改一个文件的：不收，直接一行标题。
    session.type_text("改一个");
    session.press_enter();
    session.wait_done("又改好了。", "一个文件改完");
    let one = t("编辑 · x.txt · +1 -1", "Edit · x.txt · +1 -1");
    session.wait_until("一行标题", |s| body(s).contains(one));
    session.wait_until("侧边栏多了 x.txt", |s| {
        s.columns(SIDE, 38).contains("x.txt")
    });
    let live = body(&session);
    session.type_text("/exit");
    session.wait_for("/exit", "打的字");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    // 重开：照日志里的内层记录画得一样（第一轮照默认收着，收成那一行；第二轮那一行和重开前一样）。
    let again = session.another_with(&["-c"], &options);
    again.wait_for("又改好了。", "补发了");
    again.wait_until("重开以后一样", |s| {
        body(s).contains(folded) && body(s).contains(one)
    });
    let reopened = body(&again);
    let rows = |screen: &str| -> Vec<String> {
        screen
            .lines()
            .filter(|l| l.contains(one))
            .map(|l| l.trim_end().to_owned())
            .collect()
    };
    assert_eq!(rows(&reopened), rows(&live), "{live}\n----\n{reopened}");
    again.wait_until("侧边栏照日志记", |s| {
        let side = s.columns(SIDE, 38);
        side.contains("b2.txt c/") && side.contains("x.txt")
    });
    again.shot(t("inner-patch-zh-reopened", "inner-patch-en-reopened"));
    // 撤回最后一轮：它改的 x.txt 不算了，前一轮的照旧。
    again.type_text("/undo");
    again.wait_for("/undo", "打的字");
    again.press_enter();
    again.wait_until("撤回以后侧边栏不列 x.txt", |s| {
        let side = s.columns(SIDE, 38);
        !side.contains("x.txt") && side.contains("b2.txt c/")
    });
}

#[test]
fn a_patch_in_the_shell_shows_each_file_like_an_edit_in_chinese() {
    walk(false);
}

#[test]
fn a_patch_in_the_shell_shows_each_file_like_an_edit_in_english() {
    walk(true);
}
