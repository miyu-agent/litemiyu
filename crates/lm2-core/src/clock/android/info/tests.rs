use super::super::tests::area;
use super::super::zone_in;
use super::context_of;

const NONE: u32 = u32::MAX;

/// 前缀树的一个节点（照 AOSP `property_info_serializer` 的样子）：名字、自己的上下文（`.` 分段的前缀规则落在节点上）、孩子、
/// 不按 `.` 分段的前缀（长的在前）、精确的名字。
struct N {
    name: &'static str,
    context: u32,
    children: Vec<N>,
    prefixes: Vec<(&'static str, u32)>,
    exact: Vec<(&'static str, u32)>,
}

fn n(name: &'static str, context: u32, children: Vec<N>) -> N {
    N {
        name,
        context,
        children,
        prefixes: Vec::new(),
        exact: Vec::new(),
    }
}

fn put(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_le_bytes());
}

fn text(out: &mut Vec<u8>, s: &str) -> u32 {
    let at = out.len() as u32;
    out.extend(s.as_bytes());
    out.push(0);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    at
}

fn entry(out: &mut Vec<u8>, name: &str, context: u32) -> u32 {
    let name_at = text(out, name);
    let at = out.len() as u32;
    for v in [name_at, name.len() as u32, context, NONE] {
        put(out, v);
    }
    at
}

fn table(out: &mut Vec<u8>, items: &[u32]) -> u32 {
    let at = out.len() as u32;
    for &v in items {
        put(out, v);
    }
    at
}

fn node(out: &mut Vec<u8>, n: &N) -> u32 {
    let children: Vec<u32> = n.children.iter().map(|c| node(out, c)).collect();
    let prefixes: Vec<u32> = n.prefixes.iter().map(|&(p, c)| entry(out, p, c)).collect();
    let exact: Vec<u32> = n.exact.iter().map(|&(p, c)| entry(out, p, c)).collect();
    let own = entry(out, n.name, n.context);
    let (c, p, e) = (
        table(out, &children),
        table(out, &prefixes),
        table(out, &exact),
    );
    let at = out.len() as u32;
    for v in [
        own,
        children.len() as u32,
        c,
        prefixes.len() as u32,
        p,
        exact.len() as u32,
        e,
    ] {
        put(out, v);
    }
    at
}

/// 照格式写一份 `property_info`。
fn serialize(contexts: &[&str], root: &N) -> Vec<u8> {
    let mut out = vec![0u8; 24];
    let names: Vec<u32> = contexts.iter().map(|c| text(&mut out, c)).collect();
    let contexts_at = out.len() as u32;
    put(&mut out, names.len() as u32);
    table(&mut out, &names);
    let types_at = out.len() as u32;
    put(&mut out, 0);
    let root_at = node(&mut out, root);
    let size = out.len() as u32;
    for (i, v) in [1, 1, size, contexts_at, types_at, root_at]
        .into_iter()
        .enumerate()
    {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

const CONTEXTS: [&str; 5] = [
    "u:object_r:default_prop:s0",
    "u:object_r:system_prop:s0",
    "u:object_r:exported_system_prop:s0",
    "u:object_r:log_tag_prop:s0",
    "u:object_r:厂商_tz:s0",
];

/// 像 Android 13 那样：`persist.sys.` 归 `system_prop`，`persist.sys.timezone` 精确地归 `exported_system_prop`。
fn android13() -> Vec<u8> {
    let mut sys = n("sys", 1, Vec::new());
    sys.exact.push(("timezone", 2));
    sys.exact.push(("locale", NONE));
    let mut root = n("root", 0, vec![n("persist", NONE, vec![sys])]);
    root.prefixes.push(("log.tag.", 3));
    serialize(&CONTEXTS, &root)
}

#[test]
fn a_name_is_looked_up_like_bionic() {
    let info = android13();
    let of = |name| context_of(&info, name);
    assert_eq!(
        of("persist.sys.timezone").as_deref(),
        Some("u:object_r:exported_system_prop:s0"),
        "精确的名字"
    );
    assert_eq!(
        of("persist.sys.locale").as_deref(),
        Some("u:object_r:system_prop:s0"),
        "精确的名字没写上下文的，照上面的前缀"
    );
    assert_eq!(
        of("persist.sys.timezone_confidence").as_deref(),
        Some("u:object_r:system_prop:s0"),
        "名字的一截不算精确"
    );
    assert_eq!(
        of("log.tag.中文🙂").as_deref(),
        Some("u:object_r:log_tag_prop:s0"),
        "不按 . 分段的前缀"
    );
    assert_eq!(
        of("ro.build.version").as_deref(),
        Some("u:object_r:default_prop:s0"),
        "什么都没对上的照根"
    );
    assert_eq!(
        of("persist.timezone").as_deref(),
        Some("u:object_r:default_prop:s0")
    );
}

#[test]
fn a_broken_info_file_finds_nothing() {
    let good = android13();
    let key = "persist.sys.timezone";
    let mut newer = good.clone();
    newer[4..8].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(context_of(&newer, key), None, "要更新的 libc 才读得了");
    assert_eq!(
        context_of(&good[..good.len() - 4], key),
        None,
        "截断（size 对不上）"
    );
    assert_eq!(context_of(&good[..20], key), None, "头都不全");
    let mut lied = good.clone();
    let cut = lied.len() / 2;
    lied.truncate(cut);
    lied[8..12].copy_from_slice(&(cut as u32).to_le_bytes());
    assert_eq!(context_of(&lied, key), None, "size 改小了、后半截没了");
    // 根节点的孩子数改得很大：文件放不下这张表，算坏。
    let root_at = u32::from_le_bytes(good[20..24].try_into().unwrap()) as usize;
    let mut many = good.clone();
    many[root_at + 4..root_at + 8].copy_from_slice(&0x4000_0000u32.to_le_bytes());
    assert_eq!(context_of(&many, key), None, "个数太多");
    // 上下文的名字里有 `/`：不能当文件名。
    let mut slash = good.clone();
    let at = slash
        .windows(14)
        .position(|w| w == b"exported_syste")
        .unwrap();
    slash[at] = b'/';
    assert_eq!(context_of(&slash, key), None, "上下文的名字里有 /");
    // 精确名的上下文序号越界。
    let mut far = good;
    let at = far.windows(9).position(|w| w == b"timezone\0").unwrap();
    let entry = at + 12; // 名字补齐到 4 字节以后是条目
    far[entry + 8..entry + 12].copy_from_slice(&99u32.to_le_bytes());
    assert_eq!(context_of(&far, key), None, "序号越界");
}

#[test]
fn a_child_table_pointing_back_up_still_ends() {
    let mut info = android13();
    // 把 `persist` 的孩子表改成指回根：名字一段一段往下走，段数走完就停。
    let root_at = u32::from_le_bytes(info[20..24].try_into().unwrap());
    let persist = info.windows(8).position(|w| w == b"persist\0").unwrap();
    let persist_entry = persist + 8;
    let persist_node = info
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .position(|(i, w)| i * 4 > persist_entry && *w == (persist_entry as u32).to_le_bytes())
        .unwrap()
        * 4;
    let table_at = u32::from_le_bytes(
        info[persist_node + 8..persist_node + 12]
            .try_into()
            .unwrap(),
    ) as usize;
    info[table_at..table_at + 4].copy_from_slice(&root_at.to_le_bytes());
    let deep = "persist.root.persist.root.persist.root.persist.x";
    assert!(context_of(&info, deep).is_some());
}

/// 一个假的 `/dev/__properties__`：文件名 → 内容。
fn dir(files: Vec<(&'static str, Vec<u8>)>) -> impl Fn(&str) -> Option<Vec<u8>> {
    move |name| {
        files
            .iter()
            .find(|(f, _)| *f == name)
            .map(|(_, b)| b.clone())
    }
}

const TZ: (&str, &str) = ("persist.sys.timezone", "Asia/Tokyo");

#[test]
fn the_zone_is_read_from_whichever_file_holds_it() {
    let with = || area(&[("persist.sys.locale", "ja-JP"), TZ]);
    let without = || area(&[("persist.sys.locale", "ja-JP")]);
    // Android 14 起：在 timezone_prop 里（没有 property_info 也找得到）。
    let read = dir(vec![("u:object_r:timezone_prop:s0", with())]);
    assert_eq!(zone_in(&read).as_deref(), Some("Asia/Tokyo"));
    // Android 12、13（真机 vivo）：在 exported_system_prop 里，timezone_prop 这个文件不存在，system_prop 里没有。
    let read = dir(vec![
        ("property_info", android13()),
        ("u:object_r:system_prop:s0", without()),
        ("u:object_r:exported_system_prop:s0", with()),
    ]);
    assert_eq!(zone_in(&read).as_deref(), Some("Asia/Tokyo"));
    // property_info 读不了：照候选表也找到 exported_system_prop。
    let read = dir(vec![
        ("u:object_r:system_prop:s0", without()),
        ("u:object_r:exported_system_prop:s0", with()),
    ]);
    assert_eq!(zone_in(&read).as_deref(), Some("Asia/Tokyo"));
    // 厂商把它挪到候选表里没有的上下文：照 property_info 找得到。
    let mut sys = n("sys", 1, Vec::new());
    sys.exact.push(("timezone", 4));
    let vendor = serialize(
        &CONTEXTS,
        &n("root", 0, vec![n("persist", NONE, vec![sys])]),
    );
    let read = dir(vec![
        ("property_info", vendor.clone()),
        ("u:object_r:system_prop:s0", without()),
        (
            "u:object_r:厂商_tz:s0",
            area(&[("persist.sys.timezone", "Europe/Paris")]),
        ),
    ]);
    assert_eq!(zone_in(&read), None, "上下文的名字带中文，不当文件名");
    let mut sys = n("sys", 1, Vec::new());
    sys.exact.push(("timezone", 3));
    let vendor = serialize(
        &CONTEXTS,
        &n("root", 0, vec![n("persist", NONE, vec![sys])]),
    );
    let read = dir(vec![
        ("property_info", vendor),
        ("u:object_r:system_prop:s0", without()),
        (
            "u:object_r:log_tag_prop:s0",
            area(&[("persist.sys.timezone", "Europe/Paris")]),
        ),
    ]);
    assert_eq!(
        zone_in(&read).as_deref(),
        Some("Europe/Paris"),
        "照 property_info 指的那个"
    );
    // property_info 指的那个文件里没有：接着按候选表找。
    let read = dir(vec![
        ("property_info", android13()),
        ("u:object_r:exported_system_prop:s0", without()),
        ("u:object_r:timezone_prop:s0", with()),
    ]);
    assert_eq!(zone_in(&read).as_deref(), Some("Asia/Tokyo"));
}

#[test]
fn no_zone_when_nothing_holds_it() {
    let without = area(&[("persist.sys.locale", "ja-JP")]);
    let read = dir(vec![
        ("property_info", android13()),
        ("u:object_r:system_prop:s0", without.clone()),
        ("u:object_r:exported_system_prop:s0", without.clone()),
    ]);
    assert_eq!(zone_in(&read), None, "两处都没有");
    let mut cut = area(&[TZ]);
    let v = cut.windows(10).position(|w| w == b"Asia/Tokyo").unwrap();
    cut.truncate(v + 4);
    let read = dir(vec![
        ("property_info", android13()[..40].to_vec()),
        ("u:object_r:exported_system_prop:s0", cut),
    ]);
    assert_eq!(zone_in(&read), None, "两个文件都截断了");
    assert_eq!(zone_in(&dir(Vec::new())), None, "一个文件都没有");
}
