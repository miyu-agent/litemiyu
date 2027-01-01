//! `phone/agents.rs` 的测试：切进子代理看，往里说话，打断。属于 head 层。

use super::session::boss;
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

const OVER: &str = "-32600 \"这个子代理已经停止，不能再和它说话\" {\"field\":\"job\",\"reason\":\"session_stopped\"}";
const NO_JOB: &str = "-32602 \"任务已结束\" {\"field\":\"job\",\"reason\":\"unknown_job\"}";

/// 回答分两半，后一半等 [`Gate::pass`]。
#[derive(Clone, Default)]
struct Gate(std::sync::Arc<AtomicUsize>);

impl Gate {
    /// 放行一次。
    fn pass(&self) {
        self.0.fetch_add(1, SeqCst);
    }

    fn serve(&self) -> Fake {
        let gate = self.clone();
        crate::testkit::serve_held(
            move || {
                while gate.0.try_update(SeqCst, SeqCst, |n| n.checked_sub(1)).is_err() {
                    std::thread::sleep(Duration::from_millis(2));
                }
            },
            |req, n| {
                let all = String::from_utf8_lossy(req);
                let last = &all[all.rfind("\"role\":\"").unwrap()..];
                if last.starts_with("\"role\":\"user\"") && last.contains("半句") {
                    let delta = format!("{{\"reasoning_content\":{},\"content\":{}}}", quoted("想了一半🐚"), quoted("前一半😀"));
                    half(&delta)
                } else if last.starts_with("\"role\":\"user\"") && last.contains("半个调用") {
                    let part = |args: &str, more: &str| format!("{{\"choices\":[{{\"index\":0,\"delta\":{{\"tool_calls\":[{{\"index\":0,{more}\"function\":{{\"arguments\":{}}}}}]}}}}]}}", quoted(args));
                    let end = r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#;
                    let (a, b) = (part("{\"command\":\"echo", "\"id\":\"c0\",").replace("\"function\":{", "\"function\":{\"name\":\"shell\","), part(" 😀\"}", ""));
                    let whole = sse(&[&a, &b, end, "[DONE]"]);
                    let cut = String::from_utf8_lossy(&whole).find(&b).unwrap() - "data: ".len();
                    Reply { parts: vec![whole[..cut].to_vec(), whole[cut..].to_vec()], gap_ms: 0, hold: false }
                } else {
                    boss(req, n)
                }
            },
        )
    }
}

/// 会话 `id` 的几条更新画出来是什么：一段一段的字接起来，准备着的一步和写完的是同一步。
fn drawn(lines: &[String], id: &str) -> Vec<String> {
    let mut all: Vec<(String, String)> = Vec::new();
    for u in lines.iter().filter(|l| at(l, &["params", "sessionId"]) == id).map(|l| at(l, &["params", "update"])).filter(|u| !u.is_empty()) {
        let (kind, meta) = (at(u, &["sessionUpdate"]).trim_matches('"'), ["_meta", "litemiyu"]);
        let own = |key| at(u, &[meta[0], meta[1], key]);
        let said = at(u, &["content", "text"]).trim_matches('"');
        match kind {
            "tool_call" if own("preparing") == "true" => {}
            "tool_call" => all.push(("call".into(), at(u, &["toolCallId"]).to_owned() + at(u, &["title"]))),
            "tool_call_update" if own("preparing") == "false" => all.push(("call".into(), at(u, &["toolCallId"]).to_owned() + at(u, &["title"]))),
            "tool_call_update" => all.push(("result".into(), [at(u, &["toolCallId"]), at(u, &["status"]), at(u, &["content"])].concat())),
            "usage_update" => all.push((kind.into(), at(&tidy(&format!("{{\"params\":{{\"update\":{u}}}}}")), &meta).to_owned())),
            "user_message_chunk" => all.push((kind.into(), format!("{said} {}{}", own("turn"), at(own("woke"), &["causes", "0", "kind"])))),
            _ if all.last().is_some_and(|x| x.0 == kind) => all.last_mut().unwrap().1 += said,
            _ => all.push((kind.into(), said.into())),
        }
    }
    all.into_iter().map(|(kind, said)| format!("{kind} {said}")).collect()
}

impl Editor {
    /// 切进 `job` 看：到现在为止的，和回答。
    #[track_caller]
    fn view(&mut self, id: &str, job: &str) -> (Vec<String>, String) {
        let n = self.ask("_litemiyu/session/agents/view", &format!("{{\"sessionId\":{id},\"job\":\"{job}\"}}"));
        let mut all = self.through(&format!("\"id\":{n},"));
        let last = all.pop().unwrap();
        (all, last)
    }

    #[track_caller]
    fn tell(&mut self, id: &str, job: &str, text: &str) -> String {
        self.on(id, "session/agents/say", &format!(",\"job\":\"{job}\",\"prompt\":[{{\"type\":\"text\",\"text\":{}}}]", quoted(text)))
    }

    /// 接着收到 `all` 里，到子代理 `kid` 的画面是 `ok` 说的样子为止。
    #[track_caller]
    fn sees(&self, all: &mut Vec<String>, kid: &str, ok: impl Fn(&[String]) -> bool) {
        while !ok(&drawn(all, kid)) {
            match self.from.recv_timeout(WAIT) {
                Ok(line) => all.push(line),
                Err(_) => panic!("{:#?}\n{}", drawn(all, kid), all[all.len().saturating_sub(9)..].join("\n")),
            }
        }
    }

