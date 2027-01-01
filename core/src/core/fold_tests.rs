//! 到线自动压缩的状态表，一格一条（`session_tests.rs` 的一个子模块）。假服务分得出主请求和写摘要的请求；摘要什么时候到、是什么，由测试放行。
//!
//! | 事件 | 没有 | 数清单 | 在写 | 写好了 | 等着 |
//! |---|---|---|---|---|---|
//! | 下一次要发请求 | a1 不到线、a2 到线 | — | a3 放得下、a4 放不下 | a5 作数、a6 不作数 | — |
//! | 数完 | — | b1 当场换、b2 在写 | — | — | — |
//! | 摘要到了 | — | — | c1 | — | c2 |
//! | 摘要没成 | — | — | d1、d2 三次 | — | d3 |
//! | 这一轮说完 | — | — | e1 | e2 | — |
//! | 打断、出错 | — | f1 | f2、f3 出错 | f4、f5 出错 | f6 |
//! | `/undo` | g1 撤压缩、g2 撤到压缩以前 | — | g3 切口以前、g4 切口以后 | g5、g6 同左 | — |
//! | 开新会话、切会话 | h 五格一起 | | | | |
//! | 换模型、换网址 | i1 线重算 | i2 四格一起 | | | |
//! | `/stop` | — | j1 | j2 | j3 | j4 |
//! | 退出 | k 五格一起 | | | | |
//! | `/compact` | l1 换得够、l2 还过半、l3 带要求 | l4 忙 | l5、l6 带要求 | l7、l8 带要求 | l4 忙 |
//! | 对方报太长 | m1 换说完的轮、m2 还太长、m3 都不行 | — | m4 | m5 | — |
//!
//! 后台那一份是最早几轮的（压完以后顺手合的，从不停下来等它；换掉标题也省不下多少、合好了马上就压的那一种，装不下了、人在等的才等，见
//! `a_long_chat_` 开头的几条和退出以前等的 `a_merge_is_waited_for_before_leaving`）：
//!
//! | 事件 | 没有 | 在写 | 写好了 |
//! |---|---|---|---|
//! | 下一次要发请求 | n1 历史太长、n2 不用合 | n1 放得下、n6 放不下 | n1 作数、n3 写长了 |
//! | 摘要没成 | — | n3 | — |
//! | 这一轮说完 | — | n1 | n1 |
//! | 打断 | — | n4 | — |
//! | `/undo` | — | n7 | n7 |
//! | 删掉这个会话 | — | n9 | n9 |
//! | `/compact` | — | n5 带、不带要求 | n5 带、不带要求 |
//! | 对方报太长 | — | n8 | n8 |
use std::sync::Condvar;

use super::jobs::spawn;
use super::mail::wrapped;
use super::retry::status;
use super::undo::body;
use super::*;
use crate::base::disk::{Out, tests::stall};
use crate::base::peek;
use crate::core::session::fold::Pick;

/// 会话正在哪一格。
#[derive(Clone, Copy, PartialEq, Debug)]
enum At {
    None,
    Counting,
    Writing,
    Ready,
    Waiting,
}

fn at(core: &Core, s: SessionId) -> At {
    let x = &core.sessions[s.0 as usize];
    match (&x.st, &x.gist) {
        (St::Fold(l), _) if l.fold.at as usize == x.log.len() => At::Counting,
        _ if core.folding(s) => At::Waiting,
        (_, Some(g)) if g.ask.is_some() => At::Writing,
        (_, Some(_)) => At::Ready,
        _ => At::None,
    }
}

/// 写摘要的请求等测试放行：第几次的（从 0 数）回答是什么。按次数认：断开了的那一次还等在那里，不能把给下一次的拿走。
#[derive(Default)]
struct Gate {
    ready: Mutex<Vec<(usize, Vec<u8>)>>,
    come: Condvar,
    /// 主请求分成两段的回答，后一段放行了。
    rest: AtomicBool,
}

impl Gate {
    fn give(&self, n: usize, reply: Vec<u8>) {
        self.ready.lock().unwrap().push((n, reply));
        self.come.notify_all();
    }

    fn take(&self, n: usize) -> Vec<u8> {
        let mine = |all: &Vec<(usize, Vec<u8>)>| all.iter().position(|r| r.0 == n);
        let wait = std::time::Duration::from_secs(300);
        let (mut all, _) = self.come.wait_timeout_while(self.ready.lock().unwrap(), wait, |all| mine(all).is_none()).unwrap();
        mine(&all).map_or(Vec::new(), |k| all.swap_remove(k).1)
    }

    fn held(&self) {
        let until = fmt::mono_ms() + 300_000;
        while !self.rest.load(Ordering::Relaxed) && fmt::mono_ms() < until {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

/// 写摘要的请求认得出来：最后一条消息是那份指令。
pub fn is_summary(body: &str) -> bool {
    body.contains("Respond with text only. Do not call any tool: a tool call is rejected and this request is wasted.")
}

/// 到「说完了」为止，用量一直不来。
pub fn summary(text: &str) -> Vec<u8> {
    let mut b = text_reply(&format!("<analysis>\n草稿，不留😀\n</analysis>\n\n<summary>\n{text}\n</summary>"));
    b.truncate(b.windows(14).position(|w| w == br#"{"choices":[],"#).unwrap());
    b
}

/// 一条回答，报的用量由测试定。
pub fn told(used: u64, reply: Vec<u8>) -> Vec<u8> {
    let usage = format!(r#"{{"choices":[],"usage":{{"prompt_tokens":{used},"completion_tokens":0}}}}"#);
    let done = String::from_utf8(sse(&["[DONE]"])).unwrap();
    let text = String::from_utf8(reply).unwrap();
    let body = done.split_once("\r\n\r\n").unwrap().1;
    let chunk = format!("data: {usage}\n\n");
    text.replacen(body, &format!("{:x}\r\n{chunk}\r\n{body}", chunk.len()), 1).into_bytes()
}

const REFUSED: &[u8] = b"HTTP/1.1 401 X\r\nContent-Length: 0\r\n\r\n";

/// 窗口、压缩线、装不下的那条线（窗口减 4096）；`BIG` 是一条命令的输出，自己就过了线的一半，所以光换说完的轮不够。
const WINDOW: u32 = 40_000;
/// 不到线，窗口小一半就过了（i1）。
const UNDER: u64 = 20_000;
const OVER: u64 = 33_000;
const FULL: u64 = 37_000;
const BIG: &str = "printf '%0.s字' $(seq 29000)";

/// 对方说太长了，`said` 是它的原话。
pub fn long(said: &str) -> Vec<u8> {
    status(400, "", &format!(r#"{{"error":{{"message":"{said}","code":"context_length_exceeded"}}}}"#))
}

/// 没有写窗口有多大的、写了的。
const LONG: &str = "Your input exceeds the context window of this model. 太长😀";
const LONG_39K: &str = "This model's maximum context length is 39,000 tokens. However, you requested 40001 tokens";

struct Two {
    r: Rig,
    s: SessionId,
    fake: Fake,
    gate: Arc<Gate>,
}

/// 主请求照 `main` 答：第几次（从 0 数）、历史换过了没有。
fn two(name: &str, main: impl Fn(usize, bool) -> Canned + Send + Sync + 'static) -> Two {
    let (gate, mains, sums) = (Arc::new(Gate::default()), AtomicU32::new(0), AtomicU32::new(0));
    let (of, held) = (gate.clone(), gate.clone());
    let next = |n: &AtomicU32| n.fetch_add(1, Ordering::Relaxed) as usize;
    let fake = serve_held(move || held.held(), move |req, _| {
        // 断开时才发了一半的也来问。
        let body = String::from_utf8_lossy(req);
        if body.contains("别的会话") {
            return Canned::whole(text_reply("好"));
        }
        if is_summary(&body) {
            let b = of.take(next(&sums));
            // 说完了的也不断开：不能等它断。
            return Canned { hold: b.windows(13).any(|w| w == b"finish_reason"), parts: vec![b], gap_ms: 0 };
        }
        main(next(&mains), body.contains("<conversation-checkpoint>"))
    });
    let mut r = rig(name, &fake, false);
    (opt::CONTEXT.set(WINDOW), opt::LINE.set(80), opt::SPARE_TOKENS.set(4096));
    opt::OUTPUT_CHARS.set(30_000); // `BIG` 要整个留在历史里
    let s = r.new_session();
    Two { r, s, fake, gate }
}

/// 走到某一格停住：第一轮说完了；第二轮先跑一条输出很长的命令，再跑一条短的，从这里起用量过线。后面的命令等工作目录里的 `go`。
fn reach(name: &str, to: At) -> Two {
    reach_and(name, to, 6, usize::MAX)
}

/// 同上，第 `last` 次主请求说完，它的回答的后半截等放行；第 `bad` 次报错。
fn reach_and(name: &str, to: At, last: usize, bad: usize) -> Two {
    reach_by(name, to, last, bad, |t| t.r.core.prompt(t.s, "第二句😀", &mut t.r.lp))
}

/// 同上，第二轮由 `open` 开。
fn reach_by(name: &str, to: At, last: usize, bad: usize, open: impl FnOnce(&mut Two)) -> Two {
    let mut t = two(name, move |n, swapped| {
        if n == bad {
            return Canned::whole(REFUSED.to_vec());
        }
        let used = match to {
            // 换上以后用量就下来了，不然马上又到线。
            _ if swapped => 5000,
            At::None => UNDER,
            At::Waiting if n > 2 => FULL,
            _ => OVER,
        };
        let whole = match n {
            // 第一轮的回答很长：数清单要好几圈才数得完，「数清单」这一格停得住。
            0 => told(1000, text_reply(&"第一轮说完了😀。".repeat(3000))),
            1 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
            2 if to == At::None => told(UNDER, call_reply(&[("go", "shell", &gated("echo 好了"))])),
            2 => told(OVER, call_reply(&[("small", "shell", &shell_args("echo 短的", ""))])),
            3 if to != At::Waiting => told(used, call_reply(&[("go", "shell", &gated("echo 好了"))])),
            _ if n < last => told(used, call_reply(&[(&format!("c{n}"), "shell", &shell_args("echo 再来", ""))])),
            _ => told(used, text_reply("都做完了😀")),
        };
        let cut = if n == last { whole.windows(13).position(|w| w == b"finish_reason").unwrap() } else { whole.len() };
        let (a, b) = whole.split_at(cut);
        Canned { parts: [a, b].iter().filter(|p| !p.is_empty()).map(|p| p.to_vec()).collect(), gap_ms: 0, hold: false }
    });
    opt::SEND_KB.set(8);
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    open(&mut t);
    if to == At::Ready {
        t.gate.give(0, summary(FIRST));
    }
    t.wait(to);
    // 数清单、等着的时候回合停在两次请求之间；别的几格停在那条等 `go` 的命令上。
    if !matches!(to, At::Counting | At::Waiting) {
        t.r.spin(|_, seen| seen.iter().any(|l| l.contains("/go InProgress title=\"")));
    }
    disk::wait();
    if matches!(to, At::Writing | At::Waiting) {
        t.asked(true, 1);
    }
    t
}

impl Two {
    fn wait(&mut self, to: At) {
        let s = self.s;
        self.r.spin(|core, _| at(core, s) == to);
    }

    fn at(&self) -> At {
        at(&self.r.core, self.s)
    }

    /// 摘要到了，到开始往日志里抄为止。写盘的线程先按住：不按住的话，机器忙的时候可能一口气抄完，中间停不下来。
    fn copying(&mut self) -> std::io::PipeReader {
        self.wait(At::Counting);
        let stuck = stall();
        self.r.spin(|core, _| matches!(core.sessions[0].st, St::Copy(_)));
        stuck
    }

    /// 放行停着的命令。
    fn go(&self) {
        std::fs::write(self.r.dir.join("work/go"), "").unwrap();
    }

    /// 跑到这一轮说完。
    fn finish(&mut self) {
        self.gate.rest.store(true, Ordering::Relaxed);
        self.go();
        let (s, n) = (self.s, self.r.ends(self.s));
        self.r.pump(|seen| seen.iter().filter(|l| l.starts_with(&format!("{} end ", s.0))).count() > n);
    }

    fn cancel(&mut self) {
        self.r.core.cancel(self.s, &mut self.r.lp);
        let s = self.s;
        self.r.spin(|core, _| !core.busy(s));
        disk::wait();
    }

    /// 到现在的主请求、写摘要的请求；发到一半断开的不算。
    fn sent(&self) -> (Vec<String>, Vec<String>) {
        let all = self.fake.requests.lock().unwrap();
        let whole = |r: &Vec<u8>| Some(String::from_utf8_lossy(r).split_once("\r\n\r\n")?.1.to_owned()).filter(|b| json::valid(b));
        all.iter().filter_map(whole).partition(|b| !is_summary(b))
    }

    /// 等第 `n` 次主请求（`sum` 是写摘要的）发出去。到没到只有假服务知道，不会叫醒事件循环：隔一会儿看一次。
    fn asked(&mut self, sum: bool, n: usize) {
        let t0 = fmt::mono_ms();
        while { if sum { self.sent().1.len() } else { self.sent().0.len() } } < n {
            assert!(fmt::mono_ms() - t0 < 60_000, "没有等到第 {n} 次");
            self.r.idle_for(5);
        }
    }

    /// 日志里还作数的 `compact` 行。
    fn folds(&self) -> Vec<String> {
        let e = self.r.core.log(self.s).entries();
        self.r.log_lines(self.s).into_iter().zip(e).filter(|x| x.1.kind == log::COMPACT).map(|x| x.0).collect()
    }

    /// 最后一次主请求里：换上了没有、用上的摘要里有没有这几个字。
    fn uses(&self, text: &str) -> bool {
        let last = field(self.sent().0.last().unwrap(), &["messages", "0", "content"]);
        last.starts_with("<conversation-checkpoint>\n") && last.contains(text)
    }

    /// 第一份摘要到了（要它的几格）；等着的不等它换上。
    fn first(&mut self, from: At) {
        if !matches!(from, At::None | At::Ready) {
            self.gate.give(0, summary(FIRST));
        }
        if matches!(from, At::Counting | At::Writing) {
            self.wait(At::Ready);
        }
    }

    /// 还没有换过：日志里没有那一行，请求从第一句话起。
    fn untouched(&self) {
        assert_eq!(self.folds(), [""; 0]);
        assert!(!self.uses(""), "{:?}", self.sent().0.last());
    }

    /// 换了一次，用的是写着 `text` 的摘要；没有摘要的是空的。
    fn swapped(&self, text: &str) {
        let folds = self.folds();
        assert_eq!(folds.len(), 1, "{folds:?}");
        assert_eq!(field(&folds[0], &["summary"]), text);
        assert!(self.uses(text));
        assert!(!self.uses("草稿"), "`<analysis>` 收完就扔");
    }
}

const FIRST: &str = "第一份摘要😀";

// —— 下一次要发请求 ——

#[test]
fn a1_under_the_line_nothing_happens() {
    let mut t = reach("f-a1", At::None);
    t.finish();
    assert_eq!(t.sent().1.len(), 0);
    t.untouched();
}

/// a2、b1：到线了，光换说完的轮就够，当场换，不发别的请求。
#[test]
fn a2_b1_finished_turns_are_swapped_at_once() {
    let mut t = two("f-a2", |n, _| Canned::whole(match n {
        // 回答留原文，换得小的是命令的输出。
        0 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        1 => told(OVER, text_reply("第一轮说完了😀")),
        _ => told(9000, text_reply("好😀")),
    }));
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t.untouched();
    t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
    t.finish();
    t.swapped("");
    assert_eq!((t.at(), t.sent().0.len(), t.sent().1.len()), (At::None, 3, 0));
}

/// 过了线，可是占地方的就是最后那条回答的结果，换得掉的只有一句话：不为它发请求，也不停下来等。
#[test]
fn a_summary_that_would_save_next_to_nothing_is_not_asked_for() {
    let mut t = two("f-little", |n, _| Canned::whole(match n {
        0 => told(FULL, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        _ => told(5000, text_reply("好了😀")),
    }));
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.rest();
    t.untouched();
    assert_eq!((t.sent().0.len(), t.sent().1.len()), (2, 0));
}

/// 用量是上一条回答报的，它以后跑出来的一大段输出也算进去：不等对方报了才知道过了线。
#[test]
fn what_was_printed_since_the_last_reply_counts() {
    let mut t = two("f-more", |n, _| Canned::whole(match n {
        0 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        1 => told(12_000, call_reply(&[("more", "shell", &shell_args(BIG, ""))])),
        // 说完了就不要摘要了：等写摘要的请求到了再说完。
        _ => return Canned { parts: vec![vec![], told(5000, text_reply("好了😀"))], gap_ms: 0, hold: false },
    }));
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.asked(true, 1);
    t.finish();
    t.untouched();
}

/// 说到一半打断的回答没有报用量：照再前面那一条的算，不当成没有用过。
#[test]
fn a_reply_that_was_cut_does_not_hide_the_usage_before_it() {
    let mut t = two("f-cut", |n, _| match n {
        0 => Canned::whole(told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))]))),
        1 => Canned::whole(told(OVER, text_reply("第一轮说完了😀"))),
        2 => stalled(&[HALF_TEXT]),
        _ => Canned::whole(told(5000, text_reply("好😀"))),
    });
    opt::LINE.set(0);
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
    t.r.pump(|seen| seen.iter().any(|l| l.contains("说到一半😀")));
    t.cancel();
    opt::LINE.set(80);
    t.r.core.prompt(t.s, "第三句", &mut t.r.lp);
    t.rest();
    t.swapped("");
}

/// 从不报用量的，往前只找 8 条就不找了：每一条都要读一次盘。
#[test]
fn usage_is_looked_for_in_a_few_replies_only() {
    let at = test_dir("f-no-usage").join("log.jsonl");
    for (silent, found) in [(7, true), (8, false)] {
        let mut text = String::from("{\"k\":\"user\",\"text\":\"一句\"}\n{\"k\":\"assistant\",\"text\":\"报过的😀\",\"usage\":{\"input\":50000,\"output\":7}}\n");
        text.extend((0..silent).map(|_| "{\"k\":\"assistant\",\"text\":\"没报的😀\"}\n"));
        std::fs::write(&at, text).unwrap();
        let now = super::super::told(&Log::peek(&at, &mut meter()).unwrap()).0;
        assert_eq!(now > 50_000, found, "{silent} 条没有报：{now}");
    }
}

/// a3、b2：换了说完的还过半，后台写摘要；主请求照发，历史一个字不动。
#[test]
fn a3_b2_the_work_goes_on_while_the_summary_is_written() {
    let t = reach("f-a3", At::Writing);
    let (main, sums) = t.sent();
    assert_eq!((main.len(), sums.len()), (4, 1));
    t.untouched();
    // 前缀缓存：每一次主请求都以上一次的消息开头；写摘要的请求接在同样的历史后面。
    let messages = |b: &str| b.split_once(r#""messages":"#).unwrap().1.split_once(r#"],"tools":"#).unwrap().0.to_owned();
    assert!(messages(&main[3]).starts_with(&messages(&main[2])));
    let common = messages(&sums[0]).bytes().zip(messages(&main[3]).bytes()).take_while(|(a, b)| a == b).count();
    assert!(common > messages(&main[1]).len(), "{common}");
}

/// a4、c2：装不下了，停下来等；摘要到了换上、接着发。
#[test]
fn a4_c2_a_request_that_does_not_fit_waits_for_the_summary() {
    let mut t = reach("f-a4", At::Waiting);
    let main = t.sent().0.len();
    // 等着的时候一个主请求都不发。
    t.r.idle_for(300);
    assert_eq!((t.at(), t.sent().0.len()), (At::Waiting, main));
    t.untouched();
    t.gate.give(0, summary(FIRST));
    let s = t.s;
    let fake = t.fake.requests.clone();
    t.r.spin(|core, _| at(core, s) == At::None && fake.lock().unwrap().len() > main + 1);
    t.swapped(FIRST);
}

/// a5、c1：摘要到了先放着，下一次发请求才换上；以后的请求头一条消息一个字节不差，重开以后也是。
#[test]
fn a5_c1_a_finished_summary_is_used_by_the_next_request() {
    let mut t = reach("f-a5", At::Ready);
    t.untouched();
    t.finish();
    t.swapped(FIRST);
    let head = |b: &String| field(b, &["messages", "0", "content"]);
    let main = t.sent().0;
    assert!(main[4..].len() > 1 && main[4..].iter().all(|b| head(b) == head(&main[4])));
    t.r.same_reopened(t.s);
    t.s = t.r.reopen(t.s);
    t.r.talk(t.s, "重开以后");
    let main = t.sent().0;
    assert_eq!(head(main.last().unwrap()), head(&main[4]));
    assert_eq!(t.sent().1.len(), 1);
}

/// 写过摘要的那一轮说完了，再压的时候它也是说完的轮，换成标题：摘要不再带着。
#[test]
fn a_summary_goes_once_its_turn_is_over() {
    let mut t = reach("f-over", At::Ready);
    t.finish();
    t.swapped(FIRST);
    opt::TAIL_TOKENS.set(0);
    assert!(t.compact(""));
    t.rest();
    assert_eq!((t.folds().len(), field(&t.folds()[1], &["early"]), t.sent().1.len()), (2, "0".into(), 1));
    t.r.talk(t.s, "接着说");
    assert!(t.uses("第一轮说完了") && !t.uses(FIRST));
}

/// a6：摘要到了以后，日志被外面改过、换掉的那一段不是原来的了：扔掉，重新来；改过以后不到线了的，就不压了。
#[test]
fn a6_a_summary_of_lines_that_changed_is_thrown_away() {
    for (k, (was, now)) in [("第一句", "改过的第一句"), ("33000", "2000")].into_iter().enumerate() {
        let mut t = reach_and(&format!("f-a6-{k}"), At::Ready, 4, usize::MAX);
        let path = t.r.log_path(t.s);
        std::fs::write(&path, std::fs::read_to_string(&path).unwrap().replace(was, now)).unwrap();
        t.go();
        if k == 0 {
            t.wait(At::Writing);
        } else {
            t.finish();
            assert_eq!((t.at(), t.sent().1.len()), (At::None, 1));
        }
        t.untouched();
    }
}

// —— 摘要没写成 ——

/// d1、d2：没写成的，下一次发请求再写；连着三次没成，只留标题换上，接着干。第三次以前一次都不换。
#[test]
fn d1_d2_a_failed_summary_is_tried_three_times_and_then_goes_without() {
    // 摘要写全了，后面还有别的。
    let but = |rest: &[&str]| {
        let mut all = vec![r#"{"choices":[{"delta":{"content":"<summary>写全了的</summary>"}}]}"#];
        all.extend(rest);
        sse(&all)
    };
    let over = r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
    let bad: [(&str, Vec<u8>); 7] = [
        ("没有 `<summary>`", text_reply("<analysis>只有草稿</analysis>")),
        ("调了工具", but(&[r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"x","type":"function","function":{"name":"shell","arguments":"{}"}}]}}]}"#, over])),
        ("写到一半断了", but(&[])),
        ("被拦下", but(&[r#"{"choices":[{"delta":{},"finish_reason":"content_filter"}]}"#])),
        ("说完了又报错", but(&[over, r#"{"error":{"message":"忙不过来😀"}}"#])),
        ("空的", text_reply("")),
        ("报错", b"HTTP/1.1 400 X\r\nContent-Length: 0\r\n\r\n".to_vec()),
    ];
    for (k, (what, reply)) in bad.into_iter().enumerate() {
        let mut t = reach_and(&format!("f-d1-{k}"), At::Writing, 60, usize::MAX);
        t.gate.give(0, reply.clone());
        t.wait(At::None);
        t.untouched();
        t.gate.give(1, reply.clone());
        t.gate.give(2, reply);
        t.finish();
        assert_eq!(t.sent().1.len(), 3, "{what}");
        t.swapped("");
    }
}

/// 状态行要不要说会话卡住了：上一份摘要没有写成而用量在线上的说，正在写的时候不说，压好了不说；用量比窗口还大的总要说。
#[test]
fn a_session_is_stuck_from_a_failed_summary_until_the_next_compaction() {
    let mut t = reach_and("f-stuck", At::Writing, 60, usize::MAX);
    const W: u64 = WINDOW as u64;
    let ask = |t: &Two, used, window| t.r.core.clogged(t.s, used, window);
    assert_eq!([0, OVER, u64::MAX].map(|n| ask(&t, n, W)), [None; 3], "正在写");
    t.gate.give(0, text_reply(""));
    t.wait(At::None);
    let line = W * 80 / 100;
    assert_eq!([0, line - 1, line, W, W + 1].map(|n| ask(&t, n, W)), [None, None, Some(true), Some(true), Some(true)]);
    assert_eq!(ask(&t, u64::MAX, 0), None, "不知道窗口有多大");
    opt::LINE.set(0);
    assert_eq!([0, line, W, W + 1].map(|n| ask(&t, n, W)), [None, None, None, Some(false)], "不自动压缩的没有线");
    opt::LINE.set(80);
    t.gate.give(1, summary(FIRST));
    t.finish();
    t.swapped(FIRST);
    assert_eq!([0, OVER, W, W + 1].map(|n| ask(&t, n, W)), [None, None, None, Some(false)]);
    assert_eq!([0, 1, u64::MAX].map(|n| ask(&t, n, 0)), [None; 3]);
}

/// 主请求正在重试的时候不跟着一次一次地写：历史没有变，对面断了几秒不能就把三次用完。
#[test]
fn while_the_request_is_retried_no_summary_is_asked_for() {
    let mut t = two("f-retry", |n, _| Canned::whole(match n {
        0 => told(2000, call_reply(&[("a", "shell", &shell_args(BIG, ""))])),
        1 => told(OVER, call_reply(&[("b", "shell", &shell_args("echo 短的", ""))])),
        2..6 => b"HTTP/1.1 503 X\r\nContent-Length: 0\r\n\r\n".to_vec(),
        _ => told(OVER, text_reply("好了😀")),
    }));
    t.r.core.second_ms = 20;
    t.gate.give(0, REFUSED.to_vec());
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.finish();
    assert_eq!((t.at(), t.sent().0.len(), t.sent().1.len()), (At::None, 7, 1));
    t.untouched();
}

/// 摘要另开一条连接，写完就关：留着的那条还是正在干活的一轮的，写的时候、写完以后、停下来等的时候都是它，不用重新握手。
#[test]
fn the_summary_has_a_connection_of_its_own() {
    let mut t = two("f-conn", |n, _| Canned::whole(match n {
        0 => told(1000, text_reply("第一轮说完了😀")),
        1 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        2 => told(OVER, call_reply(&[("small", "shell", &shell_args("echo 短的", ""))])),
        3 => told(OVER, call_reply(&[("go", "shell", &gated("echo 好了"))])),
        _ => told(5000, text_reply("都做完了😀")),
    }));
    let conns = |t: &Two| (t.r.core.sessions[t.s.0 as usize].kept.as_ref().map(|c| c.fd()), t.fake.conns.load(Ordering::Relaxed));
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    let (main, _) = conns(&t);
    assert!(main.is_some());
    t.r.core.prompt(t.s, "第二句😀", &mut t.r.lp);
    t.wait(At::Writing);
    t.r.spin(|_, seen| seen.iter().any(|l| l.contains("/go InProgress title=\"")));
    t.asked(true, 1);
    assert_eq!(conns(&t), (main, 2));
    t.gate.give(0, summary(FIRST));
    t.wait(At::Ready);
    t.finish();
    t.swapped(FIRST);
    assert_eq!(conns(&t), (main, 2));
    opt::TAIL_TOKENS.set(0);
    assert!(t.r.core.compact(t.s, "只留接口😀", &mut t.r.lp));
    t.wait(At::Waiting);
    t.asked(true, 2);
    assert_eq!(conns(&t), (main, 3));
    t.gate.give(1, summary("第二份😀"));
    let s = t.s;
    t.r.spin(|core, _| !core.compacting(s));
    disk::wait();
    assert_eq!(conns(&t), (main, 3));
    // 头一份在后台早就写好了，没有等；第二份等了多久记在那一行里。
    let waited: Vec<u64> = t.folds().iter().map(|r| field(r, &["ms"]).parse().unwrap()).collect();
    assert!(waited.len() == 2 && waited[0] == 0 && (1..60_000).contains(&waited[1]), "{waited:?}");
    // 都带着这个会话的编号：有的供应商照它找缓存。
    let id = t.r.core.id(s).to_owned();
    let all = t.fake.requests.lock().unwrap();
    assert!(all.len() == 7 && all.iter().all(|r| fmt::find(r, format!("X-Session: {id}\r\n").as_bytes()).is_some()), "{}", all.len());
}

/// 重试到一半装不下了：这时等的是摘要，不说成在重试；换上了接着重试。
#[test]
fn waiting_for_the_summary_is_not_called_retrying() {
    let mut t = two("f-retry-wait", |n, _| Canned::whole(match n {
        0 => told(2000, call_reply(&[("a", "shell", &shell_args(BIG, ""))])),
        1 => told(OVER, call_reply(&[("b", "shell", &shell_args("echo 短的", ""))])),
        2 => b"HTTP/1.1 503 X\r\nContent-Length: 0\r\n\r\n".to_vec(),
        _ => told(5000, text_reply("好了😀")),
    }));
    t.r.core.second_ms = 100;
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    let s = t.s;
    t.r.spin(|core, _| core.retrying(s).is_some());
    assert!(!t.r.core.folding(s));
    opt::SPARE_TOKENS.set(WINDOW);
    t.wait(At::Waiting);
    assert!(t.r.core.folding(s) && t.r.core.retrying(s).is_none());
    t.gate.give(0, summary(FIRST));
    t.finish();
    t.swapped(FIRST);
}

/// d3：等着的时候没写成，马上再写；第三次用标题，接着发。
#[test]
fn d3_a_failure_while_waiting_is_tried_again_at_once() {
    let mut t = reach("f-d3", At::Waiting);
    let main = t.sent().0.len();
    for n in 0..2 {
        t.gate.give(n, text_reply(""));
        t.asked(true, n + 2);
        assert_eq!((t.at(), t.sent().0.len()), (At::Waiting, main));
    }
    t.gate.give(2, text_reply(""));
    t.finish();
    assert_eq!(t.sent().1.len(), 3);
    t.swapped("");
}

/// 摘要太长，换上也不比原来短：算没写成，第三次用标题。人附了要求的照换。
#[test]
fn a_summary_as_long_as_what_it_replaces_is_a_failure() {
    let long = "很长的摘要😀".repeat(20_000);
    let mut t = reach("f-too-long", At::Waiting);
    let main = t.sent().0.len();
    for n in 0..3 {
        t.asked(true, n + 1);
        assert_eq!((t.at(), t.sent().0.len()), (At::Waiting, main));
        t.gate.give(n, summary(&long));
    }
    t.finish();
    assert_eq!(t.sent().1.len(), 3);
    t.swapped("");
    opt::TAIL_TOKENS.set(0);
    assert!(t.compact("只留接口"));
    t.asked(true, 4);
    t.gate.give(3, summary(&long));
    t.rest();
    assert_eq!((t.sent().1.len(), t.folds().len()), (4, 2));
    assert!(t.folds()[1].contains(&long));
}

/// 不留在硬盘上的会话照样压，摘要也只在内存里：目录里什么都没有多。
#[test]
fn a_session_that_is_not_saved_leaves_no_summary_behind() {
    let mut t = two("f-unsaved", |n, _| Canned::whole(match n {
        0 => told(OVER, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        1 => told(FULL, call_reply(&[("small", "shell", &shell_args("echo 短的", ""))])),
        _ => told(5000, text_reply("都做完了😀")),
    }));
    t.r.core.choose(None, None, true);
    t.s = t.r.new_session();
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.asked(true, 1);
    // 正在写摘要。没有名字的文件在目录里看不见，要看打开着哪些：放会话的目录是空的，不能放到程序所在的目录里去。
    let here = format!("{}/#", std::env::current_dir().unwrap().display());
    let open: Vec<_> = crate::base::peek::opened().into_iter().map(|x| x.1).collect();
    // macOS 没有只在内存里的文件，删掉了的也说不出原来在哪。
    assert!(cfg!(target_os = "macos") || open.iter().any(|f| f.to_string_lossy().starts_with("/memfd:yujian")), "{open:?}");
    assert!(!open.iter().any(|f| f.to_string_lossy().starts_with(&here)), "{open:?}");
    t.gate.give(0, summary(FIRST));
    t.rest();
    assert!(t.uses(FIRST) && !t.uses("$TESTHOST_SESSION_LOG"));
    assert_eq!(t.sent().1.len(), 1);
    assert!(!t.r.core.session_dir("").exists(), "连放会话的目录都没有建");
}

/// 换上了一次，没写成几次就从头数：下一次压缩还是三次。
#[test]
fn a_summary_that_was_used_clears_the_failures_before_it() {
    let after = AtomicU32::new(0);
    let mut t = two("f-again", move |n, swapped| {
        let big = |used| Canned::whole(told(used, call_reply(&[("big", "shell", &shell_args(BIG, ""))])));
        match (n, if swapped { after.fetch_add(1, Ordering::Relaxed) } else { 99 }) {
            (0, _) | (_, 0) => big(2000),
            (_, 20) => Canned::whole(told(OVER, text_reply("都做完了😀"))),
            _ => Canned::whole(told(OVER, call_reply(&[("small", "shell", &shell_args("echo 短的", ""))]))),
        }
    });
    [0, 1, 3, 4].into_iter().for_each(|n| t.gate.give(n, text_reply("")));
    t.gate.give(2, summary(FIRST));
    t.gate.give(5, summary("第二份摘要😀"));
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.finish();
    let sums: Vec<String> = t.folds().iter().map(|l| field(l, &["summary"])).collect();
    assert_eq!((sums, t.sent().1.len()), (vec![FIRST.to_string(), "第二份摘要😀".to_string()], 6));
}

// —— 这一轮说完了 ——

/// e1、e2：说完了，它就是说完的轮，下一次压缩换成标题；写着的断开，写好的扔掉，历史不动。
#[test]
fn e1_e2_the_end_of_the_turn_drops_the_summary() {
    for (k, ready) in [false, true].into_iter().enumerate() {
        let mut t = reach_and(&format!("f-e{k}"), At::Writing, 4, usize::MAX);
        // 说完的那一次请求已经发出去了，回答正说到一半。
        t.go();
        t.asked(false, 5);
        if ready {
            t.gate.give(0, summary(FIRST));
            t.wait(At::Ready);
        }
        t.finish();
        assert_eq!(t.at(), At::None);
        t.gate.give(0, summary("来晚了😀"));
        t.untouched();
    }
}

// —— 人打断、这一轮出错 ——

/// f1：数清单是回合里的一步，打断就没有了。
#[test]
fn f1_interrupting_the_count_leaves_nothing() {
    let mut t = reach("f-f1", At::Counting);
    t.cancel();
    assert_eq!((t.at(), t.sent().1.len()), (At::None, 0));
    t.untouched();
}

/// f2、f4：打断以后摘要接着写、写好的留着；再说一句，还是用它，不重写。
#[test]
fn f2_f4_interrupting_keeps_the_summary() {
    for (k, to) in [At::Writing, At::Ready].into_iter().enumerate() {
        let mut t = reach(&format!("f-f2-{k}"), to);
        t.cancel();
        assert_eq!(t.at(), to);
        t.untouched();
        if to == At::Writing {
            t.gate.give(0, summary(FIRST));
            t.wait(At::Ready);
        }
        t.r.core.prompt(t.s, "接着做", &mut t.r.lp);
        t.finish();
        t.swapped(FIRST);
        assert_eq!(t.sent().1.len(), 1);
    }
}

/// f3、f5：这一轮以错误结束，同打断。
#[test]
fn f3_f5_an_error_keeps_the_summary() {
    for (k, to) in [At::Writing, At::Ready].into_iter().enumerate() {
        let mut t = reach_and(&format!("f-f3-{k}"), At::Writing, 7, 4);
        t.go();
        // 等着出错的那一次请求是照旧的历史发的。
        t.r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
        assert_eq!((t.at(), field(t.r.log_lines(t.s).last().unwrap(), &["reason"])), (At::Writing, "error".into()));
        t.gate.give(0, summary(FIRST));
        if to == At::Ready {
            t.wait(At::Ready);
        }
        t.untouched();
        t.r.core.prompt(t.s, "接着做", &mut t.r.lp);
        t.finish();
        if to == At::Ready {
            t.swapped(FIRST);
        }
        assert_eq!(t.sent().1.len(), 1);
    }
}

/// f6：等着的时候打断：这一轮照打断收，摘要接着写，回到「在写」。
#[test]
fn f6_interrupting_the_wait_ends_the_turn_and_keeps_writing() {
    let mut t = reach("f-f6", At::Waiting);
    t.cancel();
    assert_eq!(t.at(), At::Writing);
    assert_eq!(field(t.r.log_lines(t.s).last().unwrap(), &["reason"]), "interrupted");
    t.untouched();
    // 闲着的时候不算等：再说一句又等上，写下的是后来等的那一段。
    let idle = 600;
    t.r.idle_for(idle);
    let t0 = fmt::mono_ms();
    t.r.core.prompt(t.s, "接着做😀", &mut t.r.lp);
    t.wait(At::Waiting);
    t.gate.give(0, summary(FIRST));
    t.finish();
    disk::wait();
    let took = fmt::mono_ms() - t0;
    t.swapped(FIRST);
    let ms: u64 = field(&t.folds()[0], &["ms"]).parse().unwrap();
    assert!((1..=took).contains(&ms), "写的是 {ms}，再说一句到说完一共 {took}");
}

// —— `/undo` ——

/// g1：一开口就到线，压缩在这一句后面，撤回这一句就和没压过一样；再说又到线、又压。
#[test]
fn g1_undo_takes_back_the_compaction_with_the_words() {
    let mut t = done_turn("f-g1");
    let before = body(t.r.core.log(t.s));
    for said in ["第二句😀", "换一句"] {
        t.r.talk(t.s, said);
        assert_eq!((kinds(&t.r.log_lines(t.s))[t.r.log_lines(t.s).len() - 4..].join(" ").as_str(), t.folds().len()), ("user compact assistant end", 1));
        assert_eq!(t.r.undo(t.s).as_deref(), Some(said));
        assert_eq!(body(t.r.core.log(t.s)), before);
    }
}

/// 发请求以前刚自动压过，话就被下一句打断了：撤了下一句以后，压缩不单独撤一次，跟着它前面的话走。
#[test]
fn an_automatic_compaction_is_never_taken_back_on_its_own() {
    let mut t = two("f-g1-2", |n, _| match n {
        0 => Canned::whole(told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))]))),
        1 => Canned::whole(told(OVER, text_reply("第一轮说完了😀"))),
        2 => stalled(&[]),
        _ => Canned::whole(told(5000, text_reply("好😀"))),
    });
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
    t.asked(false, 3);
    t.r.core.prompt(t.s, "换个做法😀", &mut t.r.lp);
    t.finish();
    assert_eq!(kinds(&t.r.log_lines(t.s))[5..].join(" "), "user compact user assistant end");
    assert_eq!((t.r.undo(t.s).as_deref(), t.folds().len()), (Some("换个做法😀"), 1));
    assert_eq!((t.r.undo(t.s).as_deref(), t.folds().len()), (Some("第二句"), 0));
}

/// 发请求以前刚自动压过、还没有回答就打断了：和没压过一样，话还给人，压缩跟着它走。
#[test]
fn words_taken_back_right_after_a_compaction_take_it_with_them() {
    let mut t = two("f-g1-3", |n, _| match n {
        0 => Canned::whole(told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))]))),
        1 => Canned::whole(told(OVER, text_reply("第一轮说完了😀"))),
        _ => stalled(&[]),
    });
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    let before = body(t.r.core.log(t.s));
    t.r.core.prompt(t.s, "第二句😀", &mut t.r.lp);
    t.asked(false, 3);
    t.cancel();
    assert_eq!(kinds(&t.r.log_lines(t.s))[5..].join(" "), "user compact end");
    assert_eq!(t.r.core.withdraw(t.s, &mut t.r.lp).map(|s| s.flat()).as_deref(), Some("第二句😀"));
    assert_eq!((body(t.r.core.log(t.s)), t.folds().len()), (before, 0));
    t.r.same_reopened(t.s);
}

