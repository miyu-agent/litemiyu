//! 只调工具的 shell 命令显示成工具本身，混着别的命令的命令、输出、内层调用在同一个框里（CT-9a）：
//!
//! - 只调工具（`date`、`echo` 夹着两次 `litemiyu tool`，一次是 heredoc 的补丁）：收着时一次调用一行（「编辑 · hello.txt · +1 -1」
//!   「编辑 · gone.txt · 已删除 · -3」「后台任务 · list」），不写短标题、不写命令原文；点开时每一行下面接它自己的内容（差异、
//!   任务列表），命令原文在最后一行、只写第一行。删掉的文件不写 `+0`。
//! - 失败的补丁（只调工具）：一行，红，不写命令原文。
//! - 混着别的命令：短标题照旧，命令原文只预览两行，下面接内层调用；点开时命令、输出、内层调用（连同差异）同一个框（同底色），
//!   内层调用的图标和命令的字对齐。
//! - 退出、`-c` 重开，照日志画得一样。中文、英文各一遍。

use crate::replies::{calls, says};
use crate::support::{Options, Session, served_by};

const TOOLS: &str = concat!(
    "date; \"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Update File: hello.txt\n",
    "@@\n",
    " Hello world\n",
    "-line2\n",
    "+line2 changed😀\n",
    "*** Delete File: gone.txt\n",
    "*** End Patch\n",
    "EOF\n",
    "echo \"== jobs ==\"; \"$LITEMIYU_BIN\" tool jobs --action list 2>&1",
);

const BAD: &str = concat!(
    "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Update File: hello.txt\n",
    "@@\n",
    "-no such line\n",
    "+x\n",
    "*** End Patch\n",
    "EOF",
);

const MIXED: &str = concat!(
    "rm -f tmp.txt; echo 第一行输出😀\n",
    "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Add File: new.txt\n",
    "+甲\n",
    "+乙\n",
    "*** End Patch\n",
    "EOF\n",
    "\"$LITEMIYU_BIN\" tool session_usage >/dev/null; echo 完了",
);

