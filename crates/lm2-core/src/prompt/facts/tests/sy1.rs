//! SY-1（2026-12-13）：原来在系统提示里的几样（本机、版本、用户身份、子代理的场所说明、技能列表、MCP 服务的说明）是回合开始带的
//! 事实：先后、变了才带、没了说一句、压缩以后补、以前开的会话补一次、换了版本补一行。

use super::super::{Identity, facts, mcp_opened, pieces, refreshed};
use super::{Repo, SKILLS_OPEN};
use crate::record;
use crate::store;

const PROFILE: &str = "[profile]\nname = \"小林😀\"\nabout = \"写 Rust。</user>\"\n";
const USER: &str = "<user>\nname: 小林😀\nabout: 写 Rust。\\u003c/user\\u003e\n</user>\n";
const NONE: &str = "The user profile above no longer applies.\n";
const VENUE: &str = "You are a subagent, started by another session to do one task. That parent session wrote the task, not a person. Your final answer is your report and goes back to the parent on its own.\n";

fn version() -> String {
    concat!("You run in LiteMiyu ", env!("CARGO_PKG_VERSION"), ".\n").to_owned()
}

fn write_config(repo: &Repo, text: &str) {
    let file = repo.1.config_file();
    std::fs::create_dir_all(file.parent().expect("有上一层")).expect("建得了");
    std::fs::write(file, text).expect("写得进");
}

