//! 清单丁 6（2026-11-28 帮手八十三）：两个进程同时往同一份 `history.jsonl` 追加、同时重写，各一千次：一行不丢、不多，每一行都
//! 读得懂。重写时整份留着（不丢掉旧的）：文件里少了谁的哪一句，就是被别人的重写盖掉了。
//!
//! 两个进程是这个测试程序自己（照环境变量当「追加、重写的那一个」跑 [`history_race_child`]）。

use std::path::{Path, PathBuf};
use std::process::Command;

use super::super::{Saved, Sent, now, parse};
use super::Read;
use crate::input::Draft;

/// 每个进程追加、重写几次。
const ROUNDS: usize = 1000;
const PATH: &str = "LM2_HISTORY_RACE_PATH";
const TAG: &str = "LM2_HISTORY_RACE_TAG";

fn line(tag: &str, i: usize) -> String {
    format!("{tag}-{i}-输入历史😀")
}

/// 读整份、整份重写（同 `past.rs` 的 `spots` 读法，只是一句都不丢）。
fn rewrite_all(path: &Path) {
    let Ok(mut file) = std::fs::File::open(path) else {
        return;
    };
    let mut text = String::new();
    if std::io::Read::read_to_string(&mut file, &mut text).is_err() {
        return;
    }
    let read = Read::of(&file, text.rfind('\n').map_or(0, |i| i + 1));
    let all: Vec<Sent> = text.lines().filter_map(parse).collect();
    Saved::at(Some(path.to_path_buf())).rewrite(path, &all, read);
}

/// 子进程：追加一句、整份重写一次，一千遍。父进程没设环境变量时什么都不做。
#[test]
#[ignore = "由 two_processes_appending_and_rewriting_lose_nothing 当子进程起"]
fn history_race_child() {
    let (Ok(path), Ok(tag)) = (std::env::var(PATH), std::env::var(TAG)) else {
        return;
    };
    let path = PathBuf::from(path);
    for i in 0..ROUNDS {
        // 每一次换一份：留着的打开的文件（`files`）不跟着重写攒到上千份。
        let saved = Saved::at(Some(path.clone()));
        let sent = Sent {
            draft: Draft::plain(&line(&tag, i)),
            at: now(),
            words: false,
        };
        // 不拿锁写的、正好被别人接过去的交回 `None`（这一句不知道在文件哪一行），照样算记下了：父进程照文件查。
        let _ = saved.append(&sent);
        rewrite_all(&path);
    }
}

#[test]
fn two_processes_appending_and_rewriting_lose_nothing_两个窗口不丢() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/lm2-ui-tests")
        .join(format!("history-race-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("history.jsonl");
    let me = std::env::current_exe().unwrap();
    let children: Vec<_> = ["甲", "乙"]
        .iter()
        .map(|tag| {
            Command::new(&me)
                .args([
                    "--exact",
                    "input::saved::rewrite::race_tests::history_race_child",
                    "--ignored",
                    "--test-threads=1",
                ])
                .env(PATH, &path)
                .env(TAG, tag)
                .spawn()
                .expect("起得了子进程")
        })
        .collect();
    for mut child in children {
        assert!(child.wait().unwrap().success(), "子进程没跑完");
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for row in text.lines() {
        let sent = parse(row).unwrap_or_else(|| panic!("文件坏了，读不懂这一行：{row:?}"));
        assert!(
            seen.insert(sent.draft.text.clone()),
            "多了一句：{}",
            sent.draft.text
        );
    }
    let lost: Vec<String> = ["甲", "乙"]
        .iter()
        .flat_map(|tag| (0..ROUNDS).map(move |i| line(tag, i)))
        .filter(|l| !seen.contains(l))
        .collect();
    assert!(
        lost.is_empty(),
        "丢了 {} 句，头几句：{:?}",
        lost.len(),
        &lost[..lost.len().min(5)]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 集成门禁里机器忙的时候丢过相邻的两行（2026-11-29）：重写的一方拿着锁被调度走超过半秒，另一方等不到锁、不拿锁追加，正好
/// 落在重写读完尾巴到改名之间，写进了被换下去的那一份。这里用口子让重写停在改名以前，这时追加一句（等半秒拿不到锁，不拿锁写），
/// 再放重写往下走：这一句还在，不多不少。
///
/// 重写拿不到独占锁的那一次照设计不重写（`rewrite.rs`）：同一个测试程序里别的测试正在起子进程时，`fork` 出来、还没 `exec` 的
/// 子进程手里有一份开着的锁文件，连带着它的共享锁（锁跟着打开的文件走，不跟着进程走），这时重写一下就退了，口子不会被调。原来
/// 只重写一次、等口子 30 秒，机器忙时红过一遍（2026-11-30 帮手九十七）。现在没停在口子上就再重写一次，直到停住为止。
#[test]
fn an_append_without_the_lock_before_the_rename_is_kept_改名前不拿锁追加() {
    use lm2_core::mpsc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/lm2-ui-tests")
        .join(format!("history-unlocked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("history.jsonl");
    let sent = |text: &str| Sent {
        draft: Draft::plain(text),
        at: now(),
        words: false,
    };
    Saved::at(Some(path.clone())).append(&sent("先有的一句😀"));
    let (paused, wait_paused) = mpsc::channel::<()>();
    let (go, wait_go) = mpsc::channel::<()>();
    let wait_go = std::sync::Mutex::new(wait_go);
    let held = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&held);
    *super::hold::BEFORE_RENAME.lock().unwrap() = Some((
        path.clone(),
        Box::new(move || {
            stopped.store(true, Ordering::SeqCst);
            let _ = paused.send(());
            // 等到放行；这边红了、`go` 跟着放掉的，`recv` 交回错，重写照常往下走，不挂住。
            let _ = wait_go.lock().unwrap().recv();
        }),
    ));
    // 机器再忙也够：一次重写只有几毫秒，这里等的是别的测试起的子进程 `exec` 掉手里那一份锁文件。
    let limit = Duration::from_secs(120);
    let rewriting = {
        let (path, held) = (path.clone(), Arc::clone(&held));
        std::thread::Builder::new()
            .name("重写".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let until = Instant::now() + limit;
                let mut tries = 0u32;
                loop {
                    tries += 1;
                    rewrite_all(&path);
                    if held.load(Ordering::SeqCst) || Instant::now() > until {
                        return tries;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            })
            .expect("起得了线程")
    };
    wait_paused
        .recv_timeout(limit + Duration::from_secs(30))
        .expect("重写停在改名以前");
    // 重写拿着独占锁：这一句等半秒拿不到锁，不拿锁写进还没换下去的那一份。
    Saved::at(Some(path.clone())).append(&sent("改名以前追加的一句"));
    go.send(()).unwrap();
    let tries = rewriting.join().unwrap();
    *super::hold::BEFORE_RENAME.lock().unwrap() = None;
    let text = std::fs::read_to_string(&path).unwrap();
    let rows: Vec<String> = text
        .lines()
        .map(|row| {
            parse(row)
                .unwrap_or_else(|| panic!("读不懂：{row:?}"))
                .draft
                .text
        })
        .collect();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        rows,
        ["先有的一句😀", "改名以前追加的一句"],
        "一句不丢、不多（重写了 {tries} 次才停在改名以前）"
    );
}
