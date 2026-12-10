//! `Ctrl+Z` 时 litemiyu 不是外面那层 shell 直接起的（2026-11-30 帮手九十五在 Mac 上碰到，和平台无关）：`sh -c 'litemiyu; …'`、
//! 不带 `exec` 的启动脚本。原来只给自己发 `SIGTSTP`，中间那层 `sh` 还在等它，shell 看这个作业没停，提示符不回来，终端卡在一个
//! 停住的程序手里。现在给自己所在的整个进程组发（同 vim、less）：中间那层跟着停，提示符回来；`fg` 以后整屏重画、能打字，退出
//! 以后中间那层接着跑完。

use std::time::{Duration, Instant};

use crate::foreground::{Outer, has, shell_up, state};
use crate::support::{Session, contains};

/// 外面那层 shell 起的、程序名以 `litemiyu` 开头的子孙（中间隔着一层 `sh`）：等它出现（至多 10 秒）。
fn wrapped_litemiyu(session: &Session) -> u32 {
    let top = session.pid().expect("有进程号");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let kin = crate::support::process::descendants(top);
        if let Some((pid, _)) = kin.iter().find(|(_, line)| {
            line.split_whitespace()
                .next()
                .and_then(|program| program.rsplit('/').next())
                .is_some_and(|program| program.starts_with("litemiyu"))
        }) {
            return *pid;
        }
        assert!(Instant::now() < deadline, "找不到 litemiyu：{kin:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 收尾：测试半路失败时 litemiyu 和中间那层 `sh` 可能停着，外面那层 shell 放掉时带不走它们。
struct Gone(Vec<u32>);

impl Drop for Gone {
    fn drop(&mut self) {
        for pid in &self.0 {
            if let Some(pid) = i32::try_from(*pid)
                .ok()
                .and_then(rustix::process::Pid::from_raw)
            {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
        }
    }
}

fn ctrl_z_inside_sh(outer: Outer) {
    let (session, _server) = shell_up(outer, Vec::new(), Vec::new());
    // 输出的记号是 `sh` 算出来的（`after-42`），敲的那一行回显出来的是 `$((6*7))`，认不错。
    session.type_text("sh -c '\"$LM\"; echo after-$((6*7))-✓'");
    session.press_enter();
    session.wait_for("❯", &format!("{outer:?}：输入框"));
    let lm = wrapped_litemiyu(&session);
    let parent = crate::support::process::table()
        .into_iter()
        .find(|(pid, _, _)| *pid == lm)
        .map(|(_, ppid, _)| ppid);
    let _gone = Gone([Some(lm), parent].into_iter().flatten().collect());
    session.type_text("草稿🙂");
    session.wait_for("❯ 草稿🙂", &format!("{outer:?}：打的字"));
    let mark = session.raw().len();
    session.press(b"\x1a");
    session.wait_until(&format!("{outer:?}：挂起以后提示符回来"), |s| {
        contains(&s.raw()[mark..], b"SH$ ")
    });
    assert_eq!(state(lm), Some('T'), "{outer:?}：litemiyu 停着");
    let mark = session.raw().len();
    session.type_text("fg");
    session.press_enter();
    session.wait_until(&format!("{outer:?}：fg 回来重进全屏"), |s| {
        contains(&s.raw()[mark..], b"\x1b[?1049h")
    });
    session.wait_for(
        "❯ 草稿🙂",
        &format!("{outer:?}：fg 回来整屏重画，打的字还在"),
    );
    session.type_text("x");
    session.wait_for("❯ 草稿🙂x", &format!("{outer:?}：fg 回来能打字"));
    for _ in 0.."草稿🙂x".chars().count() {
        session.press(b"\x7f");
    }
    session.wait_until(&format!("{outer:?}：删干净了"), |s| {
        !s.screen().contains("草稿🙂")
    });
    let mark = session.raw().len();
    session.type_text("/exit");
    session.press_enter();
    session.wait_until(&format!("{outer:?}：退出以后 sh 接着跑完"), |s| {
        contains(&s.raw()[mark..], "after-42-✓".as_bytes())
    });
}

#[test]
fn ctrl_z_under_a_wrapping_sh_gives_the_prompt_back_in_bash() {
    if has("bash") {
        ctrl_z_inside_sh(Outer::Bash);
    }
}

#[test]
fn ctrl_z_under_a_wrapping_sh_gives_the_prompt_back_in_zsh() {
    if has("zsh") {
        ctrl_z_inside_sh(Outer::Zsh);
    }
}