/// 头一句的先后：本机、版本、用户身份、环境、会话、模型、记忆、技能列表；第二句什么都不带。
#[test]
fn the_first_turn_carries_them_in_order() {
    let repo = Repo::new("sy1-order");
    let work = repo.0.join("work");
    write_config(&repo, PROFILE);
    let s = store::create(&repo.1.data, "s1", &work, "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &repo.who(&work)).expect("头一句");
    let at = |needle: &str| {
        first
            .find(needle)
            .unwrap_or_else(|| panic!("{needle}：{first}"))
    };
    assert!(first.starts_with("The local machine runs "), "{first}");
    let order = [
        at(&version()),
        at(USER),
        at("<env "),
        at("<session "),
        at("<model "),
        at("<memory folder="),
        at(SKILLS_OPEN),
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?} {first}");
    assert!(first.ends_with("/skill-creator/SKILL.md)\n"), "{first}");
    s.append(&record::user("一😀", Some(&first)))
        .expect("写得进");
    assert_eq!(facts(log, &repo.who(&work)), None, "什么都没变的不带");
}

/// 用户身份：改了的带新的一块，清空了的说一句（只说一次），再填上的再带；预设关了的同清空。
#[test]
fn the_profile_comes_again_when_it_changes_and_says_so_when_gone() {
    use crate::presets::{Chosen, Pin};
    let repo = Repo::new("sy1-profile");
    let work = repo.0.join("work");
    write_config(&repo, PROFILE);
    let s = store::create(&repo.1.data, "s1", &work, "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &repo.who(&work)).expect("头一句");
    s.append(&record::user("一", Some(&first))).expect("写得进");
    write_config(&repo, "[profile]\nname = \"别人🙂\"\n");
    let moved = facts(log, &repo.who(&work)).expect("改了");
    assert_eq!(moved, "<user>\nname: 别人🙂\n</user>\n");
    s.append(&record::user("二", Some(&moved))).expect("写得进");
    write_config(&repo, "");
    assert_eq!(facts(log, &repo.who(&work)).as_deref(), Some(NONE));
    s.append(&record::user("三", Some(NONE))).expect("写得进");
    assert_eq!(facts(log, &repo.who(&work)), None, "说过一次不再说");
    write_config(&repo, PROFILE);
    assert_eq!(facts(log, &repo.who(&work)).as_deref(), Some(USER));
    s.append(&record::user("四", Some(USER))).expect("写得进");
    let off = Chosen::Custom(Pin {
        name: "x".into(),
        unlisted: true,
        features: [("env-profile".to_owned(), false)].into_iter().collect(),
    });
    let who = Identity {
        preset: &off,
        ..repo.who(&work)
    };
    assert_eq!(facts(log, &who).as_deref(), Some(NONE), "预设关了同清空");
}

/// 普通子代理：带场所说明（排在用户身份那一格的后面、环境前面），不带用户身份；压缩以后补回来。
#[test]
fn a_subagent_gets_its_venue_and_no_profile() {
    let repo = Repo::new("sy1-venue");
    let work = repo.0.join("work");
    write_config(&repo, PROFILE);
    let s = store::create(&repo.1.data, "s1", &work, "p/m").expect("建得了");
    let log = s.log();
    let who = Identity {
        venue: Some(VENUE.trim_end()),
        ..repo.who(&work)
    };
    let first = facts(log, &who).expect("头一句");
    assert!(!first.contains("<user>"), "{first}");
    let venue = first.find(VENUE).expect("有场所说明");
    assert!(
        first.find(&version()).expect("有版本") < venue
            && venue < first.find("<env ").expect("有环境")
    );
    s.append(&record::user("子代理的任务😀", Some(&first)))
        .expect("写得进");
    assert_eq!(facts(log, &who), None);
    s.append(&record::compact(&record::Compaction {
        upto: s.len(),
        trigger: "auto".into(),
        summary: "做了一半。".into(),
        ..record::Compaction::default()
    }))
    .expect("写得进");
    let again = refreshed(log, &who).expect("压完补");
    assert!(
        again.contains(VENUE) && again.contains(SKILLS_OPEN),
        "{again}"
    );
    assert!(
        !again.contains("<memory "),
        "记忆的目录不在压完补的那几行里：{again}"
    );
}

/// MCP 服务的说明：头一次带，一样的不带，变了带新的，服务没了说一句（只说一次）。中文、表情的原样。
#[test]
fn mcp_instructions_come_once_and_change_and_close() {
    let repo = Repo::new("sy1-mcp");
    let work = repo.0.join("work");
    let s = store::create(&repo.1.data, "s1", &work, "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &repo.who(&work)).expect("头一句");
    s.append(&record::user("一", Some(&first))).expect("写得进");
    let held = crate::mcp::instructions::block("held", "中文说明😀");
    let other = crate::mcp::instructions::block("zed", "Z");
    let now = mcp_opened(log, &[held.clone(), other.clone()]).expect("头一次带");
    assert_eq!(now, format!("{held}\n{other}\n"));
    s.append(&super::super::opened_record(&now))
        .expect("写得进");
    assert_eq!(mcp_opened(log, &[held.clone(), other.clone()]), None);
    let changed = crate::mcp::instructions::block("held", "新的说明🙂");
    let now = mcp_opened(log, &[changed.clone(), other.clone()]).expect("变了");
    assert_eq!(now, format!("{changed}\n"));
    s.append(&super::super::opened_record(&now))
        .expect("写得进");
    let closed = mcp_opened(log, &[changed]).expect("zed 没了");
    assert_eq!(
        closed,
        "The MCP server zed is off now, and its instructions above no longer apply.\n"
    );
    s.append(&super::super::opened_record(&closed))
        .expect("写得进");
    assert_eq!(
        mcp_opened(
            log,
            &[crate::mcp::instructions::block("held", "新的说明🙂")]
        ),
        None
    );
    // 压完补的那几行里也有（照 `Identity::mcp`）。
    s.append(&record::compact(&record::Compaction {
        upto: s.len(),
        trigger: "auto".into(),
        summary: "说了几句。".into(),
        ..record::Compaction::default()
    }))
    .expect("写得进");
    let blocks = [crate::mcp::instructions::block("held", "新的说明🙂")];
    let who = Identity {
        mcp: Some(&blocks),
        ..repo.who(&work)
    };
    let again = refreshed(log, &who).expect("压完补");
    assert!(again.ends_with(&format!("{}\n", blocks[0])), "{again}");
    assert!(!again.contains("is off now"), "{again}");
}

/// 以前开的会话（那几样当时在系统提示里）：日志里的头一句只有环境、会话、模型那几行，下一句前面补上本机、版本、用户身份、技能
/// 列表，只补一次。换了版本的（日志里带的是旧版本那一行）只补新版本那一行。
#[test]
fn an_old_session_gets_them_once_and_a_new_version_gets_one_line() {
    let repo = Repo::new("sy1-old");
    let work = repo.0.join("work");
    write_config(&repo, PROFILE);
    let s = store::create(&repo.1.data, "s1", &work, "p/m").expect("建得了");
    let log = s.log();
    let full = facts(log, &repo.who(&work)).expect("头一句");
    // 旧程序写的头一句：只有环境、会话、模型、记忆（从整段里去掉新的几块）。
    let machine = full.lines().next().expect("本机那一行").to_owned() + "\n";
    let listing_at = full.find(SKILLS_OPEN).expect("有列表");
    let old = full[..listing_at]
        .replacen(&machine, "", 1)
        .replacen(&version(), "", 1)
        .replacen(USER, "", 1);
    s.append(&record::user("一", Some(&old))).expect("写得进");
    let next = facts(log, &repo.who(&work)).expect("补一次");
    assert!(
        next.starts_with(&format!("{machine}{}{USER}", version())),
        "{next}"
    );
    assert!(
        next.contains(SKILLS_OPEN) && !next.contains("<env ") && !next.contains("<memory "),
        "{next}"
    );
    s.append(&record::user("二", Some(&next))).expect("写得进");
    assert_eq!(facts(log, &repo.who(&work)), None, "只补一次");
    // 发版换了版本：日志里最近的是旧版本那一行。
    let s2 = store::create(&repo.1.data, "s2", &work, "p/m").expect("建得了");
    let who = Identity {
        session: "s2",
        ..repo.who(&work)
    };
    let first = facts(s2.log(), &who).expect("头一句");
    let older = first.replacen(&version(), "You run in LiteMiyu 2000.1.1.\n", 1);
    s2.append(&record::user("一", Some(&older)))
        .expect("写得进");
    assert_eq!(facts(s2.log(), &who), Some(version()));
}

/// 一句话前面那几块各自一段（Anthropic 的请求里一块一个 `text`）：新的几块各自单成一块，技能列表的原文连着它的几行。
#[test]
fn the_new_blocks_split_into_their_own_pieces() {
    let listing =
        format!("{SKILLS_OPEN}- notes: 记笔记😀 (/c/notes/SKILL.md)\n- web: W (/c/web/SKILL.md)\n");
    let mcp = format!(
        "{}\n",
        crate::mcp::instructions::block("held", "说明\n第二行😀")
    );
    let closed = "The MCP server zed is off now, and its instructions above no longer apply.\n";
    let context = format!(
        "The local machine runs 某系统 😀.\n{}{USER}{VENUE}<env cwd=\"/工作\"/>\n{listing}{mcp}{closed}{NONE}",
        version()
    );
    assert_eq!(
        pieces(&context),
        [
            "The local machine runs 某系统 😀.\n",
            version().as_str(),
            USER,
            VENUE,
            "<env cwd=\"/工作\"/>\n",
            listing.as_str(),
            mcp.as_str(),
            closed,
            NONE,
        ]
    );
}

/// Android 的程序在本机那一行后面另起一行接手机上的情况（AD-18）：认的时候算在本机那一块里（整块和最近同类比），切块时也跟着它。
#[test]
fn the_android_note_goes_with_the_machine_line() {
    use super::super::{Block, Line, blocks};
    let note = include_str!("../../../../../../resources/core/machine-android.txt").trim_end();
    let context = format!("The local machine runs Android 13.\n{note}\n<env cwd=\"/工作😀\"/>\n");
    let found = blocks(&context);
    assert!(
        matches!(&found[0], Block::Line(Line::Machine, text) if *text == format!("The local machine runs Android 13.\n{note}")),
        "本机那一块带着那一段"
    );
    assert!(matches!(&found[1], Block::Line(Line::Env, _)));
    assert_eq!(
        pieces(&context),
        [
            format!("The local machine runs Android 13.\n{note}\n").as_str(),
            "<env cwd=\"/工作😀\"/>\n"
        ]
    );
}
