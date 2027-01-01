use super::*;
use crate::base::disk;
use crate::base::fsx::test_dir;
use crate::core::log::tests::dice;

fn id(n: usize) -> String {
    format!("019b3bbc-fd40-7000-8000-{n:012}")
}

fn pack(id: &String) -> [u8; 16] {
    fmt::pack(id).unwrap()
}

fn text(root: &Path) -> String {
    fs::read_to_string(beside(root)).unwrap_or_default()
}

/// 头一行写着正看着谁，没有的是空的。
fn watched(root: &Path) -> String {
    head(known(&text(root)).0).unwrap_or_default().0.into()
}

/// 有动静的排到最前面，看着的只记在头一行；先后没有变的一个字节都不写。
#[test]
fn only_a_change_of_order_is_written() {
    let root = test_dir("recent-order").join("sessions");
    let [a, b, c] = [1, 2, 3].map(id);
    // 每一步：谁、几时、是不是只看着、写成什么。和上一步一样的，文件连换都不换。
    let steps = [
        (&a, 10, false, format!("-\n{a}\n+\n"), "头一句"),
        (&a, 11, false, format!("-\n{a}\n+\n"), "说完了"),
        (&a, 12, true, format!("-\n{a}\n+\n"), "本来就是它"),
        (&b, 13, false, format!("-\n{b}\n{a}\n+\n"), "换一个说"),
        (&a, 14, true, format!("{a} 14\n{b}\n{a}\n+\n"), "切回去看"),
        (&a, 15, true, format!("{a} 14\n{b}\n{a}\n+\n"), "看着它退出"),
        (&b, 14, false, format!("-\n{b}\n{a}\n+\n"), "后台的说完了"),
        (&a, 16, true, format!("{a} 16\n{b}\n{a}\n+\n"), "再退出"),
        (&b, 15, false, format!("{a} 16\n{b}\n{a}\n+\n"), "早先说完、这时才轮到写"),
        (&c, 15, false, format!("{a} 16\n{c}\n{b}\n{a}\n+\n"), "同上，先后照样记"),
        (&b, 15, true, format!("{a} 16\n{c}\n{b}\n{a}\n+\n"), "早先看着的，这时才轮到写"),
        (&a, 17, false, format!("-\n{a}\n{c}\n{b}\n+\n"), "看着的那个说了一句"),
        (&c, 18, true, format!("{c} 18\n{a}\n{c}\n{b}\n+\n"), "看另一个"),
        (&c, 19, false, format!("-\n{c}\n{a}\n{b}\n+\n"), "在它里面说"),
    ];
    let mut was = (String::new(), None);
    for (who, at, seen, want, why) in steps {
        mark(&root.join(who), at, seen);
        let now = (text(&root), fsx::stat(&beside(&root)).ok());
        assert_eq!(now.0, want, "{why}");
        assert_eq!(now.0 == was.0, now.1 == was.1, "{why}");
        was = now;
    }
    // 时钟往回调过：记着的比现在还晚，不拿它挡着。
    let far = fmt::now_ms() + 3_600_000;
    fs::write(beside(&root), format!("{a} {far}\n{b}\n{a}\n")).unwrap();
    mark(&root.join(&b), 20, false);
    assert_eq!(text(&root), format!("-\n{b}\n{a}\n"));
    fs::write(beside(&root), format!("{a} {far}\n{b}\n{a}\n")).unwrap();
    mark(&root.join(&b), 20, true);
    assert_eq!(text(&root), format!("{b} 20\n{b}\n{a}\n"));
    // 旁边没有剩下别的。
    assert_eq!(fsx::names(root.parent().unwrap()).unwrap(), [FILE]);
}

/// 最多记着这么多个，挤掉的是最老的，末尾写明还有别的。
#[test]
fn the_oldest_fall_off_the_end() {
    let root = test_dir("recent-most").join("sessions");
    let all: Vec<String> = (0..MOST).map(id).collect();
    fs::write(beside(&root), format!("-\n{}\n", all.join("\n"))).unwrap();
    mark(&root.join(id(3)), 5, false);
    let r = load(&root);
    assert!(r.ids.len() == MOST && !r.more && r.ids[0] == id(3) && r.ids[1] == id(0) && r.ids[MOST - 1] == id(MOST - 1));
    mark(&root.join(id(9999)), 6, false);
    let r = load(&root);
    assert!(r.ids.len() == MOST && r.more && r.ids[0] == id(9999) && r.ids[MOST - 1] == id(MOST - 2));
    // 只看着的不挤掉谁。
    mark(&root.join(id(7777)), 7, true);
    let r = load(&root);
    assert!(r.ids.len() == MOST && watched(&root) == id(7777) && r.ids[MOST - 1] == id(MOST - 2));
}

