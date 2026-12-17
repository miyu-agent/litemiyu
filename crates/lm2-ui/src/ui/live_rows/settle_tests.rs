//! 流完的回答沿用流的时候排好的行（帮手一百一十六）：流完的那一帧不再把整段交给 pulldown-cmark 解析，定稿的行和整段重排
//! 出来的逐行逐格相等（字、样子、点中的东西、链接、复制、`<details>` 的状态），连装成的那一块（`Laid`）都一样；排的条件变了的
//! 照旧整段排；字不是往后接着长的（截短、换掉）照旧认得出来、排对。

use std::cell::RefCell;

use crate::config::Config;
use crate::core::{Block, EndReason, Push, Update};
use crate::markdown::PARSED;
use crate::transcript::{Kind, Transcript};
use crate::ui::row_cache::{Plan, RowCache, build};
use crate::ui::rows::{Row, Target, entry_parts};
use crate::ui::test_support::{Fixture, fresh_rows};

/// 一批回答：标题、列表、嵌套列表、表格、代码块、引用、链接、`<details>`、中文、表情、很长的一行。
fn docs() -> Vec<String> {
    let long = "很长的一行😀，".repeat(120);
    let one = format!(
        "# 一级标题\n\n第一段，说说做了什么😀。\n\n## 二级\n\n- 一\n- 二\n  - 嵌套的一\n  - 嵌套的二\n    1. 更深\n\n\
         1. 有序\n2. 第二\n\n| 名字 | 数 |\n|---|---:|\n| 甲 | 1 |\n| 乙😀 | 22 |\n\n```rust\nfn main() {{\n    \
         println!(\"你好\");\n}}\n```\n\n> 引用一段\n> 第二行\n\n看 [链接](https://example.com/x) 和 https://example.com/y。\n\n\
         <details>\n<summary>更多</summary>\n\n里面的字 **粗**\n\n</details>\n\n{long}\n\n<details open>\n<summary>第二个</summary>\n\n\
         展开着的😀\n\n</details>\n\n最后一段🎉"
    );
    let two: String = (0..40)
        .map(|k| {
            format!(
                "### 第 {k} 节\n\n第 {k} 段：把静态库挪到后面再链接，就不会丢符号😀。\n\n```sh\ncargo build --release # 第 {k} 次\n```\n\n"
            )
        })
        .collect();
    let three: String = (0..30)
        .map(|k| {
            format!(
                "段落 {k}，`代码` *强调* ~~删掉~~ 😀\n\n| a | b |\n|---|---|\n| {k} | 表情🎉 |\n\n<details>\n<summary>第 {k} 个</summary>\n\n藏着的字\n\n</details>\n\n"
            )
        })
        .collect();
    vec![
        one,
        format!("{two}收尾😀"),
        format!("{three}结尾🎉"),
        "短短一句😀".into(),
    ]
}

fn apply(t: &mut Transcript, pushes: Vec<Push>) {
    let texts = Config::builtin().expect("出厂的配置读得懂").text().clone();
    for p in pushes {
        t.update(Update::Push(p), &texts);
    }
}

fn start(t: &mut Transcript) {
    apply(
        t,
        vec![
            Push::Said {
                seq: 1,
                text: "说说😀".into(),
            },
            Push::TurnStarted(1, Some(1)),
            Push::BlockStart {
                index: 0,
                block: Block::Text,
            },
        ],
    );
}

/// 一行的每一样都一样。
fn same(a: &Row, b: &Row) -> bool {
    a.line == b.line
        && a.target == b.target
        && a.shade == b.shade
        && a.plain == b.plain
        && a.content_x == b.content_x
        && a.joined == b.joined
        && a.links == b.links
        && a.copy == b.copy
        && a.blank == b.blank
        && a.copy_blocks.len() == b.copy_blocks.len()
}

/// 照 `seed` 随机切段：切口先随机落在任意一个字节上（多字节字的中间也落），落在字中间的那一段只送到字的开头，剩下的
/// 半个字留到下一段（像解码时攒着没收全的字），所以字的中间和边上都切到。
fn chunks(text: &str, seed: u64, most: u64) -> Vec<&str> {
    let mut x = seed;
    let (mut from, mut out) = (0, Vec::new());
    while from < text.len() {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let mut to = (from + 1 + usize::try_from((x >> 33) % most).unwrap_or(0)).min(text.len());
        while !text.is_char_boundary(to) {
            to -= 1;
        }
        if to > from {
            out.push(&text[from..to]);
            from = to;
        }
    }
    out
}

