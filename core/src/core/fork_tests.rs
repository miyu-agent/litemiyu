//! 带着对话派出去的子代理（`tool agent --fork`，`session/kids.rs` 的 [`Core::fork`]）的测试（`session_tests.rs` 的一个子模块）。
use super::driver::{answer, message};
use super::mail::TOOL;
use super::*;
use crate::base::opt::split;

const MARK: &str = "<fork>\\nYou are a fork of the agent above. It wrote the task below, not the person. Your final answer is your report and goes back to it on its own.\\n";
const FORKED: &str = "Forked. The parent handles this call.";

/// 对面：人最后说的话里写着「跑：…」的，跑工作目录里那个脚本，同一条回答里再跑一条；「后台：…」的放在后台跑，跑完说一句；分出来的照任务里写的办，别的
/// 只答一句。`api` 是哪一种接口。
fn model(api: usize) -> Fake {
    serve(move |req, n| {
        let body = body_of(req);
        // 结果、回答都排在人说的话后面：只看最后一句人说的以后有没有结果。
        let last = ["跑：", "后台：", "<subagent-report", "说："].iter().filter_map(|m| body.rfind(m).map(|at| (at, *m))).max().unwrap_or((0, ""));
        let (after, name) = (&body[last.0..], body[last.0 + last.1.len()..].split(['。', '"', '\\']).next().unwrap());
        let run = |bg: &str| (shell_args(&format!(". ./{name}"), bg), shell_args("echo 二😀", ""));
        let (first, second) = run("");
        let (later, _) = run(",\"run_in_background\":true");
        let done = after.matches("二😀").count() > 1 || after.contains("Started j");
        let calls: Vec<(&str, &str, &str)> = match last.1 {
            "跑：" if !done => vec![("c1", "shell", &first), ("c2", "shell", &second)],
            "后台：" if !done => vec![("c1", "shell", &later)],
            _ => Vec::new(),
        };
        let (thought, seal, text) = ("想一想", "签0", if calls.is_empty() { "答好了😀" } else { "先派出去，结尾是中文" });
        Canned::whole(match api {
            0 if calls.is_empty() => pondered(text),
            0 => call_reply(&calls),
            1 => answer(n, thought, &format!("密{n}"), text, &calls),
            _ => message(thought, seal, text, &calls, if calls.is_empty() { "end_turn" } else { "tool_use" }),
        })
    })
}

impl Rig {
    fn by(&mut self, fake: &Fake, api: usize) {
        let to = Route::to(fake.url(), "供应商/模型", "high", "sk-测试");
        self.core.conf.route = match api {
            0 => to,
            1 => to.responses(None),
            _ => to.anthropic(),
        }
        .into();
    }

    /// 工作目录里放一段脚本，里面能用 `tool`。
    fn script(&self, name: &str, script: &str) {
        let home = self.core.conf.data.parent().unwrap().display();
        std::fs::write(self.dir.join("work").join(name), format!("export TESTHOST_HOME='{home}'; {TOOL}{script}")).unwrap();
    }

    fn away(&mut self, s: SessionId) {
        self.spin(|core, _| core.kids.is_empty() && !core.busy(s) && !core.sessions[s.0 as usize].roused());
        disk::wait();
    }

    fn sent_ids(&self, s: SessionId) -> Vec<String> {
        self.log_lines(s).iter().filter(|l| l.starts_with(log::SENT)).map(|l| field(l, &["said", "fields", "session"])).collect()
    }

    fn rows_in(&self, id: &str) -> Vec<String> {
        std::fs::read_to_string(self.core.session_dir(id).join("log.jsonl")).unwrap().lines().map(String::from).collect()
    }
}

