//! 建索引时只核对、不解码（`entry::model` 的 `skim`，2026-11-28 帮手六十六）：对每一个模型，坏没坏、家族和整个读出来的一样。
//!
//! 模型取自裁出来的真目录；另把每一格的值随机换成别的种类（字换成数、数换成字、`null`、数组、对象、负数、小数、超大的数、
//! 带转义和多字节的字），一格、几格一起换，看两种读法认的坏没坏一样。

use std::cell::Cell;

use lm2_json::{Reader, Token};

use super::entry::model;
use super::tests::TRIMMED;

/// 两种读法读 `text` 这一个模型：坏没坏、家族都要一样；读法报的错（不是合法的 JSON）也要都报或者都不报。
fn same(text: &[u8]) {
    let mut a = text;
    let mut b = text;
    let full = model(&mut Reader::new(&mut a), false);
    let skim = model(&mut Reader::new(&mut b), true);
    match (full, skim) {
        (Ok(full), Ok(skim)) => assert_eq!(
            full.map(|i| i.family),
            skim.map(|i| i.family),
            "{}",
            String::from_utf8_lossy(text)
        ),
        (Err(_), Err(_)) => {}
        (full, skim) => panic!(
            "一个读得了一个读不了：{:?} {:?} {}",
            full.is_ok(),
            skim.is_ok(),
            String::from_utf8_lossy(text)
        ),
    }
}

/// 裁出来的真目录里每个模型的原文。
fn models() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut src = TRIMMED.as_bytes();
    let mut r = Reader::new(&mut src);
    r.object(&mut |_, r| {
        r.object(&mut |k, r| {
            if k != "models" || r.peek()? != Some(Token::BeginObject) {
                return r.skip();
            }
            r.object(&mut |_, r| {
                let start = r.offset() as usize;
                r.skip()?;
                out.push(TRIMMED.as_bytes()[start..r.offset() as usize].to_vec());
                Ok(())
            })
        })
    })
    .expect("读得了");
    out
}

/// 换进去的值。
const SWAPS: &[&str] = &[
    "null",
    "1",
    "-1",
    "2.5",
    "1e400",
    "18446744073709551616",
    "true",
    "false",
    "\"字\"",
    "\"\"",
    "\"a\\n\\u4e2d\\ud83d\\ude00b\"",
    "\"😀e\u{301}中\"",
    "[]",
    "[\"text\",\"image\"]",
    "[1,null]",
    "{}",
    "{\"type\":\"effort\",\"values\":[\"low\",\"none\"]}",
    "{\"tier\":{\"type\":\"context\",\"size\":5}}",
    "[{\"type\":\"toggle\"}]",
    "[{\"type\":null}]",
    "[{\"values\":null,\"type\":\"effort\"}]",
    "{\"input\":\"x\",\"context\":-5}",
    "{\"npm\":3}",
    "{\"field\":7}",
];

/// 把 `text` 里每一个「键 : 值」的值的位置（第一层和下一层）找出来。
fn values(text: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut src = text;
    let mut r = Reader::new(&mut src);
    let _ = r.object(&mut |_, r| {
        let start = r.offset();
        let nested = r.peek()? == Some(Token::BeginObject);
        if nested {
            r.object(&mut |_, r| {
                let s = r.offset();
                r.skip()?;
                out.push((s as usize, r.offset() as usize));
                Ok(())
            })?;
        } else {
            r.skip()?;
        }
        out.push((start as usize, r.offset() as usize));
        Ok(())
    });
    out
}

#[test]
fn skimming_a_model_finds_it_broken_exactly_when_reading_it_whole_does() {
    let all = models();
    assert!(all.len() > 20, "{}", all.len());
    let seen = Cell::new(0);
    let mut rng = 0x6666_u64;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    for text in &all {
        same(text);
        let spots = values(text);
        // 每一格各换成每一种。
        for &(s, e) in &spots {
            for swap in SWAPS {
                let mut t = text[..s].to_vec();
                // 值前面的空白不算进值里：位置照读法的 offset，它停在值的第一个字节上。
                t.extend_from_slice(swap.as_bytes());
                t.extend_from_slice(&text[e..]);
                same(&t);
                seen.set(seen.get() + 1);
            }
        }
        // 随机几格一起换。
        for _ in 0..30 {
            let mut t = text.clone();
            let mut picks: Vec<(usize, usize)> = (0..3)
                .map(|_| spots[(next() % spots.len() as u64) as usize])
                .collect();
            picks.sort();
            picks.dedup();
            // 从后往前换，前面的位置不变；重叠的（外层的对象和它里面的一格）只换外层。
            let mut last = usize::MAX;
            for &(s, e) in picks.iter().rev() {
                if e > last {
                    continue;
                }
                let swap = SWAPS[(next() % SWAPS.len() as u64) as usize];
                t.splice(s..e, swap.bytes());
                last = s;
            }
            same(&t);
        }
    }
    assert!(seen.get() > 1000, "{}", seen.get());
}