    /// 收到 `job` 在列表里是 `state` 的一条通知为止。
    #[track_caller]
    fn becomes(&self, job: &str, state: &str) -> Vec<String> {
        let (job, state) = (quoted(job), quoted(state));
        let is = |l: &String| {
            let jobs = at(l, &["params", "jobs"]);
            l.contains("session/jobs\"") && (0..).map(|i: usize| at(jobs, &[&i.to_string()])).take_while(|j| !j.is_empty()).any(|j| at(j, &["job"]) == job && at(j, &["state"]) == state)
        };
        let mut all = Vec::new();
        while !all.last().is_some_and(is) {
            match self.from.recv_timeout(WAIT) {
                Ok(line) => all.push(line),
                Err(_) => panic!("{job} 没有到 {state}：\n{}", all[all.len().saturating_sub(9)..].join("\n")),
            }
        }
        all
    }
}

/// 派一个，它在等 `go`；交回它的会话编号。
#[track_caller]
fn sent(e: &mut Editor, id: &str) -> String {
    e.say(id, "派一个");
    while !e.any().contains("\"status\":\"执行命令 · until") {}
    at(&e.on(id, "session/jobs/list", ""), &["jobs", "0", "session"]).to_owned()
}

fn go(e: &Editor, on: bool) {
    let path = e.dir.join("work/go");
    if on { std::fs::write(path, "").unwrap() } else { std::fs::remove_file(path).unwrap() }
}

/// 现场推的和从头重放的画出来一样：半路切进去的，说话、做完放开、又叫起来的都接得上。主会话的不混进来。
#[test]
fn what_is_seen_live_is_what_a_second_look_replays() {
    let gate = Gate::default();
    let fake = gate.serve();
    let mut e = Editor::phone("agents-view", &fake, "");
    let id = e.open();
    let kid = sent(&mut e, &id);
    let (mut live, answer) = e.view(&id, "j1");
    let tag = "\"fork\":false,\"running\":";
    assert_eq!(at(&answer, &["result"]), format!("{{\"job\":\"j1\",\"session\":{kid},{tag}true,\"tag\":\"子代理 · 查测试😀\"}}"));
    let seen = drawn(&live, &kid);
    assert!(seen.len() == 2 && seen[0].starts_with("user_message_chunk ") && seen[0].contains("慢查") && seen[1].contains("3/c0"), "{seen:#?}");
    let from = live.len();
    go(&e, true);
    live.extend(e.becomes("j1", "done"));
    let result = live[from..].iter().find(|l| l.contains("\"tool_call_update\"") && l.contains("\"completed\"")).unwrap();
    assert!(result.contains("\"ranAt\":") && result.contains("\"ranMs\":"), "{result}");
    // 说话：叫起来开一轮，说完又是做完了的；列表里的用时不变。
    let list = e.on(&id, "session/jobs/list", "");
    let took = at(&list, &["jobs", "0", "label"]).to_owned();
    assert!(list.contains("\"talkable\":true"), "{list}");
    let n = e.ask("_litemiyu/session/agents/say", &format!("{{\"sessionId\":{id},\"job\":\"j1\",\"prompt\":[{{\"type\":\"text\",\"text\":\"半\"}},{{\"type\":\"image\",\"data\":\"x\"}},{{\"type\":\"text\",\"text\":\"句🚇\"}}]}}"));
    while !live.iter().any(|l| at(l, &["id"]) == n.to_string()) || !live.last().unwrap().contains("前一半😀") {
        live.push(e.any());
    }
    let said = drawn(&live, &kid);
    assert!(said.iter().any(|l| l.starts_with("user_message_chunk 半句🚇 ")), "{said:#?}");
    // 正说到一半，再切进来一次：已经到了的各补一段，剩下的接着来，不多也不少。
    let (mut half, answer) = e.view(&id, "j1");
    assert!(answer.contains(&format!("{tag}true")), "{answer}");
    let cut = drawn(&half, &kid);
    assert_eq!(cut[cut.len() - 2..], ["agent_thought_chunk 想了一半🐚", "agent_message_chunk 前一半😀"]);
    gate.pass();
    let rest = e.becomes("j1", "done");
    assert!(at(rest.last().unwrap(), &["params", "jobs", "0", "label"]) == took);
    half.extend(rest);
    // 别的会话给它发话，又叫起来。它派它的还欠着的照常报。
    e.say(&id, "再查一遍");
    half.extend(e.becomes("j1", "done"));
    let end = |all: &mut Vec<String>, e: &mut Editor| {
        e.sees(all, &kid, |d| d.last().unwrap().starts_with("usage_update"));
    };
    end(&mut half, &mut e);
    let (again, answer) = e.view(&id, "j1");
    assert!(answer.contains(&format!("{tag}false")), "{answer}");
    assert_eq!(drawn(&half, &kid), drawn(&again, &kid));
    let whole = drawn(&again, &kid);
    assert_eq!(whole.iter().filter(|l| l.starts_with("usage_update")).count(), 3, "{whole:#?}");
    // 头一次切进去看到的，是同样的开头。
    let first = drawn(&live, &kid);
    assert_eq!(first[..first.len() - 2], whole[..first.len() - 2]);
    // 不看了：一条都不再来。
    assert_eq!(e.on(&id, "session/agents/unview", ",\"job\":\"j1\""), "{\"job\":\"j1\",\"viewing\":false}");
    assert_eq!(e.on(&id, "session/agents/unview", ",\"job\":\"没有\""), "{\"job\":\"没有\",\"viewing\":false}");
    assert_eq!(e.tell(&id, "j1", "你好"), "{}");
    let quiet = [e.becomes("j1", "running"), e.becomes("j1", "done")].concat();
    assert!(quiet.iter().all(|l| at(l, &["params", "sessionId"]) != kid), "{quiet:#?}");
    // 放开了的再切进去，照日志看。
    let (all, answer) = e.view(&id, "j1");
    assert!(answer.contains(&format!("{tag}false")) && drawn(&all, &kid).iter().any(|l| l.starts_with("user_message_chunk 你好 ")), "{all:#?}");
}

