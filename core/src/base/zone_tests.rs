//! 时区文件：和系统的 C 库逐个对；写坏了的都认得出来，不出错。
use super::*;
#[cfg(not(target_os = "android"))]
use crate::base::fsx;
#[cfg(target_os = "macos")]
use crate::base::mac as libc;

/// 一份时区文件：64 位的那一段里写 `at`（什么时候、换成第几种），`kinds` 是几种时间，末尾是 `line`。
pub(super) fn file(at: &[(i64, u8)], kinds: &[i32], line: &str) -> Vec<u8> {
    let head = |n: [u32; 6]| [b"TZif2".as_slice(), &[0; 15], &n.map(u32::to_be_bytes).concat()].concat();
    let mut all = head([0, 0, 0, 0, 1, 4]);
    all.extend([0; 6 + 4]);
    all.extend(head([0, 0, 0, at.len() as u32, kinds.len() as u32, 4]));
    at.iter().for_each(|a| all.extend(a.0.to_be_bytes()));
    all.extend(at.iter().map(|a| a.1));
    kinds.iter().for_each(|k| all.extend([&k.to_be_bytes()[..], &[0, 0]].concat()));
    all.extend(b"LMT\0");
    all.extend(["\n", line, "\n"].concat().bytes());
    all
}

/// 只有末尾那一行的（精简编的文件里，今后的都是这样）。
fn rule(line: &str) -> Zone {
    Zone::read(file(&[], &[0], line)).unwrap_or_else(|| panic!("{line}"))
}

/// UTC 的一刻。
fn utc(y: i64, m: i64, d: i64, h: i64, min: i64) -> i64 {
    days(y, m, d) * 86400 + h * 3600 + min * 60
}

#[test]
fn a_day_is_counted_the_same_both_ways() {
    for day in (-800_000..800_000).step_by(17) {
        let (y, m, d, ..) = civil(day * 86400);
        assert_eq!(days(y, m as i64, d as i64), day);
    }
    assert_eq!((days(1970, 1, 1), days(2000, 2, 29), days(2000, 3, 1)), (0, 11016, 11017));
}

/// 末尾那一行：半小时的、冬天倒着拨的、一年到头都是的、一天写到一百多点的，切换的前后一秒都对。
#[test]
fn the_rule_at_the_end_is_followed_to_the_second() {
    for (line, at, before, after) in [
        ("<+1030>-10:30<+11>-11,M10.1.0,M4.1.0", utc(2050, 4, 2, 15, 0), 39600, 37800),
        ("<+1030>-10:30<+11>-11,M10.1.0,M4.1.0", utc(2050, 10, 1, 15, 30), 37800, 39600),
        ("IST-1GMT0,M10.5.0,M3.5.0/1", utc(2050, 3, 27, 1, 0), 0, 3600),
        ("IST-1GMT0,M10.5.0,M3.5.0/1", utc(2050, 10, 30, 1, 0), 3600, 0),
        ("EST5EDT,M3.2.0,M11.1.0", utc(2050, 3, 13, 7, 0), -18000, -14400),
        ("EST5EDT,M3.2.0,M11.1.0", utc(2050, 11, 6, 6, 0), -14400, -18000),
        ("<-02>2<-01>,M3.5.0/-1,M10.5.0/0", utc(2050, 3, 27, 1, 0), -7200, -3600),
        ("EET-2EEST,M3.4.4/50,M10.4.4/50", utc(2050, 3, 26, 0, 0), 7200, 10800),
        ("A1B", 0, 0, 0),
        ("AAA3BBB,J60,J300/3:04:05", utc(2052, 3, 1, 5, 0), -10800, -7200),
        ("AAA3BBB,59,J300", utc(2052, 2, 29, 5, 0), -10800, -7200),
        ("AAA3BBB,59,J300", utc(2051, 3, 1, 5, 0), -10800, -7200),
    ] {
        if before == after {
            assert!(Zone::read(file(&[], &[0], line)).is_none(), "{line}");
            continue;
        }
        let z = rule(line);
        assert_eq!((z.offset(at - 1), z.offset(at)), (before, after), "{line}");
    }
    let all_year = rule("EST5EDT,0/0,J365/25");
    assert!((0..800).all(|day| all_year.offset(utc(2050, 1, 1, 0, 0) + day * 86400 + 18000 * (day % 5)) == -14400));
    assert_eq!(rule("JST-9").offset(i64::MAX / 2), 32400);
    // 切换过的照表，最后一次以后照末尾那一行；没有写的，一直是最后那一种。
    let z = Zone::read(file(&[(100, 1), (200, 2)], &[7, 8, 9], "XXX-1")).unwrap();
    assert_eq!([i64::MIN, 99, 100, 199, 200, i64::MAX / 2].map(|t| z.offset(t)), [7, 7, 8, 8, 3600, 3600]);
    assert_eq!(Zone::read(file(&[(100, 1)], &[7, 8], "")).unwrap().offset(i64::MAX), 8);
}

