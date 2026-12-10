//! 终端收尾的三处（2026-11-28 帮手九十）：
//!
//! - LM-45：按住滚动条时收到要结束的信号，打开像素坐标（DEC 1016）的那一句原来只写进标准输出的缓冲，排在还原终端之后才写出去，
//!   终端留在像素坐标模式。这里看伪终端那头收到的字节里每一种模式最后生效的是开还是关。
//! - LM-46：标准输出被别的程序留成不阻塞（`O_NONBLOCK`）、终端那头读得慢时，一次写不完的整屏重画原来让程序以错误退出，没发的
//!   草稿跟着丢掉。
//! - LM-47：拿不回终端前台时，帮手进程退出的 `SIGCHLD` 原来再起下一个帮手，一直转下去。
//!
//! 怎么把标准输出设成不阻塞：起程序的 `/bin/sh` 先换成这个测试程序自己（只跑 [`nonblocking_stdout_probe`] 这一条），它把标准输出
//! （和伪终端共用的那一份打开描述）设成不阻塞，再换成 litemiyu（`exec`，进程号不变）。平常跑整套测试时那一条什么都不做。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::foreground::{Outer, has, start_with, state};
use crate::replies::says;
use crate::support::{Options, Session, contains, served};

/// `raw` 里 `ESC [ ? <mode> h/l` 最后一次是开（`'h'`）还是关（`'l'`）；一次都没有的是 `None`。
fn last_mode(raw: &[u8], mode: u32) -> Option<char> {
    let head = format!("\x1b[?{mode}");
    let head = head.as_bytes();
    let mut last = None;
    let mut at = 0;
    while let Some(found) = raw[at..].windows(head.len()).position(|w| w == head) {
        let end = at + found + head.len();
        match raw.get(end) {
            Some(b'h') => last = Some('h'),
            Some(b'l') => last = Some('l'),
            _ => {}
        }
        at = end;
    }
    last
}

/// `needle` 在 `raw` 里出现了几次。
fn count(raw: &[u8], needle: &[u8]) -> usize {
    raw.windows(needle.len()).filter(|w| *w == needle).count()
}

/// 退出以后，程序这一次开过的模式都关上了：备用屏、粘贴括起来、鼠标的几种上报、像素坐标、同步输出都是最后一次关，光标最后一次
/// 显示，kitty 键盘协议开几档关几档，指针最后一次是默认的样子。`what` 写进报错。
fn all_modes_left(raw: &[u8], what: &str) {
    let mut table = Vec::new();
    for mode in [1049, 2004, 1000, 1002, 1003, 1015, 1006, 1016, 2026] {
        table.push((mode, last_mode(raw, mode)));
    }
    for (mode, last) in &table {
        assert_ne!(
            *last,
            Some('h'),
            "{what}：模式 {mode} 最后还开着；各模式最后一次：{table:?}"
        );
    }
    assert_eq!(last_mode(raw, 25), Some('h'), "{what}：光标最后没显示出来");
    let (pushed, popped) = (count(raw, b"\x1b[>1u"), count(raw, b"\x1b[<1u"));
    assert!(
        popped >= pushed,
        "{what}：kitty 键盘协议开了 {pushed} 档、关了 {popped} 档"
    );
    let (hand, plain) = (b"\x1b]22;pointer", b"\x1b]22;default");
    let last = |needle: &[u8]| raw.windows(needle.len()).rposition(|w| w == needle);
    assert!(last(hand) <= last(plain), "{what}：指针最后还是手的样子");
}

/// 等程序写完、伪终端那头读干净：进程没了、读到的字节 300 毫秒不再变长。
fn settled(session: &Session, pid: u32, what: &str) {
    session.wait_until(&format!("{what}：退出"), |_| {
        matches!(state(pid), None | Some('Z'))
    });
    let len = std::cell::Cell::new(session.raw().len());
    let still = std::cell::Cell::new(Instant::now());
    session.wait_until(&format!("{what}：读干净"), |s| {
        let now = s.raw().len();
        if now != len.get() {
            len.set(now);
            still.set(Instant::now());
        }
        still.get().elapsed() >= Duration::from_millis(300)
    });
}