/// 五百个以外的还有几个也记着：挤出去的、新建的、删掉的都算得对，和一个个数的一样。外面的又有了动静、删掉了，说不准的写成不知道，不写错的数；
/// 以前的版本没有写的、写着 0 的、大得不像话的，也是不知道。整个列一遍才有。
#[test]
fn how_many_are_left_out_is_known() {
    let root = test_dir("recent-beyond").join("sessions");
    let all: Vec<String> = (0..MOST + 40).map(id).collect();
    fs::create_dir_all(&root).unwrap();
    let old: String = all[..MOST].iter().map(|x| format!("{x}\n")).collect();
    fs::write(beside(&root), format!("-\n{old}+\n")).unwrap();
    assert_eq!((load(&root).more, load(&root).beyond()), (true, None));
    // 不知道的，记了别的还是不知道。
    mark(&root.join(id(3)), 5, false);
    assert_eq!(load(&root).beyond(), None);
    amend(&root, &load(&root), &all.iter().map(pack).collect::<Vec<_>>(), 5);
    assert_eq!((load(&root).ids.len(), load(&root).beyond()), (MOST, Some(40)));
    for n in ["0", "4294967296", "18446744073709551615", "99999999999999999999"] {
        fs::write(beside(&root), format!("-\n{old}+\n{n}\n")).unwrap();
        assert_eq!((load(&root).more, load(&root).beyond()), (true, None), "{n}");
    }
    amend(&root, &load(&root), &all.iter().map(pack).collect::<Vec<_>>(), 5);
    // 外面的、里面的随便哪一个有动静，随便删，另建几个。
    let (mut there, mut new, mut roll) = (all, 9000, dice(7));
    for id_ in &there {
        fs::create_dir_all(root.join(id_)).unwrap();
        fs::write(root.join(id_).join("meta.json"), "{}").unwrap();
    }
    let mut sure = 0;
    for k in 0..300 {
        let n = roll(there.len());
        let (was, noted) = (load(&root).beyond(), load(&root).ids.contains(&there[n]));
        let mut fair = noted;
        match roll(4) {
            0 => {
                fs::remove_dir_all(root.join(&there[n])).unwrap();
                forget(&root, &there.remove(n), true);
            }
            1 => {
                new += 1;
                fair = true;
                mark(&root.join(id(new)), k, false);
                fs::create_dir_all(root.join(id(new))).unwrap();
                fs::write(root.join(id(new)).join("meta.json"), "{}").unwrap();
                there.push(id(new));
            }
            _ => _ = mark(&root.join(&there[n]), k, roll(5) == 0),
        }
        let r = load(&root);
        assert!(r.beyond().is_none_or(|n| r.ids.len() + n == there.len()), "第 {k} 步");
        // 本来知道，动的又是记着的、新建的：还知道。
        assert!(was.is_none() || !fair || r.beyond().is_some(), "第 {k} 步");
        sure += r.beyond().is_some() as usize;
        if r.beyond().is_none() {
            amend(&root, &r, &r.ids.iter().chain(there.iter().filter(|x| !r.ids.contains(x))).map(pack).collect::<Vec<_>>(), 0);
            assert_eq!(load(&root).beyond().map(|n| load(&root).ids.len() + n), Some(there.len()));
        }
    }
    assert!(sure > 200, "{sure}");
    // 列不出来的去掉一个，外面的那些还是那么多。
    let (was, n) = (load(&root).beyond(), load(&root).ids.len());
    forget(&root, &load(&root).ids[7], false);
    assert_eq!((load(&root).beyond(), load(&root).ids.len()), (was, n - 1));
}