/// 一帧：缓存的和整段重排的逐行比。
fn check(
    t: &Transcript,
    (live, whole): (&Fixture, &Fixture),
    cache: &RefCell<RowCache>,
    look: (u16, Option<Target>),
) {
    let mut ctx = live.ctx();
    (ctx.width, ctx.hover) = look;
    let mut want = whole.ctx();
    (want.width, want.hover) = look;
    let rows = build(t, &ctx, cache, Plan::all());
    let fresh = fresh_rows(&t.entries, &want);
    assert_eq!(rows.len(), fresh.len());
    for (k, (a, b)) in rows.iter().zip(&fresh).enumerate() {
        assert!(same(&a.to_row(), b), "第 {k} 行不一样：\n{a:?}\n{b:?}");
    }
}

/// 流一篇回答（每帧照 `look` 排一次），这一轮完了以后再排一帧：交回这一帧交给解析的字节数、流完以前记着的前一截多长。
/// 比过定稿的行和整段重排的逐行相等、装成的那一块也一样。
fn stream(doc: &str, seed: u64, flipped: &[usize], (width, lit): (u16, bool)) -> (usize, usize) {
    let (live, whole) = (Fixture::new(), Fixture::new());
    let cache = RefCell::new(RowCache::default());
    let mut t = Transcript::default();
    start(&mut t);
    let reply = t.entries.len() - 1;
    t.entries[reply].details = flipped.to_vec();
    for (frame, piece) in chunks(doc, seed, 97).into_iter().enumerate() {
        apply(
            &mut t,
            vec![Push::Delta {
                index: 0,
                text: piece.into(),
            }],
        );
        let hover = (frame % 13 == 7).then_some(Target::Details(reply, 0));
        check(&t, (&live, &whole), &cache, (60, hover));
    }
    let settled = live
        .md()
        .borrow()
        .live_settled(t.entries[reply].id)
        .unwrap_or(0);
    apply(&mut t, vec![Push::TurnEnded(EndReason::Completed)]);
    assert!(!t.entries[reply].live);
    let last = (width, lit.then_some(Target::Details(reply, 0)));
    PARSED.with(|c| c.set(0));
    check(&t, (&live, &whole), &cache, last);
    let parsed = PARSED.with(std::cell::Cell::get);
    // 装成的那一块：沿用的（缓存里记着的）和整段排的，每一样都一样。
    let mut ctx = live.ctx();
    (ctx.width, ctx.hover) = (last.0, None);
    let mut want = whole.ctx();
    want.width = last.0;
    let got = entry_parts(reply, &t.entries[reply], &ctx);
    let fresh = entry_parts(reply, &t.entries[reply], &want);
    assert_eq!(
        format!("{got:?}"),
        format!("{fresh:?}"),
        "装成的那一块不一样"
    );
    assert_eq!(t.entries[reply].kind, Kind::Reply);
    assert_eq!(live.md().borrow().live_len(), 0, "流完了放掉");
    (parsed, settled)
}

/// 红测试：流完的那一帧只把最后没定下来的那一截交给解析，不再整段排；定稿的行和整段排的一格不差。
#[test]
fn a_finished_reply_reuses_the_rows_laid_while_it_streamed() {
    // 数交给解析的字节：别的测试让共用的代数加一时流完那一帧会整段重排（FL-1），定住它。
    let _held = crate::theme::hold_generation();
    let mut reused = 0;
    for (k, doc) in docs().iter().enumerate() {
        let (parsed, settled) = stream(doc, 11 + k as u64, &[], (60, false));
        let text = doc.trim_matches('\n');
        // 一处都没切开的短回答：流的时候没记着，照旧整段排。
        if settled == 0 {
            assert_eq!(parsed, text.len(), "第 {k} 篇");
            continue;
        }
        reused += 1;
        assert!(settled * 2 > text.len(), "第 {k} 篇流的时候定下来了大半");
        assert_eq!(
            parsed,
            text.len() - settled,
            "第 {k} 篇流完时只把没定下来的那一截（{} 字节）交给解析",
            text.len() - settled
        );
    }
    assert_eq!(reused, 3, "三篇长的都沿用了");
}

/// 随机的切口、点过的 `<details>`、流完那一帧悬停在 `<details>` 上：每一种都和整段排一格不差。
#[test]
fn reused_rows_match_the_whole_layout_at_random_cuts() {
    for (k, doc) in docs().iter().enumerate() {
        for seed in [1u64, 2, 3, 4, 5] {
            let flipped: &[usize] = if seed % 2 == 0 { &[0] } else { &[] };
            stream(doc, seed * 100 + k as u64, flipped, (60, seed == 3));
        }
    }
}

/// 流完那一帧换了宽：流的时候排的不算，照旧整段排，排对。
#[test]
fn a_changed_width_at_the_end_lays_the_whole_reply_again() {
    let doc = &docs()[1];
    let (parsed, _) = stream(doc, 9, &[], (41, false));
    assert!(
        parsed >= doc.len() / 2,
        "换了宽照整段排，交给解析 {parsed} 字节"
    );
}

