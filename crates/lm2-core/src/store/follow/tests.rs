//! 跟着读的日志（LM-17）：每一次看到的和那时整份重扫一遍（`peek`）的逐行一样，几样标记也一样；没长的不再读，长了的只读多出来的
//! 那一截；被换掉、被截短的从头来。内容有中文、表情，最后一行有只写了一半的时候。

use std::io::Write;
use std::path::{Path, PathBuf};

use super::super::{Log, create, peek, root};
use super::Follow;
use crate::record;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/follow"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// 两份日志看到的一样：每一行、跳过的几段、压缩、环境说明、设置。
fn same(got: &Log, want: &Log, what: &str) {
    assert_eq!(got.len(), want.len(), "{what}：行数");
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for i in 0..want.len() {
        got.read(i, &mut a).unwrap();
        want.read(i, &mut b).unwrap();
        assert_eq!(a, b, "{what}：第 {i} 行");
    }
    let n = want.len();
    assert_eq!(got.skips(), want.skips(), "{what}：跳过的");
    assert_eq!(got.checkpoint(n), want.checkpoint(n), "{what}：压缩");
    assert_eq!(
        got.context_line(n),
        want.context_line(n),
        "{what}：环境说明"
    );
    assert_eq!(got.setting("model"), want.setting("model"), "{what}：模型");
    assert_eq!(
        got.compactions_in(0, n),
        want.compactions_in(0, n),
        "{what}：压缩几次"
    );
}

fn raw(path: &Path, bytes: &[u8]) {
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
}

#[test]
fn following_sees_what_a_full_rescan_sees() {
    let data = scratch("same");
    let s = create(&data, "f1", Path::new("/w"), "p/m").unwrap();
    let path = root(&data).join("f1/log.jsonl");
    let mut follow = Follow::new(&data, "f1");
    same(follow.log().unwrap(), &peek(&data, "f1").unwrap(), "空的");
    for round in 0..40 {
        match round % 5 {
            0 => s.append(&record::user_with(
                &format!("第{round}句🙂"),
                Some("环境说明"),
                None,
                &[],
            )),
            1 => s.append(&record::model(&format!("p/模型{round}"))),
            2 => s.append(&record::revert(round, &[(0, 1)])),
            3 => s.append(&record::compact(&record::Compaction {
                upto: s.len(),
                trigger: "clear".to_owned(),
                ..record::Compaction::default()
            })),
            _ => {
                // 别的进程写到一半：先半行，看一眼，再写完。
                raw(&path, "{\"k\":\"assistant\",\"text\":\"一半😀".as_bytes());
                same(follow.log().unwrap(), &peek(&data, "f1").unwrap(), "半行");
                raw(&path, "\"}\n".as_bytes());
                Ok(())
            }
        }
        .unwrap();
        same(
            follow.log().unwrap(),
            &peek(&data, "f1").unwrap(),
            &format!("第 {round} 圈"),
        );
    }
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}

/// 数读了几个字节：几 MB 的日志没长的，再看几十次一个字节都不读；长了一行的只读那一行。原来每看一次都整份读一遍。
#[test]
fn an_unchanged_log_is_not_read_again() {
    let data = scratch("bytes");
    let s = create(&data, "f2", Path::new("/w"), "p/m").unwrap();
    let line = record::user_with(&"很长的一句话🙂".repeat(2000), None, None, &[]);
    for _ in 0..200 {
        s.append(&line).unwrap();
    }
    let size = std::fs::metadata(root(&data).join("f2/log.jsonl"))
        .unwrap()
        .len();
    assert!(size > 5_000_000, "{size}");
    let mut follow = Follow::new(&data, "f2");
    assert_eq!(follow.log().unwrap().len(), 200);
    let first = follow.read();
    assert!(first >= size, "头一次整份读：{first}");
    for _ in 0..50 {
        assert_eq!(follow.log().unwrap().len(), 200);
    }
    assert_eq!(follow.read(), first, "没长的不再读");
    let short = record::end("completed", None);
    s.append(&short).unwrap();
    assert_eq!(follow.log().unwrap().len(), 201);
    assert_eq!(
        follow.read(),
        first + short.len() as u64 + 1,
        "只读多出来的那一行"
    );
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}

/// 被换掉（照改名换上另一份）、被截短的：从头整份读，看到的和整份重扫的一样。
#[test]
fn a_replaced_or_shortened_log_is_read_from_the_start() {
    let data = scratch("replaced");
    drop(create(&data, "f3", Path::new("/w"), "p/m").unwrap());
    let path = root(&data).join("f3/log.jsonl");
    raw(
        &path,
        "{\"k\":\"user\",\"text\":\"甲🙂\"}\n{\"k\":\"assistant\",\"text\":\"乙\"}\n".as_bytes(),
    );
    let mut follow = Follow::new(&data, "f3");
    assert_eq!(follow.log().unwrap().len(), 2);
    let next = root(&data).join("f3/log.jsonl.new");
    std::fs::write(&next, "{\"k\":\"user\",\"text\":\"换过的😀\"}\n".as_bytes()).unwrap();
    std::fs::rename(&next, &path).unwrap();
    same(follow.log().unwrap(), &peek(&data, "f3").unwrap(), "换掉");
    raw(
        &path,
        "{\"k\":\"assistant\",\"text\":\"接着写\"}\n".as_bytes(),
    );
    same(
        follow.log().unwrap(),
        &peek(&data, "f3").unwrap(),
        "换掉以后又长了",
    );
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(5)
        .unwrap();
    same(follow.log().unwrap(), &peek(&data, "f3").unwrap(), "截短");
    let _ = std::fs::remove_dir_all(data);
}