/// 很长的一段回答（中文、表情在行首、行中、行尾），正文放不下、有滚动条。
fn long_answer() -> String {
    (1..=200)
        .map(|n| format!("🙂第 {n} 行：放不下的正文，中间有表情🎉，结尾是中文"))
        .collect::<Vec<_>>()
        .join("\n\n")
        + "\n\n尾行收好了✅"
}

/// 程序的进程号（会话自己的进程就是它）。
fn pid_of(session: &Session) -> rustix::process::Pid {
    let pid = session.pid().expect("有进程号");
    rustix::process::Pid::from_raw(i32::try_from(pid).expect("进程号")).expect("不是 0")
}

/// LM-45：按住滚动条（先挪上去、再按下，不拖）时收到要结束的信号：退出以后像素坐标和别的模式都关着。每种信号起一遍：`SIGTERM`、
/// `SIGHUP`、连着两个 `SIGINT`（第二个可能赶在主线程还原终端以前到）。按住以后「开像素坐标」那一句当场写到了终端（原来要等下一帧）。
#[test]
fn holding_the_scrollbar_then_a_quit_signal_leaves_every_mode_off() {
    use rustix::process::Signal;
    let answer = long_answer();
    for (signals, name) in [
        (&[Signal::TERM][..], "SIGTERM"),
        (&[Signal::HUP][..], "SIGHUP"),
        (&[Signal::INT, Signal::INT][..], "SIGINT 两次"),
    ] {
        let server = served(vec![says(&[answer.as_str()])]);
        let options = Options {
            cols: Some(100),
            rows: Some(30),
            cell_pixels: Some((10, 20)),
            ..Options::default()
        };
        let session = Session::start_with(&server.base_url, &[], &options);
        session.wait_for("❯", &format!("{name}：输入框"));
        session.type_text("长一点");
        session.press_enter();
        session.wait_for("尾行收好了✅", &format!("{name}：回答"));
        let pid = session.pid().expect("有进程号");
        // 指针挪到最右一列（滚动条），指针变手、滚动条画出来；再按下。
        let mark = session.raw().len();
        session.press(b"\x1b[<35;100;11M");
        session.wait_until(&format!("{name}：指针在滚动条上变手"), |s| {
            contains(&s.raw()[mark..], b"\x1b]22;pointer")
        });
        let pressed = session.raw().len();
        session.press(b"\x1b[<0;100;11M");
        // 按下以后程序要像素坐标：那一句该当场写到终端。原来留在缓冲里等下一帧（等不到的话 2 秒以后照样往下走，先看退出以后的样子）。
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut written = false;
        while Instant::now() < deadline && !written {
            written = contains(&session.raw()[pressed..], b"\x1b[?1016h");
            std::thread::sleep(Duration::from_millis(10));
        }
        for signal in signals {
            rustix::process::kill_process(pid_of(&session), *signal).expect("发得了信号");
        }
        settled(&session, pid, name);
        all_modes_left(&session.raw(), name);
        assert!(
            written,
            "{name}：按住滚动条 2 秒，开像素坐标的那一句还没写到终端"
        );
    }
}

/// 起程序的那一层（[`a_full_redraw_into_a_nonblocking_slow_terminal_is_written_whole`] 用）：设了 `LM2_NB_TARGET` 的，把标准输出
/// 设成不阻塞，再换成那个程序。平常什么都不做。
#[test]
fn nonblocking_stdout_probe() {
    use std::os::unix::process::CommandExt;
    let Some(target) = std::env::var_os("LM2_NB_TARGET") else {
        return;
    };
    let out = rustix::stdio::stdout();
    let flags = rustix::fs::fcntl_getfl(out).expect("读得了标记");
    rustix::fs::fcntl_setfl(out, flags | rustix::fs::OFlags::NONBLOCK).expect("设得了不阻塞");
    let error = std::process::Command::new(target)
        .env_remove("LM2_NB_TARGET")
        .exec();
    panic!("换不成 litemiyu：{error}");
}