/// 坏了的、没有的当作什么都没有记着，接着写得好；目录不让写、名字被别的占着、锁一直在别人手里的，不出错，原来的还在。
#[test]
fn a_file_that_makes_no_sense_starts_over() {
    let root = test_dir("recent-bad").join("sessions");
    let (a, b) = (id(1), id(2));
    let good = format!("-\n{b}\n{a}\n");
    let bad: [&[u8]; 9] = [b"", b"\n", b"{\"id\":", b"\xff\xfe\n", "看着😀\n".as_bytes(), &[b'x'; 1 << 20], format!("{a}\n{b}\n").leak().as_bytes(), format!("{a} 现在😀\n{b}\n").leak().as_bytes(), b"-"];
    for text_ in bad {
        fs::write(beside(&root), text_).unwrap();
        let r = load(&root);
        assert!(watched(&root).is_empty() && r.ids.is_empty() && r.more, "{:?}", String::from_utf8_lossy(&text_[..text_.len().min(40)]));
        mark(&root.join(&a), 5, false);
        assert_eq!(text(&root), format!("-\n{a}\n+\n"));
    }
    // 中间有几行不像话的：别的照用。
    fs::write(beside(&root), format!("{a} 5\n{b}\n../../上级\n\n{a}\n")).unwrap();
    assert_eq!((load(&root).ids, watched(&root)), (vec![b.clone(), a.clone()], a.clone()));
    let data = root.parent().unwrap();
    fs::write(beside(&root), &good).unwrap();
    let allow = |mode| assert!(std::process::Command::new("chmod").arg(mode).arg(data).status().unwrap().success());
    allow("500");
    mark(&root.join(&a), 9, false);
    allow("700");
    assert_eq!(text(&root), good);
    let held = fs::File::open(data).unwrap();
    fsx::lock(&held).unwrap();
    let t0 = fmt::mono_ms();
    mark(&root.join(&a), 9, false);
    assert!((90..900).contains(&(fmt::mono_ms() - t0)) && text(&root) == good, "等不到锁，至多等 100 毫秒：日志也排在后面");
    // 没有变的不用等锁。
    let quick = (0..5).any(|_| {
        let t0 = fmt::mono_ms();
        mark(&root.join(&b), 9, false);
        fmt::mono_ms() - t0 < 90
    });
    assert!(quick);
    drop(held);
    fs::remove_file(beside(&root)).unwrap();
    fs::create_dir(beside(&root)).unwrap();
    mark(&root.join(&a), 9, true);
    assert_eq!((load(&root).ids.len(), fsx::names(data).unwrap()), (0, vec![FILE.to_string()]));
    // 上级都没有的。
    mark(Path::new("/没有这个目录/sessions").join(&a).as_path(), 9, false);
}

/// 数据目录的名字不是 UTF-8 的照样记。
#[cfg(target_os = "linux")]
#[test]
fn a_folder_whose_name_is_not_text_is_noted_too() {
    // SAFETY: Linux 上路径可以是随便什么字节。
    let odd = unsafe { std::ffi::OsString::from_encoded_bytes_unchecked(b"\xff\xfe\xe4\xb8".to_vec()) };
    let root = test_dir("recent-odd").join(odd).join("sessions");
    fs::create_dir_all(&root).unwrap();
    mark(&root.join(id(1)), 5, false);
    mark(&root.join(id(2)), 6, false);
    assert_eq!(text(&root), format!("-\n{}\n{}\n+\n", id(2), id(1)));
}

/// 整个列过一遍以后改正：不一样才写；列的时候别处又变过的不动；看着的那一个还算不算，看别的有没有后来的动静。
#[test]
fn a_full_listing_puts_the_order_right() {
    let root = test_dir("recent-amend").join("sessions");
    let [a, b, c] = [1, 2, 3].map(id);
    let ids = [b.clone(), a.clone(), c.clone()];
    amend(&root, &load(&root), &[], 0);
    assert_eq!(text(&root), "", "一个都没有列到的不写");
    amend(&root, &load(&root), &ids.each_ref().map(pack), 50);
    let want = format!("-\n{b}\n{a}\n{c}\n");
    assert_eq!(text(&root), want);
    let was = fsx::stat(&beside(&root)).unwrap();
    amend(&root, &load(&root), &ids.each_ref().map(pack), 50);
    assert!(fsx::stat(&beside(&root)).unwrap() == was);
    // 列着的时候丙有了动静。
    let old = load(&root);
    mark(&root.join(&c), 60, false);
    amend(&root, &old, &[&a, &b, &c].map(pack), 70);
    assert_eq!(text(&root), format!("-\n{c}\n{b}\n{a}\n"));
    // 看着甲：别的在那以后没有动静的，照旧；有的不算了。
    for (newest, on) in [(80, format!("{a} 80")), (81, "-".into())] {
        fs::write(beside(&root), format!("{a} 80\n{c}\n{a}\n{b}\n")).unwrap();
        amend(&root, &load(&root), &ids.each_ref().map(pack), newest);
        assert_eq!(text(&root), format!("{on}\n{b}\n{a}\n{c}\n"));
    }
    // 太多的只记前面的。
    let many: Vec<String> = (0..MOST + 1).map(id).collect();
    amend(&root, &load(&root), &many.iter().map(pack).collect::<Vec<_>>(), 90);
    assert!(load(&root).more && load(&root).ids == many[..MOST]);
}

