//! 供应商报上下文太长、报了上限（2026-11-28 帮手四十九，帮手四十三对着发行版查到的 `a_400_context_learn`）：学到的窗口记进
//! `learned.json`，可这一轮的被动压缩照原来的窗口算（同发行版：学到的窗口到下一个回合开始的挂接点才交给内核）。对话本来就不大、
//! 照原来的窗口没有能压的，这一轮照那一句 400 收，不发摘要请求。
//!
//! 学到的窗口有下限（2026-11-28 帮手八十一，清单乙 8）：比这一次请求的固定部分（系统提示加工具说明）还小的不记，已经记下的读的时候
//! 也当没有；应急模式学到的只在内存里（清单己 1）。原来这里报的上限是 1000：这么小的窗口连系统提示都放不下，照新的规矩正是不该记
//! 的那一种，所以第一条测试改成报 100000（测的还是「学到了也不在这一轮压」）。

use lm2_testkit::Reply;

use crate::cli::{Home, Input, serve, stream};
use crate::replies::says;

#[test]
fn a_stated_limit_does_not_shrink_this_turn_into_compacting() {
    let too_long = Reply::error(
        400,
        &[("Content-Type", "application/json")],
        r#"{"error":{"message":"This model's maximum context length is 100000 tokens. However, your messages resulted in 150000 tokens.","code":"context_length_exceeded"}}"#,
    );
    let server = serve(vec![
        stream(says(&["一"])),
        too_long,
        stream(says(&["摘要：说过一。"])),
        stream(says(&["好"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    assert_eq!(home.run(&["ask", "第一句"], Input::Null).code, Some(0));
    let out = home.run(&["ask", "-c", "第二句"], Input::Null);
    assert_ne!(out.code, Some(0), "{out:?}");
    assert!(
        out.stderr
            .contains("This model's maximum context length is 100000 tokens"),
        "照那一句 400 收：{}",
        out.stderr
    );
    assert_eq!(server.talks().len(), 2, "没有发摘要请求");
    let learned = std::fs::read_to_string(home.data.join("state/models/learned.json"))
        .expect("记下了 learned.json");
    assert!(learned.contains(r#""value":100000"#), "{learned}");
}

/// 报上下文太长、上限是 `limit` 的那一句 400。
fn too_long(limit: u64) -> Reply {
    Reply::error(
        400,
        &[("Content-Type", "application/json")],
        &format!(
            r#"{{"error":{{"message":"This model's maximum context length is {limit} tokens. However, your messages resulted in {} tokens.","code":"context_length_exceeded"}}}}"#,
            limit * 2
        ),
    )
}

/// 中转站一次错报了个很小的上限（比系统提示加工具说明还小）：不记，下一句照常发出去，不在本地就报上下文太长 🙅。
#[test]
fn a_limit_smaller_than_the_fixed_part_is_not_learned() {
    let server = serve(vec![too_long(10), stream(says(&["照常回答 ✅"]))]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "第一句"], Input::Null);
    assert_ne!(out.code, Some(0), "{out:?}");
    assert!(
        !home.data.join("state/models/learned.json").exists(),
        "比固定部分还小的上限不记"
    );
    let out = home.run(&["ask", "-c", "第二句"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("照常回答 ✅"), "{out:?}");
    assert_eq!(server.talks().len(), 2, "第二句照常发给了模型");
}

/// 这一步以前记下的错报（比固定部分还小）：读的时候当没有，照常发请求。
#[test]
fn a_bad_window_learned_before_is_ignored() {
    let server = serve(vec![stream(says(&["照常回答 🎉"]))]);
    let home = Home::new(Some(&server.base_url));
    let file = home.data.join("state/models/learned.json");
    std::fs::create_dir_all(file.parent().expect("有上一级")).expect("建得了");
    std::fs::write(
        &file,
        r#"{"fake/m1":{"window":{"value":10,"at":"2026-11-01T00:00:00.000Z"}}}"#,
    )
    .expect("写得进");
    let out = home.run(&["ask", "在吗"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("照常回答 🎉"), "{out:?}");
    assert_eq!(server.talks().len(), 1);
}

/// 应急模式答应什么都不写盘：报了上下文太长、学到的窗口只记在内存里，不建 `learned.json`（清单己 1）。
#[test]
fn rescue_mode_learns_a_window_without_writing_it() {
    let server = serve(vec![too_long(100_000)]);
    let home = Home::new(None);
    let before = tree(&home.data);
    let mut command = home.command(&["ask", "--rescue", "说一句长的"]);
    command
        .env("LITEMIYU_RESCUE_BASE_URL", &server.base_url)
        .env("LITEMIYU_RESCUE_MODEL", "m-rescue");
    let out = crate::cli::run(&mut command, Input::Null);
    assert_ne!(out.code, Some(0), "{out:?}");
    assert!(
        out.stderr
            .contains("maximum context length is 100000 tokens"),
        "{}",
        out.stderr
    );
    assert!(
        !home.data.join("state/models").exists(),
        "应急模式没有建 state/models"
    );
    assert_eq!(tree(&home.data), before, "数据目录一个文件都没多");
}

/// 一个目录下所有的路径，排好。
fn tree(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(at) = todo.pop() {
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path.clone());
            }
            out.push(path);
        }
    }
    out.sort();
    out
}
