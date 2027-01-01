//! 撤回和重做（[`Core::undo`]、[`Core::redo`]）的测试（`session_tests.rs` 的一个子模块）。每撤一次都比两样：请求和撤掉的那几行从来没有过
//! 一样；重开以后和一直开着一样。
use super::jobs::{alive, bg, group};
use super::retry::cut_off;
use super::*;
use crate::core::log::tests::{any_log, dice};
use crate::net::http::BodySource;

/// 照一份日志拼出的整个请求体，压缩过的从头数一遍检查点。
pub fn body(log: &Log) -> String {
    let mut io = [0; 1024];
    let fold = log.entries().iter().rposition(|e| e.kind == log::COMPACT).and_then(|at| Fold::at(log, at)).map(|fold| {
        let mut list = List::new(fold);
        while body::tally(&mut list, log, &mut io).is_some() {}
        Fold { len: list.made, ..fold }
    });
    let mut plan = Plan::new(log, log.len(), fold, &Route::to(String::new(), "m", "", ""), 0, &"".into(), false, 0, None, "s", &mut io);
    let (mut all, mut out) = (Vec::new(), Vec::with_capacity(8192));
    // 一个 `Body` 至多读 `request.send_kb`：同发请求时一样，每一截另起一个。
    while Body::new(&mut plan, log).fill(&mut io, &mut out) {
        all.append(&mut out);
    }
    all.append(&mut out);
    // `valid` 不管字符串里的控制字符，供应商那边是要拒的。
    assert!(all.iter().all(|&b| b >= b' '));
    String::from_utf8(all).unwrap()
}

