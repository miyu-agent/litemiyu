//! `tool agent`（CT-1c，CT-9f2 改）：经真套接字问，派出去就答原生 `subagent` 的那一句（带任务号），命令随即结束；子代理报回来时
//! 照原生派的那条路作为一句别处来的话写进日志、叫醒会话；派它的内层调用落盘以前到的先扣下；命令那一头不在了不碍子代理；几个
//! 同时派的各自报回来。

use std::collections::HashMap;
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::agents::{NotSpawned, Order, Spawn, Spawned};
use crate::door::{TOKEN, wire};
use crate::jobs::{AgentLink, Jobs, Notice, Report};
use crate::setup::{Model, Paths};
use crate::store::{self, Session};
use crate::turn::Conn;

/// 假的派子代理的一头：照真的那样在父会话的任务表上登记（编号、标题、派它的调用），停它时记一笔。
struct Agents {
    jobs: Arc<Jobs>,
    /// 每个子代理（编号）被停了几次。
    stops: Arc<Mutex<HashMap<String, usize>>>,
    spawned: AtomicUsize,
    /// 登记完当场就报回来（派它的内层调用还没落盘）。
    instant: Option<&'static str>,
}

impl Spawn for Agents {
    fn spawn(&self, order: &Order<'_>, call: &str) -> Result<Spawned, NotSpawned> {
        let job = self.jobs.reserve().ok_or(NotSpawned::Failed)?;
        let stops = Arc::clone(&self.stops);
        let id = job.clone();
        let link = AgentLink {
            session: format!("child-{job}"),
            log: Box::new(|| None),
            stop: Box::new(move || *stops.lock().unwrap().entry(id.clone()).or_default() += 1),
            tell: Box::new(|_| true),
            pulse: Arc::default(),
        };
        self.jobs.add_agent(&job, order.description, call, link);
        if let Some(text) = self.instant {
            self.jobs.agent_reported(&job, &report(text));
        }
        self.spawned.fetch_add(1, Ordering::SeqCst);
        Ok(Spawned {
            session: format!("child-{job}"),
            job,
        })
    }

    fn forked(&self) -> bool {
        false
    }
}

struct Side {
    s: Session,
    conn: Conn,
    work: PathBuf,
    jobs: Arc<Jobs>,
    agents: Arc<Agents>,
    notices: Arc<Mutex<Vec<Notice>>>,
}

fn side(name: &str, spawns: bool, instant: Option<&'static str>) -> Side {
    let root = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/inner-agent-9f2"
    ))
    .join(format!("{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::under(&root);
    std::fs::create_dir_all(&paths.config).expect("建得了");
    let work = root.join("工作");
    std::fs::create_dir_all(&work).expect("建得了");
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let mut s = store::create(&paths.data.join("sessions"), "s1", &work, "p/m").expect("建得了");
    let jobs = s.attach_jobs(None);
    let notices: Arc<Mutex<Vec<Notice>>> = Arc::default();
    let into = Arc::clone(&notices);
    jobs.on_notice(Arc::new(move |n| into.lock().unwrap().push(n)));
    let agents = Arc::new(Agents {
        jobs: Arc::clone(&jobs),
        stops: Arc::default(),
        spawned: AtomicUsize::new(0),
        instant,
    });
    if spawns {
        s.set_agents(Arc::clone(&agents) as Arc<dyn Spawn>);
    }
    s.open_door(Arc::new(|| {}));
    Side {
        s,
        conn,
        work,
        jobs,
        agents,
        notices,
    }
}

/// 命令那一头：连上、问 `agent`；`hang_up` 的问完就断开（命令被杀了），不等答。
fn ask_agent(
    side: &Side,
    parent: &str,
    args: &str,
    hang_up: bool,
) -> JoinHandle<Option<(wire::Status, String)>> {
    let door = side.s.door().expect("开着");
    let path = door.path().to_path_buf();
    let token = door
        .vars(parent)
        .into_iter()
        .find(|(k, _)| *k == TOKEN)
        .expect("有")
        .1;
    let args = args.to_owned();
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut stream = UnixStream::connect(path).expect("连得上");
            wire::write_request(&mut stream, &token, wire::Op::Agent, "agent", &args)
                .expect("写得进");
            if hang_up {
                std::thread::sleep(Duration::from_millis(300));
                return None;
            }
            Some(wire::read_answer(&mut BufReader::new(&stream)).expect("读得到答"))
        })
        .expect("起得了线程")
}

