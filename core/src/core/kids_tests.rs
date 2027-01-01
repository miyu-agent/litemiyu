//! 子代理（`session/kids.rs`）的测试（`session_tests.rs` 的一个子模块）。派出去的命令是真的另起的进程，办法同 `mail_tests.rs`。
use super::mail::TOOL;
use super::*;
use crate::base::rpc;

/// 话里写着「跑：…」的，跑后面那段命令，跑完说一句；「后台：…」的在后台跑；「长：n」的说 n 个字；「再：…」的，跑完一条又跑；「定：n」的给自己定
/// 时间，再定 n - 1 次，到 0 说一句；「定以后：…」的，到点跑后面那段；「边跑边定：…」的跑那一段，也定一次；别的只答一句。
fn does(all: &str) -> Vec<u8> {
    let (role, said) = last_message(all);
    // 压缩过的，历史里有以前的话。
    let said = said.rsplit("</conversation-checkpoint>").next().unwrap();
    let after = |mark: &str| said.rsplit_once(mark).map(|x| x.1.split("\n</").next().unwrap().to_owned());
    let run = |c: String| call_reply(&[("c1", "shell", &shell_args(&c, ""))]);
    let later = |then: &str| call_reply(&[("w1", "schedule_wakeup", &wake_args("99999", then))]);
    match role.as_str() {
        "user" if said.contains("<subagent-report") => text_reply("收到了😀"),
        "user" if said.contains("跑：") => run(after("跑：").unwrap()),
        "user" if said.contains("定：0") => text_reply("看完了，结尾是中文"),
        "user" if let Some(c) = after("定以后：") => later(&format!("跑：{c}")),
        "user" if let Some(c) = after("边跑边定：") => call_reply(&[("c1", "shell", &shell_args(&c, "")), ("w1", "schedule_wakeup", &wake_args("99999", "定：0"))]),
        "user" if let Some(n) = after("定：") => later(&format!("定：{}", n.trim().parse::<u32>().unwrap() - 1)),
        "user" if said.contains("后台：") => call_reply(&[("c1", "shell", &super::jobs::bg(&after("后台：").unwrap()))]),
        "user" => match after("长：") {
            Some(n) => text_reply(&["头", &"字".repeat(n.trim().parse().unwrap()), "尾😀"].concat()),
            None => text_reply("好了，结尾是表情😀"),
        },
        _ if all.contains("没完没了") => run("true".into()),
        _ => text_reply("做完了，结尾是中文"),
    }
}

pub fn workers() -> Fake {
    serve(|req, _| Canned::whole(does(&body_of(req))))
}

/// 供应商写在配置里的：放开了的子代理再叫起来，照它自己的日志里记的模型去找，找得到。读配置会把配置项都放回去，测试自己要改的放在它后面。
pub fn home(name: &str, fake: &Fake) -> Rig {
    let mut r = rig(name, fake, false);
    let config = "[models]\nchat = \"p/m\"\n[providers.p]\nbase_url = URL\nkey = { secret = \"p\" }\n[providers.p.models.m]\nreasoning = [\"low\", \"high\"]\neffort = \"high\"\nprice.input = 1\nprice.output = 2\nprice.cache_read = 0.5\nprice.currency = \"CNY\"\n";
    std::fs::write(r.dir.join("config.toml"), config.replace("URL", &quote(&fake.url()))).unwrap();
    std::fs::write(r.dir.join("secrets.toml"), "p = \"sk-pppppp\"\n").unwrap();
    let mut c = Conf::at(&r.dir);
    c.data = r.dir.join("data");
    r.core = Core::with(c);
    r
}

/// 派它的会话看到的一份报告。
fn told(n: usize, title: &str, why: &str, body: &str) -> [String; 3] {
    [format!("j{n}"), why.into(), format!("<subagent-report job=\"j{n}\" title=\"{title}\" reason=\"{why}\">\n{body}\n</subagent-report>\n")]
}

/// 人看着会话 `seen` 时列出来的几行，不算主会话那一行：第几层、叫什么、收着几个，在做什么，工具和命令的开头；`*` 是在做事，`~` 是不写用时。
fn rows(r: &Rig, seen: SessionId) -> Vec<String> {
    let mark = |on: bool, c| if on { c } else { "" };
    let all = r.core.crew(seen);
    assert!((all[0].sid, all[0].depth, all[0].busy) == (r.core.boss(seen), 0, r.core.busy(r.core.boss(seen))));
    let one = |m: &Mate| format!("{}{}+{} {:?} {}|{}{}{}", m.depth, m.title, m.folded, m.doing, m.tool, m.said.get(..6).unwrap_or(m.said), mark(m.busy, "*"), mark(m.ms.is_none(), "~"));
    all[1..].iter().map(one).collect()
}

impl Rig {
    /// 写一份任务：跑 `script` 这段命令，里面能用 `tool`。
    fn task(&self, name: &str, script: &str) {
        let home = self.core.conf.data.parent().unwrap().display();
        std::fs::write(self.dir.join("work").join(name), format!("跑：export TESTHOST_HOME='{home}'; {TOOL}{script}")).unwrap();
    }

    /// 会话 `s` 早先派的第七个这时做完了，最后说的是 `said`，报告排着还没有交出去。它的日志是写好的，不发请求。
    pub fn worked(&mut self, s: SessionId, said: &str) {
        let mut id = String::new();
        fmt::uuid_v7(&mut id);
        let dir = self.core.session_dir(&id);
        std::fs::create_dir_all(&dir).unwrap();
        let rows = [r#"{"k":"user","text":"任务","from":"派它的"}"#.into(), format!(r#"{{"k":"assistant","text":"{said}","usage":{{"input":50,"output":5}}}}"#), r#"{"k":"end","reason":"completed"}"#.to_string(), String::new()];
        std::fs::write(dir.join("log.jsonl"), rows.join("\n")).unwrap();
        std::fs::write(dir.join("meta.json"), format!(r#"{{"id":"{id}","cwd":"/","parent":"{}","job":"j7","depth":1}}"#, self.core.id(s))).unwrap();
        let at = self.core.revive(&id, &mut self.lp).unwrap();
        self.core.kids.push(Kid { told: 0, owed: true, ..Kid::new(s.0, at.0, 7, "甲") });
        self.spin(|core, _| core.sessions[s.0 as usize].notes.iter().any(|n| n.job() == Some(7)));
    }

    /// 会话 `id` 的日志变得很长，一次扫不完：最后一行前面多几条回答。
    fn lengthen(&self, id: &str) {
        disk::wait();
        let path = self.core.session_dir(id).join("log.jsonl");
        let was = std::fs::read_to_string(&path).unwrap();
        let (rows, end) = was.trim_end().rsplit_once('\n').unwrap();
        let row = format!("{{\"k\":\"assistant\",\"text\":\"{}\"}}\n", "长😀".repeat(40_000));
        std::fs::write(&path, [rows, "\n", &row.repeat(8), end, "\n"].concat()).unwrap();
    }

    /// 会话 `boss` 给会话 `id` 的一封信，放好了。
    fn slip(&self, id: &str, boss: &str, said: &str) {
        crate::core::door::post(&self.core.session_dir(id), &format!("{{\"from\":\"{boss}\",\"title\":\"\",\"hops\":1}}\n{said}")).unwrap();
    }

    /// 等派出去的有 `n` 个停着等定时。
    fn sleeping(&mut self, n: usize) {
        self.spin(|core, _| core.kids.iter().filter(|k| core.sessions[k.at as usize].wake.is_some() && core.still(k.at as usize)).count() == n);
        self.idle_for(20);
    }

    /// 派出去的第 `k` 个挂着的定时这就到点。
    fn wake(&mut self, k: usize) {
        self.due(SessionId(self.core.kids[k].at));
        self.spin(|core, _| core.kids.get(k).is_none_or(|k| core.sessions[k.at as usize].wake.is_none()));
    }

    /// 会话 `s` 派出去的现在怎样：`jobs` 印的，去掉用时。
    fn jobs(&mut self, s: SessionId) -> Vec<String> {
        let said = self.ran(s, "tool jobs");
        said.lines().map(|l| l.split(", ").filter(|w| !w.contains(" ms")).collect::<Vec<_>>().join(", ")).collect()
    }

    /// 会话 `s` 的一条后台命令：跑 `script`，里面能用 `tool`。
    fn behind(&mut self, s: SessionId, script: &str) {
        let home = self.core.conf.data.parent().unwrap().display().to_string();
        super::jobs::spawn(self, s, &format!("export TESTHOST_HOME='{home}'; {TOOL}{script}"));
    }

    /// 派出去的都报完、放开了，会话 `s` 也停了。
    fn rest(&mut self, s: SessionId) {
        self.spin(|core, _| core.kids.is_empty() && !core.busy(s) && !core.sessions[s.0 as usize].roused());
        disk::wait();
    }

    /// 等派出去的有 `n` 个在跑命令。
    fn working(&mut self, n: usize) {
        self.spin(|core, _| core.kids.iter().filter(|k| matches!(&core.sessions[k.at as usize].st, St::Tool(run) if run.sh.is_some())).count() == n);
    }

    fn allow(&self, name: &str) {
        std::fs::write(self.dir.join("work").join(name), "").unwrap();
    }

    /// 会话 `s` 派出去的几个，照先后：会话编号。
    fn sent(&self, s: SessionId) -> Vec<String> {
        self.log_lines(s).iter().filter(|l| l.starts_with(log::SENT)).map(|l| field(l, &["said", "fields", "session"])).collect()
    }

    /// 日志里的几份报告：第几个、为什么、正文。
    fn told(&self, s: SessionId) -> Vec<[String; 3]> {
        let rows = self.log_lines(s).into_iter().filter(|l| field(l, &["agent"]) == "true");
        rows.map(|l| [field(&l, &["job"]), field(&l, &["report"]), field(&l, &["text"])]).collect()
    }

    /// 会话的日志，不管它开没开着。
    fn log_of(&self, id: &str) -> Vec<String> {
        std::fs::read_to_string(self.core.session_dir(id).join("log.jsonl")).unwrap().lines().map(String::from).collect()
    }
}

/// 派出去、做完、报回来：命令这就返回；报告单独开一轮；它的会话做完就放开，那一格下一个会话再用。
#[test]
fn a_subagent_does_its_task_and_reports_back() {
    let fake = workers();
    let mut r = home("k-one", &fake);
    let s = r.chat("垫一句");
    r.task("甲", &wait_for("go"));
    let said = r.ran(s, "tool agent --description '数文件 \"甲\"' - < 甲; tool jobs");
    let id = r.sent(s).remove(0);
    let dir = r.core.session_dir(&id);
    let (start, list) = said.split_at(said.find("j1 subagent").unwrap_or_else(|| panic!("{said}")));
    assert_eq!(start, format!("Started subagent j1: \"数文件 \"甲\"\". When it finishes, its report arrives as a message, which starts a new turn if this turn has ended; a reply given before then is followed by that turn. Its log is {}.\n", dir.join("log.jsonl").display()));
    assert!(list.starts_with("j1 subagent \"数文件 \"甲\"\": ") && list.ends_with(" ms\n"), "{list}");
    r.working(1);
    assert!(!r.core.busy(s) && r.told(s).is_empty());
    // 派它的那边：那一行写在命令的结果前面，请求里没有它。
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "end", "user", "assistant", "inner", "tool", "assistant", "end"]);
    let before = fake.bodies().into_iter().rfind(|b| b.contains("垫一句")).unwrap();
    assert!(!before.contains("agent/started"));
    r.allow("go");
    r.rest(s);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines)[9..], ["user", "assistant", "end"]);
    assert_eq!(r.told(s), [told(1, r"数文件 \u0022甲\u0022", "done", "做完了，结尾是中文")]);
    let get = |k: &str| field(&lines[9], &[k]);
    assert_eq!([get("title"), get("session"), get("quiet"), get("typed")], ["数文件 \"甲\"", &id, "<none>", "<none>"]);
    assert!(get("ms").parse::<u64>().is_ok(), "{}", lines[9]);
    // 两次请求：一次 120，一次 55。
    assert_eq!(get("spent"), r#"[{"model":"p/m","usage":{"input":150,"output":25,"cache_read":40,"cache_write":0,"cost":180000000,"currency":"CNY"}}]"#);
    // 它自己的会话：头一句是任务，前面说明它是谁；和派它的一样的系统提示、一样的工具。
    let own = r.log_of(&id);
    assert_eq!(kinds(&own), ["model", "effort", "user", "assistant", "tool", "assistant", "end"]);
    assert_eq!([field(&own[0], &["model"]), field(&own[1], &["effort"])], ["p/m", "high"]);
    let task = field(&own[2], &["text"]);
    assert!(task.starts_with("You are a subagent, started by another session to do one task.") && task.contains(&wait_for("go")), "{task}");
    let context = field(&own[2], &["context"]);
    assert!(context.contains("\nNeed the result of a background command or subagent? ") && context.contains("\n\nBefore doing a job by hand: "), "{context}");
    let theirs = fake.bodies().into_iter().find(|b| b.contains("You are a subagent")).unwrap();
    let tools = |b: &str| b[b.rfind("\"tools\":").unwrap()..].to_owned();
    assert_eq!((tools(&theirs), theirs.contains("\"system\"")), (tools(&before), before.contains("\"system\"")));
    let meta = std::fs::read_to_string(dir.join("meta.json")).unwrap();
    assert_eq!(["parent", "job", "depth", "preview"].map(|k| field(&meta, &[k])), [r.core.id(s), "j1", "1", "数文件 \"甲\""], "{meta}");
    assert_eq!(r.core.sessions.len(), 1, "它那一格收走了");
    assert!(!dir.join("sock").exists());
    assert_eq!(r.new_session().0, 1);
    // 撤回报告开的那一轮，报告还在；重开什么都不补。
    r.same_reopened(s);
    let s = r.reopen(s);
    assert!(r.core.sessions[s.0 as usize].notes.is_empty() && r.core.kids.is_empty());
    let said = r.ran(s, "tool jobs; tool jobs --action stop --id j1 || true; tool jobs --action stop --id j7 || true");
    let lines: Vec<&str> = said.lines().collect();
    assert!(lines[0].starts_with("j1 subagent \"数文件 \"甲\"\": done, ") && lines[1..] == ["j1 has already ended.", "There is no job j7."], "{said}");
}

#[test]
fn a_subagent_gets_the_memory_and_the_skills_too() {
    let fake = workers();
    let mut r = home("k-memory", &fake);
    r.core.conf.memory = Some(".testhost");
    r.core.conf.skills = r.dir.join("skills");
    std::fs::create_dir_all(r.dir.join("skills/pdf")).unwrap();
    std::fs::write(r.dir.join("skills/pdf/SKILL.md"), "---\ndescription: 读 PDF😀\n---\n").unwrap();
    std::fs::create_dir_all(r.dir.join("data/memory")).unwrap();
    std::fs::write(r.dir.join("data/memory/MEMORY.md"), "- [口味](taste.md) — 用中文回答😀\n").unwrap();
    let s = r.chat("垫一句");
    r.ran(s, "tool agent '看一眼😀' 看看; tool agent '再看一眼' 再看");
    r.rest(s);
    assert_eq!(r.told(s).len(), 2);
    let bodies = fake.bodies();
    let kids: Vec<_> = bodies.iter().filter(|b| b.contains("看一眼") && !b.contains("垫一句")).collect();
    assert_eq!(kids.len(), 2);
    assert!(kids.iter().all(|b| b.matches("<memory folder=").count() == 2 && b.contains("用中文回答😀") && b.matches("- pdf: 读 PDF😀 (").count() == 1), "{kids:?}");
    // 派它的一方一直只有头一句带着。
    assert!(bodies.iter().filter(|b| b.contains("垫一句")).all(|b| b.matches("<memory folder=").count() == 2));
}

/// 只问一句的接着一个派过子代理的会话：派不出新的，以前派的发话还叫得起来，照命令行上给的；在这里打开的别的会话还照配置里的。
#[test]
fn a_subagent_called_again_follows_what_was_given_on_the_command_line() {
    let fake = workers();
    let mut r = home("k-given", &fake);
    let other = r.chat("别的头一句");
    let s = r.chat("垫一句");
    r.ran(s, "tool agent '看一眼' 看看");
    r.rest(s);
    let [own, id] = [s, other].map(|s| r.core.id(s).to_owned());
    for id in [&own, &id] {
        r.core.release(id, &mut r.lp).unwrap();
    }
    disk::wait();
    r.core.hosts = true;
    r.core.choose(None, Some("甲专用的😀"), false);
    let s = r.core.load_session(&own, &mut r.lp).unwrap();
    r.core.single_turn(s, 0);
    let said = r.ran(s, &format!("tool agent '再派' 再派 2>&1 || true; tool send_message j1 又看看; tool send_message {} 去看看", &id[28..]));
    assert!(said.contains("no command \"agent\"") && said.contains("Message sent to j1."), "{said}");
    r.rest(s);
    r.spin(|core, _| core.sessions.iter().all(|s| s.idle() && !s.roused()));
    let bodies = fake.bodies();
    let given = |word: &str| bodies.iter().filter(|b| b.contains(word)).map(|b| b.contains("甲专用的😀")).collect::<Vec<_>>();
    // 子代理的两次、别的会话的两次。
    assert_eq!((given("You are a subagent"), given("别的头一句")), (vec![false, true], vec![false, false]));
    assert!(given("再派").iter().all(|&on| on));
}

