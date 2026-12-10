//! 循环的回执、人敲的那一行、兜底只管哪一种（从 `looping.rs` 挪出来：那一份超了 500 行）。

use super::{IDLE_NEXT, LoopRun, receipt, typed};
use crate::compat::session::Pace;
use lm2_core::schedule::parse;

/// 兜底（LP-1）只管她自己定节奏的循环：固定间隔的、到点继续（一次性）的不兜底；25 分钟是固定的。
#[test]
fn only_a_self_paced_loop_waits_the_idle_time() {
    assert_eq!(IDLE_NEXT.as_secs(), 25 * 60);
    let mut run = LoopRun::default();
    run.start(Pace::Dynamic, "盯着部署🚀".into(), false);
    assert!(run.unpaced(), "她自己定节奏的、没定下一次的兜底");
    run.start(Pace::Fixed { every: 300 }, "看看 CI".into(), false);
    assert!(!run.unpaced(), "固定间隔的不兜底");
    run.start(Pace::Dynamic, "看看 CI".into(), true);
    assert!(!run.unpaced(), "到点继续（一次性）的不兜底");
    assert!(run.stop() && !run.unpaced(), "停了的不兜底");
}

#[test]
fn receipts_read_like_miyu() {
    let fixed = parse("5m 看看 CI\n有没有过").unwrap();
    let said = receipt(&fixed, false);
    assert_eq!(said.key, "core/commands/loop-fixed");
    assert_eq!(said.fields["every"], "5m");
    assert_eq!(said.fields["text"], "看看 CI 有没有过", "回执是一行");
    let dynamic = parse("盯着部署").unwrap();
    assert_eq!(receipt(&dynamic, false).key, "core/commands/loop-dynamic");
    let off = parse(" off ").unwrap();
    assert_eq!(receipt(&off, true).key, "core/commands/loop-off");
    assert_eq!(receipt(&off, false).key, "core/commands/loop-none");
    assert!(parse("5m").is_err(), "只写了间隔");
    let auto = parse("  ").unwrap();
    assert_eq!(receipt(&auto, false).key, "core/commands/loop-auto");
    assert!(
        receipt(&auto, true).fields.is_empty(),
        "光打的回执不带那句英文"
    );
    assert_eq!(
        receipt(&parse("Stop").unwrap(), true).key,
        "core/commands/loop-off"
    );
}

#[test]
fn the_typed_line_is_what_the_person_typed() {
    assert_eq!(typed("  "), "/loop");
    assert_eq!(typed(" 5m 看看 CI "), "/loop 5m 看看 CI");
}
