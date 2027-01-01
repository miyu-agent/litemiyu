//! 一份里有许多地方的时区文件：照名字找得到，写坏了的、认不出来的都归 C 库，不出错。
use super::super::tests::file;
use super::*;
use crate::base::fsx::test_dir;

/// 一份 `tzdata`：`all` 是名字和那个地方的时区文件。
fn pack(all: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let data = (24 + all.len() * ROW) as u32;
    let mut out = [b"tzdata2026a\0".as_slice(), &[24, data, 0].map(u32::to_be_bytes).concat()].concat();
    let mut from = 0;
    for (name, raw) in all {
        let mut row = name.as_bytes().to_vec();
        row.resize(NAME, 0);
        out.extend(row);
        out.extend([from, raw.len() as u32, 0].map(u32::to_be_bytes).concat());
        from += raw.len() as u32;
    }
    all.iter().for_each(|(_, raw)| out.extend(raw));
    out
}

fn line(line: &str) -> Vec<u8> {
    file(&[], &[0], line)
}

/// 头一次问的时候是几点：什么都没有读过。
fn first(files: &str, name: &str) -> Option<i64> {
    offset(&mut None, name.into(), files, 0)
}

/// 名字要一样才算：是别的名字的开头的、大小写不同的都不算，占满四十个字节的也找得到，排在第几行都一样。认不出来的名字归 C 库。
#[test]
fn a_place_is_found_by_its_whole_name() {
    let (long, more) = ("America/Argentina/ComodRivadavia/0123456", "America/Argentina/ComodRivadavia/01234567");
    assert_eq!(long.len(), NAME);
    let many: Vec<String> = (0..200).map(|i| format!("Etc/第{i}个😀")).collect();
    let mut all = vec![("Asia/Tokyo_", line("X-1")), ("Asia/Tokyo", line("JST-9")), (long, line("XXX2")), ("", line("XXX-7")), ("GMT+0", line("GMT0"))];
    all.extend(many.iter().enumerate().map(|(i, n)| (&n[..], line(&format!("XXX-{}", i % 24)))));
    let path = test_dir("zone-pack").join("tzdata");
    std::fs::write(&path, pack(&all)).unwrap();
    let at = path.to_str().unwrap();
    assert_eq!((first(at, "Asia/Tokyo"), first(at, long), first(at, "GMT+0")), (Some(32400), Some(-7200), Some(0)));
    assert!(many.iter().enumerate().all(|(i, n)| first(at, n) == Some(i as i64 % 24 * 3600)));
    for no in ["", "Asia/Toky", "asia/tokyo", "Asia/Tokyo/", "GMT+08:00", "GMT-3", "JST-9", ":Asia/Tokyo", "/etc/localtime", "没有的地方", more, &"长".repeat(4000)] {
        assert_eq!(first(at, no), None, "{no}");
    }
}

/// 打得开的头一份算数：后面的再有也不看（Android 12 起的 C 库也是这样）。一份都没有的归 C 库。
#[test]
fn the_first_file_that_opens_is_the_one() {
    let dir = test_dir("zone-pack-order");
    let [none, new, old] = ["没有", "新的", "旧的"].map(|n| dir.join(n).to_str().unwrap().to_owned());
    let at = &[&none[..], &new, &old].join("\n");
    std::fs::write(&new, pack(&[("Asia/Tokyo", line("JST-9"))])).unwrap();
    std::fs::write(&old, pack(&[("Asia/Tokyo", line("JST-8")), ("Asia/Seoul", line("KST-9"))])).unwrap();
    assert_eq!((first(at, "Asia/Tokyo"), first(at, "Asia/Seoul"), first(&old, "Asia/Seoul")), (Some(32400), None, Some(32400)));
    assert_eq!((first(&none, "Asia/Tokyo"), first("", "Asia/Tokyo"), first(dir.to_str().unwrap(), "Asia/Tokyo")), (None, None, None));
    // 照模块更新的在照安装包更新的前面，系统自带的在最后。
    assert!(["/apex/com.android.tzdata/", "/apex/com.android.runtime/", "/data/", "/system/"].map(|p| FILES.find(p).unwrap()).is_sorted());
    assert!(FILES.lines().all(|f| f.starts_with('/') && f.ends_with("/tzdata")));
}

