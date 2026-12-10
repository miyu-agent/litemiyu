//! Android 的时区数据（A1，2026-12-03）：系统里没有 `/usr/share/zoneinfo/<名字>` 和 `/etc/localtime`，各个时区的 TZif 打包在
//! 一个 `tzdata` 文件里，bionic 的 `__bionic_open_tzdata` 读的就是它。这里照同一个格式按名字取出那一个时区的 TZif，交给
//! [`super::tzif_offset`] 照常算。
//!
//! 格式（bionic `tzcode/bionic.cpp`，整数都是大端）：头 24 字节，`tzdata2024a` 这样的版本名占 12 字节，后面是索引的起点、
//! 数据的起点、末段的起点（各 4 字节）；索引是一条条 52 字节的记录：名字 40 字节（不足的补 0）、在数据段里的起点、长度、
//! 一格不用的（各 4 字节）。
//!
//! 时区的名字从哪里来：Android 不经环境变量告诉程序本机时区（bionic 读系统属性 `persist.sys.timezone`），所以由起核心的一方
//! （应用）照系统的时区设 `TZ=Asia/Shanghai` 这样的名字。没设的（在 Termux 里自己运行，2026-12-05 帮手八十七）照同一个系统
//! 属性（[`system_zone`]）：不起 `getprop`、不调 bionic 的接口（要 `unsafe`），照 bionic 属性区（`prop_area`）的格式读存它的
//! 那个文件（[`property`]）。哪个文件照系统自己的 `property_info` 查（[`info`]，TZ-1），查不出来的按 [`PROPS`] 的候选找。
//! 读不了、找不到的照旧当 UTC。

mod info;

#[cfg(target_os = "android")]
use std::fs::File;
#[cfg(target_os = "android")]
use std::os::unix::fs::FileExt;

/// 打包的 `tzdata` 放在哪几处，照 bionic 找的先后：可以单独升级的时区 APEX（Android 10 起）、Android 8～9 升级时放的、系统
/// 自带的那一份。
#[cfg(target_os = "android")]
const FILES: [&str; 3] = [
    "/apex/com.android.tzdata/etc/tz/tzdata",
    "/data/misc/zoneinfo/current/tzdata",
    "/system/usr/share/zoneinfo/tzdata",
];

/// 系统属性的目录：每个 SELinux 上下文一个文件（bionic 的属性区），另有 `property_info` 说哪个名字归哪个上下文。
#[cfg(target_os = "android")]
const PROPERTIES: &str = "/dev/__properties__";

/// 存时区的那个属性。
const ZONE_KEY: &str = "persist.sys.timezone";

/// `property_info` 查不出来时（Android 7、8 没有这个文件；坏了的）按先后找的几个上下文：AOSP `system/sepolicy` 的
/// `private/property_contexts` 里 `persist.sys.timezone` 待过的地方。14 起是 `timezone_prop`；12、13 是
/// `exported_system_prop`（2026-12-07 真机 vivo Android 13 上就在这里，帮手八十七原来只找另外两个，所以读不到）；7～11 没有
/// 单独的一行，归 `persist.sys.` 前缀的 `system_prop`。应用的进程读得了它们（bionic 在应用里读的就是它们）。
const PROPS: [&str; 3] = [
    "u:object_r:timezone_prop:s0",
    "u:object_r:exported_system_prop:s0",
    "u:object_r:system_prop:s0",
];

/// 系统设的时区名（系统属性 `persist.sys.timezone`）：读一次留着（一个进程里不会变，bionic 也只在属性的序号变了时重读）。
#[cfg(target_os = "android")]
pub(super) fn system_zone() -> Option<String> {
    static ZONE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ZONE.get_or_init(|| system_property(ZONE_KEY, &PROPS))
        .clone()
}

