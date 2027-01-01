//! 问系统信任哪些证书：规矩照苹果的判，问的人在不在、答不答、说没说完都不耽误主线程，出错的一张都不信。
use super::super::fsx;
use super::*;
use std::ffi::CStr;
use std::path::Path;
use std::time::{Duration, Instant};

fn rule(web: bool, narrow: bool, how: i64) -> Rule {
    Rule { web, narrow, how }
}

/// 三处照用户、管理员、系统的先后，`None` 是这一处没有这张证书：这张证书最后信不信。
fn trusts(places: [Option<&[Rule]>; 3]) -> bool {
    merged(|k| (0, places[k].map(|rules| ("它", verdict(rules))).into_iter().collect())).1 == ["它"]
}

/// 三处合起来：`place` 说一处交回的错误号，和那里有哪几张、各说了什么。
fn merged(place: impl Fn(usize) -> (i32, Vec<(&'static str, Option<bool>)>)) -> (Got, Vec<String>) {
    let mut all = Vec::new();
    let got = merge(
        &mut |k, each| {
            let (rc, certs) = place(k as usize);
            certs.iter().for_each(|(der, said)| each(der.as_bytes(), *said));
            rc
        },
        &mut |der| all.push(String::from_utf8(der.to_vec()).unwrap()),
    );
    (got, all)
}

#[test]
fn a_certificate_is_trusted_only_when_the_settings_say_so_for_websites() {
    const UNSAID: i64 = 4;
    let (web, mail) = (|how| rule(true, false, how), |how| rule(false, false, how));
    // 一条都没有写的：总是信任。
    assert_eq!(verdict(&[]), Some(true));
    // 只说了别的用处（邮件、代码签名），不管说的是信还是不信：这里没有说到网站。
    assert_eq!(verdict(&[mail(ROOT)]), None);
    assert_eq!(verdict(&[mail(DENY), mail(AS_ROOT)]), None);
    // 网站的那一条写的是「没有说」，只用来写允许哪种错误。
    assert_eq!(verdict(&[web(UNSAID)]), None);
    // 从上往下，头一条说了的算。
    assert_eq!(verdict(&[mail(DENY), web(UNSAID), web(ROOT), web(DENY)]), Some(true));
    assert_eq!(verdict(&[web(DENY), web(ROOT)]), Some(false));
    assert_eq!(verdict(&[web(AS_ROOT)]), Some(true));
    // 只对一个主机名、一个程序、一种用法说的：信它的不算，不信它的照算。
    assert_eq!(verdict(&[rule(true, true, ROOT)]), None);
    assert_eq!(verdict(&[rule(true, true, AS_ROOT), web(DENY)]), Some(false));
    assert_eq!(verdict(&[rule(true, true, DENY), web(ROOT)]), Some(false));
    // 用户说了不信的，系统信也不信；用户没有说到网站的，看下一处；哪一处都没有说到的，不信。
    let system: Option<&[Rule]> = Some(&[]);
    assert!(!trusts([Some(&[web(DENY)]), None, system]));
    assert!(trusts([Some(&[mail(DENY)]), None, system]));
    assert!(trusts([Some(&[rule(true, true, ROOT)]), Some(&[mail(ROOT)]), system]));
    assert!(!trusts([Some(&[mail(ROOT)]), Some(&[web(UNSAID)]), None]));
    assert!(trusts([Some(&[]), Some(&[web(DENY)]), None]));
}

/// 三处里有读不出来的：当那一处没有说，别处说的照样算；服务不答话的整次不算；一张信的都没有的，是没有。
#[test]
fn a_place_that_cannot_be_read_does_not_take_the_others_with_it() {
    // 没有设过；连不上服务（圈起来的），设置的文件坏了，恢复系统，和服务说到一半出错，单用户模式。
    const UNSET: i32 = -25263;
    const BROKEN: [i32; 6] = [-25291, -25262, -4, -26276, -50, -2070];
    let own = || vec![("公司的", Some(true)), ("人不信的", Some(false)), ("没有说到网站的", None)];
    let system = || vec![("公司的", Some(false)), ("人不信的", Some(true)), ("没有说到网站的", Some(true)), ("系统的😀", Some(true))];
    let all = |what: [(i32, bool); 3]| merged(move |k| (what[k].0, if !what[k].1 { vec![] } else if k == 2 { system() } else { own() }));
    let names = |said: &[&str]| said.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // 平常的：人说了的在前。
    assert_eq!(all([(0, true), (UNSET, false), (0, true)]), (Got::All, names(&["公司的", "没有说到网站的", "系统的😀"])));
    assert_eq!(all([(UNSET, false), (0, true), (0, true)]), (Got::All, names(&["公司的", "没有说到网站的", "系统的😀"])));
    for rc in BROKEN {
        // 用户、管理员两处读不出来：系统的照样信。
        assert_eq!(all([(rc, false), (rc, false), (0, true)]), (Got::All, names(&["人不信的", "没有说到网站的", "系统的😀"])), "{rc}");
        assert_eq!(all([(rc, false), (0, true), (0, true)]), (Got::All, names(&["公司的", "没有说到网站的", "系统的😀"])), "{rc}");
        // 系统那处读不出来：用前两处信的；没有的，是没有。
        assert_eq!(all([(0, true), (UNSET, false), (rc, false)]), (Got::All, names(&["公司的"])), "{rc}");
        assert_eq!(all([(rc, false), (UNSET, false), (rc, false)]), (Got::None, vec![]), "{rc}");
    }
    // 只有不信的：一张都没有。
    assert_eq!(merged(|k| (0, if k == 0 { vec![("人不信的", Some(false))] } else { vec![] })), (Got::None, vec![]));
    // 有一张认不出是哪一张：不知道人不信的是谁，整次不算。
    assert_eq!(merged(|k| (0, if k == 0 { vec![("", None)] } else { system() })).0, Got::None);
    // 服务不答话的，不管在哪一处。
    for k in 0..3 {
        let mut what = [(0, true); 3];
        what[k] = (-36, false);
        assert_eq!(all(what).0, Got::Silent, "{k}");
    }
}

/// 一张证书在一串里的写法。
fn one(der: &[u8]) -> Vec<u8> {
    [&(der.len() as u32).to_le_bytes(), der].concat()
}

/// 问来的读得回来，不管从哪里断开；没有收尾的、长得不像话的，说没有问完。
#[test]
fn what_the_other_one_tells_is_heard_whole_or_not_at_all() {
    let (long, end) = (vec![7u8; 70_000], [0; 4]);
    let listen = |all: &[u8]| {
        let (mut got, mut slow) = (Vec::new(), all.chunks(3).fold(Box::new(std::io::empty()) as Box<dyn Read>, |a, b| Box::new(a.chain(b))));
        let said = hear(&mut slow, &mut |der| got.push(der.to_vec())).is_some();
        (got, said)
    };
    let all = [one("中文😀".as_bytes()), one(b"x"), end.to_vec()].concat();
    assert_eq!(listen(&all), (vec!["中文😀".as_bytes().to_vec(), b"x".to_vec()], true));
    assert_eq!(listen(&end), (vec![], true));
    for (text, got) in [(Vec::new(), 0), (one(b"x"), 1), (all[..all.len() - 1].to_vec(), 2), (all[..9].to_vec(), 0), (vec![0xff; 100], 0)] {
        let (had, said) = listen(&text);
        assert_eq!((had.len(), said), (got, false), "{text:?}");
    }
    let mut got = 0;
    assert!(hear(&mut &[one(&long), end.to_vec()].concat()[..], &mut |der| got += der.len()).is_some() && got == long.len());
    // 接成一串再读回来是原样；问不出来的，已经说了的也不要。
    assert_eq!(gather(|f| (f("中文😀".as_bytes()), f(b"x"), Got::All).2), Ok(all));
    assert_eq!(gather(|f| (f(b"x"), Got::None).1), Err(false));
    assert_eq!(gather(|f| (f(b"x"), Got::Silent).1), Err(true));
}

/// 起一个代替问的人的命令，它写的进旁边的文件。
fn asker(cmd: &CStr) -> Option<(sys::Child, File)> {
    use std::os::fd::AsRawFd;
    let file = fsx::nameless(Path::new("")).unwrap();
    sys::spawn(c"/bin/sh", &[c"-c", cmd], &|_| true, &[], Some((c"/", [0, file.as_raw_fd(), file.as_raw_fd()]))).ok().map(|child| (child, file))
}

/// 问到有结果为止；交回结果和问到的几张。
fn outcome(asked: &Asked) -> (Now, Vec<String>) {
    let t0 = Instant::now();
    while asked.now() == Now::On {
        assert!(t0.elapsed() < Duration::from_secs(60), "一直没有结果");
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut got = Vec::new();
    let any = asked.each(&mut |der| got.push(String::from_utf8_lossy(der).into_owned()));
    assert_eq!(any, asked.now() == Now::Done);
    (asked.now(), got)
}

thread_local!(static MAIN: core::cell::Cell<bool> = const { core::cell::Cell::new(false) });

/// 代替在本进程里问：说自己在不在叫它的那条线程上。
fn here(f: &mut dyn FnMut(&[u8])) -> Got {
    f(if MAIN.get() { b"main" } else { b"aside" });
    Got::All
}

const NEVER: Here = |_| panic!("不该在本进程里问");

/// 说完了的照它说的，几条连接读同一份、各读各的；起不来的、说了一半的，另一条线程在本进程里问；都问不出来的，一张都没有。
#[test]
fn an_asker_that_fails_is_replaced_by_a_thread_and_never_by_another_source() {
    MAIN.set(true);
    let told = begin(asker(c"printf '\\002\\000\\000\\000ab\\006\\000\\000\\000\\344\\270\\255\\346\\226\\207\\000\\000\\000\\000'"), 60_000, NEVER);
    for _ in 0..2 {
        assert_eq!(outcome(&told), (Now::Done, vec!["ab".into(), "中文".into()]));
    }
    for child in [None, asker(c"printf '\\002\\000\\000\\000ab'"), asker(c"exit 3"), asker(c"kill -9 $$")] {
        assert_eq!(outcome(&begin(child, 60_000, here)), (Now::Done, vec!["aside".into()]));
    }
    assert_eq!(outcome(&begin(None, 60_000, |f| (f(b"half"), Got::None).1)), (Now::Nothing, vec![]));
    // 服务不答话的，不管是谁问的，都说是太慢了；起来的那一份说了的，不再在本进程里问一遍。
    assert_eq!(outcome(&begin(None, 60_000, |f| (f(b"half"), Got::Silent).1)), (Now::Late, vec![]));
    assert_eq!(outcome(&begin(asker(c"printf '\\377\\377\\377\\377'"), 60_000, NEVER)), (Now::Late, vec![]));
}

/// 问的人一直不答：叫它的不等，到了时限说是太慢了，不换成在本进程里问；它也跟着没了。
#[test]
fn an_asker_that_never_answers_holds_up_no_one() {
    let t0 = Instant::now();
    let child = asker(c"printf '\\002\\000\\000\\000ab'; exec sleep 1000");
    let pid = child.as_ref().unwrap().0.id();
    let gone = door::farewell(pid);
    let asked = begin(child, 300, NEVER);
    assert!(t0.elapsed() < Duration::from_millis(250) || asked.now() != Now::On, "叫它的等了");
    assert_eq!(outcome(&asked), (Now::Late, vec![]));
    assert!(t0.elapsed() >= Duration::from_millis(300) && !asked.good());
    if let Some(gone) = gone {
        assert_eq!(sys::ready(sys::raw(&gone), false, 60_000), 1, "它还在");
    }
}

/// 问好了的、正在问的给下一条连接接着用；有一张验不过的、问好太久了的，下一次另问。
#[test]
fn an_answer_in_doubt_is_not_used_again() {
    let asked = begin(None, 0, here);
    assert!(asked.good());
    outcome(&asked);
    assert!(asked.good());
    let at = asked.at.load(Relaxed);
    asked.at.store(at.wrapping_sub(FRESH_MS - 60_000), Relaxed);
    assert!(asked.good());
    asked.at.store(at.wrapping_sub(FRESH_MS), Relaxed);
    assert!(!asked.good() && asked.now() == Now::Done);
    asked.at.store(at, Relaxed);
    assert!(asked.good());
    asked.doubt();
    assert!(!asked.good() && asked.now() == Now::Done);
}

/// 起自己的时候给的参数，起来的那一份认得出是问证书还是问域名，不会认错；残缺的、多了的、别的程序的参数都不认，照平常的命令行往下走。
/// 要解析的名字是人写的，和我们自己的几个字一样也不混。
#[cfg(target_os = "macos")]
#[test]
fn the_other_copy_knows_what_it_was_started_for() {
    const WORD: &CStr = c"--guard";
    let of = |ask: &[&'static CStr]| wanted(&call(WORD, ask), WORD);
    assert_eq!(call(WORD, &[ASK]), [WORD, c"roots"]);
    assert_eq!(call(WORD, &[names::ASK, c"a.example"]), [WORD, c"names", c"a.example"]);
    assert_eq!(of(&[ASK]), Some(Want::Roots));
    for host in [c"a.example", c"\u{6a21}\u{578b}.localhost", ASK, names::ASK, WORD, c""] {
        assert_eq!(of(&[names::ASK, host]), Some(Want::Names(host)));
    }
    for wrong in [&[][..], &[names::ASK], &[ASK, c"a.example"], &[names::ASK, c"a", c"b"], &[c"Roots"], &[c"other", c"a.example"]] {
        assert_eq!(of(wrong), None, "{wrong:?}");
    }
    for args in [&[][..], &[ASK], &[names::ASK, c"a"], &[c"--guards", ASK], &[ASK, WORD]] {
        assert_eq!(wanted(args, WORD), None, "{args:?}");
    }
}

/// 真的系统框架在另一条线程上也打得开（测试的程序没有写入口，走的是在本进程里问的那条路）。圈起来的测试里管证书的服务问不到，
/// 问到几张不作数，只要不崩溃。
#[cfg(target_os = "macos")]
#[test]
fn the_real_framework_can_be_asked_from_a_thread() {
    assert_ne!(outcome(&ask()).0, Now::On);
}