fn shell(command: &str, title: &str) -> String {
    calls(
        "shell",
        &serde_json::json!({"command": command, "description": title}).to_string(),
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
    let pick = |command: &str, title: &str, done: &str| match tool {
        false => shell(command, title),
        true => says(&[done]),
    };
    if said.contains("只调工具") {
        return pick(TOOLS, "Tools only title", "工具调完了。");
    }
    if said.contains("坏补丁") {
        return pick(BAD, "Bad patch title", "补丁坏了。");
    }
    if said.contains("混合") {
        return pick(MIXED, "Mixed title", "混合完了。");
    }
    says(&["别的。"])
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

/// 正文那一栏（侧边栏左边，160 列宽、侧边栏 38 列）。
fn body(session: &Session) -> String {
    session.columns(0, 160 - 38)
}

/// 屏上写着 `text` 的最后一行（从 0 数）。
fn last_row(session: &Session, text: &str) -> Option<u16> {
    body(session)
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains(text))
        .map(|(i, _)| u16::try_from(i).unwrap_or(u16::MAX))
        .last()
}

/// 屏上一整行（去掉首尾空白）正好是 `text` 的最后一行。
fn exact_row(session: &Session, text: &str) -> Option<u16> {
    body(session)
        .lines()
        .enumerate()
        .filter(|(_, l)| l.trim().trim_end_matches('│').trim() == text)
        .map(|(i, _)| u16::try_from(i).unwrap_or(u16::MAX))
        .last()
}

/// 第 `row` 行里 `text` 从第几列起（照格子数，宽字占两格）。
fn col_of(session: &Session, row: u16, text: &str) -> Option<u16> {
    (0..160 - 38).find(|&col| {
        let mut rest = String::new();
        for k in col..160 - 38 {
            rest.push_str(&session.cell(row, k).map(|c| c.0).unwrap_or_default());
        }
        rest.starts_with(text)
    })
}

fn walk(english: bool) {
    let t = |zh: &'static str, en: &'static str| if english { en } else { zh };
    let options = Options {
        rows: Some(70),
        ..Options::default()
    };
    let files = [
        ("hello.txt", "Hello world\nline2\n"),
        ("gone.txt", "一\r\n二\r\n三😀\r\n"),
    ];
    let session = Session::launch_with(
        Some(&config(&served_by(answer), english)),
        &files,
        &[],
        &options,
    );
    session.wait_for("❯", "输入框");

    // 一、只调工具：收着时一次调用一行，不写短标题和命令原文。
    session.type_text("只调工具");
    session.press_enter();
    session.wait_done("工具调完了。", "只调工具的一轮");
    let edit = t("编辑 · hello.txt · +1 -1", "Edit · hello.txt · +1 -1");
    let gone = t(
        "编辑 · gone.txt · 已删除 · -3",
        "Edit · gone.txt · deleted · -3",
    );
    let jobs = t("后台任务 · list", "Background jobs · list");
    session.wait_until("内层调用各一行", |s| {
        let b = body(s);
        b.contains(edit) && b.contains(gone) && b.contains(jobs)
    });
    let folded = body(&session);
    for hidden in ["Tools only title", "Begin Patch", "tool apply_patch", "+0"] {
        assert!(
            !folded.contains(hidden),
            "收着时没有「{hidden}」：\n{folded}"
        );
    }
    let row = |s: &Session, text: &str| last_row(s, text).expect(text);
    assert!(
        row(&session, edit) < row(&session, gone) && row(&session, gone) < row(&session, jobs),
        "照调用的先后：\n{folded}"
    );
    // 和原生的步同一列（后面和混合那一步的短标题比）。
    let at = row(&session, edit);
    let native = col_of(&session, at, t("编辑", "Edit")).expect("编辑那一行");
    session.shot(t("ct9a-zh-tools-folded", "ct9a-en-tools-folded"));
    // 点开：每一行下面接它自己的内容，命令原文在最后一行。
    session.click(10, at);
    let first = format!(
        "date; \"$LITEMIYU_BIN\" tool apply_patch <<'EOF'{}",
        t(" · 已省略 10 行", " · 10 line(s) omitted")
    );
    session.wait_until("点开了", |s| body(s).contains(&first));
    let open = body(&session);
    let r =
        |text: &str| last_row(&session, text).unwrap_or_else(|| panic!("有「{text}」：\n{open}"));
    assert!(
        r(edit) < r("- line2") && r("- line2") < r("+ line2 changed😀"),
        "差异接在编辑下面：\n{open}"
    );
    assert!(
        r("+ line2 changed😀") < r(gone) && r(gone) < r(jobs),
        "{open}"
    );
    assert!(r(jobs) < r(&first), "命令原文在最后：\n{open}");
    assert!(!open.contains("Begin Patch"), "补丁原文不摊开：\n{open}");
    // 从第一行到命令那一行同一个底色（一个框）。
    let shade = session.cell(r(edit), native - 1).map(|c| c.1);
    for k in r(edit)..=r(&first) {
        assert_eq!(
            session.cell(k, native - 1).map(|c| c.1),
            shade,
            "第 {k} 行同底色：\n{open}"
        );
    }
    assert_ne!(shade, Some(vt100::Color::Default), "铺了底色");
    session.shot(t("ct9a-zh-tools-open", "ct9a-en-tools-open"));
    session.click(10, r(edit));
    session.wait_until("收回去", |s| !body(s).contains(&first));

    // 二、失败的补丁：一行，红，不写命令原文。
    session.type_text("坏补丁");
    session.press_enter();
    session.wait_done("补丁坏了。", "坏补丁的一轮");
    let failed = t("应用补丁 · hello.txt", "Apply patch · hello.txt");
    session.wait_until("失败的一行", |s| body(s).contains(failed));
    let screen = body(&session);
    assert!(!screen.contains("Bad patch title"), "{screen}");
    assert!(
        !screen.contains("no such line"),
        "收着时不摊开补丁：\n{screen}"
    );
    let bad = row(&session, failed);
    let red = session.fg(bad, native);
    assert_ne!(
        red,
        session.fg(row(&session, edit), native),
        "失败的红：\n{screen}"
    );
    session.shot(t("ct9a-zh-failed", "ct9a-en-failed"));

    // 三、混着别的命令：短标题，命令只预览两行，下面接内层调用。
    session.type_text("混合");
    session.press_enter();
    session.wait_done("混合完了。", "混合的一轮");
    let added = t(
        "编辑 · new.txt · 新文件 · +2",
        "Edit · new.txt · new file · +2",
    );
    let usage = t("查用量 · ", "Usage · ");
    session.wait_until("混合的那一步", |s| {
        let b = body(s);
        b.contains("Mixed title") && b.contains(added) && b.contains(usage)
    });
    let mixed = body(&session);
    assert!(
        mixed.contains("│ rm -f tmp.txt; echo 第一行输出😀"),
        "{mixed}"
    );
    assert!(
        mixed.contains("│ \"$LITEMIYU_BIN\" tool apply_patch <<'EOF'"),
        "{mixed}"
    );
    assert!(
        !mixed.contains("│ *** Begin Patch"),
        "只预览两行：\n{mixed}"
    );
    assert!(
        mixed.contains(t("⋮ 已省略 7 行", "⋮ 7 line(s) omitted")),
        "{mixed}"
    );
    session.shot(t("ct9a-zh-mixed-folded", "ct9a-en-mixed-folded"));
    let title = row(&session, "Mixed title");
    assert_eq!(
        col_of(&session, title, "Mixed title"),
        Some(native),
        "只调工具的那几行和原生的步同一列"
    );
    session.click(10, title);
    session.wait_until("点开了", |s| body(s).contains("+ 甲"));
    let open = body(&session);
    let r =
        |text: &str| last_row(&session, text).unwrap_or_else(|| panic!("有「{text}」：\n{open}"));
    // 命令、输出、内层调用（连同差异）依次在同一个框里。
    let said = |text: &str| {
        exact_row(&session, text).unwrap_or_else(|| panic!("有一行「{text}」：\n{open}"))
    };
    assert!(
        r("*** Begin Patch") < said("第一行输出😀") && said("第一行输出😀") < said("完了"),
        "{open}"
    );
    assert!(
        said("完了") < r(added) && r(added) < r("+ 甲") && r("+ 甲") < r(usage),
        "{open}"
    );
    let shade = session.cell(title + 1, native - 1).map(|c| c.1);
    assert_ne!(shade, Some(vt100::Color::Default), "铺了底色");
    for k in title..=r(usage) + 1 {
        assert_eq!(
            session.cell(k, native - 1).map(|c| c.1),
            shade,
            "第 {k} 行同底色：\n{open}"
        );
    }
    // 内层调用的图标和命令的字同一列。
    let command = col_of(&session, r("rm -f tmp.txt"), "rm -f").expect("命令那一行");
    let icon = col_of(&session, r(added), t("编辑", "Edit")).expect("内层那一行") - 2;
    assert_eq!(icon, command, "对齐：\n{open}");
    session.shot(t("ct9a-zh-mixed-open", "ct9a-en-mixed-open"));
    let live: Vec<String> = [edit, gone, jobs, failed, added]
        .iter()
        .map(|w| {
            body(&session)
                .lines()
                .find(|l| l.contains(w))
                .unwrap_or_default()
                .trim()
                .to_owned()
        })
        .collect();

    // 重开：照日志画得一样。
    session.type_text("/exit");
    session.wait_for("/exit", "打的字");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let again = session.another_with(&["-c"], &options);
    again.wait_for("混合完了。", "补发了");
    again.wait_until("重开以后一样", |s| {
        let b = body(s);
        b.contains(edit) && b.contains(gone) && b.contains(jobs) && b.contains(added)
    });
    let reopened = body(&again);
    assert!(!reopened.contains("Tools only title"), "{reopened}");
    let rows: Vec<String> = [edit, gone, jobs, failed, added]
        .iter()
        .map(|w| {
            reopened
                .lines()
                .find(|l| l.contains(w))
                .unwrap_or_default()
                .trim()
                .to_owned()
        })
        .collect();
    assert_eq!(rows, live, "{reopened}");
    again.shot(t("ct9a-zh-reopened", "ct9a-en-reopened"));
}

#[test]
fn a_command_that_only_calls_tools_shows_the_tools_in_chinese() {
    walk(false);
}

#[test]
fn a_command_that_only_calls_tools_shows_the_tools_in_english() {
    walk(true);
}
