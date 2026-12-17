//! 子代理的定时醒来（CT-4c）：定、改、停的回答同全屏的「到点继续」；到点那一句包成 `<scheduled-task>` 落盘、交给跑它的那一头；
//! 取消以后不再落盘、不再定。到点的时刻在测试里直接换成现在（不等 60 秒的下限）。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Port, Timer};
use crate::mpsc;
use crate::schedule::{Answer, Ask, Refused, Wakeups};

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/wakeup"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

/// 一个子会话的日志、它的定时器，到点交来的行号从 `fired` 收。
fn timer(
    name: &str,
) -> (
    std::path::PathBuf,
    crate::store::Session,
    Arc<Timer>,
    mpsc::Receiver<u64>,
) {
    let dir = scratch(name);
    let session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let (tx, fired) = mpsc::channel();
    let tx = Mutex::new(tx);
    let timer = Timer::new(
        Arc::clone(session.log()),
        Box::new(move |seq| {
            let _ = tx
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .send(seq);
        }),
    );
    (dir, session, timer, fired)
}

fn wakeup(delay: u64, prompt: Option<&str>) -> Ask {
    Ask::Wakeup {
        delay,
        prompt: prompt.map(str::to_owned),
    }
}

/// 定着的那一次改成现在到点。
fn due_now(timer: &Arc<Timer>) {
    let mut state = timer.state();
    timer.arm(&mut state, crate::clock::now_ms());
}

fn line(session: &crate::store::Session, seq: u64) -> String {
    let mut buf = Vec::new();
    session
        .log()
        .read(seq as usize - 1, &mut buf)
        .expect("读得了");
    String::from_utf8(buf).expect("UTF-8")
}

#[test]
fn a_wakeup_fires_once_with_the_prompt_wrapped() {
    let (dir, session, timer, fired) = timer("fires");
    let port = Port(Arc::clone(&timer));
    assert!(matches!(
        port.schedule(wakeup(600, None)),
        Err(Refused::NoPrompt)
    ));
    assert!(matches!(port.schedule(Ask::Stop), Err(Refused::NoLoop)));
    let Ok(Answer::Woken { next_ms }) = port.schedule(wakeup(600, Some("看看 CI 过了没有😀")))
    else {
        panic!("定得了");
    };
    assert!(next_ms > crate::clock::now_ms() + 500_000, "600 秒以后");
    assert!(timer.pending());
    // 再调一次只改时刻和那句话，编号不变。
    assert!(port.schedule(wakeup(60, Some("再看一次 CI 🚀"))).is_ok());
    due_now(&timer);
    let seq = fired
        .recv_timeout(Duration::from_secs(5))
        .expect("到点交来了");
    let woke = line(&session, seq);
    assert!(
        woke.contains(r#"<scheduled-task id=\"t1\">\n再看一次 CI 🚀\n</scheduled-task>"#),
        "{woke}"
    );
    assert!(!timer.pending(), "到点继续交一次就没了");
    assert!(
        fired.recv_timeout(Duration::from_millis(300)).is_err(),
        "只交一次"
    );
    // 下一次的编号接着数。
    assert!(port.schedule(wakeup(60, Some("第二次"))).is_ok());
    due_now(&timer);
    let seq = fired.recv_timeout(Duration::from_secs(5)).expect("交来了");
    assert!(line(&session, seq).contains(r#"id=\"t2\""#));
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stop_and_cancel_keep_it_from_firing() {
    let (dir, session, timer, fired) = timer("cancel");
    let port = Port(Arc::clone(&timer));
    assert!(port.schedule(wakeup(60, Some("看看"))).is_ok());
    assert!(matches!(port.schedule(Ask::Stop), Ok(Answer::Stopped)));
    assert!(!timer.pending());
    due_now(&timer);
    assert!(
        fired.recv_timeout(Duration::from_millis(500)).is_err(),
        "停了的不交"
    );
    assert!(port.schedule(wakeup(60, Some("再看"))).is_ok());
    let lines = session.len();
    timer.cancel();
    due_now(&timer);
    assert!(
        fired.recv_timeout(Duration::from_millis(500)).is_err(),
        "取消了的不交"
    );
    assert_eq!(session.len(), lines, "取消以后不落盘");
    assert!(matches!(
        port.schedule(wakeup(60, Some("又来"))),
        Err(Refused::Unavailable)
    ));
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}
