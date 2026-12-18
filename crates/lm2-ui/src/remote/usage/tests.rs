//! 用量明细（约定「用量明细」）：交给应用的 `parts` 和终端同样情况下画出来的逐段相同；原始的数、是 0 的段、`context.state`、
//! 重放、出错和打断的一轮。

use std::sync::Arc;

use lm2_core::openai::Reply;
use lm2_core::record::{self, Record, Timing};
use lm2_core::turn::{End, Failure, Outcome};

use super::{Book, Words};
use crate::config::Config;
use crate::core::{Compaction, EndReason, Push, Replay, Update, Usage};
use crate::json::Value;
use crate::time::Timestamp;
use crate::transcript::{Kind, Transcript};

const T0: i64 = 1_796_300_000_000;

mod gaps;
mod zero;

fn words() -> Arc<Words> {
    Arc::new(Words::load("zh").expect("编进程序的字读得懂"))
}

fn clock(ms: i64) -> Push {
    Push::Clock(Some(Timestamp::from_millisecond(T0 + ms).unwrap()))
}

/// 终端的正文收下这些推送以后最后那一行收尾行（打头的符号是画的时候加的，这里没有），照终端折行那样在 ` · ` 处分段；最后
/// 一条不是收尾行的是 `None`。
fn terminal(pushes: &[Push]) -> Option<Vec<String>> {
    let texts = Config::builtin().unwrap().text().clone();
    let mut t = Transcript::default();
    for p in pushes {
        t.update(Update::Push(p.clone()), &texts);
    }
    let last = t.entries.last()?;
    (last.kind == Kind::Done).then(|| last.text.split(" · ").map(str::to_owned).collect())
}

/// 应用收到的：最后一轮的明细。
fn book(pushes: &[Push]) -> (Book, Option<Value>) {
    let mut b = Book::new(words(), None, (Some(1_000_000), Some(850_000)));
    let mut turn = None;
    for p in pushes {
        if let Some(t) = b.push(p.clone()) {
            turn = Some(t);
        }
    }
    (b, turn)
}

fn parts(v: &Value) -> Vec<String> {
    match &v["parts"] {
        Value::Array(a) => a.iter().map(|s| s.as_str().unwrap().to_owned()).collect(),
        other => panic!("parts 不是一列：{other:?}"),
    }
}

fn usage(uncached: u64, cache_read: u64, output: u64) -> Push {
    Push::Usage(Usage {
        uncached,
        cache_read,
        cache_write: 0,
        output,
        aux: 0,
    })
}

/// 一轮：开轮、两次回答（中文、表情的供应商和模型名）、结束。
fn a_turn(end: EndReason) -> Vec<Push> {
    let model = Push::Model {
        endpoint: "中转站🙂".into(),
        model: "深度求索-v4🚀".into(),
    };
    vec![
        clock(0),
        Push::TurnStarted(1, Some(1)),
        clock(3_000),
        model.clone(),
        usage(2_000, 3_000, 700),
        Push::Speed {
            output: 700,
            ms: 7_000,
        },
        clock(9_000),
        model,
        usage(2_450, 6_450, 1_000),
        Push::Speed {
            output: 1_000,
            ms: 9_800,
        },
        clock(18_900),
        Push::TurnEnded(end),
    ]
}

#[test]
fn parts_are_the_terminal_done_line_segment_by_segment() {
    let pushes = a_turn(EndReason::Completed);
    let shown = terminal(&pushes).expect("终端画了收尾行");
    let (_, turn) = book(&pushes);
    let turn = turn.expect("一轮结束交了明细");
    assert_eq!(parts(&turn), shown);
    assert_eq!(
        shown[1..],
        [
            "中转站🙂/深度求索-v4🚀",
            "18.9s",
            "15.6k(C68%)",
            "101 tok/s"
        ]
    );
    assert_eq!(shown[0].len(), "19:46".len());
    assert_eq!(turn["model"].as_str(), Some("中转站🙂/深度求索-v4🚀"));
    assert_eq!(turn["seconds"].as_f64(), Some(18.9));
    assert_eq!(turn["input"].as_u64(), Some(13_900));
    assert_eq!(turn["output"].as_u64(), Some(1_700));
    assert_eq!(turn["cacheRead"].as_u64(), Some(9_450));
    assert_eq!(turn["cacheWrite"].as_u64(), Some(0));
    assert_eq!(turn["tokensPerSecond"].as_u64(), Some(101));
    let started = turn["startedAt"].as_str().unwrap();
    assert_eq!(
        started.len(),
        "2026-12-03T19:46:02+08:00".len(),
        "{started}"
    );
    assert_eq!(&started[10..11], "T");
}

