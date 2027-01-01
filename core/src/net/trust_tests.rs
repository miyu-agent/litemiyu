//! 问好以前不握手，问不好就不连；几条连接共用一次。这里只看一条连接和它们怎样共用，会话的在 `core/trust_tests.rs`。
use super::*;
use crate::base::roots::fake;

#[test]
fn connections_share_one_answer_until_it_is_in_doubt() {
    let trust = Trust::fake();
    let door = fake::shut();
    // 明文的不问；加密的几条用同一次。
    assert!(!trust.ask(false).waits() && fake::asked() == 0);
    let mut all = [trust.ask(true), trust.clone().ask(true), trust.ask(true)];
    assert!(fake::asked() == 1 && all.iter_mut().all(|h| h.look().is_ok() && h.waits()));
    // 中途有一条不要了，别的照样等得到。
    let [left, mut a, mut b] = all;
    drop(left);
    const SAID: &[&[u8]] = &[b"one", "中文😀".as_bytes()];
    door.open(fake::What::Told(SAID));
    let mut got = Vec::new();
    assert!(a.look().is_ok() && !a.waits() && a.each(&mut |der| got.push(der.to_vec())) && b.look().is_ok() && !b.waits());
    assert_eq!(got, [b"one".to_vec(), "中文😀".as_bytes().to_vec()]);
    // 问好了的接着用，不再问；验不过一次，下一条才另问，已经开着的还用原来那一份。
    assert!(trust.ask(true).look().is_ok() && fake::asked() == 1);
    a.doubt();
    let mut c = trust.ask(true);
    assert!(fake::asked() == 2 && c.waits() && !b.waits() && b.each(&mut |_| ()));
    // 太慢了的、问不出来的：说得出是哪一种，再开一条时另问。
    door.open(fake::What::Late);
    assert_eq!(c.look(), Err((LATE, false)));
    assert!(!c.each(&mut |_| ()));
    let mut d = trust.ask(true);
    door.open(fake::What::Nothing);
    assert_eq!((fake::asked(), d.look()), (3, Err((NONE, true))));
    // 问的当场就没有问成的（起不了线程）也一样，不去握手。
    for (what, want) in [(fake::What::Late, (LATE, false)), (fake::What::Nothing, (NONE, true))] {
        fake::at_once(what);
        let mut held = trust.ask(true);
        assert!(held.waits());
        assert_eq!(held.look(), Err(want));
    }
    fake::at_once(fake::What::Told(SAID));
    let mut held = trust.ask(true);
    assert!(!held.waits() && held.look().is_ok() && held.each(&mut |_| ()));
}

/// 问好超过十分钟的，新开的连接另问，人新标的「永不信任」不用重新启动就认；已经开着的还用原来的，没有新连接的不问。
#[test]
fn an_old_answer_is_asked_for_again_by_a_new_connection() {
    let (trust, door) = (Trust::fake(), fake::shut());
    let first = trust.ask(true);
    door.open(fake::What::Told(&[b"old"]));
    fake::older(9 * 60_000);
    assert!(!trust.ask(true).waits() && fake::asked() == 1);
    fake::older(60_000);
    let [mut a, b] = [trust.ask(true), trust.ask(true)];
    assert!(a.waits() && b.waits() && fake::asked() == 2 && first.each(&mut |der| assert_eq!(der, b"old")));
    door.open(fake::What::Told(&[b"new"]));
    assert!(a.look().is_ok() && a.each(&mut |der| assert_eq!(der, b"new")) && trust.ask(true).each(&mut |_| ()) && fake::asked() == 2);
}