impl Rig {
    /// 刚撤过：日志只多了一条记录，从 `from` 行撤起；请求和只有前面那几行的日志一样。交回撤到了第几行。
    pub fn undone(&self, s: SessionId, before: &[String]) -> usize {
        let lines = self.log_lines(s);
        assert_eq!(lines[..before.len()], *before, "日志只追加");
        let from: usize = field(&lines[before.len()], &["skip", "0", "0"]).parse().unwrap();
        assert_eq!(lines[before.len()], format!(r#"{{"k":"withdraw","skip":[[{from},{}]]}}"#, before.len()));
        let path = self.dir.join("front.jsonl");
        std::fs::write(&path, lines[..from].iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        assert_eq!(body(self.core.log(s)), body(&Log::open(&path, &mut meter()).unwrap()));
        from
    }

    /// 停下来的时候另开一份看（没有 `meta.json`，全照日志）：日志的索引、标题、工作目录、带过的事实、排着的回报、请求都和一直开着的
    /// 一样。还在跑的后台命令，重开以后算没了。
    pub fn same_reopened(&mut self, s: SessionId) {
        disk::wait();
        let (from, id) = (self.dir.join("data/sessions").join(self.core.id(s)), self.core.id(s).to_owned());
        let data = self.dir.join("copy");
        let to = data.join("sessions").join(&id);
        let _ = std::fs::remove_dir_all(&to);
        std::fs::create_dir_all(&to).unwrap();
        std::fs::copy(from.join("log.jsonl"), to.join("log.jsonl")).unwrap();
        if self.core.sessions[s.0 as usize].sub {
            // 子代理的标题、谁派的，只写在这里。
            std::fs::copy(from.join("meta.json"), to.join("meta.json")).unwrap();
        }
        let mut other = Core::with(Conf { data, ..Conf::default() });
        let (mut lp, mut events) = (Loop::new(), Vec::new());
        let opened = other.load_session(&id, &mut lp);
        // 一行也没有写过，又没有 `meta.json`：不当成会话。撤空了的不算，撤回也是一行。
        if self.core.log(s).len() == 0 {
            assert_eq!(opened.err(), Some("the session does not exist"));
            return;
        }
        let t = opened.unwrap();
        while other.loading(t) {
            lp.wait(&mut events);
            events.drain(..).for_each(|e| other.on_event(e, &mut lp, &mut |_, _| {}));
        }
        let (a, b) = (&self.core.sessions[s.0 as usize], &other.sessions[t.0 as usize]);
        assert_eq!((a.log.turns(), a.log.changed()), (b.log.turns(), b.log.changed()));
        let rows = |s: &Session| s.log.entries().iter().map(|e| (e.off, e.enc, e.n, e.kind, e.flags)).collect::<Vec<_>>();
        let (x, y) = (rows(a), rows(b));
        for i in 0..x.len().max(y.len()) {
            assert_eq!(x.get(i), y.get(i), "第 {i} 行：{:?}", self.log_lines(s).get(i));
        }
        assert_eq!((&a.facts, a.taught, &a.preview), (&b.facts, b.taught, &b.preview));
        assert!(a.facts[prompt::ENV].is_empty() || a.cwd == b.cwd, "{:?} {:?}", a.cwd, b.cwd);
        assert_eq!(body(&a.log), body(&b.log));
        let runs: Vec<u32> = self.core.jobs.iter().filter(|j| j.session == s.0).map(|j| j.n).collect();
        let sent = self.core.kids.iter().filter(|k| k.works_for(s.0 as usize)).map(|k| k.n);
        let said = |n: &Note| match &n.words {
            Words::Here(text) => (text.clone(), n.tail.clone(), n.quiet),
            _ => panic!("停下来的时候没有还没写进日志的信、报告"),
        };
        // 别的会话发来的，重开以后排在回报后面。
        let notes = |s: &Session, gone: &[u32]| {
            let (peers, jobs): (Vec<_>, Vec<_>) = s.notes.iter().partition(|n| n.peer());
            jobs.into_iter().filter(|n| !gone.contains(&n.job().unwrap())).chain(peers).map(said).collect::<Vec<_>>()
        };
        assert_eq!(notes(a, &[]), notes(b, &runs.iter().copied().chain(sent).collect::<Vec<_>>()));
        // 用的预设，连会话记着的那一格。
        assert_eq!((a.off, &a.rest[..a.cut]), (b.off, &b.rest[..b.cut]));
        // 还在跑的，启动它的那一行都没有撤掉。
        let started = |n: &u32| (0..a.log.len()).any(|l| a.log.entries()[l].kind == log::TOOL && self.core.job_no(s, l as u32) == *n);
        assert!(runs.iter().all(started), "{runs:?}");
        assert!(a.wake.is_none() || awaited(&a.log).is_some(), "还挂着的，模型看得到约它的那一行");
    }

    /// 说一句，跑到停下。
    pub fn talk(&mut self, s: SessionId, text: &str) {
        self.core.prompt(s, text, &mut self.lp);
        self.settle(s);
    }

    /// 跑到停下，也没有要自己开回合的话排着。
    pub fn settle(&mut self, s: SessionId) {
        let i = s.0 as usize;
        self.spin(|core, _| !core.busy(s) && !core.sessions[i].roused());
        disk::wait();
    }

    pub fn undo(&mut self, s: SessionId) -> Option<String> {
        let (before, busy) = (self.log_lines(s), self.core.busy(s));
        let said = self.core.undo(s, &mut self.lp);
        if said.is_some() && !busy {
            self.undone(s, &before);
            self.same_reopened(s);
        } else {
            assert_eq!(self.log_lines(s), before);
        }
        said.map(|s| s.flat())
    }

    pub fn redo(&mut self, s: SessionId) {
        assert!(self.core.redo(s, &mut self.lp) && self.core.busy(s));
        self.settle(s);
        self.same_reopened(s);
    }
}

/// 每一句都先跑一条命令再回答的假模型。
pub fn busy_model() -> Fake {
    serve(|req, _| Canned::whole(if last_message(&body_of(req)).0 == "tool" { text_reply("做完了😀") } else { call_reply(&[("c1", "shell", &shell_args("echo 好", ""))]) }))
}

#[test]
fn undo_goes_back_one_turn_at_a_time_to_an_empty_session() {
    let fake = busy_model();
    let mut r = rig("u-back", &fake, false);
    r.core.conf.user[0] = "小林😀".into();
    r.core.who = introduce(&mut r.core.conf);
    let s = r.new_session();
    assert!(r.undo(s).is_none(), "空会话没有可撤的");
    assert!(!r.core.redo(s, &mut r.lp));
    r.talk(s, "第一句，结尾是中文");
    r.talk(s, "第二句\n两行，结尾是表情😀");
    assert_eq!(r.undo(s).as_deref(), Some("第二句\n两行，结尾是表情😀"));
    let meta = |r: &Rig| std::fs::read_to_string(r.dir.join("data/sessions").join(r.core.id(s)).join("meta.json")).unwrap();
    assert_eq!((field(&meta(&r), &["turns"]), field(&meta(&r), &["preview"])), ("1".into(), "第一句，结尾是中文".into()));
    assert_eq!(r.undo(s).as_deref(), Some("第一句，结尾是中文"));
    assert_eq!((field(&meta(&r), &["turns"]), field(&meta(&r), &["preview"])), ("0".into(), "".into()));
    assert!(r.undo(s).is_none(), "撤到空了");
    // 撤到空再说：和新会话的头一句一样，带着事实，标题照它的。
    r.talk(s, "重新说，结尾是中文");
    let bodies = fake.bodies();
    assert_eq!(json::get(&bodies[4], &["messages", "2"]).map(|m| m.0), None);
    assert!(last_message(&bodies[4]).1.starts_with("The local machine runs ") && last_message(&bodies[4]).1.contains("\n<user>\nname: 小林😀\n</user>\n"), "{}", bodies[4]);
    assert_eq!(field(&meta(&r), &["preview"]), "重新说，结尾是中文");
    r.same_reopened(s);
}

#[test]
fn redo_asks_the_same_again_and_drops_the_first_answer() {
    let fake = busy_model();
    let mut r = rig("u-redo", &fake, false);
    let s = r.new_session();
    r.talk(s, "垫一句");
    let text = "看：贴的一段😀";
    let images = r#"{"name":"图\\片]😀","path":"/没有/图.png"},{"name":"图片 2"}"#;
    r.core.say(s, Said { text: text.into(), pasted: vec![(9, text.len(), 0)], images: images.into(), ..Said::default() }, &mut r.lp);
    r.settle(s);
    for n in 1..=3 {
        r.redo(s);
        let bodies = fake.bodies();
        assert_eq!((bodies.len(), &bodies[2 + 2 * n], &bodies[3 + 2 * n]), (4 + 2 * n, &bodies[2], &bodies[3]), "两次请求都逐字节一样");
    }
    // 又撤回来，贴的字、图还是贴的。
    let said = r.core.undo(s, &mut r.lp).unwrap().one();
    assert_eq!((said.text.as_str(), said.pasted, said.images.as_str()), (text, vec![(9, text.len(), 0)], images));
    r.same_reopened(s);
}

/// 手机应用一次撤到前面某一轮的开头：和一次一次地撤到那里一样，请求、还看得到的几行、再给一遍的回报都是。日志是随便拼的，有压缩、清空、回报、到点的。
#[test]
fn going_back_several_turns_at_once_is_the_same_as_one_by_one() {
    let fake = busy_model();
    let mut r = rig("u-jump", &fake, false);
    let (mut rnd, mut jumps) = (dice(20_261_228), 0);
    for _ in 0..40 {
        // 编号是照先后起的，回报说的是前面起的一条。
        let (mut n, mut raw) = (0, turn("头一句，结尾是中文", 3));
        for l in String::from_utf8_lossy(&any_log(&mut rnd, 4000)).split_inclusive('\n') {
            let Some((head, rest)) = l.split_once("\"job\":\"j") else {
                raw += &if rnd(2) == 0 { l.replacen("\"list\":1,", "\"trigger\":\"clear\",", 1) } else { l.into() };
                continue;
            };
            let own = l.starts_with("{\"k\":\"tool\"");
            n += own as usize;
            if n > 0 {
                raw += &format!("{head}\"job\":\"j{}{}", if own { n } else { 1 + rnd(n) }, &rest[rest.find('"').unwrap()..]);
            }
        }
        let raw = raw.into_bytes();
        let first = r.open_with(&raw);
        r.spin(|core, _| !core.loading(first));
        let turns = r.core.log(first).turns();
        for &t in turns.iter().rev().take(4) {
            // 每打开一份，前一份就关了。
            let mut seen = [false, true].map(|once| {
                let s = r.open_with(&raw);
                r.spin(|core, _| !core.loading(s));
                let (len, rev, mut steps) = (r.core.log(s).len(), r.core.log(s).rev(), 0);
                if once {
                    steps += r.core.edit(s, (rev, t as u32), &mut r.lp) as u32;
                } else {
                    while r.core.log(s).turns().last().is_some_and(|&l| l >= t) && r.core.undo(s, &mut r.lp).is_some() {
                        steps += 1;
                    }
                }
                let x = &r.core.sessions[s.0 as usize];
                let rows: Vec<_> = x.log.entries()[..len].iter().map(|e| (e.kind, e.n, e.flags)).collect();
                let notes: Vec<_> = x.notes.iter().map(|n| (n.tail.clone(), n.quiet)).collect();
                (steps, rows, notes, x.log.turns(), body(&x.log), x.preview.clone(), x.wake.is_some())
            });
            // 一次一次撤的越过了那里：随便拼的日志里有压缩以后没有话就结束的一轮，真的不会有。
            if t > 0 && seen[0].1[..t].iter().zip(&seen[1].1).any(|(a, b)| a != b) {
                continue;
            }
            jumps += (seen[0].0 > 1) as u32;
            let steps = core::mem::replace(&mut seen[0].0, 1);
            assert_eq!(seen[0], seen[1], "撤到第 {t} 行，{steps} 次");
        }
    }
    assert!(jumps > 20, "{jumps}");
}

/// 手机应用一次撤到清空以前，硬盘写不进去：几轮和清空一起撤掉，不会只撤掉清空。
#[test]
fn going_back_past_a_clear_is_one_step_even_when_nothing_can_be_written() {
    let fake = busy_model();
    let mut r = rig("u-jump-full", &fake, false);
    let s = r.open_with(&[turn("头一句", 1), turn("第二句，结尾是中文", 1)].concat().into_bytes());
    r.spin(|core, _| !core.loading(s));
    r.core.clear(s, &mut r.lp).unwrap();
    let log = |r: &Rig| r.core.log(s).turns().len();
    assert_eq!(log(&r), 3);
    while r.core.log(s).out().busy(false) {
        std::thread::yield_now();
    }
    r.core.sessions[s.0 as usize].log.only_read(true);
    let at = (r.core.log(s).rev(), 0);
    assert!(r.core.edit(s, at, &mut r.lp));
    assert_eq!(log(&r), 0);
}

/// 手机应用列后台的几项，只读回报正文后面的几格：正文多长、里面写着什么都一样；几格比头一次读的长也找得到。
#[test]
fn the_end_of_a_report_is_read_without_its_text() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("j-ending", &fake, false);
    let more = |title: &str| format!("\"job\":\"j1\",\"title\":\"{title}\",\"report\":\"done\",\"agent\":true,\"ms\":5,\"at\":9}}");
    let odd = r#"\\\",\"job\":\"j9\",\"report\":\"aborted\"😀"#;
    for text in ["短".to_string(), "中文😀".repeat(9000), odd.repeat(900)] {
        for title in ["查一查😀".to_string(), "长标题".repeat(700)] {
            let row = format!("{{\"k\":\"user\",\"text\":\"{text}\",{}\n", more(&title));
            let s = r.open_with(&[turn("头一句", 1), row].concat().into_bytes());
            r.spin(|core, _| !core.loading(s));
            let last = r.core.log(s).entries().iter().rposition(|e| e.kind == log::USER).unwrap();
            assert_eq!(r.core.job_ending(s, last), format!("{{{}", more(&title)));
        }
    }
}

/// `/edit`：先看一眼原话，日志一个字不动；改好了才撤，撤到的地方和 `/undo` 一样，贴的、图还是原来的，开循环的那一句是当初打的命令。最后
/// 一轮不是人开的没有可改的；看过以后又有别的回合的，从那一句起一起撤；那一句已经不在了的不撤。
#[test]
fn the_latest_words_go_only_once_they_were_changed() {
    let fake = busy_model();
    let mut r = rig("u-edit", &fake, false);
    let s = r.new_session();
    assert!(r.core.latest(s).is_none(), "还没说过话");
    r.talk(s, "垫一句");
    let text = "看：贴的一段😀";
    let images = r#"{"name":"图\\片]😀","path":"/没有/图.png"}"#;
    r.core.say(s, Said { text: text.into(), pasted: vec![(9, text.len(), 0)], images: images.into(), ..Said::default() }, &mut r.lp);
    assert!(r.core.latest(s).is_none(), "正忙着");
    r.settle(s);
    let lines = r.log_lines(s);
    let (at, said) = r.core.latest(s).unwrap();
    let said = said.one();
    assert_eq!((said.text.as_str(), said.pasted, said.images.as_str()), (text, vec![(9, text.len(), 0)], images));
    assert_eq!((r.log_lines(s), at.1), (lines.clone(), 5));
    assert!(r.core.edit(s, at, &mut r.lp) && !r.core.busy(s));
    r.undone(s, &lines);
    assert!(!r.core.edit(s, at, &mut r.lp), "已经撤掉了");
    r.talk(s, "改过了，结尾是中文");
    let last = fake.bodies().pop().unwrap();
    assert!(last.contains("改过了，结尾是中文") && last.contains("垫一句") && !last.contains("贴的一段"), "{last}");
    r.same_reopened(s);
    // 后来到点自己开了一轮。
    let due = "{\"k\":\"user\",\"text\":\"到点，结尾是中文\",\"woke\":\"t1\"}\n{\"k\":\"assistant\",\"text\":\"好😀\"}\n{\"k\":\"end\",\"reason\":\"completed\"}\n";
    let s = r.open_with([&turn("头一句", 3), &turn("后一句", 3), due].concat().as_bytes());
    r.spin(|core, _| !core.loading(s));
    let (at, lines) = ((r.core.log(s).rev(), 3), r.log_lines(s));
    assert!(r.core.latest(s).is_none());
    assert!(r.core.edit(s, at, &mut r.lp));
    r.undone(s, &lines);
    r.same_reopened(s);
    // 说完以后到的回报不是人说的，不放进去。
    let told = "{\"k\":\"user\",\"text\":\"看看，结尾是中文\"}\n{\"k\":\"assistant\",\"text\":\"好😀\"}\n{\"k\":\"user\",\"text\":\"命令结束了\",\"job\":\"j1\",\"title\":\"跑😀\",\"reason\":\"exited\",\"exit\":0,\"ms\":1}\n{\"k\":\"assistant\",\"text\":\"知道了\"}\n{\"k\":\"end\",\"reason\":\"completed\"}\n";
    let s = r.open_with(told.as_bytes());
    r.spin(|core, _| !core.loading(s));
    assert_eq!(r.core.latest(s).unwrap().1.flat(), "看看，结尾是中文");
    // 开循环的那一句。
    let opened = "{\"k\":\"user\",\"text\":\"看，结尾是中文\",\"typed\":\"/loop 5m 看😀\",\"woke\":\"t7\",\"pace\":\"5m\"}\n{\"k\":\"assistant\",\"text\":\"好😀\"}\n{\"k\":\"end\",\"reason\":\"completed\"}\n";
    let s = r.open_with(opened.as_bytes());
    r.spin(|core, _| !core.loading(s));
    assert_eq!(r.core.latest(s).unwrap().1.flat(), "/loop 5m 看😀");
}

/// 撤掉中途插的一句、改一改再说，模型还没做事就打断：和平常一样撤得回来，前面的步骤留着。回答说到一半时插的不撤。
#[test]
fn what_was_said_after_undoing_the_middle_of_a_turn_can_be_withdrawn() {
    let cmd = gated("echo 好");
    let fake = serve(move |_, n| match n {
        0 => Canned::whole(call_reply(&[("c1", "shell", &cmd)])),
        1 => Canned::whole(text_reply("知道了😀")),
        4 => stalled(&[HALF_TEXT]),
        _ => Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true },
    });
    let asked = |n: usize| fake.requests.lock().unwrap().iter().filter(|q| !q.is_empty()).count() == n;
    let mut r = rig("u-again", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "先跑命令", &mut r.lp);
    r.pump(started);
    r.core.prompt(s, "插的", &mut r.lp);
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.settle(s);
    assert_eq!(r.undo(s).as_deref(), Some("插的"));
    for n in 3..5 {
        r.core.prompt(s, "插的，改过😀", &mut r.lp);
        r.pump(|_| asked(n));
        r.core.cancel(s, &mut r.lp);
        r.settle(s);
        let before = r.log_lines(s);
        assert_eq!(r.core.withdraw(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("插的，改过😀"));
        r.undone(s, &before);
        r.same_reopened(s);
    }
    let seen: Vec<u8> = r.core.log(s).entries().iter().filter(|e| e.kind != log::OTHER).map(|e| e.kind).collect();
    assert_eq!(seen, [log::USER, log::ASSISTANT, log::TOOL]);
    r.core.prompt(s, "讲个故事", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("说到一半")));
    r.core.prompt(s, "插的，结尾是中文", &mut r.lp);
    r.pump(|_| asked(6));
    r.core.cancel(s, &mut r.lp);
    r.settle(s);
    assert!(r.core.withdraw(s, &mut r.lp).is_none());
}

/// 一次请求一起带上的几句算一句；回合中途、模型说过话以后插的算另一句，之前的调用和结果留着。
#[test]
fn words_said_in_the_middle_of_a_turn_are_taken_back_on_their_own() {
    let cmd = gated("echo 好");
    let fake = serve(move |req, _| Canned::whole(if body_of(req).contains("tool_call_id") { text_reply("知道了😀") } else { call_reply(&[("c1", "shell", &cmd)]) }));
    let mut r = rig("u-middle", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "先跑命令", &mut r.lp);
    r.pump(started);
    r.core.prompt(s, "插的甲", &mut r.lp);
    r.core.prompt(s, "插的乙，结尾是中文", &mut r.lp);
    // 还在等命令的先退回来，一次一句，后说的在前，日志不动；重做不了。
    assert_eq!([r.undo(s), r.undo(s)], ["插的乙，结尾是中文", "插的甲"].map(|s| Some(s.to_string())));
    assert!(r.undo(s).is_none() && !r.core.redo(s, &mut r.lp) && r.core.busy(s));
    r.core.prompt(s, "插的丙😀", &mut r.lp);
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.settle(s);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "tool", "user", "assistant", "end"]);
    r.redo(s);
    let bodies = fake.bodies();
    assert_eq!((bodies.len(), &bodies[2]), (3, &bodies[1]));
    assert_eq!(r.undo(s).as_deref(), Some("插的丙😀"));
    let seen: Vec<u8> = r.core.log(s).entries().iter().filter(|e| e.kind != log::OTHER).map(|e| e.kind).collect();
    assert_eq!(seen, [log::USER, log::ASSISTANT, log::TOOL], "这一轮停在中间，没有结束行");
    // 接着说一句又撤掉，还是到这里；再撤才到开头。
    r.talk(s, "换一句");
    assert_eq!(r.undo(s).as_deref(), Some("换一句"));
    assert_eq!(r.undo(s).as_deref(), Some("先跑命令"));
    assert!(r.undo(s).is_none());

    // 头一句还没回答就又说了一句：两句跟着一次请求走，一起撤、一起重做。
    let fake = serve(|_, n| if n == 0 { Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true } } else { Canned::whole(text_reply("好")) });
    let mut r = {
        drop(r);
        rig("u-both", &fake, false)
    };
    let s = r.new_session();
    r.core.prompt(s, "甲😀", &mut r.lp);
    r.pump(|_| fake.requests.lock().unwrap().iter().any(|q| !q.is_empty()));
    r.core.prompt(s, "乙", &mut r.lp);
    r.settle(s);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "user", "assistant", "end"]);
    r.redo(s);
    let bodies = fake.bodies();
    assert_eq!(bodies[2], bodies[1]);
    assert_eq!(kinds(&r.log_lines(s)[5..]), ["user", "user", "assistant", "end"]);
    assert_eq!(r.undo(s).as_deref(), Some("甲😀\n\n乙"));
}