/// 删掉的不再记着；没有记着的、没有这个文件的不写。
#[test]
fn a_deleted_session_is_forgotten() {
    let root = test_dir("recent-forget").join("sessions");
    let [a, b, c] = [1, 2, 3].map(id);
    forget(&root, &a, true);
    assert!(!beside(&root).exists());
    fs::write(beside(&root), format!("{a} 5\n{b}\n{a}\n+\n")).unwrap();
    let was = fsx::stat(&beside(&root)).unwrap();
    forget(&root, &c, true);
    assert!(fsx::stat(&beside(&root)).unwrap() == was);
    forget(&root, &b, true);
    assert_eq!(text(&root), format!("{a} 5\n{a}\n+\n"));
    forget(&root, &a, true);
    assert_eq!(text(&root), "-\n+\n");
}

/// 几个窗口一起写：谁的都没有丢，读到的总是完整的一份。一边写一边有人读。
#[test]
fn windows_writing_at_once_lose_nothing() {
    let root = test_dir("recent-many").join("sessions");
    let on = std::sync::atomic::AtomicBool::new(true);
    std::thread::scope(|s| {
        let reader = s.spawn(|| {
            while on.load(std::sync::atomic::Ordering::Relaxed) {
                let now = text(&root);
                assert!(now.is_empty() || now.ends_with("\n+\n") && now.lines().count() >= 3 && now.starts_with("-\n"), "{now:?}");
            }
        });
        let writers: Vec<_> = (0..8).map(|w| {
            let root = &root;
            s.spawn(move || (0..20).for_each(|n| {
                // 等锁等到了头的那一次照规矩不记（机器忙的时候才有），再记一次；没有等那么久的，一次都不许丢。
                while { let t0 = fmt::mono_ms(); mark(&root.join(id(w * 100 + n)), 5, false); fmt::mono_ms() - t0 >= 100 } {}
            }))
        }).collect();
        writers.into_iter().for_each(|w| w.join().unwrap());
        on.store(false, std::sync::atomic::Ordering::Relaxed);
        reader.join().unwrap();
    });
    let r = load(&root);
    let mut all = r.ids.clone();
    all.sort();
    assert_eq!(all, (0..8).flat_map(|w| (0..20).map(move |n| id(w * 100 + n))).collect::<Vec<_>>());
    // 同一个窗口写的，自己的先后不乱。
    for w in 0..8 {
        let mine: Vec<_> = r.ids.iter().filter(|x| (w * 100..w * 100 + 20).any(|n| **x == id(n))).cloned().collect();
        assert_eq!(mine, (0..20).rev().map(|n| id(w * 100 + n)).collect::<Vec<_>>());
    }
}

/// 一直在同一个会话里说的，不再叫醒写盘的线程；别的窗口动过、换了会话、切过去看、文件没了的，照样记。
#[test]
fn a_session_that_stays_first_is_not_noted_again() {
    let root = test_dir("recent-note").join("sessions");
    let [a, b] = [1, 2].map(id);
    let top = Arc::default();
    let mut at = 0;
    // 交回有没有叫写盘的线程。
    let mut say = |who: &str, seen| {
        at += 1;
        let stuck = disk::tests::stall();
        note(&top, &root.join(who), at, seen);
        let went = top.lock().unwrap().left > 0;
        drop(stuck);
        disk::wait();
        went
    };
    assert_eq!([say(&a, false), say(&a, false), say(&a, false), say(&a, false)], [true, true, false, false]);
    mark(&root.join(&b), 50, false);
    assert!(say(&a, false) && text(&root) == format!("-\n{a}\n{b}\n+\n"), "别的窗口里说过");
    assert_eq!([say(&a, false), say(&a, false)], [true, false]);
    mark(&root.join(&b), 60, true);
    assert!(say(&a, false) && say(&a, false) && watched(&root) == b, "时刻比那边早");
    fs::remove_file(beside(&root)).unwrap();
    assert!(say(&a, false) && text(&root) == format!("-\n{a}\n+\n"));
    assert_eq!([say(&a, false), say(&a, false), say(&b, true)], [true, false, true]);
    assert!(watched(&root) == b && say(&a, false) && watched(&root).is_empty());
    assert!(say(&b, false) && text(&root) == format!("-\n{b}\n{a}\n+\n"));
}

