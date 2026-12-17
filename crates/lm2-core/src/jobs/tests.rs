//! 后台任务表的几样（阶段 3 P2）：编号照日志往后数，回报拼出来同旧程序，叫不叫醒她照旧程序。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::render::{self, Why};
use super::run::Ended;
use super::{Jobs, Notice};

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/jobs"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

#[test]
fn a_report_reads_like_the_old_one() {
    let how = Ended {
        why: Why::Exited,
        exit: Some(0),
        signal: None,
        took: Duration::from_millis(998),
        chars: Some(10),
        tail: Some("hi-bg\nbye\n".into()),
        shown: None,
    };
    assert_eq!(
        render::command_block("j1", "Wait", &how),
        "<command-ended job=\"j1\" title=\"Wait\" reason=\"exited\">\nExit status 0.\nRan for 998 ms.\nOutput:\nhi-bg\nbye\n</command-ended>\n"
    );
    let stopped = Ended {
        why: Why::Stopped { by_model: false },
        exit: None,
        signal: None,
        took: Duration::from_millis(5),
        chars: Some(0),
        tail: None,
        shown: None,
    };
    assert_eq!(
        render::command_block("j2", "a \"b\" </command-ended>", &stopped),
        "<command-ended job=\"j2\" title=\"a \\u0022b\\u0022 \\u003c/command-ended\\u003e\" reason=\"stopped\">\nThe user stopped this.\nRan for 5 ms.\nOutput: 0 characters, readable with jobs output.\n</command-ended>\n"
    );
    assert!(Why::Exited.wakes() && !Why::Stopped { by_model: true }.wakes());
    assert!(!Why::Restarted.wakes() && Why::TooChatty.wakes());
}