/// 换了地方的当场照新的；没有换的不再看盘；换成认不出来的归 C 库，换回来又算得出。
#[test]
fn going_somewhere_else_counts_at_once() {
    let path = test_dir("zone-pack-moved").join("tzdata");
    std::fs::write(&path, pack(&[("Asia/Tokyo", line("JST-9")), ("America/New_York", file(&[(100, 1)], &[-17762, -18000], "EST5EDT,M3.2.0,M11.1.0"))])).unwrap();
    let (at, mut had) = (path.to_str().unwrap(), None);
    let mut ask = |name: &str, t| offset(&mut had, name.into(), at, t);
    assert_eq!((ask("Asia/Tokyo", 0), ask("America/New_York", 99), ask("America/New_York", 1_783_000_000)), (Some(32400), Some(-17762), Some(-14400)));
    assert_eq!((ask("GMT+08:00", 0), ask("Asia/Tokyo", 0)), (None, Some(32400)));
    std::fs::remove_file(&path).unwrap();
    assert_eq!((ask("Asia/Tokyo", 0), ask("America/New_York", 99), ask("Asia/Tokyo", 0)), (Some(32400), None, None));
}

/// 断在哪里、哪一个字节改掉了都不出错。断了的，读得到要找的那个地方的才算得出；别的归 C 库。
#[test]
fn a_damaged_pack_is_left_to_the_library() {
    let path = test_dir("zone-pack-damaged").join("tzdata");
    let at = path.to_str().unwrap();
    let ask = |raw: &[u8], name: &str| {
        std::fs::write(&path, raw).unwrap();
        first(at, name)
    };
    // 后一个地方的写在最后，少一个字节就读不全。
    let good = pack(&[("Europe/Paris", line("CET-1CEST,M3.5.0,M10.5.0/3")), ("Asia/Tokyo", line("JST-9"))]);
    assert_eq!((ask(&good, "Asia/Tokyo"), ask(&good, "Europe/Paris")), (Some(32400), Some(3600)));
    for n in 0..good.len() {
        assert_eq!(ask(&good[..n], "Asia/Tokyo"), None, "只剩 {n} 个字节");
    }
    for n in 0..good.len() {
        for b in [0, 1, 0x7f, 0xff] {
            let mut bad = good.clone();
            bad[n] = b;
            ask(&bad, "Asia/Tokyo");
        }
    }
    const SECOND: usize = 24 + ROW + NAME;
    let odd = |at: usize, with: &[u8]| {
        let mut raw = good.clone();
        raw[at..at + with.len()].copy_from_slice(with);
        ask(&raw, "Asia/Tokyo")
    };
    // 不是这种文件的；表的开头在数据后面的；表不是一行一行的；说表有 4 GB、从 4 GB 起的；说那个地方在 4 GB 以后、有 4 GB、不到一个头那么长的。
    for (at, with) in [(0, &b"TZif2"[..]), (12, &[0, 1, 0, 0]), (16, &[0, 0, 0, 127]), (16, &[0xff; 4]), (12, &[0xff; 8]), (SECOND, &[0xff; 4]), (SECOND + 4, &[0xff; 4]), (SECOND + 4, &[0, 0, 0, 9])] {
        assert_eq!(odd(at, with), None, "{at} {with:?}");
    }
    // 表的后面多一个字节，不再是一行一行的：那个地方的一行、时区文件都还读得到，也不算。
    let mut wide = pack(&[("Asia/Tokyo", line("JST-9"))]);
    wide.insert(24 + ROW, 0);
    wide[19] += 1;
    assert_eq!(ask(&wide, "Asia/Tokyo"), None);
    // 说它比 64 kB 长、真的有那么长的。
    let long = [line("JST-9"), vec![0; MOST as usize]].concat();
    assert_eq!(ask(&pack(&[("Asia/Tokyo", long)]), "Asia/Tokyo"), None);
    // 只有 32 位那一段的、带闰秒的、是空的。
    let mut old = line("JST-9");
    old[4] = 0;
    let mut leap = line("JST-9");
    leap[31] = 1;
    for raw in [old, leap, Vec::new()] {
        assert_eq!(ask(&pack(&[("Asia/Tokyo", raw)]), "Asia/Tokyo"), None);
    }
    assert_eq!((ask(b"", "Asia/Tokyo"), ask(&pack(&[]), "Asia/Tokyo")), (None, None));
}

/// 系统的每个地方都找得到，时间和直接读它的时区文件一样。
#[cfg(target_os = "android")]
#[test]
fn every_place_of_the_system_is_found() {
    let all = super::super::tests::all_of_the_system();
    assert!(all.len() > 300, "{}", all.len());
    for (name, raw) in all {
        let here = Zone::read(raw).unwrap_or_else(|| panic!("{name}")).offset(1_783_000_000);
        assert_eq!(offset(&mut None, name.clone().into(), FILES, 1_783_000_000), Some(here), "{name}");
    }
}
