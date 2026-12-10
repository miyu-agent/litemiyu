//! `write` 整份盖一个已经在了、这个会话里却没读过的文件（2026-11-28 帮手八十五，审计丁 1 选乙）：不写，结果叫她先读；她照着
//! `read` 一遍再 `write`，第二次写成。走 `litemiyu ask` 的整条路（拼请求、跑工具、记看过的、下一次照日志重建）。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};

#[test]
fn an_unread_file_is_not_overwritten_until_it_is_read() {
    let write = r#"{"file_path":"笔记🙂.txt","content":"新的：乙🎉\n"}"#;
    let server = serve(vec![
        stream(calls("write", write)),
        stream(calls("read", r#"{"file_path":"笔记🙂.txt","limit":1}"#)),
        stream(calls("write", write)),
        stream(says(&["写好了 ✅"])),
        stream(says(&["题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let file = home.work.join("笔记🙂.txt");
    // 人手写的两行（中文、表情在头、在中间、在尾）：只读了前一行也算读过。
    std::fs::write(&file, "🙂人写的：甲\n第二行🎉\n").expect("写得进");
    let out = home.run(&["ask", "改写笔记"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "写好了 ✅\n");
    let talks = server.talks();
    assert_eq!(talks.len(), 4, "四次对话的请求：{talks:#?}");
    let last = |talk: &str| {
        let body: serde_json::Value = serde_json::from_str(talk).expect("请求体是 JSON");
        let messages = body["messages"].as_array().expect("有 messages").clone();
        let last = messages.last().expect("有最后一条").clone();
        assert_eq!(last["role"], "tool", "最后一条是工具结果：{last}");
        last["content"].as_str().unwrap_or_default().to_owned()
    };
    assert_eq!(
        last(&talks[1]),
        "\"笔记🙂.txt\" already exists and has not been read in this session. Read it first.\n",
        "头一次被拦、说要先读"
    );
    assert!(last(&talks[2]).contains("🙂人写的：甲"), "读到了前一行");
    assert_eq!(
        last(&talks[3]),
        "Updated \"笔记🙂.txt\".\n",
        "读过以后第二次写成"
    );
    assert_eq!(std::fs::read_to_string(&file).expect("在"), "新的：乙🎉\n");
}
