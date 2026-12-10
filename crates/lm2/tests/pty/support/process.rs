//! 看别的进程（2026-11-27 帮手三十九拆出来，`idle_quiet.rs`、`lifeline.rs`、`stdin_redirected.rs` 用）：花了多少 CPU、还在不在、
//! 起了哪些子孙。Linux 上照原来读 `/proc`；别的系统（macOS、BSD）没有 `/proc`，照 `ps` 取同样的东西（`ps` 的 `-o` 这几栏是
//! POSIX 写的，macOS、FreeBSD 自带的 `ps` 都认）。

use std::process::Command;

/// 进程一共花了多少 CPU（用户态加内核态，含所有线程），单位是百分之一秒（Linux 的时钟滴答也是这么长）。读不出的是 `None`
/// （进程已经没了）。
#[cfg(target_os = "linux")]
pub fn cpu_centis(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
}

/// 同上，照 `ps -o time=`（macOS、BSD 写成 `分:秒.百分之几秒`，前面可能还有 `天-时:`）。
#[cfg(not(target_os = "linux"))]
pub fn cpu_centis(pid: u32) -> Option<u64> {
    let out = Command::new("ps")
        .args(["-o", "time=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    parse_time(String::from_utf8_lossy(&out.stdout).trim())
}

/// `ps` 的 `time` 那一栏换成百分之一秒：`[[天-]时:]分:秒[.小数]`。
#[cfg_attr(
    target_os = "linux",
    allow(dead_code, reason = "Linux 上读 /proc，只有测试用它")
)]
pub fn parse_time(text: &str) -> Option<u64> {
    if text.is_empty() {
        return None;
    }
    let (days, rest) = match text.split_once('-') {
        Some((days, rest)) => (days.parse::<u64>().ok()?, rest),
        None => (0, text),
    };
    let (whole, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    let mut seconds = 0u64;
    for part in whole.split(':') {
        seconds = seconds * 60 + part.parse::<u64>().ok()?;
    }
    let centis = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<u64>().ok()? * 10,
        _ => fraction.get(..2)?.parse::<u64>().ok()?,
    };
    Some((days * 86400 + seconds) * 100 + centis)
}

/// 全部进程：进程号、父进程号、命令行（`ps -A -o pid=,ppid=,command=`）。
pub fn table() -> Vec<(u32, u32, String)> {
    let Ok(out) = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,command="])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let ppid = parts.next()?.parse().ok()?;
            Some((pid, ppid, parts.collect::<Vec<_>>().join(" ")))
        })
        .collect()
}

/// `pid` 起的全部子孙（不含它自己），连同命令行。
pub fn descendants(pid: u32) -> Vec<(u32, String)> {
    let all = table();
    let mut found: Vec<(u32, String)> = Vec::new();
    let mut parents = vec![pid];
    while let Some(parent) = parents.pop() {
        for (child, ppid, line) in &all {
            if *ppid == parent && !found.iter().any(|(p, _)| p == child) {
                found.push((*child, line.clone()));
                parents.push(*child);
            }
        }
    }
    found
}

/// `pid` 的子孙，再加上组长是其中一个的那几组里的别的进程（2026-11-28 帮手六十一）。命令放到后台的孙进程在它的父进程退出以后
/// 被系统收养（macOS 上是 `launchd`，Linux 上是 1 号或者收养孤儿的那个进程），照父进程号认不出，组号还是命令的（命令起在新的会话里、
/// 自成一组，`lm2-core/src/tools/shell/alone.rs`）。Linux 上的测试照 `/proc/<号>/cwd` 认，用不到它。
#[cfg_attr(
    target_os = "linux",
    allow(dead_code, reason = "Linux 上照 /proc 认，只有测试用它")
)]
pub fn kin(pid: u32) -> Vec<(u32, String)> {
    let Ok(out) = Command::new("ps")
        .args(["-A", "-o", "pid=,pgid=,command="])
        .output()
    else {
        return Vec::new();
    };
    let groups: Vec<(u32, u32, String)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let pgid = parts.next()?.parse().ok()?;
            Some((pid, pgid, parts.collect::<Vec<_>>().join(" ")))
        })
        .collect();
    let mut found = descendants(pid);
    let leaders: Vec<u32> = found.iter().map(|(p, _)| *p).collect();
    for (p, pgid, line) in groups {
        if p != pid && leaders.contains(&pgid) && !found.iter().any(|(q, _)| *q == p) {
            found.push((p, line));
        }
    }
    found
}

/// `pids` 里还在的（照 [`table`]；还没被收走的僵尸也算在里面）。
pub fn still_running(pids: &[(u32, String)]) -> Vec<(u32, String)> {
    let all = table();
    pids.iter()
        .filter(|(pid, _)| all.iter().any(|(p, _, _)| p == pid))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn ps_times_read_as_centiseconds() {
        assert_eq!(super::parse_time("0:00.03"), Some(3));
        assert_eq!(super::parse_time("1:02.5"), Some(6250));
        assert_eq!(super::parse_time("00:00:07"), Some(700));
        assert_eq!(super::parse_time("1-00:00:00"), Some(8_640_000));
        assert_eq!(super::parse_time(""), None);
    }

    /// 照 `ps` 认得出自己起的子进程，它收掉以后就不在了（Linux 上也跑，`lifeline.rs` 在别的系统上照它认）。
    #[test]
    fn ps_finds_a_child_and_sees_it_gone() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("起得了 sleep");
        let pid = child.id();
        let found = super::descendants(std::process::id());
        assert!(
            found
                .iter()
                .any(|(p, line)| *p == pid && line.contains("sleep 30")),
            "{found:?}"
        );
        let mine: Vec<(u32, String)> = found.into_iter().filter(|(p, _)| *p == pid).collect();
        assert_eq!(super::still_running(&mine).len(), 1);
        child.kill().expect("杀得了");
        child.wait().expect("收得了");
        assert!(super::still_running(&mine).is_empty());
    }

    /// 父进程退出、被系统收养的孙进程照组号认得出：外面一层 `sh` 自成一组，里面一层 `sh` 把 `sleep` 放到后台就退出。
    #[test]
    fn kin_finds_an_orphan_by_its_group() {
        use std::io::{BufRead, Write};
        use std::os::unix::process::CommandExt;
        let mut outer = std::process::Command::new("sh")
            .args(["-c", "sh -c 'sleep 29 >/dev/null & echo $!'; read x"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("起得了 sh");
        let mut line = String::new();
        std::io::BufReader::new(outer.stdout.take().expect("有输出"))
            .read_line(&mut line)
            .expect("读得到");
        let orphan: u32 = line.trim().parse().expect("进程号");
        let by_parent = super::descendants(std::process::id());
        let by_group = super::kin(std::process::id());
        let _ = std::process::Command::new("kill")
            .arg(orphan.to_string())
            .status();
        let _ = outer.stdin.take().expect("有输入").write_all(b"\n");
        outer.wait().expect("收得了");
        assert!(
            !by_parent.iter().any(|(p, _)| *p == orphan),
            "照父进程号认不出：{by_parent:?}"
        );
        assert!(
            by_group
                .iter()
                .any(|(p, line)| *p == orphan && line.contains("sleep 29")),
            "{by_group:?}"
        );
    }
}