/// 请求体里对话那一段的开头到末尾，去掉 anthropic 打的缓存记号：它总打在最后几处，本来就跟着往后走。
fn talk_of(body: &str) -> String {
    body.replace(r#","cache_control":{"type":"ephemeral"}"#, "").replace(r#""cache_control":{"type":"ephemeral"},"#, "")
}

/// 三种接口：分出去的头一次请求，到发起它的那条回答为止，和派它的会话接着发的那一次一个字节不差；后面是每一次调用的结果，再是任务。系统提示、工具表、
/// 缓存用的编号也都是那边的。
#[test]
fn a_fork_asks_with_the_same_bytes_up_to_the_answer_that_sent_it_out() {
    for api in 0..3 {
        let fake = model(api);
        let mut r = rig(&format!("f-same-{api}"), &fake, false);
        r.by(&fake, api);
        r.script("分.sh", "tool agent --fork '说：看一眼😀'");
        let s = r.chat("说：第一句");
        r.talk(s, "跑：分.sh。");
        r.away(s);
        let (id, all) = (r.sent_ids(s).remove(0), fake.bodies());
        let raw: Vec<String> = fake.requests.lock().unwrap().iter().map(|q| String::from_utf8_lossy(q).into_owned()).collect();
        let at = all.iter().position(|b| b.contains("<fork>")).unwrap();
        let (kid, up) = (talk_of(&all[at]), talk_of(all.iter().find(|b| b.contains("二😀\\n") && !b.contains("<fork>")).unwrap()));
        let same = kid.bytes().zip(up.bytes()).take_while(|(a, b)| a == b).count();
        let (_, rest) = kid.split_at(kid[..same].rfind('{').unwrap());
        // 头一处不一样的，是第一个调用的结果；那条回答、它的思考、两次调用都在前面。
        let same = &kid[..kid.floor_char_boundary(same)];
        assert!(["第一句", "先派出去", "二😀"].iter().filter(|w| same.contains(**w)).count() >= 2 && same.contains("分.sh"), "{api}：{same}");
        assert!(rest.contains(FORKED) && !same.contains(FORKED), "{api}：{rest}");
        assert_eq!((kid.matches(FORKED).count(), kid.matches(MARK).count(), kid.matches("</fork>\\n\\n说：看一眼😀").count()), (2, 1, 1), "{kid}");
        assert!(kid.rfind(FORKED) < kid.find("<fork>") && !kid.contains("Started subagent"));
        // 对话后面的（工具表、编号）、前面的（系统提示）。
        let tail = |b: &str| split(b, '\u{1}').map_or(b[b.rfind(r#""tools":"#).unwrap()..].to_owned(), |x| x.0.into());
        if api < 2 {
            assert_eq!(tail(&kid), tail(&up), "{api}");
        }
        let own = r.core.id(s);
        let top = raw[at].split("\r\n\r\n").next().unwrap();
        assert!(!top.contains(&id) && (api > 0 || top.contains(own)), "{api}：缓存认的编号是那边的：{top}");
        assert!(api != 1 || kid.contains(&format!(r#""prompt_cache_key":"{own}""#)), "{api}");
        // 做完了照常报回来。
        assert_eq!(r.log_lines(s).iter().filter(|l| l.contains(r#""report":"done""#)).count(), 1);
        // 它自己的日志里只有自己的几行，结果在前、任务在后。
        let rows = r.rows_in(&id);
        assert_eq!(kinds(&rows)[..2], ["tool", "tool"]);
        assert!(rows.iter().filter(|l| l.starts_with(r#"{"k":"user""#)).count() == 1 && kinds(&rows).ends_with(&["user".into(), "assistant".into(), "end".into()]), "{rows:?}");
        // 用掉的只算它自己那一次。
        let meta = std::fs::read_to_string(r.core.session_dir(&id).join("meta.json")).unwrap();
        let theirs = r.rows_in(own);
        let sent = theirs.iter().position(|l| l.contains(r#""calls":["#)).unwrap();
        let whole: usize = theirs[..=sent].iter().map(|l| l.len() + 1).sum();
        assert_eq!([field(&meta, &["fork", "bytes"]), field(&meta, &["turns"])], [whole.to_string(), "1".into()], "{meta}");
        let one = |l: &String| json::get(l, &["usage"]).map(|_| ["input", "output"].map(|k| field(l, &["usage", k]).parse::<u64>().unwrap()).iter().sum::<u64>());
        assert_eq!(field(&meta, &["spent", "tokens"]), rows.iter().filter_map(one).sum::<u64>().to_string(), "{meta}");
    }
}

/// 命令在后台、那边的对话早就往下走了的：到发起它的那条回答为止，后面说的不带。
#[test]
fn a_fork_from_a_background_command_stops_at_the_answer_that_started_it() {
    let fake = model(0);
    let mut r = rig("f-late", &fake, false);
    r.by(&fake, 0);
    r.script("晚.sh", &format!("{}; tool agent --fork 说：晚一点 > 说了什么", wait_for("go")));
    let s = r.chat("说：第一句");
    r.talk(s, "后台：晚.sh。");
    r.talk(s, "说：后来的一句😀");
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.spin(|core, _| core.sessions.len() == 2);
    r.away(s);
    r.spin(|core, _| core.jobs.is_empty());
    let kid = fake.bodies().into_iter().find(|b| b.contains("<fork>")).unwrap();
    assert!(kid.contains("第一句") && kid.contains("晚.sh") && !kid.contains("后来的一句") && !kid.contains("Started j1") && kid.matches(FORKED).count() == 1, "{kid}");
    let said = std::fs::read_to_string(r.dir.join("work/说了什么")).unwrap();
    assert!(said.starts_with("Started subagent j2"), "{said}");
}

/// 不能再分、不能另写模型和强度，说清楚，也不留下目录；分出来的能派普通的，编号接着往下，也看得见别的会话。
#[test]
fn a_fork_sends_out_plain_ones_but_does_not_fork_again() {
    let fake = model(0);
    let mut r = rig("f-again", &fake, false);
    r.by(&fake, 0);
    r.script("里.sh", "{ tool agent --fork 再分; tool agent --description 普通的 说：好; tool jobs; tool session_usage; tool list; } > 里面说的 || true; echo 二😀; echo Started it");
    r.script("外.sh", "tool agent --fork --description 分 跑：里.sh。");
    let s = r.chat("说：第一句");
    r.talk(s, "跑：外.sh。");
    r.away(s);
    let said = std::fs::read_to_string(r.dir.join("work/里面说的")).unwrap();
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines[0], "A fork cannot fork again.");
    assert!(lines[1].starts_with("Started subagent j2: \"普通的\""), "{said}");
    // 那边的几个（它自己是那边的 j1）不列。
    assert_eq!(lines.iter().filter(|l| l.contains(" subagent \"")).count(), 1, "{said}");
    assert!(said.contains("Usage so far: 1 requests") && said.contains("\nsessions: ") && said.contains("\nagent: "), "{said}");
    assert_eq!(std::fs::read_dir(r.core.conf.data.join("sessions")).unwrap().count(), 3, "没有分成的不留目录");
}

/// 模型、强度照派它的，另写了的说清楚，不悄悄不看；没有派成的不留目录。
#[test]
fn a_fork_takes_no_model_and_no_effort_of_its_own() {
    let fake = super::kids::workers();
    let mut r = super::kids::home("f-own", &fake);
    let s = r.chat("垫一句");
    let said = r.ran(s, "for a in '--effort high' '--fork'; do tool agent --fork $a 任务 || true; done; tool agent --help | grep -A1 fork");
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines[0], "A fork uses this session's model and effort. Leave out --model and --effort.");
    assert!(lines[1].contains("--fork was given twice"), "{said}");
    assert!(lines[2].contains(" [--fork] ") && lines[3..] == ["", "--", "  --fork", "      Start from a copy of this conversation."], "{said}");
    assert_eq!(std::fs::read_dir(r.core.conf.data.join("sessions")).unwrap().count(), 1);
}

/// 程序没了、单独重开：接着说的请求前面照旧，不把派它的会话还没有完的命令、子代理当成自己的补报，撤回也退不到分叉以前。
#[test]
fn a_fork_opened_again_counts_only_its_own_rows() {
    let fake = model(0);
    let mut r = rig("f-open", &fake, false);
    r.by(&fake, 0);
    r.script("等.sh", &wait_for("never"));
    r.script("分.sh", "tool agent --fork 说：看一眼😀");
    let s = r.chat("说：第一句");
    r.talk(s, "后台：等.sh。");
    r.talk(s, "跑：分.sh。");
    r.away(s);
    let (id, first) = (r.sent_ids(s).remove(0), fake.bodies().into_iter().find(|b| b.contains("<fork>")).unwrap());
    let (up, rows) = (r.core.id(s).to_owned(), r.rows_in(&r.sent_ids(s)[0]).len());
    r.restart();
    let k = r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(k));
    let i = k.0 as usize;
    let own = r.core.log(k).own();
    assert_eq!(r.core.log(k).len() - own, rows);
    assert!(own > 3 && r.core.sessions[i].notes.is_empty() && r.core.jobs(k).is_empty(), "那边的命令不是它的");
    assert_eq!((r.core.sessions[i].jobs, r.core.sessions[i].seed()), (1, &*up));
    r.talk(k, "说：接着😀");
    let next = fake.bodies().pop().unwrap();
    let head = &first[..first.find(r#"],"tools""#).unwrap()];
    assert!(next.starts_with(head) && next.contains("接着😀"), "{next}");
    // 撤一句、再撤整件任务，到头了。
    let n = r.core.log(k).len();
    assert_eq!(r.core.undo(k, &mut r.lp).map(|s| s.flat()).as_deref(), Some("说：接着😀"));
    assert!(r.core.undo(k, &mut r.lp).is_some());
    assert!(r.core.undo(k, &mut r.lp).is_none(), "分叉以前的不撤");
    assert!(r.core.log(k).len() > n && r.core.log(k).entries()[..own].iter().any(|e| e.kind == log::USER));
    // 派它的一直能开：锁是各自的。
    disk::wait();
    assert!(r.core.load_session(&up, &mut r.lp).is_ok());
}

/// 派它的会话的日志没有了、比记着的短、那里不是一行的末尾：说读不了，不当成没有前面的对话。
#[test]
fn a_fork_whose_beginning_is_gone_is_not_opened() {
    let fake = model(0);
    let mut r = rig("f-lost", &fake, false);
    r.by(&fake, 0);
    r.script("分.sh", "tool agent --fork 说：看一眼😀");
    let s = r.chat("说：第一句");
    r.talk(s, "跑：分.sh。");
    r.away(s);
    let (id, path) = (r.sent_ids(s).remove(0), r.core.session_dir(r.core.id(s)).join("log.jsonl"));
    let whole = std::fs::read(&path).unwrap();
    let mut shut = |bytes: Option<&[u8]>| {
        r.restart();
        match bytes {
            Some(b) => std::fs::write(&path, b).unwrap(),
            None => std::fs::remove_file(&path).unwrap(),
        }
        r.core.load_session(&id, &mut r.lp).map(|_| ())
    };
    let odd = [b"{}\n", &whole[..]].concat();
    for bad in [Some(&whole[..40]), None, Some(&odd[..])] {
        assert_eq!(shut(bad), Err(NOT_READ));
    }
    assert_eq!(shut(Some(&whole)), Ok(()));
}

/// 带着图、压缩过的对话照样分得出去，一条命令里分两个也行。那边以后又说了话、压缩了、撤回了、关掉了，分出来的接着问的还是分叉那一刻的样子：它自己记的索引和
/// 从头扫出来的一样。
#[test]
fn what_the_parent_does_later_changes_nothing_in_a_fork() {
    let fake = model(0);
    let mut r = rig("f-later", &fake, true);
    super::compact::keep_nothing();
    r.by(&fake, 0);
    r.script("分.sh", "tool agent --fork 说：甲件😀; tool agent --fork 说：乙件");
    let s = r.chat("说：第一句");
    r.talk(s, "说：第二句");
    assert!(r.compact(s));
    r.settle(s);
    let path = r.dir.join("图😀.png");
    std::fs::write(&path, crate::testkit::png(3, 2, 60)).unwrap();
    let images = format!(r#"{{"name":"图片 1","path":"{}","type":"image/png","width":3,"height":2,"size":60}}"#, path.display());
    r.core.say(s, Said { text: "说：看图[图片 1]".into(), images, ..Said::default() }, &mut r.lp);
    r.settle(s);
    r.talk(s, "跑：分.sh。");
    r.away(s);
    let (ids, up) = (r.sent_ids(s), r.core.id(s).to_owned());
    let of = |mark: &str| fake.bodies().into_iter().find(|b| b.contains("<fork>") && b.contains(mark)).unwrap();
    let (first, second) = (of("甲件"), of("乙件"));
    let end = |b: &str| b[..b.find("<fork>").unwrap()].replace("\\n", "").rsplit_once("<session id=").unwrap().0.to_owned();
    assert_eq!(end(&first), end(&second));
    assert!(first.contains("<conversation-checkpoint>") && first.contains("iVBORw0KGgo") && !second.contains("甲件😀\\\\n</fork>"), "{first}");
    // 压缩那一行说的日志是那边的：在它这里找不到，任务前面说一声在哪里。
    let place = format!("The compacted part of the conversation is in {}.\\n</fork>\\n\\n", r.core.session_dir(&up).join("log.jsonl").display());
    assert_eq!(first.matches(&place).count(), 1, "{first}");
    let whole = |core: &Core, k: SessionId| core.log(k).entries().iter().map(|e| (e.off, e.enc, e.n, e.kind, e.flags)).collect::<Vec<_>>();
    // 那边接着说、压缩、撤回。
    r.talk(s, "说：后来的");
    assert!(r.compact(s));
    r.settle(s);
    r.core.undo(s, &mut r.lp).unwrap();
    r.core.undo(s, &mut r.lp).unwrap();
    disk::wait();
    for reopen in [false, true] {
        if reopen {
            r.restart();
        }
        let k = r.core.load_session(&ids[0], &mut r.lp).unwrap();
        r.spin(|core, _| !core.loading(k));
        let was = whole(&r.core, k);
        r.talk(k, "说：接着😀");
        let next = fake.bodies().pop().unwrap();
        assert!(next.starts_with(&first[..first.find(r#"],"tools""#).unwrap()]) && !next.contains("后来的"), "{next}");
        assert_eq!(whole(&r.core, k)[..was.len()], was);
    }
}

/// 分出来的自己压缩：摘要盖住分叉以前的那一段，说得出那一段在哪个文件的哪几行；重开以后一样，请求里不再有那几句原文以外的。
#[test]
fn a_fork_that_compacts_says_where_both_parts_are() {
    let fake = model(0);
    let mut r = rig("f-fold", &fake, false);
    super::compact::keep_nothing();
    r.by(&fake, 0);
    r.script("分.sh", "tool agent --fork 说：看一眼😀");
    let s = r.chat("说：第一句");
    r.talk(s, "跑：分.sh。");
    r.away(s);
    let (id, up) = (r.sent_ids(s).remove(0), r.core.session_dir(r.core.id(s)).join("log.jsonl"));
    let k = r.core.load_session(&id, &mut r.lp).unwrap();
    r.settle(k);
    r.talk(k, "说：再一句");
    assert!(r.compact(k));
    r.settle(k);
    r.talk(k, "说：压过以后");
    let body = fake.bodies().pop().unwrap();
    let own = r.core.log(k).own();
    let want = format!(r#" of \"{}\" (up to line {own}; line {} is line 1 of the next file) and \"$TESTHOST_SESSION_LOG/log.jsonl\" were compacted."#, up.display(), own + 1);
    assert!(body.contains(&want) && body.contains("第一句") && !body.contains(FORKED), "{body}");
    let head = body[..body.find("压过以后").unwrap()].to_owned();
    disk::wait();
    let k = r.reopen(k);
    r.talk(k, "说：重开以后");
    assert!(fake.bodies().pop().unwrap().starts_with(&head));
}

/// 人自己运行的命令也能分：没有哪条回答，带全部。对话还没有写进文件的先不派，写好了再派。
#[test]
fn a_command_the_person_ran_forks_the_whole_conversation() {
    let fake = model(0);
    let mut r = rig("f-bang", &fake, false);
    r.by(&fake, 0);
    r.script("分.sh", "tool agent --fork 说：看一眼😀");
    let s = r.chat("说：第一句");
    let go = Said { text: ". ./分.sh".into(), bang: true, ..Said::default() };
    r.core.say(s, go, &mut r.lp);
    r.away(s);
    let kid = fake.bodies().into_iter().find(|b| b.contains("<fork>")).unwrap();
    assert!(kid.contains("第一句") && !kid.contains(FORKED) && !kid.contains("user-shell"), "{kid}");
}

/// 要带的对话还没有写进文件的：等一等再派；一直写不进去的说清楚，不留下目录。
#[test]
fn a_conversation_not_on_disk_yet_is_waited_for() {
    for late in [false, true] {
        let fake = model(0);
        let mut r = rig(&format!("f-slow-{late}"), &fake, false);
        r.by(&fake, 0);
        r.script("分.sh", "tool agent --fork 说：看一眼😀 > 说了什么 || true; touch 完了");
        let s = r.chat("说：第一句");
        let stuck = disk::tests::stall();
        let Core { sessions, pen, .. } = &mut r.core;
        sessions[0].log.append(pen, &mut meter(), &mut |o| log::whole(o, r#"{"k":"note","said":{"key":"还没写进去😀""#)).unwrap();
        assert_eq!(r.core.fork(0, 1, true).err(), Some("{\"busy\":1}"));
        r.core.say(s, Said { text: ". ./分.sh".into(), bang: true, ..Said::default() }, &mut r.lp);
        let done = r.dir.join("work/完了");
        if late {
            r.spin(|_, _| done.exists());
        } else {
            let until = fmt::mono_ms() + 60;
            r.lp.timer(60, TICK);
            r.spin(|_, _| fmt::mono_ms() >= until);
        }
        drop(stuck);
        r.spin(|_, _| done.exists());
        r.away(s);
        let said = std::fs::read_to_string(r.dir.join("work/说了什么")).unwrap();
        assert!(said.starts_with(if late { "The conversation is not saved to disk yet, so the subagent was not started.\n" } else { "Started subagent j1" }), "{said}");
        assert_eq!(std::fs::read_dir(r.core.conf.data.join("sessions")).unwrap().count(), 2 - late as usize);
    }
}

/// 它做着的时候，派它的会话在别处删不掉；目录被人从外面删了的，它照样做得完，请求里前面的对话一句不少，以后单独打开才说读不了。
#[test]
fn a_fork_at_work_goes_on_when_its_parent_is_gone() {
    let fake = model(0);
    let mut r = rig("f-gone", &fake, false);
    r.by(&fake, 0);
    r.script("等.sh", &wait_for("go"));
    r.script("分.sh", "tool agent --fork --description 等着 跑：等.sh。");
    let s = r.chat("说：第一句");
    r.talk(s, "跑：分.sh。");
    r.spin(|_, _| fake.bodies().iter().any(|b| b.contains("<fork>")));
    let (id, up) = (r.sent_ids(s).remove(0), r.core.id(s).to_owned());
    let root = r.core.conf.data.join("sessions");
    assert_eq!(crate::core::meta::erase(&root.join(&up), Vec::new()).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    assert!(root.join(&up).join("log.jsonl").exists() && root.join(&id).join("log.jsonl").exists());
    std::fs::remove_file(root.join(&up).join("log.jsonl")).unwrap();
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.away(s);
    let bodies = fake.bodies();
    let mut mine = bodies.iter().filter(|b| b.contains("<fork>"));
    let (first, last) = (mine.next().unwrap(), mine.next_back().unwrap());
    assert!(last.starts_with(&first[..first.find(r#"],"tools""#).unwrap()]) && last.contains("第一句"), "{last}");
    assert!(r.rows_in(&id).last().unwrap().contains(r#""reason":"completed""#));
    r.restart();
    assert_eq!(r.core.load_session(&id, &mut r.lp).map(|_| ()), Err(NOT_READ));
}

/// 主会话派的别的子代理不是它派的：发不了消息，也不会多登记一份。
#[test]
fn a_fork_cannot_message_the_parents_other_subagents() {
    let fake = model(0);
    let mut r = rig("fork-kin", &fake, false);
    r.by(&fake, 0);
    r.script("派.sh", "tool agent --description 甲 说：甲件😀");
    r.script("里.sh", "tool send_message j1 说：不该收到 > 里面说的 2>&1 || true");
    r.script("外.sh", "tool agent --fork --description 分 跑：里.sh。");
    let s = r.chat("说：第一句");
    r.talk(s, "跑：派.sh。");
    r.away(s);
    r.talk(s, "跑：外.sh。");
    r.away(s);
    let ids = r.sent_ids(s);
    let said = std::fs::read_to_string(r.dir.join("work/里面说的")).unwrap();
    assert_eq!(said, "\"j1\" is not a subagent you started.\n");
    assert!(!r.rows_in(&ids[0]).iter().any(|l| l.contains("不该收到")));
}

/// 同上，甲还在做：主会话收到的那一份报告要完整。
#[test]
fn the_parents_report_is_whole_when_a_fork_wrote_to_its_sibling() {
    let fake = model(0);
    let mut r = rig("fork-kin2", &fake, false);
    r.by(&fake, 0);
    r.script("等.sh", &wait_for("go"));
    r.script("派.sh", "tool agent --description 甲 跑：等.sh。");
    r.script("里.sh", "tool send_message j1 说：不该收到 > 里面说的 2>&1 || true; touch 发过了");
    r.script("外.sh", "tool agent --fork --description 分 跑：里.sh。");
    let s = r.chat("说：第一句");
    r.talk(s, "跑：派.sh。");
    r.talk(s, "跑：外.sh。");
    let sent = r.dir.join("work/发过了");
    r.spin(|_, _| sent.exists());
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.away(s);
    let ids = r.sent_ids(s);
    let reports = |rows: &[String]| rows.iter().filter(|l| l.contains(r#""report":""#)).map(|l| [field(l, &["job"]), field(l, &["report"]), field(l, &["text"])]).collect::<Vec<_>>();
    assert!(reports(&r.rows_in(&ids[1])).is_empty(), "甲的报告不该交给分出来的");
    let main = reports(&r.log_lines(s));
    assert!(main.iter().any(|x| x[0] == "j1" && x[1] == "done" && x[2].contains("答好了")), "{main:#?}");
}

/// 分叉点以前没有压缩过的，不说「压缩掉的那一段在哪里」。
#[test]
fn a_fork_from_before_a_compaction_is_not_told_of_one() {
    let fake = model(0);
    let mut r = rig("fork-fold", &fake, false);
    super::compact::keep_nothing();
    r.by(&fake, 0);
    r.script("晚.sh", &format!("{}; tool agent --fork 说：晚一点 > 说了什么", wait_for("go")));
    let s = r.chat("说：第一句");
    r.talk(s, "后台：晚.sh。");
    r.talk(s, "说：后来的一句😀");
    assert!(r.compact(s));
    r.settle(s);
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.spin(|core, _| core.sessions.len() == 2);
    r.away(s);
    r.spin(|core, _| core.jobs.is_empty());
    let kid = fake.bodies().into_iter().find(|b| b.contains("<fork>")).unwrap();
    assert!(!kid.contains("conversation-checkpoint") && kid.contains("第一句"));
    assert!(!kid.contains("The compacted part of the conversation"), "它的对话里没有压缩过的一段");
}

/// 三种接口、带图、压缩过、关了一件工具、改了系统提示：到发起它的那条回答为止一个字节不差；它的下一次、单独重开以后的一次，都接着它头一次的。
#[test]
fn every_shape_of_request_is_the_same_up_to_the_fork() {
    for api in 0..3 {
        for shape in 0..8u32 {
            let fake = model(api);
            let vision = shape & 1 != 0;
            let mut r = rig(&format!("fork-b-{api}-{shape}"), &fake, vision);
            super::compact::keep_nothing();
            r.by(&fake, api);
            if shape & 4 != 0 {
                r.core.conf.preset = super::super::preset::find("我的", "[presets.我的]\nunlisted = \"on\"\nfeatures.view = false\nfeatures.env-time = false\nfeatures.schedule_wakeup = false\n").unwrap();
            }
            r.script("里.sh", "echo 里面");
            r.script("分.sh", "tool agent --fork 跑：里.sh。");
            let s = r.chat("说：第一句");
            r.talk(s, "跑：里.sh。");
            if shape & 2 != 0 {
                assert!(r.compact(s));
                r.settle(s);
            }
            let path = r.dir.join("图😀.png");
            std::fs::write(&path, crate::testkit::png(3, 2, 60)).unwrap();
            let images = format!(r#"{{"name":"图片 1","path":"{}","type":"image/png","width":3,"height":2,"size":60}}"#, path.display());
            r.core.say(s, Said { text: "说：看图[图片 1]".into(), images, ..Said::default() }, &mut r.lp);
            r.settle(s);
            r.talk(s, "跑：分.sh。");
            r.away(s);
            let id = r.sent_ids(s).remove(0);
            let all: Vec<String> = fake.bodies().iter().map(|b| talk_of(b)).collect();
            let kids: Vec<&String> = all.iter().filter(|b| b.contains("<fork>")).collect();
            let up = all.iter().filter(|b| !b.contains("<fork>") && b.contains("Started subagent")).next().unwrap();
            assert!(kids.len() == 2, "{}", kids.len());
            let n = kids[0].bytes().zip(up.bytes()).take_while(|(a, b)| a == b).count();
            // 头一处不同就在第一份占位结果的开头几个字节里。
            let f = kids[0].find(FORKED).unwrap();
            assert!(f - n < 4, "{api} {shape}：{} / {}", &kids[0][kids[0].floor_char_boundary(n.saturating_sub(80))..f + 20], &up[up.floor_char_boundary(n.saturating_sub(80))..up.floor_char_boundary(n + 80)]);
            // 工具表、参数、编号（anthropic 的在前面，已经比过了）。
            let messages = |b: &str| { let v = json::root(b).unwrap(); let k = if api == 1 { "input" } else { "messages" }; b.replace(v.child(k).unwrap().0, "") };
            assert_eq!(messages(kids[0]), messages(up), "{api} {shape}");
            let list = |b: &str| { let v = json::root(b).unwrap(); let t = v.child(if api == 1 { "input" } else { "messages" }).unwrap().0; t[..t.len() - 1].to_owned() };
            assert!(list(kids[1]).starts_with(&list(kids[0])), "{api} {shape}");
            for reopen in [false, true] {
                if reopen { r.restart(); }
                let k = r.core.load_session(&id, &mut r.lp).unwrap();
                r.spin(|core, _| !core.loading(k));
                let was = list(&talk_of(&fake.bodies().into_iter().rfind(|b| b.contains("<fork>")).unwrap()));
                r.talk(k, "说：接着😀");
                let now = talk_of(&fake.bodies().pop().unwrap());
                assert!(list(&now).starts_with(&was), "{api} {shape} {reopen}\n{was}\n\n{now}");
                assert_eq!(messages(&now), messages(up), "{api} {shape} {reopen}");
            }
        }
    }
}

/// 等落盘的时候命令被停掉：不留下空的会话目录。
#[test]
fn a_command_stopped_while_the_disk_is_busy_leaves_nothing_behind() {
    let fake = model(0);
    let mut r = rig("fork-stop", &fake, false);
    r.by(&fake, 0);
    r.script("分.sh", "touch 起了; tool agent --fork 说：看一眼😀");
    let s = r.chat("说：第一句");
    opt::DONE_WAIT_MS.set(5000);
    let stuck = disk::tests::stall();
    let Core { sessions, pen, .. } = &mut r.core;
    sessions[0].log.append(pen, &mut meter(), &mut |o| log::whole(o, r#"{"k":"note","said":{"key":"还没写进去😀""#)).unwrap();
    r.core.say(s, Said { text: ". ./分.sh".into(), bang: true, ..Said::default() }, &mut r.lp);
    let (root, up) = (r.core.conf.data.join("sessions"), r.dir.join("work/起了"));
    r.spin(|_, _| up.exists());
    let until = fmt::mono_ms() + 60;
    r.lp.timer(60, TICK);
    r.spin(|_, _| fmt::mono_ms() >= until);
    r.core.cancel(s, &mut r.lp);
    drop(stuck);
    r.settle(s);
    let left: Vec<_> = std::fs::read_dir(&root).unwrap().map(|e| { let p = e.unwrap().path(); (p.file_name().unwrap().to_owned(), std::fs::read_dir(&p).unwrap().map(|x| x.unwrap().file_name()).collect::<Vec<_>>()) }).collect();
    assert_eq!(left.len(), 1);
}