/// 会话线程轮着办，直到 `until` 成真（最多 10 秒）。
fn serve_until(side: &mut Side, until: &dyn Fn(&Side) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !until(side) {
        assert!(Instant::now() < deadline, "等不到");
        let work = side.work.clone();
        super::serve(&mut side.s, &side.conn, &work, &|| false, &mut |_| {});
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn spawned(n: usize) -> impl Fn(&Side) -> bool {
    move |side: &Side| side.agents.spawned.load(Ordering::SeqCst) >= n
}

/// 日志里每一行的原文。
fn lines(s: &Session) -> Vec<String> {
    let mut buf = Vec::new();
    (0..s.len())
        .map(|i| {
            s.read(i, &mut buf).expect("读得了");
            String::from_utf8(buf.clone()).expect("UTF-8")
        })
        .collect()
}

fn report(text: &str) -> Report {
    Report {
        reason: "done",
        text: text.to_owned(),
        ..Report::default()
    }
}

/// 等命令那一头拿到答（最多 10 秒：答不来的报，不挂住）。
fn join(h: JoinHandle<Option<(wire::Status, String)>>) -> (wire::Status, String) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !h.is_finished() {
        assert!(Instant::now() < deadline, "命令那一头等不到答");
        std::thread::sleep(Duration::from_millis(10));
    }
    h.join().expect("没崩").expect("等了答")
}

/// 原生 `subagent` 派出去时交给模型的那一句（`agent/started.txt`）。
fn started(job: &str, title: &str) -> String {
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/software/basesystem/agent/started.txt"
    ))
    .replace("{job}", job)
    .replace("{title}", title)
}

