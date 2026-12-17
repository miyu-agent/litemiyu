//! 「工具使用教学」那一块（EG-1，[`crate::presets::Fact::Guide`]）：原文、认法、切块，带过一次不再带，压缩拿走了的开回合、压完补的
//! 都补回来，以前的会话（开头没有它）下一句前面只多这一块。

use std::path::{Path, PathBuf};

use super::{Identity, facts, pieces, refreshed};
use crate::presets::Chosen;
use crate::record;
use crate::setup::Paths;
use crate::store;

/// 两段原文（EG-2 换成量过的短写法；原来是起始提示词后面那两段，CT-22、CT-24），中间空一行，末尾带换行。
const GUIDE: &str = "Need the result of a background command or subagent? End your turn: it arrives as a message and starts your next turn. No sleep, no polling.\n\nBefore doing a job by hand: `\"$LITEMIYU_BIN\" tool search <word>`, then `\"$LITEMIYU_BIN\" tool <name> --help`.\n";

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/facts-guide"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn who<'a>(cwd: &'a Path, paths: &'a Paths) -> Identity<'a> {
    Identity {
        cwd,
        session: "s1",
        provider: "p",
        model: "m",
        effort: None,
        paths,
        model_after: false,
        preset: &Chosen::Full,
        venue: None,
        mcp: None,
    }
}

#[test]
fn the_guide_is_the_two_paragraphs_word_for_word() {
    assert_eq!(super::super::core_text::GUIDE, GUIDE);
}

#[test]
fn the_guide_splits_into_one_piece_of_its_own() {
    let model = "<model provider=\"p\" name=\"m\" effort=\"default\"/>\n";
    let context = format!("{model}{GUIDE}<env x/>\n");
    assert_eq!(pieces(&context), [model, GUIDE, "<env x/>\n"]);
}

/// 带过一次不再带；压缩拿走了的，压完补的那几行里有（[`refreshed`]），开回合也补。
#[test]
fn the_guide_comes_once_and_again_after_a_compaction() {
    let root = scratch("compact");
    let paths = Paths::under(&root);
    let cwd = Path::new("/a");
    let s = store::create(&paths.data, "s1", cwd, "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &who(cwd, &paths)).expect("头一句");
    assert_eq!(first.matches(GUIDE).count(), 1, "{first}");
    s.append(&record::user("一", Some(&first))).expect("写得进");
    assert_eq!(facts(log, &who(cwd, &paths)), None, "带过的不再带");
    assert_eq!(refreshed(log, &who(cwd, &paths)), None, "没压过的不补");
    s.append(&record::compact(&record::Compaction {
        upto: s.len(),
        trigger: "auto".into(),
        summary: "说了一句。".into(),
        ..record::Compaction::default()
    }))
    .expect("写得进");
    let again = refreshed(log, &who(cwd, &paths)).expect("压完补");
    assert_eq!(again.matches(GUIDE).count(), 1, "{again}");
    s.append(&record::user("二", Some(&first))).expect("写得进");
    assert_eq!(
        facts(log, &who(cwd, &paths)),
        None,
        "压缩以后又带过了，不再带"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// 以前的会话：开头记下的那几块里没有它（别的都在）。下一句前面只多这一块，记下的那一句照原样。
#[test]
fn an_old_session_gets_only_the_guide_before_its_next_sentence() {
    let root = scratch("old");
    let paths = Paths::under(&root);
    let cwd = Path::new("/a");
    let s = store::create(&paths.data, "s1", cwd, "p/m").expect("建得了");
    let log = s.log();
    let now = facts(log, &who(cwd, &paths)).expect("头一句");
    let old = now.replacen(GUIDE, "", 1);
    assert_ne!(old, now);
    s.append(&record::user("一", Some(&old))).expect("写得进");
    assert_eq!(facts(log, &who(cwd, &paths)).as_deref(), Some(GUIDE));
    let _ = std::fs::remove_dir_all(root);
}