#[test]
fn segments_that_are_zero_are_left_out_like_the_terminal() {
    // 一次模型都没调成：没有 token 那一段、没有速度那一段。
    let pushes = vec![
        clock(0),
        Push::TurnStarted(1, Some(1)),
        Push::Model {
            endpoint: "fake".into(),
            model: "模型".into(),
        },
        clock(1_200),
        Push::TurnEnded(EndReason::Completed),
    ];
    let (_, turn) = book(&pushes);
    let turn = turn.unwrap();
    assert_eq!(parts(&turn), terminal(&pushes).unwrap());
    assert_eq!(parts(&turn)[1..], ["fake/模型", "1.2s"]);
    assert!(turn.get("tokensPerSecond").is_none(), "算不出速度的不给");
    // 一口气到的回答（首字到结束不到 100 毫秒）：有 token，没有速度。
    let burst = vec![
        clock(0),
        Push::TurnStarted(1, Some(1)),
        usage(100, 0, 50),
        Push::Speed { output: 50, ms: 5 },
        clock(400),
        Push::TurnEnded(EndReason::Completed),
    ];
    let (_, turn) = book(&burst);
    assert_eq!(parts(&turn.unwrap()), terminal(&burst).unwrap());
}

#[test]
fn interrupted_and_failed_turns_follow_the_terminal() {
    let (_, turn) = book(&a_turn(EndReason::Interrupted));
    let turn = turn.unwrap();
    assert_eq!(
        parts(&turn),
        terminal(&a_turn(EndReason::Interrupted)).unwrap()
    );
    assert_eq!(parts(&turn), ["已中断"]);
    assert_eq!(turn["output"].as_u64(), Some(1_700), "原始的数照给");
    // 出错的一轮终端不画收尾行（画一行出错）：parts 是空的，原始的数照给。
    assert_eq!(terminal(&a_turn(EndReason::Error)), None);
    let (_, turn) = book(&a_turn(EndReason::Error));
    let turn = turn.unwrap();
    assert_eq!(parts(&turn), Vec::<String>::new());
    assert_eq!(turn["input"].as_u64(), Some(13_900));
}

#[test]
fn the_outcome_of_a_live_turn_maps_like_the_terminal_relay() {
    let outcome = |end, failure: Option<Failure>| Outcome {
        end,
        failure,
        text: String::new(),
        usage: record::Usage::default(),
        requests: 1,
        paused: false,
    };
    let failed = Failure {
        class: "http",
        detail: "HTTP 500: 坏了🙁".into(),
        wait_ms: None,
    };
    for (end, failure, want) in [
        (End::Completed, None, 3),
        (End::Failed, Some(failed), 0),
        (End::Interrupted, None, 1),
        (End::MaxSteps, None, 1),
        (End::TimedOut, None, 1),
    ] {
        let mut b = Book::new(words(), None, (None, None));
        b.start();
        let turn = b.finish(Some(&outcome(end, failure))).unwrap();
        assert_eq!(parts(&turn).len(), want, "{end:?}");
    }
    let mut idle = Book::new(words(), None, (None, None));
    assert!(idle.finish(None).is_none(), "没开轮的不交");
}

fn line_at(line: Vec<u8>, at: i64) -> Vec<u8> {
    let text = String::from_utf8(line).unwrap();
    let start = text.find("\"at\":").expect("记录带时刻") + 5;
    let end = start + text[start..].find(|c: char| !c.is_ascii_digit()).unwrap();
    format!("{}{}{}", &text[..start], T0 + at, &text[end..]).into_bytes()
}

fn answer(
    text: &str,
    model: &str,
    (input, cache_read, output): (u64, u64, u64),
    ms: u64,
) -> Vec<u8> {
    let reply = Reply {
        text: text.into(),
        usage: record::Usage {
            input,
            output,
            cache_read,
            cache_write: 0,
        },
        ..Reply::default()
    };
    let timing = Timing {
        seen: 1,
        first: Some(500),
        ms,
        ..Timing::default()
    };
    record::assistant_timed(&reply, model, Some(&timing))
}