/// 派二十个：同时在跑的至多四个，做完一个叫起下一个，都报回来，一个不重；排着的看得出排着。
#[test]
fn only_so_many_run_at_once() {
    let fake = workers();
    let mut r = home("k-many", &fake);
    let s = r.chat("垫一句");
    (0..20).for_each(|k| r.task(&format!("t{k}"), &wait_for(&format!("go{k}"))));
    r.ran(s, "for k in $(seq 0 19); do tool agent --description \"第 $k 个\" - < t$k; done | grep -c Started");
    r.working(4);
    let said = r.ran(s, "tool jobs");
    assert_eq!(["queued", "running"].map(|w| said.lines().filter(|l| l.contains(&format!(": {w}, "))).count()), [16, 4], "{said}");
    for k in 0..20 {
        r.allow(&format!("go{k}"));
        let left = 20 - k - 1;
        r.spin(|core, _| {
            assert!(core.kids.iter().filter(|k| k.go).count() <= 4, "多了");
            core.kids.len() <= left && core.kids.iter().filter(|k| k.go).count() == left.min(4)
        });
    }
    r.rest(s);
    let mut all = r.told(s);
    all.sort_by_key(|t| t[0][1..].parse::<u32>().unwrap());
    let want: Vec<_> = (0..20).map(|k| told(k + 1, &format!("第 {k} 个"), "done", "做完了，结尾是中文")).collect();
    assert_eq!(all, want);
    assert!(r.core.sessions.len() == 1 && r.core.sessions.capacity() < 4 && r.core.kids.capacity() == 0);
    r.same_reopened(s);
}

/// 太长的报告留头尾，说一声全文在哪；一个字都没有说的也说一声。内容里的收尾标签拆开。
#[test]
fn a_report_that_is_too_long_keeps_both_ends() {
    let _back = Back;
    let fake = workers();
    let mut r = home("k-long", &fake);
    opt::AGENT_CHARS.set(100);
    opt::AGENT_STEPS.set(3);
    let s = r.chat("垫一句");
    r.task("一直", "true # 没完没了");
    r.ran(s, "tool agent '长：5000' 量一量; tool agent --description 停不下来 - < 一直");
    r.rest(s);
    let mut all = r.told(s);
    all.sort();
    let path = r.core.session_dir(&r.sent(s)[0]).join("log.jsonl");
    let (head, tail) = (["头", &"字".repeat(49)].concat(), [&"字".repeat(48), "尾😀"].concat());
    let body = format!("The middle of this report was cut. {} has all of it.\n{head}\n[... 4903 characters omitted ...]\n{tail}", path.display());
    assert_eq!(all, [told(1, "量一量", "done", &body), told(2, "停不下来", "aborted", "The subagent stopped on an error: the turn reached its request limit: 3\nThe subagent ended without saying anything.")]);
    // 说到了上限的，它自己的日志里写着为什么停。
    let own = r.log_of(&r.sent(s)[1]);
    assert_eq!(kinds(&own).iter().filter(|k| *k == "assistant").count(), 3);
    assert!(own.last().unwrap().contains("the turn reached its request limit: 3"), "{}", own.last().unwrap());
}

/// 派了一个子代理，命令还没有结束，它的报告已经排着了：交回派它的会话和它的编号。
fn waiting(name: &str, fake: &Fake) -> (Rig, SessionId, String) {
    let mut r = home(name, fake);
    let s = r.chat("垫一句😀");
    r.task("做", "echo 一");
    let home = r.core.conf.data.parent().unwrap().display().to_string();
    std::fs::write(r.dir.join("work/派"), format!("export TESTHOST_HOME='{home}'; {TOOL}tool agent --description 甲 - < 做; {}", wait_for("go"))).unwrap();
    r.core.say(s, Said { text: "跑：. ./派".into(), ..Said::default() }, &mut r.lp);
    r.spin(|core, _| core.sessions[s.0 as usize].notes.iter().any(|n| n.job() == Some(1)));
    let id = r.sent(s).remove(0);
    (r, s, id)
}

/// 报告还排着的时候，它的会话被单独打开、又关掉了，那一格还换上了别的会话：派它的会话照样收到它说的那一份。
#[test]
fn a_report_that_waits_outlives_its_session() {
    let fake = workers();
    let (mut r, s, id) = waiting("k-shut", &fake);
    let kid = r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(kid));
    assert_eq!(r.core.depart(kid, &mut r.lp), ([0, 0], None));
    r.chat("别的会话里的话");
    r.allow("go");
    r.rest(s);
    assert_eq!(r.told(s), [told(1, "甲", "done", "做完了，结尾是中文")]);
}

/// 报告还排着的时候退出：它说的留得下来，下次打开时不说成没有做完。
#[test]
fn a_report_that_waits_is_kept_when_leaving() {
    let fake = workers();
    let (mut r, s, _) = waiting("k-leave", &fake);
    r.core.halt(s, &mut r.lp);
    crate::base::disk::wait();
    let s = r.reopen(s);
    r.core.carry_on(s, &mut r.lp);
    r.allow("go");
    r.rest(s);
    r.talk(s, "现在呢");
    assert_eq!(r.told(s), [told(1, "甲", "done", "做完了，结尾是中文")]);
}

/// 报告还排着的时候又叫它做第二件，这时退出，或者先按了停再退出：头一件说做完了，第二件说没有做完，各说一次。
#[test]
fn a_second_piece_of_work_that_waits_is_told_of_after_leaving() {
    for stop in [false, true] {
        let fake = workers();
        let mut r = home(&format!("k-second-{stop}"), &fake);
        let s = r.chat("垫一句😀");
        r.task("做", "echo 一");
        r.task("等", &wait_for("up"));
        let home = r.core.conf.data.parent().unwrap().display().to_string();
        let script = format!("export TESTHOST_HOME='{home}'; {TOOL}tool agent --description 甲 - < 做; until tool jobs | grep -q done; do sleep 0.02; done; tool send_message j1 - < 等; {}", wait_for("go"));
        std::fs::write(r.dir.join("work/派"), script).unwrap();
        r.core.say(s, Said { text: "跑：. ./派".into(), ..Said::default() }, &mut r.lp);
        r.spin(|core, _| core.kids.first().is_some_and(|k| k.due));
        if stop {
            r.core.cancel(s, &mut r.lp);
        }
        r.core.halt(s, &mut r.lp);
        crate::base::disk::wait();
        let s = r.reopen(s);
        r.core.carry_on(s, &mut r.lp);
        r.allow("go");
        r.allow("up");
        r.rest(s);
        r.talk(s, "现在呢");
        r.rest(s);
        let told = r.told(s);
        assert_eq!(told.iter().map(|t| [&*t[0], &*t[1]]).collect::<Vec<_>>(), [["j1", "done"], ["j1", "aborted"]], "{stop} {told:?}");
        assert!(told[0][2].contains("做完了，结尾是中文"), "{told:?}");
    }
}

/// 报告还排着的时候，它的日志在外面被截短了，又重新读过：不崩溃，报告照样交，只是没有那几句。
#[test]
fn a_report_that_waits_survives_a_log_cut_short() {
    let fake = workers();
    let (mut r, s, id) = waiting("k-cut", &fake);
    let kid = r.core.load_session(&id, &mut r.lp).unwrap();
    r.settle(kid);
    crate::base::disk::wait();
    let path = r.core.session_dir(&id).join("log.jsonl");
    let was = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, [was.lines().next().unwrap(), "\n"].concat()).unwrap();
    let _ = r.core.sessions[kid.0 as usize].log.sync(&mut meter());
    r.allow("go");
    r.rest(s);
    let told = r.told(s);
    assert!(told.len() == 1 && !format!("{told:?}").contains("做完了"), "{told:?}");
}

/// 停下：人在派它的会话里 `/stop`，它、它派的、再里面一层的、它们的命令都停；报告不叫醒，跟着下一句话走。
#[test]
fn stopping_a_session_stops_everything_it_sent_out() {
    let fake = workers();
    let mut r = home("k-stop", &fake);
    let s = r.chat("垫一句");
    r.task("最里", &wait_for("never"));
    r.task("里", &format!("tool agent --description 最里面的 - < 最里; {}", wait_for("never")));
    r.task("外", &format!("tool agent --description 里面的 - < 里; {}", wait_for("never")));
    r.ran(s, "tool agent --description 外面的 - < 外");
    r.working(3);
    let n = fake.bodies().len();
    assert_eq!([1, 2].map(|k| r.core.kids[k].parent), [0, 1].map(|k| r.core.kids[k].at));
    let pids: Vec<i32> = r.core.kids.iter().map(|k| match &r.core.sessions[k.at as usize].st { St::Tool(run) => run.sh.as_ref().unwrap().pid() as i32, _ => 0 }).collect();
    assert!(r.core.stop(s, &mut r.lp));
    r.spin(|core, _| core.kids.is_empty() || core.kids.iter().all(|k| !k.owed));
    r.idle_for(50);
    assert_eq!((fake.bodies().len(), r.told(s).len(), r.core.busy(s)), (n, 0, false), "不叫醒");
    assert_eq!((r.core.kids.len(), r.core.sessions.len()), (1, 2), "里面那两个不用报，这就放开了");
    // 命令都停了：收掉它们要一会儿。
    r.spin(|_, _| pids.iter().all(|&p| sys::sid(p) != p));
    r.talk(s, "怎么样了");
    r.rest(s);
    assert_eq!(r.told(s), [told(1, "外面的", "stopped", "The user stopped this.\nThe subagent ended without saying anything.")]);
    assert_eq!(fake.bodies().len(), n + 1);
    assert!(!r.core.stop(s, &mut r.lp));
    r.same_reopened(s);
}

/// 派它的模型停下它：报告不叫醒，写的不是人停的；停过的不能再叫起来。人在它的会话里停的，叫醒派它的。
#[test]
fn a_subagent_stopped_from_either_side_reports_once() {
    let fake = workers();
    let mut r = home("k-halt", &fake);
    let s = r.chat("垫一句");
    r.task("等", &wait_for("never"));
    r.ran(s, "tool agent --description 甲 - < 等; tool agent --description 乙 - < 等");
    r.working(2);
    let n = fake.bodies().len();
    let said = r.ran(s, "tool jobs --action stop --id j1; tool jobs --action stop --id j1 || true");
    assert_eq!(said, "Stopped j1.\nj1 has already ended.\n");
    r.spin(|core, _| core.kids.len() == 1);
    r.settle(s);
    assert_eq!(r.told(s), [told(1, "甲", "stopped", "The subagent ended without saying anything.")]);
    assert_eq!(fake.bodies().len(), n + 2, "跟着这一轮走，没有另开一轮");
    let sub = SessionId(r.core.kids[0].at);
    assert!(r.core.stop(sub, &mut r.lp));
    r.rest(s);
    assert_eq!(r.told(s)[1], told(2, "乙", "stopped", "The user stopped this.\nThe subagent ended without saying anything."));
    assert_eq!(fake.bodies().len(), n + 3, "叫醒了");
    let said = r.ran(s, "tool send_message j2 接着做 || true");
    assert!(said.contains("stopped"), "{said}");
    assert!(r.core.kids.is_empty());
}

/// 派它的停下时一起停的子代理，它约好的定时也是人停的：重开以后再和它说话，说的是人停的。
#[test]
fn a_wakeup_stopped_along_with_its_subagent_is_still_stopped_after_reopening() {
    let fake = workers();
    let mut r = home("k-halt-wake", &fake);
    let s = r.chat("垫一句");
    r.ran(s, "tool agent --description 甲 定：4");
    r.sleeping(1);
    let id = r.core.id(SessionId(r.core.kids[0].at)).to_owned();
    assert!(r.core.stop(s, &mut r.lp));
    r.spin(|core, _| core.kids.iter().all(|k| !k.owed));
    r.idle_for(50);
    r.restart();
    let sub = r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(sub));
    r.talk(sub, "接着说😀");
    let reasons: Vec<_> = r.log_lines(sub).iter().map(|l| field(l, &["reason"])).filter(|w| w == "stopped" || w == "aborted").collect();
    assert_eq!(reasons.last().map(String::as_str), Some("stopped"), "{:#?}", r.log_lines(sub));
}