/// g2：压在一轮的中间，撤回这一轮，压缩跟着没了；这一轮说完了、打断了都一样。
#[test]
fn g2_undo_takes_back_the_turn_and_the_compaction_in_it() {
    for (k, stop) in [false, true].into_iter().enumerate() {
        let mut t = reach(&format!("f-g2-{k}"), if stop { At::Waiting } else { At::Ready });
        if stop {
            t.gate.give(0, summary(FIRST));
            t.asked(false, 5);
            t.cancel();
        } else {
            t.finish();
        }
        t.swapped(FIRST);
        assert_eq!(t.r.undo(t.s).as_deref(), Some("第二句😀"));
        assert!(!body(t.r.core.log(t.s)).contains("conversation-checkpoint"));
        assert_eq!(t.at(), At::None);
    }
}

/// g3、g5：打断以后撤到切口以前：摘要讲的是已经没有了的事，断开、扔掉。
#[test]
fn g3_g5_undoing_past_the_cut_drops_the_summary() {
    for (k, to) in [At::Writing, At::Ready].into_iter().enumerate() {
        let mut t = reach(&format!("f-g3-{k}"), to);
        t.cancel();
        assert!(t.r.core.undo(t.s, &mut t.r.lp).is_some());
        assert_eq!(t.at(), At::None);
        // 断开了的连接不再等：还等着的话事件循环一直空转。
        // 别的测试的子进程退出也会叫醒这里，机器忙的时候 50 毫秒里有十几次：空转的每一段都多，隔开看几段，有一段安静就不是。
        let calm = |r: &mut Rig| {
            let had = r.lp.wakes;
            r.idle_for(50);
            r.lp.wakes - had < 10
        };
        assert!((0..20).any(|_| calm(&mut t.r)));
        t.untouched();
    }
}

/// g4、g6：撤掉的都在切口后面：摘要还作数，不变，再说一句还用得上。
#[test]
fn g4_g6_undoing_after_the_cut_keeps_the_summary() {
    for (k, to) in [At::Writing, At::Ready].into_iter().enumerate() {
        let mut t = reach_and(&format!("f-g4-{k}"), At::Writing, 4, usize::MAX);
        // 命令跑着的时候又说了一句：撤的只有这一句。
        t.r.core.prompt(t.s, "插一句😀", &mut t.r.lp);
        t.go();
        t.asked(false, 5);
        if to == At::Ready {
            t.gate.give(0, summary(FIRST));
            t.wait(At::Ready);
        }
        t.cancel();
        assert_eq!(t.r.undo(t.s).as_deref(), Some("插一句😀"));
        assert_eq!(t.at(), to);
        if to == At::Writing {
            t.gate.give(0, summary(FIRST));
            t.wait(At::Ready);
        }
        t.r.core.prompt(t.s, "换一句", &mut t.r.lp);
        t.finish();
        t.swapped(FIRST);
        assert_eq!(t.sent().1.len(), 1);
    }
}

/// 清空以后，后台那一份不要了：在写的断开，写好的扔掉，以后说的话里没有它。
#[test]
fn clearing_drops_the_summary() {
    for (k, to) in [At::Writing, At::Ready].into_iter().enumerate() {
        let mut t = reach(&format!("f-clear-{k}"), to);
        t.cancel();
        assert_eq!((t.at(), t.r.core.clear(t.s, &mut t.r.lp), t.at()), (to, Ok(()), At::None));
        let had = t.r.lp.wakes;
        t.r.idle_for(50);
        assert!(t.r.lp.wakes - had < 10, "{}", t.r.lp.wakes - had);
        assert_eq!(t.folds().len(), 1, "只有清空的那一行");
    }
}

/// 摘要接在上一次压缩后面写，切口还在那一行以前：撤了后来说的还作数，连上一次压缩也撤了，它前面的就换了样子，不要了。
#[test]
fn undoing_the_compaction_before_it_drops_the_summary() {
    let mid = |n| shell_args(&format!("for i in $(seq {n}); do printf '%0.s字' $(seq 100); done"), "");
    let mut t = two("f-g7", move |n, _| Canned::whole(match n {
        0 => told(2000, call_reply(&[("a", "shell", &shell_args(BIG, ""))])),
        1 | 2 => told(UNDER, call_reply(&[("a", "shell", &mid(55 - 15 * n))])),
        4 => told(OVER, call_reply(&[("a", "shell", &shell_args("echo 短的", ""))])),
        _ => told(OVER, call_reply(&[("a", "shell", &gated("echo 好了"))])),
    }));
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.asked(false, 4);
    t.cancel();
    assert!(t.compact("只留接口😀"));
    t.gate.give(0, summary(FIRST));
    t.rest();
    assert_eq!(t.folds().len(), 1);
    opt::TAIL_TOKENS.set(2500);
    t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
    t.asked(true, 2);
    t.asked(false, 6);
    t.cancel();
    assert_eq!((t.r.undo(t.s).as_deref(), t.at(), t.folds().len()), (Some("第二句"), At::Writing, 1));
    assert_eq!((t.r.undo(t.s).as_deref(), t.at(), t.folds().len()), (Some(""), At::None, 0));
}

// —— 别的会话、换模型、`/stop`、退出 ——

const ALL: [At; 5] = [At::None, At::Counting, At::Writing, At::Ready, At::Waiting];