/// 撤掉的回合里启动的后台命令整组杀掉、不再回报；更早的不动，它的回报落在撤掉的几行里的，跟着下一次请求再给一遍。
#[test]
fn background_commands_go_with_the_turn_that_started_them() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(match said.lines().last().and_then(|l| l.strip_prefix("放")) {
            Some(n) if role == "user" => call_reply(&[("c1", "shell", &bg(&format!("echo 第{n}条😀; {}", wait_for(&format!("over{n}")))))]),
            _ => text_reply("知道了"),
        })
    });
    let mut r = rig("u-jobs", &fake, false);
    let s = r.new_session();
    r.talk(s, "放1");
    r.talk(s, "放2");
    let pid = |r: &Rig, line: usize| group(&field(&r.log_lines(s)[line], &["output"]));
    let (one, two) = (pid(&r, 2), pid(&r, 7));
    assert!(alive(one) && alive(two));
    assert_eq!(r.undo(s).as_deref(), Some("放2"));
    // 杀了以后不当场等它。
    r.reaped(two);
    assert!(alive(one) && r.core.jobs.len() == 1);
    std::fs::write(r.dir.join("work/over2"), "").unwrap();
    // 前一条的回报在下一轮里来：撤掉那一轮，下一次请求再给一遍；重做也一样。
    r.talk(s, "放3");
    std::fs::write(r.dir.join("work/over1"), "").unwrap();
    r.spin(|core, _| core.jobs.len() == 1);
    r.settle(s);
    let report = |r: &Rig| r.log_lines(s).iter().filter(|l| l.contains("command-ended job=\\\"j1\\\"")).count();
    assert_eq!(report(&r), 1);
    // 回报自己开的那一轮：没有人的话可放回；重做就是拿那条回报再开一轮。
    r.redo(s);
    assert_eq!((report(&r), r.core.sessions[0].notes.len()), (2, 0));
    assert_eq!(r.undo(s).as_deref(), Some(""));
    assert_eq!(r.core.sessions[0].notes.len(), 1);
    assert_eq!(r.undo(s).as_deref(), Some("放3"));
    assert_eq!((r.core.jobs.len(), r.core.sessions[0].notes.len()), (0, 1));
    r.idle_for(100);
    assert!(!r.core.busy(s), "不叫醒");
    r.talk(s, "说一句");
    assert_eq!(report(&r), 3);
    let (_, content) = last_message(fake.bodies().last().unwrap());
    assert!(content.contains("说一句\n<command-ended job=\"j1\"") && content.contains("第1条😀\n</command-ended>"), "{content}");
    r.same_reopened(s);
    assert!(!r.log_lines(s).iter().any(|l| l.contains("command-ended job=\\\"j2\\\"") || l.contains("command-ended job=\\\"j3\\\"")));
}