/// 人看着的那个不在做事的时候输入 `/stop`：打断了的、在等回话的，这就停下、报告；做完了的没有可停的，还叫得起来。
#[test]
fn stopping_one_that_rests_reports_at_once() {
    let fake = workers();
    let mut r = home("k-restop", &fake);
    let s = r.chat("垫一句");
    r.task("等", &wait_for("never"));
    r.ran(s, "tool agent --description 甲 - < 等");
    r.working(1);
    let sub = SessionId(r.core.kids[0].at);
    r.core.hold(sub, sub, &mut r.lp);
    r.core.cancel(sub, &mut r.lp);
    r.settle(sub);
    r.idle_for(30);
    assert_eq!(rows(&r, sub), ["1甲+0 Interrupted |~"]);
    let (any, soon) = (r.core.stop(sub, &mut r.lp), r.lp.armed(K_KICK | sub.0));
    assert_eq!((any, soon), (true, true), "停下了它，不等别的事就报告");
    r.spin(|core, _| core.kids.iter().all(|k| !k.owed));
    r.idle_for(100);
    assert_eq!(r.told(s), [told(1, "甲", "stopped", "The user stopped this.\nThe subagent ended without saying anything.")]);
    assert_eq!(rows(&r, sub), ["1甲+0 Stopped |"]);
    // 做完了、人还看着的。
    r.core.hold(s, s, &mut r.lp);
    r.task("看", &wait_for("go"));
    r.ran(s, "tool agent --description 乙 - < 看");
    r.working(1);
    let sub = SessionId(r.core.kids[0].at);
    r.core.hold(sub, sub, &mut r.lp);
    r.allow("go");
    r.spin(|core, _| core.kids.iter().all(|k| !k.owed && k.hail == 0) && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    assert_eq!(rows(&r, sub), ["1乙+0 Done |"]);
    assert!(!r.core.stop(sub, &mut r.lp), "没有可停的");
    assert_eq!(rows(&r, sub), ["1乙+0 Done |"]);
    let said = r.ran(s, "tool send_message j2 再说一句");
    assert!(!said.contains("stopped"), "{said}");
    r.core.hold(s, s, &mut r.lp);
    r.rest(s);
    assert_eq!(r.told(s).iter().map(|t| t[1].as_str()).collect::<Vec<_>>(), ["stopped", "done", "done"]);
}

/// 刚派出去、刚给它发了话，它还没有看到那封信就停下了，人停的、模型停的都是：信到了也不照它做，只报告一次。
#[test]
fn one_stopped_before_it_reads_the_letter_does_not_start() {
    let fake = workers();
    let mut r = home("k-early", &fake);
    let s = r.chat("垫一句");
    r.task("甲", "touch 开工了");
    let n = fake.bodies().len();
    for (k, person) in [(0, true), (1, false)] {
        r.behind(s, "tool agent --description 甲 - < 甲");
        r.spin(|core, _| core.kids.first().is_some_and(|k| k.hail > 0));
        let j = r.core.kids[0].n;
        assert!(if person { r.core.stop(s, &mut r.lp) } else { r.core.call_off(s.0 as usize, j, &mut r.lp) });
        r.idle_for(100);
        r.talk(s, "怎么样了");
        r.rest(s);
        let who = if person { "The user stopped this.\n" } else { "" };
        assert_eq!(r.told(s)[k..], [told(j as usize, "甲", "stopped", &format!("{who}The subagent ended without saying anything."))]);
        assert!(!r.dir.join("work/开工了").exists() && !fake.bodies()[n..].iter().any(|b| b.contains("You are a subagent")));
    }
    // 做完了的又叫起来，也一样：信没有看到，派它的在等，所以也报。
    r.ran(s, "tool agent --description 乙 只说一句");
    r.rest(s);
    let (k, j) = (r.told(s).len(), r.told(s).last().unwrap()[0].clone());
    r.behind(s, &format!("tool send_message {j} - < 甲"));
    r.spin(|core, _| core.kids.first().is_some_and(|k| k.hail > 0));
    assert!(r.core.stop(s, &mut r.lp));
    r.idle_for(100);
    r.talk(s, "怎么样了");
    r.rest(s);
    assert_eq!(r.told(s)[k..], [told(j[1..].parse().unwrap(), "乙", "stopped", "The user stopped this.\nThe subagent ended without saying anything.")]);
    assert!(!r.dir.join("work/开工了").exists() && r.core.kids.is_empty());
}

/// 派它的回合早结束了，后台命令停下它：报告排着，不为它开一个回合。
#[test]
fn one_stopped_from_the_background_does_not_wake_the_session() {
    let fake = workers();
    let mut r = home("k-quiet", &fake);
    let s = r.chat("垫一句");
    r.task("等", &wait_for("never"));
    r.ran(s, "tool agent --description 甲 - < 等");
    r.working(1);
    let n = fake.bodies().len();
    r.behind(s, &format!("tool jobs --action stop --id j1; {}", wait_for("never")));
    r.spin(|core, _| core.sessions[0].notes.iter().any(|n| n.job() == Some(1)));
    r.idle_for(50);
    assert_eq!((fake.bodies().len(), r.told(s).len(), r.core.busy(s)), (n, 0, false));
    // 界面当场就知道。
    assert!(r.seen.iter().any(|x| x.contains("job j1 true")), "{:?}", r.seen);
    // 界面这时就读得到，和后来写进日志的那一行是同一份字；没有要全文的不去读它的日志。
    let [bare, full] = [false, true].map(|full| r.core.late(s, 0, full).map(|(n, raw)| (n, String::from_utf8(raw).unwrap())).unwrap());
    assert!(field(&bare.1, &["text"]).is_empty() && bare.1[10..] == full.1[full.1.len() + 10 - bare.1.len()..], "{bare:?}");
    r.talk(s, "怎么样了");
    assert_eq!(r.told(s), [told(1, "甲", "stopped", "The subagent ended without saying anything.")]);
    let line = r.log_lines(s).into_iter().find(|l| field(l, &["agent"]) == "true").unwrap();
    assert_eq!((full.0, format!(r#"{{"k":"user",{}"#, &full.1[1..full.1.len() - 1])), (1, line[..line.rfind(r#","at":"#).unwrap()].into()));
}

/// 正在收回答的时候后台命令派了一个：派出去的那一行等回答收完了才写，不插在半条回答中间，也在那条命令的回报前面。
#[test]
fn one_sent_out_while_an_answer_is_coming_in_is_logged_after_it() {
    let go = Arc::new(AtomicBool::new(false));
    let open = go.clone();
    let held = move || while !open.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let fake = serve_held(held, |req, _| {
        let all = body_of(req);
        if !last_message(&all).1.ends_with("慢慢说") {
            return Canned::whole(does(&all));
        }
        let whole = text_reply("说到一半，结尾是表情😀");
        let (a, b) = whole.split_at(whole.windows(13).position(|w| w == b"finish_reason").unwrap());
        Canned { parts: vec![a.to_vec(), b.to_vec()], gap_ms: 0, hold: false }
    });
    let mut r = home("k-mid", &fake);
    let s = r.chat("垫一句");
    r.task("快", "true");
    r.core.prompt(s, "慢慢说", &mut r.lp);
    r.pump(|seen| seen.last().is_some_and(|l| l.contains("说到一半")));
    r.behind(s, "tool agent --description 甲 - < 快");
    r.spin(|core, _| core.kids.first().is_some_and(|k| k.due && core.log(SessionId(k.at)).last().is_some_and(|e| e.kind == log::END)));
    // 派它的那条命令也结束了，回报排着。
    r.spin(|core, _| core.sessions[0].notes.iter().any(|n| n.job() == Some(1)));
    assert!(matches!(r.core.sessions[0].st, St::Req(_)) && r.sent(s).is_empty());
    go.store(true, Ordering::Relaxed);
    r.rest(s);
    let lines = r.log_lines(s);
    let at = ["说到一半", r#"{"k":"inner""#, "<command-ended", "<subagent-report"].map(|x| lines.iter().position(|l| l.contains(x)).unwrap());
    // 回报和报告谁先到不一定。
    assert!(at[0] < at[1] && at[1] < at[2].min(at[3]) && r.told(s).len() == 1, "{at:?} {lines:#?}");
    r.same_reopened(s);
}

/// 撤回派它的那一轮：停下，不报，也不再叫它；重做是停下再派一个。撤回后面的一轮，它照做。
#[test]
fn taking_back_the_turn_that_sent_it_out_stops_it() {
    let fake = workers();
    let mut r = home("k-undo", &fake);
    let s = r.chat("垫一句");
    r.task("等", &wait_for("go"));
    r.ran(s, "tool agent --description 甲 - < 等");
    r.working(1);
    r.talk(s, "后面一句");
    assert_eq!(r.undo(s).as_deref(), Some("后面一句"));
    r.idle_for(30);
    assert_eq!((r.core.kids.len(), r.core.kids[0].n), (1, 1));
    assert!(r.core.redo(s, &mut r.lp));
    r.spin(|core, _| core.kids.len() == 1 && core.kids[0].n == 2 && !core.busy(s));
    r.working(1);
    assert!(r.undo(s).unwrap().starts_with("跑："));
    r.rest(s);
    assert!(r.told(s).is_empty() && r.core.sessions[s.0 as usize].notes.is_empty());
    // 报告开的那一轮撤掉，报告还在排着，跟着下一句走。
    r.ran(s, "tool agent --description 乙 - < 等");
    r.allow("go");
    r.rest(s);
    assert_eq!(r.told(s).len(), 1);
    assert_eq!(r.undo(s).as_deref(), Some(""));
    r.talk(s, "再说");
    assert_eq!(r.told(s).len(), 2);
    assert!(last_message(fake.bodies().last().unwrap()).1.contains("<subagent-report job=\"j3\""));
    r.same_reopened(s);
}

/// 程序没了：重开以后说一声，只说一次；它自己的会话还打得开，人说了话才接着做。退出时有计划地停下的也一样。
#[test]
fn what_was_running_when_the_program_went_away_is_reported_as_aborted() {
    for planned in [false, true] {
        let fake = workers();
        let mut r = home(&format!("k-gone-{planned}"), &fake);
        let s = r.chat("垫一句");
        r.task("等", &wait_for("never"));
        r.ran(s, "tool agent --description '甲 <1>' - < 等");
        r.working(1);
        let id = r.sent(s).remove(0);
        if planned {
            r.core.halt(s, &mut r.lp);
        }
        disk::wait();
        let s = r.reopen(s);
        assert!(!r.core.carry_on(s, &mut r.lp), "派它的那一轮早就完了");
        // 它的日志最后一行只写进去半截。
        let mut torn = std::fs::File::options().append(true).open(r.core.session_dir(&id).join("log.jsonl")).unwrap();
        std::io::Write::write_all(&mut torn, "{\"k\":\"assistant\",\"text\":\"写到一半".as_bytes()).unwrap();
        let n = fake.bodies().len();
        r.idle_for(30);
        assert_eq!(fake.bodies().len(), n, "不自己开回合");
        r.talk(s, "现在呢");
        assert_eq!(r.told(s), [told(1, r"甲 \u003c1\u003e", "aborted", "The subagent ended without saying anything.")]);
        let s = r.reopen(s);
        r.talk(s, "又重开");
        assert_eq!(r.told(s).len(), 1);
        let sub = r.core.load_session(&id, &mut r.lp).unwrap();
        r.settle(sub);
        let end = r.log_lines(sub).into_iter().rfind(|l| l.starts_with(r#"{"k":"end""#)).unwrap();
        assert_eq!(field(&end, &["reason"]), if planned { "restarted" } else { "aborted" });
        assert!(!r.core.carry_on(sub, &mut r.lp) && !r.core.busy(sub), "派它的已经知道它没有做完");
        r.talk(sub, "接着说");
        assert!(field(r.log_lines(sub).iter().rfind(|l| l.starts_with(r#"{"k":"user""#)).unwrap(), &["text"]).contains("<user-message>\n接着说\n</user-message>"));
        assert!(r.core.kids.is_empty());
    }
}

/// 排着、还没有轮到就退出了：单独打开它，任务写在它的日志里，不自己开始做；人说了话，任务在前、话在后，一起交给模型。日志一次扫不完、马上就说话的，派它的
/// 会话也在这里开着的，都一样。以后派它的又给它发话，照常做、照常报。
#[test]
fn one_still_queued_when_the_program_went_away_does_not_start_when_opened_alone() {
    for (planned, long, beside) in [(false, false, false), (true, false, true), (true, true, false)] {
        let fake = workers();
        let mut r = home(&format!("k-queued-{planned}-{long}"), &fake);
        let s = r.chat("垫一句");
        opt::AGENTS.set(1);
        r.task("等", &wait_for("never"));
        r.ran(s, "tool agent --description 甲 - < 等; tool agent --description 乙 '数一数，结尾是表情😀'");
        r.working(1);
        r.spin(|core, _| core.sessions.iter().any(|s| s.sub && s.roused()));
        let id = r.sent(s).remove(1);
        if planned {
            r.core.halt(s, &mut r.lp);
        }
        disk::wait();
        let path = r.core.session_dir(&id).join("log.jsonl");
        assert_eq!(std::fs::read_dir(path.with_file_name("inbox")).unwrap().count(), 1, "还没有看过");
        if long {
            // 早先做过一次，很长。
            let row = format!("{{\"k\":\"assistant\",\"text\":\"{}\"}}\n", "长😀".repeat(40_000));
            std::fs::write(&path, [r#"{"k":"user","text":"早先的任务"}"#, "\n", &row.repeat(8), r#"{"k":"end","reason":"completed"}"#, "\n"].concat()).unwrap();
        }
        let mut s = r.reopen(s);
        if !beside {
            r.restart();
            s = SessionId(9);
        }
        let n = fake.bodies().len();
        let sub = r.core.load_session(&id, &mut r.lp).unwrap();
        assert_eq!(r.core.loading(sub), long);
        if !long {
            r.idle_for(50);
            assert!(fake.bodies().len() == n && !r.core.busy(sub) && r.core.kids.is_empty(), "不自己开回合");
        }
        r.core.prompt(sub, "先说说进度", &mut r.lp);
        r.spin(|core, _| fake.bodies().len() > n && !core.busy(sub));
        let all = fake.bodies().split_off(n);
        let at = |said: &str| all[0].find(said).unwrap_or_else(|| panic!("没有 {said}"));
        assert!(all.len() == 1 && at("数一数，结尾是表情😀") < at("先说说进度"), "{all:?}");
        let rows: Vec<String> = r.log_lines(sub).iter().rev().filter(|l| ["{\"k\":\"user", "{\"k\":\"end"].iter().any(|k| l.starts_with(k))).take(4).map(|l| field(l, &["reason"]) + &field(l, &["from"])).collect();
        let boss = field(r.log_lines(sub).iter().rfind(|l| l.contains("数一数")).unwrap(), &["from"]);
        assert_eq!(rows.iter().map(|r| r.replace("<none>", "")).collect::<Vec<_>>(), ["completed", "", "aborted", &boss]);
        disk::wait();
        assert_eq!(std::fs::read_dir(path.with_file_name("inbox")).unwrap().count(), 0, "写进日志了就不留着");
        if beside {
            r.talk(s, "现在呢");
            r.ran(s, "tool send_message j2 再数一遍");
            r.rest(s);
            assert_eq!(r.told(s).iter().map(|t| [&*t[0], &*t[1]].concat()).collect::<Vec<_>>(), ["j1aborted", "j2aborted", "j2done"]);
        }
        r.same_reopened(sub);
    }
}

/// 单独打开了子代理的会话，打开以后马上到的信不算排着的：照常开回合。日志很长、还没有读完就到了的也是。
#[test]
fn what_comes_right_after_it_is_opened_alone_is_answered() {
    for long in [false, true] {
        let fake = workers();
        let mut r = home(&format!("k-just-{long}"), &fake);
        let s = r.chat("垫一句");
        r.ran(s, "tool agent --description 甲 '数一数，结尾是表情😀'");
        r.rest(s);
        let (id, boss) = (r.sent(s).remove(0), r.core.id(s).to_owned());
        r.restart();
        if long {
            r.lengthen(&id);
        }
        let n = fake.bodies().len();
        // 写盘线程停着：打开以后的头一遍还没有看，信先到了。
        let stuck = disk::tests::stall();
        let sub = r.core.load_session(&id, &mut r.lp).unwrap();
        assert_eq!(r.core.loading(sub), long);
        r.slip(&id, &boss, "接着做");
        drop(stuck);
        disk::wait();
        r.spin(|core, _| fake.bodies().len() > n && !core.busy(sub));
        assert!(fake.bodies()[n].contains("接着做"));
        assert!(!r.log_lines(sub).iter().any(|l| l.contains("\"aborted\"")), "没有当成停在一半的");
    }
}

/// 做完了、日志很长的又叫起来，日志还没有读完就停下了：信没有看到，留在收件目录里，不写进它的日志。
#[test]
fn one_stopped_while_its_long_log_is_read_leaves_the_letter_where_it_is() {
    let fake = workers();
    let mut r = home("k-early-long", &fake);
    let s = r.chat("垫一句");
    r.ran(s, "tool agent --description 甲 只说一句");
    r.rest(s);
    let (id, boss, n) = (r.sent(s).remove(0), r.core.id(s).to_owned(), r.core.sessions[s.0 as usize].jobs);
    r.lengthen(&id);
    let dir = r.core.session_dir(&id);
    let was = std::fs::read_to_string(dir.join("log.jsonl")).unwrap();
    r.slip(&id, &boss, "接着做，结尾是表情😀");
    assert!(r.core.rouse(s.0 as usize, n, &mut r.lp) && r.core.loading(SessionId(r.core.kids[0].at)));
    assert!(r.core.call_off(s.0 as usize, n, &mut r.lp));
    r.spin(|core, _| !core.kids[0].owed);
    r.talk(s, "怎么样了");
    r.rest(s);
    assert_eq!(r.told(s).iter().map(|t| t[1].as_str()).collect::<Vec<_>>(), ["done", "stopped"]);
    let now = std::fs::read_to_string(dir.join("log.jsonl")).unwrap();
    assert!(now.starts_with(&was) && !now[was.len()..].contains("接着做"), "{}", &now[was.len()..]);
    assert_eq!(std::fs::read_dir(dir.join("inbox")).unwrap().count(), 1);
}

/// 交出去的时候说停下了几个子代理：只算这个会话派的，别的会话派的照常做。
#[test]
fn a_session_handed_over_counts_only_its_own_subagents() {
    let fake = workers();
    let mut r = home("k-handover-own", &fake);
    let [s, here] = [0, 1].map(|_| r.chat("垫一句"));
    r.task("等", &wait_for("never"));
    for s in [s, here] {
        r.ran(s, "tool agent --description 甲 - < 等");
    }
    r.working(2);
    r.spin(|core, _| !core.busy(s) && !core.busy(here));
    r.core.hold(here, here, &mut r.lp);
    assert_eq!(r.asked(s), Ok([0, 1]));
    assert_eq!(r.core.kids.iter().map(|k| k.parent).collect::<Vec<_>>(), [here.0]);
    r.working(1);
}

/// 别的窗口要它的时候，后台命令、派出去的都停下，锁都放开；那边看到的是「没有做完」，不再为它们发请求。看着子代理就是看着派它的；子代理自己
/// 不单独给。人打开过的子代理也放开。
#[test]
fn a_session_handed_over_stops_its_subagents_and_lets_them_go() {
    for seen in [false, true] {
        let fake = workers();
        let mut r = home(&format!("k-handover-{seen}"), &fake);
        let s = r.chat("垫一句");
        let here = r.new_session();
        r.task("等", &wait_for("never"));
        r.behind(s, "exec sleep 60");
        let pid = r.core.jobs[0].pid();
        r.ran(s, "tool agent --description 甲 - < 等; tool agent --description 乙 - < 等");
        r.working(2);
        r.spin(|core, _| !core.busy(s));
        let kids = r.sent(s);
        let kid = SessionId(r.core.kids[0].at);
        r.open(kid);
        r.core.hold(kid, kid, &mut r.lp);
        assert_eq!([s, kid].map(|s| r.asked(s)), [Err(false), Err(false)]);
        if seen {
            assert_eq!(r.core.load_session(&kids[0], &mut r.lp), Ok(kid));
        }
        r.core.hold(here, here, &mut r.lp);
        assert_eq!(r.asked(kid), Err(false));
        let (id, n) = (r.core.id(s).to_owned(), fake.bodies().len());
        assert_eq!(r.asked(s), Ok([1, 2]));
        assert!(r.core.kids.is_empty() && r.core.jobs.is_empty() && !r.core.seated(kid) && !r.core.running(&kids[0]));
        r.spin(|_, _| !super::jobs::alive(pid));
        let mut b = r.other();
        assert_eq!([0, 1].map(|k: usize| b.load_session(&kids[k], &mut Loop::new()).is_ok()), [true, true], "{seen}");
        drop(b);
        disk::wait();
        r.core.hold(SessionId(9), SessionId(9), &mut r.lp);
        r.restart();
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        r.talk(s, "现在呢");
        assert_eq!(r.told(s).iter().map(|t| [&*t[0], &*t[1]].concat()).collect::<Vec<_>>(), ["j2aborted", "j3aborted"]);
        assert_eq!(fake.bodies().len(), n + 1);
        r.same_reopened(s);
    }
}

/// 在等回话的时候程序没了：它还没有做完，重开以后照样说一声。
#[test]
fn one_waiting_for_an_answer_when_the_program_went_away_is_reported_too() {
    let fake = workers();
    let mut r = home("k-asked", &fake);
    let s = r.chat("垫一句");
    r.task("问", "tool send_message parent '用哪个？'");
    r.ran(s, "tool agent --description 甲 - < 问");
    r.spin(|core, _| core.kids.iter().all(|k| k.rests) && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    disk::wait();
    let s = r.reopen(s);
    r.talk(s, "现在呢");
    assert_eq!(r.told(s).iter().map(|t| t[1].as_str()).collect::<Vec<_>>(), ["waiting", "aborted"]);
    r.same_reopened(s);
}

/// 做完了还能再叫它：接着原来的会话做，做完再报一份；头一份里的用量不重算。
#[test]
fn a_finished_subagent_can_be_asked_again() {
    let fake = workers();
    let mut r = home("k-again", &fake);
    let s = r.chat("垫一句");
    r.ran(s, "tool agent 数一数 甲");
    r.rest(s);
    let said = r.ran(s, "tool send_message j1 '再数一遍😀'; tool jobs");
    assert!(said.contains("j1 subagent \"甲\": "), "{said}");
    r.rest(s);
    assert_eq!(r.told(s), [told(1, "甲", "done", "好了，结尾是表情😀"), told(1, "甲", "done", "好了，结尾是表情😀")], "{:#?} {:#?}", r.log_of(&r.sent(s)[0]), r.log_lines(s));
    let id = &r.sent(s)[0];
    assert_eq!(r.sent(s), [id.clone(), id.clone()]);
    let own = r.log_of(id);
    assert_eq!(kinds(&own), ["model", "effort", "user", "assistant", "end", "user", "assistant", "end"]);
    assert!(field(&own[5], &["text"]) == "再数一遍😀" && !own[5].contains("<model "), "还是那个模型：{}", own[5]);
    let spent: Vec<String> = r.log_lines(s).iter().filter(|l| field(l, &["agent"]) == "true").map(|l| field(l, &["spent"])).collect();
    assert_eq!(spent[0], spent[1]);
    // 人打开过的：做完了还开着。
    let sub = r.core.load_session(id, &mut r.lp).unwrap();
    r.settle(sub);
    r.ran(s, "tool send_message j1 又一遍");
    r.rest(s);
    assert_eq!((r.told(s).len(), r.core.id(sub)), (3, id.as_str()));
    r.same_reopened(s);
}

/// 它有话要问：报的是在等，派它的答了才接着做，做完再报；等的时候不占名额。
#[test]
fn a_question_to_the_parent_is_reported_as_waiting() {
    let _back = Back;
    let fake = workers();
    let mut r = home("k-ask", &fake);
    opt::AGENTS.set(1);
    let s = r.chat("垫一句");
    r.task("问", "tool send_message parent '用哪个？'");
    r.ran(s, "tool agent --description 甲 - < 问");
    r.spin(|core, _| core.kids.iter().all(|k| k.rests) && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    disk::wait();
    assert_eq!(rows(&r, s), ["1甲+0 Waiting |~"]);
    let id = r.sent(s).remove(0);
    assert_eq!(r.told(s), [told(1, "甲", "waiting", "做完了，结尾是中文")]);
    assert_eq!(r.mail(s).iter().map(|m| (m.0.as_str(), m.2.contains("用哪个？"))).collect::<Vec<_>>(), [(id.as_str(), true)]);
    // 不占名额：另派一个，这就跑完。
    r.ran(s, "tool agent 别的 乙");
    r.spin(|core, _| core.kids.len() == 1 && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    r.ran(s, "tool send_message j1 用第二个");
    r.rest(s);
    let all = r.told(s);
    assert_eq!(all.iter().map(|t| (t[0].as_str(), t[1].as_str())).collect::<Vec<_>>(), [("j1", "waiting"), ("j2", "done"), ("j1", "done")]);
    r.same_reopened(s);
}

/// 信一放好它就读得到：做得快的，那边的命令还没说「信放好了」，它已经报完了。照样报一次，说了以后不再等第二份。
#[test]
fn a_worker_quicker_than_the_command_that_wrote_to_it_reports_once() {
    let fake = workers();
    let mut r = home("k-quick", &fake);
    let s = r.chat("垫一句");
    r.task("问", "tool send_message parent '用哪个？'");
    r.ran(s, "tool agent --description 甲 - < 问");
    r.spin(|core, _| core.kids.iter().all(|k| k.rests) && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    let id = r.sent(s).remove(0);
    let dir = r.core.session_dir(&id);
    let letter = format!("{{\"from\":\"{}\",\"title\":\"\",\"hops\":1}}\n接着做", r.core.sessions[0].id);
    // 头一次它在等回话；第二次报完已经放开了，人开着它。
    for (k, why) in ["done", "done"].iter().enumerate() {
        if k == 1 {
            r.rest(s);
            r.core.load_session(&id, &mut r.lp).unwrap();
            r.spin(|core, _| core.sessions.iter().all(|s| matches!(s.st, St::Idle)));
        }
        crate::core::door::post(&dir, &letter).unwrap();
        disk::wait();
        r.spin(|core, _| core.log(s).entries().iter().filter(|e| e.kind == log::USER && e.flags & log::AGENT == log::AGENT).count() == k + 2);
        assert!(r.core.rouse(0, 1, &mut r.lp));
        assert!(r.core.kids.iter().all(|k| k.works_for(0)));
        r.rest(s);
        assert_eq!((r.told(s).len(), r.sent(s).len(), &*r.told(s)[k + 1][1]), (k + 2, k + 1, *why));
    }
    r.same_reopened(s);
}

/// 它说完了，它在后台起的命令、它派的还没有完：先不报。它们完了，它又说完一轮才报，报的是最后说的。
#[test]
fn a_subagent_reports_when_everything_it_started_is_done() {
    for (k, last) in ["好了，结尾是表情😀", "收到了😀"].into_iter().enumerate() {
        let fake = workers();
        let mut r = home("k-whole", &fake);
        let s = r.chat("垫一句");
        r.task("里", &wait_for("go"));
        r.task("外", "tool agent --description 里面的 - < 里");
        if k == 0 {
            std::fs::write(r.dir.join("work/外"), format!("后台：{}", wait_for("go"))).unwrap();
        }
        r.ran(s, "tool agent --description 外面的 - < 外");
        r.spin(|core, _| core.sessions.get(1).is_some_and(|s| matches!(s.st, St::Idle) && s.log.last().is_some_and(|e| e.kind == log::END)));
        r.idle_for(50);
        assert!(r.told(s).is_empty() && r.core.kids[0].owed && r.core.running(&r.core.id(s).to_owned()));
        r.allow("go");
        r.rest(s);
        assert_eq!(r.told(s), [told(1, "外面的", "done", last)]);
        r.same_reopened(s);
    }
}

/// 派出去、报回来都在同一轮里：撤掉这一轮，报告跟着没了，不再给一遍。
#[test]
fn a_report_taken_back_with_its_task_does_not_come_again() {
    let fake = workers();
    let mut r = home("k-same", &fake);
    let s = r.chat("垫一句");
    r.task("快", "true");
    r.ran(s, "tool agent --description 甲 - < 快; until tool jobs | grep -q done; do sleep 0.02; done");
    r.rest(s);
    assert_eq!((r.told(s).len(), r.turns_ended()), (1, 2 + 1));
    assert!(r.undo(s).is_some());
    assert!(r.core.sessions[0].notes.is_empty());
    r.same_reopened(s);
}

/// 最深的一层不再派，教学里也不提；子代理只和派它的、它派的说话。
#[test]
fn the_deepest_level_sends_out_no_more() {
    let _back = Back;
    let fake = workers();
    let mut r = home("k-deep", &fake);
    opt::AGENT_DEPTH.set(1);
    let s = r.chat("垫一句");
    r.task("看", "tool list > 有什么.txt; tool agent 再派 || true");
    r.ran(s, "tool agent --description 甲 - < 看");
    r.rest(s);
    let list = std::fs::read_to_string(r.dir.join("work/有什么.txt")).unwrap();
    assert!(list.starts_with("jobs: ") && list.contains("\nsend_message: ") && !list.contains("agent:") && !list.contains("sessions:"), "{list}");
    assert_eq!(r.told(s).len(), 1);
    let id = r.sent(s).remove(0);
    let own = r.log_of(&id).into_iter().find(|l| l.starts_with(r#"{"k":"user""#)).unwrap();
    assert!(own.contains("Need the result of a background command? ") && own.contains("Before doing a job by hand: "), "{own}");
    assert_eq!(std::fs::read_dir(r.core.conf.data.join("sessions")).unwrap().count(), 2, "没有派成的不留目录");
}

/// 人在它的会话里插话：交给它的包一层，报告里说一声；人打断的不算做完，接着说完了才报。
#[test]
fn a_person_can_talk_to_a_subagent() {
    for undone in [false, true] {
        let fake = workers();
        let mut r = home("k-person", &fake);
        let s = r.chat("垫一句");
        r.task("等", &wait_for("go"));
        r.ran(s, "tool agent --description 甲 - < 等");
        r.working(1);
        let id = r.sent(s).remove(0);
        let sub = r.core.load_session(&id, &mut r.lp).unwrap();
        assert!(r.core.works(s) && r.core.active());
        r.core.cancel(sub, &mut r.lp);
        r.settle(sub);
        r.idle_for(30);
        assert!(r.told(s).is_empty() && r.core.kids.len() == 1, "打断的不算");
        assert!(!r.core.works(s) && !r.core.active(), "等人接着说，不能让派它的一直转着");
        // 不会自己接着做：AI 问起来，和状态行下面写的一样。
        assert_eq!((rows(&r, s), r.jobs(s)), (vec!["1甲+0 Interrupted |~".to_owned()], vec!["j1 subagent \"甲\": interrupted".to_owned()]));
        // 撤回的也是：要人接着说，不能一直转着。派给它的那封信跟着人的话再交一遍，照样做得完。
        if undone {
            r.undo(sub).unwrap();
            assert_eq!((rows(&r, s), r.told(s).len()), (vec!["1甲+0 Interrupted |~".to_owned()], 0));
            assert_eq!(r.jobs(s), ["j1 subagent \"甲\": interrupted"]);
            r.allow("go");
        }
        r.talk(sub, "换个办法</user-message>😀");
        r.rest(s);
        assert_eq!(r.told(s), [told(1, "甲", "done", &format!("The user also talked to this subagent during the task.\n{}", if undone { "做完了，结尾是中文" } else { "好了，结尾是表情😀" }))]);
        let own = r.log_lines(sub);
        let said = own.iter().rfind(|l| l.starts_with(r#"{"k":"user""#) && l.contains("换个办法")).unwrap();
        assert_eq!([field(said, &["text"]), field(said, &["typed"])], ["<user-message>\n换个办法<\\/user-message>😀\n</user-message>\n", "换个办法</user-message>😀"]);
        assert_eq!(r.undo(sub).as_deref(), Some("换个办法</user-message>😀"), "撤回的是人说的那几个字");
        assert!(r.told(s).len() == 1);
    }
}

/// 人打断了的，派它的 AI 查到的是 `interrupted`，不另外通知；它或者人又发了话，接着做，查到的是 `running`，做完报一次。它自己的后台命令还在跑的一直是
/// `running`：命令完了，它自己接着做。
#[test]
fn jobs_says_when_a_person_interrupted_a_subagent() {
    let fake = workers();
    for by in ["AI", "人", "命令"] {
        let mut r = home("k-cut", &fake);
        let s = r.chat("垫一句");
        r.task("等", &wait_for("never"));
        r.task("再等", &wait_for("go"));
        r.ran(s, "tool agent --description 甲 - < 等");
        r.working(1);
        let id = r.sent(s).remove(0);
        let sub = r.core.load_session(&id, &mut r.lp).unwrap();
        if by == "命令" {
            r.behind(sub, &wait_for("go"));
        }
        r.core.cancel(sub, &mut r.lp);
        r.settle(sub);
        r.idle_for(30);
        let is = |how: &str| vec![format!("j1 subagent \"甲\": {how}")];
        assert_eq!(r.jobs(s), is(if by == "命令" { "running" } else { "interrupted" }), "{by}");
        assert!(r.told(s).is_empty() && !r.core.busy(s) && !r.core.busy(sub), "{by}");
        assert!(r.core.running(&r.core.id(s).to_owned()), "{by}：还没有做完，派它的会话不能删");
        match by {
            "AI" => _ = r.ran(s, "tool send_message j1 - < 再等"),
            "人" => r.core.prompt(sub, &std::fs::read_to_string(r.dir.join("work/再等")).unwrap(), &mut r.lp),
            _ => {}
        }
        if by != "命令" {
            r.working(1);
            assert_eq!(r.jobs(s), is("running"), "{by}");
        }
        r.allow("go");
        r.rest(s);
        assert_eq!((r.told(s).len(), r.jobs(s)), (1, is("done")), "{by}");
    }
}

/// 删掉派它的会话，它的会话一起删，开着的也是；还有没做完的不删。
#[test]
fn deleting_a_session_deletes_what_it_sent_out() {
    let fake = workers();
    let mut r = home("k-erase", &fake);
    let s = r.chat("垫一句");
    r.task("里", "true");
    r.task("外", "tool agent --description 里面的 - < 里");
    r.ran(s, "tool agent --description 外面的 - < 外");
    r.rest(s);
    let (id, sub) = (r.core.id(s).to_owned(), r.sent(s).remove(0));
    let at = r.core.load_session(&sub, &mut r.lp).unwrap();
    r.settle(at);
    let root = r.core.conf.data.join("sessions");
    let left = || std::fs::read_dir(&root).unwrap().count();
    assert_eq!(left(), 3);
    assert!(r.core.under(&sub, &id) && r.core.under(&sub, &sub) && r.core.under(&id, &id) && !r.core.under(&id, &sub));
    // 又派一个还没有做完的：都不删，开着的照样开着。
    r.task("等", &wait_for("go"));
    r.ran(s, "tool agent --description 等着 - < 等");
    r.working(1);
    assert!(r.core.running(&id));
    r.core.erase(&id, &mut r.lp);
    assert_eq!((r.core.erased(), left(), r.core.id(at)), (vec![(id.clone(), Err(String::new()))], 4, &*sub));
    r.allow("go");
    r.rest(s);
    r.core.erase(&id, &mut r.lp);
    disk::wait();
    assert_eq!((r.core.erased(), left()), (vec![(id, Ok(false))], 0));
    assert!(r.core.sessions.iter().all(|s| s.id == NOBODY));
}

/// 还在做的，派出它的那一行压缩掉了：跟着环境信息再告诉一遍，照那里写的停得掉。做完了的、停了的、那一行还留着的不说。
#[test]
fn what_is_still_working_is_told_after_compacting() {
    let fake = workers();
    let mut r = home("k-fold", &fake);
    opt::TAIL_TOKENS.set(0);
    let s = r.chat("垫一句");
    r.task("等", &wait_for("go"));
    r.ran(s, "seq 1 3000; tool agent 做完的 乙; tool agent --description '甲 <一>' - < 等");
    r.spin(|core, _| core.kids.len() == 1 && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    r.working(1);
    assert!(r.compact(s));
    // `seq` 的输出太长，用掉了 j1。
    let row = field(r.log_lines(s).iter().rfind(|l| l.starts_with(r#"{"k":"compact""#)).unwrap(), &["context"]);
    let log = r.core.session_dir(&r.sent(s)[1]).join("log.jsonl");
    let how = r#""$TESTHOST_BIN" tool jobs --action stop --id j3"#;
    let want = format!("<active-subagent job=\"j3\" title=\"甲 \\u003c一\\u003e\">\nWhen it finishes, its report arrives as a message. Its log is {}. To stop it: `{how}`.\n</active-subagent>\n", log.display());
    assert!(row.ends_with(&want) && row.matches("<active-").count() == 1, "{row}");
    r.ran(s, "seq 1 3000");
    let n = r.core.log(s).len();
    r.ran(s, "tool agent --description 丙 - < 等");
    r.working(2);
    super::active::keep(&mut r, s, n);
    let row = field(&r.row(s), &["context"]);
    assert!(row.ends_with(&want) && row.matches("<active-").count() == 1, "{row}");
    // 刚停下，报告还没有交。
    assert!(r.core.stop(SessionId(r.core.kids[1].at), &mut r.lp));
    let mut left = String::new();
    let e = r.core.log(s).len() as u32;
    r.core.going(0, e, 0, &mut left);
    assert_eq!(left, want);
    // 叫不了 `jobs` 的，不说怎么停。
    for off in ["shell", "jobs"] {
        left.clear();
        r.core.going(0, e, preset::off(&format!("features.{off} = false")), &mut left);
        assert_eq!(left, want.replace(&format!(" To stop it: `{how}`."), ""), "{off}");
    }
    r.spin(|core, _| core.kids.len() == 1);
    r.settle(s);
    opt::TAIL_TOKENS.set(0);
    assert_eq!(r.ran(s, &how.replace(r#""$TESTHOST_BIN" tool"#, "tool")), "Stopped j3.\n");
    r.rest(s);
    r.talk(s, "再说一句");
    assert_eq!(r.told(s).last().unwrap()[1], "stopped");
    assert!(r.compact(s));
    let row = field(r.log_lines(s).iter().rfind(|l| l.starts_with(r#"{"k":"compact""#)).unwrap(), &["context"]);
    assert!(!row.contains("<active-"), "{row}");
}

/// 命令里问 `jobs`：别的命令刚结束、回报要跟下一次请求才走的，也写它结束了。不然等它结束的命令（`until … jobs`）永远等不到。
#[test]
fn jobs_tells_what_has_ended_before_its_report_is_handed_over() {
    let at = Arc::new(Mutex::new(String::new()));
    let home_ = at.clone();
    let fake = serve(move |_, n| {
        let wait = format!("export TESTHOST_HOME='{}'; {TOOL}tool jobs; until tool jobs | grep exited; do sleep 0.02; done", home_.lock().unwrap());
        Canned::whole(match n {
            0 => call_reply(&[("c1", "shell", &super::jobs::bg("until [ -e go ]; do sleep 0.02; done")), ("c2", "shell", &shell_args(&["touch go; ", &wait].concat(), ""))]),
            _ => text_reply("知道了"),
        })
    });
    let mut r = home("k-jobs", &fake);
    *at.lock().unwrap() = r.dir.display().to_string();
    let s = r.new_session();
    r.talk(s, "等它完");
    let said = field(r.log_lines(s).iter().rfind(|l| l.starts_with(r#"{"k":"tool""#)).unwrap(), &["output"]);
    assert!(said.lines().last().unwrap().starts_with("j1 command \"跑一下😀\": exited, "), "{said}");
    r.same_reopened(s);
}

/// 头一份报告还排着，又叫它做：`jobs` 说的是它现在怎样；派它的那一行紧跟着头一份报告，不等这一次答完：答到一半撤回，它也跟着停。
#[test]
fn jobs_tells_what_one_called_again_is_doing_now() {
    let fake = workers();
    let mut r = home("k-now", &fake);
    let s = r.chat("垫一句");
    r.task("等", &format!("touch up; {}", wait_for("go")));
    let said = r.ran(s, "tool agent 快的 甲; until tool jobs | grep done; do sleep 0.02; done; tool send_message j1 - < 等; tool jobs; until [ -e up ]; do sleep 0.02; done; touch go");
    let (was, now) = (said.lines().find(|l| l.contains(": done, ")), said.lines().last().unwrap());
    assert!(was.is_some() && now.starts_with("j1 subagent \"甲\": ") && !now.contains("done"), "{said}");
    r.rest(s);
    assert_eq!(r.told(s).iter().map(|t| &*t[1]).collect::<Vec<_>>(), ["done"; 2]);
    let lines = r.log_lines(s);
    let at = lines.iter().position(|l| field(l, &["agent"]) == "true").unwrap();
    assert_eq!(kinds(&lines)[at - 1..at + 3], ["tool", "user", "inner", "assistant"]);
}

/// 叫起来做第二件的那一轮里，正好收到头一件的报告：撤掉这一轮，头一件的报告再给一遍，第二件停下、不报。
#[test]
fn a_report_that_came_in_the_turn_taken_back_is_given_again() {
    let fake = workers();
    let mut r = home("k-both", &fake);
    let s = r.chat("垫一句");
    r.task("等", &wait_for("go"));
    r.ran(s, "tool agent --description 甲 - < 等");
    r.working(1);
    // 命令一直跑到它报上来，再叫它。
    let home = r.core.conf.data.parent().unwrap().display().to_string();
    let script = format!("跑：export TESTHOST_HOME='{home}'; {TOOL}touch go; until tool jobs | grep -q done; do sleep 0.02; done; tool send_message j1 接着做");
    r.talk(s, &script);
    r.rest(s);
    let all = |r: &Rig| r.told(s).iter().map(|t| t[1].clone()).collect::<Vec<_>>();
    assert_eq!((all(&r), r.sent(s).len()), (vec!["done".to_string(); 2], 2));
    // 第二份开的那一轮、叫它的那一轮都撤掉。
    let kept = |r: &Rig| r.core.sessions[0].notes.iter().filter(|n| n.job() == Some(1)).count();
    while r.core.log(s).entries().iter().filter(|e| e.agent().is_some()).count() == 2 {
        assert!(r.undo(s).is_some());
        assert_eq!(kept(&r), 1);
    }
    assert!(r.core.kids.is_empty());
    r.talk(s, "现在呢");
    assert_eq!((all(&r).len(), r.core.busy(s)), (3, false));
    // 说的是头一件，不是撤掉的那一件。
    assert_eq!(r.told(s)[2], told(1, "甲", "done", "做完了，结尾是中文"));
    r.same_reopened(s);
}

/// 随便什么先后：派出、放行、说话、给它发话、停一个、全部停下、撤回、重做、压缩、重开。停着的时候都和重开的一样，同时在跑的不超过两个；
/// 最后都放行：没有撤掉的，派出去一次就报一次，不多不少，什么都不剩。
#[test]
fn sending_out_in_any_order_loses_and_repeats_nothing() {
    let mut seed = std::env::var("YUJIAN_TEST_SEED").map_or(23, |s| s.parse::<u64>().unwrap());
    let mut rnd = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let _back = Back;
    let fake = workers();
    let mut r = home("k-any", &fake);
    opt::AGENTS.set(2);
    let mut s = r.chat("垫一句");
    let mut met = [0usize; 10];
    for step in 0..48 {
        let (op, j) = (rnd(20), 1 + rnd(8));
        let did = match op {
            0..=5 => {
                let script = match rnd(3) {
                    0 => "true".into(),
                    1 => wait_for(&format!("w{}", rnd(6))),
                    _ => format!("tool agent --description 里面的 - < 里; {}", wait_for(&format!("w{}", rnd(6)))),
                };
                r.task("里", &wait_for(&format!("w{}", rnd(6))));
                r.task("外", &script);
                r.ran(s, &format!("tool agent --description '第 {step} 个😀' - < 外")).contains("Started") as usize
            }
            6 | 7 => {
                r.allow(&format!("w{}", rnd(6)));
                r.idle_for(40);
                1
            }
            8 => {
                r.talk(s, &format!("第 {step} 句，结尾是中文"));
                1
            }
            9 | 10 => r.ran(s, &format!("tool send_message j{j} '再看看 {step}' || true")).contains("sent") as usize,
            // 有在做的就停一个在做的。
            11 if let Some(j) = r.core.kids.iter().filter(|k| k.works_for(s.0 as usize)).map(|k| k.n).next() => {
                r.ran(s, &format!("tool jobs --action stop --id j{j} || true")).contains("Stopped") as usize
            }
            11 => r.ran(s, &format!("tool jobs --action stop --id j{j} || true")).contains("Stopped") as usize,
            12 => {
                let did = r.core.stop(s, &mut r.lp);
                r.spin(|core, _| !core.kids.iter().any(|k| k.owed));
                did as usize
            }
            13..=15 => r.core.undo(s, &mut r.lp).is_some() as usize,
            16 => r.core.redo(s, &mut r.lp) as usize,
            17 | 18 => {
                r.core.compact(s, "", &mut r.lp);
                1
            }
            _ => {
                disk::wait();
                s = r.reopen(s);
                r.open(s);
                1
            }
        };
        met[[0, 0, 0, 0, 0, 0, 1, 1, 2, 3, 3, 4, 5, 6, 6, 6, 7, 8, 8, 9][op]] += did;
        r.spin(|core, _| !core.busy(s) && !core.sessions[s.0 as usize].roused());
        // 停下的那一份不叫醒，等着下一句话：带上它，才好和重开的比。
        if r.core.sessions[s.0 as usize].notes.iter().any(|n| matches!(n.words, Words::Report(_))) {
            r.talk(s, "带上");
        }
        disk::wait();
        assert!(r.core.kids.iter().filter(|k| k.go).count() <= 2);
        if !r.core.sessions[s.0 as usize].notes.iter().any(|n| matches!(n.words, Words::Report(_))) {
            r.same_reopened(s);
        }
    }
    (0..6).for_each(|k| r.allow(&format!("w{k}")));
    r.rest(s);
    r.talk(s, "收尾");
    r.rest(s);
    let e = r.core.log(s).entries();
    let lines = r.log_lines(s);
    let (mut sent, mut told) = ([0i32; 64], [0i32; 64]);
    for (k, e) in e.iter().enumerate() {
        e.agent().into_iter().for_each(|n| sent[n as usize] += 1);
        if e.kind == log::USER && e.flags & log::AGENT == log::AGENT {
            assert!(!matches!(&*field(&lines[k], &["report"]), "waiting" | "scheduled"));
            told[(e.n >> prompt::FACTS) as usize] += 1;
        }
    }
    assert_eq!(sent, told, "{lines:#?}");
    assert_eq!(r.core.sessions.iter().filter(|s| s.id != NOBODY).count(), 1);
    assert!(std::env::var_os("YUJIAN_TEST_SEED").is_some() || met.iter().all(|&n| n > 0), "有一种情形没有碰到：{met:?}");
}

/// 点名用哪一档模型：帮助里只列填了的几档，各写着现在的模型；一档都没有填，就没有这个参数。没有填的一档、用不了的一档都派不出去，不留下目录。
#[test]
fn only_tiers_with_a_model_are_offered() {
    let fake = workers();
    let mut r = home("k-tiers", &fake);
    let path = r.dir.join("config.toml");
    let plain = std::fs::read_to_string(&path).unwrap() + "[providers.q]\nbase_url = \"http://127.0.0.1:1\"\nkey = { secret = \"q\" }\n";
    let set = |tiers: &str| std::fs::write(&path, plain.replace("[models]\n", &["[models]\n", tiers].concat())).unwrap();
    let s = r.chat("垫一句");
    let try_all = "tool agent --help; for m in flagship big; do tool agent --model $m 数一数; echo \"= $?\"; done";
    let said = r.ran(s, try_all);
    assert!(said.starts_with("Usage: \"$TESTHOST_BIN\" tool agent <task> [--description <string>] [--fork] [--effort <string>]\n"), "{said}");
    let why = "testhost tool: unknown parameter --model for agent. Parameters: <task> --description --fork --effort. Run \"$TESTHOST_BIN\" tool agent --help\n= 2\n";
    assert!(said.ends_with(&why.repeat(2)) && !said.contains("Model for"), "{said}");
    // 改了配置就是新的，不用重开。模型的名字里有什么都照原样写。
    set("normal = \"p/m\"\nlite = 'p/作者/小\"模型😀'\n");
    let said = r.ran(s, try_all);
    assert!(said.starts_with("Usage: \"$TESTHOST_BIN\" tool agent <task> [--description <string>] [--fork] [--model <string>] [--effort <string>]\n"), "{said}");
    let line = "  --model <string>, one of: normal, lite\n      Model for the subagent: normal (m), lite (作者/小\"模型😀, fastest, cheapest). Default: your model (m).\n  --effort <string>, one of: low, high\n";
    assert!(said.contains(&["copy of this conversation.\n", line].concat()), "{said}");
    let why = "No model is set for the flagship tier. Tiers with a model set: normal, lite.\n= 1\ntesthost tool: --model takes one of: normal, lite; got \"big\". Run \"$TESTHOST_BIN\" tool agent --help\n= 2\n";
    assert!(said.ends_with(why), "{said}");
    // 三档都填了；填的那一家没有密钥，派不出去。
    set("flagship = \"q/x\"\nnormal = \"p/m\"\nlite = \"p/m\"\n");
    let said = r.ran(s, try_all);
    assert!(said.contains("one of: flagship, normal, lite\n      Model for the subagent: flagship (x, most capable), normal (m), lite (m, fastest, cheapest). Default: your model (m).\n"), "{said}");
    assert!(said.contains("\nThe subagent could not be started.\n= 1\n"), "{said}");
    assert_eq!((r.sent(s).len(), std::fs::read_dir(r.core.session_dir("")).unwrap().count()), (0, 1));
}

/// 点名用哪一档思考强度：派它的会话的模型有几档，帮助里才有这个参数，写着能用的几个；能换的几个模型里有不一样的，说一声以那个模型的为准。
/// 没有的那一档派不出去，说出它有哪几档，不留下目录。
#[test]
fn an_effort_is_offered_only_when_the_model_has_levels() {
    let fake = workers();
    let mut r = home("k-effort", &fake);
    let path = r.dir.join("config.toml");
    let same = "[providers.p.models.\"一样😀\"]\nreasoning = [\"low\", \"high\"]\neffort = \"high\"\n";
    let other = "[providers.p.models.\"小模型😀\"]\nreasoning = [\"medium\", \"max\"]\neffort = \"max\"\n";
    let plain = std::fs::read_to_string(&path).unwrap() + same + other;
    let set = |tiers: &str| std::fs::write(&path, plain.replace("[models]\n", &["[models]\n", tiers].concat())).unwrap();
    let s = r.chat("垫一句");
    let line = "  --effort <string>, one of: low, high\n      Reasoning effort for the subagent. Default: your effort (high).";
    let differs = " With --model, the levels and the default are those of that model.";
    let said = r.ran(s, "tool agent --help");
    assert!(said.contains(&["copy of this conversation.\n", line, "\n\nValues"].concat()), "{said}");
    set("normal = \"p/m\"\nlite = \"p/一样😀\"\n");
    let said = r.ran(s, "tool agent --help");
    assert!(said.contains(&["your model (m).\n", line, "\n\nValues"].concat()), "{said}");
    set("lite = \"p/小模型😀\"\n");
    let said = r.ran(s, "tool agent --help");
    assert!(said.contains(&["your model (m).\n", line, differs, "\n\nValues"].concat()), "{said}");
    // 照点了名的那个模型认；没有点名的照自己的。空着的不当没有写。
    let said = r.ran(s, "for e in '--effort max' '--effort LOW' '--model lite --effort low' '--model lite --effort 高😀'; do tool agent $e 数一数; echo \"= $?\"; done; tool agent --effort '' 数一数; echo \"= $?\"");
    let no = |model: &str, level: &str, all: &str| format!("The model {model} has no effort level \"{level}\". Its effort levels: {all}.\n= 1\n");
    let want = [no("m", "max", "low, high"), no("m", "LOW", "low, high"), no("小模型😀", "low", "medium, max"), no("小模型😀", "高😀", "medium, max"),
        "testhost tool: --effort takes one of: low, high; got \"\". Run \"$TESTHOST_BIN\" tool agent --help\n= 2\n".into()].concat();
    assert_eq!(said, want);
    // 那一档的模型不知道有哪几档。
    set("lite = \"p/没写😀\"\n");
    assert_eq!(r.ran(s, "tool agent --model lite --effort low 数一数; echo \"= $?\""), "No effort levels are known for the model 没写😀.\n= 1\n");
    assert_eq!((r.sent(s).len(), std::fs::read_dir(r.core.session_dir("")).unwrap().count()), (0, 1));
    // 自己的模型没有强度的，没有这个参数。
    set("");
    assert_eq!(r.core.set_model(s, "p/没写😀"), "");
    let said = r.ran(s, "tool agent --help; tool agent --effort low 数一数; echo \"= $?\"");
    assert!(said.starts_with("Usage: \"$TESTHOST_BIN\" tool agent <task> [--description <string>] [--fork]\n") && said.contains("copy of this conversation.\n\nValues"), "{said}");
    assert!(said.ends_with("unknown parameter --effort for agent. Parameters: <task> --description --fork. Run \"$TESTHOST_BIN\" tool agent --help\n= 2\n") && said.matches("ffort").count() == 1, "{said}");
}

/// 点了名的强度：发出去的、日志里记的都是它，做完又叫起来的也是；派它的会话以后换了强度，不跟着变。没有写的同以前。
#[test]
fn a_subagent_uses_the_effort_it_was_given() {
    let fake = workers();
    let mut r = home("k-effort-used", &fake);
    let path = r.dir.join("config.toml");
    let text = std::fs::read_to_string(&path).unwrap().replace("[models]\n", "[models]\nnormal = \"p/m\"\nlite = \"p/小模型😀\"\n");
    std::fs::write(&path, text + "[providers.p.models.\"小模型😀\"]\nreasoning = [\"medium\", \"high\"]\neffort = \"high\"\n").unwrap();
    let s = r.chat("垫一句");
    r.ran(s, "tool agent --effort low 第一件; tool agent --model lite --effort medium 第二件; tool agent --effort low --model normal 第三件; tool agent 第四件; tool agent --model lite 第五件");
    r.rest(s);
    let want = [["m", "low"], ["小模型😀", "medium"], ["m", "low"], ["m", "high"], ["小模型😀", "high"]];
    let asked = |what: &str| { let b = fake.bodies().into_iter().rfind(|b| b.contains("You are a subagent") && b.contains(what)).unwrap(); [field(&b, &["model"]), field(&b, &["reasoning_effort"])] };
    let all = ["第一件", "第二件", "第三件", "第四件", "第五件"];
    assert_eq!(all.map(asked), want);
    let rows: Vec<_> = r.sent(s).iter().map(|id| { let l = r.log_of(id); [field(&l[0], &["model"]), field(&l[1], &["effort"])] }).collect();
    assert_eq!(rows, want.map(|[m, e]| [["p/", m].concat(), e.into()]));
    let n = fake.bodies().len();
    r.core.set_effort(s, "low");
    r.ran(s, "for k in 1 2 3 4 5; do tool send_message j$k 再说一遍; done");
    r.rest(s);
    assert!(fake.bodies()[n..].iter().filter(|b| b.contains("再说一遍") && b.contains("You are a subagent")).count() >= 5);
    assert_eq!(all.map(asked), want);
}

/// 派出去的记的是真名：那一档以后换了填的，已经派出去的接着用原来的，再派的才用新的。换了模型的用那个模型自己的默认强度；点的正好是派它的会话正用着的
/// 模型，强度也同它一样。派它的会话自己选着一档的，没有点名的也记真名。
#[test]
fn a_subagent_keeps_the_model_its_tier_had() {
    let fake = workers();
    let mut r = home("k-tier-keeps", &fake);
    let path = r.dir.join("config.toml");
    let plain = std::fs::read_to_string(&path).unwrap() + "[providers.p.models.\"小模型😀\"]\nreasoning = [\"low\", \"high\"]\neffort = \"high\"\n";
    let set = |tiers: &str| std::fs::write(&path, plain.replace("[models]\n", &["[models]\n", tiers].concat())).unwrap();
    set("normal = \"p/m\"\nlite = \"p/小模型😀\"\n");
    let s = r.chat("垫一句");
    r.core.set_effort(s, "low");
    assert_eq!(r.core.set_model(s, "@normal"), "");
    r.ran(s, "tool agent --model lite 第一件; tool agent --model normal 第二件; tool agent 第三件");
    r.rest(s);
    let ids = r.sent(s);
    let rows = |id: &str| { let l = r.log_of(id); [field(&l[0], &["model"]), field(&l[1], &["effort"])] };
    assert_eq!([rows(&ids[0]), rows(&ids[1]), rows(&ids[2])], [["p/小模型😀", "high"], ["p/m", "low"], ["p/m", "low"]]);
    let asked = |what: &str| { let b = fake.bodies().into_iter().rfind(|b| b.contains("You are a subagent") && b.contains(what)).unwrap(); [field(&b, &["model"]), field(&b, &["reasoning_effort"])] };
    assert_eq!([asked("第一件"), asked("第二件"), asked("第三件")], [["小模型😀", "high"], ["m", "low"], ["m", "low"]]);
    set("normal = \"p/别的\"\nlite = \"p/又一个\"\n");
    r.ran(s, "for k in 1 2 3; do tool send_message j$k 再说一遍; done; tool agent --model lite 第四件");
    r.rest(s);
    assert_eq!([asked("第一件"), asked("第二件"), asked("第三件"), asked("第四件")].map(|x| x[0].clone()), ["小模型😀", "m", "m", "又一个"]);
    // 用掉了多少照各自的模型记。
    let spent: Vec<String> = r.log_lines(s).iter().filter(|l| l.contains(",\"agent\":true")).map(|l| field(l, &["spent", "0", "model"])).collect();
    assert_eq!(["p/小模型😀", "p/m", "p/又一个"].map(|m| spent.iter().filter(|x| *x == m).count()), [2, 4, 1], "{spent:?}");
}

/// 临时给的密钥（`TESTHOST_KEY`）只给说好的那一家：点名派到另一家去的，那一家收到的是它自己的密钥，做完又叫起来的也是；没有点名的照样用临时的。
#[test]
fn a_key_for_this_run_does_not_go_with_a_subagent_to_another_provider() {
    let (fake, other) = (workers(), workers());
    let mut r = home("k-tier-key", &fake);
    let path = r.dir.join("config.toml");
    let text = std::fs::read_to_string(&path).unwrap().replace("[models]\n", "[models]\nlite = \"q/甲\"\n");
    std::fs::write(&path, format!("{text}[providers.q]\nbase_url = {}\nkey = {{ secret = \"q\" }}\n[providers.q.models.\"甲\"]\nreasoning = [\"low\"]\n", quote(&other.url()))).unwrap();
    std::fs::write(r.dir.join("secrets.toml"), "p = \"sk-pppppp\"\nq = \"sk-qqqqqq\"\n").unwrap();
    // 测试里拿一定有的环境变量当密钥。
    let mut c = Conf { given: String::from("p/m").into(), key: "PATH", ..Conf::at(&r.dir) };
    c.data = r.dir.join("data");
    c.reroute();
    r.core = Core::with(c);
    let s = r.chat("垫一句");
    r.ran(s, "tool agent --model lite 第一件; tool agent 第二件; tool agent --model lite --effort low 第三件");
    r.rest(s);
    r.ran(s, "tool send_message j1 再说一遍");
    r.rest(s);
    let once = std::env::var("PATH").unwrap();
    let keys = |f: &Fake| {
        let all = f.requests.lock().unwrap();
        let line = |q: &Vec<u8>| { let q = String::from_utf8_lossy(q); q.lines().find_map(|l| l.strip_prefix("Authorization: Bearer ")).unwrap().to_owned() };
        assert!(all.iter().all(|q| line(q) == once || !String::from_utf8_lossy(q).contains(&once)));
        all.iter().map(line).collect::<Vec<_>>()
    };
    assert_eq!(keys(&other), ["sk-qqqqqq"; 3]);
    let own = keys(&fake);
    assert!(own.len() > 4 && own.iter().all(|k| *k == once), "{own:?}");
}

/// 刚派出去，硬盘忙得那一行还没有写进日志：接着的 `jobs` 等它写进去，不说一个都没有。
#[test]
fn jobs_waits_for_the_line_that_is_still_being_written() {
    let fake = workers();
    let mut r = home("k-slow-disk", &fake);
    let s = r.chat("垫一句");
    r.task("等", &wait_for("go"));
    let home = r.core.conf.data.parent().unwrap().display().to_string();
    let script = format!("跑：export TESTHOST_HOME='{home}'; {TOOL}touch up; {}; tool agent --description 甲 - < 等 > one; touch sent; tool jobs; tool jobs --action stop --id j9 || true", wait_for("on"));
    r.core.prompt(s, &script, &mut r.lp);
    let [up, sent] = ["work/up", "work/sent"].map(|f| r.dir.join(f));
    r.spin(|_, _| up.exists());
    let stuck = disk::tests::stall();
    r.allow("on");
    r.spin(|_, _| sent.exists());
    // `idle_for` 会等写盘线程，这时等不到。
    let until = fmt::mono_ms() + 300;
    r.lp.timer(300, TICK);
    r.spin(|_, _| fmt::mono_ms() >= until);
    assert!(r.core.busy(s) && r.log_lines(s).iter().any(|l| l.starts_with(log::SENT)));
    drop(stuck);
    r.working(1);
    r.spin(|core, _| !core.busy(s));
    disk::wait();
    let said = field(r.log_lines(s).iter().rfind(|l| l.starts_with(r#"{"k":"tool""#)).unwrap(), &["output"]);
    assert!(said.starts_with("j1 subagent \"甲\": ") && said.ends_with(" ms\nThere is no job j9.\n"), "{said}");
    r.allow("go");
    r.rest(s);
}

/// 它给自己定了时间：还没有做完，一次都不报，不叫醒派它的，也不占名额；到点接着做，不再定的那一次才报。派它的来问的，回答这就交回去，写着它
/// 还没有做完。`jobs` 里看得到几点接着做、做什么。
#[test]
fn one_waiting_for_a_time_reports_only_when_it_is_done() {
    let _back = Back;
    let fake = workers();
    let mut r = home("k-time", &fake);
    opt::AGENTS.set(1);
    let s = r.chat("垫一句");
    r.ran(s, "tool agent --description 甲 定：4");
    r.sleeping(1);
    let mine = |fake: &Fake| fake.bodies().iter().filter(|b| b.contains("垫一句")).count();
    let n = mine(&fake);
    assert!(r.core.kids[0].owed && !r.core.running(&r.core.id(s).to_owned()), "停着的不算在做");
    r.wake(0);
    r.sleeping(1);
    assert_eq!((r.told(s).len(), mine(&fake), r.core.busy(s)), (0, n, false));
    assert_eq!(rows(&r, s), ["1甲+0 Scheduled |~"]);
    let at = |r: &Rig| {
        let mut at = String::new();
        fmt::local_minute(r.core.sessions[r.core.kids[0].at as usize].wake.as_ref().unwrap().at, &mut at);
        at
    };
    let line = format!("j1 subagent \"甲\": scheduled, continues at {}: 定：2", at(&r));
    assert_eq!(r.jobs(s), [line]);
    // 不占名额：另派一个，这就跑完。
    r.ran(s, "tool agent 别的 乙");
    r.spin(|core, _| core.kids.len() == 1 && !core.busy(s) && !core.sessions[0].roused());
    assert_eq!(r.told(s), [told(2, "乙", "done", "好了，结尾是表情😀")]);
    // 派它的来问：回答交回去，只这一份；定着的还在。
    let said = r.ran(s, "tool send_message j1 怎么样了");
    assert_eq!(said, "Message sent to j1. j1 was idle and is now awake. Its report wakes you when it finishes.\n");
    r.spin(|core, _| core.log(s).entries().iter().filter(|e| e.kind == log::USER && e.flags & log::AGENT == log::AGENT).count() == 2 && !core.busy(s));
    r.sleeping(1);
    assert_eq!(r.told(s)[1], told(1, "甲", "scheduled", "好了，结尾是表情😀"));
    let line = format!("j1 subagent \"甲\": scheduled, continues at {}: 定：2", at(&r));
    assert_eq!(r.jobs(s), [line, "j2 subagent \"乙\": done".into()]);
    r.wake(0);
    r.sleeping(1);
    r.wake(0);
    r.sleeping(1);
    assert_eq!(r.told(s).len(), 2);
    r.wake(0);
    r.rest(s);
    assert_eq!(r.told(s)[2..], [told(1, "甲", "done", "看完了，结尾是中文")]);
    // 两份合起来正好是它用的：五轮，四轮各两次请求（120 和 55），问的一句 55，最后一轮 55。
    let rows: Vec<String> = r.log_lines(s).into_iter().filter(|l| field(l, &["agent"]) == "true" && field(l, &["job"]) == "j1").collect();
    let used: u64 = rows.iter().map(|l| field(l, &["spent", "0", "usage", "input"]).parse::<u64>().unwrap()).sum();
    let own = r.log_of(&r.sent(s)[0]);
    let all: u64 = own.iter().filter(|l| l.starts_with(r#"{"k":"assistant""#)).map(|l| field(l, &["usage", "input"]).parse::<u64>().unwrap()).sum();
    assert_eq!(used, all);
    r.same_reopened(s);
}

/// 定过时间以后，到点的那一轮正在跑，派它的发了话：说完又定了时间，回答也交回去。头一轮里发的不算，那时还没有定过。
#[test]
fn what_the_parent_asks_during_a_timed_round_is_answered() {
    let fake = workers();
    let mut r = home("k-asks", &fake);
    let s = r.chat("垫一句");
    r.task("看", &wait_for("go"));
    r.ran(s, "tool agent --description 甲 - < 看");
    r.working(1);
    r.ran(s, &format!("tool send_message j1 '定以后：{}'", wait_for("on")));
    r.allow("go");
    r.sleeping(1);
    assert!(r.told(s).is_empty(), "头一轮里说的，不另外交");
    r.wake(0);
    r.working(1);
    let said = r.ran(s, "tool jobs; tool send_message j1 定：1");
    assert!(said.starts_with("j1 subagent \"甲\": running, ") && said.ends_with("j1 is busy and reads it with its next request. Its report wakes you when it finishes.\n"), "{said}");
    r.allow("on");
    r.sleeping(1);
    r.settle(s);
    assert_eq!(r.told(s), [told(1, "甲", "scheduled", "做完了，结尾是中文")]);
    r.wake(0);
    r.rest(s);
    assert_eq!(r.told(s)[1..], [told(1, "甲", "done", "看完了，结尾是中文")]);
    r.same_reopened(s);
}

/// 定着的时候停下、撤回、退出：定时一起没了。停下的照停下报；撤回的不报；退出的，重开以后说没有做完。
#[test]
fn a_time_set_by_a_subagent_goes_with_it() {
    for how in ["停下", "它自己停", "撤回", "退出", "删掉"] {
        let fake = workers();
        let mut r = home("k-late", &fake);
        let mut s = r.chat("垫一句");
        r.ran(s, "tool agent --description 甲 定：3");
        r.sleeping(1);
        let (at, id) = (r.core.kids[0].at, r.core.id(s).to_owned());
        let armed = |r: &Rig| r.lp.armed(K_WAKE | at);
        assert!(armed(&r));
        let want = match how {
            "停下" => {
                assert!(r.core.stop(s, &mut r.lp));
                Some(told(1, "甲", "stopped", "The user stopped this.\n做完了，结尾是中文"))
            }
            "它自己停" => {
                assert_eq!(r.ran(s, "tool jobs --action stop --id j1"), "Stopped j1.\n");
                Some(told(1, "甲", "stopped", "做完了，结尾是中文"))
            }
            "撤回" => {
                assert!(r.undo(s).is_some());
                None
            }
            "退出" => {
                disk::wait();
                s = r.reopen(s);
                Some(told(1, "甲", "aborted", "The subagent ended without saying anything."))
            }
            _ => {
                r.core.erase(&id, &mut r.lp);
                disk::wait();
                assert_eq!(r.core.erased(), [(id.clone(), Ok(false))]);
                assert!(!armed(&r) && r.core.kids.is_empty() && r.core.sessions.len() == 1);
                continue;
            }
        };
        assert!(!armed(&r), "{how}");
        r.idle_for(30);
        r.talk(s, "现在呢");
        r.rest(s);
        assert_eq!(r.told(s), Vec::from_iter(want), "{how}");
        r.same_reopened(s);
    }
}

/// 它派的定着时间：它也等，不当成做完了，不然它一放开，里面那个就停了。里面的做完，它看过再报。
#[test]
fn one_whose_own_subagent_waits_for_a_time_waits_too() {
    let fake = workers();
    let mut r = home("k-nest", &fake);
    let s = r.chat("垫一句");
    r.task("外", "tool agent --description 里面的 定：2");
    r.ran(s, "tool agent --description 外面的 - < 外");
    r.sleeping(1);
    r.spin(|core, _| core.still(1));
    assert!(r.told(s).is_empty() && r.core.kids.len() == 2 && !r.core.running(&r.core.id(s).to_owned()));
    r.wake(1);
    r.sleeping(1);
    assert!(r.told(s).is_empty());
    r.wake(1);
    r.rest(s);
    assert_eq!(r.told(s), [told(1, "外面的", "done", "收到了😀")]);
    r.same_reopened(s);
}

/// 它问了派它的一句，也给自己定了时间：报的是在等回话；没有人回，到点它也接着做，做完再报。里面的这样，外面的等着它。
#[test]
fn a_question_with_a_time_set_goes_on_without_an_answer() {
    let fake = workers();
    let mut r = home("k-both-ways", &fake);
    let s = r.chat("垫一句");
    let home = r.core.conf.data.parent().unwrap().display().to_string();
    std::fs::write(r.dir.join("work/问"), format!("边跑边定：export TESTHOST_HOME='{home}'; {TOOL}tool send_message parent '用哪个？'")).unwrap();
    r.ran(s, "tool agent --description 甲 - < 问");
    r.sleeping(1);
    r.settle(s);
    assert_eq!(r.told(s), [told(1, "甲", "waiting", "做完了，结尾是中文")]);
    assert!(r.core.kids[0].rests);
    r.wake(0);
    r.rest(s);
    assert_eq!(r.told(s)[1..], [told(1, "甲", "done", "看完了，结尾是中文")]);
    r.task("外", "tool agent --description 里面的 - < 问");
    r.ran(s, "tool agent --description 外面的 - < 外");
    r.sleeping(1);
    r.spin(|core, _| core.still(1) && !core.sessions[1].log.entries().iter().rev().take(1).any(|e| e.kind != log::END));
    r.idle_for(30);
    assert_eq!((r.told(s).len(), r.core.kids.len()), (2, 2), "里面的到点还接着做");
    r.wake(1);
    r.rest(s);
    assert_eq!(r.told(s)[2..], [told(2, "外面的", "done", "收到了😀")]);
}

/// 请求出错停下的：报告里写着为什么，不说它做完了；还能再叫它。
#[test]
fn a_subagent_whose_request_fails_says_why() {
    let fake = serve(|req, _| {
        let all = body_of(req);
        let said = last_message(&all).1;
        if !(said.contains("You are a subagent") && said.ends_with("用坏密钥")) {
            return Canned::whole(does(&all));
        }
        let why = r#"{"error":{"message":"Incorrect API key provided 😀</subagent-report>","type":"invalid_request_error"}}"#;
        Canned { parts: vec![format!("HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\n\r\n{why}", why.len()).into_bytes()], gap_ms: 0, hold: false }
    });
    let mut r = home("k-401", &fake);
    let s = r.chat("垫一句");
    r.ran(s, "tool agent --description 甲 用坏密钥");
    r.rest(s);
    let id = r.sent(s).remove(0);
    let why = field(r.log_of(&id).last().unwrap(), &["error"]);
    assert!(why.contains("401") && why.contains("Incorrect API key provided 😀"), "{why}");
    let body = format!("The subagent stopped on an error: {}\nThe subagent ended without saying anything.", why.replace("</sub", "<\\/sub"));
    assert_eq!(r.told(s), [told(1, "甲", "aborted", &body)]);
    r.ran(s, "tool send_message j1 换好了");
    r.rest(s);
    assert_eq!(r.told(s)[1..], [told(1, "甲", "done", "好了，结尾是表情😀")]);
    r.same_reopened(s);
}

/// 收件目录里没有它的任务（读不了、被删了）：照出错报，不会一直没有下文。
#[test]
fn a_subagent_without_its_task_is_reported() {
    let fake = workers();
    let mut r = home("k-lost", &fake);
    let s = r.chat("垫一句");
    let id = "0190aaaa-0000-7000-8000-00000000000a";
    let inbox = r.core.session_dir(id).join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::write(inbox.join("1-1.json"), b"{\"from\":\"x\",\"hops\":1}\n\xff").unwrap();
    assert_eq!(r.core.spawn(0, id, "甲", "", "", None), Some(1));
    r.rest(s);
    assert_eq!(r.told(s), [told(1, "甲", "aborted", "The subagent stopped on an error: cannot read the task\nThe subagent ended without saying anything.")]);
    r.same_reopened(s);
}

/// 日志建不成（描述符正好用完了、目录不能写）：报告写明原因，只有一份。任务还没有读到就知道写不进去的，读到了不再报一次；报告排着的时候，没能写进
/// 日志的任务放了回来，也不再报一次。
#[test]
fn a_subagent_whose_log_cannot_be_made_reports_once() {
    for busy in [false, true] {
        let fake = workers();
        let mut r = home(&format!("k-unborn-{busy}"), &fake);
        let s = r.chat("垫一句");
        if busy {
            r.core.prompt(s, &format!("跑：{}", wait_for("go")), &mut r.lp);
            r.spin(|core, _| matches!(&core.sessions[0].st, St::Tool(run) if run.sh.is_some()));
        }
        let id = "0190aaaa-0000-7000-8000-00000000000a";
        let dir = r.core.session_dir(id);
        std::fs::create_dir_all(dir.join("log.jsonl")).unwrap();
        crate::core::door::post(&dir, &format!("{{\"from\":\"{}\",\"title\":\"\",\"hops\":1}}\n数一数", r.core.id(s))).unwrap();
        assert_eq!(r.core.spawn(0, id, "甲", "", "", None), Some(1));
        disk::wait();
        if busy {
            r.spin(|core, _| core.sessions[0].notes.len() == 1);
            r.idle_for(50);
            r.allow("go");
        } else {
            // 写盘线程的活都做完了，事件还没有看。
            r.core.mind(&mut r.lp, &mut |_, _| {});
        }
        r.rest(s);
        let why = "The subagent stopped on an error: cannot write the session log; check disk space and directory permissions\nThe subagent ended without saying anything.";
        assert_eq!((r.told(s), r.core.kids.len()), (vec![told(1, "甲", "aborted", why)], 0), "{busy}");
    }
}

/// 派出去的时候描述符只剩几个：有的派不出去；派出去了，套接字开不成、收件目录看不了的，有了空的以后照做，各报告一次。一个都不剩的时候关掉，它那
/// 一格照样收走；会话关掉以后套接字才开好的，也关上。
#[test]
fn a_subagent_sent_out_on_the_last_descriptors_reports_once() {
    // 上限是整个进程的：在另起的一个进程里跑（就是这条测试自己，带着记号）。目录写相对的，套接字的地址放得下，不用另开一个描述符。
    if std::env::var_os("YUJIAN_TEST_FEW_FDS").is_none() {
        let me = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "core::session::tests::kids::a_subagent_sent_out_on_the_last_descriptors_reports_once", "--nocapture", "--test-threads=1"])
            .envs([("YUJIAN_TEST_FEW_FDS", "1"), ("YUJIAN_TEST_TMP", ".")])
            .current_dir(test_dir("k-few"))
            .output()
            .unwrap();
        assert!(me.status.success(), "{}{}", String::from_utf8_lossy(&me.stdout), String::from_utf8_lossy(&me.stderr));
        return;
    }
    let free = || {
        let open = crate::base::peek::opened();
        (0..500).filter(move |n| open.iter().all(|x| x.0 != *n))
    };
    // 假服务器的描述符也在这个进程里，它的线程过一会儿才关：等一等。
    let all_back = |whole| {
        let end = fmt::mono_ms() + 10_000;
        while free().count() != whole {
            let open = crate::base::peek::opened();
            assert!(fmt::mono_ms() < end, "空着的应当有 {whole} 个，开着的：{open:?}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let limit = sys::limit_files;
    let fake = workers();
    let mut r = home("k", &fake);
    let s = r.chat("垫一句");
    // 头一句话会去取模型的资料：取完了，假服务器那一头也关了（0.2 秒没有再变）才数。
    r.spin(|core, _| core.looks.iter().all(|l| l.run.is_none()));
    let (mut was, mut same) = (0, 0);
    while same < 20 {
        r.idle_for(10);
        let now = free().count();
        (same, was) = (if now == was { same + 1 } else { 0 }, now);
    }
    let id = |n: usize| format!("0190aaaa-0000-7000-8000-00000000000{n}");
    let put = |r: &Rig, n: usize| crate::core::door::post(&r.core.session_dir(&id(n)), &format!("{{\"from\":\"{}\",\"title\":\"\",\"hops\":1}}\n数一数", r.core.id(s))).unwrap();
    let (whole, mut sent) = (free().count(), 0);
    // 正好还能开几个：真开出来看编号到哪。假服务器停在 `accept` 里，先占着一个编号，`/proc` 里看是空着的，开不出来。
    let only = |left: usize| {
        let held: Vec<_> = (0..=left).map(|_| std::fs::File::open("/dev/null").unwrap()).collect();
        limit(crate::base::fsx::number(&held[left]) as sys::Fd);
    };
    for left in 0..5 {
        std::fs::create_dir(r.core.session_dir(&id(left))).unwrap();
        put(&r, left);
        only(left);
        let n = r.core.spawn(0, &id(left), "甲", "", "", None);
        disk::wait();
        if n.is_some() {
            r.core.visit(1, &mut r.lp);
        }
        limit(500);
        r.rest(s);
        sent += n.is_some() as usize;
        assert_eq!((n.is_some(), r.told(s).len()), (left > 0, sent), "剩 {left} 个");
        assert_eq!(r.told(s).last(), n.map(|n| told(n as usize, "甲", "done", "好了，结尾是表情😀")).as_ref());
    }
    all_back(whole);
    // 套接字开不成的，过一会儿再开。
    let ear = core::mem::take(&mut r.core.sessions[0].ear);
    r.lp.del(ear);
    sys::close(ear);
    limit(free().next().unwrap());
    r.core.open_door(0);
    disk::wait();
    limit(500);
    r.spin(|core, _| core.sessions[0].ear > 0);
    // 硬盘忙，派出去就关掉：一个描述符都不剩，它那一格也收得走；看收件目录、开套接字在那以后才做。
    let stuck = disk::tests::stall();
    std::fs::create_dir(r.core.session_dir(&id(9))).unwrap();
    put(&r, 9);
    r.core.spawn(0, &id(9), "甲", "", "", None).unwrap();
    limit(free().next().unwrap());
    let gone = r.core.release(&id(9), &mut r.lp).is_ok();
    limit(500);
    assert!(gone && r.core.kids.is_empty() && r.core.sessions.len() == 1);
    drop(stuck);
    disk::wait();
    all_back(whole);
}

/// 它的会话开在另一个窗口里：派它的给它发话，说开在别处、什么时候能再发，信也不留在那里：那边读了、做了，这边等不到报告。关上以后照常送。
#[test]
fn a_subagent_open_in_another_window_takes_no_messages() {
    let fake = workers();
    let mut r = home("k-away", &fake);
    let s = r.chat("垫一句");
    r.ran(s, "tool agent --description 甲 数一数");
    r.rest(s);
    let dir = r.core.session_dir(&r.sent(s)[0]);
    let other = std::fs::File::open(dir.join("log.jsonl")).unwrap();
    crate::base::fsx::lock(&other).unwrap();
    let inbox = || std::fs::metadata(dir.join("inbox")).unwrap().modified().unwrap();
    let before = inbox();
    assert_eq!(r.ran(s, "tool send_message j1 再数一遍 || true"), "The subagent's session is open in another window. It takes messages again once it is closed there.\n");
    // 一开始就没有放进去：那边的窗口会马上取走。
    assert_eq!(inbox(), before);
    // 问的时候还没有开，信放好了才被打开的：也说得出为什么。
    let (sent, mut out) = (r#"{"id":1,"method":"_yujian/sent","params":{"to":"j1"}}"#, Vec::new());
    r.core.answer(0, Some(0), &rpc::read(sent).unwrap(), &mut out, &mut r.lp);
    assert!(out.ends_with(br#"{"ok":false,"why":"open"}}
"#), "{}", String::from_utf8_lossy(&out));
    assert_eq!((std::fs::read_dir(dir.join("inbox")).unwrap().count(), r.core.kids.len(), r.core.sessions.len()), (0, 0, 1));
    drop(other);
    r.ran(s, "tool send_message j1 再数一遍");
    r.rest(s);
    assert_eq!(r.told(s).len(), 2);
}

/// 给派它的会话的信没有发成（那边没有读的太多）：不算在等回话，照做完了报。
#[test]
fn a_question_that_was_not_delivered_is_not_waited_for() {
    let _back = Back;
    let fake = workers();
    let mut r = home("k-full", &fake);
    let s = r.chat("垫一句");
    opt::MESSAGE_UNREAD.set(1);
    let inbox = r.core.session_dir(r.core.id(s)).join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::write(inbox.join("1-1.json"), "不是信").unwrap();
    r.task("问", "tool send_message parent '用哪个？' || true");
    r.ran(s, "tool agent --description 甲 - < 问");
    r.rest(s);
    assert_eq!(r.told(s), [told(1, "甲", "done", "做完了，结尾是中文")]);
}

/// 撤回派出它的那一轮：里面几层的会话都放开了，命令也收完了，别的窗口打得开；有后台命令的也是。
#[test]
fn taking_it_back_lets_go_of_every_level() {
    for back in [false, true] {
        let fake = workers();
        let mut r = home("k-levels", &fake);
        let s = r.chat("垫一句");
        r.task("最里", &wait_for("never"));
        r.task("里", &format!("tool agent --description 最里面的 - < 最里; {}", wait_for("never")));
        r.task("外", &format!("tool agent --description 里面的 - < 里; {}", wait_for("never")));
        if back {
            std::fs::write(r.dir.join("work/最里"), format!("后台：trap '' TERM; {}", wait_for("never"))).unwrap();
        }
        r.ran(s, "tool agent --description 外面的 - < 外");
        r.spin(|core, _| core.kids.len() == 3 && if back { !core.jobs.is_empty() } else { matches!(core.sessions[3].st, St::Tool(_)) });
        let ids: Vec<String> = r.core.sessions[1..].iter().map(|s| s.id.clone()).collect();
        assert!(r.undo(s).is_some());
        r.spin(|core, _| core.kids.is_empty());
        assert_eq!((r.core.sessions.len(), r.core.jobs.len(), r.told(s).len()), (1, 0, 0), "{back}");
        disk::wait();
        for id in ids {
            assert!(Log::begin(&r.core.session_dir(&id).join("log.jsonl")).is_ok());
        }
        r.same_reopened(s);
    }
}

/// 人看着的那一个连主会话一起关掉以后，不再算看着：它的位子给了别的会话，那边派的做完了照常放开。
#[test]
fn a_seat_someone_looked_at_is_free_for_the_next() {
    let fake = workers();
    let mut r = home("k-viewed", &fake);
    r.task("甲", "true");
    // 做得太快的，来不及看它坐在哪。
    r.task("乙", &wait_for("go"));
    let mut seats = Vec::new();
    for look in [true, false] {
        let s = r.chat("垫一句");
        r.ran(s, if look { "tool agent --description 数文件 - < 甲" } else { "tool agent --description 数文件 - < 乙" });
        if look {
            r.rest(s);
            let id = r.sent(s).remove(0);
            let at = r.core.watch(&id, &mut r.lp).unwrap();
            r.settle(at);
            assert_eq!(r.core.viewed, [at.0]);
            seats.push(at.0);
            let id = r.core.id(s).to_owned();
            r.core.put_away(&id, &mut r.lp);
            disk::wait();
            assert_eq!(r.core.erased(), [(id, Ok(false))]);
            assert_eq!(r.core.viewed, [], "放开了还记着");
        } else {
            seats.push(r.core.kids[0].at);
            r.allow("go");
            r.rest(s);
            assert!(r.core.kids.is_empty() && r.core.sessions.len() == 1, "做完了没有放开");
        }
    }
    assert_eq!(seats[0], seats[1]);
}

/// 派它的会话起了名字的，任务那一行记的是名字，不连着第一句话；给它的标题写成两行的，记成一行，列出来也是整个标题。
#[test]
fn a_named_session_sends_its_name_and_a_title_stays_on_one_line() {
    let fake = workers();
    let mut r = home("k-name", &fake);
    let s = r.chat("垫一句");
    assert!(r.core.rename(s, "起的名字😀"));
    disk::wait();
    r.ran(s, "tool agent --description \"$(printf '第一行\\n第二行😀')\" 看一眼");
    r.rest(s);
    let id = r.sent(s).remove(0);
    let own = r.log_of(&id);
    assert_eq!(field(own.iter().find(|l| l.starts_with(r#"{"k":"user""#)).unwrap(), &["title"]), "起的名字😀");
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(s));
    let found = super::meta::listed(&mut r.core);
    assert_eq!(found.iter().find(|m| m.id == id).unwrap().title, "第一行 第二行😀");
}

/// 会话列表里没有子代理，还在做的也没有，派它的写着在做；人打开过的才有，定着时间的看得出来。
#[test]
fn the_list_has_only_the_subagents_the_person_opened() {
    let fake = workers();
    let mut r = home("k-list", &fake);
    let s = r.chat("垫一句");
    r.ran(s, "tool agent --description 甲 定：1");
    r.sleeping(1);
    let own = |r: &mut Rig| super::meta::listed(&mut r.core).into_iter().map(|m| (m.title, m.live == Live::Busy, m.wakes)).collect::<Vec<_>>();
    assert_eq!(own(&mut r), [("垫一句".to_string(), false, false)]);
    let id = r.sent(s).remove(0);
    r.core.load_session(&id, &mut r.lp).unwrap();
    let mut all = own(&mut r);
    all.sort();
    assert_eq!(all, [("垫一句".to_string(), false, false), ("甲".into(), false, true)]);
    r.task("看", &wait_for("go"));
    r.ran(s, "tool agent --description 乙 - < 看");
    r.working(1);
    assert!(own(&mut r).contains(&("垫一句".into(), true, false)));
    assert!(r.core.works(s) && !r.core.busy(s) && r.core.active());
    r.allow("go");
    r.spin(|core, _| core.kids.len() == 1 && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    // 报告过以后又起一条后台命令：别的窗口照日志看得出它在运行，报告不抵命令的数。
    r.open(s);
    r.talk(s, "后台：sleep 60");
    disk::wait();
    let theirs = super::meta::listed(&mut r.other());
    assert_eq!(theirs.iter().find(|m| m.title == "垫一句").map(|m| m.live), Some(Live::BusyElsewhere));
}

/// 看着子代理退出、在它里面说话，记下的都是派它的那一个，子代理自己不进最近用过的里面；它停在一半，`meta.json` 里也不写。
#[test]
fn a_subagent_is_never_among_the_latest() {
    let fake = workers();
    let mut r = home("k-recent", &fake);
    let s = r.chat("垫一句");
    r.task("等", &wait_for("never"));
    r.ran(s, "tool agent --description 甲 - < 等");
    r.working(1);
    r.spin(|core, _| !core.busy(s));
    let (boss, sub) = (r.core.id(s).to_owned(), r.sent(s).remove(0));
    let kid = r.core.load_session(&sub, &mut r.lp).unwrap();
    let other = r.chat("别的😀");
    let noted = |r: &Rig| std::fs::read_to_string(r.dir.join("data/recent")).unwrap();
    r.core.touch(kid);
    disk::wait();
    let now = noted(&r);
    assert!(now.starts_with(&format!("{boss} ")) && now.lines().nth(1) == Some(r.core.id(other)) && !now.contains(&sub), "{now}");
    r.core.prompt(kid, "说一句😀", &mut r.lp);
    disk::wait();
    assert_eq!(noted(&r), now);
    let old = std::fs::read_to_string(r.dir.join("data/sessions").join(&sub).join("meta.json")).unwrap();
    r.core.halt(kid, &mut r.lp);
    disk::wait();
    assert!(noted(&r).starts_with(&format!("{boss} ")) && !noted(&r).contains(&sub));
    assert_eq!(std::fs::read_to_string(r.dir.join("data/sessions").join(&sub).join("meta.json")).unwrap(), old);
    // 单独打开它、改个名字，也不写：打开了不会接着做。
    r.restart();
    let kid = r.core.load_session(&sub, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(kid));
    r.core.rename(kid, "改名😀");
    disk::wait();
    let now = std::fs::read_to_string(r.dir.join("data/sessions").join(&sub).join("meta.json")).unwrap();
    assert!(now.contains("改名😀") && !now.contains("halted"), "{now}");
}

/// 日志改得让它派的就是它自己，或者派它的那一个：不认，不绕成一圈。
#[test]
fn a_log_that_sends_out_its_own_session_is_not_followed() {
    let fake = workers();
    let mut r = home("k-ring", &fake);
    let s = r.chat("垫一句");
    let row = [log::SENT, &format!("9\",\"title\":\"自己\",\"session\":\"{}\"}}}}}}\n", r.core.id(s))].concat();
    disk::wait();
    let path = r.core.session_dir(r.core.id(s)).join("log.jsonl");
    std::io::Write::write_all(&mut std::fs::File::options().append(true).open(path).unwrap(), row.as_bytes()).unwrap();
    assert_eq!(r.ran(s, "tool send_message j9 你好 || true"), "The message could not be delivered.\n");
    assert!(r.core.kids.is_empty());
}

/// 输入框下面的几行：在跑命令的写着命令的开头，名额满了的排着；做完以后人还在看的留着，用时不再走，离开了当场放开。又叫起来的从头数。
#[test]
fn each_row_tells_what_its_subagent_is_doing() {
    let _back = Back;
    let fake = workers();
    let mut r = home("k-rows", &fake);
    opt::AGENTS.set(1);
    let s = r.chat("垫一句");
    assert!(!r.core.leads() && rows(&r, s).is_empty() && r.core.boss(s) == s);
    r.task("等", &wait_for("go"));
    r.ran(s, "tool agent --description 甲 - < 等; tool agent --description 乙 好");
    r.working(1);
    assert_eq!(rows(&r, s), ["1甲+0 Calling shell|export*", "1乙+0 Queued |"]);
    let sub = SessionId(r.core.kids[0].at);
    r.core.hold(s, sub, &mut r.lp);
    r.allow("go");
    r.spin(|core, _| core.kids.len() == 1 && !core.kids[0].owed && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    assert_eq!((rows(&r, s), rows(&r, sub), r.core.boss(sub)), (vec![], vec!["1甲+0 Done |".to_owned()], s));
    let now = |r: &Rig| {
        let m = &r.core.crew(sub)[1];
        (m.tokens, m.ms)
    };
    let was = now(&r);
    r.idle_for(30);
    // 用的 token 是每次请求的输入加输出。
    let id = r.core.id(sub).to_owned();
    let spent = |r: &Rig| {
        let own = r.log_of(&id).into_iter().filter(|l| l.starts_with(r#"{"k":"assistant""#));
        own.map(|l| ["input", "output"].map(|k| field(&l, &["usage", k]).parse::<u64>().unwrap()).iter().sum::<u64>()).collect::<Vec<_>>()
    };
    assert!(was == now(&r) && was.1.is_some() && was.0 == spent(&r).iter().sum::<u64>() && spent(&r).len() == 2, "{was:?}");
    r.ran(s, "tool send_message j1 再看看");
    r.spin(|core, _| core.kids[0].hail == 0 && !core.kids[0].owed && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    disk::wait();
    assert!(now(&r).0 == *spent(&r).last().unwrap() && spent(&r).len() == 3, "{:?}", now(&r));
    assert_eq!(r.told(s).iter().map(|t| t[1].as_str()).collect::<Vec<_>>(), ["done"; 3]);
    r.core.hold(s, s, &mut r.lp);
    assert!(!r.core.leads());
    r.same_reopened(s);
}

/// 人正在这几行里选的时候，报告过的照样列着，不算还在做的；一个一个收走，或者不选了一起放开。
#[test]
fn the_finished_stay_listed_while_someone_is_picking() {
    let fake = workers();
    let mut r = home("k-picking", &fake);
    let s = r.chat("垫一句");
    r.task("等", &wait_for("go"));
    r.ran(s, "tool agent --description 甲 - < 等; tool agent --description 乙 - < 等; tool agent --description 丙 - < 等");
    r.core.picking(Some(s), &mut r.lp);
    r.allow("go");
    r.spin(|core, _| core.kids.iter().all(|k| !k.owed) && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    assert_eq!(rows(&r, s), ["1甲+0 Done |", "1乙+0 Done |", "1丙+0 Done |"]);
    assert!(r.core.crew(s)[1..].iter().all(|m| m.over) && !r.core.toils(s.0 as usize, false));
    let first = SessionId(r.core.kids[0].at);
    r.core.shed(first, &mut r.lp);
    assert_eq!((rows(&r, s), r.core.led(first)), (vec!["1乙+0 Done |".to_owned(), "1丙+0 Done |".into()], false));
    // 派它的又发了话：做完了，照样留着。
    r.ran(s, "tool send_message j2 再看看");
    r.spin(|core, _| core.kids.iter().all(|k| k.hail == 0 && !k.owed) && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    assert_eq!(rows(&r, s), ["1乙+0 Done |", "1丙+0 Done |"]);
    r.core.picking(None, &mut r.lp);
    assert!(!r.core.leads());
    assert_eq!(r.told(s).iter().map(|t| t[1].as_str()).collect::<Vec<_>>(), ["done"; 4]);
    r.same_reopened(s);
}

/// 只往人正看着的那一路里面走，别的收着，写有几个。停下派它们的那一个，它派的跟着停；人正看着的和它往上的各层留到人离开。
#[test]
fn only_the_branch_on_screen_is_unfolded() {
    let fake = workers();
    let mut r = home("k-tree", &fake);
    let s = r.chat("垫一句");
    r.task("等", &wait_for("go"));
    r.task("外", "tool agent --description 丙 - < 等; tool agent --description 丁 - < 等");
    r.ran(s, "tool agent --description 甲 - < 外; tool agent --description 乙 - < 等");
    // 甲的命令也算在跑：先等它说完。
    r.spin(|core, _| core.kids.len() == 4 && matches!(core.sessions[core.kids[0].at as usize].st, St::Idle));
    r.working(3);
    let at = |r: &Rig, title: &str| SessionId(r.core.kids.iter().find(|k| *k.title == *title).unwrap().at);
    let [a, b, c] = ["甲", "乙", "丙"].map(|t| at(&r, t));
    let ran = "Calling shell|export*";
    let (folded, open) = (vec!["1甲+2 Nothing |*".to_owned(), format!("1乙+0 {ran}")], vec!["1甲+0 Nothing |*".into(), format!("2丙+0 {ran}"), format!("2丁+0 {ran}"), format!("1乙+0 {ran}")]);
    assert_eq!([s, b, a, c].map(|x| rows(&r, x)), [folded.clone(), folded, open.clone(), open]);
    assert!([a, b, c].iter().all(|&x| r.core.boss(x) == s));
    r.core.hold(c, c, &mut r.lp);
    r.core.halt_mate(a, &mut r.lp);
    r.spin(|core, _| core.kids.len() == 3 && !core.kids[0].owed && !core.busy(s) && !core.sessions[s.0 as usize].roused());
    assert_eq!(rows(&r, c), ["1甲+0 Stopped |".to_owned(), "2丙+0 Stopped |~".into(), format!("1乙+0 {ran}")]);
    assert_eq!(r.told(s).iter().map(|t| [&t[0], &t[1]].map(String::as_str)).collect::<Vec<_>>(), [["j1", "stopped"]]);
    // 停过的再停一次，什么都不变。
    r.core.halt_mate(a, &mut r.lp);
    r.core.hold(s, s, &mut r.lp);
    r.spin(|core, _| core.kids.len() == 1);
    r.core.halt_mate(b, &mut r.lp);
    r.rest(s);
    assert_eq!(r.told(s).iter().map(|t| t[1].as_str()).collect::<Vec<_>>(), ["stopped"; 2]);
    r.same_reopened(s);
}

/// 请求出错停下的，人看着它的时候写着出错。
#[test]
fn a_row_on_screen_tells_that_it_failed() {
    let fake = serve(|req, _| match last_message(&body_of(req)).1.contains("用坏密钥") {
        true => Canned { parts: vec![b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n".to_vec()], gap_ms: 0, hold: false },
        false => Canned::whole(does(&body_of(req))),
    });
    let mut r = home("k-row-401", &fake);
    let s = r.chat("垫一句");
    r.behind(s, "tool agent --description 甲 用坏密钥");
    r.spin(|core, _| core.leads());
    let sub = SessionId(r.core.kids[0].at);
    r.core.hold(sub, sub, &mut r.lp);
    r.spin(|core, _| !core.kids[0].owed);
    assert_eq!(rows(&r, sub), ["1甲+0 Failed |"]);
    r.core.hold(s, s, &mut r.lp);
    r.rest(s);
}

/// 一行里的命令只留开头两百多个字节，不把一个字、一个转义切开。
#[test]
fn a_command_in_a_row_is_cut_between_letters() {
    let brief = |args: &str| {
        let mut out = Box::default();
        super::super::crew::brief(args, &mut out);
        out
    };
    assert_eq!(*brief(r#"{"description":"看","command":"echo \"一\"\n二"}"#), *"echo \"一\"\n二");
    assert_eq!([brief("{}"), brief("不是 JSON"), brief(r#"{"command":3}"#)].map(|s| s.len()), [0; 3]);
    let unit = r"字\u4e00\ud83d\ude00\\n\\\\";
    for pad in 0..24 {
        let raw = "a".repeat(pad) + &unit.repeat(40);
        let whole = "a".repeat(pad) + &r"字一😀\n\\".repeat(40);
        let got = brief(&format!(r#"{{"command":"{raw}"}}"#));
        assert!(whole.starts_with(&*got) && got.len() > 80 && got.len() <= 240, "{pad}：{got}");
    }
}

/// 在 shell 的提示符后面离开一个会话：它的后台命令、子代理、循环停下，交回停了几个；锁放开了，别的进程打得开。没有在做事的什么都不停。
#[test]
fn leaving_a_session_at_the_prompt_stops_what_it_had_and_lets_it_go() {
    let fake = workers();
    let mut r = home("k-depart", &fake);
    let [s, idle] = [0, 1].map(|_| r.chat("垫一句😀"));
    r.task("等", &wait_for("never"));
    r.behind(s, "exec sleep 60");
    let pid = r.core.jobs[0].pid();
    r.ran(s, "tool agent --description 甲 - < 等");
    r.working(1);
    r.spin(|core, _| !core.busy(s));
    assert!(r.core.repeat(s, "1h 看一眼😀", &mut r.lp).is_ok());
    r.spin(|core, _| !core.busy(s));
    let id = r.core.id(s).to_owned();
    assert_eq!(r.core.depart(idle, &mut r.lp), ([0, 0], None));
    assert_eq!(r.core.depart(s, &mut r.lp), ([1, 1], Some(true)));
    assert!(!r.core.seated(s) && !r.core.seated(idle) && r.core.jobs.is_empty() && r.core.kids.is_empty());
    r.spin(|_, _| !super::jobs::alive(pid));
    disk::wait();
    assert!(r.other().load_session(&id, &mut Loop::new()).is_ok());
}

/// 查用量：撤回了的、子代理报上来的都算，一笔都不重复；上下文照会话自己压缩时用的几个数。多写的参数不算错，外面的程序、关掉了它的会话没有这一件。
#[test]
fn session_usage_adds_up_everything_that_was_paid_for() {
    let fake = workers();
    let mut r = home("k-usage", &fake);
    let s = r.chat("垫一句");
    // 等这一轮结束了才让它做完：报告自己开一轮，不会赶在这一轮里到。
    r.task("甲", &wait_for("go"));
    r.ran(s, "tool agent - < 甲");
    r.working(1);
    r.spin(|core, _| !core.busy(s));
    r.allow("go");
    r.rest(s);
    assert_eq!(r.told(s).len(), 1);
    r.undo(s);
    // 报告跟着这一句又写进日志一次，它用掉的只记在头一次。
    r.talk(s, "嗯");
    let said = r.ran(s, "tool session_usage");
    // 自己的六次：55、120、55、55（撤回了）、55、120；子代理的两次 120、55 只算用量，不知道是几次。
    let head = "Usage so far: 6 requests, 550 input tokens (200 from cache), 85 output tokens.\nCache hit rate: 36%.\nCost so far: ¥0.00062.\nContext: about 120 tokens. This model reports no window.\nWorking time so far: ";
    assert!(said.starts_with(head) && said.ends_with("s, excluding waits for the user.\n") && said.lines().count() == 5, "{said}");
    opt::CONTEXT.set(100_000);
    opt::LINE.set(80);
    let said = r.ran(s, "tool session_usage --什么都行 1 2");
    assert!(said.contains("\nContext: 120 of 100000 tokens.\nCompaction starts at 80000.\nWorking time"), "{said}");
    opt::LINE.set(0);
    assert!(!r.ran(s, "tool session_usage").contains("Compaction"));
    // 有一次没有价格：只算了知道的。
    r.core.sessions[s.0 as usize].log.append(&mut log::Pen::default(), &mut meter(), &mut |o| log::whole(o, r#"{"k":"spent","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"p/没有价格""#)).unwrap();
    let said = r.ran(s, "tool session_usage");
    assert!(said.contains(" for the requests with a known price.\n"), "{said}");
    assert!(r.ran(s, "tool list").contains("\nsession_usage: Show token usage, cost and context fill.\nsessions: "));
}

/// 报告开的那一轮撤回以后，报告跟着下一句又写进日志一次，重开以后再给一遍的也是：它用掉的只记在头一次，撤掉的那一行照样算在账里。
#[test]
fn a_report_told_again_is_paid_for_once() {
    let fake = workers();
    let mut r = home("k-retold", &fake);
    let s = r.chat("垫一句");
    // 同 [`session_usage_adds_up_everything_that_was_paid_for`]：这一轮结束了才让它做完。
    r.task("甲", &wait_for("go"));
    r.ran(s, "tool agent - < 甲");
    r.working(1);
    r.spin(|core, _| !core.busy(s));
    r.allow("go");
    r.rest(s);
    r.undo(s);
    r.talk(s, "嗯");
    r.undo(s);
    let s = r.reopen(s);
    r.talk(s, "再说一句😀");
    let paid = r.log_lines(s).iter().filter(|l| l.contains(",\"agent\":true")).map(|l| l.contains(",\"spent\":[")).collect::<Vec<_>>();
    assert_eq!(paid, [true, false, false]);
}

/// 每一笔算一次：没有报用量的回答、图写成的文字、撤掉的报告都在内；字里写着一样的格子的不算。
#[test]
fn every_payment_in_the_log_is_told_once() {
    let used = |n: u32| format!(r#""usage":{{"input":{n},"output":1,"cache_read":2,"cache_write":3,"cost":{n}0,"currency":"EUR"}}"#);
    let report = |n| format!(r#"{{"k":"user","text":"报告😀","job":"j1","report":"done","agent":true,"spent":[{{"model":"p/a",{}}},{{"model":"p/b","usage":{{"input":{n}1,"output":0}}}}],"at":5}}"#, used(n));
    let lines = [
        r#"{"k":"user","text":"\"usage\":{\"input\":9}","at":1}"#.to_owned(),
        format!(r#"{{"k":"assistant","text":"答😀",{},"model":"p/m","at":2}}"#, used(1)),
        r#"{"k":"assistant","text":"断了，结尾是中文","at":2}"#.into(),
        r#"{"k":"tool","id":"c","output":"\"usage\":{\"input\":9}","at":3}"#.into(),
        format!(r#"{{"k":"spent",{},"model":"p/m","at":3}}"#, used(2)),
        report(3),
        format!(r#"{{"k":"assistant","text":"收到",{},"model":"p/m","at":6}}"#, used(4)),
        r#"{"k":"end","reason":"completed","at":7}"#.into(),
        r#"{"k":"withdraw","skip":[[5,8]]}"#.into(),
        report(5),
        format!(r#"{{"k":"compact","upto":2,"summary":"摘要",{},"before":90,"after":7,"at":8}}"#, used(6)),
        // 币种原样印到终端上，不是三个大写字母的不认。
        r#"{"k":"spent","usage":{"input":7,"output":1,"currency":"\u001b[3"},"model":"p/m","at":9}"#.into(),
        r#"{"k":"spent","usage":{"input":8,"output":1,"currency":"eur"},"model":"p/m","at":9}"#.into(),
    ];
    let path = test_dir("bills").join("log.jsonl");
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let log = Log::open(&path, &mut meter()).unwrap();
    let told = |from| {
        let mut all = Vec::new();
        log.bills(from, &mut [0; 512], &mut |_, row, own| {
            let u = row.usage();
            assert!(u.cost.n == u.input * 10 && u.cost.unit == *b"EUR" || u.cost == log::Cost::default(), "{u:?}");
            if u.input > 0 {
                all.push((u.input, own));
            }
        });
        all
    };
    let all = [(1, true), (2, true), (3, false), (31, false), (4, true), (5, false), (51, false), (6, true), (7, true), (8, true)];
    assert_eq!((told(0), told(6)), (all.to_vec(), all[4..].to_vec()));
    // `meta.json` 里存的累计，从记到哪一行接着加都是同一个数；存下来再读回来，接着加也一样。
    let want = log::Paid { rows: 13, tokens: 118 + 8, cost: vec![log::Cost { n: 210, unit: *b"EUR" }] };
    for at in 0..=lines.len() {
        let half = path.with_file_name("half.jsonl");
        std::fs::write(&half, lines[..at].iter().flat_map(|l| [l, "\n"]).collect::<String>()).unwrap();
        let mut paid = log::Paid::default();
        paid.count(&Log::open(&half, &mut meter()).unwrap());
        let mut said = b"{\"cwd\":\"/\"".to_vec();
        paid.put(&mut said);
        said.push(b'}');
        std::fs::write(path.with_file_name("meta.json"), said).unwrap();
        let mut back = super::super::meta::read(path.parent().unwrap(), true).unwrap().0;
        assert_eq!((&back.paid, &*back.rest, back.paid.rows), (&paid, "", at as u32));
        let mut again = back.paid.clone();
        back.paid.count(&log);
        // 打开会话时一块一块读，块再小（至少放得下一截）也一样。
        again.catch_up(&log, &mut [0; 600]);
        assert_eq!((&back.paid, &again), (&want, &want));
    }
    // 日志比记着的短了（别处截掉了）：从头加。
    let mut paid = [(); 2].map(|_| log::Paid { rows: 14, tokens: 1 << 50, cost: vec![log::Cost { n: 1, unit: [0; 3] }] });
    paid[0].count(&log);
    paid[1].catch_up(&log, &mut [0; 600]);
    assert_eq!(paid, [want.clone(), want]);
}

/// 会话 `id` 的日志里自己用掉的、子代理报上来的，各多少输入 token。
fn paid(r: &Rig, id: &str) -> (u64, u64) {
    disk::wait();
    let log = Log::peek(&r.core.session_dir(id).join("log.jsonl"), &mut meter()).unwrap();
    let (mut own, mut told) = (0, 0);
    log.bills(0, &mut [0; 4096], &mut |_, row, mine| *(if mine { &mut own } else { &mut told }) += row.usage().input);
    (own, told)
}

/// 子代理又派了子代理的，一层一层报上来，每一层只算一次；做完了又接着做的，只报多出来的；撤回、重做、压缩、重开以后，报过的一分不多、一分不少。
#[test]
fn what_subagents_used_is_added_once_at_every_level() {
    let fake = workers();
    let mut r = home("k-paid", &fake);
    let s = r.chat("垫一句");
    let id = r.core.id(s).to_owned();
    r.task("外", "tool agent --description 里面的 随便看看");
    r.ran(s, "tool agent --description 外面的 - < 外");
    r.rest(s);
    let outer = r.sent(s).remove(0);
    let inner = field(r.log_of(&outer).iter().find(|l| l.starts_with(log::SENT)).unwrap(), &["said", "fields", "session"]);
    let all = |r: &Rig| {
        let (out, deep) = (paid(r, &outer), paid(r, &inner));
        assert_eq!((out.1, deep.1), (deep.0, 0), "里面的报给外面的");
        assert!(out.0 > 0 && deep.0 > 0);
        out.0 + out.1
    };
    let first = all(&r);
    assert_eq!(paid(&r, &id).1, first);
    r.ran(s, "tool send_message j1 再看看");
    r.rest(s);
    let both = all(&r);
    assert!(both > first && paid(&r, &id).1 == both, "{:?}", paid(&r, &id));
    let mut own = paid(&r, &id).0;
    let mut same = |r: &Rig, what: &str, more: bool| {
        let now = paid(r, &id);
        assert!(now.1 == both && if more { now.0 > own } else { now.0 == own }, "{what}：{now:?}，原来 {own}、{both}");
        own = now.0;
    };
    r.undo(s);
    same(&r, "撤回", false);
    r.ran(s, "seq 1 3000");
    same(&r, "撤回以后又说", true);
    opt::TAIL_TOKENS.set(0);
    assert!(r.compact(s));
    same(&r, "压缩", false);
    let s = r.reopen(s);
    r.talk(s, "再说一句😀");
    same(&r, "重开", true);
}

/// 停下的照样报，用掉的都在里面；会话关掉时还没有做完的、连同派它的那几行一起撤回的，没有报告，也就没有数：不猜。
#[test]
fn a_subagent_without_a_report_adds_nothing() {
    let fake = workers();
    let mut r = home("k-unpaid", &fake);
    let s = r.chat("垫一句");
    let id = r.core.id(s).to_owned();
    r.task("等", &wait_for("go"));
    r.ran(s, "tool agent --description 甲 - < 等");
    r.working(1);
    r.ran(s, "tool jobs --action stop --id j1");
    r.rest(s);
    r.talk(s, "说一句");
    let kid = r.sent(s).remove(0);
    let first = paid(&r, &kid).0;
    assert!(first > 0 && paid(&r, &id).1 == first && r.told(s)[0][1] == "stopped");
    // 撤回了派它的那几行。
    r.ran(s, "tool agent --description 乙 - < 等");
    r.working(1);
    r.undo(s);
    r.rest(s);
    r.talk(s, "再说一句");
    assert_eq!((r.told(s).len(), paid(&r, &id).1), (1, first));
    // 还在做的时候关掉。
    r.ran(s, "tool agent --description 丙 - < 等");
    r.working(1);
    r.core.halt(s, &mut r.lp);
    disk::wait();
    let s = r.reopen(s);
    r.talk(s, "现在呢😀");
    assert_eq!((r.told(s)[1][1].as_str(), paid(&r, &id).1), ("aborted", first));
}

/// 派出去的不跟着人设的窗口走：`meta.json` 里没有那一格，照自己的模型。
#[test]
fn a_subagent_does_not_take_the_window_set_by_hand() {
    let fake = workers();
    let mut r = home("k-window", &fake);
    let s = r.chat("垫一句");
    r.core.set_window(s, 9000);
    r.ran(s, "tool agent 第一件");
    r.rest(s);
    let id = r.sent(s).remove(0);
    let meta = std::fs::read_to_string(r.core.session_dir(&id).join("meta.json")).unwrap();
    assert!(meta.contains("\"parent\"") && !meta.contains("context_window"), "{meta}");
    let kid = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!((r.core.window(kid), r.core.window(s)), (0, 9000));
    // 看着它的时候设的，只管它。
    r.core.set_window(kid, 8000);
    assert_eq!((r.core.window(kid), r.core.window(s)), (8000, 9000));
}
