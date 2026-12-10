//! 很长的一篇回答整段排时一截截排、装进同一块（审计 L-1）：装出来的和一口气整段排的每一样都一样，一次只造一截的行。

use crate::markdown::{self, Kit};
use crate::transcript::{Kind, Transcript};
use crate::ui::rows::{PACKED_MOST, entry_parts, md_laid};
use crate::ui::test_support::Fixture;

/// 三百多 kB 的回答：标题、段落、表格、代码块、列表、`<details>`，中文、表情，结尾是中文和表情。
fn long_reply() -> String {
    let mut out = String::from("😀开头一句。\n\n");
    let mut k = 0;
    while out.len() < 300 * 1024 {
        k += 1;
        out.push_str(&format!(
            "## 第{k}节😀\n\n一段话，说一说第{k}件事，带**加粗**和`代码`，还有[链接](https://example.com/{k})。\n\n\
             | 名字 | 数 |\n|---|---:|\n| 甲{k} | {k} |\n| 乙😀 | 22 |\n\n```rust\nfn f{k}() {{\n    println!(\"{k}\");\n}}\n```\n\n\
             - 一\n- 二😀\n\n<details>\n<summary>点开第{k}个</summary>\n\n里面的字\n\n</details>\n\n"
        ));
    }
    out.push_str("结尾是中文😀");
    out
}

#[test]
fn a_long_reply_is_laid_in_steps_into_the_same_block() {
    let f = Fixture::new();
    let ctx = f.ctx();
    let mut t = Transcript::default();
    let text = long_reply();
    t.note(Kind::Reply, text.clone());
    let index = t.entries.len() - 1;
    PACKED_MOST.with(|most| most.set(0));
    let got = entry_parts(index, &t.entries[index], &ctx);
    let most = PACKED_MOST.with(std::cell::Cell::get);
    let kit = Kit {
        languages: ctx.config.languages(),
        scripts: ctx.config.scripts(),
        labels: &ctx.config.text().markdown,
        tab: ctx.config.layout.tab,
        addresses: ctx.addresses,
    };
    let lines = markdown::render(text.trim_matches('\n'), ctx.width, &kit, &[]);
    let all = lines.len();
    let want = md_laid(index, lines, &ctx, false);
    assert_eq!(got.len(), 1, "装成一块");
    assert_eq!(
        format!("{:?}", got[0]),
        format!("{want:?}"),
        "和整段排的一样"
    );
    assert!(
        most * 3 < all,
        "一次只造一截的行：最多一次 {most} 行，整段 {all} 行"
    );
}
