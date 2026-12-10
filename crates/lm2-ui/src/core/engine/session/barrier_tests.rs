//! 栅栏（`Job::Barrier`）等接着开的几轮跑完才回（2026-11-27 帮手四十六）。
//!
//! shell 集成里拿着会话的进程收到「后台命令结束了」、看着没有要等的了，就过一道栅栏（`shellhook/run/step.rs` 的 `barrier`），
//! 过了还是什么都没有就停下会话退出。叫醒她的那一条已经记下、「看一眼」还在路上时，栅栏可能先进会话线程：原来办到栅栏当场回，
//! 再开那一轮，过栅栏的一头看不到它，停下会话，那一轮就不开了。这里不靠睡多久：叫醒她的那一条先记好、收件箱里只放一道栅栏，
//! 看那一轮开起来的时候栅栏回了没有。

use lm2_core::mpsc;
use lm2_core::record;
use lm2_core::setup::{Model, Paths};
use lm2_core::turn::Conn;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::super::live::{Ctx, Job};
use super::Owner;
use crate::core::{Push, Update};

/// 本机一个只回一次的假模型：读完请求，回一句话（`[DONE]` 收尾）、关连接。交回地址。
fn one_answer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑得上");
    let address = listener.local_addr().expect("有地址");
    std::thread::Builder::new()
        .spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream);
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; length];
            if reader.read_exact(&mut body).is_err() {
                return;
            }
            let reply = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"看到了\"},\"finish_reason\":null}]}\n\n\
                data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            let mut stream = reader.into_inner();
            if stream.write_all(reply.as_bytes()).is_err() {}
        })
        .expect("起得了线程");
    format!("http://{address}/v1")
}

#[test]
fn a_barrier_is_answered_after_the_turn_a_report_wakes() {
    let root = crate::settings::test_root().join("barrier-after-woken-turn");
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::under(&root);
    let model = Model {
        provider: "fake".into(),
        name: "m1".into(),
        base_url: one_answer(),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let session = lm2_core::store::create(&paths.data, "s1", &root, "fake/m1").expect("建得了");
    // 后台命令结束的那一条回报（叫醒她的）落了盘。
    session
        .append(&record::user("后台命令结束了", None))
        .expect("写得进");
    let (done, answered) = mpsc::channel();
    let answered = Arc::new(Mutex::new(answered));
    // 那一轮开起来的那一刻，栅栏回了没有。
    let early: Arc<Mutex<Option<bool>>> = Arc::default();
    let ended = Arc::new(AtomicBool::new(false));
    let deliver: crate::core::Deliver = {
        let (answered, early, ended) = (
            Arc::clone(&answered),
            Arc::clone(&early),
            Arc::clone(&ended),
        );
        Arc::new(move |update| {
            match update {
                Update::Push(Push::TurnStarted(_, Some(_))) => {
                    let replied = answered.lock().expect("锁得上").try_recv().is_ok();
                    early.lock().expect("锁得上").get_or_insert(replied);
                }
                Update::Push(Push::TurnEnded(_)) => ended.store(true, Ordering::SeqCst),
                _ => {}
            }
            true
        })
    };
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, &root));
    // 叫醒她的那一条记下了，「看一眼」还没进收件箱：收件箱里只有一道栅栏。
    ctx.shared().wakers.push(1);
    let owner = Owner::new(session, conn, Arc::clone(&ctx));
    let (jobs, inbox) = mpsc::channel();
    jobs.send(Job::Barrier(done)).expect("交得进");
    drop(jobs);
    owner.run(&inbox);
    assert_eq!(
        *early.lock().expect("锁得上"),
        Some(false),
        "叫醒她的那一轮开了，开的时候栅栏还没回"
    );
    assert!(ended.load(Ordering::SeqCst), "那一轮跑完了");
    assert!(
        answered.lock().expect("锁得上").try_recv().is_ok(),
        "跑完以后栅栏回了"
    );
    let _ = std::fs::remove_dir_all(root);
}
