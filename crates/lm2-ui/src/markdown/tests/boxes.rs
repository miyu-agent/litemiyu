//! 把一条测试放进子进程里跑：栈收紧（[`on_a_small_stack`]）、地址空间限住（[`in_a_small_box`]）。从 `markdown/tests.rs`
//! 分出来（行数门禁），做法不变。

/// 在一条只有 512 KB 栈的线程上跑 `body`（排版在界面线程上，那条是系统给主线程的栈，一般 8 MB；这里收紧了看递归有没有
/// 上限）。栈撑爆是 SIGSEGV、会把整个测试进程带走，所以另起一个子进程（本测试程序自己，只跑 `name` 这一条）去跑，这里看
/// 它的结局；子进程里（带着环境变量）直接跑。
pub(super) fn on_a_small_stack(name: &str, body: fn()) {
    const PROBE: &str = "LITEMIYU_TEST_STACK_PROBE";
    if std::env::var_os(PROBE).is_some() {
        let ran = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(body)
            .expect("起得了线程")
            .join();
        assert!(ran.is_ok(), "跑的时候出错了");
        return;
    }
    let child = std::process::Command::new(std::env::current_exe().expect("找得到自己"))
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(PROBE, "1")
        .output()
        .expect("起得了子进程");
    let said = String::from_utf8_lossy(&child.stdout).into_owned()
        + &String::from_utf8_lossy(&child.stderr);
    assert!(child.status.success(), "{:?}\n{said}", child.status);
    assert!(said.contains("1 passed"), "子进程真跑了这一条：{said}");
}

/// 在子进程里跑 `body`，子进程的地址空间限在 `bytes`（`prlimit --as`，没有 `prlimit` 的照不限跑）：排版的时间、内存一旦随层数
/// 平方涨，测试当场失败，不把机器的内存吃光（上一回两万层吃到 38 GB）。
pub(super) fn in_a_small_box(name: &str, bytes: u64, body: fn()) {
    const PROBE: &str = "LITEMIYU_TEST_BOX_PROBE";
    if std::env::var_os(PROBE).is_some() {
        body();
        return;
    }
    let exe = std::env::current_exe().expect("找得到自己");
    let args = ["--exact", name, "--nocapture", "--test-threads=1"];
    let boxed = std::process::Command::new("prlimit")
        .arg(format!("--as={bytes}"))
        .arg(&exe)
        .args(args)
        .env(PROBE, "1")
        .output();
    let child = match boxed {
        Ok(child) => child,
        Err(_) => std::process::Command::new(&exe)
            .args(args)
            .env(PROBE, "1")
            .output()
            .expect("起得了子进程"),
    };
    let said = String::from_utf8_lossy(&child.stdout).into_owned()
        + &String::from_utf8_lossy(&child.stderr);
    assert!(child.status.success(), "{:?}\n{said}", child.status);
    assert!(said.contains("1 passed"), "子进程真跑了这一条：{said}");
}
