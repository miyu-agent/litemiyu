//! 读剪贴板：按平台挑命令，第一个读得到的算数，卡住的放弃。

use std::time::{Duration, Instant};

use super::{Os, candidates};
use super::{Unreadable, read_with};

fn names(list: &[(&str, &[&str])]) -> Vec<String> {
    list.iter().map(|(cmd, _)| (*cmd).to_string()).collect()
}

#[test]
fn the_readers_follow_the_platform() {
    assert_eq!(
        names(&candidates(Os::Unix, true)),
        ["wl-paste", "xclip", "xsel"]
    );
    assert_eq!(
        names(&candidates(Os::Unix, false)),
        ["xclip", "xsel"],
        "没有 Wayland 不试 wl-paste"
    );
    assert_eq!(names(&candidates(Os::Mac, false)), ["pbpaste"]);
}

#[test]
fn the_first_reader_that_works_wins() {
    let got = read_with(
        &[
            ("false", &[]),
            ("printf", &["甲\\n乙"]),
            ("printf", &["丙"]),
        ],
        Duration::from_secs(1),
    );
    assert_eq!(got, Ok("甲\n乙".to_string()));
    let none = read_with(
        &[("false", &[]), ("no-such-clipboard-tool", &[])],
        Duration::from_secs(1),
    );
    assert_eq!(none, Err(Unreadable::Failed), "有一个装了、失败了");
    let missing = read_with(
        &[
            ("no-such-clipboard-tool", &[]),
            ("no-such-tool-either", &[]),
        ],
        Duration::from_secs(1),
    );
    assert_eq!(missing, Err(Unreadable::Missing), "一个都没装");
}

#[test]
fn a_reader_that_hangs_is_cut_off() {
    let t = Instant::now();
    let got = read_with(&[("sleep", &["5"])], Duration::from_millis(200));
    assert_eq!(got, Err(Unreadable::Failed));
    assert!(t.elapsed() < Duration::from_secs(2), "等到点就放弃");
}

#[test]
fn a_big_clipboard_is_read_whole() {
    // 超过管道缓冲（64KB）的：边跑边读，不会被当成卡住。
    let got = read_with(
        &[("head", &["-c", "300000", "/dev/zero"])],
        Duration::from_secs(2),
    );
    assert_eq!(got.map(|t| t.len()), Ok(300_000));
}

#[test]
fn a_picture_on_the_clipboard_is_not_read_as_text() {
    // 2026-10-22 项目主人在确认的理由里 Ctrl+V，剪贴板里是截图：wl-paste 交出 PNG 的原始字节，原来硬转成一大片乱码贴进去。
    let picture = read_with(&[("printf", &["\\211PNG\\r\\n"])], Duration::from_secs(1));
    assert_eq!(picture, Err(Unreadable::NotText), "不是 UTF-8 的不当字读");
    let next = read_with(
        &[("printf", &["\\211PNG\\r\\n"]), ("printf", &["字"])],
        Duration::from_secs(1),
    );
    assert_eq!(next, Ok("字".to_string()), "接着试下一个");
}

/// 审计 2026-11-18 #055：到点杀掉的是剪贴板命令自己；它起的后台进程（孙进程）继承了标准输出、还拿着管道的写端时，
/// 读的线程读不到头，原来的 `reader.join()` 跟着一直等，`Ctrl+V` 把界面卡死到那个孙进程退出。到点就该放弃，不管还有谁拿着管道。
#[test]
fn a_reader_whose_child_keeps_the_pipe_is_still_cut_off() {
    let (tx, rx) = lm2_core::mpsc::channel();
    let _reading = std::thread::Builder::new().spawn(move || {
        // `sleep 8 &` 继承标准输出；`exec sleep 30` 是到点被杀的那一个。
        let got = read_with(
            &[("sh", &["-c", "sleep 8 & exec sleep 30"])],
            Duration::from_millis(200),
        );
        drop(tx.send(got));
    });
    let got = rx.recv_timeout(Duration::from_secs(3));
    assert_eq!(
        got,
        Ok(Err(Unreadable::Failed)),
        "到点（0.2 秒）就放弃，不等拿着管道的孙进程（8 秒）"
    );
}

/// 审计 2026-11-18 #055 的另一支：剪贴板命令自己好好退出了，可它起的后台进程还拿着管道，读的线程同样读不到头。原来
/// 照样 `reader.join()` 等到那个后台进程退出；现在读也只等到点。
#[test]
fn a_reader_that_exits_but_leaves_the_pipe_open_is_still_cut_off() {
    let (tx, rx) = lm2_core::mpsc::channel();
    let _reading = std::thread::Builder::new().spawn(move || {
        let got = read_with(
            &[("sh", &["-c", "sleep 8 & printf x"])],
            Duration::from_millis(200),
        );
        drop(tx.send(got));
    });
    let got = rx.recv_timeout(Duration::from_secs(3));
    assert_eq!(got, Ok(Err(Unreadable::Failed)), "读不到头的，到点就放弃");
}

