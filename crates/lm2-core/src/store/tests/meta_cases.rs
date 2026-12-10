//! `meta.json` 原地盖写、不刷盘；断电留下空的、半截的照日志补出来列得出、看得了（打开照旧报读不懂），旧的照它读（2026-11-27
//! 帮手五十六）。

use super::*;
use crate::presets::Chosen;
use std::os::unix::fs::MetadataExt;

/// 一个跑过两轮的主会话：第一句话前面带着环境说明（同 `facts/env.txt`、`facts/model.txt` 的写法）。
fn two_turns(data: &Path, id: &str) -> Session {
    let mut s = create(data, id, Path::new("/w/proj"), "p/m").expect("建得了");
    let context = "<env time=\"Fri 2026-11-27 18:00–18:10\" timezone=\"UTC+09:00\" cwd=\"/w/proj\"/>\n\
        <session id=\"x\"/>\n<model provider=\"p\" name=\"m\" effort=\"default\"/>\n";
    for line in [
        crate::record::user("第一句话\n第二行", Some(context)),
        crate::record::end("completed", None),
        crate::record::user("又一句", None),
        crate::record::end("completed", None),
    ] {
        s.append(&line).expect("写得进");
    }
    s.meta.preview = preview("第一句话\n第二行");
    s.meta.turns = 2;
    s.save_meta().expect("写得进");
    s
}

fn meta_path(data: &Path, id: &str) -> PathBuf {
    root(data).join(id).join("meta.json")
}

#[test]
fn each_turn_rewrites_meta_in_place_and_a_shorter_one_still_reads() {
    let data = scratch("meta-in-place");
    let mut s = two_turns(&data, "e1");
    let path = meta_path(&data, "e1");
    let inode = std::fs::metadata(&path).expect("有").ino();
    s.meta.preview = "长长长长长长长长长长长长长长长长长长长长".into();
    s.save_meta().expect("写得进");
    s.meta.preview = "短".into();
    s.meta.turns = 3;
    s.save_meta().expect("写得进");
    assert_eq!(
        std::fs::metadata(&path).expect("有").ino(),
        inode,
        "原地盖写，没换文件"
    );
    assert!(!root(&data).join("e1/meta.json.tmp").exists());
    let text = std::fs::read_to_string(&path).expect("读得了");
    assert!(text.ends_with(' '), "比原来短的补空格：{text:?}");
    drop(s);
    let listed = list(&data).expect("列得了");
    assert_eq!((listed[0].preview.as_str(), listed[0].turns), ("短", 3));
    let _ = std::fs::remove_dir_all(data);
}

/// 断电以后 `meta.json` 是空的、半截的：照日志补出来，列得出、只读地看得了；打开照旧报读不懂（补出来的预设是「全部功能」，不一定
/// 是原来的）。
#[test]
fn an_empty_or_half_meta_is_rebuilt_from_the_log_for_listing_only() {
    for (case, bytes) in [
        ("empty", &b""[..]),
        ("half", &b"{\"id\":\"e3\",\"title\":\"\",\"crea"[..]),
        ("zeros", &[0u8; 300][..]),
    ] {
        let data = scratch(&format!("meta-broken-{case}"));
        drop(two_turns(&data, "e3"));
        let path = meta_path(&data, "e3");
        std::fs::write(&path, bytes).expect("写得进");
        let listed = list(&data).expect("列得了");
        assert_eq!(listed.len(), 1, "{case}：照样列得出");
        let m = &listed[0];
        assert_eq!(
            (
                m.id.as_str(),
                m.cwd.as_str(),
                m.model.as_str(),
                m.preview.as_str(),
                m.turns
            ),
            ("e3", "/w/proj", "p/m", "第一句话", 2),
            "{case}：照日志补出来"
        );
        assert!(
            m.created <= m.updated && m.created > 0,
            "{case}：时间照文件认"
        );
        assert!(check(&data, "e3").is_ok());
        let (viewed, _) = view(&data, "e3", 4).expect("只读看得了");
        assert_eq!(viewed.preview, "第一句话");
        assert_eq!(peek(&data, "e3").expect("看得了").len(), 4);
        // 2026-11-28 帮手八十四（丁 3）：日志头一行记着预设，补出来的照常打得开（原来这里断言报读不懂）；日志里没记的另见
        // `a_rebuilt_meta_without_the_preset_in_the_log_still_does_not_open`。
        let s = open(&data, "e3").expect("记着预设的照常打得开");
        assert_eq!((s.meta.preset.clone(), s.len()), (Chosen::Full, 4));
        drop(s);
        assert_eq!(
            meta::read(&path).expect("补出来的写回去了").preview,
            "第一句话",
            "{case}"
        );
        let _ = std::fs::remove_dir_all(data);
    }
}