/// 一份旧日志：说完的一轮、出错的一轮、打断的一轮、最后一轮没收尾就关了。
fn old_log() -> Vec<Vec<u8>> {
    vec![
        line_at(record::user("你好🙂", None), 0),
        line_at(
            answer("好的🎉", "中转/模型甲🙂", (3_000, 1_000, 300), 2_300),
            2_400,
        ),
        line_at(record::end("completed", None), 2_500),
        line_at(record::user("再来一次", None), 60_000),
        line_at(
            record::end("error", Some(("http", "HTTP 500: 坏了"))),
            61_000,
        ),
        line_at(record::user("写首诗📜", None), 120_000),
        line_at(
            answer("床前……", "中转/模型乙", (5_000, 4_000, 800), 8_500),
            129_000,
        ),
        line_at(record::end("interrupted", None), 129_100),
        line_at(record::user("还在吗", None), 180_000),
        line_at(
            answer("在", "中转/模型乙", (6_000, 5_500, 10), 900),
            181_000,
        ),
    ]
}

#[test]
fn replaying_an_old_session_gives_each_turn_like_the_terminal_reopening_it() {
    let lines = old_log();
    // 终端打开旧会话：日志读成推送，正文收下，每一轮结束时看最后一行。
    let mut replay = Replay::new(false);
    let mut pushes = Vec::new();
    let mut shown = Vec::new();
    let texts = Config::builtin().unwrap().text().clone();
    let mut t = Transcript::default();
    let ends = |out: &mut Vec<Push>, t: &mut Transcript, shown: &mut Vec<Option<Vec<String>>>| {
        for p in out.drain(..) {
            let ended = matches!(p, Push::TurnEnded(_));
            t.update(Update::Push(p), &texts);
            if ended {
                let last = t.entries.last().unwrap();
                shown.push(
                    (last.kind == Kind::Done)
                        .then(|| last.text.split(" · ").map(str::to_owned).collect()),
                );
            }
        }
    };
    for (i, line) in lines.iter().enumerate() {
        replay.read(i, Record::parse(line, false).unwrap(), &mut pushes);
        ends(&mut pushes, &mut t, &mut shown);
    }
    replay.finish(true, &mut pushes);
    ends(&mut pushes, &mut t, &mut shown);
    // 应用收到的。
    let mut b = Book::new(words(), None, (Some(128_000), None));
    let mut got = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        got.extend(b.read(i, &mut Record::parse(line, false).unwrap(), false));
    }
    got.extend(b.replayed());
    assert_eq!(got.len(), 4, "四轮各一份");
    assert_eq!(shown.len(), 4);
    for (turn, shown) in got.iter().zip(&shown) {
        assert_eq!(&parts(turn), shown.as_ref().unwrap_or(&Vec::new()));
    }
    assert_eq!(
        parts(&got[0])[1..],
        ["中转/模型甲🙂", "2.5s", "3.3k(C33%)", "167 tok/s"]
    );
    assert_eq!(parts(&got[1]), Vec::<String>::new(), "出错的");
    assert_eq!(parts(&got[2]), ["已中断"]);
    assert_eq!(parts(&got[3]), ["已中断"], "没收尾就关了的照打断");
    assert_eq!(got[0]["startedAt"].as_str().map(str::len), Some(25));
    // 会话的累计照读到的每一次回答。
    let session = b.session();
    assert_eq!(session["input"].as_u64(), Some(14_000));
    assert_eq!(parts(&session), ["Σ15.1k(C75%)"]);
}

