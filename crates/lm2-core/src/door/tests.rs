//! 通道（[`super::Door`]）的测试：令牌、目录的权限、排队上限、会话结束、命令那一头不在了。

use std::io::BufReader;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::wire::{self, Op, Status};
use super::{BIN, Door, QUEUE_MAX, SOCK, TOKEN};

/// 测试用的环境变量：照名字取。
fn var<'a>(vars: &'a [(&'static str, String)], name: &str) -> &'a str {
    vars.iter()
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.as_str())
        .expect("有")
}

fn open() -> (Door, Arc<AtomicUsize>) {
    let woke = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&woke);
    let door = Door::open(Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    }))
    .expect("开得了");
    (door, woke)
}

/// 连上、问一次，交回连接（还没读答）。
fn ask(door: &Door, token: &str, name: &str, args: &str) -> UnixStream {
    let mut stream = UnixStream::connect(door.path()).expect("连得上");
    wire::write_request(&mut stream, token, Op::Call, name, args).expect("写得进");
    stream
}

/// 等到会话这一头收到一问。
fn take(door: &Door) -> super::Ask {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(ask) = door.take() {
            return ask;
        }
        assert!(Instant::now() < until, "等不到");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_right_token_reaches_the_session_and_the_answer_comes_back_verbatim() {
    let (door, woke) = open();
    let vars = door.vars("call_7");
    assert!(std::path::Path::new(var(&vars, BIN)).is_absolute());
    assert_eq!(var(&vars, SOCK), door.path().display().to_string());
    let args = "{\"content\":\"中文\\n\\\"引号\\\"😀\"}";
    let stream = ask(&door, var(&vars, TOKEN), "write", args);
    let got = take(&door);
    assert_eq!(
        (
            got.parent.as_str(),
            got.op,
            got.name.as_str(),
            got.args.as_str()
        ),
        ("call_7", Op::Call, "write", args)
    );
    assert!(woke.load(Ordering::SeqCst) >= 1, "交进来时叫醒会话");
    got.answer(Status::Ok, "写好了😀\n".to_owned());
    let (status, body) = wire::read_answer(&mut BufReader::new(&stream)).expect("读得到答");
    assert_eq!((status, body.as_str()), (Status::Ok, "写好了😀\n"));
}

#[test]
fn a_wrong_token_or_another_sessions_token_is_cut_off_without_an_answer() {
    let (door, _) = open();
    let (other, _) = open();
    let theirs = other.vars("x");
    for token in ["0123", var(&theirs, TOKEN)] {
        let stream = ask(&door, token, "read", "{}");
        assert!(
            wire::read_answer(&mut BufReader::new(&stream)).is_err(),
            "不答，断开"
        );
    }
    std::thread::sleep(Duration::from_millis(50));
    assert!(door.take().is_none(), "交不到会话");
}

#[test]
fn the_socket_folder_is_private_and_the_socket_goes_when_the_door_closes() {
    let (door, _) = open();
    let path = door.path().to_path_buf();
    let folder = path.parent().expect("有");
    let mode = std::fs::metadata(folder).expect("在").permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    assert!(path.exists());
    drop(door);
    assert!(!path.exists(), "关了删掉");
    assert!(UnixStream::connect(&path).is_err(), "再来的连不上");
}

#[test]
fn asks_left_waiting_when_the_session_ends_hear_that_it_ended() {
    let (door, _) = open();
    let vars = door.vars("c");
    let stream = ask(&door, var(&vars, TOKEN), "jobs", "{}");
    // 等它进了队列再关。
    let until = Instant::now() + Duration::from_secs(10);
    while door.shared.queued.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(door);
    let (status, _) = wire::read_answer(&mut BufReader::new(&stream)).expect("读得到答");
    assert_eq!(status, Status::Ended);
}

#[test]
fn past_the_queue_limit_the_answer_is_busy() {
    let (door, _) = open();
    let vars = door.vars("c");
    let token = var(&vars, TOKEN);
    let mut waiting = Vec::new();
    for _ in 0..QUEUE_MAX {
        waiting.push(ask(&door, token, "jobs", "{}"));
    }
    let until = Instant::now() + Duration::from_secs(10);
    while door.shared.queued.load(Ordering::SeqCst) < QUEUE_MAX {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let extra = ask(&door, token, "jobs", "{}");
    let (status, _) = wire::read_answer(&mut BufReader::new(&extra)).expect("读得到答");
    assert_eq!(status, Status::Busy);
    drop(waiting);
}

#[test]
fn a_client_that_goes_away_is_noticed_while_the_session_works() {
    let (door, _) = open();
    let vars = door.vars("c");
    let stream = ask(&door, var(&vars, TOKEN), "jobs", "{}");
    let got = take(&door);
    assert!(!got.gone());
    drop(stream);
    let until = Instant::now() + Duration::from_secs(10);
    while !got.gone() {
        assert!(Instant::now() < until, "看得出命令那一头不在了");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn inner_ids_follow_the_outer_call_and_never_repeat() {
    let (door, _) = open();
    assert_eq!(door.inner_id("call_1"), "call_1.i1");
    assert_eq!(door.inner_id(""), "i2");
}

/// CT-3：内层调用的编号认得出外层调用（fork 的分叉点照它找）；人用 `!` 打的命令里办的、别的写法的不认。
#[test]
fn the_outer_call_is_read_back_from_an_inner_id() {
    let (door, _) = open();
    let inner = door.inner_id("call_😀.i9");
    assert_eq!(Door::outer_of(&inner), Some("call_😀.i9"));
    assert_eq!(Door::outer_of(&door.inner_id("")), None);
    for other in ["call_1", ".i3", "call_1.i", "call_1.ix", "call_1.i3 "] {
        assert_eq!(Door::outer_of(other), None, "{other}");
    }
}
