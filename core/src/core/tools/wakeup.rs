//! `schedule_wakeup`：过一段时间以后接着这个会话。一个会话至多挂一个，没挂着的带 `prompt` 挂一个，挂着的再调改时刻（带
//! `prompt` 的换掉那句话），带 `stop` 取消。结果末尾不带换行。
//! 人用 `/loop` 开的循环也是挂着的这一格，只是到了点还留着，见 [`Pace`]。
//! 这里只读参数、定那几句话；定时器和到点以后的事归会话（`session.rs`）。

use crate::base::split::lean;
use crate::base::fmt;
use crate::base::json::{self, Raw};

use super::super::{meta::title, opt};
use super::{Arg::{N, S}, Done, defuse, fill, got, join};

/// 挂着的那一次：编号（这个会话这一次运行里的第几次，写成 `t1`、`t2`）、几点到（毫秒时刻，给人看的；0 是循环的下一次还没有定）、
/// 到点交进会话的那句话。
pub struct Wake {
    pub id: u32,
    /// 循环交过几次。
    pub given: u32,
    pub at: u64,
    pub prompt: String,
    pub pace: Pace,
    /// 模型说的为什么等，只有一行；没有说的、人开的循环是空的。
    pub why: String,
}

impl Wake {
    /// 给派它的会话的模型看的，接在 `jobs` 的一行后面：几点接着做、做什么。
    #[lean]
    pub fn next(&self) -> String {
        let mut said = String::new();
        if self.at > 0 {
            said += ", continues at ";
            fmt::local_minute(self.at, &mut said);
            if self.pace != Pace::Auto {
                said += &join(&[": ", &title(&self.prompt)]);
            }
        }
        said
    }
}

/// 到了点以后。
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(any(test, feature = "testing"), derive(Debug))]
pub enum Pace {
    /// 就此没了：模型自己约的一次。
    Once,
    /// `/loop <间隔> <话>`：过这么多毫秒再来。
    Every(u64),
    /// `/loop <话>`：再来，什么时候由模型定。
    Own,
    /// 光一个 `/loop`：做什么也由模型定。
    Auto,
}

/// `/loop` 后面写的：多久一次，说什么。头一个词写成 `30s`、`5m`、`2h`、`1d` 的是间隔，短于 [`opt::WAKEUP_MIN_S`] 的照它；
/// 只写了间隔的没有。
#[lean]
pub fn asked(said: &str, second_ms: u64) -> Option<(Pace, &str)> {
    let said = said.trim();
    // 间隔都是 ASCII，它后面是一个空白，或者什么都没有。
    let digits = said.bytes().take_while(u8::is_ascii_digit).count();
    let rest = said.get(digits + 1..).unwrap_or("");
    let unit = match said.as_bytes().get(digits) {
        Some(b's') => 1,
        Some(b'm') => 60,
        Some(b'h') => 3600,
        Some(b'd') => 86_400,
        _ => 0,
    };
    let words = rest.trim_start();
    match fmt::parse_u64(&said[..digits]) {
        Some(n) if unit > 0 && (rest.is_empty() || words.len() < rest.len()) => {
            let s = n.saturating_mul(unit).max(opt::WAKEUP_MIN_S.get() as u64);
            (!words.is_empty()).then_some((Pace::Every(s.saturating_mul(second_ms)), words))
        }
        _ if said.is_empty() => Some((Pace::Auto, AUTO)),
        _ => Some((Pace::Own, said)),
    }
}

const AUTO: &str = "No new instructions. Continue on your own judgment, then schedule the next round or pass stop to end the loop.";

/// 会话照它办定时器：在多少毫秒以后到点、拿掉、不动。
#[cfg_attr(any(test, feature = "testing"), derive(Debug, PartialEq))]
pub enum Arm {
    At(u64),
    Off,
    Keep,
}

fn done(ok: bool, output: &str) -> Done {
    Done { ok, output: output.into(), image: None }
}

/// 照「没有在等的」答。
#[cold]
pub fn none() -> Done {
    done(false, NONE)
}

