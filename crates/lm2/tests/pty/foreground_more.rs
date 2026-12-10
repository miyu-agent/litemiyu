//! 终端的前台（2026-11-27 帮手五十五，续 `foreground.rs`）：只有「我们拿着前台、一直在跑的时候丢的」才拿回来。人用 `&`、`bg`
//! 把 litemiyu 放到后台、又在前台开着别的程序（这里用 `cat`）时，前台一直归那个程序，litemiyu 照原来的规矩停住；被 `SIGCONT`
//! 继续了也一样。同一个 shell 里两个 litemiyu：前台那个拿回自己的前台，挂着的那个不受影响。起不了拿回前台的帮手时，屏幕上
//! 留一句说明，收到 `SIGTERM` 照常退。

use std::time::{Duration, Instant};

use crate::foreground::{Outer, Run, has, litemiyu_pid, shell_up, start_with, state, still_usable};
use crate::replies::{calls, says};
use crate::support::{Session, contains};

/// 外面那层 shell 起的、程序名以 `name` 开头的进程（`LITEMIYU_PTY_BIN` 指的程序可能叫 `litemiyu-…`）（不算 `except` 里的）：等它出现（至多 10 秒）。
fn child_named(session: &Session, name: &str, except: &[u32]) -> u32 {
    let top = session.pid().expect("有进程号");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let table = crate::support::process::table();
        if let Some((pid, _, _)) = table.iter().find(|(pid, ppid, line)| {
            *ppid == top
                && !except.contains(pid)
                && line
                    .split_whitespace()
                    .next()
                    .and_then(|program| program.rsplit('/').next())
                    .is_some_and(|program| program.starts_with(name))
        }) {
            return *pid;
        }
        assert!(Instant::now() < deadline, "找不到 {name}：{table:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 等 `pid` 停住（`T`），至多 30 秒。
fn wait_stopped(session: &Session, pid: u32, what: &str) {
    session.wait_until(what, |_| state(pid) == Some('T'));
}

/// 前台的 `cat` 照常：打一行它原样印回来（终端回显一遍、`cat` 印一遍），它没被停住、没退出（读终端得了 `EIO` 的会退出）。
fn cat_still_owns_the_terminal(session: &Session, cat: u32, what: &str) {
    let mark = session.raw().len();
    session.type_text("hello-cat");
    session.press_enter();
    session.wait_until(&format!("{what}：cat 印回打的那一行"), |s| {
        let raw = s.raw();
        let after = &raw[mark..];
        after.windows(9).filter(|w| *w == b"hello-cat").count() >= 2
    });
    assert!(
        !matches!(state(cat), Some('T' | 'Z') | None),
        "{what}：cat 被停住或者退出了（{:?}）：\n{}",
        state(cat),
        session.screen()
    );
}

/// 杀掉 `pid`（收尾：外面那层 shell 放掉时不会带走它）。
fn kill(pid: u32) {
    if let Some(pid) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
    }
}

const OUTERS: [Outer; 2] = [Outer::Zsh, Outer::Bash];

/// 测试的口子（`lm2-core/src/tools/shell/alone.rs`）：工具起的命令照第二层以前那样起在我们的会话里、自成一组，抢得了前台，用来管
/// 第一层（`term/front.rs`）留下当保险的那一路。
const SAME_SESSION: (&str, &str) = ("LITEMIYU_TEST_SAME_SESSION", "1");

fn outer_present(outer: Outer) -> bool {
    has(if outer == Outer::Zsh { "zsh" } else { "bash" })
}

/// `litemiyu &` 起在后台，前台跑着 `cat`：litemiyu 起来时前台不是它的，照原来的规矩停住，不从 `cat` 手里抢。
#[test]
fn started_in_the_background_it_leaves_the_foreground_program_alone() {
    for outer in OUTERS.into_iter().filter(|o| outer_present(*o)) {
        let (session, _server) = shell_up(outer, Vec::new(), Vec::new());
        // 等一秒再起：`cat` 先到前台，litemiyu 起来时前台已经是 `cat` 的了。
        session.type_text("( sleep 1; exec \"$LM\" ) &");
        session.press_enter();
        session.type_text("cat");
        session.press_enter();
        let cat = child_named(&session, "cat", &[]);
        let lm = child_named(&session, "litemiyu", &[cat]);
        wait_stopped(
            &session,
            lm,
            &format!("{outer:?}：后台的 litemiyu 碰终端时停住"),
        );
        cat_still_owns_the_terminal(&session, cat, &format!("{outer:?} litemiyu &"));
        // 再等一会儿：litemiyu 一直停着，前台一直是 cat 的。
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(state(lm), Some('T'), "{outer:?}：litemiyu 一直停着");
        cat_still_owns_the_terminal(&session, cat, &format!("{outer:?} litemiyu &，过一会儿"));
        kill(lm);
        kill(cat);
    }
}

/// `Ctrl+Z` 挂起以后前台跑 `cat`，再从外面给 litemiyu 发 `SIGCONT`：它不从 `cat` 手里抢，碰终端时照原来的规矩停住。
#[test]
fn continued_in_the_background_it_leaves_the_foreground_program_alone() {
    for outer in OUTERS.into_iter().filter(|o| outer_present(*o)) {
        let (session, _server) = shell_up(outer, Vec::new(), Vec::new());
        session.type_text("\"$LM\"");
        session.press_enter();
        session.wait_for("❯", &format!("{outer:?}：输入框"));
        let lm = litemiyu_pid(&session);
        let mark = session.raw().len();
        session.press(b"\x1a");
        session.wait_until(&format!("{outer:?}：挂起以后提示符回来"), |s| {
            contains(&s.raw()[mark..], b"SH$ ")
        });
        session.type_text("cat");
        session.press_enter();
        let cat = child_named(&session, "cat", &[lm]);
        let pid =
            rustix::process::Pid::from_raw(i32::try_from(lm).expect("进程号")).expect("不是 0");
        rustix::process::kill_process(pid, rustix::process::Signal::CONT).expect("发得了 SIGCONT");
        // 继续以后它回全屏要改终端模式：前台是 cat 的，内核让它停住。
        wait_stopped(
            &session,
            lm,
            &format!("{outer:?}：被继续的 litemiyu 碰终端时又停住"),
        );
        cat_still_owns_the_terminal(&session, cat, &format!("{outer:?} SIGCONT 以后"));
        kill(lm);
        kill(cat);
    }
}

/// 同一个 shell 里两个 litemiyu：一个 `Ctrl+Z` 挂着，另一个在前台让模型跑 `zsh -lic`：前台那个拿回自己的前台、照常能用，
/// 挂着的那个一直停着。命令照原来那样起在我们的会话里（[`SAME_SESSION`]），才抢得了前台；另跑一遍平常的（新的会话里，抢不了）。
#[test]
fn two_in_one_shell_each_keeps_its_own() {
    if !has("zsh") {
        return;
    }
    let envs = [vec![SAME_SESSION], Vec::new()];
    for (outer, env) in OUTERS
        .into_iter()
        .filter(|o| outer_present(*o))
        .flat_map(|o| envs.clone().map(|e| (o, e)))
    {
        let arguments = r#"{"command":"zsh -lic 'sleep 1; echo OUT-OK'","description":"T"}"#;
        let (session, server) = shell_up(
            outer,
            vec![calls("shell", arguments), says(&["好的。"])],
            env,
        );
        session.type_text("\"$LM\"");
        session.press_enter();
        session.wait_for("❯", &format!("{outer:?}：头一个的输入框"));
        let first = litemiyu_pid(&session);
        let mark = session.raw().len();
        session.press(b"\x1a");
        session.wait_until(&format!("{outer:?}：头一个挂起"), |s| {
            contains(&s.raw()[mark..], b"SH$ ")
        });
        session.type_text("\"$LM\"");
        session.press_enter();
        session.wait_for("❯", &format!("{outer:?}：第二个的输入框"));
        let second = child_named(&session, "litemiyu", &[first]);
        let run = Run {
            session,
            pid: second,
            server,
        };
        run.session.type_text("go");
        run.session.press_enter();
        run.session
            .wait_for("好的。", &format!("{outer:?}：第二个的回答"));
        still_usable(&run, &format!("{outer:?} 两个里前台的那个"));
        assert_eq!(state(first), Some('T'), "{outer:?}：挂着的那个一直停着");
        kill(first);
    }
}

/// 外部编辑器的替身：交互式的 zsh 把自己的组设成终端的前台，再把自己 `kill -9`，前台留给一个已经没有进程的组。工具起的命令起在
/// 新的会话里以后（2026-11-27 帮手五十九）抢不了前台了，第一层（`term/front.rs`）还管着的就是我们会话里的这些子进程：编辑器要拿着
/// 终端，起在我们这一组里。`"$1"`（要编辑的文件）被 `#` 当成注释。
const STEALING_EDITOR: &str = "zsh -f -i -c 'kill -9 $$' #";

/// 照 `outer` 起 litemiyu（`env` 另设），`Ctrl+G` 开外部编辑器（[`STEALING_EDITOR`]）。交回会话、litemiyu 的进程号、按 `Ctrl+G`
/// 以前屏幕上的字节数。
fn editor_steals(outer: Outer, env: Vec<(&'static str, &'static str)>) -> (Run, usize) {
    let mut env = env;
    env.push(("VISUAL", STEALING_EDITOR));
    let (session, server) = shell_up(outer, Vec::new(), env);
    if outer != Outer::Direct {
        session.type_text("\"$LM\"");
        session.press_enter();
    }
    session.wait_for("❯", &format!("{outer:?}：输入框"));
    let pid = litemiyu_pid(&session);
    let mark = session.raw().len();
    session.press(b"\x07");
    (
        Run {
            session,
            pid,
            server,
        },
        mark,
    )
}

/// 编辑器抢了前台、没还就没了：编辑器退出以后拿回前台，照常能用。起不了帮手时见
/// [`an_editor_that_keeps_the_foreground_without_a_helper_says_why_and_quits_on_sigterm`]。
#[test]
fn an_editor_that_leaves_the_foreground_elsewhere_is_taken_back() {
    if !has("zsh") {
        return;
    }
    for outer in [Outer::Direct, Outer::Zsh, Outer::Bash] {
        if outer == Outer::Bash && !has("bash") {
            continue;
        }
        let (run, mark) = editor_steals(outer, Vec::new());
        // 编辑器开着时打的字归编辑器：等它退出、我们回全屏重画完再打。
        run.session
            .wait_until(&format!("{outer:?}：编辑器退出以后重画"), |s| {
                contains(&s.raw()[mark..], "❯".as_bytes())
            });
        still_usable(&run, &format!("{outer:?} 编辑器抢了前台"));
    }
}

/// 起不了拿回前台的帮手（测试的口子指一个不存在的 shell）：命令抢了前台以后屏幕上留一句说明，收到 `SIGTERM` 照常还原终端、退出。
/// 命令起在新的会话里以后抢不了前台（2026-11-27 帮手五十九），这一条用测试的口子 [`SAME_SESSION`] 让命令照原来那样起在我们的会话
/// 里，管着第一层留下当保险的那一路。
#[test]
fn without_a_helper_it_says_why_and_still_quits_on_sigterm() {
    if !has("zsh") {
        return;
    }
    for outer in [Outer::Direct, Outer::Zsh] {
        let run = start_with(
            outer,
            r#"{"command":"zsh -lic true","description":"T"}"#,
            vec![says(&["好的。"])],
            vec![("LITEMIYU_TEST_HELPER_SH", "/nonexistent/sh"), SAME_SESSION],
        );
        let mark = run.session.raw().len();
        run.session.type_text("go");
        run.session.press_enter();
        run.session.wait_for("好的。", &format!("{outer:?}：回答"));
        run.session
            .wait_until(&format!("{outer:?}：留下的说明"), |s| {
                contains(&s.raw()[mark..], b"could not be taken back")
            });
        assert_ne!(state(run.pid), Some('T'), "{outer:?}：没被停住");
        // 拿不回来以后不空转（2026-11-28 帮手九十，LM-47）：原来起不了帮手的那个子进程退出的 `SIGCHLD` 再起下一个，一秒一千来个、
        // 占满一个核。2 秒里程序自己用的 CPU 不到 0.2 秒。
        let cpu = || crate::support::process::cpu_centis(run.pid).expect("读得到 CPU");
        let before_cpu = cpu();
        std::thread::sleep(Duration::from_secs(2));
        let used = cpu() - before_cpu;
        assert!(
            used <= 20,
            "{outer:?}：拿不回前台以后 2 秒里用了 {used}0 毫秒 CPU"
        );
        let leave = b"\x1b[?1049l";
        let before = run.session.raw().len();
        let pid = rustix::process::Pid::from_raw(i32::try_from(run.pid).expect("进程号"))
            .expect("不是 0");
        rustix::process::kill_process(pid, rustix::process::Signal::TERM).expect("发得了 SIGTERM");
        run.session
            .wait_until(&format!("{outer:?}：收到 SIGTERM 退出"), |_| {
                matches!(state(run.pid), None | Some('Z'))
            });
        // 进程没了的时候，它最后写的字节可能还在伪终端里没读出来（读屏的线程在负载下慢一拍，2026-11-27 负载 27～36 下连跑 50 遍量到
        // 100 次里 2 次：进程退出时还没读到、二十几毫秒以后读到）：等读到，上限照别的等。
        run.session
            .wait_until(&format!("{outer:?}：退出前离开了备用屏"), |s| {
                contains(&s.raw()[before..], leave)
            });
    }
}

/// 编辑器抢了前台没还、又起不了拿回前台的帮手（2026-11-27 帮手六十）：原来 `terminal.rs` 的 `edit` 进不了原始模式就提前交回，读按键
/// 的线程一直停着，屏幕空白、按键没反应、`SIGTERM` 也不退。现在整屏重画（输入框回来了）、最下面一行留那句拿不回来的说明，收到
/// `SIGTERM` 照常离开备用屏、退出。
#[test]
fn an_editor_that_keeps_the_foreground_without_a_helper_says_why_and_quits_on_sigterm() {
    if !has("zsh") {
        return;
    }
    for outer in [Outer::Direct, Outer::Zsh] {
        let (run, mark) =
            editor_steals(outer, vec![("LITEMIYU_TEST_HELPER_SH", "/nonexistent/sh")]);
        run.session.wait_until(
            &format!("{outer:?}：编辑器退出以后留下的说明"),
            |s| contains(&s.raw()[mark..], b"could not be taken back"),
        );
        // 说明是在整屏重画以后写的：屏幕上看得到输入框，也看得到说明。
        run.session.wait_until(
            &format!("{outer:?}：输入框和说明都在屏幕上"),
            |s| {
                let screen = s.screen();
                screen.contains('❯') && screen.contains("could not be taken back")
            },
        );
        assert_ne!(state(run.pid), Some('T'), "{outer:?}：没被停住");
        let leave = b"\x1b[?1049l";
        let before = run.session.raw().len();
        let pid = rustix::process::Pid::from_raw(i32::try_from(run.pid).expect("进程号"))
            .expect("不是 0");
        rustix::process::kill_process(pid, rustix::process::Signal::TERM).expect("发得了 SIGTERM");
        run.session
            .wait_until(&format!("{outer:?}：收到 SIGTERM 退出"), |_| {
                matches!(state(run.pid), None | Some('Z'))
            });
        run.session
            .wait_until(&format!("{outer:?}：退出前离开了备用屏"), |s| {
                contains(&s.raw()[before..], leave)
            });
    }
}

/// `Ctrl+Z`、`bg`（后台的 litemiyu 碰终端时照原来的规矩停住）、再 `fg`：回来整屏重画、能打字。macOS 上原来回来时改终端模式那一下
/// 交回 `EINTR`，程序当成出错退出了（2026-11-27 在 Mac 上量到，底 `e3ab6a8` 也是）。
#[test]
fn bg_then_fg_comes_back_whole() {
    for outer in OUTERS.into_iter().filter(|o| outer_present(*o)) {
        let (session, _server) = shell_up(outer, Vec::new(), Vec::new());
        session.type_text("\"$LM\"");
        session.press_enter();
        session.wait_for("❯", &format!("{outer:?}：输入框"));
        let lm = litemiyu_pid(&session);
        let mark = session.raw().len();
        session.press(b"\x1a");
        session.wait_until(&format!("{outer:?}：挂起以后提示符回来"), |s| {
            contains(&s.raw()[mark..], b"SH$ ")
        });
        session.type_text("bg");
        session.press_enter();
        wait_stopped(&session, lm, &format!("{outer:?}：bg 以后碰终端时停住"));
        let mark = session.raw().len();
        session.type_text("fg");
        session.press_enter();
        session.wait_until(&format!("{outer:?}：fg 回来重进全屏"), |s| {
            contains(&s.raw()[mark..], b"\x1b[?1049h")
        });
        session.wait_for("❯", &format!("{outer:?}：fg 回来的输入框"));
        session.type_text("xyz");
        session.wait_for("❯ xyz", &format!("{outer:?}：fg 回来能打字"));
        assert!(
            !matches!(state(lm), None | Some('Z' | 'T')),
            "{outer:?}：fg 回来以后还在跑"
        );
        kill(lm);
    }
}
