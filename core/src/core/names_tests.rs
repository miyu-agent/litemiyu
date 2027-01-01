//! 网址里写的是名字的：解析的时候别的照常、打断和又说的话当场生效、结果对得上号、线程不会越堆越多。
use super::retry::{always, retries, turn};
use super::*;
use crate::net::dns::fake;
use crate::testkit::SPARE;

fn at(host: &str, port: u16) -> String {
    format!("http://{host}:{port}/v1")
}

/// 该办的办完以后，五十毫秒里一次都不醒。
pub(super) fn quiet(r: &mut Rig) {
    const TICK: u32 = 0xEE00_0000;
    for _ in 0..20 {
        let (at, mut events) = (r.lp.wakes, Vec::new());
        r.lp.timer(50, TICK);
        while !events.iter().any(|e: &Event| e.token == TICK) {
            events.clear();
            r.lp.wait(&mut events);
            let seen = &mut r.seen;
            events.iter().filter(|e| e.token != TICK).for_each(|&e| r.core.on_event(e, &mut r.lp, &mut |s, u| note(seen, show(s, u))));
        }
        if r.lp.wakes - at == 1 {
            return;
        }
    }
    panic!("一直在醒：{:#?}", r.seen);
}

/// 解析的线程都退了（别的测试的也算；用名字的测试不会同时跑）。
fn all_gone() {
    let t0 = fmt::mono_ms();
    while fake::live() > 0 {
        assert!(fmt::mono_ms() - t0 < 60_000, "还有 {} 条", fake::live());
    }
}

