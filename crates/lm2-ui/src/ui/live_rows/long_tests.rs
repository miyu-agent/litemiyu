//! 很长的回答定稿时少留一整份临时的行（LR-1）：切不开的长列表排出来一行装一行，不先攒成一整份；流完的长回答沿用流的时候
//! 排好的几块，不再接成一整块。排出来的和一口气整段排的每一样都一样。

use crate::markdown::{self, Kit};
use crate::transcript::{Kind, Transcript};
use crate::ui::rows::{PACKED_MOST, entry_parts, md_laid};
use crate::ui::test_support::Fixture;

/// 一百多 kB 的连续列表（一个列表从头到尾，没有能切的地方），`crlf` 的用回车换行；结尾是中文和表情。
fn long_list(crlf: bool) -> String {
    let mut out = String::new();
    let mut k = 0;
    while out.len() < 2 * super::STEP + 1024 {
        k += 1;
        out.push_str(&format!("- **第{k}行**: `abc` 值😀\n- B: {k}\n\n"));
    }
    out.push_str("- 最后一项是中文😀");
    if crlf {
        out = out.replace('\n', "\r\n");
    }
    out
}

/// 照一口气整段排装成的一块（对照）。
fn want(
    index: usize,
    text: &str,
    flipped: &[usize],
    ctx: &crate::ui::rows::Ctx,
) -> (String, usize) {
    let kit = Kit {
        languages: ctx.config.languages(),
        scripts: ctx.config.scripts(),
        labels: &ctx.config.text().markdown,
        tab: ctx.config.layout.tab,
        addresses: ctx.addresses,
    };
    let lines = markdown::render(text.trim_matches('\n'), ctx.width, &kit, flipped);
    let all = lines.len();
    (format!("{:?}", md_laid(index, lines, ctx, false)), all)
}

/// 红测试：切不开的长列表、后来才有的定义（整段排）、收着的 `<details>` 里的长列表，整段排时原来每一截加倍重排、最后一截的行
/// 一次全造出来再装（`md_pack` 一次交来整篇的行，512 KiB 的列表攒出来二十来 MB）；现在余下的一口气排完、排出来一行装一行。
/// 装出来的和一口气整段排的每一样都一样（点过的 `<details>` 也一样）。
#[test]
fn a_long_reply_that_does_not_split_is_packed_line_by_line() {
    let f = Fixture::new();
    let ctx = f.ctx();
    let list = long_list(false);
    let body: String = (0..1200)
        .map(|k| {
            format!(
                "## 第{k}节😀\n\n看 [甲] 和[^注]。\n\n<details>\n<summary>第{k}个</summary>\n\n藏着的字\n\n</details>\n\n"
            )
        })
        .collect();
    let texts = [
        list.clone(),
        long_list(true),
        format!("{body}{list}\n\n[甲]: https://example.com/a\n\n[^注]: 注😀"),
        format!("{list}\n\n{body}结尾😀"),
        format!("开头\n\n<details>\n<summary>很长的</summary>\n\n{list}\n\n</details>\n\n结尾😀"),
    ];
    for (n, text) in texts.iter().enumerate() {
        // 点过的 `<details>` 只在有 `<details>` 的几篇上再排一遍。
        let flips = if text.contains("<details>") {
            vec![vec![], vec![0, 3]]
        } else {
            vec![vec![]]
        };
        for flipped in flips {
            let mut t = Transcript::default();
            t.note(Kind::Reply, text.clone());
            let index = t.entries.len() - 1;
            t.entries[index].details.clone_from(&flipped);
            PACKED_MOST.with(|most| most.set(0));
            let got = entry_parts(index, &t.entries[index], &ctx);
            let most = PACKED_MOST.with(std::cell::Cell::get);
            let (want, all) = want(index, &t.entries[index].text, &flipped, &ctx);
            assert_eq!(got.len(), 1, "第 {n} 篇装成一块");
            assert_eq!(format!("{:?}", got[0]), want, "第 {n} 篇和整段排的一样");
            assert!(
                most * 3 < all,
                "第 {n} 篇排出来一行装一行：一次交来 {most} 行，整段 {all} 行"
            );
        }
    }
}
