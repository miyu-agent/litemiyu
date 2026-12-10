//! `front.rs` 的单元测试（CI-1c 从 `front.rs` 挪出来：那个文件超了 500 行）。

use super::{Front, Pid, classify};

fn pid(n: i32) -> Pid {
    Pid::from_raw(n).expect("不是 0")
}

#[test]
fn only_a_front_lost_while_held_is_stolen() {
    // 外面一层 zsh（会话的头 100，也是父进程）起了我们（200）。
    let (me, session, parent) = (pid(200), Some(pid(100)), Some(pid(100)));
    // 我们起的命令那一组（300）、命令里的 zsh 自己开的组（301）是我们起的；别的都不是（CI-1c）。
    let ours = |front: Pid| [pid(300), pid(301)].contains(&front);
    let at = |front: Option<Pid>, held: bool| classify(front, me, held, session, parent, ours);
    assert_eq!(at(Some(pid(200)), false), Front::Ours);
    assert_eq!(at(Some(pid(100)), true), Front::Away);
    // 拿着的时候丢给了我们起的命令那一组（看门的 300）、命令里的 zsh 自己开的组（301）、没有前台组：被抢。
    assert_eq!(at(Some(pid(300)), true), Front::Stolen);
    assert_eq!(at(Some(pid(301)), true), Front::Stolen);
    assert_eq!(at(None, true), Front::Stolen);
    // 没拿着（起来时就在后台、被继续过、自己挂起过）：前台开着的 vim（400）、没有前台组都不抢。
    assert_eq!(at(Some(pid(400)), false), Front::Away);
    assert_eq!(at(None, false), Front::Away);
    // 嵌套的 shell：父进程那一组（150）不是会话的头，也算外面的 shell。
    assert_eq!(
        classify(Some(pid(150)), me, true, session, Some(pid(150)), ours),
        Front::Away
    );
    // 我们自己是会话的头（终端直接起我们），父进程在别的会话里。
    assert_eq!(
        classify(Some(pid(300)), me, true, Some(me), Some(pid(7)), ours),
        Front::Stolen
    );
    // CI-3：是作业的（全屏界面这些）拿着的时候前台到了别的组（500）一律算抢，认不认得出是我们起的都一样：编辑器、命令里的
    // `zsh -i` 退出得慢一拍时，组里还有进程、开组的那个已经收走了，认不出来。
    let job = |front: Option<Pid>| classify(front, me, true, session, parent, |_| true);
    assert_eq!(job(Some(pid(500))), Front::Stolen);
    assert_eq!(job(Some(pid(100))), Front::Away, "外面的 shell 照旧不算");
    // CI-1c：不是作业的（shell 集成留着的进程）拿着的时候前台到了同一个会话里别人的组（接着那一句的 `say`，500）：不是被我们
    // 起的命令抢的，不抢；我们起的照旧拿回。
    assert_eq!(at(Some(pid(500)), true), Front::Away);
}

#[test]
fn taking_back_backs_off_doubling_and_stops_at_the_limit() {
    use super::{FIRST_GAP, MOST_TRIES, Tries};
    let start = std::time::Instant::now();
    let mut tries = Tries::new();
    assert!(tries.allowed(start), "头一次照起");
    let mut at = start;
    let mut gaps = Vec::new();
    for n in 1..=MOST_TRIES {
        assert!(tries.allowed(at), "第 {n} 次许起");
        let last = tries.failed(at);
        assert_eq!(last, n == MOST_TRIES, "第 {n} 次");
        let next = tries.next.expect("排了下一次");
        // 帮手自己退出的那个 `SIGCHLD` 马上就到：落在间隔里，不起。
        assert!(!tries.allowed(at), "第 {n} 次失败以后当场不许再起");
        gaps.push(next - at);
        at = next;
    }
    assert_eq!(gaps[0], FIRST_GAP);
    assert!(gaps.windows(2).all(|w| w[1] == w[0] * 2), "{gaps:?}");
    assert!(
        !tries.allowed(at + std::time::Duration::from_secs(3600)),
        "到了上限不再起"
    );
}

#[test]
fn the_helper_only_answers_its_own_command_line() {
    // 测试程序的命令行不是帮手的：照常往下走。
    assert!(super::helper().is_none());
}