/// 一个名字有几个地址的：有一个通就不算出错，都不通才重试；停在哪个地址上都能马上停下。
#[test]
fn a_name_with_several_addresses_fails_only_when_none_of_them_answers() {
    let fake = always(text_reply("到了😀"));
    let mut r = rig("s-addrs", &fake, false);
    r.core.second_ms = 1;
    opt::RETRIES.set(3);
    let s = r.new_session();
    fake::name("second.test", &[SPARE[0], "127.0.0.1", SPARE[1]]);
    fake::name("none.test", &["255.255.255.255", SPARE[0]]);
    r.core.conf.route_mut().url = at("second.test", fake.port);
    turn(&mut r, s, "在吗，结尾是中文");
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    assert!(retries(&r.seen).is_empty() && fake.bodies().len() == 1);
    let head = String::from_utf8_lossy(&fake.requests.lock().unwrap()[0]).into_owned();
    assert!(head.contains(&format!("\r\nHost: second.test:{}\r\n", fake.port)), "{head}");
    // 都不通。
    r.seen.clear();
    r.core.conf.route_mut().url = at("none.test", fake.port);
    turn(&mut r, s, "再来");
    let why = format!("\"cannot connect to the provider: {}\"", crate::base::fsx::unreachable());
    assert_eq!(r.seen, [format!("0 retry 1/3 1 {why}"), format!("0 retry 2/3 2 {why}"), format!("0 retry 3/3 4 {why}"), format!("0 end EndTurn {why}")]);
    assert_eq!(fake.bodies().len(), 1);
    // 第二个一直在连：不醒，打断当场就停，循环里不留着它。
    let stuck = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let _held = sys::fill_queue(&stuck);
    r.seen.clear();
    r.core.conf.route_mut().url = at("second.test", stuck.local_addr().unwrap().port());
    r.core.prompt(s, "第三句", &mut r.lp);
    quiet(&mut r);
    assert!(r.core.busy(s) && r.seen.is_empty(), "{:#?}", r.seen);
    r.stops_at_once(s);
    assert_eq!(r.seen.len(), 1);
    quiet(&mut r);
    // 等的时候又说一句，也是当场重发。
    r.seen.clear();
    r.core.prompt(s, "第四句", &mut r.lp);
    quiet(&mut r);
    r.core.conf.route_mut().url = at("second.test", fake.port);
    r.core.prompt(s, "第五句，结尾是中文", &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    let bodies = fake.bodies();
    assert!(bodies.len() == 2 && bodies[1].contains("第四句") && bodies[1].contains("第五句"));
}

/// 头一个地址去不了、试到后面才连上的：下一次先试上次连上的那个，不用再把前面的等一遍。它不通了，照旧往下试；都不通的，回到系统给的先后。
#[test]
fn the_address_that_worked_last_time_is_tried_first() {
    let fake = always(text_reply("到了😀"));
    let mut r = rig("s-addrs-last", &fake, false);
    opt::KEEP_S.set(0);
    let s = r.new_session();
    fake::name("far.test", &["255.255.255.255", "127.0.0.1"]);
    fake::name("last.test", &[SPARE[0], SPARE[1], "127.0.0.1"]);
    r.core.conf.route_mut().url = at("far.test", fake.port);
    turn(&mut r, s, "头一次");
    // 前面的一个一直不回话：先试它的，这一回合到不了头。
    let stuck = std::net::TcpListener::bind((SPARE[0], fake.port)).unwrap();
    let held = sys::fill_queue(&stuck);
    r.core.conf.route_mut().url = at("last.test", fake.port);
    turn(&mut r, s, "第二次，结尾是中文");
    assert_eq!((fake.bodies().len(), r.seen.last().unwrap().as_str()), (2, "0 end EndTurn -"));
    // 换了端口，上次的不在里面：照系统给的先后。
    drop((held, stuck));
    let other = always(text_reply("另一家"));
    r.core.conf.route_mut().url = at("last.test", other.port);
    turn(&mut r, s, "第三次");
    assert!(other.bodies().len() == 1 && retries(&r.seen).is_empty());
    // 都不通的那一次，最后试的不算数。
    r.core.second_ms = 1;
    opt::RETRIES.set(1);
    fake::name("gone.test", &["255.255.255.255", SPARE[0], SPARE[1]]);
    fake::name("back.test", &["127.0.0.1", SPARE[0], SPARE[1]]);
    r.core.conf.route_mut().url = at("gone.test", other.port);
    turn(&mut r, s, "第四次");
    assert_eq!(retries(&r.seen).len(), 1);
    let stuck: Vec<_> = SPARE[..2].chunk_by(|a, b| a == b).map(|a| std::net::TcpListener::bind((a[0], other.port)).unwrap()).collect();
    let _held: Vec<_> = stuck.iter().map(sys::fill_queue).collect();
    r.core.conf.route_mut().url = at("back.test", other.port);
    turn(&mut r, s, "第五次，结尾是中文");
    assert_eq!(other.bodies().len(), 2);
}

/// 服务没开，名字还有一个这台机器去不了的 IPv6 地址（系统把它排在后面）：重试的那一行、回合结束、日志说的都是没人听。
#[test]
fn a_service_that_is_down_is_not_called_a_network_problem() {
    let fake = always(text_reply("不该到这里"));
    let mut r = rig("s-addrs-v6", &fake, false);
    r.core.second_ms = 1;
    opt::RETRIES.set(1);
    let s = r.new_session();
    fake::name("dual.test", &[SPARE[0], "ff02::1"]);
    r.core.conf.route_mut().url = at("dual.test", fake.port);
    turn(&mut r, s, "在吗，结尾是中文");
    let why = "cannot connect to the provider: Connection refused";
    assert_eq!(r.seen, [format!("0 retry 1/1 1 \"{why}\""), format!("0 end EndTurn \"{why}\"")]);
    assert_eq!(field(r.log_lines(s).last().unwrap(), &["error"]), why);
}

/// 名字一直解析不完：循环睡着，别的会话照常；解析完了接着走，不算出错。
#[test]
fn a_name_that_takes_long_to_resolve_holds_up_nothing_else() {
    let fakes = [always(text_reply("慢的到了😀")), always(text_reply("快的到了"))];
    let mut r = rig("s-names-slow", &fakes[1], false);
    fake::slow("slow.test", &["127.0.0.1"]);
    let (a, b) = (r.new_session(), r.new_session());
    let quick = core::mem::replace(&mut r.core.conf.route_mut().url, at("slow.test", fakes[0].port));
    r.core.prompt(a, "慢的，结尾是中文", &mut r.lp);
    quiet(&mut r);
    assert!(r.core.busy(a) && r.seen.is_empty() && fake::live() == 1);
    r.core.conf.route_mut().url = quick;
    r.core.prompt(b, "快的", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.starts_with("1 end ")));
    quiet(&mut r);
    assert!(r.core.busy(a) && !r.seen.iter().any(|l| l.starts_with("0 ")));
    fake::open("slow.test");
    r.pump(|seen| seen.last().unwrap() == "0 end EndTurn -");
    assert!(retries(&r.seen).is_empty() && fakes.iter().all(|f| f.bodies().len() == 1) && fakes[0].bodies()[0].contains("慢的"));
    all_gone();
}