/// LM-46：标准输出被留成不阻塞，终端那头停着不读的时候改成很大的窗口（500×200，整屏重画一百来 KB，伪终端装不下）：停 1.5 秒以后
/// 接着读，这一帧完整写到了（最后一行的位置、帧的结尾都到了），程序没退出，输入框里没发的草稿还在、照常能打字。
#[test]
fn a_full_redraw_into_a_nonblocking_slow_terminal_is_written_whole() {
    let server = served(Vec::new());
    let hold = Arc::new(AtomicBool::new(false));
    let probe = std::env::current_exe().expect("找得到自己");
    let options = Options {
        hold: Some(Arc::clone(&hold)),
        stdin: Some(
            r#"LM2_NB_TARGET="$0" exec "$LM2_NB_PROBE" --exact terminal_end::nonblocking_stdout_probe --nocapture --test-threads=1 -q"#,
        ),
        more_env: vec![("LM2_NB_PROBE".into(), probe.into_os_string())],
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    let pid = session.pid().expect("有进程号");
    let draft = "没发出去的草稿，很重要🙂";
    session.type_text(draft);
    session.wait_for(draft, "草稿上了输入框");
    let mark = session.raw().len();
    hold.store(true, Ordering::SeqCst);
    session.resize(500, 200);
    std::thread::sleep(Duration::from_millis(1500));
    hold.store(false, Ordering::SeqCst);
    let whole = |s: &Session| {
        let raw = &s.raw()[mark..];
        let row = b"\x1b[200;1H";
        raw.windows(row.len())
            .position(|w| w == row)
            .is_some_and(|at| contains(&raw[at..], b"\x1b[?2026l"))
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    while !whole(&session) && !matches!(state(pid), None | Some('Z')) {
        // 等不到的照实印出程序的各条线程停在哪（Linux 上读得到）。
        if Instant::now() >= deadline {
            let raw = session.raw();
            let after = &raw[mark..];
            let last_row = String::from_utf8_lossy(after)
                .rsplit("\x1b[")
                .find_map(|piece| {
                    piece
                        .strip_suffix(";1H")
                        .or_else(|| piece.split_once(";1H").map(|(n, _)| n))
                        .and_then(|n| n.parse::<u32>().ok())
                });
            panic!(
                "30 秒没写完 500×200 的一帧：mark 以后 {} 字节，最后一行的位置 {last_row:?}，帧头 {} 个、帧尾 {} 个；线程：{}",
                after.len(),
                count(after, b"\x1b[?2026h"),
                count(after, b"\x1b[?2026l"),
                threads(pid)
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !matches!(state(pid), None | Some('Z')),
        "整屏重画写不进去，程序退出了；最后写出来的：{:?}",
        {
            let raw = session.raw();
            String::from_utf8_lossy(&raw[raw.len().saturating_sub(300).max(mark)..]).into_owned()
        }
    );
    session.resize(160, 45);
    session.wait_for(draft, "换回原来大小以后草稿还在");
    session.type_text("🎉");
    session.wait_for(&format!("{draft}🎉"), "接着打的字也上了输入框");
}

/// 进程 `pid` 的每条线程停在哪（名字、状态、内核里等在哪、正在做的系统调用；Linux 的 `/proc`，别的系统上是空的）。
fn threads(pid: u32) -> String {
    let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
        return String::new();
    };
    let read = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap_or_default();
    tasks
        .flatten()
        .map(|task| {
            let dir = task.path();
            let stat = read(dir.join("stat"));
            let state = stat
                .rsplit_once(") ")
                .and_then(|(_, rest)| rest.get(..1))
                .unwrap_or("")
                .to_owned();
            format!(
                "[{} {state} {} {}]",
                read(dir.join("comm")).trim(),
                read(dir.join("wchan")).trim(),
                read(dir.join("syscall"))
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// LM-46 的另一半：退出时终端卡住了一会儿（那头 300 毫秒不读，输出已经堵满）：还原终端的那几句等到写得进再写，退出以后每一种
/// 模式都关着。原来只等 100 毫秒就放弃，备用屏、鼠标上报都留着。堵满的办法：另开一份同一个终端设备，不阻塞地往里写空格，
/// 写到写不进为止（读屏的线程这时已经停着）。
#[test]
fn a_terminal_stuck_for_a_while_at_exit_is_still_restored() {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let server = served(Vec::new());
    let hold = Arc::new(AtomicBool::new(false));
    let options = Options {
        hold: Some(Arc::clone(&hold)),
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    let pid = session.pid().expect("有进程号");
    let mark = session.raw().len();
    let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY;
    let mut tty = std::fs::File::options()
        .write(true)
        .custom_flags(i32::try_from(flags.bits()).expect("放得下"))
        .open(session.terminal_path())
        .expect("开得了终端");
    // 先叫读屏的线程停下：它读到这一截以后看到停着，不再读。
    hold.store(true, Ordering::SeqCst);
    tty.write_all("堵住以前🙂".as_bytes()).expect("写得进");
    session.wait_until("读屏的线程读到最后一截、停下", |s| {
        contains(&s.raw()[mark..], "堵住以前🙂".as_bytes())
    });
    // 一截截往小里写，写到一个字节也连着 200 毫秒写不进为止：内核把字从一层缓冲挪到另一层是另起的活，刚写不进的过一会儿又
    // 有了地方；只照大块写的话，还剩的地方装得下还原的那一百来个字节。
    let spaces = [b' '; 4096];
    for size in [4096, 256, 16, 1] {
        let mut refused = 0;
        while refused < 20 {
            match tty.write(&spaces[..size]) {
                Ok(_) => refused = 0,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    refused += 1;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("写不进终端：{error}"),
            }
        }
    }
    rustix::process::kill_process(pid_of(&session), rustix::process::Signal::TERM)
        .expect("发得了 SIGTERM");
    std::thread::sleep(Duration::from_millis(300));
    hold.store(false, Ordering::SeqCst);
    settled(&session, pid, "终端卡住时 SIGTERM");
    all_modes_left(&session.raw(), "终端卡住 300 毫秒时 SIGTERM");
}

/// 测试的口子（`lm2-core/src/tools/shell/alone.rs`）：工具起的命令照第二层以前那样起在我们的会话里，抢得了前台。
const SAME_SESSION: (&str, &str) = ("LITEMIYU_TEST_SAME_SESSION", "1");

/// LM-47：拿不回前台时（起帮手的 shell 换成一个只记一笔、以 1 退出的假 shell；或者一个不存在的 shell），说明留下以后 3 秒里，帮手
/// 一共只起了几次（不超过退避的上限 8 次），程序自己用的 CPU 不到 0.3 秒。原来帮手退出的 `SIGCHLD` 再起下一个：假 shell 一秒起
/// 四百来次，起不了的一秒一千来次、占满一个核。
#[test]
fn a_helper_that_cannot_take_the_terminal_back_is_not_restarted_in_a_loop() {
    use std::os::unix::fs::PermissionsExt;
    if !has("zsh") {
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("lm47-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("建得了");
    let counted = dir.join("helpers");
    let fake = dir.join("sh");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho 起了一次 >> '{}'\nexit 1\n",
            counted.display()
        ),
    )
    .expect("写得进");
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("改得了权限");
    let fake: &'static str = Box::leak(fake.display().to_string().into_boxed_str());
    for (helper, what) in [
        (fake, "假 shell 拿不回来"),
        ("/nonexistent/sh", "起不了帮手"),
    ] {
        drop(std::fs::remove_file(&counted));
        let run = start_with(
            Outer::Direct,
            r#"{"command":"zsh -lic true","description":"T"}"#,
            vec![says(&["好的。"])],
            vec![("LITEMIYU_TEST_HELPER_SH", helper), SAME_SESSION],
        );
        let mark = run.session.raw().len();
        run.session.type_text("go");
        run.session.press_enter();
        run.session.wait_for("好的。", &format!("{what}：回答"));
        run.session.wait_until(&format!("{what}：留下的说明"), |s| {
            contains(&s.raw()[mark..], b"could not be taken back")
        });
        let cpu = || crate::support::process::cpu_centis(run.pid).expect("读得到 CPU");
        let before = cpu();
        std::thread::sleep(Duration::from_secs(3));
        let used = cpu() - before;
        let started = std::fs::read_to_string(&counted).map_or(0, |text| text.lines().count());
        assert!(
            !matches!(state(run.pid), None | Some('Z')),
            "{what}：程序退出了"
        );
        assert!(started <= 8, "{what}：帮手起了 {started} 次");
        assert!(used <= 30, "{what}：3 秒里程序自己用了 {used}0 毫秒 CPU");
    }
    drop(std::fs::remove_dir_all(&dir));
}