/// 内核截掉回答的后一截（截口落在多字节字的中间、落在已经定下来的那一截里）：照截过的字排对，流完也对。
#[test]
fn a_cut_inside_the_settled_part_is_laid_again() {
    let doc = &docs()[1];
    let (live, whole) = (Fixture::new(), Fixture::new());
    let cache = RefCell::new(RowCache::default());
    let mut t = Transcript::default();
    start(&mut t);
    for piece in chunks(doc, 5, 61) {
        apply(
            &mut t,
            vec![Push::Delta {
                index: 0,
                text: piece.into(),
            }],
        );
        check(&t, (&live, &whole), &cache, (60, None));
    }
    // 截在一个汉字的第二个字节上。
    let at = doc.find("第 7 段").expect("有第 7 段") + "第".len() - 1;
    apply(&mut t, vec![Push::Cut(vec![(0, at)])]);
    assert!(t.entries.last().is_some_and(|e| e.text.len() < at));
    check(&t, (&live, &whole), &cache, (60, None));
    apply(&mut t, vec![Push::TurnEnded(EndReason::Completed)]);
    check(&t, (&live, &whole), &cache, (60, None));
}

/// 还在流的回答的字被换掉（从头换了、中间变了，改的一方把 `rewrites` 加一）：照新的字排对，接着流、流完也对。
#[test]
fn a_reply_rewritten_while_it_streams_is_laid_again() {
    let doc = &docs()[2];
    let edits: [(&str, &str); 2] = [("段落 0", "开头换了😀"), ("段落 9，", "段落九，")];
    for (from, to) in edits {
        let (live, whole) = (Fixture::new(), Fixture::new());
        let cache = RefCell::new(RowCache::default());
        let mut t = Transcript::default();
        start(&mut t);
        let reply = t.entries.len() - 1;
        let mid = (doc.len() / 2..)
            .find(|&i| doc.is_char_boundary(i))
            .unwrap_or(doc.len());
        let (head, rest) = doc.split_at(mid);
        for piece in chunks(head, 3, 61) {
            apply(
                &mut t,
                vec![Push::Delta {
                    index: 0,
                    text: piece.into(),
                }],
            );
            check(&t, (&live, &whole), &cache, (60, None));
        }
        assert!(live.md().borrow().live_len() == 1, "流着时记着前一截");
        let entry = &mut t.entries[reply];
        entry.text = entry.text.replacen(from, to, 1);
        entry.rewrites += 1;
        check(&t, (&live, &whole), &cache, (60, None));
        for piece in chunks(rest, 4, 61) {
            apply(
                &mut t,
                vec![Push::Delta {
                    index: 0,
                    text: piece.into(),
                }],
            );
            check(&t, (&live, &whole), &cache, (60, None));
        }
        apply(&mut t, vec![Push::TurnEnded(EndReason::Completed)]);
        check(&t, (&live, &whole), &cache, (60, None));
    }
}

/// 红测试（LR-1）：很长的回答流完时，流的时候排好的几块照旧引用，后面接上最后那一截，不再接成一整块（接的时候新旧两份同时在，
/// 整篇那么大的一份白占一倍）；一行行看和整段排的一格不差。
#[test]
fn a_long_finished_reply_keeps_the_blocks_laid_while_it_streamed() {
    // 别的测试让共用的代数加一时流完那一帧会整段重排（FL-1），定住它。
    let _held = crate::theme::hold_generation();
    let doc: String = (0..1400)
        .map(|k| {
            format!(
                "### 第 {k} 节\n\n第 {k} 段：把静态库挪到后面再链接，就不会丢符号😀。\n\n```sh\ncargo build --release # 第 {k} 次\n```\n\n"
            )
        })
        .collect::<String>()
        + "收尾😀";
    assert!(doc.len() > 2 * super::STEP);
    let (live, whole) = (Fixture::new(), Fixture::new());
    let cache = RefCell::new(RowCache::default());
    let mut t = Transcript::default();
    start(&mut t);
    let reply = t.entries.len() - 1;
    for piece in chunks(&doc, 21, 4000) {
        apply(
            &mut t,
            vec![Push::Delta {
                index: 0,
                text: piece.into(),
            }],
        );
        check(&t, (&live, &whole), &cache, (60, None));
    }
    let mut ctx = live.ctx();
    ctx.width = 60;
    let streamed = entry_parts(reply, &t.entries[reply], &ctx);
    apply(&mut t, vec![Push::TurnEnded(EndReason::Completed)]);
    check(&t, (&live, &whole), &cache, (60, None));
    let got = entry_parts(reply, &t.entries[reply], &ctx);
    assert!(got.len() > 1, "流完的长回答是几块，不是接成的一整块");
    assert!(
        streamed
            .iter()
            .any(|part| std::rc::Rc::ptr_eq(part, &got[0])),
        "头一块就是流的时候排好的那一块"
    );
}
