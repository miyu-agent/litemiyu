//! 放提前敲的字的临时文件（`mktemp` 建的 `litemiyu-shellhook.<shell 的进程号>.XXXXXX`，2026-11-30 帮手九十七）：AI 答话的时候
//! 关了终端（shell 收到 `SIGHUP` 当场退出），脚本里答完以后删它的那几行跑不到，文件留在临时目录里。新起来的 shell 读脚本时
//! 照名字里的进程号认：建它的 shell 已经不在了的、属主是自己的删掉；还开着的 shell 的、名字里没有进程号的不动。

use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use super::real::{Kind, Real, within};
use super::stay::Runtime;
use crate::cli::{Home, serve, until};
use crate::replies::says;

/// 临时目录里这几样临时文件（不算找不到命令那条路挪过去的 `litemiyu-shellhook-typed.*`），照名字排好。
fn left(runtime: &Runtime) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&runtime.0)
        .map(|dir| {
            dir.filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .filter(|name| name.starts_with("litemiyu-shellhook."))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// 一个已经退出了的进程的进程号。
fn gone_pid() -> u32 {
    let mut child = std::process::Command::new("true")
        .spawn()
        .expect("起得了 true");
    let pid = child.id();
    child.wait().expect("等得到");
    pid
}

fn stale_files_of_gone_shells_are_swept(kind: Kind) {
    if !kind.here() {
        return;
    }
    let home = Home::new(None);
    let runtime = Runtime::new(&format!("lsw{}", &kind.name()[..1]));
    let dead = gone_pid();
    let alive = std::process::id();
    let names = [
        format!("litemiyu-shellhook.{dead}.Ab12Cd"),
        format!("litemiyu-shellhook.{dead}.Ab12Cd.redo"),
        format!("litemiyu-shellhook.{alive}.Zz99Yy"),
        "litemiyu-shellhook.Q1w2E3".to_string(),
        "litemiyu-shellhook-typed.终端😀".to_string(),
    ];
    for name in &names {
        std::fs::write(runtime.0.join(name), "").expect("写得进");
    }
    let shell = Real::start(&home, &runtime, kind, "");
    let mut kept: Vec<String> = std::fs::read_dir(&runtime.0)
        .expect("读得了")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("litemiyu-shellhook"))
        .collect();
    kept.sort();
    let mut want = names[2..].to_vec();
    want.sort();
    assert_eq!(
        kept, want,
        "{kind:?}：建它的 shell 不在了的删掉，开着的 shell 的、认不出进程号的、挪过去的字不动"
    );
    drop(shell);
}

#[test]
fn bash_sweeps_temp_files_left_by_gone_shells() {
    stale_files_of_gone_shells_are_swept(Kind::Bash);
}

#[test]
fn zsh_sweeps_temp_files_left_by_gone_shells() {
    stale_files_of_gone_shells_are_swept(Kind::Zsh);
}

#[test]
fn fish_sweeps_temp_files_left_by_gone_shells() {
    stale_files_of_gone_shells_are_swept(Kind::Fish);
}

/// 升级以前的写法（`mktemp -t litemiyu-shellhook.XXXXXX`，名字里没有进程号；Linux 上 `.` 加六个字母数字，macOS 上 `.XXXXXX.`
/// 加八个，另有 `.redo`）：属主是自己、超过一天没动过的删掉；刚动过的（还开着的旧 shell 答话时正用着）、名字对不上的、链接
/// 不动（2026-11-30 帮手一百零四）。
fn old_names_untouched_for_a_day_are_swept(kind: Kind) {
    if !kind.here() {
        return;
    }
    let home = Home::new(None);
    let runtime = Runtime::new(&format!("lso{}", &kind.name()[..1]));
    let two_days = Duration::from_secs(2 * 24 * 60 * 60);
    // （名字，往前拨多久，该不该删）
    let files = [
        ("litemiyu-shellhook.Q1w2E3", Some(two_days), true),
        ("litemiyu-shellhook.Q1w2E3.redo", Some(two_days), true),
        ("litemiyu-shellhook.XXXXXX.Ab3dEf9h", Some(two_days), true),
        (
            "litemiyu-shellhook.XXXXXX.Ab3dEf9h.redo",
            Some(two_days),
            true,
        ),
        ("litemiyu-shellhook.Zz99Yy", None, false),
        (
            "litemiyu-shellhook.Aa11Bb",
            Some(Duration::from_secs(23 * 60 * 60)),
            false,
        ),
        ("litemiyu-shellhook.Q1w2E", Some(two_days), false),
        ("litemiyu-shellhook.Q1w2E34", Some(two_days), false),
        ("litemiyu-shellhook.中文🙂", Some(two_days), false),
        ("litemiyu-shellhook.XXXXXX.Ab3dEf9", Some(two_days), false),
        ("litemiyu-shellhook.Q1w2E3.bak", Some(two_days), false),
    ];
    for (name, ago, _) in &files {
        let path = runtime.0.join(name);
        std::fs::write(&path, "提前敲的字🙂").expect("写得进");
        if let Some(ago) = ago {
            let file = std::fs::File::options()
                .write(true)
                .open(&path)
                .expect("打得开");
            file.set_modified(std::time::SystemTime::now() - *ago)
                .expect("改得了时刻");
        }
    }
    // 名字对得上、两天没动的链接：不删（也不跟过去）。
    let target = runtime.0.join("目标🙂.txt");
    std::fs::write(&target, "x").expect("写得进");
    let link = runtime.0.join("litemiyu-shellhook.Ln4Kk8");
    std::os::unix::fs::symlink(&target, &link).expect("建得了链接");
    let shell = Real::start(&home, &runtime, kind, "");
    let mut kept = left(&runtime);
    kept.sort();
    let mut want: Vec<String> = files
        .iter()
        .filter(|(_, _, doomed)| !doomed)
        .map(|(name, _, _)| (*name).to_string())
        .chain(["litemiyu-shellhook.Ln4Kk8".to_string()])
        .collect();
    want.sort();
    assert_eq!(
        kept, want,
        "{kind:?}：旧写法、一天没动的删掉，刚动过的、名字对不上的、链接不动"
    );
    assert!(target.exists(), "{kind:?}：链接指着的文件不动");
    drop(shell);
}

#[test]
fn bash_sweeps_old_style_temp_files_untouched_for_a_day() {
    old_names_untouched_for_a_day_are_swept(Kind::Bash);
}

#[test]
fn zsh_sweeps_old_style_temp_files_untouched_for_a_day() {
    old_names_untouched_for_a_day_are_swept(Kind::Zsh);
}

#[test]
fn fish_sweeps_old_style_temp_files_untouched_for_a_day() {
    old_names_untouched_for_a_day_are_swept(Kind::Fish);
}

/// 说 `said` 的时候（回答压着不来）关掉终端：留下的临时文件，下一个 shell 起来以后没有了。
fn closed_mid_answer_leaves_nothing(kind: Kind, said: &str, tag: &str) {
    if !kind.here() {
        return;
    }
    let server = serve(vec![Reply::stream(vec![
        Piece::HoldHead(Duration::from_secs(30)),
        Piece::Bytes(says(&["来不及印的回答🙂"]).into_bytes()),
    ])]);
    let home = Home::new(Some(&server.base_url));
    let runtime = Runtime::new(&format!("lc{tag}{}", &kind.name()[..1]));
    let mut shell = Real::start(&home, &runtime, kind, "");
    shell.typed(said);
    shell.enter();
    until("这一句交给了 AI", || server.talks().len() == 1);
    assert!(
        within(Duration::from_secs(20), || !left(&runtime).is_empty()),
        "{kind:?}：答话时有放提前敲的字的临时文件"
    );
    // 关终端：shell 收到 `SIGHUP`。
    let pid =
        rustix::process::Pid::from_raw(i32::try_from(shell.pid).expect("进程号")).expect("进程号");
    rustix::process::kill_process(pid, rustix::process::Signal::HUP).expect("发得了信号");
    assert!(
        within(Duration::from_secs(20), || !shell.alive()),
        "{kind:?}：收到 SIGHUP 的 shell 退出了"
    );
    eprintln!(
        "{kind:?}（{said}）：shell 退出以后临时目录里留着 {:?}",
        left(&runtime)
    );
    drop(shell);
    let next = Real::start(&home, &runtime, kind, "");
    assert_eq!(
        left(&runtime),
        Vec::<String>::new(),
        "{kind:?}（{said}）：下一个 shell 起来以后，答话时关掉的终端留下的临时文件没有了"
    );
    drop(next);
}

#[test]
fn bash_cleans_up_after_a_terminal_closed_mid_answer() {
    closed_mid_answer_leaves_nothing(Kind::Bash, "你好，说一句😀", "a");
    closed_mid_answer_leaves_nothing(Kind::Bash, "100%确定 你好😀", "n");
}

#[test]
fn zsh_cleans_up_after_a_terminal_closed_mid_answer() {
    closed_mid_answer_leaves_nothing(Kind::Zsh, "你好，说一句😀", "a");
    closed_mid_answer_leaves_nothing(Kind::Zsh, "100%确定 你好😀", "n");
}

#[test]
fn fish_cleans_up_after_a_terminal_closed_mid_answer() {
    closed_mid_answer_leaves_nothing(Kind::Fish, "你好，说一句😀", "a");
    closed_mid_answer_leaves_nothing(Kind::Fish, "100%确定 你好😀", "n");
}