/// 名字是 `key` 的系统属性的值，照 [`property_in`] 读 `/dev/__properties__`；`candidates` 是 `property_info` 查不出来时按先后找的
/// 上下文。每次都读文件，要留着的由调的一方留（RL-1：`setup/tls.rs` 读系统的 API 级别也用它）。
#[cfg(target_os = "android")]
pub(crate) fn system_property(key: &str, candidates: &[&str]) -> Option<String> {
    property_in(
        &|file| std::fs::read(format!("{PROPERTIES}/{file}")).ok(),
        key,
        candidates,
    )
}

/// [`system_zone`] 的查法（[`property_in`] 查 `persist.sys.timezone`，候选是 [`PROPS`]），测试换成假的文件。
#[cfg(test)]
pub(super) fn zone_in(read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<String> {
    property_in(read, ZONE_KEY, &PROPS)
}

/// 查系统属性 `key`，`read(文件名)` 读 `/dev/__properties__` 下的一个文件：先照 `property_info` 查出这个属性归哪个上下文、
/// 读那个文件；那里没有（`property_info` 读不了、坏了、查不出来、那个文件里没有）再按 `candidates` 的先后找。
fn property_in(
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    key: &str,
    candidates: &[&str],
) -> Option<String> {
    let listed = read("property_info").and_then(|bytes| info::context_of(&bytes, key));
    listed
        .into_iter()
        .chain(candidates.iter().map(|&file| file.to_owned()))
        .find_map(|file| property(&read(&file)?, key))
}

/// 属性区（bionic `system_properties/prop_area.cpp`，整数都是本机字节序，Android 上都是小端）：头 128 字节（已用的字节、序号、
/// 魔数 `PROP`、版本、28 个保留的整数），后面的偏移都从头的末尾算起。名字照 `.` 分段，每一段一层：一层是一棵二叉树（先比长短、
/// 再逐字节比），节点（`prop_bt`）是名字长、属性的偏移、左、右、下一层的偏移（各 4 字节）再跟名字；第一个节点（偏移 0）是
/// 根。属性（`prop_info`）是序号（4 字节）再跟 92 字节的值（以 0 结尾）；序号带长属性的标记的，值不在这里（时区名不会这么长）。
const AREA_HEAD: usize = 128;
const AREA_MAGIC: u32 = 0x504f_5250;
const NODE: usize = 20;
const VALUE: usize = 92;
const LONG: u32 = 1 << 16;

/// 属性区 `area` 里名字是 `name` 的属性的值。格式不对、找不到、是空的都是 `None`。
pub(super) fn property(area: &[u8], name: &str) -> Option<String> {
    let int = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            area.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let to = |offset: u32| AREA_HEAD.checked_add(usize::try_from(offset).ok()?);
    if int(8)? != AREA_MAGIC {
        return None;
    }
    // 坏了的文件里偏移可能绕成圈：一共走不了比节点数更多步。
    let mut budget = area.len() / NODE;
    let mut node = AREA_HEAD;
    for part in name.split('.') {
        if part.is_empty() {
            return None;
        }
        let mut at = to(int(node.checked_add(16)?).filter(|&c| c != 0)?)?;
        loop {
            budget = budget.checked_sub(1)?;
            let len = usize::try_from(int(at)?).ok()?;
            let start = at.checked_add(NODE)?;
            let here = area.get(start..start.checked_add(len)?)?;
            let next = match part.len().cmp(&len).then_with(|| part.as_bytes().cmp(here)) {
                std::cmp::Ordering::Equal => break,
                std::cmp::Ordering::Less => int(at.checked_add(8)?)?,
                std::cmp::Ordering::Greater => int(at.checked_add(12)?)?,
            };
            at = to(Some(next).filter(|&n| n != 0)?)?;
        }
        node = at;
    }
    let info = to(int(node.checked_add(4)?).filter(|&p| p != 0)?)?;
    if int(info)? & LONG != 0 {
        return None;
    }
    let value = area.get(info.checked_add(4)?..info.checked_add(4 + VALUE)?)?;
    let len = value.iter().position(|&b| b == 0)?;
    let text = std::str::from_utf8(&value[..len]).ok()?;
    (!text.is_empty()).then(|| text.to_owned())
}

/// 头有多长、索引一条多长、名字占多少。
const HEADER: usize = 24;
const ENTRY: usize = 52;
const NAME: usize = 40;

/// 名字是 `name` 的那一个时区的 TZif（照 [`FILES`] 的先后，头一份里有这个名字的）。哪一份里都没有、读不了的是 `None`。
#[cfg(target_os = "android")]
pub(super) fn named(name: &str) -> Option<Vec<u8>> {
    FILES.iter().find_map(|path| {
        let file = File::open(path).ok()?;
        unpack(&|at, len| read_at(&file, at, len), name)
    })
}

#[cfg(target_os = "android")]
fn read_at(file: &File, at: u64, len: usize) -> Option<Vec<u8>> {
    let mut buf = vec![0; len];
    file.read_exact_at(&mut buf, at).ok()?;
    Some(buf)
}

/// 照格式从一份打包的数据里取出 `name` 那一个时区。`read(起点, 长度)` 读那一段，读不全的是 `None`。头不对、索引的位置
/// 对不上、名字找不到的都是 `None`。
pub(super) fn unpack(read: &dyn Fn(u64, usize) -> Option<Vec<u8>>, name: &str) -> Option<Vec<u8>> {
    if name.is_empty() || name.len() >= NAME {
        return None;
    }
    let head = read(0, HEADER)?;
    if !head.starts_with(b"tzdata") {
        return None;
    }
    let int = |d: &[u8], at: usize| -> Option<u32> {
        Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?))
    };
    let index = int(&head, 12)?;
    let data = int(&head, 16)?;
    let span = usize::try_from(data.checked_sub(index)?).ok()?;
    if span % ENTRY != 0 {
        return None;
    }
    let entries = read(u64::from(index), span)?;
    entries.as_chunks::<ENTRY>().0.iter().find_map(|entry| {
        let len = entry[..NAME].iter().position(|&b| b == 0).unwrap_or(NAME);
        if &entry[..len] != name.as_bytes() {
            return None;
        }
        let start = int(entry, NAME)?;
        let length = usize::try_from(int(entry, NAME + 4)?).ok()?;
        read(u64::from(data).checked_add(u64::from(start))?, length)
    })
}