/// 这一步以前建的会话（日志头一行没带预设）：`meta.json` 坏了照旧只列、只读地看，打开报读不懂，也不写回去。
#[test]
fn a_rebuilt_meta_without_the_preset_in_the_log_still_does_not_open() {
    let data = scratch("meta-untagged");
    drop(two_turns(&data, "u1"));
    let log = root(&data).join("u1/log.jsonl");
    let text = std::fs::read_to_string(&log).expect("读得了");
    let tag = r#","preset":{"name":"full"}"#;
    assert!(
        text.lines()
            .next()
            .expect("有")
            .ends_with(&format!("{tag}}}")),
        "{text}"
    );
    std::fs::write(&log, text.replacen(tag, "", 1)).expect("写得进");
    std::fs::write(meta_path(&data, "u1"), b"").expect("写得进");
    assert_eq!(list(&data).expect("列得了")[0].preview, "第一句话");
    assert!(
        matches!(open(&data, "u1"), Err(OpenError::Io(e)) if e.kind() == std::io::ErrorKind::InvalidData),
        "打开同改之前一样报读不懂"
    );
    assert!(check(&data, "u1").is_ok(), "打不开的放开了锁");
    assert!(
        std::fs::read(meta_path(&data, "u1"))
            .expect("在")
            .is_empty(),
        "没写回去"
    );
    let _ = std::fs::remove_dir_all(data);
}

