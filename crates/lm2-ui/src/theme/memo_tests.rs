//! 记下的生成结果（`memo.rs`）：记下的和现算的逐格一样；坏的、旧版本写的、和输入对不上的不用，照常重算。

use super::super::ground::{Choice, Mode};
use super::super::seen::{Colors, Ground, Seen};
use super::{Held, key, line, parse};

/// 一份常见的终端 16 色（VS Code 的深色那一套）、Tokyo Night（kitty 出厂那一份）。
const CODE: Colors = [
    (0x00, 0x00, 0x00),
    (0xcd, 0x31, 0x31),
    (0x0d, 0xbc, 0x79),
    (0xe5, 0xe5, 0x10),
    (0x24, 0x72, 0xc8),
    (0xbc, 0x3f, 0xbc),
    (0x11, 0xa8, 0xcd),
    (0xe5, 0xe5, 0xe5),
    (0x66, 0x66, 0x66),
    (0xf1, 0x4c, 0x4c),
    (0x23, 0xd1, 0x8b),
    (0xf5, 0xf5, 0x43),
    (0x3b, 0x8e, 0xea),
    (0xd6, 0x70, 0xd6),
    (0x29, 0xb8, 0xdb),
    (0xff, 0xff, 0xff),
];
const TOKYO: Colors = [
    (0x15, 0x16, 0x1e),
    (0xf7, 0x76, 0x8e),
    (0x9e, 0xce, 0x6a),
    (0xe0, 0xaf, 0x68),
    (0x7a, 0xa2, 0xf7),
    (0xbb, 0x9a, 0xf7),
    (0x7d, 0xcf, 0xff),
    (0xa9, 0xb1, 0xd6),
    (0x41, 0x48, 0x68),
    (0xf7, 0x76, 0x8e),
    (0x9e, 0xce, 0x6a),
    (0xe0, 0xaf, 0x68),
    (0x7a, 0xa2, 0xf7),
    (0xbb, 0x9a, 0xf7),
    (0x7d, 0xcf, 0xff),
    (0xc0, 0xca, 0xf5),
];

fn seens() -> Vec<Seen> {
    let dark = Ground::of((0xe5, 0xe5, 0xe5), (0x1a, 0x1b, 0x26));
    let light = Ground::of((0x34, 0x3b, 0x58), (0xe1, 0xe2, 0xe7));
    let mut all = Vec::new();
    for sixteen in [CODE, TOKYO] {
        for ground in [dark, light] {
            all.push(Seen {
                sixteen: Some(sixteen),
                ground: Some(ground),
                truecolor: true,
            });
        }
    }
    // 一个都不合格（全灰）：挑不出主色，记成 `none`。
    all.push(Seen {
        sixteen: Some([(0x80, 0x80, 0x80); 16]),
        ground: Some(dark),
        truecolor: true,
    });
    all
}

fn choices() -> Vec<Choice> {
    let mut all = Vec::new();
    for mode in [Mode::Auto, Mode::Dark, Mode::Light] {
        for ground in [true, false] {
            all.push(Choice { mode, ground });
        }
    }
    all
}

/// 存下的和现算的逐格比：每一种输入现算一遍，写成记录、读回来，一格不差；输入写成的那一行也原样读回来。
#[test]
fn what_is_kept_is_what_would_be_made() {
    let mut made_some = 0;
    for seen in seens() {
        for choice in choices() {
            let dark = choice.dark(seen.ground.map(|g| g.dark));
            let made = super::super::generate(seen, choice, dark);
            made_some += usize::from(made.is_some());
            let held = Held {
                key: key(seen, choice, dark),
                made,
                fresh: true,
            };
            let text = line(&held).expect("生成的每一格都是真颜色，记得下");
            let (back_key, back) = parse(&text).expect("读得回来");
            assert_eq!(back_key, held.key);
            assert_eq!(back, made, "{seen:?} {choice:?}");
        }
    }
    assert!(made_some >= 24, "常见的终端颜色挑得出主色：{made_some}");
}

/// 输入不一样，那一行就不一样（终端颜色、明暗、铺不铺底色哪一样变了都重算）。
#[test]
fn any_change_of_input_changes_the_key() {
    let mut keys = Vec::new();
    for seen in seens() {
        for choice in choices() {
            for dark in [true, false] {
                keys.push(key(seen, choice, dark));
            }
        }
    }
    let n = keys.len();
    keys.sort();
    keys.dedup();
    // 只有 `mode` 不同的几种输入同一行（`mode` 只经 `dark` 起作用）：去重以后是 5 份颜色 × 2 种明暗 × 2 种铺法。
    assert_eq!(keys.len(), n / 3, "{keys:#?}");
}

/// 坏的、旧版本写的、少一格多一格的、多一行的：都当没有，起来照常重算。
#[test]
fn broken_or_old_records_are_ignored() {
    let seen = seens()[0];
    let choice = Choice::DEFAULT;
    let dark = choice.dark(seen.ground.map(|g| g.dark));
    let held = Held {
        key: key(seen, choice, dark),
        made: super::super::generate(seen, choice, dark),
        fresh: true,
    };
    let good = line(&held).expect("记得下");
    let (head, colors) = good.split_once('\n').expect("两行");
    let colors = colors.trim_end();
    let fewer = colors.rsplit_once(' ').expect("好几格").0;
    let older = format!("v0{}", head.trim_start_matches(|c| c != ' '));
    for junk in [
        String::new(),
        "中文😀".to_owned(),
        head.to_owned(),
        format!("{head}\n{fewer}\n"),
        format!("{head}\n{colors} #000000\n"),
        format!("{head}\n{}\n", colors.replacen('#', "#zz", 1)),
        format!("{head}\n{colors}\n多一行\n"),
        format!("{older}\n{colors}\n"),
    ] {
        assert_eq!(parse(&junk), None, "{junk:?}");
    }
    assert!(parse(&good).is_some());
}