/// 撤掉的回合里约的定时取消，更早约的照常；到点开的那一轮也能撤、能重做。
#[test]
fn a_wakeup_goes_with_the_turn_that_set_it() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(match said.lines().last() {
            Some("约一个") if role == "user" => call_reply(&[("w1", "schedule_wakeup", &wake_args("60", "看看 CI😀"))]),
            _ => text_reply("好"),
        })
    });
    let mut r = rig("u-wake", &fake, false);
    let s = r.new_session();
    r.talk(s, "约一个");
    assert!(r.waits(s));
    assert_eq!(r.undo(s).as_deref(), Some("约一个"));
    assert!(!r.waits(s), "不到点了");
    r.talk(s, "约一个");
    r.talk(s, "别的话");
    assert_eq!(r.undo(s).as_deref(), Some("别的话"));
    assert!(r.waits(s), "前一轮约的不动");
    r.due(s);
    r.spin(|core, _| core.sessions[0].wake.is_none());
    r.settle(s);
    let woke = |r: &Rig| r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"user""#) && l.contains(r#""woke":"t"#)).cloned().collect::<Vec<_>>();
    r.redo(s);
    let two = woke(&r);
    assert_eq!((two.len(), field(&two[0], &["text"]), field(&two[0], &["woke"])), (2, field(&two[1], &["text"]), field(&two[1], &["woke"])));
    assert_eq!(r.undo(s).as_deref(), Some(""), "到点的话不是人说的，不放回去");
    assert_eq!(r.undo(s).as_deref(), Some("约一个"));
}

