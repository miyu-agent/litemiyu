//! 走完的步骤收不收成概要（`tui.timeline_fold`，照旧版）。逐帧和从头排的一样由 `timeline_order_tests.rs` 随机换着配置比，人在看的不挪走由
//! `timeline_stay_tests.rs` 比。
use super::*;

/// 重新读了配置，走完的步骤收不收是 `fold`。
fn relay(v: &mut View, log: &Log, fold: u32) -> String {
    opt::FOLD.set(fold);
    log.with(|s| v.relay(s));
    shown(v, log)
}

/// 点一下画着这几个字的那一行的第 `x` 列。
fn hit(v: &mut View, log: &Log, word: &str, x: u16) -> String {
    let y = screen(v, log, 60, 30).iter().position(|r| r.contains(word)).unwrap_or_else(|| panic!("没有 {word}"));
    log.with(|s| v.click_src(s, y as u16, x));
    shown(v, log)
}

const SUM: &str = "  列目录 · 1 tool · 1 thought · 1 err · 3s\n";
const STEPS: &str = "  │\n  ✳ 已思考 · 0.1s · 4\n  │ 先想\n  │ 再想\n  │\n  $ 列目录\n  │ ls -la\n  │ echo 完\n  │\n  ✗ 查看 · /w/图.png\n";

/// 走完的不收：每一步都在，上面多一行概要，点它收起、再点又展开。换配置当场生效，点开着一步的不收。
#[test]
fn finished_steps_stay_in_sight_when_folding_is_off() {
    let _shown = opt::previews();
    let _back = opt::Back;
    let (log, mut v) = (whole(), View::new(SessionId(0)));
    let (open, shut) = ([SUM, STEPS, "\n  好了。"].concat(), [SUM, "\n  好了。"].concat());
    assert!(shown(&mut v, &log).contains(&shut));
    let text = relay(&mut v, &log, 0);
    assert!(text.contains(&open), "{text}");
    // 新打开的一样。
    assert_eq!(shown(&mut View::new(SessionId(0)), &log), text);
    for want in [&shut, &open] {
        let text = hit(&mut v, &log, "1 tool", 2);
        assert!(text.contains(want), "{text}");
    }
    // 别的配置变了，人收起的不展开。
    hit(&mut v, &log, "1 tool", 2);
    assert!(relay(&mut v, &log, 0).contains(&shut));
    assert!(relay(&mut v, &log, 1).contains(&shut) && relay(&mut v, &log, 0).contains(&open));
    let text = hit(&mut v, &log, "$ 列目录", 2);
    assert!(text.contains("    b.txt"), "{text}");
    assert_eq!(relay(&mut v, &log, 1), text);
    hit(&mut v, &log, "$ 列目录", 2);
    assert!(relay(&mut v, &log, 1).contains(&open), "合上了那一步，整段由人自己收");
}

