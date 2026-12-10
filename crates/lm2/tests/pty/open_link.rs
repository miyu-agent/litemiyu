//! 点链接时起的打开程序（`src/open.rs`，2026-11-27 帮手六十）：起在新的会话里，没有控制终端，标准输入、输出、错误都是空设备，
//! 退出以后有人收尸。假的打开程序（Linux 上 `xdg-open`、macOS 上 `open`，放在 `PATH` 前面的 `/bin/sh` 脚本）记下自己的进程号、
//! 进程组、`ps` 的状态（带 `s` 的是会话的头）、控制终端、三个标准描述符是不是空设备；Linux 上另照 `/proc` 记会话号、控制终端那两格、
//! 描述符指到哪里。不起真的浏览器。2026-11-28 帮手六十一改成两边都跑（原来只在 Linux 上跑，照 `/proc` 读）。

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::replies::says;
use crate::support::{Options, Session, served};

/// `/proc/<号>/stat` 里括号后面的那几格（第 3 格起：状态、父进程、组、会话、控制终端……）；没有了的是 `None`。
#[cfg(target_os = "linux")]
fn stat(pid: &str) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = text.rsplit_once(')')?;
    Some(rest.split_whitespace().map(str::to_owned).collect())
}

/// 打开程序的名字（`src/open.rs` 的 `opener`）。
const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

/// 假的打开程序：看三个标准描述符是不是空设备（`-ef` 比设备号和节点号，`/dev/fd/<号>` 两边都有），记下自己的进程号、组、
/// `ps` 的状态、tty、收到的参数；Linux 上另记 `/proc` 的那几格（都在输出改道到记录文件以前取）。先写到旁边再改名，读的一方
/// 读到的是整份。再往标准输出、错误各写一句：没接到空设备的话会落在全屏界面上。
fn script(log: &std::path::Path) -> String {
    const BODY: &str = r#"#!/bin/sh
for f in 0 1 2; do if [ /dev/fd/$f -ef /dev/null ]; then eval "null$f=yes"; else eval "null$f=no"; fi; done
sid=; tty=; fd0=; fd1=; fd2=
if [ -r /proc/$$/stat ]; then
  rest=$(sed 's/.*) //' /proc/$$/stat)
  sid=$(echo $rest | cut -d' ' -f4); tty=$(echo $rest | cut -d' ' -f5)
  fd0=$(readlink /proc/$$/fd/0); fd1=$(readlink /proc/$$/fd/1); fd2=$(readlink /proc/$$/fd/2)
fi
printf '%s\n' "pid=$$" "pgid=$(ps -o pgid= -p $$ | tr -d ' ')" "stat=$(ps -o stat= -p $$ | tr -d ' ')" \
  "ps_tty=$(ps -o tty= -p $$ | tr -d ' ')" "null0=$null0" "null1=$null1" "null2=$null2" "url=$1" \
  "sid=$sid" "tty=$tty" "fd0=$fd0" "fd1=$fd1" "fd2=$fd2" > 'LOG.part'
mv 'LOG.part' 'LOG'
echo open-noise-out
echo open-noise-err >&2
"#;
    BODY.replace("LOG", &log.display().to_string())
}

#[test]
fn a_clicked_link_opens_in_its_own_session_without_our_terminal() {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "lm-open-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(dir.join("bin")).expect("建得了目录");
    let log = dir.join("log");
    let script_path = dir.join("bin").join(OPENER);
    std::fs::write(&script_path, script(&log)).expect("写得进");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
            .expect("改得了权限");
    }
    let path = format!("{}:/usr/bin:/bin", dir.join("bin").display());
    let options = Options {
        more_env: vec![("PATH".into(), OsString::from(path))],
        ..Options::default()
    };
    let server = served(vec![says(&["官网 https://example.invalid/page 在这里。"])]);
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("给个链接");
    session.press_enter();
    let screen = session.wait_for("https://example.invalid/page", "回答里的链接");
    let (row, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("https://example.invalid/page"))
        .expect("链接那一行");
    let col = line[..line.find("https://").expect("在这一行")]
        .chars()
        .count();
    session.click(
        u16::try_from(col + 4).expect("列"),
        u16::try_from(row).expect("行"),
    );
    session.wait_until("假的 xdg-open 记下了", |_| log.exists());
    let said: Vec<(String, String)> = std::fs::read_to_string(&log)
        .expect("读得了")
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
        .collect();
    let get = |key: &str| {
        said.iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    assert_eq!(get("url"), "https://example.invalid/page", "{said:?}");
    // 自成一组、是新会话的头（会话号就是它自己的进程号，不会是我们的）、没有控制终端、三个标准描述符都是空设备。
    assert_eq!(get("pgid"), get("pid"), "自成一组：{said:?}");
    assert!(get("stat").contains('s'), "自己是新会话的头：{said:?}");
    assert!(
        matches!(get("ps_tty").as_str(), "?" | "??"),
        "没有控制终端：{said:?}"
    );
    for fd in ["null0", "null1", "null2"] {
        assert_eq!(get(fd), "yes", "{fd}：{said:?}");
    }
    #[cfg(target_os = "linux")]
    {
        let ours = stat(&session.pid().expect("有进程号").to_string()).expect("在跑");
        assert_ne!(
            get("sid"),
            ours[3],
            "和我们不在一个会话：{said:?}，我们 {ours:?}"
        );
        assert_eq!(get("sid"), get("pid"), "自己是新会话的头：{said:?}");
        assert_eq!(get("tty"), "0", "没有控制终端：{said:?}");
        for fd in ["fd0", "fd1", "fd2"] {
            assert_eq!(get(fd), "/dev/null", "{fd}：{said:?}");
        }
    }
    // 退出以后有人收尸（不留僵尸）：`ps -A` 里没有它了（没收的僵尸 `ps -A` 也列）。
    let pid: u32 = get("pid").parse().expect("进程号");
    let mine = [(pid, String::new())];
    session.wait_until("打开程序退出、收了尸", |_| {
        crate::support::process::still_running(&mine).is_empty()
    });
    assert!(
        !session.screen().contains("open-noise"),
        "打开程序的输出没落在屏幕上：\n{}",
        session.screen()
    );
    drop(session);
    let _ = std::fs::remove_dir_all(&dir);
}