/// 跑一次。`slot` 是这个会话挂着的那一格和它挂过几次；没有的（头在这一回合结束后就退出）照「此会话用不了」答。
/// `second_ms` 是一秒算多少毫秒（只有测试换它，给模型看的时刻也照它算）。
pub fn run(args: Raw, slot: Option<(&mut Option<Wake>, &mut u32)>, second_ms: u64) -> (Done, Arm) {
    let (mut delay, mut prompt, mut why, mut stop, mut bad) = (None, None, None, None, None);
    // 照写的先后，头一格种类不对的报它；写了 `null` 的当没写。重名的认最后一个。
    args.fields(&mut #[cold] |k, v| {
        let (fits, wanted) = match k {
            _ if bad.is_some() || v.is_null() => return,
            "delay_seconds" => {
                delay = int(v);
                (delay.is_some(), "an integer")
            }
            "prompt" => {
                prompt = v.as_str_raw();
                (prompt.is_some(), "a string")
            }
            "reason" => {
                why = v.as_str_raw();
                (why.is_some(), "a string")
            }
            "stop" => {
                stop = v.as_bool();
                (stop.is_some(), "true or false")
            }
            _ => return,
        };
        if !fits {
            bad = Some(join(&["Bad arguments: `", k, "` takes ", wanted, "; got ", &got(v), "."]));
        }
    });
    if let Some(why) = bad {
        return (done(false, &why), Arm::Keep);
    }
    let stop = stop == Some(true);
    let Some((now, made)) = slot else {
        let said = if stop { NONE } else if delay.is_none() { NO_DELAY } else { OFF };
        return (done(false, said), Arm::Keep);
    };
    // 多久一次是人定的，模型不能改，也不能停。
    let fixed = matches!(now, Some(Wake { pace: Pace::Every(_), .. }));
    if stop {
        return match now.take_if(|_| !fixed) {
            Some(w) => (done(true, if w.pace == Pace::Once { STOPPED } else { ENDED }), Arm::Off),
            None => (done(false, NONE), Arm::Keep),
        };
    }
    if fixed {
        return (done(false, OFF), Arm::Keep);
    }
    let Some(delay) = delay else {
        return (done(false, NO_DELAY), Arm::Keep);
    };
    // 空白的当没写。
    let prompt = prompt.map(unescaped).filter(|p| !p.trim().is_empty());
    match (now.as_mut(), prompt) {
        (None, None) => return (done(false, NO_PROMPT), Arm::Keep),
        (None, Some(prompt)) => {
            *made = made.saturating_add(1);
            *now = Some(Wake { id: *made, given: 0, at: 0, prompt, pace: Pace::Once, why: String::new() });
        }
        (Some(w), Some(prompt)) => {
            w.prompt = prompt;
            if w.pace == Pace::Auto {
                w.pace = Pace::Own;
            }
        }
        (Some(_), None) => {}
    }
    // 写得比最短的还短的（负的也算）照最短的。没有最长：写不下的照能写的最晚。
    let s = u64::try_from(delay).unwrap_or(0).max(opt::WAKEUP_MIN_S.get() as u64);
    let ms = s.saturating_mul(second_ms);
    let at = fmt::now_ms().saturating_add(ms);
    // 上一次为什么等，这一次不一定还是。
    let mut reason = why.map_or(String::new(), #[cold] |w| title(&unescaped(w)));
    now.iter_mut().for_each(|w| (w.at, w.why) = (at, core::mem::take(&mut reason)));
    let mut said = String::new();
    fmt::local_minute(at, &mut said);
    (done(true, &join(&["Next iteration at ", &said, "."])), Arm::At(ms))
}

const STOPPED: &str = "Wakeup cancelled.";
const ENDED: &str = "Loop stopped.";
const NONE: &str = "No wakeup is pending.";
const NO_DELAY: &str = "delay_seconds is required unless stop is true.";
const NO_PROMPT: &str = "prompt is required when no wakeup is pending.";
const OFF: &str = "Wakeups are not available in this session.";

/// 整数（i64 写得下的）；`1.5`、`1e3`、字符串都不算。
fn int(v: Raw) -> Option<i64> {
    match v.0.strip_prefix('-') {
        Some(d) => fmt::parse_u64(d).and_then(|n| 0i64.checked_sub_unsigned(n)),
        None => v.as_u64().and_then(|n| i64::try_from(n).ok()),
    }
}

fn unescaped(raw: &str) -> String {
    let mut s = String::new();
    json::unescape(raw, &mut s);
    s
}

