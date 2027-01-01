//! `phone/looping.rs` 的测试：循环和定时的通知，`/loop` 的每一种写法，当场开、当场停。属于 head 层。

use super::*;

/// 说「一秒」算这么多毫秒：最短的 60 秒就是 1.2 秒。
const SECOND: &str = "20";

/// 「约」就约下一次，「慢慢来」跑一条等 `go` 的命令。
fn clock(req: &[u8], n: usize) -> Reply {
    let all = String::from_utf8_lossy(req);
    let last = &all[all.rfind("\"role\":\"").unwrap()..];
    let said = |s: &str| last.contains(s);
    match () {
        _ if last.starts_with("\"role\":\"tool\"") => costs("好😀", 1000),
        _ if said("约一次") => runs(&[("schedule_wakeup", r#"{"delay_seconds":60,"prompt":"到了\n再看😀","reason":"等编译"}"#)]),
        _ if said("慢慢来") => runs(&[("shell", r#"{"command":"until [ -e go ]; do sleep 0.02; done","description":"等"}"#)]),
        _ => model(req, n),
    }
}

/// 循环的一条通知，下一次的时刻只看有没有。
fn state(line: &str) -> String {
    assert!(line.contains("\"_litemiyu/session/loop\""), "{line}");
    let one = at(line, &["params", "loop"]);
    let next = at(one, &["next"]);
    if next.is_empty() { one.into() } else { one.replace(next, "0") }
}

fn looped(id: &str, pace: &str, prompt: &str, more: &str, count: u32) -> String {
    format!("{{\"id\":\"{id}\",\"pace\":\"{pace}\",\"prompt\":{},\"auto\":false{more},\"held\":false,\"count\":{count}}}", quoted(prompt)).replace("\"pace\":\"fixed\",", "\"pace\":\"fixed\",\"every\":60,")
}

fn told(said: &str, notice: &str) -> String {
    meta(&chunk("agent_message_chunk", said), &format!("\"notice\":{{\"command\":\"loop\",{notice}}}"))
}

impl Editor {
    #[track_caller]
    fn clock(name: &str, fake: &Fake, more: &str) -> Editor {
        let dir = test_dir(name);
        settle_in(&dir, &fake.url(), more);
        app(&dir);
        std::fs::write(dir.join("second"), SECOND).unwrap();
        Editor::again(&dir)
    }
}

#[test]
fn a_loop_is_started_told_of_and_stopped() {
    let fake = serve(clock);
    let mut e = Editor::clock("phone-loop", &fake, "");
    let id = e.open();
    // 命令的清单里有它；还没有循环的不报。
    let named = e.aside("available_commands_update");
    e.any();
    assert!(named.ends_with("},{\"name\":\"loop\",\"description\":\"循环执行\",\"input\":{\"hint\":\"[[<间隔>] <要做的事> | off]\"}}]}"), "{named}");
    let done = |e: &mut Editor, text: &str| {
        let n = e.say(&id, text);
        let all = e.through(&format!("\"id\":{n},"));
        assert!(all.last().unwrap().contains("\"stopReason\":\"end_turn\"}"), "{all:?}");
        tidy(&all[0])
    };
    assert_eq!(done(&mut e, "/loop off"), told("没有运行中的循环", "\"result\":\"none\""));
    for bad in ["/loop 5m", " /loop 90s  "] {
        assert_eq!(done(&mut e, bad), told("请在间隔后输入要做的事", "\"result\":\"bad_params\""));
    }
    assert!(fake.texts().is_empty());
    // 比一分钟短的照一分钟；状态、回执、这一轮。
    let said = "看看 CI「过了没有」\n再报😀";
    let n = e.say(&id, &format!("/loop 5s {said}"));
    let first = state(&e.any());
    assert_eq!(first, looped("t1", "fixed", said, ",\"next\":0", 1));
    assert_eq!(tidy(&e.any()), told("循环已开始 · 每 1m · 看看 CI「过了没有」 再报😀", "\"result\":\"started\",\"pace\":\"fixed\",\"every\":60"));
    let all = e.through(&format!("\"id\":{n},"));
    let last = at(all.last().unwrap(), &["result"]).to_owned();
    assert_eq!(last, "{\"stopReason\":\"end_turn\",\"_meta\":{\"litemiyu\":{\"turn\":1}}}");
    // 到点：自己开一轮，交的次数多一次。
    let all = e.through("\"state\":\"ended\"");
    let news: Vec<_> = all.iter().filter(|l| l.contains("session/loop\"")).map(|l| state(l)).collect();
    assert_eq!(news, [looped("t1", "fixed", said, ",\"next\":0", 2)]);
    let line = "循环 · 看看 CI「过了没有」 再报😀";
    let cause = format!("\"causes\":[{{\"kind\":\"timer\",\"job\":\"t1\",\"title\":\"看看 CI「过了没有」 再报😀\",\"line\":{}}}]", quoted(line));
    assert!(all.iter().any(|l| l.contains("\"state\":\"started\"") && l.contains(&cause)), "{all:?}");
    // 停：先报没有了，再答；再停一次没有可停的。
    let (told_of, answer) = e.asks("_litemiyu/session/loop/stop", &format!("{{\"sessionId\":{id}}}"));
    assert_eq!((told_of.last().unwrap().as_str(), &*answer), ("_litemiyu/session/loop {\"loop\":null}", "{\"stopped\":true,\"said\":\"循环已停止\"}"));
    assert_eq!(e.asks("_litemiyu/session/loop/stop", &format!("{{\"sessionId\":{id}}}")), (vec![], "{\"stopped\":false,\"said\":\"没有运行中的循环\"}".into()));
    assert_eq!(e.on("\"没有\"", "session/loop/stop", ""), "-32002 \"会话不存在\" {\"sessionId\":\"没有\"}");
    // 停的时候又到了点的，那一轮照常说完；以后什么都没有来。
    std::thread::sleep(Duration::from_millis(500));
    let late: Vec<_> = e.from.try_iter().collect();
    assert!(!late.iter().any(|l| l.contains("\"state\":\"started\"") || l.contains("session/loop\"")), "{late:#?}");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(e.from.try_recv().is_err());
}

/// 三种节奏：由模型定的在这一轮里还没有下一次，收尾以后总有；模型自己约的到点就没有了。
#[test]
fn every_pace_has_its_own_shape() {
    let fake = serve(clock);
    let mut e = Editor::clock("phone-paces", &fake, "");
    let id = e.open();
    e.any();
    let n = e.say(&id, "/loop 盯着部署");
    let news = |mark: &str, e: &mut Editor| e.through(mark).iter().filter(|l| l.contains("session/loop\"")).map(|l| state(l)).collect::<Vec<_>>();
    assert_eq!(state(&e.any()), looped("t1", "dynamic", "盯着部署", "", 1));
    assert_eq!(tidy(&e.any()), told("循环已开始 · 由 AI 决定下一次执行的时间 · 盯着部署", "\"result\":\"started\",\"pace\":\"dynamic\""));
    e.through(&format!("\"id\":{n},"));
    assert_eq!(news("\"turn\":{\"parts\"", &mut e), [] as [String; 0]);
    let set = state(&e.any());
    assert_eq!(set, looped("t1", "dynamic", "盯着部署", ",\"next\":0", 1));
    // 光一个 `/loop`：换掉原来的。
    let n = e.say(&id, "/loop");
    let auto = state(&e.any());
    assert!(auto.starts_with("{\"id\":\"t2\",\"pace\":\"dynamic\",\"prompt\":\"No new instructions.") && auto.ends_with("\"auto\":true,\"held\":false,\"count\":1}"), "{auto}");
    assert_eq!(tidy(&e.any()), told("循环已开始 · 由 AI 决定执行的内容和时间", "\"result\":\"started\",\"pace\":\"auto\""));
    e.through(&format!("\"id\":{n},"));
    let n = e.say(&id, "/loop off");
    let all = e.through(&format!("\"id\":{n},"));
    let at_null = all.iter().position(|l| l.contains("\"loop\":null")).unwrap();
    assert_eq!(tidy(&all[at_null + 1]), told("循环已停止", "\"result\":\"stopped\""));
    // 模型约的一次。
    let n = e.say(&id, "约一次");
    assert_eq!(news(&format!("\"id\":{n},"), &mut e), [looped("t3", "once", "到了\n再看😀", ",\"next\":0", 0)]);
    let all = e.through("\"state\":\"ended\"");
    assert!(all.iter().any(|l| l.contains("\"loop\":null")) && all.iter().any(|l| l.contains("\"line\":\"定时触发 · 到了 再看😀\"")), "{all:?}");
    // 全部停下连它一起停。
    let n = e.say(&id, "约一次");
    news(&format!("\"id\":{n},"), &mut e);
    let (told_of, answer) = e.asks("_litemiyu/session/stop_all", &format!("{{\"sessionId\":{id}}}"));
    assert!(told_of.iter().any(|l| l.contains("\"loop\":null")) && answer.ends_with("\"loop\":true}"), "{told_of:?} {answer}");
}

/// 正忙的时候当场开、当场停：头一次跟着这一轮的下一次请求走，没有下一次的接着自己开一轮。
#[test]
fn a_loop_starts_at_once_in_the_middle_of_a_turn() {
    let fake = serve(clock);
    let mut e = Editor::clock("phone-loop-now", &fake, "");
    let id = e.open();
    e.any();
    let start = "session/loop/start";
    assert_eq!(e.on("\"没有\"", start, ",\"words\":\"看\""), "-32002 \"会话不存在\" {\"sessionId\":\"没有\"}");
    assert_eq!(e.on(&id, start, ",\"words\":\"看\""), "-32600 \"此会话没有正在进行的一轮\" {\"reason\":\"not_running\"}");
    let n = e.say(&id, "慢慢来");
    for bad in ["", ",\"words\":null", ",\"words\":5"] {
        assert_eq!(e.on(&id, start, bad), "-32602 \"「words」的值无效\" {\"field\":\"words\",\"reason\":\"bad_value\"}");
    }
    assert_eq!(e.on(&id, start, ",\"words\":\"5m \""), "-32602 \"请在间隔后输入要做的事\" {\"field\":\"words\",\"reason\":\"bad_params\"}");
    assert_eq!(e.on(&id, start, ",\"words\":\"off\""), "{\"said\":\"没有运行中的循环\",\"notice\":{\"command\":\"loop\",\"result\":\"none\"}}");
    let (told_of, answer) = e.asks(&format!("_litemiyu/{start}"), &format!("{{\"sessionId\":{id},\"words\":\"1m 看看 🚀\"}}"));
    assert_eq!(answer, "{\"said\":\"循环已开始 · 每 1m · 看看 🚀\",\"notice\":{\"command\":\"loop\",\"result\":\"started\",\"pace\":\"fixed\",\"every\":60}}");
    assert!(told_of.last().unwrap().contains("\"count\":1"), "{told_of:?}");
    // 命令完了，下一次请求带上，还是这一轮。
    std::fs::write(e.dir.join("work/go"), "").unwrap();
    let all = e.through(&format!("\"id\":{n},"));
    assert!(!all.iter().any(|l| l.contains("session/woke\"")), "{all:?}");
    assert!(fake.texts().last().unwrap().contains("看看 🚀"));
    let gone = e.asks("_litemiyu/session/loop/stop", &format!("{{\"sessionId\":{id}}}")).0;
    assert!(gone.last().unwrap().contains("\"loop\":null"), "{gone:?}");
    // 重开以后它是人敲的那一行。
    let (_, all, _) = e.reload(&id);
    let mine: Vec<_> = all.iter().filter(|l| l.contains("user_message_chunk")).map(|l| at(l, &["params", "update", "content", "text"]).to_owned()).collect();
    assert_eq!(mine, ["\"慢慢来\"", "\"/loop 1m 看看 🚀\""]);
}

/// 预设没有给定时的：清单里没有它，写了照平常的话交给模型。
#[test]
fn a_session_without_wakeups_has_no_loops() {
    let fake = serve(clock);
    let mut e = Editor::clock("phone-loop-off", &fake, "[presets.\"静\"]\nunlisted = \"on\"\n[presets.\"静\".features]\nschedule_wakeup = false\n");
    let (_, line) = e.call("session/new", &format!("{{\"cwd\":{},\"mcpServers\":[],\"_meta\":{{\"litemiyu\":{{\"preset\":\"静\"}}}}}}", quoted(&e.work())));
    let id = at(&line, &["result", "sessionId"]).to_owned();
    assert!(!e.aside("available_commands_update").contains("loop"));
    e.turn(&id, "/loop 5m 看");
    assert!(fake.texts().last().unwrap().contains("/loop 5m 看"));
    let why = "-32600 \"当前预设已关闭定时触发\" {\"reason\":\"loop_unavailable\"}";
    assert_eq!(e.on(&id, "session/loop/start", ",\"words\":\"看\""), why);
    assert_eq!(e.on(&id, "session/loop/stop", ""), "{\"stopped\":false,\"said\":\"没有运行中的循环\"}");
}

/// 挂着循环退出的，重开时说一声；挂着、没有到点的一次都不醒。
#[test]
fn a_waiting_loop_is_quiet_and_does_not_outlive_the_program() {
    let fake = serve(clock);
    let mut e = Editor::phone("phone-loop-quiet", &fake, "");
    let id = e.open();
    e.any();
    let n = e.say(&id, "/loop 2h 看看😀");
    e.through(&format!("\"id\":{n},"));
    e.through("\"turn\":{\"parts\"");
    // 安静十秒以后要放掉少用的代码，醒那一次。
    e.rests(3);
    let (mut e, all, _) = e.reload(&id);
    assert_eq!(tidy(all.last().unwrap()), told("循环已停止 · mi 已退出 · 输入 /loop 重新开始", "\"result\":\"closed\""));
    // 说过一句以后模型知道了，不再说。
    e.turn(&id, "你好");
    assert!(!e.reload(&id).1.iter().any(|l| l.contains("\"closed\"")));
}
