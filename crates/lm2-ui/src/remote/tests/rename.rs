//! 会话改名（2026-12-04 帮手四十二，`remote/rename.rs`）：标题照终端 `/rename` 的规矩认，几句话照终端的字。

use crate::remote::rename;
use crate::remote::usage::Words;

#[test]
fn a_title_is_trimmed_and_an_empty_one_removes_the_title() {
    let words = Words::load("zh").expect("读得了字");
    assert_eq!(
        rename::title(&words, Some("  旅行计划🧳 \n")),
        Ok(Some("旅行计划🧳".to_string()))
    );
    assert_eq!(rename::title(&words, Some(" \t ")), Ok(None));
    assert_eq!(rename::title(&words, None), Ok(None));
    assert_eq!(
        rename::title(&words, Some("-")),
        Ok(Some("-".to_string())),
        "只有终端的命令把 - 当去掉"
    );
}

#[test]
fn a_title_longer_than_the_terminal_allows_is_refused_counting_characters() {
    let words = Words::load("zh").expect("读得了字");
    let fits = "猫🐱".repeat(100);
    assert_eq!(fits.chars().count(), 200);
    assert!(fits.len() > 200, "按字算，不按字节");
    assert_eq!(rename::title(&words, Some(&fits)), Ok(Some(fits.clone())));
    let over = format!("{fits}多");
    let refused = rename::title(&words, Some(&over)).expect_err("太长");
    assert_eq!(refused.reason, "too_long");
    assert_eq!(refused.message, "标题最多 200 个字");
    let en = Words::load("en").expect("读得了字");
    let refused = rename::title(&en, Some(&over)).expect_err("太长");
    assert!(refused.message.contains("200"), "{}", refused.message);
}

#[test]
fn an_unsaved_title_says_what_the_terminal_says() {
    assert_eq!(rename::unsaved("en", ""), "Failed to change the title");
    let said = rename::unsaved("zh", "磁盘满了💥");
    assert!(
        said.starts_with("更改标题失败") && said.ends_with("磁盘满了💥"),
        "{said}"
    );
}

#[test]
fn asking_the_ai_for_a_title_says_the_terminal_usage() {
    // 主线 MV-3（2026-12-08）删了让 AI 起标题：`ai: true` 回的那句话照终端只打 `/rename` 印的用法（`cli/acp/rename.rs`）。
    let words = Words::load("zh").expect("读得了字");
    assert_eq!(
        rename::usage(&words),
        "用法：/rename <新名字>，/rename - 清除标题"
    );
    let en = Words::load("en").expect("读得了字");
    assert_eq!(
        rename::usage(&en),
        "Usage: /rename <new name>, or /rename - to remove the title"
    );
}