#[test]
fn the_session_parts_are_the_footer_after_the_context() {
    let price = lm2_core::setup::Price::of(
        lm2_core::price::Rates {
            input: Some(0.14),
            output: Some(0.28),
            ..lm2_core::price::Rates::default()
        },
        lm2_core::price::USD,
    );
    let mut b = Book::new(words(), Some(price), (Some(1_000_000), Some(850_000)));
    assert_eq!(parts(&b.session()), Vec::<String>::new(), "还是 0 的不给");
    assert!(b.session().get("cost").is_none());
    b.start();
    let reply = Reply {
        text: "好🙂".into(),
        usage: record::Usage {
            input: 27_100,
            output: 1_500,
            cache_read: 21_700,
            cache_write: 0,
        },
        ..Reply::default()
    };
    let replied = lm2_core::turn::Event::Replied {
        reply: &reply,
        first_ms: Some(100),
        ms: 2_100,
        cut: None,
    };
    assert!(!b.event(&replied, "deepseek/deepseek-v4.1-flash"));
    let aside = record::Usage {
        input: 1_000,
        output: 100,
        ..record::Usage::default()
    };
    let compacted = lm2_core::turn::Event::Compacted {
        before: 0,
        after: 0,
        usage: &aside,
        prepared: false,
    };
    b.event(&compacted, "deepseek/deepseek-v4.1-flash");
    let session = b.session();
    let cost = session["cost"].as_str().unwrap().to_owned();
    assert_eq!(parts(&session), ["Σ29.7k(C80%)".to_owned(), cost.clone()]);
    assert!(cost.starts_with('$'), "{cost}");
    assert_eq!(
        (
            session["total"].as_u64(),
            session["input"].as_u64(),
            session["output"].as_u64(),
            session["cacheRead"].as_u64()
        ),
        (Some(29_700), Some(27_100), Some(1_500), Some(21_700))
    );
    assert_eq!(session["context"]["used"].as_u64(), Some(28_600));
    assert_eq!(session["context"]["window"].as_u64(), Some(1_000_000));
    assert_eq!(session["context"]["compactionLine"].as_u64(), Some(85));
    assert_eq!(session["context"]["state"], Value::Null);
}

#[test]
fn the_context_state_is_one_of_four() {
    let state = |b: &Book| b.session()["context"]["state"].clone();
    let mut b = Book::new(words(), None, (Some(1_000), Some(800)));
    assert_eq!(state(&b), Value::Null);
    let compacting = lm2_core::turn::Event::Compacting {
        written: 0,
        expected: 100,
        manual: false,
    };
    assert!(b.event(&compacting, "fake/m"), "刚开始压缩：要报一条");
    assert!(!b.event(&compacting, "fake/m"), "已经在压的不再报");
    assert_eq!(state(&b), Value::String("compacting".into()));
    b.push(Push::Compaction(Compaction::Failed(
        crate::core::CallError {
            class: "http".into(),
            message: String::new(),
            status: None,
            retry_after_ms: None,
        },
    )));
    b.push(usage(850, 0, 10));
    assert_eq!(
        state(&b),
        Value::String("failed".into()),
        "压缩失败、用量到线"
    );
    b.cleared();
    assert_eq!(state(&b), Value::Null, "清空以后不算");
    b.push(usage(990, 0, 20));
    assert_eq!(state(&b), Value::String("over".into()), "用量大于窗口");
}

/// 花费那一段（2026-12-03 帮手二十七核对项目主人看到的「$0.00」；2026-12-11 主线 ZC-1 改成写出来是零的不写）：终端底栏有花费
/// 才写；四项都是 0 的价格（本机的服务、配置或目录里写成 0 的）和没有价格的（目录的资料没落盘、也没手写）都不写这一段。应用的
/// `session.parts` 照同一个条件：同一份账（引擎的 `Tally`）、同一个写法（核心的 `price::money::amounts`，SU-1 从界面挪过去）。
#[test]
fn the_cost_segment_is_there_exactly_when_the_terminal_writes_it() {
    let reply = Reply {
        text: "好🙂".into(),
        usage: record::Usage {
            input: 1_000,
            output: 100,
            ..record::Usage::default()
        },
        ..Reply::default()
    };
    let replied = lm2_core::turn::Event::Replied {
        reply: &reply,
        first_ms: Some(100),
        ms: 600,
        cut: None,
    };
    let free = lm2_core::setup::Price::free();
    for (price, shown) in [(Some(free), None), (None, None)] {
        // 终端：引擎的账交给底栏那一格（`Seen::spent` 照 `Meter::spent` 写）。
        let mut tally = crate::core::Tally::new("fake/m", price.clone(), Some(100_000));
        tally.add(&reply.usage);
        let footer = lm2_core::price::money::amounts(&tally.meter().spent());
        assert_eq!(footer.as_deref(), shown, "终端底栏");
        let mut b = Book::new(words(), price, (Some(100_000), Some(85_000)));
        b.start();
        b.event(&replied, "fake/m");
        let session = b.session();
        let mut want = vec!["Σ1.1k(C0%)".to_owned()];
        want.extend(shown.map(str::to_owned));
        assert_eq!(parts(&session), want, "应用和终端一样");
        assert_eq!(session["cost"].as_str(), shown);
    }
}
