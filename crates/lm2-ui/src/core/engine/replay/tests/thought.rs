//! 重放的思考什么时候停表（CT-12）。

use super::*;

/// 重开会话时思考写的用时同现场（2026-12-16 帮手一百五十八，实测终端现场「已思考 · 0.7s」、`-c` 重开以后 0.4s）：现场在下一块
/// （回答的字、调用）开始时停表（`transcript/blocks.rs` 的 `close_open_blocks`），重放原来照思考最后一段到的时刻停。日志照模拟器上
/// 一次真实的回答（h158 runs/new-times：想了五段，停 0.3 秒，再写调用）。
#[test]
fn a_replayed_thought_stops_when_the_next_block_starts() {
    let line = r#"{"k":"assistant","reasoning":"第0段思考🤔。","calls":[{"id":"c1","name":"shell","args":"{\"command\":\"sleep 0.1\"}"}],"usage":{"input":10,"output":2,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":1,"first":5,"ms":1304,"spans":[[0,5,403],[2,703,1204]],"at":1797361372711}"#;
    let line = line.as_bytes();
    let mut replay = Replay::new(false);
    let mut out = Vec::new();
    replay.read(1, Record::parse(line, false).expect("读得懂"), &mut out);
    // 思考那一块收起的地方：它自己的 `BlockEnd`，或者下一块的 `BlockStart`（界面开下一块时收起开着的块）。
    let ended = out
        .iter()
        .position(|p| matches!(p, Push::BlockEnd(0) | Push::BlockStart { index: 1.., .. }))
        .expect("思考那一块收了");
    let stopped = out[..ended]
        .iter()
        .rev()
        .find_map(|p| match p {
            Push::Clock(Some(at)) => Some(at.as_millisecond()),
            _ => None,
        })
        .expect("收以前垫了钟");
    let sent = 1_797_361_372_711 - 1304;
    assert_eq!(
        stopped,
        sent + 703,
        "到调用开始写的那一刻（不是最后一段思考 {}）",
        sent + 403
    );
}