/// 带着对话分出去的：说得出它是；切进去、单独打开、往前翻，都从给它的那一句起，派它的会话说过的、替那边答的结果都没有。派出去的活也不算它的。
#[test]
fn a_fork_is_shown_from_its_own_first_message() {
    let fake = serve(boss);
    let mut e = Editor::phone("agents-fork", &fake, "");
    let id = e.open();
    e.turn(&id, "派一个");
    go(&e, true);
    e.through("\"turn\":{\"parts\"");
    go(&e, false);
    e.turn(&id, "早先的😀");
    e.say(&id, "分一个");
    e.becomes("j2", "running");
    let list = e.on(&id, "session/jobs/list", "");
    let mine = at(&list, &["jobs", "1"]);
    assert!(at(&list, &["jobs", "0"]).contains("\"fork\":false") && mine.contains("\"fork\":true") && mine.contains("分出去的😀"), "{list}");
    let kid = at(mine, &["session"]).to_owned();
    go(&e, true);
    e.becomes("j2", "done");
    let (all, answer) = e.view(&id, "j2");
    assert!(answer.contains("\"fork\":true,\"running\":false"), "{answer}");
    let seen = drawn(&all, &kid);
    assert!(seen[0].starts_with("user_message_chunk 慢查 ") && seen.iter().filter(|l| l.starts_with("user_message_chunk")).count() == 1, "{seen:#?}");
    assert!(!seen.concat().contains("Forked.") && seen.last().unwrap().starts_with("usage_update"), "{seen:#?}");
    // 单独打开：整份的、分段的一样，往前没有了。
    let whole = format!("{{\"sessionId\":{kid},\"cwd\":{},\"mcpServers\":[]", quoted(e.dir.join("work").to_str().unwrap()));
    for more in ["}", ",\"_meta\":{\"litemiyu\":{\"replay\":{\"turns\":9}}}}"] {
        let n = e.ask("session/load", &[&*whole, more].concat());
        let mut all = e.through(&format!("\"id\":{n},"));
        let last = all.pop().unwrap();
        assert_eq!(drawn(&all, &kid)[..seen.len()], seen[..], "{last}");
        assert!(more == "}" || last.contains("\",\"more\":false}"), "{last}");
        assert_eq!(e.on(&kid, "session/spoken", ""), "{\"items\":[]}");
        assert!(e.on(&kid, "session/jobs/list", "").contains("\"jobs\":[]"));
        e.asks("session/close", &format!("{{\"sessionId\":{kid}}}"));
    }
}

/// 派它的那一步还没有报完就做完了的，那一步报完以后也报一次：列表从来没有通知过它，客户端就不知道有过这一个。
#[test]
fn one_that_ends_before_the_step_that_sent_it_is_still_told_of() {
    let fake = serve(boss);
    let mut e = Editor::phone("agents-quick", &fake, "");
    let id = e.open();
    let n = e.say(&id, "派快的");
    let mut early = Vec::new();
    loop {
        let (before, now) = e.asks("_litemiyu/session/jobs/list", &format!("{{\"sessionId\":{id}}}"));
        early.extend(before);
        if at(&now, &["jobs", "0", "state"]) == "\"done\"" {
            break;
        }
    }
    assert!(early.iter().all(|l| !l.contains("session/jobs")), "{early:#?}");
    std::fs::write(e.dir.join("work/free"), "").unwrap();
    let all = e.through(&format!("\"id\":{n},"));
    let told: Vec<_> = (0..all.len()).filter(|&i| all[i].contains("session/jobs\"")).collect();
    assert!(told.len() == 1 && all[told[0] - 1].contains("\"status\":\"completed\""), "{all:#?}");
    let job = |k: &[&str]| at(&all[told[0]], &[&["params"], k].concat()).to_owned();
    assert_eq!((&*job(&["changed"]), &*job(&["jobs", "0", "job"]), &*job(&["jobs", "0", "state"]), &*job(&["running", "agents"])), ("\"j1\"", "\"j1\"", "\"done\"", "0"));
}

/// 主会话有一步跑了很久，这时候叫起来的照样当场报在跑；只有刚派出去的才等派它的那一步。
#[test]
fn one_that_is_woken_during_a_long_step_is_told_of_at_once() {
    let fake = serve(boss);
    let mut e = Editor::phone("agents-woken", &fake, "");
    let id = e.open();
    sent(&mut e, &id);
    go(&e, true);
    e.becomes("j1", "done");
    // 它的报告可能还在说，那时候不收新的一句。
    let mut n = e.say(&id, "占着");
    loop {
        let line = e.any();
        if line.contains("\"title\":\"执行命令 until [ -e free ]") {
            break;
        } else if at(&line, &["id"]) == n.to_string() {
            assert_eq!(code(&line), "-32600", "{line}");
            n = e.say(&id, "占着");
        }
    }
    assert_eq!(e.tell(&id, "j1", "你好"), "{}");
    // 那一步还在跑，它的在跑、做完了各报一次。
    e.becomes("j1", "running");
    e.becomes("j1", "done");
    std::fs::write(e.dir.join("work/free"), "").unwrap();
    assert!(e.through(&format!("\"id\":{n},")).last().unwrap().contains("end_turn"));
}

