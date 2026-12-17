//! `--help` 的说明（CT-4）：第一行、中文和表情、超时、输出巨大、二进制、报错、没有输出、缓存和改了文件以后重跑。

use std::path::Path;
use std::time::{Duration, Instant};

use super::super::tests::{scratch, script};
use super::*;

fn one(tool: &Path, cache: &Path) -> Option<String> {
    all(&[tool], cache).pop().flatten()
}

/// 第一行：跳过空行、去两头空白、最多 200 个字（按字符）。
#[test]
fn the_first_line_is_the_first_with_words() {
    assert_eq!(first_line("\n  \n  构建项目😀  \nUsage: x\n"), "构建项目😀");
    assert_eq!(first_line(""), "");
    let long = "长".repeat(300);
    assert_eq!(first_line(&long).chars().count(), LINE_CHARS);
}

/// 中文、表情结尾的说明原样读到；参数是 `--help`；标准输入是空的。
#[test]
fn help_is_read_with_chinese_and_emoji() {
    let root = scratch("read");
    let tool = root.join("t/构建");
    script(
        &tool,
        r#"[ "$1" = --help ] || exit 9
read x && exit 8
printf '构建这个项目😀\r\n用法：构建 [目标]\n'"#,
        0o755,
    );
    let text = one(&tool, &root.join("cache")).expect("有说明");
    assert_eq!(text, "构建这个项目😀\r\n用法：构建 [目标]\n");
    assert_eq!(first_line(&text), "构建这个项目😀");
    let _ = std::fs::remove_dir_all(&root);
}

/// 只列名字的：退出码不是 0、没有输出（只写标准错误的也算）、带 NUL、不是 UTF-8、起不来（没有解释器）。
#[test]
fn failures_list_only_the_name() {
    let root = scratch("fail");
    let cache = root.join("cache");
    let cases = [
        ("bad", "echo 用法; exit 1"),
        ("empty", "true"),
        ("stderr", "echo 只在标准错误 >&2"),
        ("blank", "printf '\\n  \\n'"),
        ("nul", "printf 'abc\\000def\\n'"),
        ("latin1", "printf 'caf\\351\\n'"),
    ];
    for (name, body) in cases {
        let tool = root.join(name);
        script(&tool, body, 0o755);
        assert_eq!(one(&tool, &cache), None, "{name}");
    }
    let tool = root.join("nointerp");
    std::fs::write(&tool, "#!/nonexistent/sh\necho x\n").unwrap();
    std::fs::set_permissions(&tool, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    assert_eq!(one(&tool, &cache), None);
    let _ = std::fs::remove_dir_all(&root);
}

/// 超时：几件一起跑，挂住的那件到时整组杀掉（连它起的子进程）、只列名字，别的照常；总共不超过限时多一点。
#[test]
fn a_hanging_help_times_out_with_its_children() {
    let root = scratch("hang");
    let cache = root.join("cache");
    let pid_file = root.join("child.pid");
    let hang = root.join("hang");
    script(
        &hang,
        &format!("sleep 30 & echo $! > {}\nwait", pid_file.display()),
        0o755,
    );
    let ok = root.join("ok");
    script(&ok, "echo 好的", 0o755);
    let closed = root.join("closed");
    script(&closed, "echo 先说一句; exec >&-; sleep 30", 0o755);
    let since = Instant::now();
    let got = all(&[&hang, &ok, &closed], &cache);
    let took = since.elapsed();
    assert_eq!(got, [None, Some("好的\n".to_owned()), None]);
    assert!(
        took >= LIMIT && took < LIMIT + Duration::from_secs(2),
        "{took:?}"
    );
    std::thread::sleep(Duration::from_millis(100));
    // 子进程死没死照 `/proc` 看，只有 Linux 上有；别的系统上 `pid_file` 只是脚本写的那个文件。
    #[cfg(target_os = "linux")]
    {
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        let alive = std::fs::read_to_string(format!("/proc/{}/stat", pid.trim()))
            .is_ok_and(|s| !s.contains(") Z "));
        assert!(!alive, "子进程 {pid} 还活着");
    }
    // 超时的也记下：文件没变，第二次当场答。
    let since = Instant::now();
    assert_eq!(all(&[&hang], &cache), [None]);
    assert!(since.elapsed() < Duration::from_secs(1));
    let _ = std::fs::remove_dir_all(&root);
}

/// 输出巨大（10 MiB、不换行）：读满 64 KiB 就停、杀掉，照读到的用，截在字的边界上。
#[test]
fn a_huge_help_is_cut() {
    let root = scratch("huge");
    let tool = root.join("huge");
    script(
        &tool,
        "printf '巨大的说明\\n'; i=0; while [ $i -lt 400000 ]; do printf '中文😀中文😀中文😀'; i=$((i+1)); done",
        0o755,
    );
    let since = Instant::now();
    let text = one(&tool, &root.join("cache")).expect("有说明");
    assert!(since.elapsed() < LIMIT, "读满了不再等");
    assert!(
        text.len() <= MOST && text.len() > MOST - 4,
        "{}",
        text.len()
    );
    assert_eq!(first_line(&text), "巨大的说明");
    let _ = std::fs::remove_dir_all(&root);
}

/// 缓存：同一个文件第二次不再跑（跑一次记一笔）；改了内容（大小、修改时间变了）重跑；换成同样大小的也重跑（修改时间、inode）。
#[test]
fn the_cache_is_used_until_the_file_changes() {
    let root = scratch("cache");
    let cache = root.join("cache");
    let count = root.join("count");
    let tool = root.join("t");
    let body = |line: &str| format!("echo x >> {}\necho '{line}'", count.display());
    script(&tool, &body("第一版"), 0o755);
    let runs = || std::fs::read_to_string(&count).map_or(0, |s| s.lines().count());
    assert_eq!(first_line(&one(&tool, &cache).unwrap()), "第一版");
    assert_eq!(first_line(&one(&tool, &cache).unwrap()), "第一版");
    assert_eq!(runs(), 1);
    script(&tool, &body("第二版，长一点"), 0o755);
    assert_eq!(first_line(&one(&tool, &cache).unwrap()), "第二版，长一点");
    assert_eq!(runs(), 2);
    // 同样长短的另写一份再换上（改名）：inode 变了。
    let other = root.join("t2");
    script(&other, &body("第三版，长一点"), 0o755);
    std::fs::rename(&other, &tool).unwrap();
    assert_eq!(first_line(&one(&tool, &cache).unwrap()), "第三版，长一点");
    assert_eq!(runs(), 3);
    // 缓存文件坏了的照没有。
    for e in std::fs::read_dir(cache.join("tool-help")).unwrap() {
        std::fs::write(e.unwrap().path(), "坏的").unwrap();
    }
    assert_eq!(first_line(&one(&tool, &cache).unwrap()), "第三版，长一点");
    assert_eq!(runs(), 4);
    let _ = std::fs::remove_dir_all(&root);
}
