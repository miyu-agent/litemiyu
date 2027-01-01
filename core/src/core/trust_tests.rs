//! 要连 https 的，先问系统信任哪些证书：问的时候别的照常、打断当场生效；几个会话只问一次；问不好的，一个字节都不发出去。
use super::names::quiet;
use super::retry::{always, retries, turn};
use super::*;
use crate::base::roots::fake::{self, What};
use crate::net::trust::{LATE, NONE};
use std::io::Read;
use std::net::{TcpListener, TcpStream};

/// 只收、不说话的 https 地址：看得到对面有没有开始握手。
struct Deaf(TcpListener, Vec<TcpStream>);

impl Deaf {
    fn new() -> Deaf {
        Deaf(TcpListener::bind("127.0.0.1:0").unwrap(), Vec::new())
    }

    fn url(&self) -> String {
        format!("https://{}/v1", self.0.local_addr().unwrap())
    }

    /// 等到连上来 `n` 条，多出来的也收下，交回每一条收到的头一个字节；没有收到的是 `None`，关了的也是。
    /// 等了一分钟还不够就报错：一直等下去，别的测试也跟着停住（用会话的测试轮着跑）。
    fn heard(&mut self, n: usize) -> Vec<Option<u8>> {
        self.0.set_nonblocking(true).unwrap();
        let t0 = fmt::mono_ms();
        loop {
            match self.0.accept() {
                Ok((s, _)) => self.1.push(s),
                Err(e) if e.kind() != std::io::ErrorKind::WouldBlock => panic!("{e}"),
                Err(_) if self.1.len() >= n => break,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
            }
            assert!(fmt::mono_ms() - t0 < 60_000, "一分钟里只连上来 {} 条，应有 {n} 条", self.1.len());
        }
        let first = |mut s: &TcpStream| {
            s.set_nonblocking(true).unwrap();
            let mut b = [0];
            matches!(s.read(&mut b), Ok(1)).then_some(b[0])
        };
        self.1.iter().map(first).collect()
    }
}

/// TLS 的握手消息，头一个字节是它。
const SHAKE: Option<u8> = Some(0x16);

fn asking(r: &mut Rig) {
    r.core.trust = Trust::fake();
}

/// 问的时候：循环睡着，不握手，别的会话照常，打断当场生效；没人要的答案回来了没有事；再说一句，问好了就开始握手。
#[test]
fn asking_about_certificates_holds_up_nothing_else() {
    let quick = always(text_reply("快的到了😀"));
    let (mut r, mut deaf, door) = (rig("s-trust-slow", &quick, false), Deaf::new(), fake::shut());
    asking(&mut r);
    let (a, b) = (r.new_session(), r.new_session());
    let plain = core::mem::replace(&mut r.core.conf.route_mut().url, deaf.url());
    r.core.prompt(a, "加密的，结尾是中文", &mut r.lp);
    quiet(&mut r);
    assert!(r.core.busy(a) && r.seen.is_empty() && fake::asked() == 1);
    assert_eq!(deaf.heard(1), [None]);
    r.core.conf.route_mut().url = plain;
    r.core.prompt(b, "明文的", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.starts_with("1 end ")));
    quiet(&mut r);
    assert!(r.core.busy(a) && !r.seen.iter().any(|l| l.starts_with("0 ")) && fake::asked() == 1);
    r.stops_at_once(a);
    door.open(What::Told(&[b"root"]));
    r.seen.clear();
    quiet(&mut r);
    assert!(r.seen.is_empty() && !r.core.busy(a));
    // 已经问好了：不再问，马上开始。
    r.core.conf.route_mut().url = deaf.url();
    r.core.prompt(a, "再来", &mut r.lp);
    quiet(&mut r);
    assert_eq!((deaf.heard(2), fake::asked()), (vec![None, SHAKE], 1));
    r.stops_at_once(a);
}

/// 八个一起连：只问一次；中途停下一个，别的问好了照样一起往下走。
#[test]
fn eight_connections_at_once_ask_only_once() {
    let none = always(text_reply("不该到这里"));
    let (mut r, mut deaf, door) = (rig("s-trust-many", &none, false), Deaf::new(), fake::shut());
    asking(&mut r);
    r.core.conf.route_mut().url = deaf.url();
    let all: Vec<SessionId> = (0..8).map(|_| r.new_session()).collect();
    for (n, &s) in all.iter().enumerate() {
        r.core.prompt(s, &format!("第 {n} 个"), &mut r.lp);
        quiet(&mut r);
    }
    assert_eq!((deaf.heard(8), fake::asked()), (vec![None; 8], 1));
    r.stops_at_once(all[3]);
    door.open(What::Told(&[b"root"]));
    quiet(&mut r);
    let heard = deaf.heard(8);
    assert!(heard.iter().enumerate().all(|(n, &h)| h == if n == 3 { None } else { SHAKE }) && fake::asked() == 1, "{heard:?}");
    all.iter().filter(|s| s.0 != 3).for_each(|&s| r.stops_at_once(s));
    assert!(none.bodies().is_empty());
}

/// 问得太慢的：说清是读取系统证书超时，照网络的错重试，每次另问；问不出来的再试也没有用，马上结束。都没有开始握手。
#[test]
fn without_an_answer_nothing_is_sent() {
    let none = always(text_reply("不该到这里"));
    let (mut r, mut deaf, door) = (rig("s-trust-late", &none, false), Deaf::new(), fake::shut());
    asking(&mut r);
    r.core.second_ms = 1;
    opt::RETRIES.set(1);
    let s = r.new_session();
    r.core.conf.route_mut().url = deaf.url();
    r.core.prompt(s, "在吗，结尾是中文", &mut r.lp);
    quiet(&mut r);
    door.open(What::Late);
    quiet(&mut r);
    assert!(fake::asked() == 2 && r.core.busy(s));
    door.open(What::Late);
    r.pump(ended);
    assert_eq!(r.seen, [format!("0 retry 1/1 1 \"{LATE}\""), format!("0 end EndTurn \"{LATE}\"")]);
    r.seen.clear();
    r.core.prompt(s, "再来", &mut r.lp);
    quiet(&mut r);
    door.open(What::Nothing);
    r.pump(ended);
    assert_eq!((r.seen.as_slice(), fake::asked()), (&[format!("0 end EndTurn \"{NONE}\"")][..], 3));
    assert_eq!(deaf.heard(3), [None; 3]);
    // 问的当场就没有问成的也一样。
    fake::at_once(What::Late);
    r.seen.clear();
    r.core.prompt(s, "再来", &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen, [format!("0 retry 1/1 1 \"{LATE}\""), format!("0 end EndTurn \"{LATE}\"")]);
    // macOS 上本机的连接也要稍后才连上，这两条可能还没有连上就关了，那样对面看不到它们。
    let (least, most) = (if cfg!(target_os = "macos") { 3 } else { 5 }, 5);
    let heard = deaf.heard(least);
    assert!((least..=most).contains(&heard.len()) && heard.iter().all(Option::is_none) && fake::asked() == 5, "{heard:?} {}", fake::asked());
    // 不用加密的不受影响。
    r.seen.clear();
    r.core.conf.route_mut().url = format!("http://127.0.0.1:{}/v1", none.port);
    turn(&mut r, s, "明文的");
    assert!(retries(&r.seen).is_empty() && none.bodies().len() == 1 && fake::asked() == 5);
}
