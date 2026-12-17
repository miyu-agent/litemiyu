//! `apply_patch` 的峰值内存（CT-2，照 `edit/tests_peak.rs` 的 ED-1、ED-3 两条改写）：量法同那里（子进程里跑，动之前清峰值，看
//! `VmHWM` 涨了多少）。补丁拼的是原来 `edit` 的那一套（[`crate::tools::patch::splice`]），改一处、改很多块，峰值都只多文件一样大的几份。

use std::path::Path;

use super::quoted;
use crate::fs::tests::Scratch;
use crate::tools::run_in;

fn status_kb(field: &str) -> usize {
    let status = std::fs::read_to_string("/proc/self/status").expect("读得了 status");
    status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse().ok())
        .expect("有这一项")
}

/// 在子进程里跑这一条；交回 `true` 的是父进程，子进程跑过、过了。
fn in_child(name: &str, probe: &str) -> bool {
    if std::env::var_os(probe).is_some() {
        return false;
    }
    let child = std::process::Command::new(std::env::current_exe().expect("找得到自己"))
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(probe, "1")
        .output()
        .expect("起得了子进程");
    let said = String::from_utf8_lossy(&child.stdout).into_owned()
        + &String::from_utf8_lossy(&child.stderr);
    assert!(child.status.success(), "{:?}\n{said}", child.status);
    assert!(said.contains("1 passed"), "子进程真跑了这一条：{said}");
    true
}

/// 在 `dir` 里写 `bytes`，照 `patch` 改一次：交回峰值涨了多少字节，和改完的文件。补丁的参数先备好，不算进去。
fn grown(dir: &Path, bytes: Vec<u8>, patch: &str) -> (usize, Vec<u8>) {
    let path = dir.join("big.txt");
    std::fs::write(&path, &bytes).unwrap();
    drop(bytes);
    let args = format!("{{\"patch\":{}}}", quoted(patch));
    let before = status_kb("VmRSS:");
    std::fs::write("/proc/self/clear_refs", "5").expect("清得了峰值");
    let done = run_in("apply_patch", &args, dir, &|| false, None);
    let peak = status_kb("VmHWM:");
    assert!(done.ok, "{}", done.output);
    (
        peak.saturating_sub(before) * 1024,
        std::fs::read(&path).unwrap(),
    )
}

/// 2 MiB 的短行 CRLF 文件只改开头一处（ED-3 的样本）、一个中文和表情结尾 CRLF、LF 混着的文件：峰值增量小于文件的 6 倍。
#[test]
fn a_crlf_file_does_not_keep_an_item_per_line() {
    const PROBE: &str = "LITEMIYU_TEST_CT2_CRLF_PROBE";
    if in_child(
        "tools::patch::tests::peak::a_crlf_file_does_not_keep_an_item_per_line",
        PROBE,
    ) {
        return;
    }
    let s = Scratch::new("patch-peak-crlf");
    let body = "x\r\n".repeat(700_000);
    for (text, hunk, want) in [
        (
            format!("MARK\r\n{body}"),
            "@@\n-MARK\n+NEW!\n x\n",
            format!("NEW!\r\n{body}"),
        ),
        (
            format!("{}中文\r\n结尾😀", "中\r\n文\n😀\r\n".repeat(150_000)),
            "@@\n 中文\n-结尾😀\n+末尾🙂\n",
            format!("{}中文\r\n末尾🙂", "中\r\n文\n😀\r\n".repeat(150_000)),
        ),
    ] {
        let size = text.len();
        let patch = format!("*** Begin Patch\n*** Update File: big.txt\n{hunk}*** End Patch\n");
        let (grew, after) = grown(&s.0, text.into_bytes(), &patch);
        assert!(after == want.as_bytes(), "改出来的不对");
        assert!(
            grew < 6 * size,
            "文件 {size} 字节，峰值多了 {grew} 字节（{} 倍）",
            grew / size.max(1)
        );
    }
}

/// 一个补丁两千块，改一个 1 MiB 的文件（每五百多字节一块）：峰值增量小于文件和补丁加起来的 8 倍，不随块数放大。
#[test]
fn many_hunks_do_not_keep_a_copy_per_hunk() {
    const PROBE: &str = "LITEMIYU_TEST_CT2_MANY_PROBE";
    if in_child(
        "tools::patch::tests::peak::many_hunks_do_not_keep_a_copy_per_hunk",
        PROBE,
    ) {
        return;
    }
    let s = Scratch::new("patch-peak-many");
    let lines: Vec<String> = (0..20_000)
        .map(|i| format!("行{i:05} 内容内容内容😀 a,a,a,a\n"))
        .collect();
    let text: String = lines.concat();
    let mut patch = String::from("*** Begin Patch\n*** Update File: big.txt\n");
    let mut want = String::with_capacity(text.len());
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim_end();
        if i % 10 == 3 {
            let new = line.replace("a,a", "b;b");
            patch.push_str(&format!("@@\n-{line}\n+{new}\n"));
            want.push_str(&new);
        } else {
            want.push_str(line);
        }
        want.push('\n');
    }
    patch.push_str("*** End Patch\n");
    let size = text.len() + patch.len();
    let (grew, after) = grown(&s.0, text.into_bytes(), &patch);
    assert!(after == want.as_bytes(), "改出来的不对");
    assert!(
        grew < 8 * size,
        "文件和补丁 {size} 字节，峰值多了 {grew} 字节（{} 倍）",
        grew / size.max(1)
    );
}
