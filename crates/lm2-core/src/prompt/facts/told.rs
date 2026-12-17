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
        venue: None,
        mcp: None,
    }
}

#[test]
fn each_switched_off_fact_drops_only_its_own_block() {
    let root = scratch("each");
    let paths = Paths::under(&root);
    let cwd = Path::new("/工作/目录😀");
    let preamble = preamble(cwd, "s1", "p", "m", &paths.data);
    let lines: Vec<&str> = preamble.split_inclusive('\n').collect();
    // SY-1：本机、版本两行在环境那几行前面，技能列表的原文接在记忆后面（自带的那一个）。
    let (machine, version) = (lines[0], lines[1]);
    let (env, session, model) = (lines[2], lines[3], lines[4]);
    // 工具使用教学（EG-1）：两段、中间空一行，接在模型那一行后面、记忆前面。
    let guide: String = lines[5..8].concat();
    assert_eq!(guide, super::super::core_text::GUIDE);
    let memory_block: String = lines[8..].concat();
    let first = |preset: &Chosen, name: &str| {
        let s = store::create(&paths.data, name, cwd, "p/m").expect("建得了");
        facts(s.log(), &who(cwd, &paths, preset))
    };
    let full = first(&off(&[]), "a").expect("全开");
    let listing = full
        .strip_prefix(preamble.as_str())
        .expect("全开的开头是整段的环境说明")
        .to_owned();
    assert!(listing.starts_with("Skills you can use"), "{listing}");
    let host = format!("{machine}{version}");
    let rest = format!("{guide}{memory_block}{listing}");
    assert_eq!(
        first(&off(&[Fact::Session]), "b").unwrap(),
        format!("{host}{env}{model}{rest}")
    );
    assert_eq!(
        first(&off(&[Fact::Model]), "c").unwrap(),
        format!("{host}{env}{session}{rest}")
    );
    assert_eq!(
        first(&forgetting(&[]), "d").unwrap(),
        format!("{host}{env}{session}{model}{guide}{listing}")
    );
    assert_eq!(
        first(&off(&[Fact::Guide]), "k").unwrap(),
        format!("{host}{env}{session}{model}{memory_block}{listing}"),
        "关了工具使用教学：只少那一块，别的逐字节不变"
    );
    let no_time = first(&off(&[Fact::Time]), "e").unwrap();
    assert_eq!(
        no_time,
        format!("{host}<env cwd=\"/工作/目录😀\"/>\n{session}{model}{rest}")
    );
    let no_cwd = first(&off(&[Fact::Workdir]), "f").unwrap();
    assert!(
        !no_cwd.contains("cwd=") && no_cwd.contains("\n<env time="),
        "{no_cwd}"
    );
    assert_eq!(
        first(&off(&[Fact::Time, Fact::Workdir, Fact::Model]), "g").unwrap(),
        format!("{host}{session}{rest}")
    );
    // 本机、版本各关各的（SY-1 起在这里，原来在系统提示里）；用户身份这里没填。
    assert_eq!(
        first(&off(&[Fact::Machine]), "h1").unwrap(),
        format!("{version}{env}{session}{model}{rest}")
    );
    assert_eq!(
        first(&off(&[Fact::Harness]), "h2").unwrap(),
        format!("{machine}{env}{session}{model}{rest}")
    );
    assert_eq!(
        first(&off(&[Fact::Profile, Fact::Machine, Fact::Harness]), "h").unwrap(),
        format!("{env}{session}{model}{rest}")
    );
    assert_eq!(
        first(&off(&Fact::ALL), "i").as_deref(),
        Some(format!("{memory_block}{listing}").as_str()),
        "这一组全关（连工具使用教学），记忆、技能照旧交"
    );
    assert_eq!(
        first(&forgetting(&Fact::ALL), "j").as_deref(),
        Some(listing.as_str()),
        "连记忆也关了只剩技能列表"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// 预设里关了 `shell`（EG-2）：用不了任何命令，工具使用教学那一块不给（同记忆的目录、技能列表）；开回合、压完补的都没有。
#[test]
fn without_the_shell_the_guide_is_left_out() {
    let root = scratch("no-shell");
    let paths = Paths::under(&root);
    let cwd = Path::new("/工作/目录😀");
    let preset = Chosen::Custom(Pin {
        name: "x".into(),
        unlisted: true,
        features: [("shell".to_owned(), false)].into_iter().collect(),
    });
    let host = format!(
        "{}\n{}\n",
        super::super::machine_fact(),
        super::super::version_fact()
    );
    let s = store::create(&paths.data, "s1", cwd, "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &who(cwd, &paths, &preset)).expect("头一句");
    let model = "<model provider=\"p\" name=\"m\" effort=\"default\"/>\n";
    assert!(
        first.starts_with(&host) && first.ends_with(&format!("<session id=\"s1\"/>\n{model}")),
        "只有本机、版本、环境、会话、模型那几行：{first}"
    );
    assert!(!first.contains(super::super::core_text::GUIDE), "{first}");
    s.append(&record::user("一", Some(&first))).expect("写得进");
    s.append(&record::compact(&record::Compaction {
        upto: s.len(),
        trigger: "manual".into(),
        summary: "说了一句。".into(),
        ..record::Compaction::default()
    }))
    .expect("写得进");
    let again = refreshed(log, &who(cwd, &paths, &preset)).expect("压完补");
    assert!(
        again.starts_with(&host) && again.ends_with(&format!("<session id=\"s1\"/>\n{model}")),
        "压完补的那几行也没有教学那一块：{again}"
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
    // SY-1：本机、版本、技能列表也补（原来在系统提示里，压缩拿不走）；工具使用教学也补（EG-1）；记忆的目录不在这里。
    let host = format!(
        "{}\n{}\n",
        super::super::machine_fact(),
        super::super::version_fact()
    );
    let tail = again
        .strip_prefix(&format!("{host}<env cwd=\"/b\"/>\n<session id=\"s1\"/>\n"))
        .expect("头几行照旧");
    let tail = tail
        .strip_prefix(super::super::core_text::GUIDE)
        .expect("工具使用教学接在环境那几行后面");
    assert!(
        tail.starts_with("Skills you can use") && !tail.contains("<memory "),
        "{again}"
    );
    // 这一组全关（连工具使用教学）：只剩技能列表（技能归技能那一组的开关）。
    assert_eq!(
        refreshed(log, &who(Path::new("/b"), &paths, &off(&Fact::ALL))).as_deref(),
        Some(tail)
    );
    let _ = std::fs::remove_dir_all(root);
}