/// 写坏了的都交给 C 库，不出错：断在哪里都一样，哪一个字节改掉了也不越界。
#[test]
fn a_broken_file_is_left_to_the_library() {
    let good = file(&[(100, 1), (200, 0)], &[3600, 7200], "CET-1CEST,M3.5.0,M10.5.0/3");
    assert!(Zone::read(good.clone()).is_some());
    for n in 0..good.len() {
        assert!(Zone::read(good[..n].to_vec()).is_none(), "{n}");
        for b in [0, 1, 0x7f, 0xff, b',', b'\n'] {
            let mut bad = good.clone();
            bad[n] = b;
            if let Some(z) = Zone::read(bad) {
                [i64::MIN / 2, -1, 0, 150, 1 << 32, i64::MAX / 2].iter().for_each(|&t| _ = z.offset(t));
            }
        }
    }
    for line in ["CET", "CET-1CEST", "CET-1CEST,M3.5.0", "CET-1CEST,M13.5.0,M10.5.0", "CET-1CEST,M3.0.0,M10.5.0", "CET-1CEST,M3.5.7,M10.5.0", "CET-1CEST,J0,J9", "CET-1CEST,M3.5.0,M10.5.0/3x", "<+1-1", "表情😀-1", "CET-1:60", "CET-1CEST,366,3"] {
        assert!(Zone::read(file(&[], &[0], line)).is_none(), "{line}");
    }
    let odd = |f: &dyn Fn(&mut Vec<u8>)| {
        let mut raw = file(&[(100, 1), (200, 0)], &[3600, 7200], "CET-1");
        f(&mut raw);
        Zone::read(raw).is_none()
    };
    // 只有 32 位的；带闰秒的；说有四十亿次切换的；时刻倒着的；换成没有的一种的。
    const SECOND: usize = HEAD + 10;
    assert!(odd(&|r| r[4] = 0) && odd(&|r| r[SECOND + 31] = 1) && odd(&|r| r[SECOND + 32] = 0xff) && odd(&|r| r[SECOND + HEAD + 7] = 201) && odd(&|r| r[SECOND + HEAD + 16] = 2));
    assert!([&b""[..], b"TZif", "不是时区文件😀".as_bytes(), &[0xff; 200]].iter().all(|raw| Zone::read(raw.to_vec()).is_none()));
}

/// 换了时区的重读；写了 `TZ` 的、没有的、是目录的、写坏了的、太大的由 C 库算。Android 上的见 `zone/pack_tests.rs`。
#[cfg(not(target_os = "android"))]
#[test]
fn the_file_is_read_again_only_when_it_changed() {
    let dir = fsx::test_dir("zone");
    let at = dir.join("localtime");
    let path = at.to_str().unwrap();
    let put = |name: &str, raw: &[u8]| {
        std::fs::write(dir.join(name), raw).unwrap();
        _ = std::fs::remove_file(&at);
        std::os::unix::fs::symlink(dir.join(name), &at).unwrap();
    };
    assert!(!look(path, false) && offset(0).is_none() && look(path, true) && offset(0).is_none());
    put("东京", &file(&[], &[0], "JST-9"));
    assert!(offset(0).is_none(), "没有叫它看，就不看盘");
    assert!(look(path, false) && offset(0) == Some(32400));
    put("加德满都", &file(&[], &[0], "<+0545>-5:45"));
    assert_eq!(offset(0), Some(32400));
    assert!(look(path, false) && offset(0) == Some(20700));
    assert!(look(path, true) && offset(0).is_none());
    put("坏的", b"TZif2");
    assert!(look(path, false) && offset(0).is_none());
    put("太大的", &file(&[], &[0], "JST-9").into_iter().chain(core::iter::repeat_n(0, MOST as usize)).collect::<Vec<_>>());
    assert!(look(path, false) && offset(0).is_none());
    std::fs::remove_file(&at).unwrap();
    std::fs::create_dir(&at).unwrap();
    assert!(look(path, false) && offset(0).is_none());
}