/// 等着的定时没了（人停的、撤掉了到点的那一句或者改它的那一次、程序重开过），模型照日志还以为它在：跟着下一句话告诉它一次，
/// 不另开回合。它自己取消的、到过点的、连约它的那一句也撤掉了的，不说。
#[test]
fn a_wakeup_that_is_gone_is_told_once_with_the_next_words() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        let calls = [("约一个", wake_args("99999", "看看 CI😀")), ("到点的", wake_args("60", "到点了😀")), ("推迟", r#"{"delay_seconds":88888}"#.into()), ("取消它", r#"{"stop":true}"#.into())];
        Canned::whole(match calls.iter().find(|c| role == "user" && said.lines().any(|l| l == c.0)) {
            Some(c) => call_reply(&[("w1", "schedule_wakeup", &c.1)]),
            None => text_reply("好"),
        })
    });
    let mut r = rig("u-gone", &fake, false);
    // 说一句，交回日志里跟在它后面、不是人说的几行：正文和原因。这几行都在这一次的请求里。
    let told = |r: &mut Rig, s: SessionId, text: &str| {
        let n = r.log_lines(s).len();
        r.talk(s, text);
        let lines = r.log_lines(s);
        let got: Vec<(String, String)> = lines[n..].iter().filter(|l| l.starts_with(r#"{"k":"user""#) && l.contains(r#""woke":"t1""#)).map(|l| (field(l, &["text"]), field(l, &["reason"]))).collect();
        assert_eq!(field(&lines[n], &["text"]), text, "人的话在前面");
        let sent = last_message(fake.bodies().last().unwrap()).1;
        assert!(got.iter().all(|t| sent.contains(&t.0)), "{sent}");
        got
    };
    let stopped = [("<scheduled-task id=\"t1\" reason=\"stopped\">\nThe user stopped this.\n</scheduled-task>\n".to_string(), "stopped".to_string())];
    let aborted = [("<scheduled-task id=\"t1\" reason=\"aborted\">\n</scheduled-task>\n".to_string(), "aborted".to_string())];
    // 人停的。撤掉了告诉它的那一句，下次再说。
    let s = r.new_session();
    r.talk(s, "约一个");
    let sent = fake.bodies().len();
    assert!(r.core.stop(s, &mut r.lp));
    r.idle_for(50);
    assert_eq!((fake.bodies().len(), r.core.busy(s)), (sent, false), "不另开回合");
    assert_eq!(told(&mut r, s, "现在呢"), stopped);
    assert_eq!(told(&mut r, s, "再说"), []);
    r.redo(s);
    assert_eq!([r.undo(s), r.undo(s)], [Some("再说".into()), Some("现在呢".into())]);
    assert_eq!(told(&mut r, s, "又问"), stopped);
    r.redo(s);
    assert_eq!(r.log_lines(s).iter().filter(|l| l.contains("The user stopped this.")).count(), 4, "停的时候记下的一行，说了两次、重做一次：重做的带着原来那一行，不多说一遍");
    // 约它的那一句也撤掉了。
    assert_eq!([r.undo(s), r.undo(s)], [Some("又问".into()), Some("约一个".into())]);
    assert_eq!(told(&mut r, s, "现在呢"), []);
    // 改了时刻的那一句撤掉了，约它的那一句还在。
    let s = r.new_session();
    ["约一个", "推迟"].iter().for_each(|t| r.talk(s, t));
    assert_eq!((r.undo(s).as_deref(), r.core.standing(s).1), (Some("推迟"), None));
    assert_eq!(told(&mut r, s, "现在呢"), stopped);
    // 模型自己取消的，它知道；取消的那一句撤掉了，它又以为还在。
    let s = r.new_session();
    r.talk(s, "约一个");
    assert_eq!(told(&mut r, s, "取消它"), [], "同一轮里也不说");
    assert_eq!(told(&mut r, s, "现在呢"), []);
    assert_eq!([r.undo(s), r.undo(s)], [Some("现在呢".into()), Some("取消它".into())]);
    assert_eq!(told(&mut r, s, "现在呢"), stopped);
    // 到过点的，它知道；到点开的那一轮撤掉了，它又以为还在。
    let s = r.new_session();
    r.talk(s, "到点的");
    r.due(s);
    r.spin(|core, _| core.standing(s).1.is_none());
    r.settle(s);
    assert_eq!(told(&mut r, s, "现在呢"), []);
    assert_eq!([r.undo(s), r.undo(s)], [Some("现在呢".into()), Some("".into())]);
    assert_eq!(told(&mut r, s, "现在呢"), stopped);
    // 程序重开过。
    let s = r.new_session();
    r.talk(s, "约一个");
    let s = r.reopen(s);
    assert_eq!(told(&mut r, s, "现在呢"), aborted);
    let s = r.reopen(s);
    assert_eq!(told(&mut r, s, "再说"), []);
    ["约一个", "取消它"].iter().for_each(|t| r.talk(s, t));
    let s = r.reopen(s);
    assert_eq!(told(&mut r, s, "现在呢"), []);
}

/// 约过很多次以后，编号在人这一边的行里和事实放不进一格了：到过点的、告诉过的照样认得出，不会每一次请求都说一遍没了。
#[test]
fn a_wakeup_with_a_high_number_is_not_told_again() {
    let (r, m) = (rig("u-high", &serve(|_, _| Canned::whole(text_reply("好"))), false), &mut meter());
    for n in [2u16, 1023, 1024, 3000, 65535] {
        let set = format!("{{\"k\":\"tool\",\"id\":\"w1\",\"name\":\"schedule_wakeup\",\"ok\":true,\"output\":\"Next😀\",\"woke\":\"t{n}\"}}\n");
        let due = |n: u16, more: &str| format!("{{\"k\":\"user\",\"context\":\"The local machine runs 甲\\n<env time=\\\"乙\\\"/>\\n\",\"text\":\"到点，结尾是中文\",\"woke\":\"t{n}\"{more}}}\n");
        let gone = ",\"reason\":\"stopped\"";
        for (after, want) in [(String::new(), Some(n)), (due(n, ""), None), (due(n, gone), None), (due(1, ""), Some(n))] {
            let path = r.dir.join("high.jsonl");
            std::fs::write(&path, set.clone() + &after).unwrap();
            assert_eq!(awaited(&Log::open(&path, m).unwrap()), want.map(|n| (n, false)), "{n} {after}");
        }
    }
}

/// 开循环的一句、贴了图的一句，索引里记的不混：循环的编号是几都不算带着图，贴了图的不算开着循环（不然每说一句都告诉模型循环停了）。
#[test]
fn a_loop_and_a_picture_are_told_apart() {
    let (r, m) = (rig("u-loop-image", &serve(|_, _| Canned::whole(text_reply("好"))), false), &mut meter());
    let image = r#"{"k":"user","context":"<env time=\"乙\"/>\n","text":"看[图片 1]😀","images":[{"name":"图片 1","path":"/没有/图.png"}]}"#;
    for n in [1u16, 2, 3, 1023] {
        let opened = format!(r#"{{"k":"user","text":"看，结尾是中文","typed":"/loop 看","woke":"t{n}","pace":"auto"}}"#);
        let (due, ended) = (format!(r#"{{"k":"user","text":"到点","woke":"t{n}"}}"#), format!(r#"{{"k":"user","text":"结束了","job":"j{n}"}}"#));
        for (lines, pictured, on) in [
            (vec![image], vec![true], None),
            (vec![&*opened, image], vec![false, true], Some((n, true))),
            (vec![image, &*opened, &*due, &*ended], vec![true, false, false, false], Some((n, true))),
        ] {
            let path = r.dir.join("mixed.jsonl");
            std::fs::write(&path, lines.join("\n") + "\n").unwrap();
            let log = Log::open(&path, m).unwrap();
            assert_eq!(log.entries().iter().map(|e| pics::pictured(e, log::USER)).collect::<Vec<_>>(), pictured, "{n}");
            assert_eq!(awaited(&log), on, "{n} {lines:?}");
        }
    }
}

/// 停了的后台命令、没了的定时跟着这一句话一起送，它们不是模型做的事：模型还没开口就打断，这一句照样撤得回来，下一句再带上它们。
#[test]
fn words_sent_along_with_what_was_stopped_can_be_withdrawn() {
    let start = bg("echo 起来了😀; sleep 300");
    let fake = serve(move |req, _| {
        let (role, said) = last_message(&body_of(req));
        if said.contains("别回") {
            return Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true };
        }
        let said = said.lines().next_back().filter(|_| role == "user");
        let wake = ("w1", "schedule_wakeup", wake_args("99999", "看看 CI😀"));
        let calls = [("定时", vec![&wake]), ("命令", vec![]), ("都要", vec![&wake])].into_iter().find(|c| Some(c.0) == said);
        Canned::whole(match calls {
            Some((what, mut calls)) => {
                let job = ("c1", "shell", start.clone());
                calls.extend((what != "定时").then_some(&job));
                call_reply(&calls.iter().map(|c| (c.0, c.1, c.2.as_str())).collect::<Vec<_>>())
            }
            None => text_reply("好"),
        })
    });
    for reopen in [false, true] {
        for (what, along) in [("定时", 1), ("命令", 1), ("都要", 2)] {
            let mut r = rig("u-along", &fake, false);
            let mut s = r.new_session();
            r.talk(s, what);
            if reopen {
                s = r.reopen(s);
            } else {
                assert!(r.core.stop(s, &mut r.lp));
                // 停了的命令收完了才排得上回报。
                r.spin(|core, _| core.jobs.is_empty());
            }
            // 连着撤两次：第二次的话也带着同样的几句。
            let mut sent = Vec::new();
            for _ in 0..2 {
                let (n, asked) = (r.log_lines(s).len(), fake.bodies().len());
                r.core.prompt(s, "别回，结尾是中文", &mut r.lp);
                r.pump(|_| fake.bodies().len() > asked);
                r.core.cancel(s, &mut r.lp);
                r.settle(s);
                let before = r.log_lines(s);
                assert_eq!(kinds(&before[n..]), [&["user"][..], &["user", "user"][..along], &["end"]].concat(), "{what} {reopen}");
                assert_eq!(r.core.withdraw(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("别回，结尾是中文"), "{what} {reopen}");
                assert_eq!(r.undone(s, &before), n);
                r.same_reopened(s);
                assert!(r.core.withdraw(s, &mut r.lp).is_none(), "撤过了");
                sent.push(last_message(fake.bodies().last().unwrap()).1.strip_prefix("别回，结尾是中文\n").unwrap().to_owned());
            }
            r.talk(s, "再说");
            sent.push(last_message(fake.bodies().last().unwrap()).1.strip_prefix("再说\n").unwrap().to_owned());
            assert!(sent[0].matches(" reason=\"").count() == along && sent.iter().all(|t| *t == sent[0]), "{what} {reopen} {sent:#?}");
            r.talk(s, "又说");
            assert_eq!(last_message(fake.bodies().last().unwrap()).1, "又说", "说过了的不再说");
        }
    }
    // 跟在后面的是到点的那一句，不撤：它只交一次，撤了就没了。
    let mut r = rig("u-along-due", &fake, false);
    let (s, asked) = (r.new_session(), fake.bodies().len());
    r.core.sessions[0].wake = Some(Wake { id: 1, given: 0, at: 0, prompt: "到点".into(), pace: Pace::Once, why: String::new() });
    r.core.prompt(s, "别回", &mut r.lp);
    r.core.on_event(Event { token: K_WAKE | s.0 }, &mut r.lp, &mut |_, _| {});
    r.pump(|_| fake.bodies().len() > asked);
    r.core.cancel(s, &mut r.lp);
    r.settle(s);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "user", "end"]);
    assert!(r.core.withdraw(s, &mut r.lp).is_none());
}

/// 日志前面几行在外面删掉以后，行号都变了：撤后一轮不会取消前一轮约的定时，撤到约它的那一轮才取消。
#[test]
fn a_wakeup_is_found_again_after_the_log_was_cut_from_outside() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(match said.lines().last() {
            Some("约一个") if role == "user" => call_reply(&[("w1", "schedule_wakeup", &wake_args("99999", "看看😀"))]),
            Some("后一句，结尾是中文") if role == "user" => call_reply(&[("c1", "shell", &shell_args("echo 好", ""))]),
            _ => text_reply("好"),
        })
    });
    let mut r = rig("u-cut-wake", &fake, false);
    let s = r.new_session();
    ["垫一", "垫二", "垫三", "约一个", "后一句，结尾是中文"].iter().for_each(|t| r.talk(s, t));
    let path = r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl");
    let all = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, all.split_inclusive('\n').skip(9).collect::<String>()).unwrap();
    // 这一下才重读日志，撤之前的行号对不上。
    assert_eq!(r.core.undo(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("后一句，结尾是中文"));
    assert!(r.core.sessions[0].wake.is_some());
    assert_eq!(r.undo(s).as_deref(), Some("约一个"));
    assert!(r.core.sessions[0].wake.is_none());
}

