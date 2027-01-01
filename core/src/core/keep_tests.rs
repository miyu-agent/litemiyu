//! 连接留着给下一次请求用：什么时候留、留多久、对面先关了怎么办。
use super::retry::{retries, turn};
use super::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

fn conns(fake: &Fake) -> usize {
    fake.conns.load(std::sync::atomic::Ordering::Relaxed)
}

/// 说完一次话，等留着的连接关掉（到点了、对面关了）。
fn let_go(r: &mut Rig, s: SessionId) {
    let t0 = fmt::mono_ms();
    r.spin(|core, _| core.sessions[s.0 as usize].kept.is_none() || fmt::mono_ms() - t0 > 50_000);
    assert!(r.core.sessions[s.0 as usize].kept.is_none());
}

/// 发不了的请求，哪一处忘了先看，拼的时候也挡得住：没有密钥、没有模型、没有地址。
#[test]
fn a_request_that_lacks_something_cannot_be_put_together() {
    let fake = serve(|_, _| Canned::whole(text_reply("不该问到这里")));
    let r = rig("keep-lack", &fake, false);
    let (whole, mut io) = (&r.core.conf.route, vec![0; 4096]);
    let to = |url: String, model: &str| Route::to(url, model, "", "");
    let mut locked = to(fake.url(), "m");
    locked.locked = true;
    for (route, why) in [(locked, "no valid key"), (to(fake.url(), ""), "no model is set"), (to(String::new(), "m"), "the model must be")] {
        assert!(dial(&route, "S", 9, (0, 0), None, Default::default(), &mut io).err().is_some_and(|(said, fatal)| said.starts_with(why) && fatal), "{why}");
    }
    assert_eq!(conns(&fake), 0, "连都没有连");
    assert!(dial(whole, "S", 9, (0, 0), None, Default::default(), &mut io).is_ok());
}

#[test]
fn a_turn_with_tools_and_the_next_one_share_a_connection() {
    let fake = serve(|_, n| Canned::whole(if n % 2 == 0 { call_reply(&[("c1", "shell", &shell_args("echo 好", ""))]) } else { text_reply("说完了😀") }));
    let mut r = rig("s-keep", &fake, false);
    let (a, b) = (r.new_session(), r.new_session());
    turn(&mut r, a, "一");
    turn(&mut r, a, "二");
    assert_eq!((fake.bodies().len(), conns(&fake)), (4, 1));
    // 别的会话用自己的。
    turn(&mut r, b, "三");
    assert_eq!((fake.bodies().len(), conns(&fake)), (6, 2));
    // 配置里的地址换了，不再用它。
    r.core.conf.route_mut().url = fake.url().replace("127.0.0.1", "localhost");
    turn(&mut r, a, "四");
    assert_eq!((fake.bodies().len(), conns(&fake)), (8, 3));
    assert!(fake.requests.lock().unwrap().iter().all(|q| !String::from_utf8_lossy(q).contains("Connection:")));
}

/// 0 是说完就关，并且先告诉对面；别的数是空了这么多秒才关，中间又用过的从头数。
#[test]
fn a_connection_is_kept_for_as_long_as_the_config_says() {
    let came = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let at = came.clone();
    let fake = serve(move |_, _| {
        at.lock().unwrap().push(fmt::mono_ms());
        Canned::whole(text_reply("好，结尾是中文"))
    });
    let mut r = rig("s-keep-long", &fake, false);
    let s = r.new_session();
    opt::KEEP_S.set(0);
    turn(&mut r, s, "一");
    turn(&mut r, s, "二");
    assert!(r.core.sessions[0].kept.is_none());
    assert_eq!(conns(&fake), 2);
    assert!(fake.requests.lock().unwrap().iter().all(|q| String::from_utf8_lossy(q).contains("\r\nConnection: close\r\n")));
    opt::KEEP_S.set(1);
    turn(&mut r, s, "三");
    let_go(&mut r, s);
    // 从收到那一次请求算起：测试自己晚一点才来看也不要紧。
    assert!(fmt::mono_ms() - came.lock().unwrap()[2] >= 999);
    turn(&mut r, s, "四");
    assert_eq!(conns(&fake), 4);
    assert!(retries(&r.seen).is_empty(), "{:?}", r.seen);
}