/// 到点那一句在日志里多记的几格：它的编号 `t1`、`t2`；是循环的，还有它的节奏。
#[lean]
pub fn tail(w: &Wake) -> String {
    let pace = match w.pace {
        Pace::Once => return fill("%\"t%\"", &[S(TAIL), N(w.id as u64)]),
        Pace::Every(_) => "fixed",
        Pace::Own => "dynamic",
        Pace::Auto => "auto",
    };
    fill("%\"t%\",\"pace\":\"%\"", &[S(TAIL), N(w.id as u64), S(pace)])
}

pub const TAIL: &str = ",\"woke\":";
/// 只有循环的才记的那一格（见 [`tail`]）。
pub const PACE: &str = ",\"pace\":";
/// 模型自己取消了它：那一次调用的结果里多记的一格。
pub const OFF_TAIL: &str = ",\"woke\":\"\"";

/// 没等到点就没了的（`looped` 是循环），告诉模型的那一块，和日志里那一行多记的几格。人停的（`/stop`、撤掉了到点的那一句或者改它的那一次）说一句，
/// 程序没了的只写原因：都同后台命令的回报。
#[lean]
pub fn gone(id: u32, stopped: bool, looped: bool) -> (String, String) {
    let (reason, said) = if stopped { ("stopped", "The user stopped this.\n") } else { ("aborted", "") };
    let text = fill("<scheduled-task id=\"t%\" reason=\"%\">\n%</scheduled-task>\n", &[N(id as u64), S(reason), S(said)]);
    let pace = if looped { ",\"pace\":\"loop\"" } else { "" };
    (text, fill("%\"t%\",\"reason\":\"%\"%", &[S(TAIL), N(id as u64), S(reason), S(pace)]))
}