/// 几个会话各解析各的，回来的先后和问的先后反着：各到各的。
#[test]
fn answers_go_to_the_ones_that_asked() {
    let fakes: Vec<Fake> = (0..3).map(|n| always(text_reply(&format!("第 {n} 家😀")))).collect();
    let mut r = rig("s-names-many", &fakes[0], false);
    let hosts = ["one.test", "two.test", "three.test"];
    let all: Vec<SessionId> = hosts.iter().zip(&fakes).map(|(host, f)| {
        fake::slow(host, &[SPARE[0], "127.0.0.1"]);
        r.core.conf.route_mut().url = at(host, f.port);
        let s = r.new_session();
        r.core.prompt(s, &format!("问 {host}"), &mut r.lp);
        quiet(&mut r);
        s
    }).collect();
    for n in [2, 0, 1] {
        fake::open(hosts[n]);
        let end = format!("{n} end EndTurn -");
        r.pump(|seen| seen.contains(&end));
        assert_eq!(all.iter().filter(|&&s| r.core.busy(s)).count(), 3 - r.turns_ended());
    }
    for (n, f) in fakes.iter().enumerate() {
        assert!(f.bodies().len() == 1 && f.bodies()[0].contains(hosts[n]) && r.seen.contains(&format!("{n} text \"第 {n} 家😀\"")));
    }
}

/// 解析的时候打断、又说了话：当场生效，不等那条线程；没人要的结果回来了，不交给后来的那一次。
#[test]
fn stopping_or_speaking_does_not_wait_for_the_name() {
    let fakes = [always(text_reply("不该到这里")), always(text_reply("到了😀"))];
    let mut r = rig("s-names-stop", &fakes[1], false);
    fake::slow("left.test", &["127.0.0.1"]);
    fake::slow("wanted.test", &["127.0.0.1"]);
    let s = r.new_session();
    r.core.conf.route_mut().url = at("left.test", fakes[0].port);
    r.core.prompt(s, "头一句", &mut r.lp);
    quiet(&mut r);
    r.stops_at_once(s);
    assert_eq!(r.seen.len(), 1);
    quiet(&mut r);
    // 又说一句，解析的时候再补一句：带着新的重新问。
    r.core.prompt(s, "第二句", &mut r.lp);
    quiet(&mut r);
    r.core.conf.route_mut().url = at("wanted.test", fakes[1].port);
    r.core.prompt(s, "第三句，结尾是中文", &mut r.lp);
    quiet(&mut r);
    assert_eq!((fake::asked("left.test"), fake::asked("wanted.test"), fake::live()), (2, 1, 3));
    // 前两条线程的结果回来了：没人要。
    fake::open("left.test");
    let t0 = fmt::mono_ms();
    while fake::live() > 1 {
        assert!(fmt::mono_ms() - t0 < 60_000);
    }
    r.seen.clear();
    quiet(&mut r);
    assert!(r.core.busy(s) && r.seen.is_empty());
    fake::open("wanted.test");
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    let bodies = fakes[1].bodies();
    assert!(fakes[0].bodies().is_empty() && bodies.len() == 1 && bodies[0].contains("第二句") && bodies[0].contains("第三句"));
}

/// 连着打断、再发：线程到了上限（`request.dns_threads`）就不再多，最后那一次等前面的退了才问，照样问得到。
#[test]
fn stopping_and_sending_again_does_not_pile_up_threads() {
    let fake = always(text_reply("到了😀"));
    let mut r = rig("s-names-pile", &fake, false);
    all_gone();
    let s = r.new_session();
    for (turn, (most, host)) in [(8, "pile.test"), (3, "pile-three.test"), (1, "pile-one.test")].into_iter().enumerate() {
        if most != 8 {
            opt::DNS_THREADS.set(most); // 头一遍是默认的
        }
        fake::slow(host, &["127.0.0.1"]);
        r.core.conf.route_mut().url = at(host, fake.port);
        r.seen.clear();
        for n in 1..=20 {
            r.core.prompt(s, "在吗", &mut r.lp);
            quiet(&mut r);
            assert_eq!(fake::live(), n.min(most));
            if n < 20 {
                r.core.cancel(s, &mut r.lp);
                r.pump(|seen| seen.len() == n as usize);
            }
        }
        assert_eq!(fake::asked(host), most as usize);
        fake::open(host);
        r.pump(|seen| seen.iter().any(|l| l.contains(" text ")));
        r.pump(|seen| seen.len() > 20 && seen.last().unwrap() == "0 end EndTurn -");
        assert!(retries(&r.seen).is_empty() && fake.bodies().len() == turn + 1 && fake::asked(host) == most as usize + 1);
        all_gone();
    }
}