/// 断电以后带预设的会话 `meta.json` 坏了（丁 3 的红测试：改之前报读不懂）：照日志头一行记的预设补，照常打开，预设还是那一张；
/// 头一行写过以后换的预设另记一条，补的时候照最后一条。记进日志的那一格不进请求。
#[test]
fn a_session_with_a_preset_reopens_after_its_meta_is_lost() {
    let data = scratch("meta-lost-preset");
    let mut s = create(&data, "p1", Path::new("/w"), "p/m").expect("建得了");
    s.meta.preset = Chosen::Bare;
    s.save_meta().expect("写得进");
    let said = crate::record::user("头一句：中文😀结尾是字", Some("<env/>\n"));
    s.append(&said).expect("写得进");
    s.append(&crate::record::end("completed", None))
        .expect("写得进");
    let mut first = Vec::new();
    s.read(0, &mut first).expect("读得了");
    assert_eq!(
        first[..said.len() - 1],
        said[..said.len() - 1],
        "头一行只在最后多一格"
    );
    assert!(first.ends_with(br#","preset":{"name":"bare"}}"#));
    let media = crate::drivers::Media {
        sees: true,
        blobs: Path::new("/nonexistent"),
        counting: false,
        replay: crate::models::Replay::Echo,
    };
    let wire = |line: &[u8]| {
        let mut out = Vec::new();
        crate::record::openai_chat(line, &media, &mut out).expect("编得出");
        out
    };
    assert_eq!(wire(&first), wire(&said), "请求一个字节不变");
    drop(s);
    std::fs::write(meta_path(&data, "p1"), [0u8; 64]).expect("写得进");
    let mut s = open(&data, "p1").expect("开得了");
    assert_eq!((s.meta.preset.clone(), s.len()), (Chosen::Bare, 2));
    // 中途换了的（现在的程序里没有这条路，存储照样记）：另记一条，补的时候照它。
    let pin = crate::presets::Pin {
        name: "只读".into(),
        unlisted: false,
        ..crate::presets::Pin::default()
    };
    s.meta.preset = Chosen::Custom(pin.clone());
    s.save_meta().expect("写得进");
    assert_eq!(s.len(), 3, "另记了一条");
    let mut last = Vec::new();
    s.read(2, &mut last).expect("读得了");
    assert!(
        last.starts_with(r#"{"k":"preset","preset":{"name":"只读""#.as_bytes()),
        "{}",
        String::from_utf8_lossy(&last)
    );
    assert!(!crate::record::is_message(&last));
    drop(s);
    std::fs::write(meta_path(&data, "p1"), b"{\"id\":").expect("写得进");
    let s = open(&data, "p1").expect("开得了");
    assert_eq!(s.meta.preset, Chosen::Custom(pin));
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}

/// 子会话不记（派它的会话、第几层日志里没有）：`meta.json` 坏了照旧打不开。
#[test]
fn a_child_session_is_not_tagged() {
    let data = scratch("meta-child");
    drop(create(&data, "m1", Path::new("/w"), "p/m").expect("建得了"));
    let lineage = Lineage {
        parent: "m1".into(),
        job: "j1".into(),
        depth: 1,
        fork: None,
    };
    let child = create_child(&data, ("k1", Path::new("/w"), "p/m"), lineage).expect("建得了");
    child
        .append(&crate::record::user("派的活", None))
        .expect("写得进");
    let mut line = Vec::new();
    child.read(0, &mut line).expect("读得了");
    assert!(!line.windows(8).any(|w| w == br#""preset""#));
    drop(child);
    std::fs::write(meta_path(&data, "k1"), b"").expect("写得进");
    assert!(open(&data, "k1").is_err());
    let _ = std::fs::remove_dir_all(data);
}

/// 断电以后 `meta.json` 是旧的（最后几轮原地盖写的还没落盘）：照它读，标题这些刷过盘的都在。
#[test]
fn an_old_meta_still_opens_with_its_title() {
    let data = scratch("meta-old");
    let mut s = two_turns(&data, "e4");
    s.meta.title = "标题".into();
    s.save_meta().expect("写得进");
    let path = meta_path(&data, "e4");
    let old = std::fs::read(&path).expect("读得了");
    s.append(&crate::record::user("第三句", None))
        .expect("写得进");
    s.append(&crate::record::end("completed", None))
        .expect("写得进");
    s.meta.turns = 3;
    s.save_meta().expect("写得进");
    drop(s);
    std::fs::write(&path, &old).expect("写得进");
    let s = open(&data, "e4").expect("开得了");
    assert_eq!(
        (s.len(), s.meta.title.as_str(), s.meta.turns),
        (6, "标题", 2)
    );
    assert_eq!(list(&data).expect("列得了")[0].title, "标题");
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}

/// 改之前写的 `meta.json`（写到旁边再改名的，后面没有空格）照常开，第一次写就原地盖写。
#[test]
fn a_meta_written_the_old_way_opens_and_is_rewritten_in_place() {
    let data = scratch("meta-before");
    drop(two_turns(&data, "e5"));
    let path = meta_path(&data, "e5");
    std::fs::write(
        &path,
        r#"{"id":"e5","title":"旧","created":1,"updated":2,"cwd":"/w","model":"p/m","preview":"一","turns":7}"#,
    )
    .expect("写得进");
    let inode = std::fs::metadata(&path).expect("有").ino();
    let mut s = open(&data, "e5").expect("开得了");
    assert_eq!(
        (s.meta.title.as_str(), s.meta.turns, s.meta.created),
        ("旧", 7, 1)
    );
    s.meta.turns = 8;
    s.save_meta().expect("写得进");
    assert_eq!(std::fs::metadata(&path).expect("有").ino(), inode);
    assert_eq!(meta::read(&path).expect("读得了").turns, 8);
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}

/// 带预设的会话（给得比全部功能少的）建好、记下预设的那一次写刷一次盘，之后的回合不刷；全部功能的会话 80 轮一次都不刷
/// （2026-11-28 帮手五十六）。和全部功能给得一样多的自定义预设不刷；预设换了的那一次刷。
#[test]
fn only_a_preset_that_gives_less_is_flushed_once() {
    use crate::presets::Pin;
    let data = scratch("meta-preset");
    let mut full = two_turns(&data, "f1");
    for _ in 0..80 {
        full.append(&crate::record::end("completed", None))
            .expect("写得进");
        full.meta.turns += 1;
        full.save_meta().expect("写得进");
    }
    assert_eq!(
        full.saved.syncs, 0,
        "全部功能的 80 轮：meta.json 一次都不刷"
    );
    let mut bare = create(&data, "b1", Path::new("/w"), "p/m").expect("建得了");
    bare.meta.preset = Chosen::Bare;
    bare.save_meta().expect("写得进");
    assert_eq!(bare.saved.syncs, 1, "记下预设的那一次刷了");
    bare.meta.turns = 5;
    bare.save_meta().expect("写得进");
    assert_eq!(bare.saved.syncs, 1, "之后的回合不刷");
    let open_all = Pin {
        name: "everything".into(),
        unlisted: true,
        ..Pin::default()
    };
    let mut same = create(&data, "c1", Path::new("/w"), "p/m").expect("建得了");
    same.meta.preset = Chosen::Custom(open_all.clone());
    same.save_meta().expect("写得进");
    assert_eq!(same.saved.syncs, 0, "给得和全部功能一样多：不刷");
    let mut fewer = open_all;
    fewer.features.insert("shell".into(), false);
    same.meta.preset = Chosen::Custom(fewer);
    same.save_meta().expect("写得进");
    assert_eq!(same.saved.syncs, 1, "换成关了一样的：刷");
    drop((full, bare, same));
    let reopened = open(&data, "b1").expect("开得了");
    assert_eq!(reopened.meta.preset, Chosen::Bare, "预设记下了");
    assert_eq!(reopened.saved.syncs, 0);
    let _ = std::fs::remove_dir_all(data);
}

/// 帮手六十八乙 B-1：子代理的会话建好时 `meta.json` 不刷盘（[`create_child`] 写到旁边再改名），断电以后可能是空的；照日志补出来的
/// 没有 `parent`，列会话时就当成主会话列出来了（改之前读不懂的直接跳过），删父会话时也不跟着删。日志里头一句带着派它的会话
/// （`from`），照它补得出来。
#[test]
fn a_child_whose_meta_was_lost_is_still_not_listed_as_a_main_session() {
    let data = scratch("meta-broken-child");
    let parent = create(&data, "p9", Path::new("/w/项目"), "p/m").expect("建得了");
    parent
        .append(&crate::record::user("派一个子代理", None))
        .expect("写得进");
    let lineage = Lineage {
        parent: "p9".into(),
        job: "j1".into(),
        depth: 1,
        fork: None,
    };
    let child = create_child(&data, ("k9", Path::new("/w/项目"), "p/m"), lineage).expect("建得了");
    let context = "<env time=\"t\" timezone=\"UTC+09:00\" cwd=\"/w/项目\"/>\n\
        <session id=\"k9\"/>\n<model provider=\"p\" name=\"m\" effort=\"default\"/>\n";
    child
        .append(&crate::record::user_from(
            "查一查这个目录🙂",
            Some(context),
            "p9",
            None,
        ))
        .expect("写得进");
    child
        .append(&crate::record::end("completed", None))
        .expect("写得进");
    drop((parent, child));
    std::fs::write(meta_path(&data, "k9"), b"").expect("写得进");
    let ids: Vec<String> = list(&data)
        .expect("列得了")
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["p9"], "子会话的 meta.json 坏了也不当主会话列");
    assert_eq!(children(&data, "p9"), ["k9"], "还认得出它是谁派的");
    remove(&data, "p9").expect("删得了");
    assert!(!root(&data).join("k9").exists(), "删父会话时子会话跟着删");
    let _ = std::fs::remove_dir_all(data);
}

/// 主会话的头一句是别的会话发来的话（`peers.rs` 也用 `user_from`）：日志记着预设，`meta.json` 坏了照旧当主会话列、打得开（帮手六十八
/// B-1 的修法单用时会把它当成子会话）。
#[test]
fn a_main_session_opened_by_a_peer_stays_a_main_session() {
    let data = scratch("meta-broken-peer");
    let s = create(&data, "q1", Path::new("/w"), "p/m").expect("建得了");
    s.append(&crate::record::user_from(
        "别的会话说：你好🙂",
        None,
        "q0",
        None,
    ))
    .expect("写得进");
    drop(s);
    std::fs::write(meta_path(&data, "q1"), b"").expect("写得进");
    let ids: Vec<String> = list(&data)
        .expect("列得了")
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["q1"]);
    assert!(open(&data, "q1").is_ok());
    let _ = std::fs::remove_dir_all(data);
}

/// 预设里「注入环境信息」关掉的几项（2026-11-29，`env-*`）跟着别的开关一起记进日志头一行：`meta.json` 坏了照日志补出来的那一份
/// 照样关着它们。
#[test]
fn switched_off_facts_ride_in_the_log_and_come_back_with_the_preset() {
    use crate::presets::{Fact, Pin};
    let data = scratch("meta-lost-facts");
    let mut pin = Pin {
        name: "安静😀".into(),
        unlisted: true,
        ..Pin::default()
    };
    pin.features.insert(Fact::Time.key().into(), false);
    pin.features.insert(Fact::Profile.key().into(), false);
    let mut s = create(&data, "f1", Path::new("/w"), "p/m").expect("建得了");
    s.meta.preset = Chosen::Custom(pin.clone());
    s.save_meta().expect("写得进");
    s.append(&crate::record::user("头一句", Some("<env cwd=\"/w\"/>\n")))
        .expect("写得进");
    let mut first = Vec::new();
    s.read(0, &mut first).expect("读得了");
    let text = String::from_utf8_lossy(&first).into_owned();
    assert!(
        text.contains(r#""env-profile":false"#) && text.contains(r#""env-time":false"#),
        "{text}"
    );
    drop(s);
    std::fs::write(meta_path(&data, "f1"), [0u8; 16]).expect("写得进");
    let s = open(&data, "f1").expect("开得了");
    let Chosen::Custom(back) = &s.meta.preset else {
        panic!("补回来的是自己定义的那一张")
    };
    assert!(!back.tells(Fact::Time) && !back.tells(Fact::Profile) && back.tells(Fact::Model));
    assert_eq!(s.meta.preset, Chosen::Custom(pin));
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}
