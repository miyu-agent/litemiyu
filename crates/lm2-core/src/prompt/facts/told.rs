//! 预设的「注入环境信息」开关（2026-11-28，[`crate::presets::Fact`]）：每一项单独关、几项一起关、全关，回合开始带的那几块里对应的
//! 那一块没有，别的逐字节不变；回合中间变了的照开关补；压缩以后补的那几行也照它。记忆的目录 2026-11-30 起归「记忆」那一项
//! （[`crate::presets::MEMORY`]），不在这一组里。

use std::path::Path;

use super::super::preamble;
use super::{Identity, facts, refreshed};
use crate::presets::{Chosen, Fact, MEMORY, Pin};
use crate::record;
use crate::setup::Paths;
use crate::store;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/facts-told"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// 关掉 `off` 那几项的预设（别的照全部功能：`unlisted = on`）。
fn off(facts: &[Fact]) -> Chosen {
    Chosen::Custom(Pin {
        name: "x".into(),
        unlisted: true,
        features: facts.iter().map(|f| (f.key().to_owned(), false)).collect(),
    })
}

/// 同 [`off`]，再关掉「记忆」。
fn forgetting(facts: &[Fact]) -> Chosen {
    let mut features: std::collections::BTreeMap<String, bool> =
        facts.iter().map(|f| (f.key().to_owned(), false)).collect();
    features.insert(MEMORY.to_owned(), false);
    Chosen::Custom(Pin {
        name: "x".into(),
        unlisted: true,
        features,
    })
}

fn who<'a>(cwd: &'a Path, paths: &'a Paths, preset: &'a Chosen) -> Identity<'a> {
    Identity {
        cwd,
        session: "s1",
        provider: "p",
        model: "m",
        effort: None,
        paths,
        model_after: false,
        preset,
    }
}

#[test]
fn each_switched_off_fact_drops_only_its_own_block() {
    let root = scratch("each");
    let paths = Paths::under(&root);
    let cwd = Path::new("/工作/目录😀");
    let memory = paths.data.join("memory");
    let full = preamble(cwd, "s1", "p", "m", &memory);
    let lines: Vec<&str> = full.split_inclusive('\n').collect();
    let (env, session, model) = (lines[0], lines[1], lines[2]);
    let rest: String = lines[3..].concat();
    let first = |preset: &Chosen, name: &str| {
        let s = store::create(&paths.data, name, cwd, "p/m").expect("建得了");
        facts(s.log(), &who(cwd, &paths, preset))
    };
    assert_eq!(
        first(&off(&[]), "a").as_deref(),
        Some(full.as_str()),
        "全开一样"
    );
    assert_eq!(
        first(&off(&[Fact::Session]), "b").unwrap(),
        format!("{env}{model}{rest}")
    );
    assert_eq!(
        first(&off(&[Fact::Model]), "c").unwrap(),
        format!("{env}{session}{rest}")
    );
    assert_eq!(
        first(&forgetting(&[]), "d").unwrap(),
        format!("{env}{session}{model}")
    );
    let no_time = first(&off(&[Fact::Time]), "e").unwrap();
    assert_eq!(
        no_time,
        format!("<env cwd=\"/工作/目录😀\"/>\n{session}{model}{rest}")
    );
    let no_cwd = first(&off(&[Fact::Workdir]), "f").unwrap();
    assert!(
        !no_cwd.contains("cwd=") && no_cwd.starts_with("<env time="),
        "{no_cwd}"
    );
    assert_eq!(
        first(&off(&[Fact::Time, Fact::Workdir, Fact::Model]), "g").unwrap(),
        format!("{session}{rest}")
    );
    // 系统提示里的那几项（用户身份、本机系统、Harness 版本）不在这里。
    assert_eq!(
        first(&off(&[Fact::Profile, Fact::Machine, Fact::Harness]), "h").as_deref(),
        Some(full.as_str())
    );
    assert_eq!(
        first(&off(&Fact::ALL), "i").as_deref(),
        Some(rest.as_str()),
        "这一组全关，记忆照旧交"
    );
    assert_eq!(
        first(&forgetting(&Fact::ALL), "j"),
        None,
        "连记忆也关了什么都不带"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn what_changes_mid_session_follows_the_switches_and_so_does_the_refresh() {
    let root = scratch("later");
    let paths = Paths::under(&root);
    let preset = off(&[Fact::Time, Fact::Model]);
    let s = store::create(&paths.data, "s1", Path::new("/a"), "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &who(Path::new("/a"), &paths, &preset)).expect("头一句");
    assert!(
        !first.contains("<model ") && !first.contains("time="),
        "{first}"
    );
    s.append(&record::user("一", Some(&first))).expect("写得进");
    // 换了模型：模型信息关着，不补。
    let mut moved = who(Path::new("/a"), &paths, &preset);
    moved.model = "m2";
    assert_eq!(facts(log, &moved), None);
    // `cd` 过：只补工作目录那一行，没有时间。
    let cd = facts(log, &who(Path::new("/b"), &paths, &preset)).expect("目录变了");
    assert_eq!(cd, "<env cwd=\"/b\"/>\n");
    s.append(&record::user("二", Some(&cd))).expect("写得进");
    // 压缩以后补的那几行：照开关，没有模型那一行。
    s.append(&record::compact(&record::Compaction {
        upto: s.len(),
        trigger: "manual".into(),
        summary: "说了两句。".into(),
        ..record::Compaction::default()
    }))
    .expect("写得进");
    let again = refreshed(log, &who(Path::new("/b"), &paths, &preset)).expect("压完补");
    assert_eq!(again, "<env cwd=\"/b\"/>\n<session id=\"s1\"/>\n");
    assert_eq!(
        refreshed(log, &who(Path::new("/b"), &paths, &off(&Fact::ALL))),
        None
    );
    let _ = std::fs::remove_dir_all(root);
}
