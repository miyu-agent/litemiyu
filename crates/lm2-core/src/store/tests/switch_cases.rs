//! 会话当中换预设（2026-11-30）：写 `meta.json` 时日志里另记一条设置（不在哪一轮里），重开照最后一条（`meta.json` 没写成的也对）；
//! 日志头一行带的那一格不算换过；拼请求读的那几格里没有它。

use super::*;
use crate::presets::{Chosen, Pin};
use crate::record::read::{Kind, Record};

fn reading() -> Chosen {
    Chosen::Custom(Pin {
        name: "只读😀".into(),
        unlisted: false,
        features: [("read".to_owned(), true)].into_iter().collect(),
    })
}

#[test]
fn a_preset_switched_mid_session_is_logged_and_wins_on_reopen() {
    let data = scratch("switch-reopen");
    let mut s = create(&data, "w1", Path::new("/w"), "p/m").expect("建得了");
    for line in [
        crate::record::user("第一句😀", None),
        crate::record::end("completed", None),
    ] {
        s.append(&line).expect("写得进");
    }
    s.save_meta().expect("写得进");
    assert_eq!(last_switch(s.log()), None, "头一行带的那一格不算换过");
    let before = s.len();
    s.meta.preset = Chosen::Bare;
    s.save_meta().expect("写得进");
    assert_eq!(s.len(), before + 1, "另记了一条");
    let mut line = Vec::new();
    s.read(before, &mut line).expect("读得了");
    let rec = Record::parse(&line, false).expect("读得懂");
    assert_eq!((rec.kind, rec.preset), (Kind::Preset, Some(Chosen::Bare)));
    assert!(!crate::record::is_message(&line), "不是消息，拼请求不读");
    assert_eq!(last_switch(s.log()), Some(Chosen::Bare));
    // 没换的再写一次 `meta.json`：不再记。
    s.meta.turns = 1;
    s.save_meta().expect("写得进");
    assert_eq!(s.len(), before + 1);
    // 又说了一轮，换成自己定义的。
    for line in [
        crate::record::user("第二句", None),
        crate::record::end("completed", None),
    ] {
        s.append(&line).expect("写得进");
    }
    s.meta.preset = reading();
    s.save_meta().expect("写得进");
    let dir = s.dir().to_path_buf();
    drop(s);
    let reopened = open(&data, "w1").expect("开得了");
    assert_eq!(reopened.meta.preset, reading(), "重开照最后一条");
    // `meta.json` 没写成（还是换以前的）：照日志里最后一条。
    let stale = Meta {
        preset: Chosen::Full,
        ..reopened.meta.clone()
    };
    drop(reopened);
    meta::write(&dir, &stale).expect("写得进");
    let reopened = open(&data, "w1").expect("开得了");
    assert_eq!(reopened.meta.preset, reading(), "meta.json 旧的也照日志");
    let _ = std::fs::remove_dir_all(data);
}