/// h：开新会话、去别的会话说话，这个会话在哪一格还在哪一格；后面照样换上，换的是自己的。
#[test]
fn h_other_sessions_change_nothing() {
    for (k, to) in ALL.into_iter().enumerate() {
        let mut t = reach(&format!("f-h{k}"), to);
        let other = t.r.new_session();
        assert_eq!((t.at(), at(&t.r.core, other)), (to, At::None));
        if to != At::Counting {
            t.r.core.prompt(other, "别的会话", &mut t.r.lp);
            t.r.pump(|seen| seen.iter().any(|l| l.starts_with("1 end ")));
            assert_eq!(t.at(), to);
            assert!(t.r.log_lines(other).iter().all(|l| !l.contains(r#""k":"compact""#)));
            t.first(to);
            t.finish();
            match to {
                At::None => t.untouched(),
                _ => t.swapped(FIRST),
            }
        }
    }
}

/// i1：换了窗口更小的模型，线跟着变：下一次请求就到线。窗口照配置里写的，没有写（0）的照模型的资料；都不知道的、`compaction.line` 写 0 的没有线，
/// 一条回答都放不下了才压。
#[test]
fn i1_the_line_follows_the_model() {
    let half = WINDOW / 2;
    for (k, (own, told, line, over)) in [(WINDOW, half, 80, false), (half, 0, 80, true), (0, half, 80, true), (0, 0, 80, false), (WINDOW, 0, 0, false), (half, 0, 0, true), (WINDOW, 0, 40, true)].into_iter().enumerate() {
        let mut t = reach(&format!("f-i{k}"), At::None);
        opt::CONTEXT.set(own);
        t.r.core.conf.route_mut().window = told;
        opt::LINE.set(line);
        t.gate.give(0, summary(FIRST));
        t.finish();
        assert_eq!(!t.sent().1.is_empty(), over, "{own} {told} {line}");
    }
}

/// i2：写到一半换了模型、网址：写着的照旧地址收完，照样换得上。
#[test]
fn i2_a_new_address_does_not_touch_the_summary_being_written() {
    for (k, to) in [At::Counting, At::Writing, At::Ready, At::Waiting].into_iter().enumerate() {
        let mut t = reach(&format!("f-i2-{k}"), to);
        t.r.core.conf.route = Route::to(t.fake.url(), "另一个/模型", "", "").into();
        assert_eq!(t.at(), to);
        // 换过来的模型还没有报过，历史照本地估，已经放不下了：摘要一到就换上，停不在「写好了」那一格。
        if to != At::Ready {
            t.gate.give(0, summary(FIRST));
        }
        t.finish();
        t.swapped(FIRST);
        assert_eq!(t.sent().1.len(), 1);
    }
}

/// j：`/stop` 全停：写着的断开，写好的扔掉，等着的这一轮照打断收；来晚了的摘要不算。
#[test]
fn j_stop_drops_everything() {
    for (k, to) in ALL.into_iter().enumerate().skip(1) {
        let mut t = reach(&format!("f-j{k}"), to);
        assert!(t.r.core.stop(t.s, &mut t.r.lp));
        let s = t.s;
        t.r.spin(|core, _| !core.busy(s));
        disk::wait();
        assert_eq!(t.at(), At::None, "{to:?}");
        t.gate.give(0, summary("来晚了😀"));
        t.untouched();
        assert_eq!(field(t.r.log_lines(t.s).last().unwrap(), &["reason"]), "interrupted");
    }
}

/// k：在哪一格退出，日志里都没有它的痕迹；重开以后说话，到线了从头来（用量照日志里最后一次报的算）。
#[test]
fn k_quitting_leaves_no_trace() {
    for (k, to) in ALL.into_iter().enumerate() {
        let mut t = reach_and(&format!("f-k{k}"), to, 60, usize::MAX);
        let (before, had) = (t.r.log_lines(t.s), t.sent().1.len());
        t.s = t.r.reopen(t.s);
        assert_eq!(t.r.log_lines(t.s)[..before.len()], before[..], "{to:?}");
        assert_eq!((t.at(), t.folds().len()), (At::None, 0), "{to:?}");
        t.gate.give(had, summary("重开以后写的😀"));
        t.r.core.prompt(t.s, "接着做", &mut t.r.lp);
        t.finish();
        match to {
            At::None => t.untouched(),
            _ => t.swapped("重开以后写的😀"),
        }
        assert_eq!(t.sent().1.len(), had + (to != At::None) as usize);
        assert!(std::fs::read_dir(t.r.log_path(t.s).parent().unwrap()).unwrap().all(|e| !e.unwrap().file_name().to_str().unwrap().contains("nameless")));
    }
}

// —— `/compact` ——

/// 说完了一轮，换掉它就够；用量到了线。
fn done_turn(name: &str) -> Two {
    let mut t = two(name, |n, _| Canned::whole(match n {
        0 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        1 => told(OVER, text_reply("第一轮说完了😀")),
        _ => told(5000, text_reply("好😀")),
    }));
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t
}

impl Two {
    fn compact(&mut self, asked: &str) -> bool {
        self.r.core.compact(self.s, asked, &mut self.r.lp)
    }

    /// 停下来，手动的也压完了。
    fn rest(&mut self) {
        let i = self.s.0 as usize;
        self.r.spin(|core, _| matches!(core.sessions[i].st, St::Idle));
        disk::wait();
    }
}

/// l1：说完的轮换了就够，当场换，不发请求。
#[test]
fn l1_by_hand_finished_turns_are_enough() {
    let mut t = done_turn("f-l1");
    assert!(t.compact("") && !t.r.core.busy(t.s));
    t.rest();
    assert_eq!((t.folds().len(), t.sent().1.len(), field(&t.folds()[0], &["summary"]).as_str()), (1, 0, ""));
}

/// l2：没说完的一轮（打断了）还过半，写摘要；写的时候会话算忙，说的话等着，到了马上换上，不等下一次请求，也不接着干。
#[test]
fn l2_by_hand_an_unfinished_turn_needs_a_summary() {
    let mut t = reach("f-l2", At::None);
    t.cancel();
    assert!(t.compact(""));
    t.wait(At::Waiting);
    assert!(t.r.core.busy(t.s));
    t.r.core.prompt(t.s, "等的时候说的😀", &mut t.r.lp);
    assert_eq!(t.r.waiting(t.s), "等的时候说的😀");
    t.r.seen.clear();
    t.gate.give(0, summary(FIRST));
    t.finish();
    t.swapped(FIRST);
    let (row, lines) = (&t.folds()[0], t.r.log_lines(t.s));
    assert_eq!((field(row, &["trigger"]), field(row, &["before"]).parse::<u64>().unwrap() >= UNDER), ("manual".into(), true));
    assert_eq!((t.held()[0] != "0", t.held()[1].as_str()), (true, "0"), "没有附要求的，说完就丢");
    let n = lines.iter().position(|l| l == row).unwrap();
    assert_eq!(field(&lines[n + 1], &["text"]), "等的时候说的😀");
    assert_eq!(t.r.seen[0], format!("0 compacted {} {} {}", n + 1, field(row, &["before"]), field(row, &["after"])));
}

/// 手动压缩不算有过动静：摘要多长，会话的时刻、在列表里的先后都不变。自动的夹在一轮里，不为它多写一次 `meta.json`。
#[test]
fn a_long_summary_does_not_move_the_session() {
    let mut t = reach("f-order", At::None);
    t.cancel();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let b = t.r.new_session();
    t.r.talk(b, "别的会话");
    let order = |t: &Two| super::meta::listed(&mut t.r.other()).into_iter().map(|m| (m.id, m.updated)).collect::<Vec<_>>();
    let was = order(&t);
    assert_eq!((was.len(), was[0].0.as_str()), (2, t.r.core.id(b)));
    std::thread::sleep(std::time::Duration::from_millis(20));
    let long = "摘要很长😀。".repeat(300);
    assert!(long.len() > 5000 && t.compact(""));
    t.gate.give(0, summary(&long));
    t.rest();
    assert_eq!(field(&t.folds()[0], &["summary"]), long);
    assert_eq!(order(&t), was);
    t.gate.rest.store(true, Ordering::Relaxed);
    drop(t);
    // 自动的：换上了、下一次请求已经发出去，`meta.json` 还是上一轮写的那一份。
    let mut t = reach("f-order-auto", At::Ready);
    let file = t.r.dir.join("data/sessions").join(t.r.core.id(t.s)).join("meta.json");
    let was = crate::base::fsx::stat(&file).unwrap();
    let n = t.sent().0.len();
    t.go();
    t.asked(false, n + 1);
    disk::wait();
    assert!(t.folds().len() == 1 && t.uses(FIRST) && t.r.core.busy(t.s) && crate::base::fsx::stat(&file).unwrap() == was);
    t.finish();
}

/// l2：等着压缩的时候说的话要马上发：不压了，它开一轮。
#[test]
fn l2_by_hand_what_is_waiting_can_go_out_at_once() {
    let mut t = reach("f-l2now", At::None);
    t.cancel();
    assert!(t.compact(""));
    t.wait(At::Waiting);
    t.r.core.prompt(t.s, "不等了😀", &mut t.r.lp);
    t.r.core.send_now(t.s, &mut t.r.lp);
    t.r.seen.clear();
    t.r.pump(|seen| seen.iter().any(|l| l.starts_with("0 user ")));
    assert_eq!(t.r.seen[..2], ["0 end Cancelled -", "0 user \"不等了😀\""]);
    t.cancel();
    assert_eq!((t.folds().len(), t.r.core.take_back(t.s).flat().as_str()), (0, ""));
}

/// l3：带要求的，换了够不够都写一次，要求在指令里。
#[test]
fn l3_what_was_asked_goes_into_the_request() {
    let mut t = done_turn("f-l3");
    assert!(t.compact("只留接口的名字😀"));
    t.wait(At::Waiting);
    t.gate.give(0, summary(FIRST));
    t.rest();
    let sums = t.sent().1;
    assert_eq!(sums.len(), 1);
    assert!(last_message(&sums[0]).1.contains("\nAdditional Instructions:\n只留接口的名字😀\n"), "{}", last_message(&sums[0]).1);
    assert_eq!(field(&t.folds()[0], &["summary"]), FIRST);
    t.r.talk(t.s, "接着说");
    t.swapped(FIRST);
}

/// 停下来等 `/compact` 的摘要时循环到了点：压完开的那一轮，和别的会话的来回照样从头数，前后还排着后台命令的回报、子代理的报告也一样。
/// 只有它们、没有循环的不算。
#[test]
fn a_loop_round_due_while_compacting_starts_the_count_again() {
    let ways: [(&[By], u32); 5] = [(&[By::Loop], 0), (&[By::Loop, By::Report], 0), (&[By::Report, By::Loop], 0), (&[By::Agent, By::Loop], 0), (&[By::Report, By::Agent], 4)];
    for (k, (come, left)) in ways.into_iter().enumerate() {
        let mut t = done_turn(&format!("f-round-{k}"));
        assert!(t.compact("只留接口的名字😀"));
        t.wait(At::Waiting);
        t.r.core.sessions[0].hops = 4;
        for (n, by) in come.iter().enumerate() {
            by.come(&mut t, &format!("第 {n} 件"));
        }
        t.gate.give(0, summary(FIRST));
        t.r.settle(t.s);
        (0..come.len()).for_each(|n| _ = t.row_of(&format!("第 {n} 件")));
        assert_eq!(t.r.core.sessions[0].hops, left, "{come:?}");
    }
}

/// 等摘要的时候选了一张预设，又把压缩停下来的：压缩没有做，预设照换。
#[test]
fn a_preset_picked_while_compacting_is_worn_even_if_the_compaction_is_stopped() {
    let mut t = reach("f-soon", At::None);
    t.cancel();
    assert!(t.compact("只留接口的名字😀"));
    t.wait(At::Waiting);
    assert!(t.r.core.set_preset(t.s, "bare", false, &mut t.r.lp) && t.r.core.soon(t.s) == "bare" && t.r.core.sessions[0].off == 0);
    t.cancel();
    assert!(t.r.core.steady(t.s) && !t.r.core.compacting(t.s) && t.r.core.sessions[0].off == preset::ALL);
    assert!(matches!(t.r.core.kept(), Some((_, Core::PRESET, None))) && !t.r.core.keeping());
}

/// 压缩并切换预设，没有说完的一轮要等摘要：等的时候停下的，不压也不换；写好了的，换上摘要再换预设。摘要照原来的工具请，前缀缓存都用得上。
#[test]
fn a_switch_waits_for_the_summary_and_goes_with_the_compaction() {
    let mut t = reach("f-switch", At::None);
    t.cancel();
    for stop in [true, false] {
        assert!(t.r.core.compact_then(t.s, "bare", false, &mut t.r.lp));
        t.wait(At::Waiting);
        t.asked(true, 2 - stop as usize);
        if stop {
            t.cancel();
            assert!(t.r.core.steady(t.s) && !t.r.core.compacting(t.s) && !t.r.core.keeping());
            t.untouched();
        }
        assert_eq!(t.r.core.sessions[0].off, 0);
    }
    t.gate.give(1, summary(FIRST));
    t.rest();
    assert!(matches!(t.r.core.kept(), Some((_, Core::PRESET, None))) && t.r.core.sessions[0].off == preset::ALL);
    t.r.core.prompt(t.s, "换了以后😀", &mut t.r.lp);
    t.finish();
    t.swapped(FIRST);
    let (main, sums) = t.sent();
    assert!(sums[1].contains(r#""tools":[{"#) && !main.last().unwrap().contains(r#""tools":[{"#));
    t.r.same_reopened(t.s);
}

/// 等摘要的时候定时到了点，换上的预设又关掉了它：压完不替人开一轮，那一句也不交出去。没有关掉它的照样开。
#[test]
fn a_wakeup_that_comes_due_while_a_switch_waits_opens_no_turn_once_it_is_off() {
    for (preset, opens) in [("bare", false), ("full", true)] {
        let mut t = reach(&format!("f-switch-wake-{preset}"), At::None);
        t.cancel();
        assert!(t.r.core.compact_then(t.s, preset, false, &mut t.r.lp));
        t.wait(At::Waiting);
        t.asked(true, 1);
        t.r.core.sessions[0].wake = Some(Wake { id: 1, given: 0, at: fmt::now_ms(), prompt: "看看编译好了没有😀".into(), pace: Pace::Once, why: String::new() });
        t.r.lp.timer_boot(1, K_WAKE | t.s.0);
        t.r.spin(|core, _| core.sessions[0].wake.is_none());
        t.gate.give(0, summary(FIRST));
        t.r.spin(|core, _| !core.compacting(SessionId(0)) && !core.sessions[0].roused());
        assert_eq!(t.r.core.busy(t.s), opens, "{preset}");
        if !opens {
            t.r.core.prompt(t.s, "人说的", &mut t.r.lp);
        }
        t.finish();
        assert_eq!(t.sent().0.pop().unwrap().contains("看看编译好了没有😀"), opens, "{preset}");
        t.r.same_reopened(t.s);
    }
}

/// 从来没有带过时间和目录的会话（无功能的、关掉了这两样的）：到线了当场换、后台写摘要、对方报太长、`/compact`、`/compact` 带要求，都压得成；
/// 写摘要的请求、压缩的那一行、换上以后的请求里都没有关掉的，给的工具和平常的请求一样。
#[test]
fn every_way_to_compact_works_when_the_time_was_never_told() {
    let none = r#"{"name":"bare"}"#;
    let some = r#"{"name":"我的😀","unlisted":true,"features":{"env-time":false,"env-workdir":false}}"#;
    for (preset, way) in [none, some].into_iter().flat_map(|p| ["当场换", "后台写", "报太长", "手动", "带要求"].map(|w| (p, w))) {
        let mut t = two("f-untold", move |n, _| {
            // 长的是命令自己：没有工具的会话不执行它，也一样占地方。
            let big = || call_reply(&[("long", "shell", &shell_args(&format!(": {}", "字".repeat(29_000)), ""))]);
            let whole = match n {
                0 => told(2000, big()),
                1 if way == "后台写" => told(OVER, call_reply(&[("a", "shell", &shell_args("echo 短的", ""))])),
                1 => told(if way == "当场换" { OVER } else { 2000 }, text_reply("第一轮说完了😀")),
                2 if way == "报太长" => long(LONG_39K),
                2 if way == "后台写" => {
                    let whole = told(OVER, call_reply(&[("b", "shell", &shell_args("echo 短的", ""))]));
                    let (a, b) = whole.split_at(whole.windows(13).position(|w| w == b"finish_reason").unwrap());
                    return Canned { parts: vec![a.to_vec(), b.to_vec()], gap_ms: 0, hold: false };
                }
                _ => told(5000, text_reply("好😀")),
            };
            Canned::whole(whole)
        });
        t.r.core.conf.preset = preset.into();
        t.s = t.r.new_session();
        t.r.core.prompt(t.s, "第一句，结尾是中文", &mut t.r.lp);
        let sum = match way {
            "后台写" => {
                t.wait(At::Writing);
                t.gate.give(0, summary(FIRST));
                t.wait(At::Ready);
                t.finish();
                FIRST
            }
            "带要求" => {
                t.rest();
                assert!(t.compact("只留接口的名字😀"));
                t.wait(At::Waiting);
                t.gate.give(0, summary(FIRST));
                t.rest();
                FIRST
            }
            _ => {
                t.rest();
                assert!(way != "手动" || t.compact(""));
                t.rest();
                ""
            }
        };
        t.r.talk(t.s, "接着说");
        t.swapped(sum);
        let (main, sums) = t.sent();
        assert_eq!(sums.len(), !sum.is_empty() as usize, "{preset} {way}");
        let tools = |b: &str| json::get(b, &["tools"]).map(|t| t.0.to_owned());
        assert_eq!(tools(&main[0]).is_some(), preset == some, "{preset} {way}");
        let row = &t.folds()[0];
        for text in main.iter().chain(&sums).chain([row]) {
            assert!(!text.contains("<env") && !text.contains("/>/>") && !text.contains(r"/>\n/>") && !text.contains(r#"":"/>"#), "{preset} {way} {text}");
            assert_eq!(text.contains("<session "), preset == some, "{preset} {way} {text}");
            assert!(std::ptr::eq(text, row) || tools(text) == tools(&main[0]), "{preset} {way} {text}");
        }
        t.r.same_reopened(t.s);
    }
}

/// 少了密钥，发不了请求：带要求的说出来，什么都不压；不带的只用标题。一个请求都不发。
#[test]
fn by_hand_without_a_key_nothing_is_sent() {
    let mut t = reach("f-no-key", At::None);
    t.cancel();
    t.r.core.conf.route_mut().locked = true;
    t.r.seen.clear();
    let sent = |t: &Two| t.fake.requests.lock().unwrap().len();
    let n = sent(&t);
    assert!(t.compact("只留接口😀"));
    t.r.core.prompt(t.s, "等的时候说的😀", &mut t.r.lp);
    t.rest();
    assert!(t.r.seen.len() == 1 && t.r.seen[0].starts_with("0 end EndTurn \"no valid key"), "{:?}", t.r.seen);
    assert_eq!(t.r.core.take_back(t.s).flat(), "等的时候说的😀");
    t.untouched();
    assert!(t.compact(""));
    t.rest();
    assert_eq!((t.folds().len(), field(&t.folds()[0], &["summary"]).as_str(), sent(&t)), (1, "", n));
}

/// 窗口不知道的，没有说完的轮就没有可压的；带了要求的还是写。
#[test]
fn without_a_window_only_what_was_asked_for_is_summarized() {
    let mut t = two("f-l3-0", |n, _| Canned::whole(told(100, call_reply(&[("a", "shell", &if n < 2 { shell_args("echo 好", "") } else { gated("echo 好") })]))));
    opt::CONTEXT.set(0);
    opt::TAIL_TOKENS.set(0);
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.asked(false, 3);
    t.cancel();
    assert!(!t.compact("") && !t.r.core.busy(t.s));
    assert!(t.compact("只留接口😀"));
    t.wait(At::Waiting);
    t.gate.give(0, summary(FIRST));
    t.rest();
    assert_eq!(field(&t.folds()[0], &["summary"]), FIRST);
}

/// l4：数清单、等着都在回合里，忙着不办，什么都不变。
#[test]
fn l4_not_while_a_turn_runs() {
    for (k, to) in ALL.into_iter().enumerate() {
        let mut t = reach(&format!("f-l4-{k}"), to);
        assert!(!t.compact("") && !t.compact("只留接口"));
        assert_eq!((t.at(), t.sent().1.len()), (to, !matches!(to, At::None | At::Counting) as usize));
        t.first(to);
        t.finish();
        assert_eq!(t.sent().1.len(), (to != At::None) as usize);
    }
}

/// l5、l7：打断以后后台还写着，不带要求：就等这一份、写好了的马上换上，不另发一次。l6、l8 带要求：断开、扔掉，带着要求重写。
#[test]
fn l5_to_l8_a_summary_already_there_is_used_unless_something_was_asked() {
    for (k, (to, asked)) in [(At::Writing, ""), (At::Writing, "只留接口😀"), (At::Ready, ""), (At::Ready, "只留接口😀")].into_iter().enumerate() {
        let mut t = reach(&format!("f-l5-{k}"), to);
        t.cancel();
        assert!(t.compact(asked));
        if to == At::Writing || !asked.is_empty() {
            t.wait(At::Waiting);
        }
        if !asked.is_empty() {
            t.gate.give(1, summary("照要求写的😀"));
        }
        if to == At::Writing {
            t.gate.give(0, summary(FIRST));
        }
        t.rest();
        let folds = t.folds();
        assert_eq!((folds.len(), field(&folds[0], &["summary"]).as_str()), (1, if asked.is_empty() { FIRST } else { "照要求写的😀" }));
        assert_eq!(t.sent().1.len(), 1 + !asked.is_empty() as usize);
        assert_eq!(t.sent().1.last().unwrap().contains("只留接口😀"), !asked.is_empty());
    }
}

/// 压完占多少：算上自己的摘要，不算它换掉的上一份。照请求体的长短比着看。
#[test]
fn the_size_after_a_compaction_is_that_of_the_new_checkpoint() {
    // 两轮都没有说完：上一份摘要讲的也是正在干的，压的时候还带着它。
    let mut t = two("f-size", |n, _| Canned::whole(told(2000, call_reply(&[("a", "shell", &if n == 0 { shell_args(BIG, "") } else { gated("echo 好") })]))));
    opt::TAIL_TOKENS.set(0);
    for (k, n) in [3000, 200].into_iter().enumerate() {
        t.r.core.prompt(t.s, "接着干", &mut t.r.lp);
        // 回答记下来了才打断：只等请求发到的话，回答还在路上，没有可压的。
        t.r.spin(|core, _| core.sessions[0].log.entries().iter().filter(|e| e.kind == log::ASSISTANT).count() == 2 + k);
        t.cancel();
        let text = "摘要😀".repeat(n);
        assert!(t.compact("只留接口"));
        t.wait(At::Waiting);
        t.gate.give(k, summary(&text));
        t.rest();
        // 不算每次请求都有的（系统提示、工具说明）。
        let long = |lines: &[String]| {
            let path = t.r.dir.join("front.jsonl");
            std::fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
            body(&Log::open(&path, &mut meter()).unwrap()).len() as f64
        };
        let lines = t.r.log_lines(t.s);
        let (none, was, now) = (long(&[]), long(&lines[..lines.len() - 1]), long(&lines));
        let get = |key| field(lines.last().unwrap(), &[key]).parse::<f64>().unwrap();
        let want = get("before") * (now - none) / (was - none);
        assert!((get("after") - want).abs() < want * 0.05 + 100.0, "第 {k} 次：写的 {}，照请求体是 {want}", get("after"));
    }
}

/// `/compact` 等着的时候打断、`/stop`：不压了，日志里什么都不记，排着的话还给人。
#[test]
fn stopping_a_compaction_by_hand_leaves_nothing() {
    for (k, stop) in [false, true].into_iter().enumerate() {
        let mut t = reach(&format!("f-m{k}"), At::None);
        t.cancel();
        let before = t.r.log_lines(t.s);
        assert!(t.compact("只留接口"));
        t.wait(At::Waiting);
        t.r.core.prompt(t.s, "等的时候说的😀", &mut t.r.lp);
        t.r.seen.clear();
        if stop {
            assert!(t.r.core.stop(t.s, &mut t.r.lp));
        } else {
            t.r.core.cancel(t.s, &mut t.r.lp);
        }
        t.rest();
        assert_eq!((t.at(), t.r.core.take_back(t.s).flat().as_str(), t.r.seen.as_slice()), (At::None, "等的时候说的😀", &["0 end Cancelled -".to_string()][..]));
        t.gate.give(0, summary("来晚了😀"));
        t.r.idle_for(50);
        assert_eq!(t.r.log_lines(t.s), before);
    }
}

// —— 摘要怎么挑、怎么抄 ——

/// 挑出摘要：没有 `<summary>` 的不算。
fn extract(text: &str) -> Option<String> {
    let text = match text.split_once("<analysis>") {
        None => text.to_owned(),
        Some((a, rest)) => format!("{a}{}", rest.split_once("</analysis>").map_or_else(|| rest.rfind("<summary>").map_or("", |at| &rest[at..]), |x| x.1)),
    };
    let rest = text.split_once("<summary>")?.1;
    let one = rest.rsplit_once("</summary>").map_or(rest, |x| x.0).trim();
    (!one.is_empty()).then(|| one.to_owned())
}

fn pick(dir: &std::path::Path, text: &str, n: usize) -> Option<String> {
    let mut p = Pick::new(Out::new(fsx::nameless(dir).unwrap()).unwrap());
    let mut rest = text;
    while !rest.is_empty() {
        let n = (n.min(rest.len())..).find(|&n| rest.is_char_boundary(n)).unwrap();
        p.feed(&rest[..n]);
        rest = &rest[n..];
    }
    p.done().then(|| {
        let mut b = vec![0; (p.to - p.from) as usize];
        p.out.read_at(&mut b, p.from).unwrap();
        let mut out = String::new();
        json::unescape(core::str::from_utf8(&b).unwrap(), &mut out);
        out
    })
}

/// 摘要写到一半盘满了：不算写成。
#[test]
fn a_summary_that_does_not_fit_on_the_disk_is_not_there() {
    let _r = rig("fold-full", &serve(|_, _| Canned::whole(Vec::new())), false);
    let mut p = Pick::new(Out::new(fsx::nameless(&test_dir("fold-full-at")).unwrap()).unwrap());
    p.feed(&format!("<summary>{}", "字😀".repeat(1000)));
    disk::wait();
    disk::tests::spoil(&p.out);
    p.feed(&"字😀".repeat(1000));
    disk::wait();
    p.feed("最后几个字</summary>");
    assert!(!p.done());
}

#[test]
fn the_summary_is_picked_out_of_the_reply_as_it_comes() {
    let dir = test_dir("fold-pick");
    let cases = [
        "<analysis>先想 Now writing the <summary>.</analysis>\n<summary>\n做了 A。</summary>",
        "<analysis>没写完",
        "<analysis>没收尾，提到 <summary> 又提到\n<summary>\n 正文😀 \n</summary> 后面的",
        "只有字",
        "<summary>  \n\t </summary>",
        "<summary>没收尾，结尾是表情😀\n ",
        "<summary>里面有 </summary> 和 <summary> 和 <b> a < b <\n</summary>\n再说一句",
        "<summary>\"引号\"、\\ 反斜杠\u{7}</summary",
        "<<summary>一</summary>",
    ];
    for text in cases {
        for n in [1, 2, 3, 5, 7, 11, 64, 4096] {
            assert_eq!(pick(&dir, text, n), extract(text), "{text:?} {n}");
        }
    }
    // 随便拼：标签、半个标签、空白、中文、长的一段。
    let mut dice = log::tests::dice(std::env::var("YUJIAN_TEST_SEED").map_or(3, |s| s.parse().unwrap()));
    let long = "长的一段，\"引号\"😀\n".repeat(200);
    let parts = ["<summary>", "</summary>", "</analysis>", "<", "</", "<sum", "  \n", "字", "😀", "a>", &long];
    for _ in 0..300 {
        let mut text = String::from(["", "想", "<analysis>", "<analysis>想"][dice(4)]);
        (0..dice(12)).for_each(|_| text.push_str(parts[dice(parts.len())]));
        // 草稿以外的 `</analysis>` 原样留着，两边一样。
        let n = 1 + dice(40);
        assert_eq!(pick(&dir, &text, n), extract(&text), "{text:?} {n}");
    }
}

/// 很长的摘要一块一块地抄：排着的从来不超过一块，抄完一个字不差；硬盘停住了就停在那里等，打断也等一行写完。
#[test]
fn a_long_summary_is_copied_block_by_block() {
    let text = "很长的一份摘要，\"引号\"😀\n".repeat(1500);
    for esc in [false, true] {
        let mut t = reach("f-long", At::Waiting);
        let s = t.s;
        t.gate.give(0, summary(&text));
        // 每办完一段接一段：盘不动，后面的就不排。
        let stuck = t.copying();
        if esc {
            t.r.core.cancel(s, &mut t.r.lp);
        }
        let until = fmt::mono_ms() + 30;
        t.r.lp.timer(30, TICK);
        t.r.spin(|_, _| fmt::mono_ms() >= until);
        let mut stuck = Some(stuck);
        while matches!(t.r.core.sessions[0].st, St::Copy(_)) {
            let n = disk::tests::queued(&t.r.core.sessions[0].log.out());
            assert!(n <= 4096, "{n}");
            drop(stuck.take());
            t.r.round();
        }
        assert!(stuck.is_none(), "没有停在抄的一半");
        if esc {
            t.r.spin(|core, _| !core.busy(s));
            disk::wait();
            assert_eq!(kinds(&t.r.log_lines(s)).split_off(10), ["compact", "end"]);
        } else {
            t.finish();
        }
        assert_eq!(field(&t.folds()[0], &["summary"]), text.trim());
        assert!(t.folds()[0].ends_with('}') && json::valid(&t.folds()[0]));
        t.r.same_reopened(s);
    }
}

/// 抄到一半写不进盘、摘要读不回来：报出来，和没压过一样。
#[test]
fn a_summary_that_could_not_be_copied_never_happened() {
    for k in 0..3 {
        let mut t = reach(&format!("f-bad{k}"), At::Waiting);
        let before = t.r.log_lines(t.s);
        t.gate.give(0, summary(&"摘要😀".repeat(6000)));
        let (path, mut stuck) = (t.r.log_path(t.s), Some(t.copying()));
        if k == 2 {
            // 抄了几块以后。机器忙的时候可能一口气抄完了，那就没有这一种。
            drop(stuck.take());
            (0..4).for_each(|_| t.r.round());
        }
        let St::Copy(c) = &t.r.core.sessions[0].st else { continue };
        match k {
            1 => disk::tests::spoil(c.text.as_ref().unwrap()),
            _ => disk::tests::only_read(&t.r.core.sessions[0].log.out(), &path, true),
        }
        drop(stuck.take());
        t.r.spin(|_, seen| seen.iter().any(|l| l.contains(NO_LOG)));
        assert_eq!(t.r.seen.iter().filter(|l| l.contains(NO_LOG)).count(), 1, "{:?}", t.r.seen);
        if k != 1 {
            disk::tests::only_read(&t.r.core.sessions[0].log.out(), &path, false);
        }
        t.r.idle_for(30);
        assert!(k != 1 || t.folds().is_empty(), "写坏了的一行不算");
        t.s = t.r.reopen(t.s);
        assert_eq!(t.r.log_lines(t.s)[..before.len()], before[..]);
        assert_eq!(t.folds().len(), 0, "{k}");
    }
}

// —— 不是人说的话 ——

/// 定时到点、循环的一次、后台命令的回报（没成功的）、别的会话来的信、子代理的报告。
#[derive(Clone, Copy, PartialEq, Debug)]
enum By {
    Wake,
    Loop,
    Report,
    Letter,
    Agent,
}

const BY: [By; 5] = [By::Wake, By::Loop, By::Report, By::Letter, By::Agent];

impl By {
    /// 这就来一条，里面写着 `text`；还没有交出去。
    fn come(self, t: &mut Two, text: &str) {
        if self == By::Report {
            spawn(&mut t.r, t.s, &format!("echo '{text}'; exit 3"));
            return t.r.spin(|core, _| core.jobs.is_empty());
        }
        if self == By::Letter {
            return t.r.letter(t.s, text);
        }
        if self == By::Agent {
            return t.r.worked(t.s, text);
        }
        let pace = if self == By::Wake { Pace::Once } else { Pace::Every(9_999_999) };
        t.r.core.sessions[0].wake = Some(Wake { id: 1, given: 0, at: 0, prompt: text.into(), pace, why: String::new() });
        t.r.core.on_event(Event { token: K_WAKE | t.s.0 }, &mut t.r.lp, &mut |_, _| {});
        // 只要这一次：它不是照日志里的哪一行约的。
        t.r.core.sessions[0].wake = None;
        t.r.lp.timer_del(K_WAKE | t.s.0);
    }

    /// 说完了、压过以后还留着原文。
    fn stays(self) -> bool {
        matches!(self, By::Letter | By::Agent)
    }

    /// 写着 `text` 的一条是日志第 `row` 行，在清单里的样子：没说完的那一轮里的、说完了的。信和人说的话一样，一直留原文；子代理的报告也是，
    /// 里面是它做出来的东西。
    fn listed(self, row: usize, text: &str) -> [String; 2] {
        let (line, whole) = (|said: &str| format!("#{} {said}\n", row + 1), |block: String| format!("#{} user\n{block}", row + 1));
        match self {
            By::Report => [(); 2].map(|_| line("跑一下😀 (exited, exit status 3)")),
            By::Letter => [(); 2].map(|_| whole(wrapped("bbccddee", text))),
            By::Agent => [(); 2].map(|_| whole(format!("<subagent-report job=\"j7\" title=\"甲\" reason=\"done\">\n{text}\n</subagent-report>\n"))),
            _ => [whole(task("t1", text)), line("scheduled-task t1")],
        }
    }
}

impl Two {
    /// 日志里写着 `text` 的，是人那一边的第几行。只该有一行。
    fn row_of(&self, text: &str) -> usize {
        let rows: Vec<usize> = self.r.log_lines(self.s).iter().enumerate().filter(|(_, l)| l.starts_with(r#"{"k":"user""#) && l.contains(text)).map(|x| x.0).collect();
        assert_eq!(rows.len(), 1, "{text} {:#?}", self.r.log_lines(self.s));
        rows[0]
    }
}

/// 摘要在写、写好了还没换上、停下来等它的时候来了的：不丢、不重，先后照来的先后。换上以后的请求里各有一份。
#[test]
fn what_comes_by_itself_while_a_summary_is_written_is_handed_over_once() {
    for from in [At::Writing, At::Ready, At::Waiting] {
        for [first, then] in [[By::Wake, By::Report], [By::Loop, By::Report], [By::Wake, By::Letter], [By::Letter, By::Report], [By::Wake, By::Agent]] {
            let mut t = reach(&format!("f-by-{from:?}-{first:?}-{then:?}"), from);
            first.come(&mut t, "先来的，结尾是表情😀");
            then.come(&mut t, "后来的</command-ended>，结尾是中文");
            assert_eq!(t.at(), from, "它们不打断摘要");
            t.first(from);
            t.finish();
            t.r.settle(t.s);
            t.swapped(FIRST);
            let (a, b) = (t.row_of("先来的"), t.row_of("后来的"));
            assert!(a < b, "{from:?} {first:?} {a} {b}");
            let last = t.sent().0.pop().unwrap();
            assert_eq!(["先来的", "后来的"].map(|x| last.matches(x).count()), [1, 1], "{last}");
            // 说完了再压一次：各剩一行，来处、失败了都看得出；信、子代理的报告留原文。
            opt::TAIL_TOKENS.set(0);
            assert!(t.compact(""));
            t.say("接着说");
            let past = t.past();
            assert!(past.contains(&first.listed(a, "先来的，结尾是表情😀")[1]) && past.contains(&then.listed(b, "后来的</command-ended>，结尾是中文")[1]), "{past}");
            assert_eq!([past.contains("先来的"), past.contains("后来的"), past.contains(FIRST)], [first.stays(), then.stays(), false], "{past}");
            t.r.same_reopened(t.s);
        }
    }
}

/// 自己开的一轮干活干到了线，和人开的一样：摘要从说完的那几轮后面讲起，要做什么留原文（回报的正文在日志里，只留一行）；说完以后它也是说完的
/// 一轮，摘要不再带着，只有信、子代理的报告还留原文。
#[test]
fn a_turn_that_opened_by_itself_is_compacted_like_any_other() {
    for by in BY {
        let mut t = reach_by(&format!("f-open-{by:?}"), At::Ready, 6, usize::MAX, |t| by.come(t, "第二句😀"));
        assert!(last_message(&t.sent().1[0]).1.contains("第二句😀") || t.sent().1[0].contains("第二句😀"));
        t.untouched();
        let open = t.row_of("第二句");
        t.finish();
        t.swapped(FIRST);
        assert_eq!(t.r.core.log(t.s).entries()[open - 1].kind, log::END, "它开的一轮");
        let (past, [open, brief]) = (t.past(), by.listed(open, "第二句😀"));
        assert!(past.contains(&open), "{by:?} {past}");
        assert!(past.contains("第一轮说完了"), "{past}");
        // 那一轮说完了，这一份也一个字节不变。
        t.r.talk(t.s, "又问");
        assert_eq!(t.past(), past, "{by:?}");
        opt::TAIL_TOKENS.set(0);
        assert!(t.compact(""));
        t.rest();
        assert_eq!((t.folds().len(), field(&t.folds()[1], &["early"]), t.sent().1.len()), (2, "0".into(), 1));
        t.r.talk(t.s, "接着说");
        assert!(t.uses("第一轮说完了") && t.uses(&brief) && !t.uses(FIRST) && t.uses("第二句") == by.stays(), "{by:?} {}", t.past());
        t.r.same_reopened(t.s);
    }
}

/// 后台正在合最早几轮的时候来了的：不等它，这就开一轮；合好了照样用得上。
#[test]
fn what_comes_by_itself_does_not_wait_for_a_merge() {
    for by in BY {
        let mut t = long_past(&format!("f-merge-{by:?}"), 5, calm_after(3));
        t.say("接着干");
        t.asked(true, 1);
        let n = t.r.ends(t.s);
        by.come(&mut t, "自己来的😀");
        t.r.settle(t.s);
        assert_eq!((t.at(), t.r.ends(t.s) > n), (At::Writing, true), "{by:?}");
        t.row_of("自己来的");
        assert!(t.sent().0.last().unwrap().contains("自己来的"));
        t.gate.give(0, summary(FIRST));
        t.wait(At::Ready);
        ["又一句，说完过线", "压", "再说"].iter().for_each(|x| t.say(x));
        assert_eq!((t.parts()[2] != "0", t.sizes().1, t.earlies().len()), (true, 1, 1), "{by:?}");
        assert!(t.past().contains(FIRST) && t.past().contains("自己来的") == by.stays(), "{}", t.past());
        t.r.same_reopened(t.s);
    }
}

/// 停下来：排着的循环的一次不交了，信留着；不为它开回合，跟着人的下一句一起去。
#[test]
fn stopping_keeps_the_messages_waiting() {
    for to in [At::None, At::Writing, At::Ready, At::Waiting] {
        let mut t = reach(&format!("f-stop-{to:?}"), to);
        By::Letter.come(&mut t, "来信，结尾是表情😀");
        By::Loop.come(&mut t, "循环的一次");
        assert!(t.r.core.stop(t.s, &mut t.r.lp));
        t.rest();
        t.r.idle_for(50);
        assert_eq!((t.r.core.busy(t.s), t.r.core.sessions[0].notes.iter().filter(|n| n.peer()).count()), (false, 1), "{to:?}");
        (0..6).for_each(|k| t.gate.give(k, summary(FIRST)));
        t.gate.rest.store(true, Ordering::Relaxed);
        t.go();
        t.r.talk(t.s, "人说的");
        let last = t.sent().0.pop().unwrap();
        assert_eq!(["来信", "循环的一次", "人说的"].map(|x| last.matches(x).count()), [1, 0, 1], "{to:?} {last}");
        t.row_of("来信");
        t.r.same_reopened(t.s);
    }
}

/// 信落在一轮的中间，这一轮又压过：撤回这一轮，压缩和信一起撤，信还在；再说一句只给一遍，重开过也一样。重做也还给一遍。
#[test]
fn a_message_in_a_compacted_turn_taken_back_is_given_again() {
    for reopen in [false, true] {
        let mut t = reach(&format!("f-back-{reopen}"), At::Ready);
        By::Letter.come(&mut t, "来信，结尾是表情😀");
        t.finish();
        t.r.settle(t.s);
        t.swapped(FIRST);
        t.row_of("来信");
        let waiting = |t: &Two| t.r.core.sessions[t.s.0 as usize].notes.iter().filter(|n| n.peer()).count();
        assert_eq!(t.r.undo(t.s).as_deref(), Some("第二句😀"));
        assert_eq!((t.folds().len(), waiting(&t)), (0, 1));
        (0..6).for_each(|k| t.gate.give(k, summary("又一份摘要")));
        if reopen {
            t.s = t.r.reopen(t.s);
            t.r.idle_for(50);
            assert!(!t.r.core.busy(t.s), "不为它开回合");
        }
        t.r.talk(t.s, "又说");
        let last = |t: &Two| t.sent().0.pop().unwrap();
        assert_eq!((["来信", "又说", "第二句"].map(|x| last(&t).matches(x).count()), waiting(&t)), ([1, 1, 0], 0), "{}", last(&t));
        t.r.same_reopened(t.s);
        assert_eq!(t.r.undo(t.s).as_deref(), Some("又说"));
        assert_eq!(waiting(&t), 1);
        t.r.redo(t.s);
        assert_eq!((["来信", "又说"].map(|x| last(&t).matches(x).count()), waiting(&t)), ([1, 0], 0), "{}", last(&t));
    }
}

// —— 对方报太长 ——

/// 说完一轮，第二轮先跑一条输出很长的命令、一条短的；从第 4 次主请求起报 `bad` 次太长。
fn too_long(name: &str, bad: usize, said: &'static str) -> Two {
    too_long_at(name, bad, said, BIG, 2000)
}

/// 同上，长的那条命令是 `big`，报太长以前最后一次说的用量是 `used`。
fn too_long_at(name: &str, bad: usize, said: &'static str, big: &'static str, used: u64) -> Two {
    let mut t = two(name, move |n, _| Canned::whole(match n {
        0 | 2 => told(2000, call_reply(&[("big", "shell", &shell_args(big, ""))])),
        1 => told(2000, text_reply("第一轮说完了😀")),
        3 => told(used, call_reply(&[("small", "shell", &shell_args("echo 短的", ""))])),
        _ if n < 4 + bad => long(said),
        _ => told(5000, text_reply("都做完了😀")),
    }));
    opt::CONTEXT.set(0);
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t.r.core.prompt(t.s, "第二句😀", &mut t.r.lp);
    t
}

impl Two {
    fn summaries(&self) -> Vec<String> {
        self.folds().iter().map(|l| field(l, &["summary"])).collect()
    }

    fn sizes(&self) -> (usize, usize) {
        let (main, sum) = self.sent();
        (main.len(), sum.len())
    }

    /// 最近一次结束报的错。
    fn error(&self) -> String {
        self.r.seen.iter().rfind(|l| l.contains(" end ")).unwrap().split_once("EndTurn ").unwrap().1.to_owned()
    }
}

/// m1：说完的轮当场换成清单，马上再发：不算重试，不报错，日志里也没有这回事。对方写了窗口有多大的，这一次运行里照它算，比模型资料里写的
/// 小也照它。
#[test]
fn m1_too_long_swaps_the_finished_turns_and_sends_again() {
    for (k, (said, size, told)) in [(LONG, 0, 0), (LONG_39K, 39_000, 0), (LONG_39K, 39_000, 200_000)].into_iter().enumerate() {
        let mut t = too_long(&format!("f-m1-{k}"), 1, said);
        t.r.core.conf.route_mut().window = told;
        t.finish();
        t.swapped("");
        assert_eq!((t.sizes(), t.error().as_str(), t.r.core.window(t.s)), ((6, 0), "-", size));
        let e = t.r.core.log(t.s).entries();
        let (row, upto) = (e.iter().position(|e| e.kind == log::COMPACT).unwrap(), field(&t.folds()[0], &["upto"]).parse::<usize>().unwrap());
        assert_eq!((e[upto - 1].kind, e[row - 1].kind, e[row + 1].kind), (log::END, log::TOOL, log::ASSISTANT));
        assert!(!t.r.seen.iter().any(|l| l.contains("retry") || l.contains("太长")), "{:?}", t.r.seen);
        assert!(!t.r.log_lines(t.s).iter().any(|l| l.contains("太长") || l.contains("maximum")));
        assert_eq!(t.r.seen.iter().any(|l| l.contains("usage 5000/39000")), size > 0);
    }
}

/// 光换说完的轮，剩下的估着还过线的一半：报了太长的也先换了马上再发，够不够由对方说，不先为它写一份摘要。
#[test]
fn too_long_is_sent_again_before_any_summary_is_asked_for() {
    let mut t = too_long_at("f-long-half", 1, LONG_39K, BIG, 36_000);
    t.finish();
    t.swapped("");
    let row = &t.folds()[0];
    assert!(field(row, &["after"]).parse::<u64>().unwrap() > 39_000 * 80 / 100 / 2, "{row}");
    assert_eq!((t.sizes(), t.error().as_str()), ((6, 0), "-"));
}

/// 不知道窗口多大（或者配置写得太大），压完很快又太长：每一次都压了再发，这一轮做得完。
#[test]
fn too_long_again_and_again_is_compacted_every_time() {
    for window in [0, 200_000] {
        let mut t = two(&format!("f-long-again-{window}"), |n, _| Canned::whole(match n {
            _ if n < 12 && n % 3 == 2 => long(LONG),
            _ if n < 12 => told(OVER, call_reply(&[(&format!("c{n}"), "shell", &shell_args(BIG, ""))])),
            _ => told(5000, text_reply("都做完了😀")),
        }));
        opt::CONTEXT.set(window);
        (0..9).for_each(|n| t.gate.give(n, summary(&format!("摘要 {n}😀"))));
        t.r.core.prompt(t.s, "干一件很长的活", &mut t.r.lp);
        t.finish();
        assert_eq!((t.error().as_str(), t.folds().len(), t.sizes()), ("-", 4, (13, 4)));
    }
}

/// 报错里抄着对话里的一句「窗口只有这么大」：收下过比它还长的，不信，照不知道窗口多大的办。
#[test]
fn a_window_smaller_than_what_was_accepted_is_not_believed() {
    let mut t = two("f-echo", |n, _| Canned::whole(match n {
        0 => told(20_000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        1 => told(20_000, text_reply("第一轮说完了😀")),
        2 => long("invalid value; request: {… maximum context length is 8192 tokens😀"),
        _ => told(5000, text_reply("好😀")),
    }));
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
    t.finish();
    assert_eq!((t.r.core.window(t.s), t.folds().len(), t.sizes(), t.error().as_str()), (WINDOW as u64, 1, (4, 0), "-"));
}

/// 太长的可能是写着的最大输出：先压小了原样再发一次，不压缩，不算重试。报错里写着窗口、输入有多大的，照它算；什么都没有写的
/// 每次写四分之一，直到收下，以后一直这么写。照它算过还太长的、写到一条回答还太长的、报错里的输入自己就放不下的，不再压小。
#[test]
fn a_reply_limit_that_is_too_big_is_lowered_before_anything_is_compacted() {
    const FULL: u64 = 384_000;
    const VLLM: &str = "max_tokens is too large: 384000. This model's maximum context length is 32768 tokens and your request has 2768 input tokens";
    const SHORT: &str = "max_tokens is too large: 384000. This model's maximum context length is 32768 tokens";
    const NONE: &str = "input length and `max_tokens` exceed context limit";
    const INPUT: &str = "prompt is too long: 32000 tokens > 32768 maximum";
    for (k, (said, bad, want, then)) in [
        (VLLM, 1, &[32_768 - 2768 - 1638][..], 30_000),
        (SHORT, 1, &[32_768 - 1638], 30_000),
        (NONE, 1, &[96_000], 96_000),
        (NONE, 2, &[96_000, 24_000], 24_000),
        (VLLM, 9, &[32_768 - 2768 - 1638], 0),
        (NONE, 9, &[96_000, 24_000, 6000, 4096], 0),
        (INPUT, 9, &[], 0),
    ].into_iter().enumerate() {
        let mut t = two(&format!("f-most-{k}"), move |n, _| Canned::whole(if n < bad { long(said) } else { told(500, text_reply("好😀")) }));
        opt::CONTEXT.set(0);
        say_most(&mut t, FULL as u32);
        t.r.core.prompt(t.s, "你好", &mut t.r.lp);
        t.finish();
        let sent = limits(&t).0;
        // 估的那几十个 token 不定。
        assert!(sent.len() == want.len() + 1 && sent[0] == FULL && sent[1..].iter().zip(want).all(|(g, w)| (w - 200..=*w).contains(g)), "{said} {sent:?}");
        assert_eq!(t.folds().len(), 0);
        if then == 0 {
            assert_eq!(t.error(), format!("{:?}", format!("{TOO_LONG}HTTP 400: {said}")));
            continue;
        }
        assert_eq!(t.error(), "-");
        t.r.core.prompt(t.s, "再来", &mut t.r.lp);
        t.finish();
        let last = limits(&t).0[want.len() + 1];
        assert!(if said == NONE { last == then } else { (then..32_768 - 500 - 1638).contains(&last) }, "{said} {last}");
    }
}

/// 说到一半报太长的，压小了最大输出再发，同样让模型从那里接着说。
#[test]
fn a_reply_cut_before_the_limit_is_lowered_goes_on_from_there() {
    let mut t = two("f-most-half", |n, _| Canned::whole(match n {
        0 => sse(&[r#"{"choices":[{"delta":{"content":"说到一半😀"}}]}"#, r#"{"error":{"message":"超了","code":"context_length_exceeded"}}"#]),
        _ => told(500, text_reply("接着说完了😀")),
    }));
    say_most(&mut t, 384_000);
    t.r.core.prompt(t.s, "你好", &mut t.r.lp);
    t.finish();
    let (main, _) = t.sent();
    assert_eq!((main.len(), t.folds().len(), t.error().as_str()), (2, 0, "-"));
    assert_eq!(last_message(&main[1]), ("user".into(), prompt::REPLY_CUT.into()));
}

/// `compaction.spare_tokens` 写 0 的：一直说太长，每次再发都比上一次小，小到不能再小就停，不把同一个请求发了又发。
#[test]
fn the_same_limit_is_never_asked_for_twice() {
    for (window, said) in [(0, LONG), (WINDOW, LONG), (0, LONG_39K)] {
        let mut t = two(&format!("f-most-zero-{window}-{}", said.len()), move |n, _| Canned::whole(if n < 30 { long(said) } else { told(500, text_reply("好😀")) }));
        (opt::CONTEXT.set(window), opt::SPARE_TOKENS.set(0));
        say_most(&mut t, 384_000);
        t.r.core.prompt(t.s, "你好", &mut t.r.lp);
        t.finish();
        let sent = limits(&t).0;
        assert!(t.error().contains(TOO_LONG) && sent.windows(2).all(|w| w[1] > 0 && w[1] < w[0]), "{window} {said} {sent:?}");
    }
}

/// 人在会话里设过窗口的，压小照设的那个算起：照模型的算出来的比刚才写的还大，再发一次还是一样。
#[test]
fn a_reply_limit_is_lowered_from_the_window_set_by_hand() {
    let mut t = two("f-most-hand", |n, _| Canned::whole(if n < 1 { long("input length and `max_tokens` exceed context limit") } else { told(500, text_reply("好😀")) }));
    opt::CONTEXT.set(0);
    say_most(&mut t, 384_000);
    t.r.core.set_window(t.s, 100_000);
    t.r.core.prompt(t.s, "你好", &mut t.r.lp);
    t.finish();
    let sent = limits(&t).0;
    assert!(sent.len() == 2 && (90_000..100_000).contains(&sent[0]) && sent[1] == sent[0] / 4, "{sent:?}");
}

/// 压小了还太长的，是历史太长：压缩，压完照原来的写。
#[test]
fn a_history_that_is_too_long_is_compacted_after_lowering_did_not_help() {
    let mut t = two("f-most-both", |n, _| Canned::whole(match n {
        0 => told(20_000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        1 => told(20_000, text_reply("第一轮说完了😀")),
        2..=6 => long(LONG),
        _ => told(5000, text_reply("好😀")),
    }));
    opt::CONTEXT.set(0);
    say_most(&mut t, 384_000);
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
    t.finish();
    assert_eq!((limits(&t).0[2..].to_vec(), t.folds().len(), t.error().as_str()), (vec![384_000, 96_000, 24_000, 6000, 4096, 384_000], 1, "-"));
}

/// 不知道窗口多大、整段对话还没有平常留着的那么长，对方也说太长：留着的照现在的用量减，照样压得下去。
#[test]
fn too_long_with_an_unknown_window_keeps_less() {
    let mut t = too_long_at("f-long-less", 2, LONG, "printf '%0.s字' $(seq 6000)", 9000);
    t.gate.give(0, summary(FIRST));
    t.finish();
    assert_eq!((t.summaries(), t.sizes(), t.error().as_str()), (vec![String::new(), FIRST.into()], (7, 1), "-"));
}

/// m2：换了还太长：停下来等摘要，写好了换上再发。摘要没写成的再写，连着三次、或者它自己也报太长（只写一次），只留标题。
#[test]
fn m2_still_too_long_waits_for_a_summary() {
    for (k, (reply, tries, text)) in [(summary(FIRST), 1, FIRST), (text_reply(""), 3, ""), (long(LONG), 1, ""), (long(LONG_39K), 1, ""), (status(503, "x-should-retry: false\r\n", "别再来了😀"), 1, "")].into_iter().enumerate() {
        let mut t = too_long(&format!("f-m2-{k}"), 2, LONG);
        t.wait(At::Waiting);
        t.asked(true, 1);
        assert_eq!(t.summaries(), [""]);
        (0..tries).for_each(|n| t.gate.give(n, reply.clone()));
        t.finish();
        assert_eq!((t.summaries(), t.sizes(), t.error().as_str()), (vec![String::new(), text.into()], (7, tries), "-"), "{k}");
        assert!(t.uses(text));
        let left = |l: &String| field(l, &["upto"]).parse::<usize>().unwrap();
        assert!(left(&t.folds()[1]) > left(&t.folds()[0]));
    }
}

/// m3：都换掉了还是太长：不再试，说出来。没有什么可换的，当场说。下一句话不接着压。
#[test]
fn m3_when_nothing_helps_it_is_told() {
    for (k, said) in [LONG, LONG_39K].into_iter().enumerate() {
        let mut t = too_long(&format!("f-m3-{k}"), 99, said);
        (0..3).for_each(|n| t.gate.give(n, summary(FIRST)));
        t.finish();
        assert_eq!(t.error(), format!("{:?}", format!("{TOO_LONG}HTTP 400: {said}")));
        assert!(!t.r.core.sessions[0].over);
        assert_eq!((t.sizes(), t.summaries()), ((7, 1), vec![String::new(), FIRST.into()]), "{said}");
    }
    let mut t = two("f-m3-one", |n, _| Canned::whole(if n == 0 { long(LONG) } else { told(500, text_reply("好😀")) }));
    t.r.core.prompt(t.s, "只有一句", &mut t.r.lp);
    t.rest();
    assert_eq!((t.error(), t.sizes(), t.folds().len()), (format!("{:?}", format!("{TOO_LONG}HTTP 400: {LONG}")), (1, 0), 0));
    t.r.core.prompt(t.s, "再说一句", &mut t.r.lp);
    t.rest();
    assert_eq!((t.error().as_str(), t.sizes(), t.folds().len()), ("-", (2, 0), 0));
}

/// m4、m5：报太长的时候摘要正在写：等它；已经写好了：当场换上。都不另写一份。
#[test]
fn m4_m5_too_long_uses_the_summary_that_is_being_written() {
    for ready in [false, true] {
        let mut t = two(&format!("f-m4-{ready}"), |n, _| {
            if n == 3 {
                // 分成两段：后一段等放行。
                let whole = long(LONG);
                let (a, b) = whole.split_at(whole.len() - 9);
                return Canned { parts: vec![a.to_vec(), b.to_vec()], gap_ms: 0, hold: false };
            }
            Canned::whole(match n {
                0 => told(1000, text_reply("第一轮说完了😀")),
                1 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
                2 => told(OVER, call_reply(&[("small", "shell", &shell_args("echo 短的", ""))])),
                _ => told(5000, text_reply("都做完了😀")),
            })
        });
        t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
        t.r.pump(ended);
        t.r.core.prompt(t.s, "第二句😀", &mut t.r.lp);
        t.asked(false, 4);
        assert_eq!(t.at(), At::Writing);
        if ready {
            t.gate.give(0, summary(FIRST));
            t.wait(At::Ready);
        }
        t.gate.rest.store(true, Ordering::Relaxed);
        if !ready {
            t.wait(At::Waiting);
            t.gate.give(0, summary(FIRST));
        }
        t.finish();
        t.swapped(FIRST);
        assert_eq!((t.sizes(), t.error().as_str()), ((5, 1), "-"));
    }
}

/// 回答说到一半才报太长：说了的留着，压完让它接着说。
#[test]
fn too_long_in_the_middle_of_a_reply_goes_on_from_there() {
    let mut t = two("f-half", |n, _| Canned::whole(match n {
        0 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        1 => told(2000, text_reply("第一轮说完了😀")),
        2 => sse(&[r#"{"choices":[{"delta":{"content":"说到一半😀"}}]}"#, r#"{"error":{"message":"超了","code":"context_length_exceeded"}}"#]),
        _ => told(5000, text_reply("接着说完了😀")),
    }));
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
    t.finish();
    t.swapped("");
    let rows: Vec<u8> = t.r.core.log(t.s).entries().iter().skip(5).map(|e| e.kind).collect();
    assert_eq!(rows, [log::USER, log::ASSISTANT, log::USER, log::COMPACT, log::ASSISTANT, log::END]);
    assert_eq!(last_message(t.sent().0.last().unwrap()), ("user".into(), prompt::REPLY_CUT.into()));
}

/// 等摘要的时候打断：照打断收。以后的话照平常发，不因为这一次接着压。
#[test]
fn stopping_while_too_long_leaves_nothing_behind() {
    let mut t = too_long("f-long-stop", 2, LONG);
    t.wait(At::Waiting);
    t.cancel();
    assert_eq!((t.at(), field(t.r.log_lines(t.s).last().unwrap(), &["reason"]).as_str()), (At::Writing, "interrupted"));
    let n = t.sizes().0;
    t.r.core.prompt(t.s, "接着做", &mut t.r.lp);
    t.asked(false, n + 1);
    t.rest();
    assert_eq!((t.summaries(), t.error().as_str()), (vec![String::new()], "-"));
}

// —— 请求里写着最大输出的 ——

/// 各次请求里写的最大输出，写摘要的在后面；没有写的是 0。
fn limits(t: &Two) -> (Vec<u64>, Vec<u64>) {
    let of = |all: Vec<String>| all.iter().map(|b| field(b, &["max_tokens"]).parse().unwrap_or(0)).collect();
    let (main, sum) = t.sent();
    (of(main), of(sum))
}

/// 供应商要写最大输出，这个模型至多输出 `most`。
fn say_most(t: &mut Two, most: u32) {
    let route = t.r.core.conf.route_mut();
    route.model = "m".into();
    for (key, v) in [(".send_max_output", "true"), (".models.m.max_output", &most.to_string())] {
        route.set(false, key, v).unwrap();
    }
}

/// 窗口剩下的放得下整份的照写；放不下的压到剩下的，少算一点（用了多少有一截是估的）；至少写一条回答的。写摘要的请求一样。
#[test]
fn the_longest_reply_asked_for_fits_what_is_left() {
    let half = [38_000, 36_000, 9_000, 5_000, 4096];
    for (k, (most, margin, own, want)) in [
        (10_000, 13_000, WINDOW, [10_000, 10_000, 9_000, 5_000, 4096]),
        (10_000, 500, WINDOW, [10_000, 10_000, 10_000, 6_500, 4096]),
        (384_000, 13_000, WINDOW, half),
        (384_000, 13_000, 0, [384_000; 5]),
        (3000, 13_000, WINDOW, [3000; 5]),
        (0, 13_000, WINDOW, [0; 5]),
    ].into_iter().enumerate() {
        let mut t = two(&format!("f-limit{k}"), |n, _| Canned::whole(match n {
            0..4 => told([2000, 29_000, 33_000, 35_500][n], call_reply(&[(&format!("c{n}"), "shell", &shell_args("echo 短的", ""))])),
            _ => told(5000, text_reply("都做完了😀")),
        }));
        (opt::LINE.set(100), opt::CONTEXT.set(own), opt::MARGIN_TOKENS.set(margin));
        say_most(&mut t, most);
        t.r.core.prompt(t.s, "一句", &mut t.r.lp);
        t.rest();
        let got = limits(&t).0;
        // 上一条回答以后新写下的几行是估的，几十个 token。
        let near = |(g, w): (&u64, u64)| *g == w || w != 4096 && w < most as u64 && (w - 200..w).contains(g);
        assert!(got.len() == 5 && got.iter().zip(want).all(near), "{k} {got:?}");
    }
    let mut t = two("f-limit-sum", |n, _| Canned::whole(match n {
        0 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        1 => told(FULL, call_reply(&[("small", "shell", &shell_args("echo 短的", ""))])),
        _ => told(5000, text_reply("都做完了😀")),
    }));
    say_most(&mut t, 384_000);
    t.gate.give(0, summary(FIRST));
    t.r.core.prompt(t.s, "一句", &mut t.r.lp);
    t.rest();
    t.swapped(FIRST);
    assert_eq!(limits(&t).1, [4096]);
}

/// 不自动压的（`compaction.line` 写 0），连一条回答都放不下了：和对方报了太长一样，先换说完的轮再发，不去碰一次。没有可换的照发，由对方说。
#[test]
fn what_cannot_fit_is_made_smaller_before_it_is_sent() {
    for (used, folds) in [(35_000, 0), (36_000, 1)] {
        let mut t = two(&format!("f-cannot-{used}"), move |n, swapped| Canned::whole(match n {
            0 => told(1000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
            1 => told(23_000, text_reply("第一轮说完了😀")),
            2 => told(used, call_reply(&[("a", "shell", &shell_args("echo 短的", ""))])),
            _ => told(if swapped { 5000 } else { used }, text_reply("都做完了😀")),
        }));
        (opt::LINE.set(0), opt::TAIL_TOKENS.set(0));
        t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
        t.r.pump(ended);
        t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
        t.finish();
        assert_eq!((t.folds().len(), t.sizes(), t.error().as_str()), (folds, (4, 0), "-"), "{used}");
    }
    // 只有一句话、没有可压的，照发；发出去了就不再当它放不下，下一次请求不为它压。
    let mut t = two("f-cannot-one", |n, _| Canned::whole(told(500, if n == 0 { call_reply(&[("a", "shell", &shell_args("echo 短的", ""))]) } else { text_reply("好😀") })));
    (opt::LINE.set(0), opt::CONTEXT.set(1000));
    say_most(&mut t, 384_000);
    t.r.core.prompt(t.s, &"很长的一句😀".repeat(200), &mut t.r.lp);
    t.rest();
    assert_eq!((t.folds().len(), limits(&t).0[0], t.sizes(), t.error().as_str()), (0, 200, (2, 0), "-"));
}

// —— 压完很快又满 ——

/// 每条回答都带一大段输出，报的用量照 `used` 来；第 `last` 次说完。
fn busy_turn(name: &str, last: usize, used: impl Fn(usize) -> u64 + Send + Sync + 'static) -> Two {
    let mut t = two(name, move |n, _| Canned::whole(if n % (last + 1) == last {
        told(5000, text_reply("都做完了😀"))
    } else {
        told(used(n), call_reply(&[(&format!("c{n}"), "shell", &shell_args(BIG, ""))]))
    }));
    (0..30).for_each(|n| t.gate.give(n, summary(&format!("摘要 {n}😀"))));
    t.r.core.prompt(t.s, "干一件很长的活", &mut t.r.lp);
    t
}

/// 用量每一次都过线：每一条回答以后都压得动，就都压，不论几次；人压过、重开以后也一样。对方报太长的照样压了再发。
#[test]
fn compacting_again_and_again_never_stops() {
    let mut t = busy_turn("f-again", 12, |_| OVER);
    t.finish();
    let n = t.folds().len();
    assert!(n > 6 && t.sizes() == (13, n) && t.error() == "-", "{n} {:?} {}", t.sizes(), t.error());
    assert_eq!(t.r.core.clogged(t.s, OVER, WINDOW as u64), None);
    t.s = t.r.reopen(t.s);
    t.r.core.prompt(t.s, "再干一件", &mut t.r.lp);
    t.finish();
    assert!(t.folds().len() > n + 6 && t.error() == "-", "{} {}", t.folds().len(), t.error());
}

/// 本来就没有什么可压的：聊了几句（说过的话一直留原文），或者只有一点命令的输出。对方报太长的当场报错，不白压、不多发一次。
#[test]
fn a_short_session_that_is_too_long_is_reported_at_once() {
    for (k, sent) in [(0, 2), (1, 3)] {
        let mut t = two(&format!("f-short{k}"), move |n, _| Canned::whole(match n {
            0 if k == 0 => told(900, text_reply(&"说了一大段😀".repeat(500))),
            0 => told(900, call_reply(&[("c", "shell", &shell_args("printf '%0.s字' $(seq 300)", ""))])),
            1 if k == 1 => told(900, text_reply("好😀")),
            _ => long(LONG),
        }));
        t.say("第一句");
        t.say("第二句");
        assert!(t.error().contains(TOO_LONG), "{k} {}", t.error());
        assert_eq!((t.sizes(), t.folds().len()), ((sent, 0), 0), "{k}");
    }
}

/// 照请求体的长度报用量的假服务（四个字节一个 token），超了 `window` 就拒收。系统提示有 `fixed` 个 token；每条回答读 `par` 份各 `zi` 个字的，读完
/// `n` 条说完。`sums` 是摘要写不写得成。
fn honest(name: &str, size: (u32, usize), work: (usize, usize, usize), sums: bool) -> Two {
    honest_by(name, size, work, move |_| sums)
}

/// 同上，第几份摘要写不写得成由 `sums` 说。
fn honest_by(name: &str, (window, fixed): (u32, usize), (par, zi, n): (usize, usize, usize), sums: impl Fn(u32) -> bool + Send + Sync + 'static) -> Two {
    let (mains, asks) = (AtomicU32::new(0), AtomicU32::new(0));
    let fake = serve(move |req, _| Canned::whole({
        let body = String::from_utf8_lossy(req);
        let body = body.split_once("\r\n\r\n").map_or("", |b| b.1);
        let used = body.len() as u64 / 4;
        if used > window as u64 {
            long(LONG)
        } else if is_summary(body) {
            if sums(asks.fetch_add(1, Ordering::Relaxed)) { summary(&"做到哪了，读过哪些😀。".repeat(20)) } else { status(400, "", r#"{"error":{"message":"nope"}}"#) }
        } else {
            let k = mains.fetch_add(1, Ordering::Relaxed) as usize;
            let args = shell_args(&format!("printf '%0.s字' $(seq {zi})"), "");
            let ids: Vec<String> = (0..par).map(|p| format!("c{k}_{p}")).collect();
            let calls: Vec<_> = ids.iter().map(|id| (&**id, "shell", &*args)).collect();
            told(used, if k < n { call_reply(&calls) } else { text_reply("都做完了😀") })
        }
    }));
    let mut r = rig(name, &fake, false);
    (opt::CONTEXT.set(window), opt::LINE.set(80), opt::LEAST.set(20), opt::SPARE_TOKENS.set(4096));
    r.core.conf.system = "规矩".repeat(fixed * 2 / 3).into();
    let s = r.new_session();
    let mut t = Two { r, s, fake, gate: Arc::default() };
    t.r.core.prompt(s, "把这些日志都读一遍", &mut t.r.lp);
    t.finish();
    t
}

/// 一轮里连着到线十几次，也做得完；摘要一份都写不成的，只留标题，也做得完。
#[test]
fn a_turn_that_fills_the_window_again_and_again_is_finished() {
    for (k, (par, sums)) in [(1, true), (4, true), (4, false)].into_iter().enumerate() {
        let t = honest(&format!("f-honest-{k}"), (20_000, 0), (par, 6000 / par, 50), sums);
        let (n, (mains, asked)) = (t.folds().len(), t.sizes());
        assert!(n >= 12 && t.error() == "-" && mains < 51 + 3, "{k}：压了 {n} 次，发了 {mains} 次，{}", t.error());
        assert!(asked <= if sums { n } else { n + opt::TRIES.get() as usize - 1 }, "{k}：{asked}");
    }
}

/// 系统提示和工具说明占去大半窗口，压完还在线上：不会每一次请求都压、都请模型写摘要；对方报太长的，压了照样做得完。
#[test]
fn what_cannot_be_made_smaller_is_not_compacted_at_every_request() {
    for (k, (fixed, sums)) in [(40, true), (40, false), (60, true), (60, false), (70, true), (70, false), (78, true), (78, false), (85, true), (85, false), (90, true), (90, false), (94, true), (94, false)].into_iter().enumerate() {
        let t = honest(&format!("f-fixed-{k}"), (40_000, 400 * fixed - 2500), (1, 1200, 60), sums);
        let (n, (mains, asked)) = (t.folds().len(), t.sizes());
        assert_eq!(t.error(), "-", "{fixed} {sums}");
        // 四条回答才压得上一次；对方拒收的，压了只再发一次。
        assert!((3..=61 / 4).contains(&n) && mains <= 61 + n && asked <= if sums { n } else { n + opt::TRIES.get() as usize - 1 }, "{fixed} {sums}：压了 {n} 次，发了 {mains} 次，请模型写了 {asked} 次");
    }
}

/// 能换掉的不到窗口的百分之几（`compaction.summary_least`）：不请模型写摘要，一样做得完。对方已经报太长的，光换标题；窗口大、用量过了线的，攒够了才写一份。写 0 的
/// 没有这个下限。
#[test]
fn a_summary_that_saves_too_little_is_not_written() {
    for (k, (window, fixed, zi, n, least)) in [(128_000, 96, 2500, 40, 5), (400_000, 80, 8000, 40, 12)].into_iter().enumerate() {
        let [none, all] = [least, 0].map(|worth| {
            opt::WORTH.set(worth);
            let t = honest(&format!("f-worth-{k}-{worth}"), (window, window as usize / 100 * fixed - 2500), (1, zi, n), true);
            assert_eq!(t.error(), "-", "{k} {worth}");
            (t.folds().len(), t.sizes())
        });
        println!("{k}：{least}% {none:?}，不限 {all:?}");
        assert!(all.1.1 >= 5 && none.1.1 <= if k == 0 { 0 } else { all.1.1 / 2 } && none.1.0 <= all.1.0 + 2, "{k}：{none:?} {all:?}");
    }
}

/// 人自己输入 `/compact`、附了要求的，不受那个下限管，照写。上一轮停在太长上的见
/// [`too_long_goes_on_to_a_summary_when_the_swap_saves_nothing`]。
#[test]
fn a_summary_a_person_asks_for_is_always_written() {
    let mut t = done_turn("f-worth-hand");
    opt::WORTH.set(100);
    t.gate.give(0, summary(FIRST));
    assert!(t.compact("留着编号😀"));
    t.rest();
    assert_eq!((t.summaries(), t.folds().len(), t.sizes().1), (vec![FIRST.to_owned()], 1, 1));
}

/// 摘要一直写不成、只换了标题的，以后每次只再试一份；写成过一次，又照平常试三份。状态行不会一直说没有写成。换了模型、人输入 `/compact` 的也照平常试。
#[test]
fn after_giving_up_on_summaries_one_is_tried_at_a_time() {
    // 三份、一份、写成的一份、三份，以后每次一份。
    let mut t = honest_by("f-dud", (20_000, 0), (4, 1500, 50), |k| k == 4);
    let (n, asked) = (t.folds().len(), t.sizes().1);
    let wrote: Vec<bool> = t.folds().iter().map(|f| !field(f, &["summary"]).is_empty()).collect();
    assert!(n >= 6 && t.error() == "-" && wrote.iter().enumerate().all(|(k, &w)| w == (k == 2)), "{wrote:?} {}", t.error());
    assert_eq!(asked, n + 4);
    let i = t.s.0 as usize;
    assert!(t.r.core.sessions[i].dud);
    assert_eq!(t.r.core.clogged(t.s, 19_000, 20_000), None);
    assert!(t.compact("留着编号😀"));
    t.rest();
    assert_eq!(t.sizes().1, asked + 3);
    t.switch(("乙", 0));
    assert!(!t.r.core.sessions[i].dud);
}

// —— 合最早的几轮 ——

/// 说完 `turns` 轮，每一轮的回答约 9 kB（清单里留原文），第一轮另跑一条输出很长的命令；最后一轮说完过了线。以后的主请求照 `then` 答（从 0 数）。
/// 窗口的两成是 32 kB，一成是 16 kB：五轮的清单约 46 kB，合到第四轮为止。
fn long_past(name: &str, turns: usize, then: impl Fn(usize) -> Vec<u8> + Send + Sync + 'static) -> Two {
    let mut t = two(name, move |n, _| {
        Canned::whole(match n {
            0 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
            _ if n <= turns => told(if n == turns { OVER } else { 3000 }, text_reply(&format!("第{n}轮的结论😀。").repeat(400))),
            _ => then(n - turns - 1),
        })
    });
    (opt::TAIL_TOKENS.set(0), opt::HISTORY.set(20));
    (1..=turns).for_each(|k| t.say(&format!("第 {k} 句")));
    t
}

/// 五轮以后每次都答「好」，第 `over` 次的用量过线。
fn calm_after(over: usize) -> impl Fn(usize) -> Vec<u8> + Send + Sync + 'static {
    move |n| told(if n == over { OVER } else { 5000 }, text_reply("好😀"))
}

impl Two {
    fn say(&mut self, text: &str) {
        self.r.core.prompt(self.s, text, &mut self.r.lp);
        self.rest();
    }

    /// 合成的摘要：各在第几行（从 1 数）、讲到第几行、写着什么。
    fn earlies(&self) -> Vec<(usize, String, String)> {
        let rows = self.r.log_lines(self.s).into_iter().enumerate().filter(|(_, l)| l.starts_with(r#"{"k":"early","#));
        rows.map(|(i, l)| (i + 1, field(&l, &["upto"]), field(&l, &["summary"]))).collect()
    }

    /// 最后一次压缩那一行里的清单从第几行起、自己的摘要、合成的摘要在第几行。
    fn parts(&self) -> [String; 3] {
        let row = self.folds().pop().unwrap();
        ["list", "early", "merged"].map(|k| field(&row, &[k]))
    }

    /// 最后一次主请求的检查点。
    fn past(&self) -> String {
        field(self.sent().0.last().unwrap(), &["messages", "0", "content"])
    }

    /// 退出以前等到没有要等的为止。
    fn linger(&mut self) {
        let t0 = fmt::mono_ms();
        while self.r.core.linger(self.s, &mut self.r.lp) {
            assert!(fmt::mono_ms() - t0 < 60_000, "一直在等");
            self.r.idle_for(5);
        }
        disk::wait();
    }

    /// 后台的那一份有结果了。
    fn heard(&mut self) {
        self.r.spin(|core, _| core.sessions[0].gist.as_ref().is_none_or(|g| g.ask.is_none()));
    }
}

const MERGED: &str = "<history>\n#1-14 summary\n第一份摘要😀\n#15 user\n第 5 句\n";

/// n1：压完以后历史还超过窗口的两成：请求照发，后台把最早的几轮合成一份摘要，单独记一行。现在的检查点一个字不变，下一次压缩才用上；中间重开过
/// 的也用得上，不再写一份。
#[test]
fn n1_the_earliest_turns_are_merged_for_the_next_compaction() {
    for again in [false, true] {
        let mut t = long_past(&format!("f-n1-{again}"), 5, calm_after(3));
        t.say("接着干");
        t.asked(true, 1); // 主请求发完了它才开始，可能还在路上；下面几处一样
        assert_eq!((t.summaries(), t.at(), t.sizes()), (vec![String::new()], At::Writing, (7, 1)));
        let ask = t.sent().1.remove(0);
        let from = field(&ask, &["messages", "0", "content"]);
        assert!(["第1轮的结论", "第4轮的结论"].iter().all(|x| from.contains(x)) && !ask.contains("第5轮的结论") && !ask.contains("接着干"), "{from}");
        assert!(last_message(&ask).1.contains("\nAdditional Instructions:\nKeep the <summary> block within 1000 tokens.\n"), "{:?}", last_message(&ask));
        t.gate.give(0, summary(FIRST));
        t.wait(At::Ready);
        let past = t.past();
        t.say("再说一句");
        assert_eq!((t.earlies(), t.past()), (vec![(23, "14".into(), FIRST.into())], past));
        if again {
            t.s = t.r.reopen(t.s);
            t.r.spin(|core, _| !core.loading(SessionId(0)));
        }
        ["又一句", "再一句，说完过线", "压"].iter().for_each(|x| t.say(x));
        assert_eq!((t.parts(), t.sizes(), t.earlies().len()), (["15", "0", "23"].map(String::from), (11, 1), 1));
        assert!(t.past().contains(MERGED) && !t.past().contains("第4轮的结论") && t.past().contains("第5轮的结论"), "{}", t.past());
        t.r.same_reopened(t.s);
    }
}

/// 不合的几种：没有超过两成、写了 0、不知道窗口多大、关掉了自动压缩、没有说完的一轮再长也不合。
#[test]
fn n2_nothing_is_merged_when_there_is_no_need() {
    for (k, (turns, history, line, window)) in [(3, 20, 80, WINDOW), (5, 0, 80, WINDOW), (5, 30, 80, WINDOW), (5, 20, 0, WINDOW), (5, 20, 80, 0)].into_iter().enumerate() {
        let mut t = long_past(&format!("f-n2-{k}"), turns, calm_after(99));
        (opt::HISTORY.set(history), opt::LINE.set(line), opt::CONTEXT.set(window));
        assert!(t.compact(""));
        t.rest();
        (0..2).for_each(|_| t.say("接着干"));
        assert_eq!((t.folds().len(), t.at(), t.sizes().1, t.earlies().len()), (1, At::None, 0, 0), "{k}");
    }
    let mut t = two("f-n2-one", |n, _| match n {
        0 | 1 => stalled(&[&format!(r#"{{"choices":[{{"delta":{{"content":{}}}}}]}}"#, quote(&"没有说完的😀。".repeat(3000)))]),
        2 => Canned::whole(told(5000, call_reply(&[("a", "shell", &shell_args("echo 短的", ""))]))),
        _ => Canned::whole(told(5000, text_reply("好😀"))),
    });
    (opt::TAIL_TOKENS.set(0), opt::HISTORY.set(20));
    for n in 1..=2 {
        t.r.core.prompt(t.s, "没有说完", &mut t.r.lp);
        t.asked(false, n);
        t.r.spin(|_, seen| seen.last().is_some_and(|l| l.starts_with("0 text ")));
        t.cancel();
    }
    assert!(t.compact("只留接口"));
    t.gate.give(0, summary(FIRST));
    t.rest();
    t.say("接着干");
    assert!(t.past().contains("没有说完的"), "{}", t.past());
    assert_eq!((t.folds().len(), t.at(), t.sizes().1, t.earlies().len()), (1, At::None, 1, 0));
}

/// n3：没写成（没有内容、断开了、它自己也太长、写得比那几轮还长）：照原样用，不再试，也不算到别的摘要头上；下一次压缩以后再写。
#[test]
fn n3_a_merge_that_failed_is_tried_again_after_the_next_compaction() {
    for (k, reply) in [text_reply(""), REFUSED.to_vec(), long(LONG), summary(&"比原来还长😀".repeat(2500))].into_iter().enumerate() {
        let mut t = long_past(&format!("f-n3-{k}"), 5, calm_after(2));
        t.gate.give(0, reply);
        t.say("接着干");
        t.heard();
        (0..2).for_each(|_| t.say("又一句"));
        assert_eq!((t.at(), t.sizes(), t.earlies().len(), t.r.core.sessions[0].flops), (At::None, (9, 1), 0, 0), "{k}");
        t.gate.give(1, summary(FIRST));
        t.say("压");
        t.asked(true, 2);
        assert_eq!((t.parts(), t.sizes().1), (["1", "0", "0"].map(String::from), 2));
        t.heard();
        t.say("再说一句");
        assert_eq!(t.earlies().len(), 1);
    }
}

/// 历史有多长不算没说完那一轮自己的摘要：它再长，前面没有几轮，也没有可合的。
#[test]
fn a_long_summary_of_the_running_turn_is_not_history() {
    let mut t = too_long("f-own", 2, LONG_39K);
    opt::HISTORY.set(20);
    t.gate.give(0, summary(&"自己的一份很长😀。".repeat(1500)));
    t.finish();
    assert_eq!((t.folds().len(), t.at(), t.sizes().1, t.error().as_str()), (2, At::None, 1, "-"));
    assert!(t.past().len() as u64 > 39_000 * 4 / 5, "{}", t.past().len());
}

/// 第一轮只有一句话，后面读了很多、没说完就停下了：换成标题反而更长，不写。人要的那次说没有可压缩的，这时说过的话照常说，历史一个字不变；
/// 再要一次，当场就说。没说完的那一轮大到值得写摘要的，写了再换。
#[test]
fn a_swap_that_saves_nothing_is_not_made() {
    for (k, (used, big)) in [(9000, "seq 3000"), (9000, "seq 3000"), (9000, BIG)].into_iter().enumerate() {
        let mut t = two(&format!("f-flat-{k}"), move |n, _| match n {
            0 => Canned::whole(told(700, text_reply("好"))),
            1 => Canned::whole(told(used, call_reply(&[("big", "shell", &shell_args(big, "")), ("small", "shell", &shell_args("echo 短的", ""))]))),
            2 => stalled(&[r#"{"choices":[{"delta":{"content":"说到一半😀"}}]}"#]),
            _ => Canned::whole(told(14_000, text_reply("石榴 7"))),
        });
        opt::TAIL_TOKENS.set(0);
        t.r.core.prompt(t.s, "记住暗号「石榴 7」，只回答：好", &mut t.r.lp);
        t.r.pump(ended);
        t.r.core.prompt(t.s, "读两个文件", &mut t.r.lp);
        t.r.spin(|_, seen| seen.last().is_some_and(|l| l.starts_with("0 text \"说到")));
        t.cancel();
        let before = t.r.log_lines(t.s);
        assert!(t.compact(""));
        if k == 2 {
            t.gate.give(0, summary(FIRST));
            t.rest();
            assert_eq!(t.summaries(), [FIRST]);
            assert!(!t.r.seen.iter().any(|l| l.contains(NO_FOLD)), "{:?}", t.r.seen);
            continue;
        }
        if k == 0 {
            t.r.core.prompt(t.s, "暗号是什么？", &mut t.r.lp);
        }
        t.rest();
        assert_eq!(t.r.seen.iter().filter(|l| l.contains(NO_FOLD)).count(), 1, "{:?}", t.r.seen);
        let after = t.r.log_lines(t.s);
        assert_eq!((t.folds().len(), after[..before.len()] == before[..]), (0, true));
        if k == 0 {
            assert_eq!((t.sizes(), t.error().as_str()), ((4, 0), "-"));
            t.untouched();
        } else {
            assert_eq!((t.sizes(), after.len()), ((3, 0), before.len()));
            assert!(!t.compact("") && !t.r.core.compacting(t.s));
        }
        t.r.same_reopened(t.s);
    }
}

/// 自动的也一样：到线了而换了不会变短，也不值得写摘要，请求照发，不来回地数，也不写那一行。
#[test]
fn a_swap_that_saves_nothing_does_not_hold_up_the_request() {
    let mut t = two("f-flat-auto", |n, _| Canned::whole(match n {
        0 => told(700, text_reply("好")),
        1 | 2 => told(OVER, call_reply(&[(&format!("c{n}"), "shell", &shell_args("echo 短的", ""))])),
        _ => told(OVER, text_reply("都做完了😀")),
    }));
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
    t.finish();
    assert_eq!((t.folds().len(), t.sizes(), t.error().as_str()), (0, (4, 0), "-"));
    drop(t);
    // 对方报太长，也没有别的可压：至多原样再发一次，就说出来。
    let mut t = two("f-flat-told", |n, _| Canned::whole(if n == 1 || n == 2 { long(LONG) } else { told(700, text_reply("好")) }));
    opt::TAIL_TOKENS.set(0);
    t.say("第一句");
    t.say("粘贴了很多😀");
    assert_eq!((t.folds().len(), t.sizes(), t.error()), (0, (3, 0), format!("{:?}", format!("{TOO_LONG}HTTP 400: {LONG}"))));
    assert!(!t.r.core.sessions[0].over);
    t.say("再说一句");
    assert_eq!((t.sizes(), t.error().as_str()), ((4, 0), "-"));
}

/// 对方报太长，而换说完的轮不会变短：不写那一行，接着就写摘要，停下来等它。停在太长上的，重开以后照报错里说的输入
/// `/compact`，也是。
#[test]
fn too_long_goes_on_to_a_summary_when_the_swap_saves_nothing() {
    for by_hand in [false, true] {
        let mut t = two(&format!("f-flat-long-{by_hand}"), move |n, _| Canned::whole(match n {
            0 => told(700, text_reply("好")),
            1 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
            2 => told(2000, call_reply(&[("small", "shell", &shell_args("echo 短的", ""))])),
            3 if !by_hand => long(LONG),
            _ => told(5000, text_reply("都做完了😀")),
        }));
        (opt::CONTEXT.set(0), opt::TAIL_TOKENS.set(0));
        // 人要压的，写摘要省得再少也写。
        opt::WORTH.set(if by_hand { 100 } else { 0 });
        t.gate.give(0, summary(FIRST));
        t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
        t.r.pump(ended);
        t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
        t.finish();
        if by_hand {
            let (path, mut log) = (t.r.log_path(t.s), t.r.log_lines(t.s));
            *log.last_mut().unwrap() = format!(r#"{{"k":"end","reason":"error","error":{},"at":1}}"#, quote(&format!("{TOO_LONG}HTTP 400: {LONG}")));
            std::fs::write(path, log.join("\n") + "\n").unwrap();
            t.s = t.r.reopen(t.s);
            assert!(t.compact(""));
            t.rest();
            assert!(!t.r.seen.iter().any(|l| l.contains(NO_FOLD)), "{:?}", t.r.seen);
        } else {
            assert_eq!(t.error(), "-");
        }
        assert_eq!((t.summaries(), t.sizes()), (vec![FIRST.to_owned()], (5 - by_hand as usize, 1)));
    }
}

/// 说完的第一轮：跑一条命令，输出从 1 数到 `n`，再答很长的一段。换掉它省下的只有输出，回答照样留着。以后的由 `then` 答，数从 2 起。
fn wordy(name: &str, n: u32, then: impl Fn(usize) -> Vec<u8> + Send + Sync + 'static) -> Two {
    let mut t = two(name, move |k, _| Canned::whole(match k {
        0 => told(700, call_reply(&[("a", "shell", &shell_args(&format!("seq 1 {n}"), ""))])),
        1 => told(5000, text_reply(&"说过的话😀".repeat(3000))),
        _ => then(k),
    }));
    (opt::TAIL_TOKENS.set(0), opt::LEAST.set(20));
    t.say("第一句");
    t
}

/// 压缩的一行 `row` 说省了百分之几。
fn cut(row: &str) -> u64 {
    let n = |key: &str| field(row, &[key]).parse::<u64>().unwrap();
    100 - n("after") * 100 / n("before")
}

/// 省得下、但是不到 `compaction.least` 的不压：每一次都说只能短百分之几，日志和下一次请求都不变。够了的照压；把 `compaction.least` 改小了、压完就换
/// 预设的（缓存反正要从头算起），省一点也压。
#[test]
fn a_swap_that_saves_little_is_not_made() {
    for (n, how) in [(1500, "不压"), (1500, "改小"), (1500, "换预设"), (5000, "够了")] {
        let mut t = wordy(&format!("f-least-{n}-{how}"), n, |_| told(5000, text_reply("好😀")));
        let before = t.r.log_lines(t.s);
        let said = |t: &Two| t.r.seen.iter().filter(|l| l.contains(NO_FOLD) || l.contains(POOR_FOLD)).cloned().collect::<Vec<_>>();
        if how != "够了" {
            for k in 1..3 {
                assert!(t.compact(""));
                t.rest();
                let said = said(&t);
                let cut: u64 = said[k - 1].split(POOR_FOLD).nth(1).unwrap().split('%').next().unwrap().parse().unwrap();
                assert!(said.len() == k && (5..20).contains(&cut) && t.r.log_lines(t.s) == before && !t.r.core.compacting(t.s), "{said:?}");
            }
        }
        match how {
            "不压" => {
                t.say("第二句");
                t.untouched();
                t.r.same_reopened(t.s);
                continue;
            }
            "换预设" => {
                assert_eq!(t.r.core.breaks(t.s, "bare"), Some(true), "问要不要先压");
                assert!(t.r.core.compact_then(t.s, "bare", false, &mut t.r.lp));
            }
            _ => {
                opt::LEAST.set(if how == "改小" { 5 } else { 20 });
                assert!(t.compact(""));
            }
        }
        t.rest();
        let (folds, most) = (t.folds(), if how == "够了" { 60 } else { 20 });
        assert!(folds.len() == 1 && (most / 4..most).contains(&cut(&folds[0])) && said(&t).len() == if how == "够了" { 0 } else { 2 }, "{how} {folds:?}");
        assert_eq!(kinds(&t.r.log_lines(t.s)).pop().unwrap(), if how == "换预设" { "preset" } else { "compact" });
        t.say("第三句");
        t.swapped("");
        t.r.same_reopened(t.s);
    }
}

/// 自动的也一样，照发；要是不压就发不出去了，省得下一点也压：剩下的放不下一条回答的，当场换了再发；对方报太长的，刚说过不值得的也换，换了马上
/// 再发。上一回合停在太长上，人来压的也是。
#[test]
fn a_swap_that_saves_little_is_made_when_nothing_else_can_be_sent() {
    // 命令的输出再占九千：头一个和第三个过了线、还放得下一条回答，第二个放不下了。
    for (k, (used, refused, sent)) in [(25_000, false, 4), (30_000, false, 4), (25_000, true, 5)].into_iter().enumerate() {
        let mut t = wordy(&format!("f-least-auto-{k}"), 1500, move |n| match n {
            2 => told(used, call_reply(&[("b", "shell", &shell_args("printf '%0.s字' $(seq 12000)", ""))])),
            3 if refused => long(LONG),
            _ => told(5000, text_reply("都做完了😀")),
        });
        opt::TAIL_TOKENS.set(16_000);
        t.say("第二句");
        assert_eq!((t.sizes(), t.error().as_str(), t.folds().len()), ((sent, 0), "-", (k > 0) as usize), "{k}");
        if k > 0 {
            t.swapped("");
        }
        t.r.same_reopened(t.s);
    }
    for stuck in [false, true] {
        let mut t = wordy(&format!("f-least-stuck-{stuck}"), 1500, |_| told(5000, text_reply("好😀")));
        opt::CONTEXT.set(0);
        t.say("第二句");
        if stuck {
            let (path, mut log) = (t.r.log_path(t.s), t.r.log_lines(t.s));
            *log.last_mut().unwrap() = format!(r#"{{"k":"end","reason":"error","error":{},"at":1}}"#, quote(&format!("{TOO_LONG}HTTP 400: {LONG}")));
            std::fs::write(path, log.join("\n") + "\n").unwrap();
            t.s = t.r.reopen(t.s);
        }
        assert!(t.compact(""));
        t.rest();
        assert_eq!((t.sizes().1, t.folds().len()), (0, stuck as usize));
    }
}

/// 请模型写了摘要的不受它管：钱已经花了，短多少都换上。
#[test]
fn a_summary_that_saves_little_is_still_used() {
    let zi = |n: u32| shell_args(&format!("printf '%0.s字' $(seq {n})"), "");
    let mut t = wordy("f-least-sum", 300, move |n| match n {
        2 => told(20_000, call_reply(&[("b", "shell", &zi(2000))])),
        3 => told(33_000, call_reply(&[("c", "shell", &zi(1700))])),
        4 => told(33_000, call_reply(&[("d", "shell", &gated("echo 好了"))])),
        _ => told(5000, text_reply("都做完了😀")),
    });
    // 会话很短，这一段不到窗口的 5%：考的不是它。
    opt::WORTH.set(0);
    opt::TAIL_TOKENS.set(1000);
    t.r.core.prompt(t.s, "第二句", &mut t.r.lp);
    t.asked(true, 1);
    t.gate.give(0, summary(FIRST));
    t.wait(At::Ready);
    t.finish();
    t.swapped(FIRST);
    assert!((1..20).contains(&cut(&t.folds()[0])) && t.sizes().1 == 1, "{:?}", t.folds());
    t.r.same_reopened(t.s);
}

// —— 人附了要求写的那一份 ——

impl Two {
    /// 最近一次压缩那一行里：没说完那一轮的摘要、人要的摘要在第几行。
    fn held(&self) -> [String; 2] {
        let row = self.folds().pop().unwrap();
        ["early", "asked"].map(|k| field(&row, &[k]))
    }

    /// 说完了的时候附着要求压一次，写出来的是 `text`；它是第 `n` 份摘要。交回记在第几行。
    fn ask_for(&mut self, asked: &str, n: usize, text: &str) -> String {
        assert!(self.compact(asked));
        self.wait(At::Waiting);
        self.gate.give(n, summary(text));
        self.rest();
        self.r.log_lines(self.s).len().to_string()
    }
}

/// 附了要求写的摘要，以后的压缩照原样带着：手动再压、到线自动压、重开都在。撤回压缩的回到那以前；又附一次要求的换成新的，写的时候看得到旧的；
/// `/clear` 以后没有了。
#[test]
fn what_was_asked_for_is_kept_by_the_compactions_after_it() {
    let mut t = two("f-asked", |n, _| {
        Canned::whole(if n % 2 == 0 && n < 8 { told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])) } else { told(if n == 5 { OVER } else { 5000 }, text_reply("做完了😀")) })
    });
    opt::TAIL_TOKENS.set(0);
    t.say("第一句");
    let row = t.ask_for("只留接口的名字😀", 0, FIRST);
    assert_eq!(t.held(), ["0", &row]);
    let first = format!("<history>\n#1-{} summary\n{FIRST}\n#1 user\n第一句\n", field(&t.folds()[0], &["upto"]));
    t.say("第二句");
    assert!(t.past().contains(&first), "{}", t.past());
    assert!(t.compact(""));
    t.rest();
    assert_eq!((t.folds().len(), t.held()), (2, ["0".into(), row.clone()]));
    t.r.same_reopened(t.s);
    t.say("第三句");
    t.say("到线了");
    assert_eq!((t.folds().len(), field(&t.folds()[2], &["trigger"]), t.held(), t.sizes().1), (3, "auto".into(), ["0".into(), row.clone()], 1));
    assert!(t.past().contains(&first), "{}", t.past());

    let undone: Vec<_> = (0..4).map(|_| t.r.undo(t.s).unwrap()).collect();
    assert_eq!((undone.join("|"), t.folds().len(), t.held()), ("到线了|第三句||第二句".into(), 1, ["0".into(), row]));
    t.say("撤到这里");
    assert!(t.past().contains(&first), "{}", t.past());

    let row = t.ask_for("再留测试的名字😀", 1, "第二份摘要😀");
    assert!(field(&t.sent().1[1], &["messages", "0", "content"]).contains(FIRST), "写新的一份时看得到旧的");
    assert_eq!(t.held(), ["0", &row]);
    t.say("又一句");
    assert!(t.past().contains("第二份摘要😀") && !t.past().contains(FIRST), "{}", t.past());
    assert_eq!(t.r.core.clear(t.s, &mut t.r.lp), Ok(()));
    t.rest();
    t.say("重新开始");
    assert!(!t.past().contains("摘要😀"), "{}", t.past());
    t.r.same_reopened(t.s);
}

/// 正在干的一轮又写了自己的摘要：两份都带着；那一轮说完了，只丢它自己的。
#[test]
fn what_was_asked_for_stays_beside_the_summary_of_the_running_turn() {
    let mut t = two("f-asked-own", |n, _| Canned::whole(match n {
        0 | 6 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        2 => told(UNDER, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        3 => told(OVER, call_reply(&[("small", "shell", &shell_args("echo 短的", ""))])),
        4 => told(OVER, call_reply(&[("go", "shell", &gated("echo 好了"))])),
        _ => told(5000, text_reply("做完了😀")),
    }));
    opt::TAIL_TOKENS.set(0);
    t.say("第一句");
    let row = t.ask_for("只留接口的名字😀", 0, FIRST);
    t.r.core.prompt(t.s, "一件长的活", &mut t.r.lp);
    t.asked(true, 2);
    t.gate.give(1, summary("自己的一份"));
    t.heard();
    t.finish();
    let own = t.r.log_lines(t.s).iter().rposition(|l| l.starts_with(r#"{"k":"compact""#)).unwrap() + 1;
    assert_eq!((t.folds().len(), t.held()), (2, [own.to_string(), row.clone()]));
    // 先写人要的：它不变，前缀缓存到它为止还用得上。
    let past = t.past();
    assert!(past.find(FIRST).unwrap() < past.find("自己的一份").expect(&past), "{past}");
    t.r.same_reopened(t.s);
    t.say("下一件");
    assert!(t.compact(""));
    t.rest();
    assert_eq!((t.folds().len(), t.held()), (3, ["0".into(), row]));
    t.say("又一句");
    assert!(!t.past().contains("自己的一份") && t.past().contains(FIRST), "{}", t.past());
}

/// 合最早的几轮：合到了它讲到的那一行的，一起交给模型，合成的取代它；没有合到的不交，照原样带着。
#[test]
fn what_was_asked_for_goes_into_a_merge_that_covers_it() {
    for before in [1, 5] {
        let covered = before == 1;
        let mut t = long_past(&format!("f-asked-merge-{before}"), before, move |n| {
            let long = n + before < 5;
            told(if n + before == 4 || n + before == 8 { OVER } else { 3000 }, text_reply(&if long { format!("后来第{n}轮的结论😀。").repeat(400) } else { "好😀".into() }))
        });
        let row = t.ask_for("只留接口的名字😀", 0, FIRST);
        (before..5).for_each(|k| t.say(&format!("后来第 {k} 句")));
        t.say("接着干");
        t.asked(true, 2);
        let ask = field(&t.sent().1[1], &["messages", "0", "content"]);
        assert_eq!(ask.contains(FIRST), covered, "{ask}");
        t.gate.give(1, summary("合成的😀"));
        t.heard();
        (0..5).for_each(|k| t.say(&format!("再说 {k}")));
        assert_eq!((t.parts()[2].clone(), t.held()), (t.earlies()[0].0.to_string(), ["0".into(), if covered { "0".into() } else { row }]), "{:?}", t.folds());
        assert!(t.past().contains("合成的😀") && t.past().contains(FIRST) != covered, "{}", t.past());
        t.r.same_reopened(t.s);
    }
}

/// 换到窗口小的模型：附了要求写的那一份很长，历史又装不下了，照样一次次合下去，合到它那里就不再带着，不会卡在它上面。
#[test]
fn what_was_asked_for_does_not_block_a_smaller_window() {
    let mut t = two("f-asked-small", |n, _| Canned::whole(told(if n < 12 { n as u64 * 2200 } else { 14_000 }, text_reply(&format!("第{n}轮的结论😀。").repeat(if n < 12 { 400 } else { 1 })))));
    (opt::TAIL_TOKENS.set(1000), opt::HISTORY.set(20), opt::CONTEXT.set(1_000_000));
    (0..12).for_each(|k| t.say(&format!("第 {k} 句")));
    t.ask_for("都留着😀", 0, &"要留的一大段😀。".repeat(1000));
    opt::CONTEXT.set(16_000);
    (1..20).for_each(|n| t.gate.give(n, summary("合成的😀")));
    for k in 0..12 {
        t.say(&format!("换了以后 {k}"));
        t.linger();
        if t.held()[1] == "0" {
            break;
        }
    }
    assert_eq!((t.held()[1].as_str(), t.error().as_str()), ("0", "-"), "{:?}", t.folds());
    assert!(t.past().contains("合成的😀") && !t.past().contains("要留的一大段"), "{}", t.past());
}

/// 又附一次要求，等的时候停下的、三次都没有写成的：原来的那一份还在。
#[test]
fn what_was_asked_for_stays_when_the_next_one_is_not_written() {
    let mut t = two("f-asked-fail", |n, _| Canned::whole(if n % 2 == 0 { told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])) } else { told(5000, text_reply("做完了😀")) }));
    opt::TAIL_TOKENS.set(0);
    t.say("第一句");
    let row = t.ask_for("只留接口的名字😀", 0, FIRST);
    t.say("第二句");
    let before = t.r.log_lines(t.s);
    assert!(t.compact("再留测试的名字😀"));
    t.wait(At::Waiting);
    t.r.core.cancel(t.s, &mut t.r.lp);
    t.rest();
    assert_eq!((t.at(), t.r.log_lines(t.s)), (At::None, before));
    (1..5).for_each(|n| t.gate.give(n, text_reply("")));
    assert!(t.compact("再留测试的名字😀"));
    t.rest();
    assert_eq!((t.folds().len(), t.summaries()[1].as_str(), t.held()), (2, "", ["0".into(), row]));
    t.say("第三句");
    assert!(t.past().contains(FIRST), "{}", t.past());
    t.r.same_reopened(t.s);
    // 清空以后再压，也不会又冒出来。
    assert_eq!(t.r.core.clear(t.s, &mut t.r.lp), Ok(()));
    t.rest();
    t.say("第四句");
    assert!(t.compact(""));
    t.rest();
    t.say("第五句");
    assert!(t.held() == ["0", "0"] && !t.past().contains(FIRST), "{}", t.past());
}

/// 它算在历史的长短里：几轮原话不到窗口的两成，加上它过了，就合最早的几轮。
#[test]
fn what_was_asked_for_counts_as_history() {
    for long in [1, 500] {
        let mut t = two(&format!("f-asked-long-{long}"), |n, _| Canned::whole(told(3000, text_reply(&format!("第{n}轮的结论😀。").repeat(if n < 3 { 400 } else { 1 })))));
        (opt::TAIL_TOKENS.set(0), opt::HISTORY.set(20));
        (0..3).for_each(|k| t.say(&format!("第 {k} 句")));
        t.ask_for("都留着😀", 0, &"要留的一大段😀。".repeat(long));
        t.gate.give(1, summary("合成的😀"));
        t.say("接着说");
        t.linger();
        assert_eq!((t.earlies().len(), t.sizes().1), if long > 1 { (1, 2) } else { (0, 1) });
    }
}

/// 压很多次：那一份只有一份，不越积越长；每次的检查点以上一次的为开头，前缀缓存还用得上。
#[test]
fn what_was_asked_for_is_there_once_however_often_it_is_compacted() {
    let mut t = two("f-asked-often", |n, _| Canned::whole(if n % 2 == 0 { told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])) } else { told(5000, text_reply("做完了😀")) }));
    opt::TAIL_TOKENS.set(0);
    t.say("第 0 句");
    let row = t.ask_for("只留接口的名字😀", 0, FIRST);
    t.say("第 1 句");
    let mut was = t.past();
    for k in 2..9 {
        assert!(t.compact(""));
        t.rest();
        assert_eq!(t.held(), ["0", &row]);
        t.say(&format!("第 {k} 句"));
        let now = t.past();
        let list = was.split_once("</history>").unwrap().0;
        assert!(now.starts_with(list) && now.matches(FIRST).count() == 1 && now.len() < was.len() + 200, "{was}\n{now}");
        was = now;
    }
    t.r.same_reopened(t.s);
}

/// 合到了它讲到的那一行、换上了合成的，再 `/undo` 撤回那次压缩：它又在了，再压又换成合成的。`/clear` 撤回以后也在。旧版接着压过的，照它那一行。
#[test]
fn what_was_asked_for_comes_back_when_the_compaction_is_undone() {
    let mut t = long_past("f-asked-back", 1, |n| told(if n == 3 { OVER } else { 3000 }, text_reply(&if n < 4 { format!("后来第{n}轮的结论😀。").repeat(400) } else { "好😀".into() })));
    let row = t.ask_for("只留接口的名字😀", 0, FIRST);
    (1..5).for_each(|k| t.say(&format!("后来第 {k} 句")));
    t.gate.give(1, summary("合成的😀"));
    t.say("接着干");
    t.heard();
    t.say("再说");
    if t.earlies().is_empty() {
        t.linger();
    }
    assert_eq!(t.earlies().len(), 1, "{:?}", t.folds());
    if t.held()[1] != "0" {
        assert!(t.compact(""));
        t.rest();
    }
    assert_eq!(t.held()[1], "0", "{:?}", t.folds());
    let n = t.folds().len();
    while t.folds().len() == n {
        t.r.undo(t.s).unwrap();
    }
    assert_eq!(t.held()[1], row);
    t.say("撤到这里");
    assert!(t.past().contains(FIRST) && !t.past().contains("合成的😀"), "{}", t.past());

    assert_eq!(t.r.core.clear(t.s, &mut t.r.lp), Ok(()));
    t.rest();
    t.r.undo(t.s);
    t.say("清空又撤回");
    assert!(t.past().contains(FIRST), "{}", t.past());

    disk::wait();
    let (path, upto) = (t.r.dir.join("data/sessions").join(t.r.core.id(t.s)).join("log.jsonl"), t.r.log_lines(t.s).len());
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    std::io::Write::write_all(&mut f, format!("{{\"k\":\"compact\",\"upto\":{upto},\"trigger\":\"manual\",\"summary\":\"旧版写的😀\",\"before\":9,\"after\":1,\"at\":1}}\n").as_bytes()).unwrap();
    t.say("旧版压过以后");
    assert!(t.past().contains("旧版写的😀") && !t.past().contains(FIRST), "{}", t.past());
    t.r.same_reopened(t.s);
}

/// 光是聊天、历史已经长到该合的会话：`used` 是第 6 次回答报的用量，只是过了线的，下一次也是；以后都是 5000。前六轮的回答各约 9 kB。
fn long_chat(name: &str, used: u64) -> Two {
    let mut t = two(name, move |n, _| Canned::whole(told(if n == 5 || n == 6 && used == OVER { used } else { 5000 }, text_reply(&format!("第{n}句的回答😀。").repeat(if n < 6 { 400 } else { 1 })))));
    (opt::TAIL_TOKENS.set(0), opt::HISTORY.set(20), opt::LEAST.set(20));
    (0..6).for_each(|k| t.say(&format!("第 {k} 句")));
    t
}

/// 光是聊天的会话，换成标题不会变短，历史又长到该合了：先不换，请模型合最早的几轮，请求照发，一个字不变；合好了连同清单一起换，前缀缓存只丢这
/// 一次。`/undo` 撤掉后来的几句不碰它。
#[test]
fn a_long_chat_is_merged_before_it_is_compacted() {
    for undo in [false, true] {
        let mut t = long_chat(&format!("f-chat-{undo}"), OVER);
        t.say("第 6 句");
        t.asked(true, 1);
        assert_eq!((t.folds().len(), t.at(), t.sizes()), (0, At::Writing, (7, 1)));
        assert!(t.past().ends_with("第 0 句"), "{}", t.past());
        let ask = t.sent().1.remove(0);
        let from = field(&ask, &["messages", "0", "content"]);
        assert!(from.starts_with("<conversation-checkpoint>") && from.contains("第0句的回答") && !ask.contains("第5句的回答") && !ask.contains("第 6 句"), "{from}");
        if undo {
            assert_eq!(t.r.undo(t.s).as_deref(), Some("第 6 句"));
            assert_eq!(t.at(), At::Writing);
        }
        t.gate.give(0, summary(FIRST));
        t.heard();
        t.say("又一句");
        let row = t.folds().pop().unwrap();
        let [before, after] = ["before", "after"].map(|k| field(&row, &[k]).parse::<u64>().unwrap());
        assert!(after < before * 2 / 3 && field(&row, &["trigger"]) == "auto", "{before} {after}");
        assert_eq!((t.folds().len(), t.earlies().len(), t.sizes().1, t.error().as_str()), (1, 1, 1, "-"));
        assert_eq!(field(&row, &["merged"]), t.earlies()[0].0.to_string());
        assert!(t.past().contains(FIRST) && !t.past().contains("第0句的回答") && t.past().contains("第5句的回答"), "{}", t.past());
        t.say("再一句");
        assert_eq!((t.folds().len(), t.sizes().1), (1, 1));
        t.r.same_reopened(t.s);
    }
}

/// 合好以后，照原样留下的最近几轮比那时多了（换到窗口更大的模型、改了配置）：摘要讲过的几轮不再写一遍原文。
#[test]
fn what_a_merge_covers_is_not_said_again() {
    let mut t = long_chat("f-chat-tail", OVER);
    t.gate.give(0, summary(FIRST));
    t.say("第 6 句");
    t.heard();
    t.linger();
    assert_eq!((t.folds().len(), t.earlies().len()), (0, 1));
    opt::TAIL_TOKENS.set(1_000_000);
    (opt::CONTEXT.set(1_000_000), opt::HISTORY.set(0));
    assert!(t.compact(""));
    t.rest();
    t.say("最后一句");
    assert!(t.folds().len() == 1 && t.past().contains(FIRST), "{:?}", t.folds());
    let last = t.sent().0.pop().unwrap();
    assert!(!last.contains("第0句的回答") && last.matches("第 5 句").count() == 1, "{last}");
}

/// 同一种会话，不压就不行的：放不下一条回答了，人输入了 `/compact`，都停下来等它合好，当场换。
#[test]
fn a_long_chat_that_cannot_go_on_waits_for_the_merge() {
    for (k, used) in [FULL, 5000].into_iter().enumerate() {
        let mut t = long_chat(&format!("f-chat-full-{k}"), used);
        if used == FULL {
            t.r.core.prompt(t.s, "第 6 句", &mut t.r.lp);
        } else {
            assert!(t.compact(""));
        }
        t.asked(true, 1);
        t.wait(At::Waiting);
        assert_eq!((t.folds().len(), t.sizes()), (0, (6, 1)));
        t.gate.give(0, summary(FIRST));
        t.rest();
        assert_eq!((t.folds().len(), t.earlies().len(), t.sizes(), t.error().as_str()), (1, 1, (6 + (used == FULL) as usize, 1), "-"));
        assert!(!t.r.seen.iter().any(|l| l.contains("not compacted")), "{:?}", t.r.seen);
        t.say("又一句");
        assert!(t.past().contains(FIRST) && t.folds().len() == 1, "{}", t.past());
    }
}

/// 没有合成的（没有内容、断开了、它自己也太长、写得比那几轮还长）：照原样发，不换；下一轮再合，连着三次没有合成的，不压也发得出去的时候不再试，
/// 人要的、放不下了的照试。没说完的那一轮写摘要的机会一次不少。
#[test]
fn a_long_chat_whose_merge_failed_stays_as_it_is() {
    for (k, reply) in [text_reply(""), REFUSED.to_vec(), long(LONG), summary(&"比原来还长😀".repeat(3000))].into_iter().enumerate() {
        let mut t = two(&format!("f-chat-bad-{k}"), move |n, _| Canned::whole(told(if n < 5 { 5000 } else if n == 11 && k % 2 == 1 { FULL } else { OVER }, text_reply(&format!("第{n}句的回答😀。").repeat(if n < 6 { 400 } else { 1 })))));
        (opt::TAIL_TOKENS.set(0), opt::HISTORY.set(20), opt::LEAST.set(20));
        (0..6).for_each(|k| t.say(&format!("第 {k} 句")));
        for n in 0..5 {
            if n < 3 {
                t.gate.give(n, reply.clone());
            }
            t.say("又一句");
            t.asked(true, 3.min(n + 1));
            t.heard();
        }
        // 写得太长的，要等下一次请求以前才看得出来。
        t.say("再一句");
        assert_eq!((t.folds().len(), t.earlies().len(), t.sizes(), t.r.core.sessions[0].flops, t.error().as_str()), (0, 0, (12, 3), 0, "-"), "{k}");
        assert!(t.past().ends_with("第 0 句"), "{}", t.past());
        // 这一次合成了。
        t.gate.give(3, summary(FIRST));
        if k % 2 == 1 { t.say("放不下了") } else { assert!(t.compact("")) }
        t.rest();
        assert_eq!((t.folds().len(), t.earlies().len(), t.sizes().1, t.r.core.sessions[0].missed), (1, 1, 4, 0), "{k}");
    }
}

/// 刚没有合成，历史也没有变：人输入 `/compact` 就再合一次；对方报太长的那一次发不出去，下一次说话再合。
#[test]
fn a_merge_that_failed_is_tried_again_when_nothing_can_be_sent() {
    let mut t = long_chat("f-chat-again", OVER);
    t.gate.give(0, REFUSED.to_vec());
    t.say("第 6 句");
    t.heard();
    t.gate.give(1, REFUSED.to_vec());
    assert!(t.compact(""));
    t.rest();
    assert!(t.error().contains(NO_FOLD) && t.folds().is_empty(), "{}", t.error());
    t.gate.give(2, summary(FIRST));
    assert!(t.compact(""));
    t.rest();
    assert_eq!((t.folds().len(), t.earlies().len(), t.sizes().1), (1, 1, 3));
    drop(t);

    let mut t = two("f-chat-long", |n, swapped| match n {
        6.. if !swapped => Canned::whole(long(LONG)),
        _ => Canned::whole(told(if n == 5 { OVER } else { 5000 }, text_reply(&format!("第{n}句的回答😀。").repeat(if n < 6 { 400 } else { 1 })))),
    });
    (opt::TAIL_TOKENS.set(0), opt::HISTORY.set(20), opt::LEAST.set(20));
    (0..6).for_each(|k| t.say(&format!("第 {k} 句")));
    t.gate.give(0, REFUSED.to_vec());
    t.say("第 6 句");
    assert!(t.error().contains("no longer fits") && t.folds().is_empty(), "{}", t.error());
    t.gate.give(1, summary(FIRST));
    t.say("又一句");
    t.heard();
    t.say("再一句");
    assert_eq!((t.folds().len(), t.earlies().len(), t.sizes().1, t.error().as_str()), (1, 1, 2, "-"));
    assert!(t.past().contains(FIRST) && t.past().contains("第5句的回答"), "{}", t.past());
}

/// 说完就退出的头（只问一句的）：回答完了还等着，直到摘要记进日志；没有写成的、没有在写的不等。这时说的话写完了照常说。下一次打开直接用上，不再写。
#[test]
fn a_merge_is_waited_for_before_leaving() {
    for (k, reply) in [Some(summary(FIRST)), Some(REFUSED.to_vec()), Some(summary(&"比原来还长😀".repeat(3000))), None].into_iter().enumerate() {
        let mut t = long_chat(&format!("f-linger-{k}"), if reply.is_some() { OVER } else { 5000 });
        t.say("第 6 句");
        let some = reply.is_some();
        assert_eq!(t.r.core.linger(t.s, &mut t.r.lp), some, "{k}");
        let rows = t.r.log_lines(t.s).len();
        if let Some(reply) = reply {
            t.asked(true, 1);
            assert!(t.r.core.linger(t.s, &mut t.r.lp) && t.at() == At::Writing);
            t.gate.give(0, reply);
            t.linger();
        }
        assert_eq!((t.earlies().len(), t.at(), t.r.core.busy(t.s)), ((k == 0) as usize, At::None, false), "{k}");
        assert_eq!(t.r.log_lines(t.s).len(), rows + (k == 0) as usize);
        // 写在一轮后面的，`meta.json` 跟着写过：从日志末尾看不看得出那一轮写完了，都不要紧。
        let at = t.r.dir.join("data/sessions").join(t.r.core.id(t.s));
        let [meta, log] = ["meta.json", "log.jsonl"].map(|name| crate::base::fsx::stat(&at.join(name)).unwrap().ms());
        assert!(meta >= log, "{k}");
        if k == 0 {
            t.s = t.r.reopen(t.s);
            t.r.spin(|core, _| !core.loading(SessionId(0)));
            t.say("又一句");
            assert_eq!((t.folds().len(), t.sizes().1), (1, 1));
            assert!(t.past().contains(FIRST), "{}", t.past());
        }
    }
}

/// 记着最早几轮的那一行正在写的时候又说了话：写完了照常说。
#[test]
fn words_said_while_leaving_are_still_sent() {
    let mut t = long_chat("f-linger-say", OVER);
    t.say("第 6 句");
    t.asked(true, 1);
    assert!(t.r.core.linger(t.s, &mut t.r.lp));
    t.gate.give(0, summary(FIRST));
    t.heard();
    // 那一行还没有写完的，也等。
    assert!((0..2).all(|_| t.r.core.linger(t.s, &mut t.r.lp) && matches!(t.r.core.sessions[0].st, St::Copy(_))));
    t.say("等一下😀");
    assert_eq!((t.folds().len(), t.earlies().len(), t.sizes(), t.error().as_str()), (1, 1, (8, 1), "-"));
    assert!(t.past().contains(FIRST) && !t.r.core.linger(t.s, &mut t.r.lp), "{}", t.past());
}

/// 别的窗口要打开它：回答还没有完的、又说了话的不让；只剩摘要没有写完的让开，答应了就不再等。没有走成的，摘要接着写。
#[test]
fn one_that_only_waits_for_a_merge_gives_way() {
    let mut t = long_chat("f-linger-leave", OVER);
    t.say("第 6 句");
    t.asked(true, 1);
    t.r.open(t.s);
    // 全屏界面来要的也一样，过一会儿再来就打得开。
    assert!(t.r.asked(t.s) == Err(false) && t.r.core.linger(t.s, &mut t.r.lp) && t.r.asked(t.s) == Err(true));
    assert!(!t.r.core.linger(t.s, &mut t.r.lp));
    assert!(t.r.core.linger(t.s, &mut t.r.lp) && t.r.core.leaves(0));
    assert!(!t.r.core.linger(t.s, &mut t.r.lp) && t.r.core.linger(t.s, &mut t.r.lp));
    t.gate.give(0, summary(FIRST));
    t.heard();
    assert!(t.r.core.linger(t.s, &mut t.r.lp) && matches!(t.r.core.sessions[0].st, St::Copy(_)));
    t.r.core.prompt(t.s, "等一下😀", &mut t.r.lp);
    assert!(!t.r.core.leaves(0));
    t.rest();
    assert!(t.past().contains(FIRST) && t.earlies().len() == 1 && t.r.core.leaves(0) && !t.r.core.linger(t.s, &mut t.r.lp));
}

/// 别的窗口要它的时候，压缩的那一行正写到一半：写完了才让，那一行是完整的，那边接着做不用再压一次。等的时候人又回来看着它了的，不让，照常做。
#[test]
fn one_writing_its_summary_goes_when_the_line_is_whole() {
    for back in [false, true] {
        let mut t = reach(&format!("f-handover-{back}"), At::Waiting);
        let here = t.r.new_session();
        t.r.open(t.s);
        t.r.core.hold(here, here, &mut t.r.lp);
        t.gate.give(0, summary(FIRST));
        let stuck = t.copying();
        let line = t.r.beg(t.s);
        // 盘停着，过一会儿看一次，看了几次都还没有写完。
        for _ in 0..5 {
            t.r.round();
        }
        assert!(!t.r.core.callers.is_empty() && matches!(t.r.core.sessions[0].st, St::Copy(_)) && sys::ready(sys::raw(&line), false, 0) == 0);
        if back {
            t.r.core.hold(t.s, t.s, &mut t.r.lp);
        }
        drop(stuck);
        let path = t.r.log_path(t.s);
        assert_eq!(t.r.answer(&line), if back { Err(true) } else { Ok([0, 0]) });
        assert_eq!((t.r.core.seated(t.s), t.r.core.callers.len()), (back, 0));
        if !back {
            let log = std::fs::read_to_string(path).unwrap();
            assert!(log.contains(FIRST) && log.lines().all(json::valid) && log.lines().last().unwrap().contains("restarted"), "{log}");
        }
    }
}

/// 主请求还没有发出去就被打断，让着它的那一份摘要还没有开始：等它的时候就轮到它，不会一直等下去。
#[test]
fn a_merge_that_gave_way_starts_when_waited_for() {
    let mut t = long_chat("f-linger-held", OVER);
    t.r.core.prompt(t.s, "第 6 句", &mut t.r.lp);
    t.r.spin(|core, _| core.sessions[0].gist.is_some());
    t.r.core.cancel(t.s, &mut t.r.lp);
    t.rest();
    assert!(t.r.core.sessions[0].gist.as_ref().unwrap().held && t.sizes().1 == 0);
    assert!(t.r.core.linger(t.s, &mut t.r.lp));
    t.asked(true, 1);
    t.gate.give(0, summary(FIRST));
    t.linger();
    assert_eq!((t.earlies().len(), t.at()), (1, At::None));
}

/// 合的那一次自己太长、没写成：给没说完的那一轮写摘要的机会一次不少。
#[test]
fn a_merge_that_failed_is_not_held_against_the_running_turn() {
    let mut t = long_past("f-n3-turn", 5, |n| match n {
        0 => told(5000, call_reply(&[("a", "shell", &gated("echo 短的"))])),
        1 => told(OVER, call_reply(&[("b", "shell", &shell_args(BIG, ""))])),
        _ => told(5000, text_reply("好😀")),
    });
    // 会话很短，这一段不到窗口的 5%：考的不是它。
    opt::WORTH.set(0);
    t.r.core.prompt(t.s, "接着干", &mut t.r.lp);
    t.asked(true, 1);
    t.gate.give(0, long(LONG));
    t.heard();
    t.gate.give(1, summary("自己的一份"));
    t.go();
    t.rest();
    assert_eq!((t.error().as_str(), t.summaries().last().map(String::as_str)), ("-", Some("自己的一份")), "{:?}", t.sizes());
}

/// 后台那一份等主请求发完了才开始说话：两次握手、一段一段生成的请求体不叠在一起。没轮到的时候有动静也不理：域名解析好了会叫它。
#[test]
fn the_background_request_goes_out_after_the_main_one() {
    let mut t = long_past("f-order", 5, calm_after(99));
    t.r.core.prompt(t.s, "接着干", &mut t.r.lp);
    t.r.spin(|core, _| core.sessions[0].gist.is_some() && matches!(core.sessions[0].st, St::Req(_)));
    for _ in 0..50 {
        t.r.core.hear(0, &mut t.r.lp);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(t.r.core.sessions[0].gist.as_ref().is_some_and(|g| g.held && !g.ask.as_ref().unwrap().conn.asked()));
    t.r.spin(|core, _| match &core.sessions[0] {
        Session { gist: Some(g), st: St::Req(r), .. } => {
            assert_ne!(g.held, r.conn.asked(), "没发完就轮到了，或者发完了没轮到");
            !g.held
        }
        _ => true,
    });
    t.asked(true, 1);
}

/// 回答来得快，和请求的最后一段在同一圈里就到齐了：后台那一份一样轮得到，不拖到下一次主请求。
#[test]
fn the_background_request_goes_out_even_when_the_answer_was_already_there() {
    let mut t = long_past("f-hasty", 5, calm_after(99));
    // 要一条新的连接：留着的那条早就接上了。
    drop(unkeep(0, &mut t.r.core.sessions[0], &mut t.r.lp));
    // 前几句放行过了：这一条命令要停得住。
    let _ = std::fs::remove_file(t.r.dir.join("work/go"));
    // 后台那一份先接上（地址是 IP，不用解析），没轮到以前不说话；主请求是第二条。
    *t.fake.hasty.lock().unwrap() = [vec![], told(5000, call_reply(&[("go", "shell", &gated("echo 好了"))]))].into();
    let before = t.sent().0.len();
    t.r.core.prompt(t.s, "接着干", &mut t.r.lp);
    t.r.spin(|core, _| core.sessions[0].gist.is_some() && matches!(core.sessions[0].st, St::Req(_)));
    let t0 = fmt::mono_ms();
    while !t.fake.hasty.lock().unwrap().is_empty() {
        assert!(fmt::mono_ms() - t0 < 60_000, "没有接上");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    t.asked(true, 1);
    // 请求发完先回一趟循环，回答到下一圈才读：后台那一份这时多半已经到了，先等命令起来。命令还停着，没有下一次主请求。
    t.r.spin(|core, _| matches!(core.sessions[0].st, St::Tool(_)));
    assert_eq!(t.sent().0.len(), before + 1, "{:?}", t.r.seen);
    t.finish();
}

/// 写摘要用掉的记在它自己那一行里，合最早几轮的、压缩的都是；上下文占多少还是照压以后的算。没有等到用量的不写。
#[test]
fn what_a_summary_cost_is_written_in_its_row() {
    let paid = |text: &str, n| told(n, text_reply(&format!("<summary>{text}</summary>")));
    let mut t = long_past("f-cost", 5, calm_after(99));
    price::settle(&mut t.r.core.conf.route_mut().prices, "0 0 1000 0 1000 ");
    t.say("接着干");
    t.asked(true, 1);
    t.gate.give(0, paid(FIRST, 777));
    t.wait(At::Ready);
    t.say("再说一句");
    let early = t.r.log_lines(t.s).into_iter().find(|l| l.starts_with(r#"{"k":"early","#)).unwrap();
    assert_eq!([&["usage", "input"][..], &["usage", "cost"], &["model"], &["summary"]].map(|k| field(&early, k)), ["777", "777000", "供应商/模型", FIRST]);
    t.gate.give(1, paid("照要求写的😀", 90_000));
    assert!(t.compact("只留接口😀"));
    t.rest();
    let folds = t.folds();
    assert_eq!((folds.len(), field(&folds[1], &["usage", "cost"]).as_str()), (2, "90000000"), "{folds:?}");
    // 没有请模型写摘要的，没有用过模型。
    assert_eq!([0, 1].map(|i| ["usage", "model"].map(|k| field(&folds[i], &[k]) != "<none>")), [[false; 2], [true; 2]]);
    assert_eq!(t.r.core.used(0).to_string(), field(&folds[1], &["after"]));
    t.r.same_reopened(t.s);
}

/// n4：正在合的时候这一轮打断了，照样写完、记下来。这一份没有报用量：那一行里没有用量，也没有模型。
#[test]
fn n4_interrupting_keeps_the_merge() {
    let mut t = long_past("f-n4", 5, |n| told(5000, if n == 0 { call_reply(&[("go", "shell", &gated("echo 好了"))]) } else { text_reply("好😀") }));
    t.r.core.prompt(t.s, "接着干", &mut t.r.lp);
    t.asked(false, 7);
    t.asked(true, 1);
    t.cancel();
    assert_eq!(t.at(), At::Writing);
    t.gate.give(0, String::from_utf8(summary(FIRST)).unwrap().replace("\"usage\"", "\"usagE\"").into());
    t.wait(At::Ready);
    t.say("再说一句");
    let early = t.earlies();
    assert_eq!(early.len(), 1);
    let line = &t.r.log_lines(t.s)[early[0].0 - 1];
    assert!(["usage", "model"].iter().all(|k| field(line, &[k]) == "<none>"), "{line}");
}

/// n5：`/compact` 不等正在合的，不要了；写好了的当场用上，附了要求、还要另写一份的也用上。
#[test]
fn n5_by_hand_does_not_wait_for_the_merge() {
    for (k, (ready, asked)) in [(false, ""), (true, ""), (false, "只留接口😀"), (true, "只留接口😀")].into_iter().enumerate() {
        let mut t = long_past(&format!("f-n5-{k}"), 5, calm_after(99));
        t.say("接着干");
        t.asked(true, 1);
        assert_eq!(t.at(), At::Writing);
        if ready {
            t.gate.give(0, summary(FIRST));
            t.wait(At::Ready);
        }
        assert!(t.compact(asked));
        if !asked.is_empty() {
            t.gate.give(1, summary("照要求写的😀"));
        }
        t.rest();
        assert_eq!((t.parts()[0].as_str(), t.earlies().len(), t.parts()[2] != "0"), (if ready { "15" } else { "1" }, ready as usize, ready), "{k}");
        assert_eq!(t.held().map(|row| row != "0"), [false, !asked.is_empty()], "没写完的那一份不能算成这一次的摘要：{k}");
        assert_eq!((t.summaries()[1].as_str(), t.sizes().1), (if asked.is_empty() { "" } else { "照要求写的😀" }, 1 + !asked.is_empty() as usize));
    }
}

/// n6：正在合的时候下一次请求装不下了，从不等它：有别的可压的，让给它；没有的照发，合好了马上用上，不等到有新说完的。
#[test]
fn n6_a_request_that_does_not_fit_does_not_wait_for_the_merge() {
    let go = || told(FULL, call_reply(&[("a", "shell", &gated("echo 短的"))]));
    for (k, tail) in [2000, 0].into_iter().enumerate() {
        let mut t = long_past(&format!("f-n6-{k}"), 5, move |n| if n == 0 { go() } else { told(if n == 1 { FULL } else { 5000 }, text_reply("好😀")) });
        t.r.core.prompt(t.s, "接着干", &mut t.r.lp);
        t.asked(true, 1);
        // 正在干的这一轮没有几个字：平常不为它写摘要，留着的、省下的下限都定成 0 才写。
        (opt::TAIL_TOKENS.set(tail), opt::WORTH.set(0));
        t.go();
        if tail == 0 {
            t.wait(At::Waiting);
            t.gate.give(1, summary("自己的一份"));
            t.rest();
            // 换上以后历史还是太长，再合一次。
            t.asked(true, 3);
            let last = t.sent().1.pop().unwrap();
            assert!(last.contains("第1轮的结论") && !last.contains("自己的一份"), "没说完的那一轮自己的摘要不混进去");
            assert_eq!((t.summaries(), t.sizes().1, t.earlies().len()), (vec![String::new(), "自己的一份".into()], 3, 0));
            continue;
        }
        t.rest();
        assert_eq!((t.at(), t.sizes(), t.folds().len()), (At::Writing, (8, 1), 1));
        t.gate.give(0, summary(FIRST));
        t.wait(At::Ready);
        t.say("再说一句");
        assert_eq!((t.parts(), t.sizes(), t.folds().len()), (["15".into(), "0".into(), t.earlies()[0].0.to_string()], (9, 1), 2));
        assert!(t.past().contains(MERGED), "{}", t.past());
    }
}

/// n7：撤了那一次压缩以后说的，还作数，没有可压的 `/compact` 也不动它；那一次压缩也撤了，不要了。
#[test]
fn n7_undoing_the_compaction_drops_the_merge() {
    for ready in [false, true] {
        let mut t = long_past(&format!("f-n7-{ready}"), 5, calm_after(99));
        assert!(t.compact(""));
        t.rest();
        t.say("接着干");
        let to = if ready { At::Ready } else { At::Writing };
        if ready {
            t.gate.give(0, summary(FIRST));
            t.wait(to);
        }
        assert_eq!((t.r.undo(t.s).as_deref(), t.at(), t.folds().len()), (Some("接着干"), to, 1));
        // 没有新说完的，合好了的也算有可压的。
        if ready {
            assert!(t.compact(""));
            t.rest();
            assert_eq!((t.parts(), t.sizes().1), (["15".into(), "0".into(), t.earlies()[0].0.to_string()], 1));
            t.r.same_reopened(t.s);
            assert_eq!(t.r.undo(t.s).as_deref(), Some(""));
        } else {
            assert!(!t.compact("") && t.at() == to);
        }
        assert_eq!((t.r.undo(t.s).as_deref(), t.at(), t.folds().len()), (Some(""), At::None, 0));
    }
}

/// n9：正在合、合好了还没有用上的时候删掉这个会话：请求当场断开，来晚了的摘要不算，日志不再建出来；别的会话照常。
#[test]
fn n9_deleting_the_session_drops_the_merge() {
    for ready in [false, true] {
        let mut t = long_past(&format!("f-n9-{ready}"), 5, calm_after(99));
        t.say("接着干");
        t.asked(true, 1);
        assert_eq!(t.at(), At::Writing);
        // 句柄的号会给别的用，认的是内核给这条连接的编号。
        let fd = t.r.core.sessions[0].gist.as_ref().unwrap().ask.as_ref().unwrap().conn.fd();
        let at = || crate::base::peek::opened().into_iter().find(|x| x.0 == fd).map(|x| x.1);
        let line = at().unwrap();
        assert!(line.to_str().unwrap().starts_with("socket:["), "{line:?}");
        if ready {
            t.gate.give(0, summary(FIRST));
            t.wait(At::Ready);
        }
        let (id, root) = (t.r.core.id(t.s).to_owned(), t.r.dir.join("data/sessions"));
        let left = || std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();
        assert_eq!(left(), [id.clone()]);
        t.r.core.erase(&id, &mut t.r.lp);
        assert_eq!(t.at(), At::None);
        assert!(at() != Some(line), "还连着");
        disk::wait();
        assert_eq!((t.r.core.erased(), left()), (vec![(id, Ok(false))], vec![]));
        if !ready {
            t.gate.give(0, summary("来晚了😀"));
        }
        // 断开了的连接不再等：还等着的话事件循环一直空转。
        let had = t.r.lp.wakes;
        t.r.idle_for(50);
        assert!(t.r.lp.wakes - had < 10, "{}", t.r.lp.wakes - had);
        t.s = t.r.new_session();
        t.say("换一个会话说");
        assert_eq!((left(), t.at(), t.sent().1.len()), (vec![t.r.core.id(t.s).to_owned()], At::None, 1));
        t.r.same_reopened(t.s);
    }
}

/// n8：对方报太长，正在合的不等，让给没说完的那一轮自己的摘要；合好了的当场用上。
#[test]
fn n8_too_long_does_not_wait_for_the_merge() {
    for ready in [false, true] {
        let mut t = long_past(&format!("f-n8-{ready}"), 5, |n| match n {
            0 => told(5000, call_reply(&[("a", "shell", &gated("echo 短的"))])),
            1 => long(LONG),
            _ => told(5000, text_reply("好😀")),
        });
        // 正在干的这一轮没有几个字，不到窗口的 5%：考的不是它。
        opt::WORTH.set(0);
        t.r.core.prompt(t.s, "接着干", &mut t.r.lp);
        t.asked(true, 1);
        if ready {
            t.gate.give(0, summary(FIRST));
            t.wait(At::Ready);
        } else {
            t.gate.give(1, summary("自己的一份"));
        }
        t.go();
        t.rest();
        // 没用上合好的，换上以后历史还是太长，再合一次。
        t.asked(true, if ready { 1 } else { 3 });
        assert_eq!((t.error().as_str(), t.sizes(), t.folds().len(), t.earlies().len()), ("-", (9, if ready { 1 } else { 3 }), 2, ready as usize), "{:?}", t.parts());
        assert_eq!((t.past().contains("第一份摘要😀"), t.past().contains("自己的一份")), (ready, !ready), "{}", t.past());
    }
}

/// 合成的讲到后一次压缩里去了，那一次又撤了：它讲的几轮都还在的照样能用，撤掉了一轮的不能用。
#[test]
fn a_merge_is_not_used_when_it_says_more_than_is_left() {
    let mut t = long_past("f-n8", 5, |n| told(5000, text_reply(&format!("后来第{n}次的结论😀。").repeat(400))));
    opt::HISTORY.set(0);
    assert!(t.compact(""));
    t.rest();
    (0..4).for_each(|_| t.say("后来的"));
    opt::HISTORY.set(20);
    assert!(t.compact(""));
    t.gate.give(0, summary(FIRST));
    t.say("接着干");
    t.heard();
    t.say("又一句");
    let had = t.earlies();
    assert!(had.len() == 1 && had[0].1.parse::<u32>().unwrap() > 17, "{had:?}");
    // 「又一句」「接着干」和第二次压缩。
    (0..3).for_each(|_| drop(t.r.undo(t.s).unwrap()));
    assert_eq!(t.folds().len(), 1);
    assert!(t.compact(""));
    t.rest();
    assert_eq!(t.parts(), [(had[0].1.parse::<u32>().unwrap() + 1).to_string(), "0".into(), had[0].0.to_string()]);
    // 这一次压缩和最后两轮。
    (0..3).for_each(|_| drop(t.r.undo(t.s).unwrap()));
    opt::HISTORY.set(0);
    assert!(t.compact(""));
    t.rest();
    assert_eq!(t.parts(), ["1", "0", "0"].map(String::from));
    t.r.same_reopened(t.s);
}

/// 没说完的一轮自己的摘要写在最前面，接着是合成的那份，再是后面的几轮；那一轮说完以后，下一次压缩不带它自己的，合成的还在。
#[test]
fn a_summary_of_the_running_turn_goes_before_the_merged_one() {
    let mut t = long_past("f-n9", 5, |n| match n {
        2 => told(UNDER, call_reply(&[("a", "shell", &shell_args(BIG, ""))])),
        3 => told(OVER, call_reply(&[("b", "shell", &shell_args("echo 短的", ""))])),
        4 => told(OVER, call_reply(&[("go", "shell", &gated("echo 好了"))])),
        6 => told(OVER, text_reply("都做完了😀")),
        _ => told(5000, text_reply("好😀")),
    });
    // 会话很短，这一段不到窗口的 5%：考的不是它。
    opt::WORTH.set(0);
    t.gate.give(0, summary(FIRST));
    t.say("接着干");
    t.heard();
    t.say("又一句");
    t.r.core.prompt(t.s, "一件长的活", &mut t.r.lp);
    t.asked(true, 2);
    t.gate.give(1, summary("自己的一份"));
    t.heard();
    t.finish();
    let row = t.r.log_lines(t.s).iter().rposition(|l| l.starts_with(r#"{"k":"compact""#)).unwrap() + 1;
    assert_eq!(t.parts(), ["15".into(), row.to_string(), "23".into()]);
    let past = t.past();
    let own = format!("<history>\n#1-{} summary\n自己的一份\n", field(&t.folds()[1], &["upto"]));
    assert!(past.starts_with("<conversation-checkpoint>") && past.contains(&(own + &MERGED["<history>\n".len()..])), "{past}");
    t.r.same_reopened(t.s);
    t.say("过线了");
    t.say("压");
    assert_eq!((t.parts()[1].as_str(), t.parts()[2].as_str()), ("0", "23"));
    assert!(t.past().contains(MERGED) && !t.past().contains("自己的一份"), "{}", t.past());
}

/// 刚发出去就打断：前面刚记下合好的最早几轮，也照样把话还给人。这时程序没了的，重开时照样补一条没走完；撤到一轮中间的不补。
#[test]
fn interrupting_at_once_gives_the_words_back_after_a_merge() {
    let mut t = two("f-n-esc", |n, _| match n {
        0..=5 => Canned::whole(told(if n == 4 { OVER } else { 3000 }, text_reply(&format!("第{n}轮的结论😀。").repeat(if n < 5 { 400 } else { 1 })))),
        _ => stalled(&[]),
    });
    (opt::TAIL_TOKENS.set(0), opt::HISTORY.set(20));
    (0..=5).for_each(|k| t.say(&format!("第 {k} 句")));
    t.asked(true, 1);
    t.gate.give(0, summary(FIRST));
    t.wait(At::Ready);
    t.r.core.prompt(t.s, "刚发出去的一句😀", &mut t.r.lp);
    t.asked(false, 7);
    disk::wait();
    let whole = std::fs::read(t.r.log_path(t.s)).unwrap();
    t.cancel();
    assert_eq!(t.earlies().len(), 1);
    assert_eq!(t.r.core.withdraw(t.s, &mut t.r.lp).map(|w| w.flat()).as_deref(), Some("刚发出去的一句😀"));
    t.r.same_reopened(t.s);
    let ends = |r: &Rig, s: SessionId| kinds(&r.log_lines(s)).split_off(kinds(&r.log_lines(s)).len() - 3);
    let s = t.r.open_with(&whole);
    t.r.spin(|core, _| !core.loading(s));
    disk::wait();
    assert_eq!(ends(&t.r, s), ["user", "early", "end"]);
    assert!(t.r.log_lines(s).pop().unwrap().contains("aborted"));
}

/// 合好的记在一轮的中间，后面插的一句刚发出去就打断：这一轮已经做过事了，插的那句不是开回合的，和没有合的时候一样不撤。
#[test]
fn words_put_in_after_a_merge_do_not_open_the_turn() {
    let mut t = two("f-n-put-in", |n, _| match n {
        0..=5 => Canned::whole(told(if n == 4 { OVER } else { 3000 }, text_reply(&format!("第{n}轮的结论😀。").repeat(if n < 5 { 400 } else { 1 })))),
        6 => Canned::whole(told(5000, call_reply(&[("c1", "shell", &gated("echo 好了"))]))),
        _ => stalled(&[]),
    });
    (opt::TAIL_TOKENS.set(0), opt::HISTORY.set(20));
    (0..=5).for_each(|k| t.say(&format!("第 {k} 句")));
    t.asked(true, 1);
    t.r.core.prompt(t.s, "跑一条命令", &mut t.r.lp);
    t.asked(false, 7);
    t.gate.give(0, summary(FIRST));
    t.heard();
    t.go();
    t.asked(false, 8);
    t.r.core.prompt(t.s, "插一句😀", &mut t.r.lp);
    t.asked(false, 9);
    t.cancel();
    assert_eq!(kinds(&t.r.log_lines(t.s)).split_off(18), ["user", "assistant", "tool", "early", "user", "end"]);
    assert!(t.r.core.withdraw(t.s, &mut t.r.lp).is_none());
    assert_eq!(t.r.undo(t.s).as_deref(), Some("插一句😀"));
    t.r.same_reopened(t.s);
}

/// 光聊天，换到窗口更小的模型。上次说过不会变短的，窗口变了重新数：历史长到该合了，合好了照压。
#[test]
fn a_smaller_window_is_counted_again() {
    let mut t = two("f-flat-window", |n, _| Canned::whole(told(5000, text_reply(&format!("第{n}轮的结论😀。").repeat(300)))));
    (opt::TAIL_TOKENS.set(0), opt::HISTORY.set(20));
    (0..4).for_each(|k| t.say(&format!("第 {k} 句")));
    assert!(t.compact(""));
    t.rest();
    assert!(t.folds().is_empty() && !t.compact(""));
    opt::CONTEXT.set(WINDOW / 4);
    assert!(t.compact(""));
    t.gate.give(0, summary(FIRST));
    t.rest();
    assert_eq!((t.folds().len(), t.earlies().len()), (1, 1));
}

/// 历史比新换的窗口还大：一次只合一部分，写摘要的请求自己放得下；停下来等它，合好了再发。没有合成的照发，对方说太长；下一次说话再合。
#[test]
fn a_history_larger_than_the_window_is_merged_in_parts() {
    for bad in [0, 1] {
        let mut t = two(&format!("f-shrunk-{bad}"), move |n, _| Canned::whole(match n {
            12 if bad == 1 => long(LONG),
            _ => told(if n < 12 { n as u64 * 2200 } else { 5000 }, text_reply(&format!("第{n}轮的结论😀。").repeat(if n < 12 { 400 } else { 1 }))),
        }));
        (opt::TAIL_TOKENS.set(1000), opt::HISTORY.set(20), opt::CONTEXT.set(1_000_000));
        (0..12).for_each(|k| t.say(&format!("第 {k} 句")));
        opt::CONTEXT.set(16_000);
        if bad == 1 {
            t.gate.give(0, REFUSED.to_vec());
            t.say("换了以后");
            assert!(t.error().contains("no longer fits") && t.earlies().is_empty(), "{}", t.error());
        }
        t.gate.give(bad, summary(FIRST));
        t.say("再说一句");
        // 剩下的还是太长：接着合下一部分，这一次在后台。
        t.asked(true, 2 + bad);
        let ask = field(&t.sent().1[bad], &["messages", "0", "content"]);
        assert!((16_000..16_000 * 4).contains(&ask.len()) && t.at() == At::Writing, "{} {:?}", ask.len(), t.sizes());
        assert_eq!((t.error().as_str(), t.earlies().len()), ("-", 1));
        assert!(t.past().contains(FIRST) && t.past().contains("第11轮的结论"), "{}", t.past());
    }
}

/// 主请求当场就被说太长，这一回合到此为止，不会再发：后台那一份不等下一次主请求，这时就轮到它。
#[test]
fn the_background_request_goes_out_when_the_main_one_failed_at_once() {
    let mut t = long_past("f-hasty-long", 5, calm_after(99));
    drop(unkeep(0, &mut t.r.core.sessions[0], &mut t.r.lp));
    *t.fake.hasty.lock().unwrap() = [vec![], long(LONG)].into();
    t.r.core.prompt(t.s, "接着干", &mut t.r.lp);
    t.r.spin(|core, _| core.sessions[0].gist.is_some() && matches!(core.sessions[0].st, St::Req(_)));
    let t0 = fmt::mono_ms();
    while !t.fake.hasty.lock().unwrap().is_empty() {
        assert!(fmt::mono_ms() - t0 < 60_000, "没有接上");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    t.rest();
    assert!(t.error().contains("no longer fits"), "{}", t.error());
    t.asked(true, 1);
}

// —— 人在会话里设的窗口（`/context`）——

/// 回合当中设小了：下一次请求以前照平常的办法压缩，最大输出收到剩下的，也不会是 0；正在等的那一次不受影响。
#[test]
fn a_window_made_smaller_by_hand_compacts_before_the_next_request() {
    let mut t = two("f-cap", |n, _| Canned::whole(match n {
        0 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        1 => told(33_000, text_reply("第一轮说完了😀")),
        2 => told(34_000, call_reply(&[("go", "shell", &gated("echo 好了"))])),
        _ => told(9000, text_reply("好😀")),
    }));
    opt::CONTEXT.set(1_000_000);
    say_most(&mut t, 384_000);
    t.r.core.prompt(t.s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t.r.core.prompt(t.s, "第二句😀", &mut t.r.lp);
    t.r.spin(|_, seen| seen.iter().any(|l| l.contains("/go InProgress title=\"")));
    t.untouched();
    t.r.core.set_window(t.s, 40_000);
    assert_eq!(t.r.core.fold_line(t.s), 32_000);
    t.finish();
    t.swapped("");
    let most = limits(&t).0;
    assert!(most[..3] == [384_000; 3] && (4096..40_000).contains(&most[3]), "{most:?}");
    assert_eq!((t.r.core.window(t.s), t.error().as_str()), (40_000, "-"));
}

/// 请模型写摘要的那一次请求也不超过人设的窗口：放不下的不请，只留标题，请求照样发得出去。放得下的照写。
#[test]
fn a_summary_that_does_not_fit_the_window_set_by_hand_is_not_asked_for() {
    for (k, cap, sums) in [(0, 45_000, 1), (1, 20_000, 0)] {
        let mut t = two(&format!("f-cap-sum{k}"), |n, swapped| Canned::whole(match n {
            0 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
            1 => told(38_000, call_reply(&[("go", "shell", &gated("echo 好了"))])),
            // 摘要请了，还没有换上：再发就放不下了，等它。
            2 if !swapped => told(41_500, call_reply(&[("small", "shell", &shell_args("echo 短的", ""))])),
            _ => told(5000, text_reply("都做完了😀")),
        }));
        opt::CONTEXT.set(1_000_000);
        say_most(&mut t, 384_000);
        t.gate.give(0, summary(FIRST));
        t.r.core.prompt(t.s, "一句", &mut t.r.lp);
        t.r.spin(|_, seen| seen.iter().any(|l| l.contains("/go InProgress title=\"")));
        t.r.core.set_window(t.s, cap);
        t.finish();
        t.rest();
        assert_eq!((t.sent().1.len(), t.folds().len(), t.error().as_str()), (sums, 1, "-"), "{cap}");
        t.swapped(if sums > 0 { FIRST } else { "" });
        // 用掉的加上要写的，都在窗口以内。
        assert!(limits(&t).1.iter().all(|&m| m > 0 && 38_000 + m <= cap as u64 + 500), "{:?}", limits(&t));
    }
}

/// 学到过的窗口比人设的小：设的时候再试一次，又被拒了就照对方说的走，不反复被拒；人设的比学到的小，用人设的。
#[test]
fn a_window_larger_than_the_real_one_is_refused_once() {
    let mut t = two("f-cap-learned", |n, _| Canned::whole(match n {
        0 => told(2000, call_reply(&[("big", "shell", &shell_args(BIG, ""))])),
        1 => told(33_000, text_reply("第一轮说完了😀")),
        2 => long(LONG_39K),
        _ => told(9000, text_reply("好😀")),
    }));
    opt::CONTEXT.set(0);
    let s = t.s;
    t.r.core.set_window(s, 100_000);
    t.r.core.prompt(s, "第一句", &mut t.r.lp);
    t.r.pump(ended);
    t.r.core.prompt(s, "第二句", &mut t.r.lp);
    t.finish();
    assert_eq!((t.r.core.window(s), t.r.core.windows(s).0, t.folds().len(), t.sizes(), t.error().as_str()), (39_000, 100_000, 1, (4, 0), "-"));
    t.r.core.prompt(s, "第三句😀", &mut t.r.lp);
    t.finish();
    assert_eq!((t.sizes().0, t.r.core.window(s)), (5, 39_000));
    for (n, now) in [(20_000, 20_000), (39_000, 39_000), (50_000, 50_000), (0, 0)] {
        t.r.core.set_window(s, n);
        assert_eq!(t.r.core.window(s), now, "{n}");
    }
}

// —— 换模型 ——

/// 几个模型共用一个假服务，各照请求体的长度（四个字节一个 token）收：超了自己的窗口就回 `refusal`。「折」是折叠历史的代理，报的总是 6000。一轮读
/// `n` 份约 6.7k token 的，说「接着说」就只答一句。
fn models(name: &str, n: usize, windows: &'static [(&'static str, u64)], refusal: &'static str) -> Two {
    let mains = AtomicU32::new(0);
    let fake = serve(move |req, _| Canned::whole({
        let all = String::from_utf8_lossy(req);
        let body = all.split_once("\r\n\r\n").map_or("", |b| b.1);
        let (model, len) = (field(body, &["model"]), body.len() as u64 / 4);
        let window = windows.iter().find(|w| w.0 == model).unwrap().1;
        let used = if model == "折" { 6000 } else { len };
        if len > window {
            if refusal == LONG { long(LONG) } else { status(400, "", &format!(r#"{{"error":{{"message":"{refusal}"}}}}"#)) }
        } else if is_summary(body) {
            summary("摘要😀")
        } else if last_message(body).1.contains("接着说") {
            told(used, text_reply("好😀"))
        } else {
            let k = mains.fetch_add(1, Ordering::Relaxed) as usize;
            told(used, if k < n { call_reply(&[(&format!("c{k}"), "shell", &shell_args("printf '%0.s字' $(seq 9000)", ""))]) } else { text_reply("读完了😀") })
        }
    }));
    let mut r = rig(name, &fake, false);
    (opt::CONTEXT.set(0), opt::LINE.set(80), opt::SPARE_TOKENS.set(4096));
    let s = r.new_session();
    let mut t = Two { r, s, fake, gate: Arc::default() };
    t.switch(windows[0]);
    t
}

impl Two {
    /// 换成 `model`，它的窗口有这么大。同 [`Core::set_model`]，不用配置文件。
    fn switch(&mut self, (model, window): (&str, u64)) {
        let core = &mut self.r.core;
        let mut route = (**core.sessions[self.s.0 as usize].route(&core.conf)).clone();
        (route.model, route.window) = (model.into(), window as u32);
        let s = &mut core.sessions[self.s.0 as usize];
        s.own = Some(Rc::new(route));
        s.anew();
    }

    /// 最近的一次主请求有多少 token，从第 `from` 次起最长的一次、被拒了几次。
    fn longest(&self, from: usize) -> u64 {
        self.sent().0[from..].iter().map(|b| b.len() as u64 / 4).max().unwrap_or(0)
    }

    /// 界面显示的、`/context` 说的、压缩照着的是同一个数。
    fn agrees(&self) -> u64 {
        let (log, i) = (self.r.core.log(self.s), self.s.0 as usize);
        let own = super::super::reported(log, super::super::told(log).1, &self.r.core.sessions[i].route(&self.r.core.conf).model);
        let mut shown = own.unwrap_or(7);
        self.r.core.shown(self.s, &mut shown);
        // 以后写下的是加上去的：各自除以四，差一个。
        assert!(shown.abs_diff(own.unwrap_or_else(|| self.r.core.used(i))) <= 1);
        assert_eq!(self.r.core.usage(self.s).0, self.r.core.used(i));
        shown
    }
}

/// 说完以后从折叠历史的代理换到窗口小的：照本地的历史估，换过去的头一次请求就是压过的，一次都不会被拒；它报了，就回到信它报的。小换大不压；换来换去，
/// 压过一次再换也一样；重开以后还是。
#[test]
fn another_model_does_not_trust_what_the_last_one_reported() {
    for reopen in [false, true] {
        let mut t = models(&format!("f-switch-{reopen}"), 14, &[("折", 1_000_000), ("小", 40_000), ("大", 400_000)], "bad request");
        t.r.core.prompt(t.s, "读", &mut t.r.lp);
        t.finish();
        assert_eq!((t.agrees(), t.folds().len()), (6000, 0));
        let sent = t.sent().0.len();
        t.switch(("小", 40_000));
        let (whole, real) = (t.agrees(), t.longest(sent - 1));
        // 估的和真的请求差不到百分之一：系统提示、工具说明都在里面。
        assert!(whole.abs_diff(real) < real / 100, "{whole} {real}");
        t.switch(("大", 400_000));
        assert_eq!(t.agrees(), whole);
        if reopen {
            t.s = t.r.reopen(t.s);
            t.switch(("大", 400_000));
            assert_eq!(t.agrees(), whole);
        }
        t.r.core.prompt(t.s, "接着说", &mut t.r.lp);
        t.finish();
        assert_eq!((t.folds().len(), t.sizes().1, t.error().as_str()), (0, 0, "-"), "放得下");
        assert!(t.agrees().abs_diff(whole) < 500 && t.r.core.sessions[t.s.0 as usize].stray.get().0 == 0, "它自己报过了");
        t.switch(("小", 40_000));
        let sent = t.sent().0.len();
        t.r.core.prompt(t.s, "接着说", &mut t.r.lp);
        t.finish();
        assert_eq!((t.folds().len(), t.error().as_str()), (1, "-"));
        assert!(t.longest(sent) < 40_000 && t.sent().0.len() == sent + 1, "一次都没有被拒：{}", t.longest(sent));
        assert_eq!(field(&t.folds()[0], &["for"]), "小");
        // 压过以后换回去，再换过来：检查点和它以后的都很短，不再压。
        for to in [("折", 1_000_000), ("小", 40_000), ("大", 400_000), ("小", 40_000)] {
            t.switch(to);
            assert!(t.agrees() < 12_000, "{to:?} {}", t.agrees());
            t.r.core.prompt(t.s, "接着说", &mut t.r.lp);
            t.finish();
            assert_eq!((t.folds().len(), t.error().as_str()), (1, "-"), "{to:?}");
        }
        t.r.same_reopened(t.s);
    }
}

/// 才说了一句话的，请求里几乎都是系统提示和工具说明：也算在里面。
#[test]
fn the_estimate_covers_the_tools() {
    let mut t = models("f-switch-tools", 0, &[("折", 1_000_000), ("小", 40_000)], "bad request");
    t.r.core.prompt(t.s, "读", &mut t.r.lp);
    t.finish();
    t.switch(("小", 40_000));
    let (used, real) = (t.r.core.whole(0), t.longest(0));
    assert!(real > 400 && used.abs_diff(real) < 50, "{used} {real}");
}

/// 对方说太长时写的窗口，比它自己刚收下过的还小的不信；别的模型收下过多长不算数。
#[test]
fn a_window_told_by_the_new_model_is_believed() {
    for (k, (to, window)) in [("乙", 40_000), ("甲", 100_000)].into_iter().enumerate() {
        let fake = serve(|_, n| Canned::whole(if n == 1 { long("maximum context length is 40000 tokens 😀") } else { told(50_000, text_reply("好😀")) }));
        let mut r = rig(&format!("f-told-window-{k}"), &fake, false);
        opt::CONTEXT.set(0);
        let s = r.new_session();
        let mut t = Two { r, s, fake, gate: Arc::default() };
        t.switch(("甲", 100_000));
        t.say("第一句");
        t.switch((to, 100_000));
        t.say("第二句");
        assert_eq!(t.r.core.window(t.s), window, "{to}");
    }
}

/// 折叠历史的代理自己，报多少信多少：历史再长也不替它压。
#[test]
fn a_model_is_trusted_about_itself() {
    let mut t = models("f-switch-own", 14, &[("折", 1_000_000)], "bad request");
    t.switch(("折", 40_000));
    t.r.core.sessions[0].stray.set((0, 0, 0));
    // 假服务照百万的收，会话以为只有四万。
    t.r.core.prompt(t.s, "读", &mut t.r.lp);
    t.finish();
    assert_eq!((t.folds().len(), t.sizes(), t.error().as_str(), t.agrees()), (0, (15, 0), "-", 6000));
}

/// 回答途中换：那条回答还是原来的模型写的、报的，看它自己那一行，不看先后。下一次请求以前就压好，没有被拒过。写摘要的时候换也一样，已经在写的照用。
#[test]
fn a_switch_in_the_middle_of_a_turn_is_seen_at_the_next_request() {
    let mut t = models("f-switch-live", 14, &[("折", 1_000_000), ("小", 40_000)], "bad request");
    t.r.core.prompt(t.s, "读", &mut t.r.lp);
    t.r.pump(|seen| seen.iter().filter(|l| l.contains(" Completed ")).count() >= 12);
    let sent = t.sent().0.len();
    t.switch(("小", 40_000));
    t.agrees();
    t.finish();
    assert_eq!(t.error(), "-");
    let small: Vec<u64> = t.sent().0[sent..].iter().filter(|b| field(b, &["model"]) == "小").map(|b| b.len() as u64 / 4).collect();
    assert!(!t.folds().is_empty() && !small.is_empty() && small.iter().all(|&n| n < 40_000), "{small:?}");
    assert_eq!(t.sizes().1, 0, "写摘要的请求自己就放不下，不白发");
    t.agrees();
    drop(t);
    let mut t = reach("f-switch-gist", At::Writing);
    t.switch(("乙", WINDOW as u64));
    assert_eq!(t.at(), At::Writing);
    t.gate.give(0, summary(FIRST));
    t.wait(At::Ready);
    t.finish();
    t.swapped(FIRST);
    assert_eq!((field(&t.folds()[0], &["for"]).as_str(), t.sizes().1), ("乙", 1));
}

/// 另一家的同名模型是另一个模型；旧日志的回答没有写是谁的，不信它；压缩的那一行没有写的照旧信。
#[test]
fn who_reported_is_read_from_the_row_itself() {
    let _one = ev::ONE.lock().unwrap_or_else(|e| e.into_inner());
    let row = |model: &str| format!(r#"{{"k":"assistant","text":"好","usage":{{"input":6000,"output":1}}{model},"ms":3,"at":1}}"#);
    let fold = |by: &str| format!(r#"{{"k":"compact","upto":0,"trigger":"auto","list":1,"summary":""{by},"before":9000,"after":300,"at":1}}"#);
    let rows = [(row(",\"model\":\"a/甲\""), true), (row(",\"model\":\"b/甲\""), false), (row(",\"model\":\"a/甲乙\""), false), (row(""), false),
        (fold(",\"for\":\"a/甲\""), true), (fold(",\"for\":\"b/甲\""), false), (fold(""), true), (r#"{"k":"assistant","text":"没有报"}"#.to_owned(), true)];
    for (k, (row, own)) in rows.iter().enumerate() {
        let mut log = log::Log::open(&test_dir(&format!("f-who-{k}")).join("log.jsonl"), &mut meter()).unwrap();
        log.put_raw(row.as_bytes(), &mut meter()).unwrap();
        let got = super::super::reported(&log, super::super::told(&log).1, "a/甲");
        assert_eq!(got, own.then_some(if row.contains("compact") { 300 } else if row.contains("usage") { 6001 } else { 0 }), "{row}");
    }
}

/// 认不出的 400：本地估的超出了窗口的，压一次再发；还不行的报它的原话，不接着压；没有超出的照旧报。别的状态码不走这里。
#[test]
fn a_refusal_that_says_nothing_is_taken_for_too_long_once() {
    // 自己报得少的模型，窗口又写小了：信它报的，所以没有先压。
    for (k, (code, always, big, folds, sent)) in [(400, false, true, 1, 4), (400, true, true, 1, 4), (400, true, false, 0, 3), (401, true, true, 0, 3), (402, true, true, 0, 3), (403, true, true, 0, 3), (429, true, true, 0, 3), (500, true, true, 0, 3)].into_iter().enumerate() {
        let mut t = two(&format!("f-vague-{k}"), move |n, swapped| Canned::whole(match n {
            0 => told(900, call_reply(&[("big", "shell", &shell_args(if big { "printf '%0.s字' $(seq 9000)" } else { "echo 短的" }, ""))])),
            1 => told(900, text_reply(&"第一轮说完了😀".repeat(20))),
            _ if always || !swapped => status(code, "", r#"{"error":{"message":"bad request 😀"}}"#),
            _ => told(900, text_reply("好😀")),
        }));
        (opt::CONTEXT.set(5000), opt::RETRIES.set(0));
        t.say("第一句");
        t.say("第二句");
        assert_eq!((t.folds().len(), t.sizes()), (folds, (sent, 0)), "{k}");
        if always {
            assert!(t.error().contains("bad request 😀") && !t.error().contains(TOO_LONG), "{k} {}", t.error());
        } else {
            assert_eq!(t.error(), "-");
        }
    }
}

/// 平常只开一个会话：不替以后的几个先占着地方。四个的长过分配器的一档，刚打开就多一页。
#[test]
fn one_session_takes_the_room_of_one() {
    let mut r = rig("f-seat", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    for n in 1..4 {
        r.new_session();
        assert_eq!((r.core.sessions.len(), r.core.sessions.capacity()), (n, n));
    }
}

/// 没有换过模型的：量一次读一次盘，和原来一样；界面每一帧问的一次都不读。换过的，日志没有变时也只算一次。
#[test]
fn asking_how_much_is_used_reads_no_more_than_before() {
    let mut t = models("f-reads", 3, &[("甲", 1_000_000), ("乙", 1_000_000)], "bad request");
    t.switch(("甲", 1_000_000));
    t.r.core.prompt(t.s, "读", &mut t.r.lp);
    t.finish();
    disk::wait();
    let core = &t.r.core;
    assert_eq!(core.sessions[0].stray.get(), (0, 0, 0), "报的就是它自己");
    // 一个进程里别的测试也在读：好几遍里最少的一遍才是自己的。
    let count = |f: &dyn Fn()| (0..50).map(|_| { let n = undo::reads(); f(); undo::reads() - n }).min().unwrap();
    let idle = count(&|| ());
    assert_eq!(count(&|| { core.used(0); }) - idle, peek::COUNTS as u64);
    assert_eq!(count(&|| { core.shown(t.s, &mut 7); }) - idle, 0);
    t.switch(("乙", 1_000_000));
    t.r.core.shown(t.s, &mut 7);
    // 又说了一句：照长度加上去，硬盘停住了也不等它。
    t.r.core.push_user(0, &"还没有回答的😀".repeat(500), "");
    disk::wait();
    let core = &t.r.core;
    assert_eq!(count(&|| { core.shown(t.s, &mut 7); }) - idle, 0);
    t.agrees();
}

/// 请求还在路上时换回去：换回去那一刻最后一条是它自己报的，路上那一条到了就不是了。
#[test]
fn a_reply_that_was_on_its_way_when_the_model_was_switched_back_is_not_trusted() {
    let mut t = models("f-switch-back", 3, &[("小", 60_000), ("折", 1_000_000)], "bad request");
    t.r.core.prompt(t.s, "读", &mut t.r.lp);
    t.finish();
    t.switch(("折", 1_000_000));
    t.r.core.prompt(t.s, "接着说", &mut t.r.lp);
    t.r.spin(|core, _| matches!(core.sessions[0].st, St::Req(_)));
    t.switch(("小", 60_000));
    t.agrees();
    t.finish();
    assert!(t.agrees() > 15_000, "{}", t.agrees());
}

/// 旧日志的回答没有写是哪个模型的；换了模型、那一轮没有走完程序就没了，换过这件事没有记下来：重开以后，显示的和压缩照着的还是同一个数。
#[test]
fn a_reopened_session_whose_last_reply_is_not_known_to_be_its_model_agrees() {
    for (k, by) in ["", r#","model":"折""#].into_iter().enumerate() {
        let mut t = models(&format!("f-switch-old{k}"), 3, &[("供应商/模型", 1_000_000)], "bad request");
        t.r.core.prompt(t.s, "读", &mut t.r.lp);
        t.finish();
        assert!(t.agrees() > 15_000);
        disk::wait();
        let at = t.r.core.sessions[0].dir.join("log.jsonl");
        let text = std::fs::read_to_string(&at).unwrap() + &format!(r#"{{"k":"assistant","text":"好😀","usage":{{"input":6000,"output":1}}{by},"ms":3,"at":1}}"#) + "\n";
        std::fs::write(&at, text).unwrap();
        t.s = t.r.reopen(t.s);
        assert!(t.agrees() > 15_000, "{k} {}", t.agrees());
    }
}

/// 压缩过、又换了模型的会话重开以后，还没有说话：压缩换掉的几行不算进去，报的和真的发出去的差不多。
#[test]
fn a_reopened_session_that_was_compacted_and_switched_counts_only_what_is_sent() {
    let mut t = models("f-switch-folded", 14, &[("小", 40_000), ("大", 400_000)], "bad request");
    t.switch(("小", 40_000));
    t.r.core.prompt(t.s, "读", &mut t.r.lp);
    t.finish();
    assert!(!t.folds().is_empty());
    t.switch(("大", 400_000));
    let was = t.agrees();
    t.s = t.r.reopen(t.s);
    t.switch(("大", 400_000));
    let now = t.agrees();
    let sent = t.sent().0.len();
    t.r.core.prompt(t.s, "接着说", &mut t.r.lp);
    t.finish();
    let real = t.longest(sent);
    // 检查点还没有数过多长，先不算它：只会少，不会把换掉的也算上。
    assert!(now <= was && now <= real && now > real / 10 * 9, "重开以前 {was}，以后 {now}，真的 {real}");
}

/// 收下过五万的模型，中间换别的用过，再换回来：它说只有四万，不信，也不记到以后去。
#[test]
fn a_window_smaller_than_the_model_took_before_a_switch_is_not_believed() {
    let fake = serve(|_, n| Canned::whole(if n == 2 { long("maximum context length is 40000 tokens 😀") } else { told(50_000, text_reply("好😀")) }));
    let mut r = rig("f-told-back", &fake, false);
    opt::CONTEXT.set(0);
    let s = r.new_session();
    let mut t = Two { r, s, fake, gate: Arc::default() };
    for (to, said) in [("乙", "第一句"), ("甲", "第二句"), ("乙", "第三句")] {
        t.switch((to, 100_000));
        t.say(said);
    }
    assert_eq!(t.r.core.window(t.s), 100_000);
}

// —— 图 ——

/// 三种接口的一条回答，报用了 `used`：有 `calls` 的看这几张图（各是编号），没有的说 `text`。
fn speaks(api: api::Api, used: u64, text: &str, calls: &[String]) -> Vec<u8> {
    let look = |f: &dyn Fn(usize, &str) -> Vec<String>| calls.iter().enumerate().flat_map(|(i, id)| f(i, id)).collect::<Vec<_>>();
    let args = r#"{"path":"图.png"}"#;
    match api {
        api::Api::Chat if calls.is_empty() => told(used, text_reply(text)),
        api::Api::Chat => told(used, call_reply(&calls.iter().map(|id| (&**id, "view", args)).collect::<Vec<_>>())),
        api::Api::Responses => {
            let reply = String::from_utf8(super::driver::answer(0, "", "", text, &calls.iter().map(|id| (&**id, "view", args)).collect::<Vec<_>>())).unwrap();
            // 分块的长度跟着变：位数一样才换。
            let was = r#""input_tokens":100,"output_tokens":20"#;
            assert!(reply.contains(was));
            let now = format!(r#""input_tokens":{used:<6},"output_tokens":0"#);
            let (a, b) = reply.split_once(was).unwrap();
            let (head, line) = a.rsplit_once("\r\n").map_or((a, ""), |x| x);
            let (rest, size) = head.rsplit_once("\r\n").unwrap();
            let size = usize::from_str_radix(size, 16).unwrap() + now.len() - was.len();
            format!("{rest}\r\n{size:x}\r\n{line}{now}{b}").into_bytes()
        }
        api::Api::Anthropic => {
            let mut e = vec![format!(r#"{{"type":"message_start","message":{{"usage":{{"input_tokens":{used},"output_tokens":0}}}}}}"#)];
            if !text.is_empty() {
                e.push(r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#.into());
                e.push(format!(r#"{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","text":{}}}}}"#, quote(text)));
                e.push(r#"{"type":"content_block_stop","index":0}"#.into());
            }
            e.extend(look(&|i, id| vec![
                format!(r#"{{"type":"content_block_start","index":{i},"content_block":{{"type":"tool_use","id":"{id}","name":"view","input":{{}}}}}}"#),
                format!(r#"{{"type":"content_block_delta","index":{i},"delta":{{"type":"input_json_delta","partial_json":{}}}}}"#, quote(args)),
                format!(r#"{{"type":"content_block_stop","index":{i}}}"#),
            ]));
            let why = if calls.is_empty() { "end_turn" } else { "tool_use" };
            e.push(format!(r#"{{"type":"message_delta","delta":{{"stop_reason":"{why}"}},"usage":{{"output_tokens":0}}}}"#));
            e.push(r#"{"type":"message_stop"}"#.into());
            sse(&e.iter().map(String::as_str).collect::<Vec<_>>())
        }
    }
}

/// 请求体里有几张图，去掉图的内容以后有多少 token。
fn pictures(body: &str) -> (u64, u64) {
    let b64: usize = body.split(";base64,").skip(1).map(|x| x.find('"').unwrap()).chain(body.split(r#""type":"base64""#).skip(1).map(|x| {
        let data = x.split_once(r#""data":""#).unwrap().1;
        data.find('"').unwrap()
    })).sum();
    let n = body.matches(";base64,").count() + body.matches(r#""type":"base64""#).count();
    (n as u64, (body.len() - b64) as u64 / 4)
}

/// 一次请求里最多几张图、最多多少 token；被拒的不算。
type Peak = Arc<Mutex<(u64, u64)>>;

/// 窗口 128k 的模型，一轮里每条回答看 `par` 张 1500×1000 的图，`n` 条以后说完。一张算 `each`。
fn gallery(name: &str, api: api::Api, (par, n, each): (usize, usize, u64)) -> (Two, Peak) {
    let (mains, peak) = (AtomicU32::new(0), Peak::default());
    let top = peak.clone();
    let fake = serve(move |req, _| Canned::whole({
        let all = String::from_utf8_lossy(req);
        let body = all.split_once("\r\n\r\n").map_or("", |b| b.1);
        let (pics, words) = pictures(body);
        let used = words + pics * each;
        if used > 128_000 {
            long(LONG)
        } else {
            let mut p = top.lock().unwrap();
            *p = (p.0.max(pics), p.1.max(used));
            if is_summary(body) {
                speaks(api, used, "<summary>看过哪些图😀</summary>", &[])
            } else {
                let i = mains.fetch_add(1, Ordering::Relaxed) as usize;
                let calls: Vec<String> = (0..par * (i < n) as usize).map(|p| format!("v{i}_{p}")).collect();
                speaks(api, used, if i < n { "" } else { "都看完了😀" }, &calls)
            }
        }
    }));
    let mut r = rig(name, &fake, false);
    (opt::CONTEXT.set(128_000), opt::LINE.set(80), opt::LEAST.set(20), opt::SPARE_TOKENS.set(4096));
    std::fs::write(r.dir.join("work/图.png"), crate::testkit::png(1500, 1000, 3000)).unwrap();
    let route = Route::to(fake.url(), "供应商/模型", "", "sk-测试");
    r.core.conf.route = match api { api::Api::Chat => route, api::Api::Responses => route.responses(None), api::Api::Anthropic => route.anthropic() }.into();
    r.core.conf.route.image.set(Image::Yes);
    let s = r.new_session();
    (Two { r, s, fake, gate: Arc::default() }, peak)
}

/// 一轮里看很多图：一张一张看一百张，一次六张看一百二十张，一次四十张（单这一批就超过平常留着的那一段）看两百张。三种接口都做得完。
/// 真的比估的少（别家的模型一张 1500）、比估的多三成的，也做得完。
#[test]
fn a_turn_that_looks_at_many_pictures_is_finished() {
    use api::Api::{Anthropic, Chat, Responses};
    // 官方的算法：⌈1500/32⌉×⌈1000/32⌉×1.2，⌈1500/28⌉×⌈1000/28⌉。
    let (blocks, patches) = (47 * 32 * 6 / 5, 54 * 36);
    let cases = [(Chat, 1, 100, blocks), (Chat, 6, 20, 1500), (Chat, 6, 20, blocks * 13 / 10), (Chat, 40, 5, blocks), (Responses, 6, 20, blocks), (Responses, 40, 5, blocks), (Anthropic, 1, 80, patches), (Anthropic, 40, 5, patches)];
    for (k, (api, par, n, each)) in cases.into_iter().enumerate() {
        let (mut t, peak) = gallery(&format!("f-pics{k}"), api, (par, n, each));
        t.r.core.prompt(t.s, "都看一遍", &mut t.r.lp);
        t.finish();
        let (pics, used) = *peak.lock().unwrap();
        assert_eq!(t.error(), "-", "{k}：{pics} 张 {used}");
        let looked = t.r.log_lines(t.s).iter().filter(|l| l.starts_with(r#"{"k":"tool""#) && l.contains("\"width\":1500")).count();
        assert_eq!(looked, par * n, "{k}");
        assert!(!t.folds().is_empty() && t.folds().len() <= n && used <= 128_000 && pics >= par as u64, "{k}：压 {} 次，{pics} 张 {used}", t.folds().len());
        let refused = t.fake.bodies().iter().filter(|b| { let (pics, words) = pictures(b); words + pics * each > 128_000 }).count();
        println!("{k}：压 {} 次，被拒 {refused} 次，最多 {pics} 张 {used}", t.folds().len());
        assert!(refused == 0 || each > blocks && refused <= t.folds().len(), "{k}：估得准的一次都没有被拒 {refused}");
        // 压完占多少，也算上留着的图。
        let after = t.folds().iter().map(|f| field(f, &["after"]).parse::<u64>().unwrap()).max().unwrap();
        println!("{k}：压完估 {after}，留着的一批 {}", 40 * each);
        assert!(par < 40 || after.abs_diff(40 * each) < 4 * each, "{k}：{after}");
        // 别的接口的长度，打开以后头一次发请求以前才照它重数。
        if matches!(api, Chat) {
            t.r.same_reopened(t.s);
        }
    }
}

/// 换成窗口小的，三百张图都要算：一次压缩里从头到尾，每一张只读一次盘。压完只留着还在历史里的几张。
#[test]
fn pictures_are_read_once_in_a_compaction() {
    let (mut t, _) = gallery("f-pics-reads", api::Api::Chat, (10, 30, 100));
    opt::CONTEXT.set(3_000_000);
    t.r.core.prompt(t.s, "都看一遍", &mut t.r.lp);
    t.finish();
    disk::wait();
    t.switch(("小", 30_000));
    t.r.core.sessions[0].route(&t.r.core.conf).image.set(Image::Yes);
    opt::CONTEXT.set(0);
    let was = undo::reads();
    t.r.core.prompt(t.s, "接着说", &mut t.r.lp);
    t.finish();
    let n = undo::reads() - was;
    println!("读了 {n} 次");
    assert_eq!((t.folds().len(), t.error().as_str()), (1, "-"));
    assert!((300..600).contains(&n) || !peek::COUNTS, "{n}");
    assert!(t.r.core.drawn.take().is_none_or(|l| l.all.len() < 100));
}

/// 系统提示占去八成五的窗口，剩下的放不下平常留着的那一段：看过的图也算省得下的，不会每看一张就压一次。
#[test]
fn pictures_beside_a_huge_prompt_are_not_compacted_one_by_one() {
    let (mut t, _) = gallery("f-pics-prompt", api::Api::Chat, (1, 40, 1804));
    t.r.core.conf.system = "规矩😀".repeat(108_000 * 4 / 10).into();
    t.r.core.prompt(t.s, "都看一遍", &mut t.r.lp);
    t.finish();
    println!("压 {} 次", t.folds().len());
    assert_eq!(t.error(), "-");
    assert!((1..=6).contains(&t.folds().len()), "{}", t.folds().len());
}

/// 存着的一张图，人贴进去的那一项。没有写宽高的（旧版更早的）是 0。
pub fn photo(r: &Rig, n: u32, (w, h): (u32, u32)) -> String {
    let blob = format!("{n:064x}");
    let at = r.dir.join("data/blobs").join(&blob[..2]);
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join(&blob), crate::testkit::png(w.max(9), h.max(9), 900)).unwrap();
    let size = if w > 0 { format!(r#""width":{w},"height":{h},"#) } else { String::new() };
    format!(r#"{{"name":"图片 {n}","path":"/原来/{n}.png","blob":"{blob}","type":"image/png",{size}"size":900}}"#)
}

/// 人贴的、还没有回答报过的图当场就算；三种接口各照各的；没有宽高的算至多的一张；文件没了的、模型看不了图的不算，换来换去都跟着变。
#[test]
fn pictures_count_as_soon_as_they_are_there() {
    let fake = serve(|_, _| Canned::whole(told(900, text_reply("看过了😀"))));
    let mut r = rig("f-pasted", &fake, false);
    let route = || Route::to(fake.url(), "供应商/模型", "", "sk-测试");
    r.core.conf.route = route().into();
    let s = r.new_session();
    r.talk(s, "先说一句");
    let plain = r.core.used(0);
    let images = [photo(&r, 1, (1500, 1000)), photo(&r, 2, (1500, 1000)), photo(&r, 3, (0, 0)), photo(&r, 4, (28, 29))];
    std::fs::remove_file(r.dir.join(format!("data/blobs/00/{:064x}", 2))).unwrap();
    let more = Said { text: "看[图片 1]😀".into(), images: images.join(","), ..Said::default() }.tail();
    r.core.push_user(0, "看[图片 1]😀", &more);
    let words = |r: &Rig| { let e = r.core.sessions[0].log.entries(); e[e.len() - 1].enc as u64 / 4 };
    for (api, want) in [(route(), 1804 + 4784 + 1), (route().responses(None), 1804 + 4784 + 1), (route().anthropic(), 1944 + 4784 + 2)] {
        r.core.conf.route = api.into();
        for (image, n) in [(Image::Yes, want), (Image::No, 0), (Image::Unsure, want), (Image::Refused, 0)] {
            r.core.conf.route.image.set(image);
            assert!(r.core.used(0).abs_diff(plain + words(&r) + n) <= 1, "{want} {n} {} {plain}", r.core.used(0));
        }
    }
}

/// 看过的图还留在历史里，换成窗口小、看得了图的模型：先压再发。看不了图的收得下，不压。
#[test]
fn a_smaller_model_that_sees_is_not_sent_every_picture() {
    let (mut t, _) = gallery("f-pics-switch", api::Api::Chat, (10, 4, 1804));
    t.r.core.prompt(t.s, "都看一遍", &mut t.r.lp);
    t.finish();
    assert_eq!(t.folds().len(), 0);
    opt::CONTEXT.set(0);
    let see = |t: &Two, yes| t.r.core.sessions[0].route(&t.r.core.conf).image.set(if yes { Image::Yes } else { Image::No });
    for (k, (model, yes, folds)) in [("瞎", false, 0), ("小", true, 1), ("瞎", false, 1), ("小", true, 1)].into_iter().enumerate() {
        t.switch((model, 40_000));
        see(&t, yes);
        t.agrees();
        let n = t.fake.bodies().len();
        t.r.core.prompt(t.s, "接着说", &mut t.r.lp);
        t.finish();
        assert_eq!((t.folds().len(), t.error().as_str()), (folds, "-"), "{k} {model}");
        let most = t.fake.bodies()[n..].iter().map(|b| pictures(b)).map(|(n, words)| n * 1804 + words).max().unwrap();
        assert!(most < 40_000, "{k} {model} {most}");
    }
}

/// 没有图的会话，读盘次数和以前一样；有图的，图报过以后也一样，没有报过的每行多读几次。
#[test]
fn pictures_already_reported_are_not_read_again() {
    let (mut t, _) = gallery("f-pics-reads", api::Api::Chat, (3, 2, 1804));
    t.r.core.prompt(t.s, "都看一遍", &mut t.r.lp);
    t.finish();
    disk::wait();
    let core = &t.r.core;
    let count = |f: &dyn Fn()| (0..50).map(|_| { let n = undo::reads(); f(); undo::reads() - n }).min().unwrap();
    let idle = count(&|| ());
    assert_eq!(count(&|| { core.used(0); }) - idle, peek::COUNTS as u64);
}

/// 压缩过的会话，最后一轮没有说完程序就没了，换了模型重开：马上 `/compact` 照压。检查点还没有数过多长，用量少算了它，不能因此当成没有可压的。
#[test]
fn compacting_by_hand_right_after_reopening_does_not_wait_for_the_checkpoint_to_be_counted() {
    let mut t = models("f-hand-reopened", 7, &[("小", 40_000), ("大", 25_000)], "bad request");
    for k in 0..6 {
        t.r.core.prompt(t.s, &format!("接着说 {k} {}😀", "长".repeat(9000)), &mut t.r.lp);
        t.finish();
    }
    t.r.core.prompt(t.s, "读", &mut t.r.lp);
    t.finish();
    disk::wait();
    let at = t.r.core.sessions[0].dir.join("log.jsonl");
    let text = std::fs::read_to_string(&at).unwrap();
    // 折叠历史的代理说的最后一条，报得很少；没有结束的那一行。
    let text = text[..text.rfind("{\"k\":\"end\"").unwrap()].to_owned() + "{\"k\":\"assistant\",\"text\":\"好😀\",\"usage\":{\"input\":600,\"output\":1},\"model\":\"折\",\"ms\":3,\"at\":1}\n";
    std::fs::write(&at, text).unwrap();
    t.s = t.r.reopen(t.s);
    t.switch(("大", 25_000));
    let had = t.folds().len();
    assert!(t.compact(""), "没有可压的？用了 {}", t.r.core.used(t.s.0 as usize));
    t.rest();
    assert_eq!(t.folds().len(), had + 1);
}

/// 压完换了模型，再撤掉压缩：前面的几行又都要发，用量跟着回去。撤掉的那一次还记在会话里，不能照它算。
#[test]
fn undoing_a_compaction_after_a_switch_counts_the_rows_again() {
    let mut t = models("f-switch-undone", 3, &[("小", 1_000_000), ("大", 1_000_000)], "bad request");
    t.say("读");
    t.say("接着说");
    opt::TAIL_TOKENS.set(10);
    let real = t.longest(0);
    assert!(t.compact(""));
    t.rest();
    t.switch(("大", 1_000_000));
    assert!(t.agrees() < real / 4);
    assert_eq!(t.r.core.undo(t.s, &mut t.r.lp).map(|s| s.flat()).as_deref(), Some(""));
    assert!(t.agrees().abs_diff(real) < real / 50, "{} {real}", t.agrees());
}

/// 请求还在路上时换回报过的那个模型，又打断：没有新的回答，显示的还是它报的，不留着估的往上加。
#[test]
fn switching_back_while_a_request_is_on_its_way_and_stopping_it_shows_what_was_reported() {
    let mut t = models("f-switch-back-stop", 3, &[("小", 1_000_000), ("大", 1_000_000)], "bad request");
    t.say("读");
    let own = t.agrees();
    t.switch(("大", 1_000_000));
    t.agrees();
    t.r.core.prompt(t.s, &"长长的一句😀".repeat(200), &mut t.r.lp);
    t.r.spin(|core, _| matches!(core.sessions[0].st, St::Req(_)));
    t.switch(("小", 1_000_000));
    let shown = |t: &Two| { let mut n = own; t.r.core.shown(t.s, &mut n); n };
    assert_eq!(shown(&t), own);
    t.r.core.cancel(t.s, &mut t.r.lp);
    t.r.spin(|core, _| matches!(core.sessions[0].st, St::Idle));
    assert_eq!(shown(&t), own);
}