#[cfg(test)]
pub(in crate::clock) mod tests {
    use super::*;

    /// 照格式拼一份打包的数据：`zones` 是（名字, 内容）。
    fn pack(zones: &[(&str, &[u8])]) -> Vec<u8> {
        let index = HEADER as u32;
        let data = index + (zones.len() * ENTRY) as u32;
        let mut out = b"tzdata2026z\0".to_vec();
        out.extend(index.to_be_bytes());
        out.extend(data.to_be_bytes());
        out.extend(0u32.to_be_bytes());
        let mut start = 0u32;
        for (name, body) in zones {
            let mut entry = name.as_bytes().to_vec();
            entry.resize(NAME, 0);
            entry.extend(start.to_be_bytes());
            entry.extend((body.len() as u32).to_be_bytes());
            entry.extend(0u32.to_be_bytes());
            out.extend(entry);
            start += body.len() as u32;
        }
        for (_, body) in zones {
            out.extend(*body);
        }
        out
    }

    fn reader(blob: &[u8]) -> impl Fn(u64, usize) -> Option<Vec<u8>> + '_ {
        move |at, len| {
            let at = usize::try_from(at).ok()?;
            blob.get(at..at.checked_add(len)?).map(<[u8]>::to_vec)
        }
    }

    #[test]
    fn a_zone_is_found_by_its_whole_name() {
        let blob = pack(&[
            ("Asia/Shanghai", b"TZif-shanghai"),
            ("Asia/Shanghai2", b"TZif-other"),
            ("火星/奥林帕斯山🙂", b"TZif-mars"),
        ]);
        let read = reader(&blob);
        assert_eq!(
            unpack(&read, "Asia/Shanghai").as_deref(),
            Some(&b"TZif-shanghai"[..])
        );
        assert_eq!(
            unpack(&read, "Asia/Shanghai2").as_deref(),
            Some(&b"TZif-other"[..])
        );
        assert_eq!(
            unpack(&read, "火星/奥林帕斯山🙂").as_deref(),
            Some(&b"TZif-mars"[..])
        );
        assert_eq!(unpack(&read, "Asia/Shang"), None, "名字的一截不算");
        assert_eq!(unpack(&read, ""), None);
        assert_eq!(
            unpack(&read, &"长".repeat(20)),
            None,
            "放不进 40 字节的名字"
        );
    }

    #[test]
    fn a_broken_file_finds_nothing() {
        let blob = pack(&[("Europe/Paris", b"TZif-paris")]);
        assert_eq!(
            unpack(&reader(&blob[..30]), "Europe/Paris"),
            None,
            "索引不全"
        );
        assert_eq!(
            unpack(&reader(&blob[..blob.len() - 1]), "Europe/Paris"),
            None,
            "数据不全"
        );
        let mut wrong = blob.clone();
        wrong[..6].copy_from_slice(b"TZif2\0");
        assert_eq!(unpack(&reader(&wrong), "Europe/Paris"), None, "头不对");
        let mut odd = blob.clone();
        odd[16..20].copy_from_slice(&(HEADER as u32 + 51).to_be_bytes());
        assert_eq!(unpack(&reader(&odd), "Europe/Paris"), None, "索引不是整条");
        let mut far = blob;
        let at = HEADER + NAME;
        far[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(unpack(&reader(&far), "Europe/Paris"), None, "起点越界");
    }

    /// 照属性区的格式拼一份：`props` 是（名字, 值），名字照 `.` 分段建字典树，每一层照（长短、字节）排成一棵二叉树（按给的先后
    /// 插入，同 bionic 加属性的做法）。
    pub(in crate::clock) fn area(props: &[(&str, &str)]) -> Vec<u8> {
        let mut out = vec![0u8; AREA_HEAD];
        out[8..12].copy_from_slice(&AREA_MAGIC.to_le_bytes());
        let node = |out: &mut Vec<u8>, name: &str| -> u32 {
            let at = (out.len() - AREA_HEAD) as u32;
            out.extend((name.len() as u32).to_le_bytes());
            out.extend([0u8; 16]);
            out.extend(name.as_bytes());
            while out.len() % 4 != 0 {
                out.push(0);
            }
            at
        };
        let field = |at: u32, slot: usize| AREA_HEAD + at as usize + slot;
        let root = node(&mut out, "");
        for (name, value) in props {
            let mut parent = root;
            for part in name.split('.') {
                let child = field(parent, 16);
                let mut link = child;
                let found = loop {
                    let off = u32::from_le_bytes(out[link..link + 4].try_into().unwrap());
                    if off == 0 {
                        let made = node(&mut out, part);
                        out[link..link + 4].copy_from_slice(&made.to_le_bytes());
                        break made;
                    }
                    let at = AREA_HEAD + off as usize;
                    let len = u32::from_le_bytes(out[at..at + 4].try_into().unwrap()) as usize;
                    let here = out[at + NODE..at + NODE + len].to_vec();
                    match part
                        .len()
                        .cmp(&len)
                        .then_with(|| part.as_bytes().cmp(&here))
                    {
                        std::cmp::Ordering::Equal => break off,
                        std::cmp::Ordering::Less => link = at + 8,
                        std::cmp::Ordering::Greater => link = at + 12,
                    }
                };
                parent = found;
            }
            let info = (out.len() - AREA_HEAD) as u32;
            out.extend(((value.len() as u32) << 24).to_le_bytes());
            let mut v = value.as_bytes().to_vec();
            v.resize(VALUE, 0);
            out.extend(v);
            out.extend(name.as_bytes());
            out.push(0);
            while out.len() % 4 != 0 {
                out.push(0);
            }
            let slot = field(parent, 4);
            out[slot..slot + 4].copy_from_slice(&info.to_le_bytes());
        }
        out
    }

    #[test]
    fn a_property_is_found_through_the_trie() {
        let blob = area(&[
            ("persist.sys.locale", "zh-CN"),
            ("debug.trace", "1"),
            ("persist.sys.timezone", "Asia/Tokyo"),
            ("ro.build.版本", "十三🙂"),
            ("persist.sys.tz", ""),
        ]);
        assert_eq!(
            property(&blob, "persist.sys.timezone").as_deref(),
            Some("Asia/Tokyo")
        );
        assert_eq!(
            property(&blob, "persist.sys.locale").as_deref(),
            Some("zh-CN")
        );
        assert_eq!(property(&blob, "debug.trace").as_deref(), Some("1"));
        assert_eq!(property(&blob, "ro.build.版本").as_deref(), Some("十三🙂"));
        assert_eq!(property(&blob, "persist.sys.tz"), None, "空的值");
        assert_eq!(property(&blob, "persist.sys"), None, "只是一层，没有值");
        assert_eq!(
            property(&blob, "persist.sys.timezon"),
            None,
            "名字的一截不算"
        );
        assert_eq!(property(&blob, "persist..timezone"), None);
        assert_eq!(property(&blob, ""), None);
    }

    #[test]
    fn a_broken_area_finds_nothing() {
        let blob = area(&[("persist.sys.timezone", "Europe/Paris")]);
        let mut wrong = blob.clone();
        wrong[8] ^= 1;
        assert_eq!(property(&wrong, "persist.sys.timezone"), None, "魔数不对");
        let v = blob.windows(12).position(|w| w == b"Europe/Paris").unwrap();
        assert_eq!(
            property(&blob[..v + 5], "persist.sys.timezone"),
            None,
            "值不全"
        );
        assert_eq!(
            property(&blob[..100], "persist.sys.timezone"),
            None,
            "头都不全"
        );
        // 根下面第一个节点（`persist`）的左右都指回它自己：绕圈的走到头就停。
        let mut ring = blob.clone();
        let first = AREA_HEAD + NODE;
        ring[first + 8..first + 12].copy_from_slice(&(NODE as u32).to_le_bytes());
        ring[first + 12..first + 16].copy_from_slice(&(NODE as u32).to_le_bytes());
        assert_eq!(property(&ring, "a"), None);
        assert_eq!(property(&ring, "zzzzzzzz"), None);
        // 序号带长属性的标记的，值不在这里。
        let mut long = blob;
        let v = long.windows(12).position(|w| w == b"Europe/Paris").unwrap();
        long[v - 2] |= 1;
        assert_eq!(property(&long, "persist.sys.timezone"), None, "长属性");
    }

    /// 真的系统上（模拟器、手机）：系统属性里的时区读得出来（模拟器上是有的），是个 tzdata 里有的名字。
    #[cfg(target_os = "android")]
    #[test]
    fn the_system_zone_is_read_from_the_property_area() {
        let zone = system_zone().expect("读得出 persist.sys.timezone");
        assert!(named(&zone).is_some(), "{zone}");
    }

    /// 真的系统上（模拟器、手机）：几个时区取得出来，算出来的偏移对。2026-01-15、2026-07-15 中午（UTC）各一刻。
    #[cfg(target_os = "android")]
    #[test]
    fn the_system_tzdata_gives_the_right_offsets() {
        let winter = 1_768_478_400;
        let summer = 1_784_116_800;
        let at = |name: &str, now: i64| {
            named(name).and_then(|data| super::super::tzif_offset(&data, now))
        };
        assert_eq!(at("Asia/Shanghai", winter), Some(8 * 3600));
        assert_eq!(at("Asia/Tokyo", summer), Some(9 * 3600));
        assert_eq!(at("America/New_York", winter), Some(-5 * 3600));
        assert_eq!(at("America/New_York", summer), Some(-4 * 3600));
        assert_eq!(at("Europe/London", summer), Some(3600));
        assert_eq!(named("火星/奥林帕斯山🙂"), None);
    }
}
