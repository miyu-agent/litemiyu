//! 计时的线程起不来（线程数、进程数到了上限）时不崩（2026-11-28 帮手八十八）：原来 `expect`，单进程里就是整个程序结束；现在
//! 交回没有计时的线程，一轮里每一步之间看一眼到点没有。子进程里跑（本测试程序自己，只跑这一条），用 `prlimit --nproc` 限住。

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[test]
fn a_timer_thread_that_cannot_start_is_not_a_crash() {
    const PROBE: &str = "LITEMIYU_TEST_TIMER_NPROC_PROBE";
    const NAME: &str = "turn::timer_tests::a_timer_thread_that_cannot_start_is_not_a_crash";
    if std::env::var_os(PROBE).is_some() {
        let limited = std::process::Command::new("prlimit")
            .arg(format!("--pid={}", std::process::id()))
            .arg("--nproc=1:")
            .status()
            .expect("起得了 prlimit");
        assert!(limited.success(), "限得住线程数");
        let probe = std::thread::Builder::new()
            .name("probe".into())
            .spawn(|| ());
        assert!(probe.is_err(), "限住以后起不了线程");
        let timer = super::start_timer(
            Duration::from_secs(60),
            super::Cancel::new(),
            Arc::new(AtomicBool::new(false)),
        );
        drop(timer);
        println!("没有崩：计时的线程起不来（中文🙂）");
        return;
    }
    let child = std::process::Command::new(std::env::current_exe().expect("找得到自己"))
        .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
        .env(PROBE, "1")
        .output()
        .expect("起得了子进程");
    let said = String::from_utf8_lossy(&child.stdout).into_owned()
        + &String::from_utf8_lossy(&child.stderr);
    assert!(child.status.success(), "{:?}\n{said}", child.status);
    assert!(said.contains("1 passed"), "子进程真跑了这一条：{said}");
}