/// 出错的、打断的都不留。
#[test]
fn a_connection_that_did_not_end_well_is_not_kept() {
    let fake = serve(|_, n| match n {
        0 => Canned::whole("HTTP/1.1 400 X\r\nContent-Length: 6\r\n\r\n不行".into()),
        1 => Canned { hold: true, ..Canned::whole(cut_reply()) },
        _ => Canned::whole(text_reply("好")),
    });
    let mut r = rig("s-keep-not", &fake, false);
    let s = r.new_session();
    turn(&mut r, s, "一");
    assert!(r.core.sessions[0].kept.is_none());
    r.core.prompt(s, "二", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("说到一半😀")));
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert!(r.core.sessions[0].kept.is_none());
    turn(&mut r, s, "三");
    assert_eq!(conns(&fake), 3);
}

fn cut_reply() -> Vec<u8> {
    let whole = sse(&[HALF_TEXT]);
    whole[..whole.len() - b"0\r\n\r\n".len()].to_vec()
}

fn ask(s: &mut TcpStream) -> Vec<u8> {
    let (mut got, mut buf) = (Vec::new(), [0; 4096]);
    loop {
        if let Some(at) = fmt::find(&got, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&got[..at]).into_owned();
            let len: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
            if got.len() == at + 4 + len {
                return got;
            }
        }
        let n = s.read(&mut buf).unwrap();
        assert!(n > 0, "没有说完就关了");
        got.extend_from_slice(&buf[..n]);
    }
}

/// 留着的连接对面先关了：还没有发、只收了一截的，换一条再发，不算重试，也不用说；都收下了才断的，不知道办没办过，照断了的重试。
#[test]
fn a_request_lost_on_a_kept_connection_is_sent_again() {
    for (text, takes, tries) in [("第二句", 0, 0), ("很长的一句😀", 60_000, 0), ("第二句", usize::MAX, 1)] {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let fake = Fake { port: l.local_addr().unwrap().port(), ..Default::default() };
        let mut r = rig("s-keep-lost", &fake, false);
        opt::CONTEXT.set(0); // 很长的那一句比 `rig` 定的窗口长，放不下的会先压
        r.core.second_ms = 0;
        let s = r.new_session();
        let (gone, left) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut one, _) = l.accept().unwrap();
            ask(&mut one);
            one.write_all(&text_reply("头一句的回答")).unwrap();
            match takes {
                0 => {}
                usize::MAX => drop(ask(&mut one)),
                n => one.read_exact(&mut vec![0; n]).unwrap(),
            }
            drop(one);
            let _ = gone.send(());
            let (mut two, _) = l.accept().unwrap();
            let got = ask(&mut two);
            two.write_all(&text_reply("第二句的回答")).unwrap();
            got
        });
        turn(&mut r, s, "头一句");
        // 它已经关了，我们还没有回到循环里，看不见。
        if takes == 0 {
            left.recv().unwrap();
        }
        let long = if takes == 60_000 { text.repeat(1_000_000) } else { text.to_owned() };
        r.core.prompt(s, &long, &mut r.lp);
        r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
        assert_eq!(retries(&r.seen).len(), tries, "{text} {takes}：{:?}", retries(&r.seen));
        assert!(r.seen.iter().any(|l| l.contains("第二句的回答")));
        assert!(body_of(&server.join().unwrap()).contains(text));
        assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end", "user", "assistant", "end"]);
    }
}

/// 闲着的时候对面关了：我们跟着关，下一次重新连，不会先往一条死的连接上发。
#[test]
fn a_connection_closed_while_idle_is_dropped() {
    let fake = serve(|_, _| Canned::whole(with_length("好")));
    let mut r = rig("s-keep-idle", &fake, false);
    let s = r.new_session();
    turn(&mut r, s, "一");
    let_go(&mut r, s);
    turn(&mut r, s, "二");
    assert_eq!((conns(&fake), retries(&r.seen).len()), (2, 0));
}

/// 回答说完了，正文的收尾却还没有来：这条连接不能接着说，下一个请求另开一条。
#[test]
fn a_connection_whose_answer_has_not_wound_up_is_not_used() {
    let whole = text_reply("好");
    let open = whole[..whole.len() - b"0\r\n\r\n".len()].to_vec();
    let fake = serve(move |_, _| Canned { hold: true, ..Canned::whole(open.clone()) });
    let mut r = rig("s-keep-open", &fake, false);
    let s = r.new_session();
    turn(&mut r, s, "一");
    assert!(r.core.sessions[0].kept.is_some());
    turn(&mut r, s, "二");
    assert_eq!((conns(&fake), retries(&r.seen).len()), (2, 0));
}

/// 正文写明了长度的回答：假服务器说完就关。
fn with_length(text: &str) -> Vec<u8> {
    let body = format!("data: {{\"choices\":[{{\"delta\":{{\"content\":{}}},\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n", quote(text));
    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}
