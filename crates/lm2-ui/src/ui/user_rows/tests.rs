//! 你说的话里的粘贴块（帮手四十）：原文只留一份，正文的行里复制时换回原文的那一块
//! 和块自己共用它，排多少遍都不另拷。

use std::cell::RefCell;

use crate::transcript::{Chip, Transcript};
use crate::ui::row_cache::{Plan, RowCache, build};
use crate::ui::test_support::Fixture;

#[test]
fn a_pasted_block_keeps_one_copy_of_its_text_in_the_rows() {
    let full = "粘贴的一行\n".repeat(20_000);
    let mut t = Transcript::default();
    t.user(
        "看看 [已粘贴 20000 行] 这个".into(),
        vec![Chip {
            label: "[已粘贴 20000 行]".into(),
            full: full.as_str().into(),
            image: false,
            file: None,
        }],
    );
    let f = Fixture::new();
    let cache = RefCell::new(RowCache::default());
    let rows = build(&t, &f.ctx(), &cache, Plan::all());
    let chip = &t.entries[0].pasted[0];
    let blocks: Vec<_> = rows.iter().flat_map(|r| r.copy_blocks().iter()).collect();
    assert!(!blocks.is_empty(), "收着的块复制时换回原文");
    for block in blocks {
        assert_eq!(&*block.text, &*chip.full);
        assert!(
            std::ptr::eq(block.text.as_ptr(), chip.full.as_ptr()),
            "行里那一份就是块的原文，不是另拷的一份"
        );
    }
}