/// 断在半路又接上的回合：让模型接着说的那一句不是人说的，跟着整轮走。
#[test]
fn a_turn_that_was_cut_and_went_on_is_taken_back_whole() {
    let half = |n: usize| if n % 2 == 1 { let mut all = sse(&[HALF_TEXT, HALF_TEXT]); all.truncate(all.len() - 14); Canned::whole(all) } else { Canned::whole(text_reply("后一半")) };
    let fake = serve(move |_, n| half(n));
    let mut r = rig("u-cut", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    r.talk(s, "垫一句");
    for _ in 0..2 {
        r.talk(s, "说，结尾是中文");
        let lines = r.log_lines(s);
        assert!(lines.iter().any(|l| l.contains("<reply-cut>")), "{lines:#?}");
        assert_eq!(r.undo(s).as_deref(), Some("说，结尾是中文"));
        r.talk(s, "占掉一次好的");
        r.undo(s);
        // 奇数次请求是断的：对齐。
        if fake.bodies().len() % 2 == 0 {
            r.talk(s, "再占一次");
            r.undo(s);
        }
    }
}

/// 走完的一轮，回答有 `fill` 个字。
fn turn(text: &str, fill: usize) -> String {
    format!("{{\"k\":\"user\",\"text\":\"{text}\"}}\n{{\"k\":\"assistant\",\"text\":\"{}😀\"}}\n{{\"k\":\"end\",\"reason\":\"completed\"}}\n", "说".repeat(fill))
}

/// 撤回的记录和它撤掉的几行分在日志的几块里：一块一块扫完以后撤掉的不算数，接着撤也对。
#[test]
fn what_was_taken_back_stays_so_when_a_big_log_is_read_block_by_block() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("u-blocks", &fake, false);
    let log = [&turn("留着的", 30_000), &turn("撤掉的", 30_000), "{\"k\":\"withdraw\",\"skip\":[[3,6]]}\n", &turn("后来的，结尾是中文", 30_000)].concat();
    let s = r.open_with(log.as_bytes());
    let kind = |r: &Rig, i: usize| r.core.log(s).entries().get(i).map(|e| e.kind);
    let (mut counted, mut gone) = (false, false);
    while r.core.loading(s) {
        assert!(r.core.undo(s, &mut r.lp).is_none() && !r.core.redo(s, &mut r.lp), "没扫完的不撤");
        counted |= kind(&r, 3) == Some(log::USER);
        gone |= kind(&r, 3) == Some(log::OTHER);
        r.round();
    }
    assert!(counted && gone, "走到那条记录以前算数，以后不算");
    r.same_reopened(s);
    r.talk(s, "再说一句😀");
    let body = fake.bodies().remove(0);
    assert!(body.contains("留着的") && body.contains("后来的") && !body.contains("撤掉的"));
    for said in ["再说一句😀", "后来的，结尾是中文", "留着的"] {
        assert_eq!(r.undo(s).as_deref(), Some(said));
    }
    assert!(r.undo(s).is_none());
}

