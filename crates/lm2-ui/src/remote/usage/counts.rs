//! 用量明细里压缩了几次、意外断了几次缓存（2026-12-04 帮手四十四）：和终端的侧边栏（`transcript/cache.rs`）收同样的推送数出
//! 同样的数；看着跑的回合交来的事（`Book::event`）同终端的 `relay.rs` 推的那几样数法一样。

use std::sync::Arc;

use lm2_core::record::Usage as Spent;
use lm2_core::turn::Event;

use super::{Book, Words};
use crate::config::Config;
use crate::core::{Push, Update};
use crate::transcript::Transcript;

fn book() -> Book {
    let words = Arc::new(Words::load("zh").expect("编进程序的字读得懂"));
    Book::new(words, None, (Some(1_000_000), Some(850_000)))
}

fn sent(seen: u64, changed: bool) -> Push {
    Push::Sent {
        seen,
        changed,
        summary: false,
    }
}

#[test]
fn the_counts_follow_the_terminal_sidebar() {
    let pushes = [
        sent(1, false),
        sent(3, true),
        Push::Compacted { clear: false },
        sent(5, true),
        sent(7, true),
        Push::Reverted {
            turns: vec![5],
            seq: 9,
            cause: None,
        },
        sent(9, true),
        Push::Compacted { clear: true },
        sent(11, false),
    ];
    let texts = Config::builtin().unwrap().text().clone();
    let mut terminal = Transcript::default();
    let mut b = book();
    for p in &pushes {
        terminal.update(Update::Push(p.clone()), &texts);
        b.push(p.clone());
    }
    let session = b.session();
    assert_eq!(
        (
            session["compactions"].as_u64(),
            session["cacheBreaks"].as_u64()
        ),
        (
            Some(terminal.cache.compactions),
            Some(terminal.cache.breaks)
        ),
        "{session}"
    );
    assert_eq!((terminal.cache.compactions, terminal.cache.breaks), (2, 2));
}

#[test]
fn a_live_turn_counts_the_same_way() {
    let mut b = book();
    let spent = Spent::default();
    for e in [
        Event::Request {
            seen: 1,
            changed: false,
        },
        Event::Request {
            seen: 3,
            changed: true,
        },
        Event::Compacted {
            before: 9_000,
            after: 1_000,
            usage: &spent,
            prepared: false,
        },
        Event::Request {
            seen: 5,
            changed: true,
        },
    ] {
        b.event(&e, "fake/模型🙂");
    }
    b.cleared();
    let session = b.session();
    assert_eq!(
        session["compactions"].as_u64(),
        Some(2),
        "压缩一次、清空一次（同终端）：{session}"
    );
    assert_eq!(
        session["cacheBreaks"].as_u64(),
        Some(1),
        "压缩以后那一次不算：{session}"
    );
}