/// 审计 2026-11-18 #055 ②：读的字节有上限，超过的当读不到，不整份读进内存。
#[test]
fn a_clipboard_over_the_limit_is_not_read() {
    // 同 `READ_LIMIT`（16 MiB）。
    const LIMIT: u64 = 16 << 20;
    let over = (LIMIT + 1).to_string();
    let got = read_with(
        &[("head", &["-c", over.as_str(), "/dev/zero"])],
        Duration::from_secs(5),
    );
    assert_eq!(got, Err(Unreadable::TooBig), "超过上限的不读，照「太大」说");
    let at = LIMIT.to_string();
    let got = read_with(
        &[("head", &["-c", at.as_str(), "/dev/zero"])],
        Duration::from_secs(5),
    );
    assert_eq!(
        got.map(|t| u64::try_from(t.len()).unwrap()),
        Ok(LIMIT),
        "正好到上限的照读"
    );
}

#[test]
fn bytes_that_are_not_text_are_told_apart_from_a_clipboard_that_cannot_be_read() {
    // 剪贴板里是图片时，命令成功退出、交出的不是 UTF-8。
    let image: &[(&str, &[&str])] = &[("printf", &["\\211PNG\\377"]), ("false", &[])];
    assert_eq!(
        read_with(image, Duration::from_secs(1)),
        Err(Unreadable::NotText),
        "读到了东西但不是字：照「不是字」说"
    );
    // 后面的命令读得到字的，照字算。
    let later: &[(&str, &[&str])] = &[("printf", &["\\377"]), ("printf", &["字"])];
    assert_eq!(
        read_with(later, Duration::from_secs(1)),
        Ok("字".to_string())
    );
}

/// CF-2b：图直接写进文件的那一种。每条用自己的文件，放在测试自己的临时目录里。
fn spool_at(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("litemiyu-read-to-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(name);
    std::fs::remove_file(&file).unwrap_or_default();
    file
}

#[test]
fn a_clipboard_written_to_a_file_is_kept_whole() {
    let to = spool_at("whole");
    // 超过管道缓冲（64KB）的：边跑边写。
    assert!(super::run_to_file_within(
        "head",
        &["-c", "300000", "/dev/zero"],
        Duration::from_secs(5),
        &to,
        1 << 20
    ));
    assert_eq!(std::fs::metadata(&to).unwrap().len(), 300_000);
    std::fs::remove_file(&to).unwrap();
}

#[test]
fn a_clipboard_over_the_limit_stops_writing_and_leaves_no_file() {
    // 写到一半过了上限就停、杀掉命令，不等它写完（`cat /dev/zero` 永远写不完），文件删掉。
    let to = spool_at("over");
    let t = Instant::now();
    let kept =
        super::run_to_file_within("cat", &["/dev/zero"], Duration::from_secs(20), &to, 1 << 20);
    assert!(!kept, "过了上限的不收");
    assert!(
        t.elapsed() < Duration::from_secs(5),
        "过了上限当场停，不等到点：{:?}",
        t.elapsed()
    );
    assert!(!to.exists(), "停了以后删干净");
    // 正好到上限的照收。
    let at = (1u64 << 20).to_string();
    assert!(super::run_to_file_within(
        "head",
        &["-c", at.as_str(), "/dev/zero"],
        Duration::from_secs(5),
        &to,
        1 << 20
    ));
    std::fs::remove_file(&to).unwrap();
}

#[test]
fn a_clipboard_that_cannot_be_written_to_a_file_leaves_no_file() {
    let wait = Duration::from_millis(300);
    for (cmd, args, why) in [
        ("false", &[][..], "失败退出的"),
        ("true", &[][..], "什么都没写的"),
        ("sh", &["-c", "printf x; exit 3"][..], "写了一点又失败的"),
        ("sleep", &["5"][..], "到点还没完的"),
        (
            "sh",
            &["-c", "sleep 8 & printf x"][..],
            "退出了、后台进程还拿着管道的",
        ),
        ("litemiyu-no-such-clipboard-tool", &[][..], "没装的"),
    ] {
        let to = spool_at("failed");
        let t = Instant::now();
        assert!(
            !super::run_to_file_within(cmd, args, wait, &to, 1 << 20),
            "{why}不收"
        );
        assert!(!to.exists(), "{why}删干净");
        assert!(t.elapsed() < Duration::from_secs(3), "{why}到点就放弃");
    }
}