/// 随便什么先后：说、插话、打断、撤、重做、压缩、全部停下、刚说完就撤回、后台命令结束、到点、别的会话发来一句、开和停循环、重开。每停一次都和重开的一样，每撤一次请求都和那几行没有过一样。
/// 一半的轮次窗口很小，动不动就到线，对方也常说太长，写摘要的请求有写成的，也有出错、说到一半不说了的。
#[test]
fn undo_and_redo_in_any_order_leave_what_reopening_would() {
    let mut seed = std::env::var("YUJIAN_TEST_SEED").map_or(17, |s| s.parse::<u64>().unwrap());
    let mut rnd = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let (mut met, mut looped, mut lives) = (vec![0usize; 17], [0usize; 3], [0usize; 3]);
    for round in 0..4 {
        let (pick, over, long) = (rnd(1000), AtomicU32::new(0), Arc::new(AtomicU32::new(0)));
        let told = long.clone();
        let fake = serve(move |req, n| {
            let k = (n * 7919 + pick) % 11;
            if auto::is_summary(&body_of(req)) {
                return match k {
                    0..=5 => Canned::whole(auto::summary(&format!("摘要 {n}，结尾是中文"))),
                    6 | 7 => stalled(&[HALF_TEXT]),
                    8 => Canned::whole(text_reply("没有照格式写😀")),
                    9 => Canned::whole(call_reply(&[("c1", "shell", &shell_args("echo 不许跑", ""))])),
                    _ => Canned::whole(b"HTTP/1.1 401 X\r\nContent-Length: 0\r\n\r\n".to_vec()),
                };
            }
            // 隔几次报一次太长，一半说得出窗口有多大。
            if round % 2 == 1 && n % 9 == 4 {
                told.fetch_add(1, Ordering::Relaxed);
                return Canned::whole(auto::long(if n % 2 == 0 { "maximum context length is 1000 tokens" } else { "context_window 太长了😀" }));
            }
            Canned::whole(match k {
                _ if last_message(&body_of(req)).0 == "tool" && k > 2 || last_message(&body_of(req)).1.contains("</scheduled-task>") => text_reply("做完了😀"),
                // 循环里一半的时候定下一次，有时候停掉它。
                _ if last_message(&body_of(req)).1.contains("</loop-wakeup>") => match k {
                    0..=3 => call_reply(&[("w1", "schedule_wakeup", r#"{"delay_seconds":60}"#)]),
                    4 => call_reply(&[("w1", "schedule_wakeup", r#"{"stop":true}"#)]),
                    _ => text_reply("看过了，结尾是中文"),
                },
                0 | 5 => call_reply(&[("c1", "shell", &shell_args("sleep 0.03; echo 前台，结尾是中文", ""))]),
                1 | 6 | 9 => {
                    let n = over.fetch_add(1, Ordering::Relaxed);
                    call_reply(&[("c1", "shell", &bg(&format!("echo 后台{n}😀; {}", wait_for(&format!("over{n}"))))), ("c2", "shell", &shell_args("true", ""))])
                }
                2 => call_reply(&[("w1", "schedule_wakeup", &wake_args("60", "到点了😀"))]),
                3 | 8 => call_reply(&[("w1", "schedule_wakeup", &wake_args("99999", "很久以后"))]),
                4 => return stalled(&[HALF_TEXT]),
                // 报了用量，一个字都没有就断了。
                7 => cut_off(&[r#"{"choices":[],"usage":{"prompt_tokens":50,"completion_tokens":5}}"#]),
                _ => text_reply("说完了，结尾是中文"),
            })
        });
        let mut r = rig("u-any", &fake, false);
        // 一半的轮次接在一份大日志后面：重开要扫几块，块的边界落在后来写的那几行里。
        let mut pad = String::new();
        while pad.len() < [0usize, 65_000, 0, 130_000][round].saturating_sub(pick * 8) {
            pad += &turn("垫的一句", 500);
        }
        let mut s = r.open_with(pad.as_bytes());
        r.spin(|core, _| !core.loading(s));
        r.core.second_ms = 2;
        for step in 0..40 {
            let op = rnd(23);
            if round % 2 == 1 {
                // 一条回答报五十几个 token。
                opt::CONTEXT.set(60 + rnd(100) as u32);
                opt::LINE.set(rnd(100) as u32);
                opt::SPARE_TOKENS.set(rnd(60) as u32);
                (opt::HISTORY.set([0, 20, 20][rnd(3)]), opt::MERGE_TO.set(1 + rnd(100) as u32));
            }
            match op {
                0..=3 => {
                    r.core.prompt(s, &format!("第 {step} 句😀"), &mut r.lp);
                    if rnd(2) == 0 {
                        r.idle_for(rnd(30) as u64);
                        if r.core.busy(s) {
                            r.core.prompt(s, &format!("插 {step}，结尾是中文"), &mut r.lp);
                        }
                    }
                    let words = (rnd(2) == 0).then(|| format!("掐断 {step}"));
                    stop(&mut r, s, words);
                }
                4..=9 => {
                    let before = r.log_lines(s);
                    let folds = |r: &Rig| r.core.log(s).entries().iter().filter(|e| e.kind == log::COMPACT).count();
                    let had = folds(&r);
                    let did = if op < 8 { r.undo(s).is_some() } else { r.core.redo(s, &mut r.lp) };
                    met[9] += had - folds(&r);
                    if did {
                        met[(op >= 8) as usize] += 1;
                        let from: usize = field(&r.log_lines(s)[before.len()], &["skip", "0", "0"]).parse().unwrap();
                        // 撤到了一轮的中间：前面还有东西，又不是一轮的结束。
                        let front = before[..from].iter().rfind(|l| !l.starts_with(r#"{"k":"withdraw""#));
                        met[2] += front.is_some_and(|l| !l.starts_with(r#"{"k":"end""#)) as usize;
                    }
                    stop(&mut r, s, None);
                }
                10 => {
                    let n = rnd(8);
                    std::fs::write(r.dir.join(format!("work/over{n}")), "").unwrap();
                    r.idle_for(60);
                    stop(&mut r, s, None);
                }
                11 | 12 => {
                    if op == 12 {
                        r.core.stop(s, &mut r.lp);
                        // 停了的命令，回报写进日志以前重开就只知道它没了：等它们收完，跟着下面这一句写进去。
                        r.spin(|core, _| core.jobs.is_empty());
                    }
                    let n = r.log_lines(s).len();
                    r.core.prompt(s, &format!("说错了 {step}😀"), &mut r.lp);
                    r.spin(|core, _| matches!(core.sessions[s.0 as usize].st, St::Req(_)) || core.folding(s));
                    r.core.cancel(s, &mut r.lp);
                    stop(&mut r, s, None);
                    let before = r.log_lines(s);
                    if let Some(said) = r.core.withdraw(s, &mut r.lp) {
                        assert_eq!((said.flat(), r.undone(s, &before)), (format!("说错了 {step}😀"), n));
                        met[6] += 1;
                        met[7] += (before.len() > n + 2) as usize;
                    }
                }
                13 | 14 => {
                    opt::TAIL_TOKENS.set(rnd(150) as u32);
                    let did = r.core.compact(s, ["", "只留接口😀"][rnd(3) / 2], &mut r.lp);
                    // 一半的时候正数着又说了一句。
                    if did && rnd(2) == 0 {
                        r.core.prompt(s, &format!("数的时候说的 {step}😀"), &mut r.lp);
                    }
                    r.spin(|core, _| !matches!(core.sessions[s.0 as usize].st, St::Fold(_)));
                    met[8] += did as usize;
                    stop(&mut r, s, None);
                }
                15 | 16 => {
                    // 一半的时候正说着。
                    if op == 16 {
                        r.core.prompt(s, &format!("来信的时候说的 {step}😀"), &mut r.lp);
                    }
                    r.letter(s, &format!("第 {step} 封，结尾是中文"));
                    stop(&mut r, s, None);
                }
                20 | 21 => {
                    let said = ["1m 循环一下😀", "5m 看看，结尾是中文", "随便看看😀", ""][rnd(4)];
                    r.core.repeat(s, said, &mut r.lp).unwrap();
                    looped[0] += 1;
                    if rnd(2) == 0 {
                        r.idle_for(rnd(30) as u64);
                    }
                    stop(&mut r, s, None);
                }
                22 => looped[1] += r.core.repeat(s, "off", &mut r.lp).is_ok() as usize,
                _ => {
                    disk::wait();
                    s = r.reopen(s);
                    met[3] += !r.core.sessions[s.0 as usize].notes.is_empty() as usize;
                }
            }
            met[4] += r.core.sessions[s.0 as usize].notes.iter().filter(|n| n.job().is_some() && !matches!(&n.words, Words::Here(text) if text.contains("aborted"))).count();
            met[15] += r.core.sessions[s.0 as usize].notes.iter().filter(|n| n.peer()).count();
            met[5] += r.core.jobs.len();
            println!("第 {round} 轮第 {step} 步：{op}，日志 {} 行", r.core.log(s).len());
            // 到点的那一回合正好在这时开的，等它停了再比。
            stop(&mut r, s, None);
            r.same_reopened(s);
            lives[0] += told_what_lives(&r, s, "active-command");
            lives[1] += told_what_lives(&r, s, "active-wakeup");
            lives[2] += told_what_lives(&r, s, "active-loop");
        }
        for line in r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"compact""#)) {
            met[10] += line.contains(r#""trigger":"auto""#) as usize;
            met[11] += !line.contains(r#""summary":"""#) as usize;
            met[14] += !line.contains(r#""merged":0,"#) as usize;
        }
        met[13] += r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"early""#)).count();
        looped[2] += r.log_lines(s).iter().filter(|l| l.contains(r#""pace":"#) && !l.contains(r#""typed":"#)).count();
        met[12] += long.load(Ordering::Relaxed) as usize;
        met[16] += r.seen.iter().filter(|l| l.contains("不许跑")).count();
    }
    // 写摘要的那条回答里的调用不跑。
    assert_eq!(met.pop(), Some(0));
    println!("自动压 {}、带摘要的 {}、报太长的 {}、合了最早几轮的 {}（用上 {}）；撤 {}、重做 {}、撤到一轮中间 {}、重开时有排着的 {}、又给一遍的回报 {}、来信 {}、还在跑的 {}、刚说完就撤回 {}（带着别的 {}）、压缩 {}、撤掉的压缩 {}", met[10], met[11], met[12], met[13], met[14], met[0], met[1], met[2], met[3], met[4], met[15], met[5], met[6], met[7], met[8], met[9]);
    println!("循环开了 {}、停了 {}、后来又来了 {} 次", looped[0], looped[1], looped[2]);
    println!("压缩以后又告诉一遍的：命令 {}、定时 {}、循环 {}", lives[0], lives[1], lives[2]);
    assert!(std::env::var_os("YUJIAN_TEST_SEED").is_some() || met.iter().chain(&looped).chain(&[lives[0], lives[1] + lives[2]]).all(|&n| n > 0), "有一种情形没有碰到：{met:?} {looped:?} {lives:?}");
}

/// 还活着的几样，压缩过也看得到：在跑的命令输出在哪、怎么停，挂着的到了做什么；压缩以后再告诉的只有一遍。交回下一次请求里有几个 `tag`。
fn told_what_lives(r: &Rig, s: SessionId, tag: &str) -> usize {
    let (sess, all) = (&r.core.sessions[s.0 as usize], body(r.core.log(s)));
    for j in r.core.jobs.iter().filter(|j| j.session == s.0) {
        let how = format!("/jobs/j{}.out. To stop it: `kill -- -{}`.", j.n, j.pid());
        assert_eq!(all.matches(&how).count(), 1, "{how} {all}");
    }
    if let Some(w) = &sess.wake {
        // 循环在某一轮里由模型改过要做的话，那一轮撤掉了也不改回去：只看得到它是哪一个。
        let said = if w.pace == Pace::Once { quote(&w.prompt) } else { format!("id=\\\"t{}\\\"", w.id) };
        assert!(all.contains(said.trim_matches('"')), "{said} {all}");
        assert!(all.matches(&format!("id=\\\"t{}\\\" at=", w.id)).count() <= 1, "{all}");
    }
    all.matches(&format!("<{tag} ")).count()
}

/// 转到停下，也没有要自己开回合的话排着、没压完的 `/compact`。停在半句上的回答掐断（说 `words`）或者打断。
fn stop(r: &mut Rig, s: SessionId, mut words: Option<String>) {
    let (i, t0) = (s.0 as usize, fmt::mono_ms());
    let mut last = t0;
    while r.core.busy(s) || r.core.sessions[i].roused() || r.core.sessions[i].hand.is_some() {
        r.idle_for(5);
        if fmt::mono_ms() - last > 60 && (matches!(r.core.sessions[i].st, St::Req(_)) || r.core.folding(s)) {
            last = fmt::mono_ms();
            match words.take() {
                Some(w) => r.core.prompt(s, &w, &mut r.lp),
                None => r.core.cancel(s, &mut r.lp),
            }
        }
        assert!(fmt::mono_ms() - t0 < 10_000, "停不下来");
    }
    r.core.take_back(s);
}

/// 撤回、重做的时候日志正写不进去：一直当那几行撤掉了，能写了补记上。以后的请求里、重开以后，那句话都只有一份。
#[test]
fn a_withdrawal_that_could_not_be_written_is_written_later() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("u-lost", &fake, false);
    // 重做；撤一次；连着撤两次。
    for times in 0..3 {
        let s = r.new_session();
        // 写进去了的撤回不再记：再记一次，后来说的会跟着没了。
        r.talk(s, "写进去了的撤回");
        r.core.undo(s, &mut r.lp).unwrap();
        for said in ["前面的一轮", "只有一份的😀"] {
            r.talk(s, said);
        }
        let read_only = |r: &mut Rig, yes| r.core.sessions[s.0 as usize].log.only_read(yes);
        read_only(&mut r, true);
        if times == 0 {
            assert!(r.core.redo(s, &mut r.lp));
        }
        for said in ["只有一份的😀", "前面的一轮"].iter().take(times) {
            assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), *said);
        }
        r.settle(s);
        assert_eq!(r.core.take_back(s).flat(), if times == 0 { "只有一份的😀" } else { "" });
        read_only(&mut r, false);
        r.talk(s, "只有一份的😀");
        let sent = fake.bodies().pop().unwrap();
        assert_eq!((sent.matches("只有一份的😀").count(), sent.matches("前面的一轮").count()), (1, (times < 2) as usize), "{times}：{sent}");
        r.same_reopened(s);
        assert_eq!(r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"withdraw""#)).count(), 2);
        // 补过的不再补。
        r.talk(s, "再说一句，结尾是中文");
        assert_eq!(r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"withdraw""#)).count(), 2);
    }
}

/// 这个线程到现在读了几次。
pub fn reads() -> u64 {
    crate::base::peek::eaten().1
}

#[test]
fn taking_words_back_reads_a_few_lines_however_long_the_session_is() {
    let mut r = rig("u-reads", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let env = |t: u32| format!("<env time=\\\"第 {t} 刻😀\\\"/>\\n");
    let turn = |context: &str, n: usize| format!("{{\"k\":\"user\",{context}\"text\":\"第 {n} 句\"}}\n{{\"k\":\"assistant\",\"text\":\"答\"}}\n{{\"k\":\"end\",\"reason\":\"completed\"}}\n");
    let mut log = turn(&format!("\"context\":\"The local machine runs 甲.\\n{}<model name=\\\"乙\\\"/>\\n\",", env(1)), 0);
    for n in 1..2000 {
        // 时刻隔一阵子就换，人的话大多数带着它。
        let context = if n % 3 == 0 { String::new() } else { format!("\"context\":\"{}\",", env(n as u32)) };
        log += &turn(&context, n);
    }
    let before = reads();
    let s = r.open_with(log.as_bytes());
    r.spin(|core, _| !core.loading(s));
    let opened = reads() - before;
    assert!(opened < 200, "打开读了 {opened} 次");
    for (said, now) in [(1999, 1997), (1998, 1997), (1997, 1996), (1996, 1994)] {
        let before = reads();
        assert_eq!(r.core.undo(s, &mut r.lp).map(|w| w.flat()), Some(format!("第 {said} 句")));
        let n = reads() - before;
        assert!(n < 20, "撤回第 {said} 句读了 {n} 次");
        assert_eq!(r.core.sessions[s.0 as usize].facts, ["The local machine runs 甲.", "", "", &format!("<env time=\"第 {now} 刻😀\"/>"), "", "<model name=\"乙\"/>"]);
    }
}

/// 一轮从哪一行起，和旧版数的一样（手机、编辑器记着它）：排着的几句、回报都算这一轮；手动压缩、清空自己算一轮，自动压缩不算；退出以后接着做的是同一轮。
/// 只有撤回、压缩才算变过。
#[test]
fn turns_are_told_apart_the_way_the_old_version_does() {
    let [said, answer, end] = [r#"{"k":"user","text":"说一句😀"}"#, r#"{"k":"assistant","text":"好的"}"#, r#"{"k":"end","reason":"completed"}"#];
    let report = r#"{"k":"user","text":"结束了","job":"j1","report":"done"}"#;
    let peer = r#"{"k":"user","text":"别处来的","from":"x"}"#;
    let fold = |how: &str| format!(r#"{{"k":"compact","upto":1,"trigger":"{how}","summary":"摘要","before":9,"after":1}}"#);
    let [manual, clear, auto] = ["manual", "clear", "auto"].map(fold);
    let (restarted, resume) = (r#"{"k":"end","reason":"restarted"}"#, r#"{"k":"resume","at":5}"#);
    let (bill, note) = (r#"{"k":"spent","usage":{"input":7,"output":1},"model":"p/m","at":9}"#, r#"{"k":"note","said":{"key":"a","fields":{}}}"#);
    let all: &[(&[&str], &[usize], usize)] = &[
        (&[], &[], 0),
        (&[said, answer, end, said, said, answer, end], &[0, 3], 0),
        (&[said, answer, end, report, said, answer, end, peer, answer, end], &[0, 3, 7], 0),
        (&[said, answer, end, bill, note, said, bill, answer, note, end], &[0, 5], 0),
        (&[said, answer, end, &clear, said, &auto, answer, end, &auto, said, answer, end, &manual], &[0, 3, 4, 9, 12], 13),
        (&[said, restarted, resume, report, answer, end, said], &[0, 6], 0),
        (&[said, answer, end, said, answer, end, r#"{"k":"withdraw","skip":[[3,6]]}"#], &[0], 7),
        (&[said, answer, end, said, answer, end, r#"{"k":"withdraw","skip":[[3,6]]}"#, said, answer, end], &[0, 7], 7),
        (&["坏了的一行", said, answer], &[1], 0),
        (&[said, answer, end, r#"{"k":"model","model":"p/n","at":1}"#, r#"{"k":"effort","effort":"high","at":1}"#, said], &[0, 5], 0),
        (&[said, answer, end, r#"{"k":"withdraw","skip":[[0,3]]}"#, r#"{"k":"model","model":"p/n","at":1}"#], &[], 4),
    ];
    for (k, (lines, turns, changed)) in all.iter().enumerate() {
        let path = test_dir("turns").join("log.jsonl");
        std::fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let log = Log::open(&path, &mut meter()).unwrap();
        assert_eq!((&log.turns()[..], log.changed()), (*turns, *changed), "第 {k} 份");
    }
}

/// 撤回没有写进日志的说一次；写进去了的、没有撤回过的不说。
#[test]
fn an_undo_that_was_not_saved_is_told_once() {
    let fake = serve(|_, _| Canned::whole(text_reply("好的😀")));
    let mut r = rig("u-unkept", &fake, false);
    let s = r.new_session();
    for bad in [false, true, false] {
        r.core.prompt(s, "说一句😀", &mut r.lp);
        r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
        r.seen.clear();
        disk::wait();
        assert!(!r.core.unkept(s));
        r.core.sessions[s.0 as usize].log.only_read(bad);
        let stuck = disk::tests::stall();
        assert!(r.core.undo(s, &mut r.lp).is_some());
        assert!(!r.core.unkept(s), "还不知道");
        disk::tests::go_on(stuck);
        assert_eq!([r.core.unkept(s), r.core.unkept(s)], [bad, false]);
        r.core.sessions[s.0 as usize].log.only_read(false);
        // 还开着的时候写得进去了，下一句会把它补上。
        r.core.prompt(s, "后来的", &mut r.lp);
        r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
        r.seen.clear();
        assert!(!r.core.unkept(s));
        let rows = r.log_lines(s);
        assert!(rows[rows.len() - 4].starts_with(r#"{"k":"withdraw""#), "{rows:#?}");
    }
}