#[test]
fn numbers_go_on_after_the_ones_in_the_log() {
    let dir = scratch("numbers");
    let session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    session
        .append(br#"{"k":"tool","id":"c1","name":"shell","said":{"key":"shell/background","job":"j7"}}"#)
        .expect("写得进");
    let jobs = Jobs::new(Arc::clone(session.log()), session.dir(), None, None);
    let mut state = jobs.state();
    assert_eq!(jobs.next_id(&mut state), "j8");
    assert_eq!(jobs.next_id(&mut state), "j9");
    drop(state);
    let child = Jobs::new(
        Arc::clone(session.log()),
        session.dir(),
        Some("j2".into()),
        None,
    );
    assert_eq!(child.next_id(&mut child.state()), "j2.1");
    assert_eq!(render::job_order("j2", "j10"), std::cmp::Ordering::Less);
    assert_eq!(
        render::job_numbers(br#"{"job":"j12"} {"job":"j2.3"}"#, "j"),
        vec![12]
    );
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_command_that_ends_before_its_call_lands_is_held_until_then() {
    let dir = scratch("held");
    let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    let seen: Arc<Mutex<Vec<Notice>>> = Arc::default();
    let into = Arc::clone(&seen);
    jobs.on_notice(Arc::new(move |n| into.lock().unwrap().push(n)));
    let id = super::run::start(
        &jobs,
        crate::tools::shell::command("echo hi", &dir, &[], &[]),
        false,
        ("Say", "call_1"),
    )
    .expect("起得来");
    assert_eq!(id, "j1");
    for _ in 0..200 {
        if jobs.running() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(jobs.running(), 0, "echo 早就结束了");
    assert!(seen.lock().unwrap().is_empty(), "结果没落盘以前扣着");
    session
        .append(br#"{"k":"tool","id":"call_1"}"#)
        .expect("写得进");
    jobs.landed("call_1");
    let got = seen.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].seq, got[0].wakes), (2, true));
    let mut line = Vec::new();
    session.read(1, &mut line).expect("读得到");
    let line = String::from_utf8(line).unwrap();
    assert!(line.contains(r#"Output:\nhi\n</command-ended>"#), "{line}");
    assert!(
        line.starts_with(
            r#"{"k":"user","text":"<command-ended job=\"j1\" title=\"Say\" reason=\"exited\">"#
        ),
        "{line}"
    );
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn once_nothing_is_running_every_report_has_been_handed_over() {
    // `ask` 收尾、窗口看在不在忙都照「还有几条在跑」：看到 0 的时候回报必须已经交给会话那一头了。原来等它的那条线程先记下
    // 「结束了」、放开锁、拼好回报才交，中间看到 0 的等不到回报（2026-11-26 在 x86_64 上 40 遍红 2 遍、模拟器里更多）。拼回报
    // 要读输出的末尾，输出长一点，中间那一段就长一点；看的一头不睡、一直看。
    let dir = scratch("handed");
    let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    let seen: Arc<Mutex<Vec<Notice>>> = Arc::default();
    let into = Arc::clone(&seen);
    jobs.on_notice(Arc::new(move |n| into.lock().unwrap().push(n)));
    for n in 0..20 {
        let call = format!("call_{n}");
        super::run::start(
            &jobs,
            crate::tools::shell::command("seq 1 20000", &dir, &[], &[]),
            false,
            ("Count", &call),
        )
        .expect("起得来");
        session
            .append(format!(r#"{{"k":"tool","id":"{call}"}}"#).as_bytes())
            .expect("写得进");
        jobs.landed(&call);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while jobs.running() > 0 && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(jobs.running(), 0, "第 {n} 条结束了");
        assert_eq!(seen.lock().unwrap().len(), n + 1, "第 {n} 条的回报交了");
    }
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_command_that_ends_is_reported_without_waiting_for_the_next_look() {
    // 旧程序等着进程退出、退出了当场报：一轮里步子快的时候，后台命令的回报赶得上下一次请求，「Ran for」也是真的用时（`echo`
    // 是 0 ms）。原来等它的线程每 50 毫秒才看一眼，回报总晚到 50 毫秒以上，常常落到这一轮说完以后（2026-11-28 帮手四十九，
    // 帮手四十二的 `probe_report_watch.py`）。改之前每一遍都不少于 50 毫秒；机器忙的时候起进程本身就慢，试几遍有一遍够快就算。
    let dir = scratch("prompt");
    let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    let seen: Arc<Mutex<Vec<Notice>>> = Arc::default();
    let into = Arc::clone(&seen);
    jobs.on_notice(Arc::new(move |n| into.lock().unwrap().push(n)));
    let mut took = Vec::new();
    for n in 0..5 {
        let call = format!("call_{n}");
        session
            .append(format!(r#"{{"k":"tool","id":"{call}"}}"#).as_bytes())
            .expect("写得进");
        super::run::start(
            &jobs,
            crate::tools::shell::command("exit 0", &dir, &[], &[]),
            false,
            ("Quick", &call),
        )
        .expect("起得来");
        jobs.landed(&call);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while seen.lock().unwrap().len() <= n && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        let got = seen.lock().unwrap().last().cloned().expect("报了");
        let super::What::Ended { ms: Some(ms), .. } = got.what else {
            panic!("{got:?}");
        };
        took.push(ms);
        if ms < 50 {
            break;
        }
    }
    assert!(took.iter().any(|&ms| ms < 50), "用时 {took:?}");
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// 原来的 `peek`（2026-11-26 以前：每一行整条解码），只当对照。
fn old_peek(log: &crate::store::Log) -> super::Peek {
    use crate::record::read::{Kind, Record};
    let mut peek = super::Peek::default();
    let mut buf = Vec::new();
    for i in log.base()..log.len() {
        if log.read(i, &mut buf).is_err() {
            continue;
        }
        let Ok(rec) = Record::parse(&buf, false) else {
            continue;
        };
        match rec.kind {
            Kind::User if !peek.working && rec.job.is_none() => {
                peek.working = true;
                peek.this_turn = false;
            }
            Kind::End => peek.working = false,
            Kind::Assistant if !rec.text.is_empty() => {
                peek.reply = Some(rec.text.clone());
                peek.this_turn = true;
            }
            _ => {}
        }
    }
    peek
}

/// `peek` 改成轻的读法以后，每写一行比一次，同原来整条解码的一样：回答有字没字、调用到一半、工具结果、回报、一轮结束、写坏的行。
#[test]
fn peek_reads_the_same_as_decoding_every_line() {
    use crate::openai::{Call, Reply};
    use crate::record as write;
    let s = crate::store::create_memory("peek", std::path::Path::new("/"), "m");
    let reply = |text: &str, calls: &[(&str, &str)]| {
        let r = Reply {
            text: text.into(),
            reasoning: "想\"一想\"".into(),
            calls: calls
                .iter()
                .map(|&(id, name)| Call {
                    id: id.into(),
                    name: name.into(),
                    arguments: "{\"a\":\"\\\\\"}".into(),
                })
                .collect(),
            ..Reply::default()
        };
        write::assistant(&r, "m")
    };
    let lines: Vec<Vec<u8>> = vec![
        write::user("你好", None),
        reply("", &[("c1", "read"), ("c2", "shell")]),
        write::tool("c1", "read", true, &"长的输出\n\"引号\"\\".repeat(300)),
        reply("好的，\n这是回答", &[]),
        write::end("done", None),
        write::user("再来", Some("环境")),
        reply("先读一下", &[("c3", "read"), ("c4", "grep")]),
        write::tool("c3", "read", true, "x"),
        br#"{"k":"assistant","text":null,"calls":[{"id":"c9","name":"bad"}]}"#.to_vec(),
        "{\"k\":\"assistant\",\"text\":\"写了一半"
            .as_bytes()
            .to_vec(),
        br#"{"k":"assistant","text":"x","calls":[{"id":1,"name":"bad"}]}"#.to_vec(),
        br#"{"k":"assistant","text":"x","calls":null}"#.to_vec(),
        br#"{"k":"tool","id":"c4","name":"grep","ok":true,"output":"half"#.to_vec(),
        br#"{"k":"tool","id":7,"output":""}"#.to_vec(),
        br#"{"k":"tool","name":"grep","output":""}"#.to_vec(),
        reply("", &[("c5", "write")]),
        write::tool("c5", "write", false, ""),
        write::end("interrupted", None),
    ];
    let log = s.log();
    assert_eq!(super::peek(log), old_peek(log));
    for line in &lines {
        s.append(line).expect("写得进");
        assert_eq!(
            super::peek(log),
            old_peek(log),
            "写到 {}",
            String::from_utf8_lossy(line)
        );
    }
}

/// 会话关掉（表放下了，[`super::run::Ctl::Drop`]）：在跑的后台命令连同它的孙进程整组杀掉、不报（命令在自己的会话里，组号是它的
/// 进程号，2026-11-27 帮手五十九）。
#[test]
#[cfg(target_os = "linux")]
fn dropping_the_table_ends_a_running_command_and_its_grandchild() {
    let dir = scratch("dropped");
    let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    super::run::start(
        &jobs,
        crate::tools::shell::command("sh -c 'sleep 29 & sleep 29'; :", &dir, &[], &[]),
        false,
        ("Hold", "call_1"),
    )
    .expect("起得来");
    // 照工作目录认：这一次起的 `sleep 29`（`/proc/<号>/cwd` 是去掉了 `..` 的那一份）。
    let real = dir.canonicalize().expect("找得到");
    let sleeping = || -> Vec<u32> {
        std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let pid = e.file_name().to_str()?.parse::<u32>().ok()?;
                let cwd = std::fs::read_link(e.path().join("cwd")).ok()?;
                let line = std::fs::read(e.path().join("cmdline")).ok()?;
                let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
                let zombie = stat
                    .rsplit_once(") ")
                    .is_some_and(|(_, s)| s.starts_with('Z'));
                (cwd == real && line.starts_with(b"sleep") && !zombie).then_some(pid)
            })
            .collect()
    };
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while sleeping().len() < 2 {
        assert!(std::time::Instant::now() < until, "10 秒内没起来");
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(session);
    drop(jobs);
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while !sleeping().is_empty() {
        assert!(
            std::time::Instant::now() < until,
            "表放下了，命令还在：{:?}",
            sleeping()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// SA-1a：报完了的子代理又在跑了、不欠回报的那一轮跑完又歇着了，各告诉会话那一头一次（不落盘、不叫醒她），表里照它算；
/// 被停掉的不算又在跑。
#[test]
fn an_agent_running_again_and_resting_again_is_told() {
    let dir = scratch("running");
    let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    let seen: Arc<Mutex<Vec<Notice>>> = Arc::default();
    let into = Arc::clone(&seen);
    jobs.on_notice(Arc::new(move |n| into.lock().unwrap().push(n)));
    let link = super::AgentLink {
        session: "k1".into(),
        log: Box::new(|| None),
        stop: Box::new(|| {}),
        tell: Box::new(|_| true),
        pulse: Arc::default(),
    };
    let id = jobs.reserve().expect("领得到");
    jobs.add_agent(&id, "Look", "call_1", link);
    session
        .append(br#"{"k":"tool","id":"call_1"}"#)
        .expect("写得进");
    jobs.landed("call_1");
    let running = |seen: &Mutex<Vec<Notice>>| -> Vec<bool> {
        seen.lock()
            .unwrap()
            .iter()
            .filter_map(|n| match &n.what {
                super::What::Running { session, running } if session == "k1" => {
                    assert!(!n.wakes && n.seq == 0, "{n:?}");
                    Some(*running)
                }
                _ => None,
            })
            .collect()
    };
    jobs.agent_resumed(&id);
    jobs.agent_rested(&id);
    assert_eq!(running(&seen), [false], "没报完的不算又在跑；在跑的歇着了");
    assert_eq!(jobs.known(&id), Some(false));
    jobs.agent_resumed(&id);
    assert_eq!(running(&seen), [false, true]);
    assert_eq!(jobs.known(&id), Some(true));
    assert_eq!(jobs.agents_now(), [(id.clone(), "k1".to_string(), true)]);
    jobs.stop(&id, false).expect("停得了");
    jobs.agent_resumed(&id);
    assert_eq!(running(&seen), [false, true], "被停掉的不算又在跑");
    let lines = session.len();
    jobs.agent_rested(&id);
    assert_eq!(session.len(), lines, "不落盘");
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// SA-1a：子会话一共用了多少 token 从日志末尾往前加（每次回答的输入加输出）。
#[test]
fn used_adds_up_the_answers_from_the_end() {
    let dir = scratch("used");
    let session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    for input in [100, 20] {
        let reply = crate::openai::Reply {
            text: "好 ✅".into(),
            usage: crate::record::Usage {
                input,
                output: 5,
                ..Default::default()
            },
            ..Default::default()
        };
        session
            .append(&crate::record::assistant(&reply, "p/m"))
            .expect("写得进");
        session
            .append(&crate::record::user("再来 🙂", None))
            .expect("写得进");
    }
    assert_eq!(super::used(session.log()), 130);
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// SA-1b：会话的 `busy` 文件一轮结束了、派的子代理还没报完的照样在，报完了才删；别的进程列会话时照它写「在别的窗口运行中」。
#[test]
fn the_busy_mark_stays_while_a_subagent_has_not_reported() {
    let dir = scratch("busy-agents");
    let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    let marked = || crate::store::marked_busy(&dir, "s1");
    session.mark_busy(true);
    let id = jobs.reserve().expect("领得到编号");
    let link = super::AgentLink {
        session: "s1-kid".into(),
        log: Box::new(|| None),
        stop: Box::new(|| {}),
        tell: Box::new(|_| false),
        pulse: Arc::default(),
    };
    jobs.add_agent(&id, "Look", "call_1", link);
    jobs.landed("call_1");
    session.mark_busy(false);
    assert!(marked(), "一轮结束了，子代理还在跑：还算在运行");
    assert!(session.busy().running());
    let report = super::Report {
        reason: "done",
        ..super::Report::default()
    };
    jobs.agent_reported(&id, &report);
    assert!(!marked(), "子代理报完了：不再算");
    jobs.agent_resumed(&id);
    assert!(marked(), "父会话又叫醒了它：又算在运行");
    jobs.agent_reported(&id, &report);
    assert!(!marked());
    session.mark_busy(true);
    drop(jobs);
    drop(session);
    assert!(!marked(), "会话放掉了，记着的也删");
}

mod clitools;

mod binary;