/// 同一次叫了两步，头一步派了子代理、已经报完了：第二步跑多久都不耽误报它在跑、做完了。
#[test]
fn one_sent_by_a_finished_step_does_not_wait_for_the_next() {
    let fake = serve(boss);
    let mut e = Editor::phone("agents-beside", &fake, "");
    let id = e.open();
    let n = e.say(&id, "两步");
    let all = e.becomes("j1", "running");
    // 派它的那一步先报完。
    assert!(all[..all.len() - 1].iter().any(|l| l.contains("\"status\":\"completed\"")), "{all:#?}");
    go(&e, true);
    e.becomes("j1", "done");
    std::fs::write(e.dir.join("work/free"), "").unwrap();
    assert!(e.through(&format!("\"id\":{n},")).last().unwrap().contains("end_turn"));
}

/// 参数写到一半的调用，切进去先看到准备，写完了接上同一步。
#[test]
fn a_call_half_written_is_picked_up() {
    let gate = Gate::default();
    let fake = gate.serve();
    let mut e = Editor::phone("agents-half", &fake, "");
    let id = e.open();
    let kid = sent(&mut e, &id);
    go(&e, true);
    e.becomes("j1", "done");
    e.tell(&id, "j1", "半个调用");
    while !e.any().contains("\"doing\":\"tool\"") {}
    let (mut all, _) = e.view(&id, "j1");
    assert!(all.last().unwrap().contains("\"preparing\":true"), "{all:#?}");
    gate.pass();
    e.sees(&mut all, &kid, |d| d.last().unwrap().starts_with("usage_update"));
    let (again, _) = e.view(&id, "j1");
    assert_eq!(drawn(&all, &kid), drawn(&again, &kid));
}

/// 打断只停这一轮；欠着的报告还欠着，说完再交。停掉的、全部停下的不能再说话。
#[test]
fn a_turn_is_interrupted_and_a_stopped_one_cannot_be_talked_to() {
    let gate = Gate::default();
    let fake = gate.serve();
    let mut e = Editor::phone("agents-talk", &fake, "");
    let id = e.open();
    let kid = sent(&mut e, &id);
    let cut = |e: &mut Editor, job: &str| e.on(&id, "session/agents/interrupt", &format!(",\"job\":\"{job}\""));
    assert_eq!(cut(&mut e, "j1"), "{\"interrupted\":true}");
    let mut all = e.becomes("j1", "running");
    while !all.last().unwrap().contains("\"working\":false") {
        all.push(e.any());
    }
    assert_eq!(cut(&mut e, "j1"), "{\"interrupted\":false}");
    // 说一句，说完了报告，里面注明人说过话。
    assert_eq!(e.tell(&id, "j1", "你好"), "{}");
    let all = e.through("session/woke");
    assert!(all.iter().any(|l| l.contains("\"state\":\"done\"")), "{all:#?}");
    e.through("\"state\":\"ended\"");
    assert!(fake.texts().iter().any(|t| t.contains("The user also talked to this subagent")));
    // 在跑命令的时候说的排着，打断以后马上由它另开一轮，不丢。
    e.tell(&id, "j1", "慢查");
    e.view(&id, "j1");
    while !e.on(&id, "session/jobs/list", "").contains("\"doing\":\"tool\"") {}
    e.tell(&id, "j1", "排着的一句");
    assert_eq!(cut(&mut e, "j1"), "{\"interrupted\":true}");
    let mut all = Vec::new();
    e.sees(&mut all, &kid, |d| d.windows(2).any(|w| w[0].starts_with("user_message_chunk 排着的一句 ") && w[1] == "agent_message_chunk 好😀"));
    e.becomes("j1", "done");
    // 做完了、正和人说话的停掉：没有另一份报告，以后不能再说。
    e.tell(&id, "j1", "慢查");
    while !e.on(&id, "session/jobs/list", "").contains("\"doing\":\"tool\"") {}
    let how = e.on(&id, "session/jobs/stop", ",\"job\":\"j1\"");
    assert!(how.starts_with("{\"job\":\"j1\",\"state\":"), "{how}");
    assert!(e.on(&id, "session/jobs/list", "").contains("\"talkable\":false"));
    assert_eq!(e.tell(&id, "j1", "在吗"), OVER);
    assert!(e.on(&id, "session/jobs/list", "").contains("\"talkable\":false"));
    assert_eq!(cut(&mut e, "j1"), "{\"interrupted\":false}");
    // 停下的还能看。
    let (all, _) = e.view(&id, "j1");
    assert!(!drawn(&all, &kid).is_empty());
    // 全部停下的时候正和人说着话的，也停。
    go(&e, true);
    e.turn(&id, "派一个");
    while !e.on(&id, "session/jobs/list", "").contains("\"job\":\"j2\",\"kind\":\"agent\",\"title\":\"查测试😀\",\"command\":null,\"state\":\"done\"") {}
    go(&e, false);
    e.tell(&id, "j2", "慢查");
    while !e.on(&id, "session/jobs/list", "").contains("\"doing\":\"tool\"") {}
    e.on(&id, "session/stop_all", "");
    assert_eq!(e.tell(&id, "j2", "在吗"), OVER);
}