/// 随便什么先后：记着的和一件件照着数出来的一样，`--continue` 该打开的也一样。两个窗口轮着，写盘的线程有时还没有写完。
#[test]
fn any_order_of_marks_ends_up_like_the_plain_rule() {
    // 等锁等到了头的那一次照规矩不记（同时跑着的别的测试在起子进程，锁跟着过去，机器又忙）：有这么慢的一步，这一颗从头再来。
    let (mut seed, mut again) = (0, 0);
    'seeds: while seed < 40 {
        let root = test_dir(&format!("recent-any-{seed}-{again}")).join("sessions");
        let mut rnd = dice(seed);
        // 照规矩数：每个会话最后有动静的先后；人最后看着的、是在那以后没有别的动静的。
        let (mut order, mut on): (Vec<String>, Option<String>) = (Vec::new(), None);
        let (tops, mut last) = ([Arc::default(), Arc::default()], 0);
        let mut from = fmt::mono_ms();
        for at in 1..120 {
            let who = id(rnd(6));
            let now = rnd(3) / 2;
            if now != core::mem::replace(&mut last, now) {
                disk::wait();
            }
            match rnd(8) {
                0 => {
                    disk::wait();
                    forget(&root, &who, true);
                    order.retain(|x| *x != who);
                    on = on.filter(|x| *x != who);
                }
                1..4 => {
                    note(&tops[now], &root.join(&who), at, true);
                    on = Some(who);
                }
                _ => {
                    note(&tops[now], &root.join(&who), at, false);
                    order.retain(|x| *x != who);
                    order.insert(0, who);
                    on = None;
                }
            }
            if rnd(2) == 0 {
                continue;
            }
            disk::wait();
            if fmt::mono_ms() - core::mem::replace(&mut from, fmt::mono_ms()) >= 90 {
                again += 1;
                assert!(again < 400, "总是这么慢");
                continue 'seeds;
            }
            let r = load(&root);
            let first = |on: &str, ids: &[String]| Some(on.to_owned()).filter(|x| !x.is_empty()).or(ids.first().cloned());
            assert_eq!(r.ids, order, "{seed} {at}");
            assert_eq!(first(&watched(&root), &r.ids), first(on.as_deref().unwrap_or(""), &order), "{seed} {at}");
        }
        seed += 1;
    }
}

/// 同一个会话两个窗口都删了一次；都撤回了、列的时候去掉了，又说了一句。还有几个不能越来越少。
#[test]
fn the_number_of_the_rest_does_not_drift() {
    let root = test_dir("recent-drift").join("sessions");
    let all: Vec<String> = (0..MOST + 3).map(id).collect();
    for x in &all {
        fs::create_dir_all(root.join(x)).unwrap();
        fs::write(root.join(x).join("meta.json"), "{}").unwrap();
        fs::write(root.join(x).join("log.jsonl"), "").unwrap();
    }
    amend(&root, &load(&root), &all.iter().map(pack).collect::<Vec<_>>(), 5);
    let mut bad = Vec::new();
    let mut see = |why: &str, there: usize| {
        let r = load(&root);
        if r.beyond().is_some_and(|n| r.ids.len() + n != there) {
            bad.push(format!("{why}：写着 {} + {:?}，实际 {there}", r.ids.len(), r.beyond()));
        }
    };
    crate::core::meta::erase(&root.join(id(MOST + 1)), Vec::new()).unwrap();
    see("删了一次", MOST + 2);
    crate::core::meta::erase(&root.join(id(MOST + 1)), Vec::new()).unwrap();
    see("另一个窗口又删一次", MOST + 2);
    amend(&root, &load(&root), &all.iter().filter(|x| **x != id(MOST + 1)).map(pack).collect::<Vec<_>>(), 5);
    forget(&root, &id(3), false);
    see("撤空了", MOST + 1);
    mark(&root.join(id(3)), 50, false);
    see("又说了一句", MOST + 2);
    assert!(bad.is_empty(), "{bad:?}");
}