/// 日志里照原生的路交进来的那一条回报（`k` 是 `user`、叫醒、不带 `quiet`），交回它在第几行。
fn native_report(side: &Side, job: &str) -> usize {
    let log = lines(&side.s);
    let at = log
        .iter()
        .position(|l| l.contains(&format!(r#""job":"{job}","report":"#)))
        .unwrap_or_else(|| panic!("{job} 没报回来：{log:#?}"));
    let line = &log[at];
    assert!(line.starts_with(r#"{"k":"user","text":"#), "{line}");
    assert!(!line.contains(r#""quiet""#), "{line}");
    at
}

#[test]
fn the_command_returns_at_once_and_the_report_arrives_as_a_message() {
    let mut side = side("at-once", true, None);
    let args = r#"{"description":"画鹈鹕","prompt":"画一只鹈鹕 \"SVG\"\r\n尾😀"}"#;
    let client = ask_agent(&side, "c1", args, false);
    let finished = |_: &Side| client.is_finished();
    serve_until(&mut side, &finished);
    // 派出去就答：子代理还没报，命令已经拿到原生的那一句。
    let (status, body) = join(client);
    assert_eq!(status, wire::Status::Ok);
    let job = side.jobs.list()[0].job.clone();
    assert_eq!(body, started(&job, "画鹈鹕"));
    assert_eq!(side.jobs.agents_running(), 1, "还在跑");
    let inner = lines(&side.s).pop().expect("有");
    assert!(
        inner.starts_with(r#"{"k":"inner","parent":"c1","id":"c1.i1","name":"subagent""#),
        "{inner}"
    );
    let text = "鹈鹕画好了：\n<svg/>\r\n结尾😀";
    // 子代理从别的线程报回来（同真的：子会话的线程）。
    let jobs = Arc::clone(&side.jobs);
    let reporting = job.clone();
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || jobs.agent_reported(&reporting, &report(text)))
        .expect("起得了线程")
        .join()
        .expect("没崩");
    let at = native_report(&side, &job);
    let log = lines(&side.s);
    let block = crate::jobs::agent_block(&job, "画鹈鹕", &report(text));
    let mut want = Vec::new();
    lm2_json::Writer::new(&mut want)
        .string(&block)
        .expect("写得进");
    let want = String::from_utf8(want).expect("UTF-8");
    assert!(
        log[at].starts_with(&format!(r#"{{"k":"user","text":{want},"#)),
        "{}",
        log[at]
    );
    let notices = side.notices.lock().unwrap();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].wakes, "叫醒会话");
    assert!(side.agents.stops.lock().unwrap().is_empty(), "没停过");
}

#[test]
fn a_report_before_the_call_lands_is_written_after_it() {
    let mut side = side("early", true, Some("马上做完了😀"));
    let client = ask_agent(&side, "c1", r#"{"prompt":"快","description":"快"}"#, false);
    let finished = |_: &Side| client.is_finished();
    serve_until(&mut side, &finished);
    let (status, _) = join(client);
    assert_eq!(status, wire::Status::Ok);
    let job = side.jobs.list()[0].job.clone();
    let log = lines(&side.s);
    let inner = log
        .iter()
        .position(|l| l.starts_with(r#"{"k":"inner","#))
        .expect("有内层那一条");
    assert!(native_report(&side, &job) > inner, "{log:#?}");
    assert!(side.notices.lock().unwrap().iter().any(|n| n.wakes));
}

#[test]
fn three_agents_at_once_each_report_on_their_own() {
    let mut side = side("three", true, None);
    let clients: Vec<_> = (1..=3)
        .map(|n| {
            ask_agent(
                &side,
                &format!("c{n}"),
                &format!(r#"{{"prompt":"第{n}件","description":"件{n}"}}"#),
                false,
            )
        })
        .collect();
    serve_until(&mut side, &spawned(3));
    let mut jobs = Vec::new();
    for client in clients {
        let (status, body) = join(client);
        assert_eq!(status, wire::Status::Ok);
        assert!(body.starts_with("Started subagent "), "{body}");
        jobs.push(body);
    }
    // 倒着报回来：各自一条，各自叫醒。
    let listed = side.jobs.list();
    for n in (1..=3).rev() {
        let job = listed
            .iter()
            .find(|l| l.title == format!("件{n}"))
            .map(|l| l.job.clone())
            .expect("派了");
        assert!(jobs.contains(&started(&job, &format!("件{n}"))), "{jobs:?}");
        side.jobs
            .agent_reported(&job, &report(&format!("第{n}件的报告")));
        let at = native_report(&side, &job);
        let line = &lines(&side.s)[at];
        assert!(line.contains(&format!("第{n}件的报告")), "{line}");
    }
    let notices = side.notices.lock().unwrap();
    assert_eq!(notices.iter().filter(|n| n.wakes).count(), 3);
}

#[test]
fn a_hung_up_command_leaves_the_agent_running_until_jobs_stops_it() {
    let mut side = side("gone", true, None);
    let client = ask_agent(
        &side,
        "c1",
        r#"{"prompt":"一直做","description":"长"}"#,
        true,
    );
    serve_until(&mut side, &spawned(1));
    client.join().expect("没崩");
    let job = side.jobs.list()[0].job.clone();
    // 命令那一头断开了：子代理照跑，不停。
    std::thread::sleep(Duration::from_millis(400));
    let work = side.work.clone();
    super::serve(&mut side.s, &side.conn, &work, &|| false, &mut |_| {});
    assert!(side.agents.stops.lock().unwrap().is_empty(), "没停");
    assert_eq!(side.jobs.agents_running(), 1);
    // 停它用 `jobs stop`。
    side.jobs.stop(&job, true).expect("停得了");
    assert_eq!(side.agents.stops.lock().unwrap()[&job], 1);
    assert_eq!(side.jobs.agents_running(), 0);
}

#[test]
fn an_agent_that_cannot_start_answers_at_once() {
    let mut side = side("unstarted", false, None);
    let client = ask_agent(
        &side,
        "c1",
        r#"{"prompt":"做事","description":"事"}"#,
        false,
    );
    let finished = |_: &Side| client.is_finished();
    serve_until(&mut side, &finished);
    let (status, body) = join(client);
    assert_eq!(status, wire::Status::Failed);
    let want = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/software/basesystem/agent/not-started.txt"
    ));
    assert!(body.starts_with(want.trim_end_matches('\n')), "{body}");
}