/// Android 系统的那一份里的全部地方：名字，和它的时区文件。
#[cfg(target_os = "android")]
pub(super) fn all_of_the_system() -> Vec<(String, Vec<u8>)> {
    let raw = pack::FILES.lines().find_map(|f| std::fs::read(f).ok()).expect("系统没有时区文件");
    let n = |b: &[u8], at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
    let data = n(&raw, 16);
    let rows = raw[n(&raw, 12)..data].chunks_exact(52);
    rows.map(|r| (String::from_utf8(r[..40].split(|&b| b == 0).next().unwrap().to_vec()).unwrap(), raw[data + n(r, 40)..][..n(r, 44)].to_vec())).collect()
}

/// 系统的全部时区文件，1970 到 2100 年，和 C 库算的一样：每次切换的前后一秒、每五天、随便挑的时刻。换时区要改环境变量，另起一份自己来做。
#[test]
fn every_zone_of_the_system_agrees_with_the_library() {
    const ALL: &str = "/usr/share/zoneinfo";
    if std::env::var_os("YUJIAN_TEST_ZONES").is_none() {
        let me = concat!(module_path!(), "::every_zone_of_the_system_agrees_with_the_library").split_once("::").unwrap().1;
        let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", me, "--nocapture"]).env("YUJIAN_TEST_ZONES", "1").output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
        return;
    }
    let (mut dirs, mut files) = (vec![std::path::PathBuf::from(ALL)], Vec::new());
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if e.path().is_dir() { dirs.push(e.path()) } else { files.push(e.path()) }
        }
    }
    files.sort();
    let all = files.into_iter().map(|p| (p.strip_prefix(ALL).unwrap().to_str().unwrap().to_owned(), format!(":{}", p.display()), std::fs::read(&p).unwrap()));
    // Android 没有那个目录，都在一份文件里，`TZ` 写的是名字。
    #[cfg(target_os = "android")]
    let all = all.chain(all_of_the_system().into_iter().map(|(name, raw)| (name.clone(), name, raw)));
    let (from, to) = (utc(1970, 1, 1, 0, 0), utc(2101, 1, 1, 0, 0));
    let mut seen = std::collections::HashSet::new();
    let (mut same, mut leap, mut names, mut asked) = (0, 0, String::new(), 0);
    for (name, tz, raw) in all {
        if !raw.starts_with(b"TZif") {
            continue;
        }
        names += &[" ", &name].concat();
        if !seen.insert(raw.clone()) {
            continue;
        }
        let leaps = raw[28..32] != [0; 4];
        // 切换写在零点以前的（努克，`M3.5.0/-1`）：macOS 26 的 C 库不认得，表里没有的那些年一直算成冬天。glibc、Python 和这里算的一样。
        let theirs_ends = cfg!(target_os = "macos") && raw[..raw.len() - 1].rsplit(|&b| b == b'\n').next().unwrap().windows(2).any(|w| w == b"/-");
        let to = if theirs_ends { utc(2038, 1, 1, 0, 0) } else { to };
        let Some(z) = Zone::read(raw) else {
            assert!(leaps, "{name} 认不出来");
            leap += 1;
            continue;
        };
        // 总共只切换过一次的（罗瑟拉站，1976 年 12 月起才有人）：musl 1.2.6 连那以前的也照末尾那一行算，所以从那一刻起比。glibc 和这里算的一样。
        let from = if cfg!(target_env = "musl") && z.times == 1 { from.max(z.time(0)) } else { from };
        // SAFETY: 这一份只跑这一个测试，没有别的线程看环境变量。
        unsafe {
            std::env::set_var("TZ", &tz);
            libc::tzset();
        }
        let mut check = |t: i64| {
            // SAFETY: 两个指针都指向合法的本地变量。
            let theirs = unsafe {
                let mut tm: libc::tm = core::mem::zeroed();
                assert!(!libc::localtime_r(&t, &mut tm).is_null());
                tm.tm_gmtoff as i64
            };
            asked += 1;
            assert_eq!(z.offset(t), theirs, "{name} {t} {:?}", civil(t));
        };
        let mut ends: Vec<i64> = (0..z.times).map(|i| z.time(i)).collect();
        if let Some(Tail { std, dst: Some((dst, a, b)) }) = &z.tail {
            ends.extend((1970..2101).flat_map(|y| [a.at(y) - std, b.at(y) - dst]));
        }
        ends.into_iter().flat_map(|t| [t - 1, t, t + 1]).filter(|t| (from..to).contains(t)).for_each(&mut check);
        (from..to).step_by(5 * 86400).for_each(&mut check);
        let mut x = same + 1;
        for _ in 0..500 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            check(from + (x % (to - from) as u64) as i64);
        }
        same += 1;
    }
    println!("一样 {same} 份，闰秒 {leap} 份，问了 {asked} 次");
    for must in ["Australia/Lord_Howe", "Africa/Casablanca", "Europe/Dublin", "America/New_York", "Asia/Tokyo", "Asia/Kathmandu"] {
        assert!(names.is_empty() && cfg!(not(target_os = "android")) || names.contains(must), "{must}");
    }
}

