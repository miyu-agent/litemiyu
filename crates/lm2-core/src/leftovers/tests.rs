//! 清残留的临时文件（2026-11-28 帮手八十五）：只删名字确切对得上、进程已经不在的；别的一律留着。

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::sweep;
use crate::setup::Paths;

const ME: u32 = 1000;
const LIVE: u32 = 2000;
const DEAD: u32 = 3000;

fn alive(pid: u32) -> bool {
    pid == LIVE
}

fn put(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "残留🙂").unwrap();
}

/// 把修改时刻往前拨 `ago`。
fn age(path: &Path, ago: Duration) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - ago).unwrap();
}

/// 两天：比哪一种的「多久没动」都长。
const OLD: Duration = Duration::from_secs(2 * 24 * 60 * 60);

#[test]
fn only_exact_names_of_dead_processes_are_removed() {
    let s = crate::fs::tests::Scratch::new("leftovers");
    let paths = Paths::under(&s.0);
    let models = paths.cache.join("models");
    let blobs = paths.data.join("blobs");
    let pasted = paths.cache.join("tui/pasted");
    let gone = [
        models.join(format!(".models-dev.json.{DEAD}-0.tmp")),
        models.join(format!(".models-dev.index.{DEAD}-7.tmp")),
        models.join(format!(".models-dev.meta.json.{DEAD}-12.tmp")),
        models.join(format!(".catalog-meta.json.{DEAD}-3.tmp")),
        models.join(format!(".catalog-providers.tsv.{DEAD}-4.tmp")),
        models.join(format!(".catalog-answers.tsv.{DEAD}-5.tmp")),
        models.join(format!(".catalog-p-deep.seek-0a1b2c3d.tsv.{DEAD}-6.tmp")),
        blobs.join(format!(".attach.{DEAD}.tmp")),
        pasted.join(format!("{DEAD}/0123456789abcdef.png")),
    ];
    let kept = [
        // 自己的、还在跑的进程的。
        models.join(format!(".models-dev.json.{ME}-0.tmp")),
        models.join(format!(".models-dev.json.{LIVE}-0.tmp")),
        blobs.join(format!(".attach.{LIVE}.tmp")),
        pasted.join(format!("{LIVE}/0123456789abcdef.png")),
        pasted.join(format!("{ME}/0123456789abcdef.png")),
        // 名字对不上的：别的文件名、少了序号、多了东西、中文名、真正的文件。
        models.join(format!(".其他🙂.{DEAD}-0.tmp")),
        models.join(format!(".models-dev.json.{DEAD}.tmp")),
        models.join(format!(".models-dev.json.{DEAD}-0.tmp.bak")),
        models.join("models-dev.json"),
        models.join("catalog-p-deepseek-0a1b2c3d.tsv"),
        models.join(format!(".catalog-p-x.tsv.{DEAD}.tmp")),
        models.join(format!(".catalog-p-x.tsv.{LIVE}-0.tmp")),
        blobs.join(format!(".attach.{DEAD}x.tmp")),
        blobs.join(format!("ab/.{}.{DEAD}.tmp", "0".repeat(64))),
        // 死掉的进程的暂存目录里认不得的文件：留着，目录也就留着。
        pasted.join(format!("{}/笔记🙂.txt", DEAD + 1)),
        pasted.join(format!("{}/0123456789ABCDEF.png", DEAD + 1)),
        pasted.join("notapid/0123456789abcdef.png"),
    ];
    for path in gone.iter().chain(&kept) {
        put(path);
        // 都是两天没动过的（多久没动的那一条另有一条测试）。
        age(path, OLD);
    }
    sweep(&paths, ME, alive);
    for path in &gone {
        assert!(!path.exists(), "该删的删了：{}", path.display());
    }
    for path in &kept {
        assert!(path.exists(), "不该删的留着：{}", path.display());
    }
    assert!(
        !pasted.join(DEAD.to_string()).exists(),
        "删空了的暂存目录也删了"
    );
    assert!(
        pasted.join((DEAD + 1).to_string()).is_dir(),
        "还有认不得的文件的目录留着"
    );
}

/// 进程号的命名空间不同的（家目录挂进不共用进程号的容器、两台机器共用网络家目录）：另一边活着的进程在这边看不见，名字里的进程号
/// 照「不在了」认。刚写的、一个小时以内动过的临时文件，一天以内动过的贴图暂存不删（2026-11-30 帮手一百零四）。
#[test]
fn files_of_processes_this_side_cannot_see_are_kept_while_recently_touched() {
    let s = crate::fs::tests::Scratch::new("leftovers-quiet");
    let paths = Paths::under(&s.0);
    let models = paths.cache.join("models");
    let blobs = paths.data.join("blobs");
    let pasted = paths.cache.join("tui/pasted");
    let minutes = |n: u64| Duration::from_secs(n * 60);
    // （路径，往前拨多久，该不该删）
    let cases = [
        (
            models.join(format!(".models-dev.json.{DEAD}-0.tmp")),
            None,
            false,
        ),
        (
            blobs.join(format!(".attach.{DEAD}.tmp")),
            Some(minutes(30)),
            false,
        ),
        (
            models.join(format!(".models-dev.index.{DEAD}-1.tmp")),
            Some(minutes(61)),
            true,
        ),
        (
            blobs.join(format!(".attach.{}.tmp", DEAD + 1)),
            Some(minutes(61)),
            true,
        ),
        (
            pasted.join(format!("{DEAD}/0123456789abcdef.png")),
            Some(minutes(120)),
            false,
        ),
        (
            pasted.join(format!("{DEAD}/fedcba9876543210.jpg")),
            None,
            false,
        ),
        (
            pasted.join(format!("{}/0123456789abcdef.png", DEAD + 2)),
            Some(OLD),
            true,
        ),
    ];
    for (path, ago, _) in &cases {
        put(path);
        if let Some(ago) = ago {
            age(path, *ago);
        }
    }
    sweep(&paths, ME, alive);
    for (path, ago, doomed) in &cases {
        assert_eq!(
            !path.exists(),
            *doomed,
            "{}（往前拨 {ago:?}）",
            path.display()
        );
    }
    assert!(
        pasted.join(DEAD.to_string()).is_dir(),
        "还有新近的图，目录留着"
    );
    assert!(
        !pasted.join((DEAD + 2).to_string()).exists(),
        "全是一天以前的，删空了目录也删"
    );
}
