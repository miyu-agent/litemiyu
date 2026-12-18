//! ACP 会话的循环和定时触发（[`super::Looper`]，帮手七十二）：开、到点交、搁着欠一次再补交、停、AI 自己定节奏的没定下一次 25 分钟后再来、
//! `schedule_wakeup`、重放和现场写的那一行、回执。到点要等的照测试专用的口子 [`super::Looper::arm_in`] 起一条几十毫秒的定时器
//! （给人用的间隔下限还是 60 秒，[`lm2_core::schedule::WAKEUP_MIN`]）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use lm2_core::record::{self, read::Record};
use lm2_core::schedule::{self, Answer, Ask, parse};
use lm2_core::store::{self, Session};

use super::{Looper, Port, cause, closed, command, receipt};
use crate::json::Value;
use crate::remote::usage::Words;

fn scratch(name: &str) -> PathBuf {
    let dir = crate::settings::test_root().join(format!(
        "litemiyu-remote-looping-{}-{name}",
        std::process::id()
    ));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

/// 假的会话那一头：在不在跑一轮、落盘（真写进日志）、收到的样子。
struct Fake {
    busy: AtomicBool,
    log: Arc<lm2_core::store::Log>,
    told: Mutex<mpsc::Sender<u64>>,
    shown: Mutex<Vec<Value>>,
}

impl Port for Arc<Fake> {
    fn busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    fn facts(&self) -> Option<String> {
        Some("环境：现在 🕒".to_owned())
    }

    fn tell(&self, line: &[u8]) {
        let at = self.log.append(line).expect("写得进");
        let _ = self.told.lock().expect("锁").send(at as u64 + 1);
    }

    fn show(&self, now: Value) {
        self.shown.lock().expect("锁").push(now);
    }
}

fn setup(name: &str) -> (Session, Arc<Fake>, Arc<Looper>, mpsc::Receiver<u64>) {
    let root = scratch(name);
    let session = store::create(&root, "s1", &root, "fake/m1").expect("建得了");
    let (tx, rx) = mpsc::channel();
    let fake = Arc::new(Fake {
        busy: AtomicBool::new(false),
        log: Arc::clone(session.log()),
        told: Mutex::new(tx),
        shown: Mutex::new(Vec::new()),
    });
    let looper = Looper::new(Arc::clone(session.log()), Box::new(Arc::clone(&fake)));
    (session, fake, looper, rx)
}

fn rec(session: &Session, seq: u64) -> Record {
    let mut buf = Vec::new();
    session.read(seq as usize - 1, &mut buf).expect("读得到");
    Record::parse(&buf, true).expect("读得懂")
}

fn last_shown(fake: &Fake) -> Value {
    fake.shown
        .lock()
        .expect("锁")
        .last()
        .cloned()
        .unwrap_or_default()
}

fn loop_marks(session: &Session) -> Vec<(bool, bool)> {
    (1..=session.len() as u64)
        .map(|i| rec(session, i))
        .filter(|r| r.kind == record::read::Kind::Loop)
        .map(|r| (r.on, r.closed))
        .collect()
}

const WAIT: Duration = Duration::from_secs(5);

#[test]
fn a_fixed_loop_fires_now_then_on_time_and_stops_for_good() {
    let (session, fake, looper, told) = setup("fixed");
    let stopped = looper.order(
        &parse("5m 看看 CI 有没有过 🚀").expect("读得懂"),
        "/loop 5m 看看 CI 有没有过 🚀",
    );
    assert!(!stopped);
    // 开的那一刻当场交的那一次不落盘，交给这一句的那一轮记：记的是人敲的那一行。
    assert!(told.try_recv().is_err(), "开的那一次不经落盘叫醒");
    let line = looper.take_typed(Some("环境")).expect("暂存着");
    let first = Record::parse(&line, true).expect("读得懂");
    assert_eq!(first.typed.as_deref(), Some("/loop 5m 看看 CI 有没有过 🚀"));
    assert_eq!(first.text, "看看 CI 有没有过 🚀");
    assert!(looper.take_typed(None).is_none(), "只拿一次");
    let now = last_shown(&fake);
    assert_eq!(
        (now["id"].as_str(), now["pace"].as_str()),
        (Some("t1"), Some("fixed"))
    );
    assert_eq!(
        (now["every"].as_u64(), now["count"].as_u64()),
        (Some(300), Some(1))
    );
    assert!(
        now["next"]
            .as_i64()
            .is_some_and(|n| n > lm2_core::clock::now_ms())
    );
    assert_eq!(now["auto"], false);
    // 到点（测试的口子：几十毫秒）：闲着的落盘带环境，记的是原话、不带人敲的那一行。
    looper.arm_in(30);
    let seq = told.recv_timeout(WAIT).expect("到点交了");
    let fired = rec(&session, seq);
    assert_eq!(fired.woke.as_ref().map(|w| w.0.as_str()), Some("t1"));
    assert_eq!(fired.woke.as_ref().map(|w| w.1.as_str()), Some("fixed"));
    assert!(fired.typed.is_none());
    let mut raw = Vec::new();
    session.read(seq as usize - 1, &mut raw).expect("读得到");
    let raw = String::from_utf8(raw).expect("UTF-8");
    assert!(
        raw.contains("scheduled-task") && raw.contains("环境：现在"),
        "{raw}"
    );
    // 定时器线程先落盘叫醒、再推样子：等推来的到了再看（帮手一百四十二：门禁里读早过）。
    let end = Instant::now() + WAIT;
    while last_shown(&fake)["count"] != 2 && Instant::now() < end {}
    assert_eq!(last_shown(&fake)["count"], 2);
    // 停：交回停掉了，样子是 null，日志记着关了；之后不再到点。
    looper.arm_in(30);
    assert!(looper.stop());
    assert!(!looper.stop(), "没有了再停交回假");
    assert!(last_shown(&fake).is_null());
    assert!(
        told.recv_timeout(Duration::from_millis(300)).is_err(),
        "停了不再交"
    );
    assert_eq!(loop_marks(&session), vec![(true, false), (false, false)]);
}

#[test]
fn busy_turns_carry_no_facts_and_an_undo_holds_the_tick_until_settled() {
    let (session, fake, looper, told) = setup("held");
    looper.order(
        &parse("1h 整理一下笔记📒").expect("读得懂"),
        "/loop 1h 整理一下笔记📒",
    );
    looper.take_typed(None);
    // 正在跑一轮：落盘不带环境（下一次请求带上）。
    fake.busy.store(true, Ordering::SeqCst);
    looper.arm_in(20);
    let seq = told.recv_timeout(WAIT).expect("到点交了");
    let mut raw = Vec::new();
    session.read(seq as usize - 1, &mut raw).expect("读得到");
    assert!(
        !String::from_utf8_lossy(&raw).contains("环境"),
        "在跑的不带环境"
    );
    // 有一次撤回还能恢复：到点不交、搁着。
    fake.busy.store(false, Ordering::SeqCst);
    looper.settled(true);
    looper.arm_in(20);
    std::thread::sleep(Duration::from_millis(200));
    assert!(told.try_recv().is_err(), "搁着不交");
    assert_eq!(last_shown(&fake)["held"], true);
    // 撤回还能恢复的时候闲下来：照旧搁着。
    looper.settled(true);
    assert!(told.try_recv().is_err());
    // 开了新的一轮（撤回恢复不了了），一轮收尾闲下来：补交这一次。
    looper.started();
    fake.busy.store(true, Ordering::SeqCst);
    looper.settled(false);
    assert!(told.try_recv().is_err(), "在跑时不补交");
    fake.busy.store(false, Ordering::SeqCst);
    looper.settled(false);
    told.recv_timeout(WAIT).expect("补交了");
    assert_eq!(last_shown(&fake)["held"], false);
    assert!(looper.stop());
}

#[test]
fn a_dynamic_loop_comes_back_in_25_minutes_when_the_ai_sets_no_next_time() {
    let (_session, fake, looper, _told) = setup("dynamic");
    looper.order(
        &parse("盯着部署，好了告诉我 👀").expect("读得懂"),
        "/loop 盯着部署，好了告诉我 👀",
    );
    looper.take_typed(None);
    assert_eq!(last_shown(&fake)["pace"], "dynamic");
    assert!(last_shown(&fake)["next"].is_null(), "AI 还没定下一次");
    // 这一轮里 AI 定了下一次：循环接着开。
    let wakeups = looper.wakeups();
    let answer = wakeups.schedule(Ask::Wakeup {
        delay: 120,
        prompt: None,
    });
    assert!(matches!(answer, Ok(Answer::Woken { .. })));
    looper.settled(false);
    assert!(looper.active());
    // 换一次：交过、AI 没定下一次（出错、被打断的一轮也一样走到这里），闲下来时下一次定在 25 分钟后（主线 LP-1），循环接着开。
    looper.order(&parse("再盯一次 🔁").expect("读得懂"), "/loop 再盯一次 🔁");
    looper.take_typed(None);
    let before = lm2_core::clock::now_ms();
    looper.settled(false);
    let after = lm2_core::clock::now_ms();
    assert!(looper.active(), "没定下一次的不结束");
    let shown = last_shown(&fake);
    assert_eq!(shown["pace"], "dynamic");
    let next = shown["next"].as_i64().expect("报了下一次的时刻");
    let idle = 25 * 60 * 1000;
    assert!(
        (before + idle..=after + idle).contains(&next),
        "下一次在 25 分钟后：{next}（{before}～{after}）"
    );
    // 再闲一次（还是没定）：照旧是 25 分钟后，不叠加、不结束。
    looper.settled(false);
    assert!(looper.active());
    // 只有明确的停才结束：AI 带 stop。
    assert!(matches!(wakeups.schedule(Ask::Stop), Ok(Answer::Stopped)));
    assert!(!looper.active());
    assert!(last_shown(&fake).is_null());
}

#[test]
fn schedule_wakeup_without_a_loop_is_a_one_shot_and_fixed_loops_are_not_hers() {
    let (session, fake, looper, told) = setup("once");
    let wakeups = looper.wakeups();
    assert!(matches!(
        wakeups.schedule(Ask::Stop),
        Err(schedule::Refused::NoLoop)
    ));
    assert!(matches!(
        wakeups.schedule(Ask::Wakeup {
            delay: 60,
            prompt: None
        }),
        Err(schedule::Refused::NoPrompt)
    ));
    let answer = wakeups.schedule(Ask::Wakeup {
        delay: 60,
        prompt: Some("十分钟后看看日志 🧾".into()),
    });
    assert!(matches!(answer, Ok(Answer::Woken { .. })));
    assert_eq!(last_shown(&fake)["pace"], "once");
    assert_eq!(last_shown(&fake)["count"], 0, "还没交过");
    looper.arm_in(20);
    let seq = told.recv_timeout(WAIT).expect("到点交了");
    assert_eq!(
        rec(&session, seq).woke.map(|w| w.1),
        Some("once".to_owned())
    );
    assert!(!looper.active(), "交一次就没了");
    let end = Instant::now() + WAIT;
    while !last_shown(&fake).is_null() && Instant::now() < end {}
    assert!(last_shown(&fake).is_null());
    // 固定间隔的不归她停。
    looper.order(&parse("10m 喝水").expect("读得懂"), "/loop 10m 喝水");
    assert!(matches!(
        wakeups.schedule(Ask::Stop),
        Err(schedule::Refused::NoLoop)
    ));
    looper.order(&parse("off").expect("读得懂"), "/loop off");
    assert!(!looper.active());
}

#[test]
fn closing_stops_the_timer_and_the_next_load_says_it_stopped() {
    let (session, _fake, looper, told) = setup("closed");
    looper.order(
        &parse("2m 看看邮件📬").expect("读得懂"),
        "/loop 2m 看看邮件📬",
    );
    looper.arm_in(50);
    looper.close();
    assert!(
        told.recv_timeout(Duration::from_millis(300)).is_err(),
        "关了不再交"
    );
    super::left_running(session.log());
    let last = rec(&session, session.len() as u64);
    let words = Words::load("zh").expect("编进程序的字");
    assert_eq!(
        closed(&words, &last).as_deref(),
        Some("上次关闭窗口时循环和定时触发已停止，输入 /loop 可以重新开始循环")
    );
    assert!(closed(&words, &rec(&session, 1)).is_none());
}

#[test]
fn stopping_mid_turn_or_while_held_writes_what_loop_off_writes() {
    // 应用的「停止循环」（`_litemiyu/session/loop/stop`）在主线程上调 `stop`：一轮在跑、到点搁着时停，日志、样子同 `/loop off`。
    for (name, held) in [("busy", false), ("held", true)] {
        let (by_stop, fake_s, stopper, _ts) = setup(&format!("stop-{name}"));
        let (by_off, fake_o, offer, _to) = setup(&format!("off-{name}"));
        for (looper, fake) in [(&stopper, &fake_s), (&offer, &fake_o)] {
            looper.order(
                &parse("1h 写周报 📝").expect("读得懂"),
                "/loop 1h 写周报 📝",
            );
            looper.take_typed(None);
            fake.busy.store(true, Ordering::SeqCst);
            if held {
                looper.settled(true);
                looper.arm_in(20);
            }
        }
        if held {
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(last_shown(&fake_s)["held"], true);
        }
        assert!(stopper.stop());
        assert!(offer.order(&parse("off").expect("读得懂"), "/loop off"));
        assert_eq!(loop_marks(&by_stop), vec![(true, false), (false, false)]);
        assert_eq!(loop_marks(&by_stop), loop_marks(&by_off));
        assert!(last_shown(&fake_s).is_null() && last_shown(&fake_o).is_null());
        assert!(
            !stopper.active() && !stopper.stop(),
            "连停两次：第二次交回假"
        );
    }
}

#[test]
fn causes_read_like_the_terminal_line_and_receipts_like_the_terminal() {
    let words = Words::load("zh").expect("编进程序的字");
    let line = record::user_woke(
        "包好的",
        None,
        ("t3", schedule::Kind::Fixed),
        "看看 CI\n有没有过 ✅",
        None,
    );
    let rec = Record::parse(&line, true).expect("读得懂");
    let c = cause(&words, 7, &rec).expect("到点的");
    assert_eq!((c.kind, c.job.as_str(), c.seq), ("timer", "t3", 7));
    assert_eq!(c.line, "循环 · 看看 CI 有没有过 ✅");
    assert_eq!(c.title, "看看 CI\n有没有过 ✅");
    let once = record::user_woke("x", None, ("t1", schedule::Kind::Once), "看日志🧾", None);
    let once = Record::parse(&once, true).expect("读得懂");
    assert_eq!(
        cause(&words, 1, &once).expect("到点的").line,
        "定时触发 · 看日志🧾"
    );
    let auto = schedule::autonomous();
    let auto = record::user_woke("x", None, ("t2", schedule::Kind::Dynamic), auto, None);
    let auto = Record::parse(&auto, true).expect("读得懂");
    assert_eq!(
        cause(&words, 1, &auto).expect("到点的").line,
        "循环 · 由 AI 自己决定"
    );
    let typed = record::user_woke(
        "x",
        None,
        ("t1", schedule::Kind::Fixed),
        "喝水",
        Some("/loop 5m 喝水"),
    );
    let typed = Record::parse(&typed, true).expect("读得懂");
    assert!(cause(&words, 1, &typed).is_none(), "人敲的那一次照你说的话");
    assert_eq!(
        receipt("zh", &parse("5m 看看 CI\n有没有过").expect("读得懂"), false),
        "已开始循环：每 5m · 看看 CI 有没有过"
    );
    assert_eq!(
        receipt("zh", &parse("off").expect("读得懂"), false),
        "此会话没有循环。"
    );
    assert_eq!(
        receipt("en", &parse("off").expect("读得懂"), true),
        "Stopped this session's loops and scheduled continuations."
    );
    let cmd = command(&words);
    assert_eq!(cmd["name"], "loop");
    assert_eq!(cmd["description"], "循环执行");
    assert_eq!(cmd["input"]["hint"], "[[<间隔>] <要说的话> | off]");
}

#[test]
fn replay_shows_timer_lines_like_the_woke_notice_and_the_typed_line_as_said() {
    use crate::remote::replayed::Marks;
    let words = Words::load("zh").expect("编进程序的字");
    let typed = record::user_woke(
        "x",
        None,
        ("t1", schedule::Kind::Fixed),
        "看看 CI 🚀",
        Some("/loop 1m 看看 CI 🚀"),
    );
    let fired = record::user_woke("x", None, ("t1", schedule::Kind::Fixed), "看看 CI 🚀", None);
    let mut marks = Marks::default();
    let typed = Record::parse(&typed, true).expect("读得懂");
    let (sent, taken) = marks.read(&words, (1, &typed), (Some(1), false), &[]);
    assert!(sent.is_none() && !taken, "人敲的那一次照你说的话重放");
    let fired = Record::parse(&fired, true).expect("读得懂");
    let (_, taken) = marks.read(&words, (5, &fired), (Some(5), false), &[]);
    assert!(taken);
    let out = marks.finish().expect("发一条");
    assert_eq!(out["sessionUpdate"], "user_message_chunk");
    assert_eq!(out["content"]["text"], "循环 · 看看 CI 🚀");
    let cause = &out["_meta"]["litemiyu"]["woke"]["causes"][0];
    assert_eq!(
        (cause["kind"].as_str(), cause["job"].as_str()),
        (Some("timer"), Some("t1"))
    );
    assert_eq!(out["_meta"]["litemiyu"]["turn"], 5);
}

#[test]
fn undoing_a_looped_turn_brings_back_the_typed_line_and_nothing_for_a_timer_turn() {
    let (session, _fake, _looper, _told) = setup("undo");
    let log = session.log();
    let typed = record::user_woke(
        "包好的",
        None,
        ("t1", schedule::Kind::Fixed),
        "看看 CI 🚀",
        Some("/loop 1m 看看 CI 🚀"),
    );
    log.append(&typed).expect("写得进");
    log.append(&record::end("completed", None)).expect("写得进");
    let fired = record::user_woke(
        "包好的",
        None,
        ("t1", schedule::Kind::Fixed),
        "看看 CI 🚀",
        None,
    );
    log.append(&fired).expect("写得进");
    log.append(&record::end("completed", None)).expect("写得进");
    let first = crate::remote::undo::Turn {
        id: 1,
        from: 0,
        to: 2,
    };
    let said = crate::remote::undo::opening(log, &first);
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].text, "/loop 1m 看看 CI 🚀");
    let second = crate::remote::undo::Turn {
        id: 3,
        from: 2,
        to: 4,
    };
    assert!(
        crate::remote::undo::opening(log, &second).is_empty(),
        "到点交进来的不放回去"
    );
}

