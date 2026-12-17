//! `probe.rs` 的测试（FL-5 从 `probe.rs` 里挪出来：加了两条以后那个文件超过 500 行）。

use std::time::{Duration, Instant};

use super::{Asking, EPOCH, STACK, WAIT, answered, ask, generation, hire, lock, place, probe};
use crate::local::hung::{PREFIX, one_at_a_time};

/// 等别的测试留下的、「挂死的盘」上的路径都问完（前一条测试交回以后，它那一件可能还卡着）：免得它们晚到的结果让代数加一，
/// 也免得占着问的线程。
fn settle() {
    let end = Instant::now() + Duration::from_secs(20);
    while lock(probe()).asking.keys().any(|k| k.starts_with(PREFIX)) {
        assert!(Instant::now() < end, "别的测试留下的一直没问完");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 照 `ask` 的样子记一件在问的，不放进队列，没有线程去问它（结果由测试交）：`started` 是问的线程拿去问的时刻，还排着的是
/// `None`。
fn pending(bare: &str, started: Option<Instant>) {
    let epoch = EPOCH.load(std::sync::atomic::Ordering::Relaxed);
    lock(probe()).asking.insert(
        bare.to_owned(),
        Asking {
            started,
            missed: false,
            gave_up: false,
            epoch,
        },
    );
}

/// FL-5：问的线程拿走头一个路径比问的一方开始等晚一点（起线程、排在别的后面；这里演晚 100 毫秒）。问的一方等满 [`WAIT`]
/// 的时候，照线程拿走的时刻算还差这一点：原来同一处的第二个路径不算盘卡着，又要等满一次（`markdown::paths`、`local` 里
/// 那两条「挂死的盘」的测试偶尔因此用满 4 秒）。现在问的一方等满过，这一处就当卡着，直到那一件回来。
#[test]
fn once_an_asker_has_waited_out_a_hung_disk_the_next_path_there_does_not_wait() {
    let _one = one_at_a_time();
    settle();
    let first = format!("{PREFIX}/s/0/先问的😀.rs");
    let second = format!("{PREFIX}/s/1/后问的👍🏽.rs");
    pending(&first, Some(Instant::now() + Duration::from_millis(100)));
    assert_eq!(ask(&first), None, "头一个等不到");
    let t = Instant::now();
    assert_eq!(ask(&second), None, "同一处的盘卡着");
    let took = t.elapsed();
    lock(probe()).asking.remove(&first);
    assert!(took < WAIT / 2, "同一处的盘卡着，第二个路径又等了 {took:?}");
}

/// FL-5：头一个问的等不到（结果还排着、没有线程拿去问），后一个问的等到了。原来只看结果到的那一刻有没有人在等，有就不让
/// 代数加一，头一个问的那一次排好的行一直没有链接；现在有人没等到、结果又变了，就加一。
#[test]
fn a_late_answer_that_an_earlier_asker_missed_bumps_the_generation_even_if_a_later_one_waited() {
    let _one = one_at_a_time();
    settle();
    let path = format!("{PREFIX}/m/等过的🧵.rs");
    pending(&path, None);
    let before = generation();
    assert_eq!(ask(&path), None, "头一个问的等不到");
    let later = {
        let path = path.clone();
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn(move || ask(&path))
            .unwrap()
    };
    // 等后一个问的进去等着（它要拿锁、看一眼还排着，再等）。
    std::thread::sleep(Duration::from_millis(200));
    {
        let p = probe();
        let mut state = lock(p);
        answered(p, &mut state, path.clone(), Some(path.clone()));
    }
    assert_eq!(
        later.join().unwrap().as_deref(),
        Some(path.as_str()),
        "后一个问的等到了"
    );
    assert!(
        generation() > before,
        "头一个问的没等到、结果变了：代数加一"
    );
}

/// 后台那条路、真的文件：问到有答案为止（时限放宽到 20 秒，不靠头一次赶得上），在的交回绝对路径，不在的一直是 `None`。
#[test]
fn a_real_file_is_found_through_the_background_thread() {
    let dir = std::env::temp_dir().join(format!("lm2-probe-real-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("在的👍🏽.rs");
    std::fs::write(&file, "x").unwrap();
    let shown = file.canonicalize().unwrap().display().to_string();
    let end = Instant::now() + Duration::from_secs(20);
    let got = loop {
        if let Some(got) = crate::local::existing(&format!("{shown}:7")) {
            break got;
        }
        assert!(Instant::now() < end, "20 秒里一直没问到");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(got, shown);
    assert_eq!(crate::local::existing(&format!("{shown}.gone")), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 等不到的这一次当它不在；结果晚到了记下来、代数加一（排好的行照它重排，链接补上），以后问到的是它。
#[test]
fn a_late_answer_is_remembered_and_bumps_the_generation() {
    let _one = crate::local::hung::one_at_a_time();
    let path = format!("{}/c/晚到的👍🏽.rs", crate::local::hung::PREFIX);
    let before = generation();
    assert_eq!(crate::local::existing(&path), None, "头一次等不到");
    let end = Instant::now() + Duration::from_secs(20);
    while crate::local::existing(&path).is_none() {
        assert!(Instant::now() < end, "结果一直没到");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        crate::local::existing(&path).as_deref(),
        Some(path.as_str())
    );
    assert!(generation() > before, "晚到、变了的结果让代数加一");
}

/// FL-1：本机的路径排在挂死的盘上的路径后面，放进队列时没有再起线程（当时有一条线程闲着，或者在忙的刚忙不到 [`super::STUCK`]），
/// 那条线程随后拿走了挂死的那一件。原来后面排着的这一件要等那条线程回来（这里 3 秒），问的一方等满 2 秒照「不在」交回，
/// 同一段字两次排出来的不一样（`markdown/tests/sink.rs` 那条测试偶尔红）；现在等着的一方看见它还排着、线程都卡住了，再起一条。
#[test]
fn a_path_queued_behind_a_hung_disk_is_still_asked() {
    let _one = crate::local::hung::one_at_a_time();
    let dir = std::env::temp_dir().join(format!("lm2-probe-queued-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("排着的👍🏽.rs");
    std::fs::write(&file, "x").unwrap();
    let shown = file.canonicalize().unwrap().display().to_string();
    let hung = format!("{}/q/排在前面的😀.rs", crate::local::hung::PREFIX);
    // 照 `ask` 放进队列的样子摆好：挂死的那一件在前，本机的在后，只起一条线程（或者交给闲着的那一条）。
    {
        let p = probe();
        let mut state = lock(p);
        let epoch = EPOCH.load(std::sync::atomic::Ordering::Relaxed);
        for bare in [&hung, &shown] {
            state.asking.insert(
                bare.clone(),
                Asking {
                    started: None,
                    missed: false,
                    gave_up: false,
                    epoch,
                },
            );
            state.queue.push_back(bare.clone());
        }
        hire(&mut state, Instant::now());
        p.work.notify_all();
    }
    // 等问的线程拿走挂死的那一件。
    let end = Instant::now() + Duration::from_secs(20);
    while lock(probe()).queue.contains(&hung) {
        assert!(Instant::now() < end, "挂死的那一件一直没人拿");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        crate::local::existing(&shown).as_deref(),
        Some(shown.as_str()),
        "排在挂死的盘后面的本机路径，头一次问就该问到"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_place_is_the_first_two_parts_of_the_path() {
    assert_eq!(place("/mnt/nas/备份/a.txt"), "/mnt/nas");
    assert_eq!(place("/net/主机"), "/net/主机");
    assert_eq!(place("/etc"), "/etc");
    assert_eq!(
        place("~/文档/a.md"),
        "~/文档",
        "家目录下面再取一段（帮手一百零四）"
    );
    assert_eq!(place("src/main.rs"), "src");
    assert_eq!(place("Cargo.toml"), "Cargo.toml");
}

/// 家目录下面的两个地方不算同一处：一个挂死了，另一个照样问（2026-11-30 帮手一百零四，复核第四节第 3 条）。
#[test]
fn paths_under_home_are_told_apart_one_level_below_it() {
    assert_ne!(place("~/挂死的盘/a.txt"), place("~/文档/b😀.md"));
    assert_eq!(place("~/文档/b😀.md"), place("~/文档/子目录/c.md"));
    assert_eq!(place("~/a.txt"), "~/a.txt");
    let home = std::env::var("HOME").unwrap_or_default();
    let home = home.trim_end_matches('/');
    if !home.is_empty() {
        let (hung, other) = (
            format!("{home}/挂死的盘/a.txt"),
            format!("{home}/文档/b😀.md"),
        );
        assert_ne!(place(&hung), place(&other), "{hung} 和 {other}");
        assert_eq!(place(&other), format!("{home}/文档"));
        assert_eq!(
            place(&format!("{home}文档😀/x")),
            place(&format!("{home}文档😀/y"))
        );
    }
}
