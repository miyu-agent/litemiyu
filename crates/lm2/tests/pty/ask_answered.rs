//! 答完提问以后时间线上留的那一块（DR-2，2026-12-07 项目主人：「提问，选择了回答之后显示的不是问题和回答」）：原来一问一行
//! 「短标签 → 回答」，模型给了 `header` 的就只剩短标签；现在每一问是问题的原文和下面一行「→ 回答」。交给模型的工具结果不变。

use crate::replies::{calls, says};
use crate::support::{Session, served};

#[test]
fn the_answered_block_shows_the_question_and_the_answer() {
    let asked = r#"{"questions":[{"question":"「提问用 ask_user 工具」这条规则要写进长期记忆吗？🎨","header":"规则范围","options":[{"label":"写进记忆","description":"Recommended"},{"label":"不写"}]}]}"#;
    let server = served(vec![calls("ask_user", asked), says(&["好，不写。"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("要不要记下来");
    session.press_enter();
    session.wait_for("写进长期记忆吗", "提问的抽屉");
    session.type_text("2");
    let screen = session.wait_for("好，不写。", "答了以后模型接着说");
    assert!(screen.contains("你回答了 1 个问题"), "{screen}");
    assert!(
        screen
            .lines()
            .any(|l| l.contains("「提问用 ask_user 工具」这条规则要写进长期记忆吗？🎨")),
        "问题的原文在：\n{screen}"
    );
    assert!(screen.contains("→ 不写"), "下面一行是回答：\n{screen}");
    assert!(!screen.contains("规则范围"), "短标签不再写：\n{screen}");
    // 交给模型的工具结果照旧（核心那一侧没改）：问题原文、选的项、最后那一句，逐字节对得上。
    let posts: Vec<Vec<u8>> = server
        .requests()
        .into_iter()
        .filter(|r| r.method == "POST")
        .map(|r| r.body)
        .collect();
    let body: serde_json::Value = serde_json::from_slice(&posts[1]).expect("请求体是 JSON");
    let tool = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["role"] == "tool")
        .expect("有工具结果");
    assert_eq!(
        tool["content"].as_str(),
        Some(
            "\"「提问用 ask_user 工具」这条规则要写进长期记忆吗？🎨\" = 不写\nGo on with these answers in mind.\n"
        ),
        "{tool}"
    );
}
