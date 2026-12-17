//! tools 目录增删的提示单独一行（CT-4d）：一轮进行中发现的「新增了工具」原来照后台回报记进这一段时间线，这一轮收尾时间线收起，
//! 只数成「1 report」，要点开才看得到；现在在正文里单独一行（把时间线切成两段），收起以后照样看得到。中英文各一遍。

use crate::replies::{calls, says};
use crate::support::{DONE, Session, served};

fn shell(command: &str) -> String {
    calls(
        "shell",
        &serde_json::json!({"command": command, "description": "Tools"}).to_string(),
    )
}

/// 时间线照默认的收起；`english` 的界面用英文。
fn config(url: &str, english: bool) -> String {
    let ui = if english {
        "\n[ui]\nlanguage = \"en\"\n"
    } else {
        ""
    };
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n{ui}"
    )
}

const MAKE: &str = r#"mkdir -p .litemiyu/tools && printf '#!/bin/sh\necho 问好😀\n' > .litemiyu/tools/问好 && chmod +x .litemiyu/tools/问好"#;

/// 收起的那一行里不该有的回报计数。
fn shown_after_the_turn(english: bool, line: &str) {
    let counted = if english { "1 report" } else { "1 条回报" };
    let server = served(vec![shell(MAKE), shell("echo 接着做"), says(&["做好了。"])]);
    let git = [(".git", "gitdir: /nonexistent\n")];
    let session = Session::launch(Some(&config(&server.base_url, english)), &git, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("造一个工具");
    session.press_enter();
    session.wait_for("做好了。", "回答");
    session.wait_for(DONE, "这一轮结束");
    // 收起以后照样在正文里（不在收起的那一行里数成「1 report」）。
    let screen = session.wait_for(line, "单独一行");
    assert!(!screen.contains(counted), "{screen}");
    // 只写名字，不写是哪一级的 tools 目录（CT-9b）。
    assert!(
        !screen
            .lines()
            .any(|l| l.contains(line) && l.contains("tools")),
        "{screen}"
    );
    assert_eq!(server.received().len(), 3);
}

#[test]
fn an_added_tool_gets_its_own_line_during_a_turn() {
    shown_after_the_turn(false, "新增了工具 问好");
}

#[test]
fn an_added_tool_gets_its_own_line_in_english() {
    shown_after_the_turn(true, "Added tool 问好");
}
