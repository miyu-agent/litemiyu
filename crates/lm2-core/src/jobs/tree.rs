//! 停一条命令时连它另开会话逃出那一组的子孙一起停（2026-12-04 帮手六十五，AD-55，只在 Android 的程序和本机的测试里编）：命令在自己
//! 的会话里自成一组，停的时候整组杀掉；命令里 `setsid` 另开会话的进程不在这一组里。手机上的 Linux 环境里命令经 PRoot 起，PRoot 被
//! 整组杀掉以后，它跟踪着的、另开了会话的进程脱离跟踪接着跑（模拟器实测：`setsid sleep 70` 停了以后还在）。所以整组杀以前，先照
//! `/proc/<进程号>/stat` 的父进程号找出组长底下的全部子孙杀掉（这时树还连着）。应用自己的进程在 `/proc` 里只看得到自己的，读一遍
//! 很快。

use rustix::process::{Pid, Signal, kill_process};

/// `/proc` 里每个进程的（进程号，父进程号）。读不了的跳过。
fn parents() -> Vec<(i32, i32)> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let pid: i32 = e.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
            let ppid = stat.rsplit_once(") ")?.1.split(' ').nth(1)?.parse().ok()?;
            Some((pid, ppid))
        })
        .collect()
}

/// 进程 `root` 底下的全部子孙（不含它自己），先近后远。
pub(crate) fn below(root: i32, all: &[(i32, i32)]) -> Vec<i32> {
    let mut found = vec![root];
    let mut at = 0;
    while at < found.len() {
        let parent = found[at];
        found.extend(
            all.iter()
                .filter(|(_, p)| *p == parent)
                .map(|(pid, _)| *pid),
        );
        at += 1;
    }
    found.remove(0);
    found
}

/// 杀掉组长 `group` 底下的全部子孙（整组杀以前调）。
pub(crate) fn kill_below(group: u32) {
    let Ok(root) = i32::try_from(group) else {
        return;
    };
    for pid in below(root, &parents()) {
        if let Some(pid) = Pid::from_raw(pid) {
            let _ = kill_process(pid, Signal::KILL);
        }
    }
}

#[cfg(test)]
mod tests {
    /// 子孙照父进程号连起来，先近后远，不含自己，别的树上的不算。
    #[test]
    fn descendants_follow_parent_links() {
        let all = [(10, 1), (11, 10), (12, 11), (13, 10), (20, 1), (21, 20)];
        assert_eq!(super::below(10, &all), vec![11, 13, 12]);
        assert!(super::below(99, &all).is_empty());
    }

    /// 真的：一个 sh 在后台用 setsid 另开会话起 sleep，杀它底下的以后 sleep 没了。
    #[test]
    #[cfg(target_os = "linux")]
    fn a_setsid_child_is_killed_too() {
        use std::io::Read;
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", "setsid sleep 300 & echo $!; wait"]);
        c.stdout(std::process::Stdio::piped());
        let mut child = c.spawn().expect("起得来");
        let mut out = child.stdout.take().expect("有输出");
        let mut first = [0u8; 16];
        let n = out.read(&mut first).expect("读得到");
        let pid = String::from_utf8_lossy(&first[..n]).trim().to_owned();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(std::path::Path::new(&format!("/proc/{pid}")).exists());
        super::kill_below(child.id());
        let _ = child.kill();
        let _ = child.wait();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let gone = || {
            std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |s| {
                s.rsplit_once(") ").is_some_and(|(_, r)| r.starts_with('Z'))
            })
        };
        while !gone() {
            assert!(std::time::Instant::now() < until, "{pid} 还在");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