/// 每个代号一条；以前派的、文件没有了的、孙辈，只看得了的说不了话。
#[test]
fn every_mistake_has_its_code() {
    let fake = serve(boss);
    let mut e = Editor::phone("agents-codes", &fake, "");
    let id = e.open();
    let all = ["view", "unview", "say", "interrupt"].map(|m| format!("session/agents/{m}"));
    for m in &all {
        assert_eq!(e.on("\"没有\"", m, ",\"job\":\"j1\""), "-32002 \"会话不存在\" {\"sessionId\":\"没有\"}");
        for bad in ["", ",\"job\":7", ",\"job\":null"] {
            assert_eq!(e.on(&id, m, bad), "-32602 \"「job」的值无效\" {\"field\":\"job\",\"reason\":\"bad_value\"}");
        }
        if m != &all[1] {
            for bad in ["j1", "", "j", "j0", "j1.1", "1", "😀", "j99999999999999999999"] {
                assert_eq!(e.on(&id, m, &format!(",\"job\":\"{bad}\"")), NO_JOB);
            }
        }
    }
    e.turn(&id, "后台做");
    for m in [&all[0], &all[2], &all[3]] {
        assert_eq!(e.on(&id, m, ",\"job\":\"j1\""), "-32602 \"任务已结束\" {\"field\":\"job\",\"reason\":\"not_agent\"}");
    }
    e.on(&id, "session/stop_all", "");
    // 派一串：看孙辈，和它说话。
    e.say(&id, "派一串");
    while !e.on(&id, "session/jobs/list", "").contains("\"doing\":\"tool\",\"tool\":{\"name\":\"shell\",\"subject\":\"until") {}
    for bad in ["", ",\"prompt\":[]", ",\"prompt\":7", ",\"prompt\":[{\"type\":\"text\",\"text\":\" \\n\"}]", ",\"prompt\":[{\"type\":\"image\",\"data\":\"eA==\"}]"] {
        assert_eq!(e.on(&id, &all[2], &format!(",\"job\":\"j2.1\"{bad}")), "-32602 \"「prompt」的值无效\" {\"field\":\"prompt\",\"reason\":\"bad_value\"}");
    }
    let (seen, answer) = e.view(&id, "j2.1");
    let kid = at(&answer, &["result", "session"]).to_owned();
    assert!(answer.contains("\"job\":\"j2.1\"") && answer.contains("子代理 · 第二层") && drawn(&seen, &kid)[0].starts_with("user_message_chunk 慢查 "), "{answer} {seen:#?}");
    // 斜杠、叹号开头的照原话。
    e.tell(&id, "j2.1", "/compact 😀");
    e.on(&id, &all[3], ",\"job\":\"j2.1\"");
    let mut more = Vec::new();
    e.sees(&mut more, &kid, |d| d.iter().any(|l| l.starts_with("user_message_chunk /compact 😀 ")));
    // 子代理的会话不是开在这里的：别的方法不认它。
    let n = e.ask("session/prompt", &format!("{{\"sessionId\":{kid},\"prompt\":[{{\"type\":\"text\",\"text\":\"x\"}}]}}"));
    assert_eq!(code(e.through(&format!("\"id\":{n},")).last().unwrap()), "-32002");
    // 全部停下的，不能再说。那一层打断以后可能已经报告完了，做完了的还能说，所以先叫它忙着。
    e.tell(&id, "j2", "慢查");
    while !e.on(&id, "session/jobs/list", "").contains("\"doing\":\"tool\"") {}
    e.on(&id, "session/stop_all", "");
    assert_eq!(e.tell(&id, "j2", "在吗"), OVER);
    // 做完一个，重开：看得了，说不了；它的文件没有了，也看不了。
    go(&e, true);
    e.turn(&id, "派一个");
    let done = loop {
        let list = e.on(&id, "session/jobs/list", "");
        let j = at(&list, &["jobs", "2"]).to_owned();
        if at(&j, &["state"]) == "\"done\"" {
            break j;
        }
    };
    assert!(done.contains("\"talkable\":true"), "{done}");
    let kid = at(&done, &["session"]).to_owned();
    // 报告交了、那一轮也完了：做得快的跟着派它的那一轮交，不另开一轮。
    while !fake.texts().iter().any(|t| t.contains("subagent-report job=\\\"j3\\\"")) {
        std::thread::sleep(Duration::from_millis(5));
    }
    while let n = e.say(&id, "歇了吗")
        && code(e.through(&format!("\"id\":{n},")).last().unwrap()) == "-32600"
    {}
    let (mut e, ..) = e.reload(&id);
    assert!(!e.on(&id, "session/jobs/list", "").contains("\"talkable\":true"));
    assert_eq!(e.tell(&id, "j3", "在吗"), OVER);
    assert_eq!(e.on(&id, &all[3], ",\"job\":\"j3\""), "{\"interrupted\":false}");
    let asked = fake.texts().len();
    let (seen, answer) = e.view(&id, "j3");
    assert!(answer.contains("\"running\":false") && drawn(&seen, &kid).last().unwrap().starts_with("usage_update"), "{seen:#?}");
    // 又载入一次，还是以前派的。
    let n = e.ask("session/load", &e.of(&id));
    e.through(&format!("\"id\":{n},"));
    assert!(!e.on(&id, "session/jobs/list", "").contains("\"talkable\":true"));
    e.on(&id, &all[1], ",\"job\":\"j3\"");
    assert_eq!(fake.texts().len(), asked, "只是看，不叫模型");
    // 会话列表里没有它。
    let (_, list) = e.asks("session/list", "{}");
    assert!(!list.contains(kid.trim_matches('"')), "{list}");
    // 日志读不了的说为什么，也不再看着。
    e.on(&id, &all[1], ",\"job\":\"j3\"");
    let log = e.dir.join("home/data/sessions").join(kid.trim_matches('"')).join("log.jsonl");
    let was = std::fs::read(&log).unwrap();
    std::fs::remove_file(&log).unwrap();
    std::fs::create_dir(&log).unwrap();
    let lost = e.on(&id, &all[0], ",\"job\":\"j3\"");
    assert!(lost.starts_with("-32002 ") && lost.ends_with(&format!("{{\"reason\":\"session_gone\",\"session\":{kid}}}")), "{lost}");
    std::fs::remove_dir(&log).unwrap();
    std::fs::write(&log, was).unwrap();
    assert!(e.on(&id, &all[0], ",\"job\":\"j3\"").starts_with('{'));
    e.on(&id, &all[1], ",\"job\":\"j3\"");
    // 刚放开的可能还在往里面写收尾的几样，删一次不一定删得空。
    let dir = e.dir.join("home/data/sessions").join(kid.trim_matches('"'));
    while dir.exists() {
        _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(e.on(&id, &all[0], ",\"job\":\"j3\""), format!("-32002 \"会话不存在\" {{\"reason\":\"session_gone\",\"session\":{kid}}}"));
}

/// 看着的时候撤回、删除、关掉主会话：不再推，每一句都答一次，程序照样退得了。
#[test]
fn the_view_ends_with_what_it_shows() {
    let fake = serve(boss);
    let mut e = Editor::phone("agents-gone", &fake, "");
    let id = e.open();
    let kid = sent(&mut e, &id);
    e.view(&id, "j1");
    // 停下来：看得到它是怎么停的。
    e.on(&id, "session/jobs/stop", ",\"job\":\"j1\"");
    let (all, _) = e.view(&id, "j1");
    assert!(drawn(&all, &kid).last().unwrap().starts_with("usage_update"), "{all:#?}");
    // 派它的那一轮撤回了。
    while !e.on(&id, "session/undo", ",\"turn\":1").starts_with('{') {}
    assert_eq!(e.on(&id, "session/agents/view", ",\"job\":\"j1\""), NO_JOB);
    let kid = sent(&mut e, &id);
    let kid2 = at(&e.on(&id, "session/jobs/list", ""), &["jobs", "0", "job"]).trim_matches('"').to_owned();
    assert_eq!(kid, at(&e.view(&id, &kid2).1, &["result", "session"]));
    let first = e.n + 1;
    let ask = |n: u64, method: &str, more: &str| format!("{{\"jsonrpc\":\"2.0\",\"id\":{n},\"method\":\"{method}\",\"params\":{{\"sessionId\":{id},\"job\":\"{kid2}\"{more}}}}}\n");
    let own = "_litemiyu/session/agents/";
    // 一口气两百句：每一句答一次，看着的不越攒越多。
    let kinds = ["view", "say", "unview", "interrupt"];
    let lines: String = (0..200).map(|i| ask(first + i, &format!("{own}{}", kinds[i as usize % 4]), ",\"prompt\":[{\"type\":\"text\",\"text\":\"慢查\"}]")).collect();
    e.send(lines.as_bytes());
    e.send([ask(first + 200, &format!("{own}view"), ""), ask(first + 201, "session/close", "")].concat().as_bytes());
    e.n += 202;
    let all = e.through(&format!("\"id\":{},", first + 201));
    for n in first..first + 202 {
        assert_eq!(all.iter().filter(|l| at(l, &["id"]) == n.to_string()).count(), 1, "{n}");
    }
    // 关掉以后再开，还看得到。
    let n = e.ask("session/load", &e.of(&id));
    e.through(&format!("\"id\":{n},"));
    assert!(e.view(&id, &kid2).1.contains("\"running\":false"));
    let n = e.ask("session/delete", &format!("{{\"sessionId\":{id}}}"));
    assert!(code(e.through(&format!("\"id\":{n},")).last().unwrap()).is_empty());
    assert!(!e.dir.join("home/data/sessions").join(kid.trim_matches('"')).exists());
    e.to = None;
    assert_eq!(e.left(), Some(0));
}

/// 没有打开的会话，列表里写着别的会话给它留了几封信；打开了就收下。发来的那一轮说得出是谁。
#[test]
fn letters_are_counted_and_the_turn_they_start_says_who_wrote() {
    let fake = serve(boss);
    let mut e = Editor::phone("agents-letters", &fake, "");
    let (a, b) = (e.open(), e.open());
    for id in [&a, &b] {
        e.turn(id, "你好");
    }
    let n = e.ask("session/close", &format!("{{\"sessionId\":{b}}}"));
    e.through(&format!("\"id\":{n},"));
    let write = |i: u32| {
        let inbox = e.dir.join("home/data/sessions").join(b.trim_matches('"')).join("inbox");
        std::fs::create_dir_all(&inbox).unwrap();
        let from = a.trim_matches('"');
        std::fs::write(inbox.join(format!("{i}-1.json")), format!("{{\"from\":\"{from}\",\"title\":\"写周报📝\",\"hops\":1}}\n<session-message from=\"{}\">\n第 {i} 封😀\n</session-message>\n", &from[28..])).unwrap();
    };
    write(1);
    write(2);
    let (_, list) = e.asks("session/list", "{}");
    assert!(list.matches("\"_meta\":{\"litemiyu\":{\"mail\":2}}").count() == 1 && list.matches("mail").count() == 1, "{list}");
    let n = e.ask("session/load", &e.of(&b));
    e.through(&format!("\"id\":{n},"));
    let woke = e.through("session/woke").pop().unwrap();
    let cause = at(&woke, &["params", "causes", "0"]);
    assert!(cause.contains("\"kind\":\"session\"") && cause.contains("\"title\":\"写周报📝\"") && cause.contains(&format!("\"session\":{a}")) && cause.contains("第 1 封😀"), "{cause}");
    e.through("\"state\":\"ended\"");
    let (_, list) = e.asks("session/list", "{}");
    assert!(!list.contains("mail"), "{list}");
}

/// 日志很长的，读完了才报：读的时候又要看、不看了、关掉，每一句都答一次；程序不把整份攒在内存里。
#[test]
fn a_long_log_is_read_before_it_is_shown() {
    let fake = serve(boss);
    let mut e = Editor::phone("agents-long", &fake, "");
    let id = e.open();
    let kid = sent(&mut e, &id);
    go(&e, true);
    e.through("\"state\":\"ended\"");
    e.to = None;
    e.left();
    let log = e.dir.join("home/data/sessions").join(kid.trim_matches('"')).join("log.jsonl");
    let long = "长😀".repeat(300);
    let rows: String = (0..20_000).map(|i| format!("{{\"k\":\"user\",\"text\":\"第 {i} 句\",\"at\":{i}000}}\n{{\"k\":\"assistant\",\"text\":\"{long}\",\"at\":{i}001}}\n{{\"k\":\"end\",\"reason\":\"completed\",\"at\":{i}002}}\n")).collect();
    std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(rows.as_bytes()).unwrap();
    let (mut e, ..) = e.reload(&id);
    let first = e.n + 1;
    let ask = |n: u64, method: &str| format!("{{\"jsonrpc\":\"2.0\",\"id\":{n},\"method\":\"{method}\",\"params\":{{\"sessionId\":{id},\"job\":\"j1\"}}}}\n");
    let own = |m: &str| format!("_litemiyu/session/agents/{m}");
    e.send([ask(first, &own("view")), ask(first + 1, &own("view")), ask(first + 2, &own("unview")), ask(first + 3, &own("view"))].concat().as_bytes());
    e.n += 4;
    let all = e.through(&format!("\"id\":{},", first + 3));
    for n in first..first + 4 {
        assert_eq!(all.iter().filter(|l| at(l, &["id"]) == n.to_string()).count(), 1, "{n}");
    }
    let said: Vec<_> = all.iter().map(|l| at(l, &["params", "update"])).filter(|u| at(u, &["sessionUpdate"]) == "\"user_message_chunk\"").collect();
    assert!(said.len() == 20_001 && said[20_000].contains("第 19999 句"), "{}", said.len());
    let most = crate::testkit::peek::most(e.child.id());
    assert!(most < 80 << 10, "最高 {most} kB");
    // 正在读的时候关掉。
    e.on(&id, "session/agents/unview", ",\"job\":\"j1\"");
    e.send([ask(first + 5, &own("view")), ask(first + 6, "session/close")].concat().as_bytes());
    e.n += 3;
    let mut all = e.through(&format!("\"id\":{},", first + 6));
    // 等着的那一句，还没有放开就答了的在前，跟着会话一起没有了的在后。
    while !all.iter().any(|l| at(l, &["id"]) == (first + 5).to_string()) {
        all.push(e.any());
    }
    let told: Vec<_> = all.iter().filter(|l| at(l, &["id"]) == (first + 5).to_string()).collect();
    assert!(told.len() == 1 && code(told[0]) == "-32002" && !all.iter().any(|l| l.contains("第 1 句")), "{told:#?}");
}

/// 排着还没有轮到，程序就没了的：以后切进去看，不会这时候才做起来。
#[test]
fn looking_at_one_that_never_started_does_not_start_it() {
    let fake = serve(boss);
    let mut e = Editor::phone("agents-queued", &fake, "[agents]\nrunning = 1\n");
    let id = e.open();
    sent(&mut e, &id);
    // 头一轮可能还没有答完，那时说的不收。
    while let n = e.say(&id, "再派一个")
        && code(e.through(&format!("\"id\":{n},")).last().unwrap()) == "-32600"
    {}
    let (from, mut list) = (std::time::Instant::now(), String::new());
    while at(&list, &["jobs", "1", "activity", "doing"]) != "null" {
        assert!(from.elapsed() < WAIT, "{list}");
        list = e.on(&id, "session/jobs/list", "");
    }
    assert!(at(&list, &["jobs", "1", "job"]) == "\"j2\"" && fake.texts().iter().filter(|t| t.contains("慢查") && !t.contains("派")).count() == 1, "{list}");
    let (mut e, ..) = e.reload(&id);
    let asked = fake.texts().len();
    let (all, answer) = e.view(&id, "j2");
    assert!(answer.contains("\"running\":false"), "{answer} {all:#?}");
    e.on(&id, "session/jobs/list", "");
    std::thread::sleep(Duration::from_millis(200));
    assert!(e.on(&id, "session/jobs/list", "").contains("\"agents\":0"));
    assert_eq!(fake.texts().len(), asked);
}

/// 在跑的子代理有人看着，又单独打开了，这时关、删主会话：答得完，别的请求也答。`way` 是关还是删，`deep` 是看着的那一个
/// 再下一层。
#[track_caller]
fn parts(way: &str, deep: bool) {
    let fake = serve(boss);
    let mut e = Editor::phone(&format!("agents-parts-{way}-{deep}"), &fake, "");
    let id = e.open();
    e.say(&id, if deep { "派一串" } else { "派一个" });
    let list = loop {
        let list = e.on(&id, "session/jobs/list", "");
        if list.contains("执行命令 · until") {
            break list;
        }
    };
    let kid = at(&list, &["jobs", "0", "session"]).to_owned();
    let job = at(&list, &["jobs", if deep { "1" } else { "0" }, "job"]).trim_matches('"').to_owned();
    assert!(e.view(&id, &job).1.contains("\"running\":true"));
    let opened = e.asks("session/load", &e.of(&kid)).1;
    assert!(opened.contains("configOptions"), "{opened}");
    // 卡住的话，下面两句等到 [`WAIT`] 也没有回答。
    assert_eq!(e.asks(&format!("session/{way}"), &e.of(&id)).1, "{}");
    let new = e.asks("session/new", &format!("{{\"cwd\":{},\"mcpServers\":[]}}", quoted(&e.work()))).1;
    assert!(new.contains("sessionId"), "{new}");
}

#[test]
fn a_session_closes_while_its_subagent_is_watched_and_open() {
    parts("close", false);
    parts("close", true);
}

#[test]
fn a_session_is_deleted_while_its_subagent_is_watched_and_open() {
    parts("delete", false);
    parts("delete", true);
}

/// 做完了的子代理，人又和它说话、它正忙着，或者单独打开了直接说、排着一句：这时关、删主会话，当场停下，别的请求也答，排着的一句不再发。
#[test]
fn a_session_goes_while_someone_talks_to_its_subagent() {
    for (way, alone) in [("close", false), ("delete", false), ("close", true), ("delete", true)] {
        let fake = serve(boss);
        let mut e = Editor::phone(&format!("agents-talking-{way}-{alone}"), &fake, "");
        let id = e.open();
        let kid = sent(&mut e, &id);
        let mut held = 0;
        if alone {
            // 还在做派它的那一件，这一句排在后面。
            e.asks("session/load", &e.of(&kid));
            held = e.say(&kid, "慢查第二句");
        } else {
            go(&e, true);
            e.becomes("j1", "done");
            go(&e, false);
            assert_eq!(e.tell(&id, "j1", "慢查"), "{}");
            while !e.on(&id, "session/jobs/list", "").contains("\"doing\":\"tool\"") {}
        }
        let n = e.ask(&format!("session/{way}"), &e.of(&id));
        let all = e.through(&format!("\"id\":{n},"));
        assert!(all.last().unwrap().ends_with("\"result\":{}}"), "{all:#?}");
        if alone {
            assert_eq!(all.iter().filter(|l| at(l, &["id"]) == held.to_string()).map(|l| stops(l)).collect::<Vec<_>>(), ["\"cancelled\""]);
        }
        let new = e.asks("session/new", &format!("{{\"cwd\":{},\"mcpServers\":[]}}", quoted(&e.work()))).1;
        assert!(new.contains("sessionId"), "{new}");
        assert!(!fake.texts().iter().any(|t| t.contains("第二句")));
    }
}

/// 单独打开的子代理跟着主会话一起放开，它的位子别的会话接着用，不会认错：再说、再关都说没有它，新开的、再载入的都答，话不会进了别的会话。
#[test]
fn a_subagent_opened_alone_goes_with_its_session() {
    for way in ["close", "delete"] {
        let fake = serve(boss);
        let mut e = Editor::phone(&format!("agents-seat-{way}"), &fake, "");
        let id = e.open();
        let kid = sent(&mut e, &id);
        e.asks("session/load", &e.of(&kid));
        assert_eq!(e.asks(&format!("session/{way}"), &e.of(&id)).1, "{}");
        let mut new = || {
            let line = e.asks("session/new", &format!("{{\"cwd\":{},\"mcpServers\":[]}}", quoted(&e.work()))).1;
            at(&line, &["sessionId"]).to_owned()
        };
        // 头一个用主会话的位子，后一个用它的。
        let ids = [new(), new()];
        let n = e.say(&kid, "说给子代理的");
        assert_eq!(code(e.through(&format!("\"id\":{n},")).last().unwrap()), "-32002");
        for id in &ids {
            let n = e.say(id, "你好");
            assert_eq!(stops(e.through(&format!("\"id\":{n},")).last().unwrap()), "\"end_turn\"");
        }
        assert!(!fake.texts().iter().any(|t| t.contains("说给子代理的")));
        let again = e.asks("session/load", &e.of(&kid)).1;
        assert_eq!(again.starts_with("-32002"), way == "delete", "{again}");
    }
}