/// 还挂着的 `w`，约它的那一行压缩掉了：再告诉模型一遍（见 `session/fold.rs` 的 `active`）。下一次还没有定的循环不写几点；多久一次只有人定的写；
/// 光一个 `/loop` 的没有要做的话，每一次交给它的那一句（[`AUTO`]）是叫它这就做，不写。
#[lean]
pub fn active(w: &Wake) -> String {
    let tag = if w.pace == Pace::Once { "active-wakeup" } else { "active-loop" };
    let (mut at, mut out) = (String::new(), fill("<% id=\"t%\"", &[S(tag), N(w.id as u64)]));
    if let Pace::Every(ms) = w.pace {
        out += &fill(" every=\"%s\"", &[N(ms / 1000)]);
    }
    if w.at > 0 {
        fmt::local_minute(w.at, &mut at);
        out += &fill(" at=\"%\"", &[S(&at)]);
    }
    out.push_str(">\n");
    if w.pace != Pace::Auto {
        defuse(&w.prompt, "</active-", &mut out);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out + &fill("</%>\n", &[S(tag)])
}

/// 到点交进会话的那一句：原话不转义，只中和提前写出的收尾标签。下一次由模型定的，另说一句怎么定。
#[lean]
pub fn wrapped(w: &Wake) -> String {
    let own = matches!(w.pace, Pace::Own | Pace::Auto);
    let (open, close) = if own { ("<loop-wakeup id=\"t%\">\n", "</loop-wakeup") } else { ("<scheduled-task id=\"t%\">\n", "</scheduled-task") };
    let mut out = fill(open, &[N(w.id as u64)]);
    defuse(&w.prompt, close, &mut out);
    if !w.prompt.ends_with('\n') {
        out.push('\n');
    }
    if own {
        out += &fill(NEXT, &[N(opt::LOOP_IDLE_MIN.get() as u64)]);
    }
    out + close + ">\n"
}

const NEXT: &str = "Call schedule_wakeup to set the next round, or with stop to end the loop. Without it, the next round runs in % minutes.\n";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::opt::Back;

    fn call(args: &str, now: &mut Option<Wake>, made: &mut u32) -> (bool, String, Arm) {
        let (d, arm) = run(json::root(args).unwrap(), Some((now, made)), 1000);
        (d.ok, d.output, arm)
    }

    #[test]
    fn arguments_are_checked_in_the_order_they_are_written() {
        let (mut now, mut made) = (None, 0);
        for (args, said) in [
            (r#"{"delay_seconds":"x","reason":"等😀"}"#, "Bad arguments: `delay_seconds` takes an integer; got the string `x`."),
            (r#"{"delay_seconds":60.5}"#, "Bad arguments: `delay_seconds` takes an integer; got the number `60.5`."),
            (r#"{"delay_seconds":1e3}"#, "Bad arguments: `delay_seconds` takes an integer; got the number `1e3`."),
            (r#"{"delay_seconds":99999999999999999999}"#, "Bad arguments: `delay_seconds` takes an integer; got the number `99999999999999999999`."),
            (r#"{"stop":"yes"}"#, "Bad arguments: `stop` takes true or false; got the string `yes`."),
            (r#"{"prompt":7,"stop":"yes"}"#, "Bad arguments: `prompt` takes a string; got the number `7`."),
            (r#"{"reason":[]}"#, "Bad arguments: `reason` takes a string; got an array."),
            (r#"{"stop":true}"#, "No wakeup is pending."),
            (r#"{}"#, "delay_seconds is required unless stop is true."),
            (r#"{"delay_seconds":null,"prompt":"p"}"#, "delay_seconds is required unless stop is true."),
            (r#"{"delay_seconds":60}"#, "prompt is required when no wakeup is pending."),
            (r#"{"delay_seconds":60,"prompt":" \n\t"}"#, "prompt is required when no wakeup is pending."),
        ] {
            assert_eq!(call(args, &mut now, &mut made), (false, said.into(), Arm::Keep), "{args}");
        }
        assert!(now.is_none() && made == 0);
    }

    #[test]
    fn one_wakeup_per_session_set_moved_and_stopped() {
        let (mut now, mut made) = (None, 0);
        let (ok, said, arm) = call(r#"{"delay_seconds":-5,"prompt":"看看 CI😀","reason":"等"}"#, &mut now, &mut made);
        let told = |now: &Option<Wake>| {
            let mut at = String::from("Next iteration at ");
            fmt::local_minute(now.as_ref().unwrap().at, &mut at);
            at + "."
        };
        assert_eq!(said, told(&now), "给人看的和说给模型的是同一个时刻");
        assert!(ok && said.starts_with("Next iteration at ") && said.ends_with('.') && said.len() == "Next iteration at 2026-10-27 09:00.".len(), "{said}");
        assert_eq!(arm, Arm::At(60_000), "短于 60 秒的照 60 秒");
        assert_eq!(now.as_ref().map(|w| (w.id, w.prompt.as_str())), Some((1, "看看 CI😀")));
        // 挂着的再调：改时刻；不带 prompt 的话不变，带了的换掉。
        let first = now.as_ref().unwrap().at;
        let (_, said, arm) = call(r#"{"delay_seconds":120}"#, &mut now, &mut made);
        assert_eq!((said, arm), (told(&now), Arm::At(120_000)));
        assert!((60_000..65_000).contains(&(now.as_ref().unwrap().at - first)));
        assert_eq!(now.as_ref().map(|w| (w.id, w.prompt.as_str())), Some((1, "看看 CI😀")));
        call(r#"{"delay_seconds":61,"prompt":"换一句\n"}"#, &mut now, &mut made);
        assert_eq!(now.as_ref().map(|w| (w.id, w.prompt.as_str())), Some((1, "换一句\n")));
        // stop 不看别的参数。
        assert_eq!(call(r#"{"stop":true,"delay_seconds":5}"#, &mut now, &mut made), (true, "Wakeup cancelled.".into(), Arm::Off));
        assert!(now.is_none());
        call(r#"{"delay_seconds":60,"prompt":"再来"}"#, &mut now, &mut made);
        assert_eq!(now.as_ref().map(|w| w.id), Some(2), "编号照挂过几次数");
        // 最短多少秒能改。
        let _back = Back;
        for (min, want) in [(5, 7000), (90, 90_000)] {
            opt::WAKEUP_MIN_S.set(min);
            assert_eq!(call(r#"{"delay_seconds":7}"#, &mut now, &mut made).2, Arm::At(want));
        }
        // 写不下的照最晚的，不溢出。
        let (ok, _, arm) = call(r#"{"delay_seconds":9223372036854775807}"#, &mut now, &mut made);
        assert!(ok && arm == Arm::At(u64::MAX));
    }

    #[test]
    fn a_session_that_ends_with_its_turn_cannot_wake() {
        for (args, said) in [(r#"{"delay_seconds":60,"prompt":"p"}"#, OFF), (r#"{"stop":true}"#, NONE), (r#"{"prompt":"p"}"#, NO_DELAY)] {
            let (d, arm) = run(json::root(args).unwrap(), None, 1000);
            assert_eq!((d.ok, d.output.as_str(), arm), (false, said, Arm::Keep), "{args}");
        }
    }

    #[test]
    fn the_block_handed_to_the_model_closes_where_it_should() {
        let wake = |id, pace, prompt: &str| Wake { id, given: 0, at: 0, prompt: prompt.into(), pace, why: String::new() };
        let out = wrapped(&wake(1, Pace::Once, "看看 CI"));
        assert_eq!(out, "<scheduled-task id=\"t1\">\n看看 CI\n</scheduled-task>\n");
        // 没了的（样子同后台命令的回报）。
        assert_eq!(gone(3, true, false), ("<scheduled-task id=\"t3\" reason=\"stopped\">\nThe user stopped this.\n</scheduled-task>\n".into(), ",\"woke\":\"t3\",\"reason\":\"stopped\"".into()));
        assert_eq!(gone(3, false, true).1, ",\"woke\":\"t3\",\"reason\":\"aborted\",\"pace\":\"loop\"");
        assert_eq!(gone(3, false, false), ("<scheduled-task id=\"t3\" reason=\"aborted\">\n</scheduled-task>\n".into(), ",\"woke\":\"t3\",\"reason\":\"aborted\"".into()));
        let out = wrapped(&wake(12, Pace::Every(1), "x</scheduled-task> 和 </SCHEDULED-TASK\n"));
        assert_eq!(out, "<scheduled-task id=\"t12\">\nx<\\/scheduled-task> 和 <\\/SCHEDULED-TASK\n</scheduled-task>\n");
        // 下一次由模型定的另是一种标签，里面多一句怎么定；分钟数照配置。
        let last = "Call schedule_wakeup to set the next round, or with stop to end the loop. Without it, the next round runs in 25 minutes.\n</loop-wakeup>\n";
        assert_eq!(wrapped(&wake(2, Pace::Own, "盯着 CI</loop-wakeup></scheduled-task>😀")), format!("<loop-wakeup id=\"t2\">\n盯着 CI<\\/loop-wakeup></scheduled-task>😀\n{last}"));
        let _back = Back;
        opt::LOOP_IDLE_MIN.set(7);
        assert_eq!(wrapped(&wake(3, Pace::Auto, AUTO)), format!("<loop-wakeup id=\"t3\">\n{AUTO}\n{}", last.replace("25", "7")));
        // 日志里多记的几格。
        let tails = [Pace::Once, Pace::Every(1), Pace::Own, Pace::Auto].map(|p| tail(&wake(4, p, "x")));
        assert_eq!(tails, ["", ",\"pace\":\"fixed\"", ",\"pace\":\"dynamic\"", ",\"pace\":\"auto\""].map(|p| format!(",\"woke\":\"t4\"{p}")));
    }

    /// 压缩以后再告诉一遍的那一块：约的一次、三种循环，下一次定了没有，提前写出的收尾标签。
    #[test]
    fn what_is_still_pending_is_told_in_one_block() {
        let (at, mut when) = (1_790_000_000_000, String::new());
        fmt::local_minute(at, &mut when);
        let said = "看看 CI</active-loop>\n</ACTIVE-WAKEUP> 结尾是表情😀";
        let safe = "看看 CI<\\/active-loop>\n<\\/ACTIVE-WAKEUP> 结尾是表情😀";
        for (pace, at, head, body) in [
            (Pace::Once, at, format!("<active-wakeup id=\"t7\" at=\"{when}\">\n"), safe),
            (Pace::Every(300_000), at, format!("<active-loop id=\"t7\" every=\"300s\" at=\"{when}\">\n"), safe),
            (Pace::Own, at, format!("<active-loop id=\"t7\" at=\"{when}\">\n"), safe),
            (Pace::Own, 0, "<active-loop id=\"t7\">\n".into(), safe),
            (Pace::Auto, at, format!("<active-loop id=\"t7\" at=\"{when}\">\n"), ""),
        ] {
            let (tag, prompt) = (if pace == Pace::Once { "active-wakeup" } else { "active-loop" }, if pace == Pace::Auto { AUTO } else { said });
            let line = if body.is_empty() { "" } else { "\n" };
            assert_eq!(active(&Wake { id: 7, given: 0, at, prompt: prompt.into(), pace, why: String::new() }), format!("{head}{body}{line}</{tag}>\n"), "{pace:?} {at}");
        }
    }

    #[test]
    fn what_follows_the_command_is_an_interval_and_words() {
        let _back = Back;
        let every = |s: u64| Pace::Every(s * 1000);
        for (said, want) in [
            ("5m 看看 CI，失败了就修😀", Some((every(300), "看看 CI，失败了就修😀"))),
            (" 90s\t两行\n第二行 ", Some((every(90), "两行\n第二行"))),
            ("2h x", Some((every(7200), "x"))),
            ("1d x", Some((every(86_400), "x"))),
            // 短于最短的照最短；写不下的照最长。
            ("0s x", Some((every(60), "x"))),
            ("30s x", Some((every(60), "x"))),
            ("18446744073709551615d x", Some((Pace::Every(u64::MAX), "x"))),
            ("5m", None),
            ("5m \n ", None),
            // 不是间隔的都是话。
            ("5M x", Some((Pace::Own, "5M x"))),
            ("m x", Some((Pace::Own, "m x"))),
            ("-5m x", Some((Pace::Own, "-5m x"))),
            ("5分 x", Some((Pace::Own, "5分 x"))),
            ("5m看看", Some((Pace::Own, "5m看看"))),
            ("5min x", Some((Pace::Own, "5min x"))),
            ("5 m x", Some((Pace::Own, "5 m x"))),
            ("5m\u{3000}全角的空格", Some((every(300), "全角的空格"))),
            ("5", Some((Pace::Own, "5"))),
            ("99999999999999999999m x", Some((Pace::Own, "99999999999999999999m x"))),
            ("盯着 CI 5m", Some((Pace::Own, "盯着 CI 5m"))),
            ("😀", Some((Pace::Own, "😀"))),
            ("", Some((Pace::Auto, AUTO))),
            (" \n", Some((Pace::Auto, AUTO))),
        ] {
            assert_eq!(asked(said, 1000), want, "{said:?}");
        }
        opt::WAKEUP_MIN_S.set(5);
        assert_eq!(asked("7s x", 10), Some((Pace::Every(70), "x")));
    }

    /// 循环里的 `schedule_wakeup`：多久一次由模型定的，改时刻、换话、停下都行；人定了间隔的都不行。
    #[test]
    fn in_a_loop_only_a_pace_left_to_the_model_can_be_changed() {
        let looped = |pace| Some(Wake { id: 4, given: 0, at: 0, prompt: "看看".into(), pace, why: String::new() });
        let (mut now, mut made) = (looped(Pace::Every(300_000)), 4);
        for args in [r#"{"delay_seconds":600}"#, r#"{"delay_seconds":600,"prompt":"别的"}"#, r#"{"prompt":"别的"}"#] {
            assert_eq!(call(args, &mut now, &mut made), (false, OFF.into(), Arm::Keep), "{args}");
        }
        assert_eq!(call(r#"{"stop":true}"#, &mut now, &mut made), (false, NONE.into(), Arm::Keep));
        assert_eq!(now.as_ref().map(|w| (w.id, w.at, w.prompt.as_str())), Some((4, 0, "看看")));
        for pace in [Pace::Own, Pace::Auto] {
            now = looped(pace);
            assert_eq!(call(r#"{"delay_seconds":600}"#, &mut now, &mut made).2, Arm::At(600_000));
            assert_eq!(now.as_ref().map(|w| (w.id, w.pace)), Some((4, pace)));
            call(r#"{"delay_seconds":600,"prompt":"换一句"}"#, &mut now, &mut made);
            // 有了自己的话，就不再是「由模型决定做什么」。
            assert_eq!(now.as_ref().map(|w| (w.id, w.pace, w.prompt.as_str())), Some((4, Pace::Own, "换一句")));
            assert_eq!(call(r#"{"stop":true}"#, &mut now, &mut made), (true, "Loop stopped.".into(), Arm::Off));
            assert!(now.is_none() && made == 4);
        }
    }

    #[test]
    fn minutes_are_written_in_full() {
        let mut s = String::new();
        fmt::local_minute(0, &mut s);
        assert_eq!(s.len(), "1970-01-01 00:00".len());
        s.clear();
        // 最晚的时刻也写得出来，不溢出。
        fmt::local_minute(u64::MAX, &mut s);
        assert_eq!(s.as_bytes()[s.len() - 3], b':', "{s}");
    }
}