/// 只有一步的一段没有概要那一行（照旧版的 `a_lone_step_has_no_summary`）：和走着的时候一个样，点它的字是点开这一步，右边的空白点了没有用。几步的一段里
/// 混着回报的照常有。
#[test]
fn a_lone_step_has_no_summary_when_folding_is_off() {
    let _back = opt::Back;
    let thought = |text: &str| format!(r#"{{"k":"assistant","reasoning":"先看看目录😀","text":"{text}","usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":6400}}"#);
    let report = |n: u32| format!(r#"{{"k":"user","text":"<command-ended job=\"j{n}\">\n一共两行😀\n</command-ended>\n","job":"j{n}","title":"编译{n}😀","reason":"exited","exit":0,"ms":1234,"at":9000}}"#);
    let body = |t: &str| t.split_once("\n\n").unwrap().1.lines().map(String::from).collect::<Vec<_>>();
    let (log, mut v) = (Log([USER.into(), thought("好了。"), END.into()].to_vec(), false, 0), View::new(SessionId(0)));
    let folded = shown(&mut v, &log);
    let text = relay(&mut v, &log, 0);
    assert_eq!(body(&text)[..4], ["  ✳ 已思考 · 0.0s · 6", "  │ 先看看目录😀", "", "  好了。"], "{text}");
    assert!(v.cache.iter().all(|l| l.meta.iter().all(|m| !m.shade || m.gut == G_BAR)), "没有点开，不铺底色");
    assert_eq!(hit(&mut v, &log, "已思考", 57), text);
    let open = hit(&mut v, &log, "已思考", 4);
    assert_eq!(body(&open)[..4], ["  ✳ 已思考 · 0.0s · 6", "", "    先看看目录😀", ""], "{open}");
    assert_eq!(hit(&mut v, &log, "已思考", 2), text);
    assert_eq!(relay(&mut v, &log, 1), folded);
    // 走着的一段：先是一步，来了回报就是两步。
    let [ask, out] = stay::step(7);
    for (reports, sum) in [(0, false), (1, true)] {
        let mut log = Log([USER.into(), ask.replace(r#""reasoning":"想法7\n再想想😀","#, ""), out.clone()].to_vec(), true, 0);
        log.0.extend((0..reports).map(report));
        let mut v = View::new(SessionId(0));
        relay(&mut v, &log, 0);
        let was = body(&shown(&mut v, &log));
        log.0.extend([ANSWER, END].map(String::from));
        log.1 = false;
        v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
        let now = body(&shown(&mut v, &log));
        let steps = was.iter().position(|l| l.contains("思考中") || l.trim().is_empty()).unwrap_or(was.len());
        assert_eq!(now[sum as usize * 2..][..steps], was[..steps], "{reports} {was:#?}{now:#?}");
        assert_eq!(now[0].contains("command"), sum, "{now:#?}");
    }
}

/// 停在步骤中间切走再切回：不收的时候新打开的也画着这些步骤，停在原来那一行；人自己展开的，切回来是收着的，停在它的头一行。
#[test]
fn the_place_in_steps_that_stay_is_kept_when_folding_is_off() {
    let _back = opt::Back;
    let (log, mut v) = (whole(), View::new(SessionId(0)));
    hit(&mut v, &log, "1 tool", 2);
    for (fold, row) in [(1, 1), (0, 5)] {
        relay(&mut v, &log, fold);
        v.top = Some((1, 5));
        let rows = screen(&mut v, &log, 60, 4);
        assert!(rows.iter().any(|r| r.contains("$ 列目录")), "{rows:#?}");
        assert_eq!(v.place().map(|p| p.2), Some(row), "{fold}");
    }
}

/// 人收起了的段，回合打断、照日志重建以后还收着；没有收起的还展开着。
#[test]
fn what_was_folded_by_hand_stays_folded_when_the_turn_is_stopped() {
    let _shown = opt::previews();
    let _back = opt::Back;
    opt::FOLD.set(0);
    // 后一段收不收起：都收起了的，打断的时候一段展开的都没有。
    for both in [false, true] {
        let say = |k: usize| format!(r#"{{"k":"assistant","text":"回答{k}😀","usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":6400}}"#);
        let mut log = Log([vec![USER.into()], stay::step(1).to_vec(), vec![say(1)], stay::step(2).to_vec(), vec![say(2)]].concat(), true, 0);
        let mut v = View::new(SessionId(0));
        assert!(shown(&mut v, &log).contains("ls 1"));
        let hide = |v: &mut View, k: usize| {
            let y = screen(v, &log, 60, 30).iter().position(|r| r.contains(&format!("│ ls {k}"))).unwrap();
            // 概要行在这一段的头上：思考的标题、两行字、一根线、命令的标题都在它们中间。
            let y = (0..y).rev().find(|&y| screen(v, &log, 60, 30)[y].contains("1 thought")).unwrap();
            log.with(|s| v.click_src(s, y as u16, 2));
        };
        hide(&mut v, 1);
        if both {
            hide(&mut v, 2);
        }
        let was = shown(&mut v, &log);
        assert_eq!((was.contains("ls 1"), was.contains("ls 2")), (false, !both), "{was}");
        log.0.push(r#"{"k":"end","reason":"aborted","at":6500}"#.into());
        log.1 = false;
        v.update(&Update::TurnEnd { stop: StopReason::Cancelled, error: None });
        let now = shown(&mut v, &log);
        assert_eq!((now.contains("ls 1"), now.contains("ls 2")), (false, !both), "{now}");
    }
}

/// 不收的时候，只有一步的一段头上没有概要。没有结束行的（程序中途没了，照日志打开的），回报来了自己开一轮，接在这一段后面，就有两步了：和刚打开的
/// 一样，头上有概要。
#[test]
fn a_step_that_joins_a_segment_left_open_brings_the_summary() {
    let _back = opt::Back;
    let think = r#"{"k":"assistant","reasoning":"想一想😀","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":6400}"#;
    let mut log = Log([USER.into(), think.to_string()].to_vec(), false, 0);
    let mut v = View::new(SessionId(0));
    let one = relay(&mut v, &log, 0);
    assert!(one.contains("想一想😀") && !one.contains("Thought for"), "{one}");
    log.0.push(r#"{"k":"user","text":"<command-ended job=\"j1\">\n好了😀\n</command-ended>\n","job":"j1","title":"编译","reason":"exited","exit":0,"ms":5,"at":6500}"#.into());
    log.1 = true;
    v.update(&Update::UserMessageChunk { text: "" });
    shown(&mut v, &log);
    log.0.extend([ANSWER, END].map(String::from));
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    let (now, mut new) = (shown(&mut v, &log), View::new(SessionId(0)));
    assert!(now.contains("Thought for"), "{now}");
    assert_eq!(now, shown(&mut new, &log));
}