/// 系统的全部时区文件都没有事；写坏了的（多半在头上那几个数、第几种、末尾那一行）认得出来，C 库就不会照它读。
#[cfg(target_os = "linux")]
#[test]
fn a_damaged_file_is_not_given_to_the_library() {
    let dir = fsx::test_dir("zone-sound");
    let path = dir.join("localtime");
    let good = |raw: &[u8]| {
        std::fs::write(&path, raw).unwrap();
        sound(path.to_str().unwrap())
    };
    let mut dirs = vec![std::path::PathBuf::from("/usr/share/zoneinfo")];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { dirs.push(p) } else { assert!(sound(p.to_str().unwrap()), "{p:?}") }
        }
    }
    let plain = file(&[(-100, 1), (200, 0)], &[3600, 7200], "CET-1CEST,M3.5.0,M10.5.0/3");
    assert!(good(&plain) && sound("/没有的") && good(b"") && good("不是时区文件😀".repeat(9).as_bytes()));
    const SECOND: usize = HEAD + 10;
    for (at, b) in [(32, 0xff), (36, 9), (SECOND + 24, 1), (SECOND + 32, 0xff), (SECOND + 35, 3), (SECOND + 39, 0), (SECOND + HEAD + 16, 2)] {
        let mut raw = plain.clone();
        raw[at] = b;
        assert!(!good(&raw), "第 {at} 个字节");
    }
    for n in HEAD..plain.len() {
        assert!(!good(&plain[..n]), "只剩 {n} 个字节");
    }
    assert!(!good(&[&plain[..plain.len() - 1], "😀\n".as_bytes()].concat()));
}

/// 只有 32 位那一段的：版本写成 `1` 的 C 库照 32 位读，别的（老的文件写的是 0）都当成后面还有 64 位的一段，长度正好占满几页时读到外面去。
#[cfg(target_os = "linux")]
#[test]
fn an_old_file_is_measured_the_way_the_library_reads_it() {
    let path = fsx::test_dir("zone-old").join("localtime");
    let sound = |version: u8, chars: usize, last: u8| {
        let mut raw = [b"TZif".as_slice(), &[version], &[0; 15], &[0, 0, 0, 0, 1, chars as u32].map(u32::to_be_bytes).concat(), &[0; 6]].concat();
        raw.resize(HEAD + 6 + chars, 0);
        *raw.last_mut().unwrap() = last;
        std::fs::write(&path, &raw).unwrap();
        super::sound(path.to_str().unwrap())
    };
    for chars in [4, 4096 - HEAD - 6 - 16, 4096 - HEAD - 6] {
        let good: Vec<u8> = (0..=255).filter(|&v| sound(v, chars, 0)).collect();
        assert_eq!(good, b"1", "名字一共 {chars} 个字节");
        // 末尾是换行的，C 库往前找上一个换行，这里没有。
        assert!(!sound(b'1', chars, b'\n'));
    }
}

/// `/etc/localtime` 是管道、没有人往里写：不去打开它，启动不停在那里。
#[cfg(target_os = "linux")]
#[test]
fn a_pipe_in_the_place_of_the_file_is_not_waited_for() {
    let path = fsx::test_dir("zone-pipe").join("localtime");
    assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || tell.send(sound(path.to_str().unwrap())));
    assert_eq!(told.recv_timeout(std::time::Duration::from_secs(20)), Ok(true));
}
