//! 会话的日志、`meta.json` 平常不刷盘（2026-12-01 项目主人定，帮手一百一十七）：全部功能的会话写记录、每轮写 `meta.json`、起标题
//! 一次都不刷；写进去的行当场在文件里（进程被杀掉不丢）。只有预设换成会让能力变少的（或者从它换掉）的那一次，日志、`meta.json`
//! 各刷一次：保的是「少给了能力的会话断电以后不会变成全部功能」，不是对话的内容。

use super::*;
use crate::presets::Chosen;

/// 这条线程上刷了几次会话的日志、`meta.json`（[`super::super::log::SYNCS`]）。
fn syncs() -> usize {
    super::super::log::SYNCS.with(std::cell::Cell::get)
}

#[test]
fn a_full_session_never_flushes_its_log_or_its_meta() {
    let data = scratch("never-flushed");
    let before = syncs();
    let mut s = create(&data, "n1", Path::new("/w"), "p/m").expect("建得了");
    s.save_meta().expect("写得进");
    for n in 1..=5 {
        s.append(&crate::record::user(
            "说一句：中文😀",
            (n == 1).then_some("<env/>\n"),
        ))
        .expect("写得进");
        s.append(&crate::record::end("completed", None))
            .expect("写得进");
        s.meta.turns = n;
        s.save_meta().expect("写得进");
    }
    s.meta.title = "标题🙂".into();
    s.save_meta().expect("写得进");
    assert_eq!(syncs() - before, 0, "全部功能的会话一次都不刷");
    // 写进去的当场在文件里（系统的缓存里）：不关会话，另读文件也读得到每一行。
    let log = std::fs::read(root(&data).join("n1").join("log.jsonl")).expect("读得了");
    assert_eq!(log.iter().filter(|&&b| b == b'\n').count(), s.len());
    assert!(String::from_utf8_lossy(&log).contains("说一句：中文😀"));
    drop(s);
    let s = open(&data, "n1").expect("开得了");
    assert_eq!(
        (s.len(), s.meta.turns, s.meta.title.as_str()),
        (10, 5, "标题🙂")
    );
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_session_with_a_preset_flushes_only_when_the_preset_is_recorded() {
    let data = scratch("preset-flushed");
    let before = syncs();
    let mut s = create(&data, "p1", Path::new("/w"), "p/m").expect("建得了");
    // 建带预设（给得比全部功能少）的会话：记下预设的那一次写 `meta.json` 刷一次（头一行还没写，预设记在头一行里、不另刷日志）。
    s.meta.preset = Chosen::Bare;
    s.save_meta().expect("写得进");
    assert_eq!(syncs() - before, 1, "记下预设的那一次刷");
    for n in 1..=3 {
        s.append(&crate::record::user("头几句：中文😀", None))
            .expect("写得进");
        s.append(&crate::record::end("completed", None))
            .expect("写得进");
        s.meta.turns = n;
        s.save_meta().expect("写得进");
    }
    assert_eq!(syncs() - before, 1, "之后的回合不刷");
    // 会话当中从「无功能」换掉：另记的那一条刷一次日志，`meta.json` 刷一次。
    s.meta.preset = Chosen::Full;
    s.save_meta().expect("写得进");
    assert_eq!(
        syncs() - before,
        3,
        "换预设的那一次日志、meta.json 各刷一次"
    );
    s.meta.turns = 4;
    s.save_meta().expect("写得进");
    assert_eq!(syncs() - before, 3);
    drop(s);
    let s = open(&data, "p1").expect("开得了");
    assert_eq!((s.len(), s.meta.preset.clone()), (7, Chosen::Full));
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}