/// 十个会话同时问同一个名字，超过了一次至多几条线程的，等前面的退了再问，都问得到。走的是真的系统服务（名字写成大写，
/// 正好是 `localhost` 的不走那里；各版系统都认）。
#[cfg(target_os = "macos")]
#[test]
fn ten_sessions_ask_the_system_service_at_the_same_time() {
    let fake = always(text_reply("到了😀"));
    let mut r = rig("s-names-ten", &fake, false);
    r.core.conf.route_mut().url = at("LOCALHOST", fake.port);
    let all: Vec<_> = (0..10).map(|_| r.new_session()).collect();
    all.iter().for_each(|&s| r.core.prompt(s, "在吗", &mut r.lp));
    r.pump(|seen| seen.iter().filter(|l| l.ends_with(" end EndTurn -")).count() == 10);
    assert!(retries(&r.seen).is_empty() && fake.bodies().len() == 10);
    all_gone();
}

/// 解析不出来的：说法、重试的次数和以前一样；重试时解析得出来了就好了。真的解析器也走一遍。
#[test]
fn a_name_that_does_not_resolve_is_retried_like_a_refused_connection() {
    let fake = always(text_reply("到了😀"));
    let mut r = rig("s-names-none", &fake, false);
    r.core.second_ms = 1;
    opt::RETRIES.set(2);
    let s = r.new_session();
    fake::name("nowhere.test", &[]);
    r.core.conf.route_mut().url = at("nowhere.test", fake.port);
    turn(&mut r, s, "在吗");
    let why = "\"cannot resolve nowhere.test\"";
    assert_eq!(r.seen, [format!("0 retry 1/2 1 {why}"), format!("0 retry 2/2 2 {why}"), format!("0 end EndTurn {why}")]);
    assert_eq!((fake::asked("nowhere.test"), field(r.log_lines(s).last().unwrap(), &["error"])), (3, "cannot resolve nowhere.test".into()));
    // 系统的解析器：`localhost` 不管先给哪个地址都到得了。
    r.core.conf.route_mut().url = at("localhost", fake.port);
    turn(&mut r, s, "再来，结尾是中文");
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    assert_eq!(fake.bodies().len(), 1);
    all_gone();
}

/// 一边解析一边起命令：两边谁也不等谁。
#[test]
fn names_resolve_while_commands_start_and_end() {
    let args = shell_args("echo 好😀", "");
    let fake = serve(move |_, n| Canned::whole(if n % 6 < 5 { call_reply(&[("c1", "shell", &args), ("c2", "shell", &args)]) } else { text_reply("完了") }));
    let mut r = rig("s-names-spawn", &fake, false);
    r.core.conf.route_mut().url = at("localhost", fake.port);
    let all: Vec<SessionId> = (0..4).map(|_| r.new_session()).collect();
    for round in 1..=6 {
        for &s in &all {
            r.core.prompt(s, "跑几条", &mut r.lp);
        }
        r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == round * 4);
    }
    assert!(retries(&r.seen).is_empty() && r.seen.iter().filter(|l| l.contains(" end ")).all(|l| l.ends_with("EndTurn -")));
    all_gone();
}

/// 网址的几种写法都发到同一个地方；带用户名、口令的当场报，报错里、别处都看不到它。
#[test]
fn the_url_can_be_written_in_several_ways() {
    let fake = always(text_reply("到了😀"));
    let mut r = rig("s-url", &fake, false);
    r.core.second_ms = 1;
    let s = r.new_session();
    let host = format!("127.0.0.1:{}", fake.port);
    for (n, (url, path)) in [
        (format!("http://{host}/v1"), "/v1/chat/completions"),
        (format!("  HTTP://{host}/v1/ "), "/v1/chat/completions"),
        (format!("http://{host}/v1/chat/completions"), "/v1/chat/completions"),
        (format!("http://{host}/v1/chat/completions/"), "/v1/chat/completions"),
        (format!("http://{host}/部署?api-version=2024-10-21"), "/部署/chat/completions?api-version=2024-10-21"),
        (format!("http://{host}/v1/chat/completions?key=中文"), "/v1/chat/completions?key=中文"),
        (format!("http://{host}"), "/chat/completions"),
    ]
    .into_iter()
    .enumerate()
    {
        r.core.conf.route_mut().url = url;
        turn(&mut r, s, "在吗");
        assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
        let head = String::from_utf8_lossy(&fake.requests.lock().unwrap()[n]).into_owned();
        assert!(head.starts_with(&format!("POST {path} HTTP/1.1\r\nHost: {host}\r\n")), "{head}");
    }
    let sent = fake.bodies().len();
    r.seen.clear();
    r.core.conf.route_mut().url = format!("http://用户:口令😀@{host}/v1");
    assert_eq!(r.core.route(s).via(), "");
    turn(&mut r, s, "在吗");
    assert_eq!(r.seen, ["0 end EndTurn \"the url must not contain a user name or password\""]);
    assert!(fake.bodies().len() == sent && !r.log_lines(s).concat().contains("口令"));
}
