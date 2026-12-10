//! 照 litemiyu `lm-heap/src/tests.rs` 的 macOS 那一支：放掉一堆小块以后调得了 [`super::trim`]、不崩。

#[test]
fn freed_small_blocks_can_be_given_back() {
    // 一堆小块（不走直接映射，留在系统的分配器里），放掉以后小块区里有一大片空着的。
    let blocks: Vec<Vec<u8>> = (0..32 * 1024)
        .map(|n| vec![(n % 251) as u8; 1024])
        .collect();
    assert_eq!(blocks.len(), 32 * 1024);
    drop(blocks);
    // 交回的是这一次还了多少字节算出来的，看分配器当时把这些块放在哪：这里只查调得了、不崩（同旧版）。
    let _released = super::trim();
}
