//! 照位置读回一步工具的输出（`outputs.rs`）：只在给的那一截里找，同一个编号照先后数，找不到的交原因；日志在内存里（应急模式）
//! 走同一个读法。

use std::path::Path;

use lm2_core::record;
use lm2_core::store;

use super::find;

/// 一份只在内存里的日志：两句话，每句后面两次调用（第二句的两次用了同一个编号，假模型会这样）。
fn log() -> std::sync::Arc<store::Log> {
    let session = store::create_memory("s", Path::new("/tmp"), "fake/m");
    let log = std::sync::Arc::clone(session.log());
    let lines: Vec<Vec<u8>> = vec![
        record::user("第一句", None),
        record::tool("c1", "read", true, "一的输出"),
        record::tool("c2", "shell", false, &"长".repeat(100_000)),
        record::user("第二句", None),
        record::tool("c1", "read", true, "二的第一个"),
        record::tool("c1", "read", true, "二的第二个"),
    ];
    for line in lines {
        log.append(&line).expect("写得进内存");
    }
    log
}

#[test]
fn a_tool_output_is_found_by_its_call_and_place_within_its_piece() {
    let log = log();
    // 第一段是第 0 行到第 3 行以前。
    assert_eq!(find(&log, "c1", 0, (0, 3)).as_deref(), Ok("一的输出"));
    assert_eq!(find(&log, "c2", 0, (0, 3)), Ok("长".repeat(100_000)));
    // 第二段从第 3 行起读到日志末尾；同一个编号照先后数。
    assert_eq!(
        find(&log, "c1", 0, (3, u64::MAX)).as_deref(),
        Ok("二的第一个")
    );
    assert_eq!(
        find(&log, "c1", 1, (3, u64::MAX)).as_deref(),
        Ok("二的第二个")
    );
}

#[test]
fn a_tool_output_outside_the_piece_is_not_taken_from_another_piece() {
    let log = log();
    let missing = find(&log, "c2", 0, (3, u64::MAX));
    assert!(missing.is_err(), "第二段里没有 c2：{missing:?}");
    let past = find(&log, "c1", 2, (3, u64::MAX));
    assert!(past.is_err(), "第二段里 c1 只有两个：{past:?}");
}