/// 一轮在跑时敲的 `/loop`（`_litemiyu/session/loop/start`，帮手一百二十一）：开的那一次当场照到点交的那样落盘、叫醒，记的是人敲的
/// 那一行，在跑的不带环境那几块（同终端在跑时敲）；只交一次；闲着的带环境；停的（`off`）不交。
#[test]
fn a_loop_started_while_a_turn_runs_lands_at_once() {
    let (session, fake, looper, told) = setup("start-busy");
    fake.busy.store(true, Ordering::SeqCst);
    let typed = "/loop 5m 看看 CI 有没有过 🚀";
    looper.order(&parse("5m 看看 CI 有没有过 🚀").expect("读得懂"), typed);
    assert!(looper.hand_typed());
    let seq = told.recv_timeout(WAIT).expect("当场落盘、叫醒");
    let first = rec(&session, seq);
    assert_eq!(first.typed.as_deref(), Some(typed));
    assert_eq!(first.text, "看看 CI 有没有过 🚀");
    let mut raw = Vec::new();
    session.read(seq as usize - 1, &mut raw).expect("读得到");
    assert!(
        !String::from_utf8_lossy(&raw).contains("环境"),
        "在跑的不带环境"
    );
    assert!(!looper.hand_typed(), "只交一次");
    assert!(looper.take_typed(None).is_none());
    fake.busy.store(false, Ordering::SeqCst);
    looper.order(
        &parse("1h 整理笔记📒").expect("读得懂"),
        "/loop 1h 整理笔记📒",
    );
    assert!(looper.hand_typed());
    let seq = told.recv_timeout(WAIT).expect("闲着的也交");
    raw.clear();
    session.read(seq as usize - 1, &mut raw).expect("读得到");
    assert!(
        String::from_utf8_lossy(&raw).contains("环境"),
        "闲着的带环境"
    );
    looper.order(&parse("off").expect("读得懂"), "/loop off");
    assert!(!looper.hand_typed(), "停的不交");
    assert!(told.try_recv().is_err());
}
