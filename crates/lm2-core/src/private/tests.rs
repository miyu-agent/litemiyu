//! 自己建的目录 0700、文件 0600，不论 umask 是多少（丙 1）。umask 是整个进程的，改了会碰到同时在跑的别的测试：每一种 umask 另起
//! 一个这个测试程序的子进程（`sh -c 'umask …; exec …'`），只跑 [`child`]，回来再核它建的每一样。

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 子进程照它建东西的目录（父进程交过来）。
const CHILD: &str = "LM2_PRIVATE_CHILD";

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/private"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .expect("在")
        .permissions()
        .mode()
        & 0o777
}

/// 子进程：照程序的写法建会话（日志、`meta.json`、锁、`busy`）、子会话、blob、MCP 服务的标准错误日志、收件、新的配置文件、
/// 学到的窗口。父进程不设 [`CHILD`] 时什么都不做。
#[test]
fn child() {
    let Some(root) = std::env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    let data = root.join("data/深/层");
    let mut s = crate::store::create(&data, "会话😀", Path::new("/w"), "p/m").expect("建得了");
    s.append(&crate::record::user("你好 👋 末尾是中文", None))
        .expect("写得进");
    s.mark_busy(true);
    s.save_meta().expect("写得进");
    let lineage = crate::store::Lineage {
        parent: "会话😀".into(),
        job: "j1".into(),
        depth: 1,
        fork: None,
    };
    drop(
        crate::store::create_child(&data, ("子", Path::new("/w"), "p/m"), lineage).expect("建得了"),
    );
    crate::drivers::media::put_blob(&data.join("blobs"), b"\x89PNG").expect("存得进");
    drop(crate::mcp::stderr_file(&root.join("state/mcp/服务/stderr.log")).expect("开得了"));
    let letter = crate::peers::letter::Letter::Closed {
        from: "别的".into(),
        since: 0,
    };
    crate::peers::letter::post(s.dir(), &letter).expect("放得进");
    crate::conf::write(
        &root.join("config/config.toml"),
        "a = 1\n",
        None,
        crate::conf::Mode::Keep,
    )
    .expect("写得进");
    crate::models::learned::learn(&root.join("state"), "p", "m", 8000, 0).expect("记得下");
}

/// 四种 umask 下建出来的目录一律 0700、文件一律 0600。
#[test]
fn everything_we_create_is_only_for_us_under_any_umask() {
    let exe = std::env::current_exe().expect("找得到测试程序");
    for umask in ["022", "002", "077", "000"] {
        let root = scratch(&format!("umask-{umask}"));
        std::fs::create_dir_all(&root).expect("建得了");
        let status = Command::new("sh")
            .arg("-c")
            .arg(format!("umask {umask}; exec \"$0\" \"$@\""))
            .arg(&exe)
            .args([
                "--exact",
                "private::tests::child",
                "--test-threads",
                "1",
                "--quiet",
            ])
            .env(CHILD, &root)
            .status()
            .expect("起得了");
        assert!(status.success(), "umask {umask}：子进程失败");
        let mut seen = 0;
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("读得了") {
                let path = entry.expect("读得了").path();
                let kind = std::fs::symlink_metadata(&path).expect("在").file_type();
                let want = if kind.is_dir() { 0o700 } else { 0o600 };
                assert_eq!(mode(&path), want, "umask {umask}：{}", path.display());
                seen += 1;
                if kind.is_dir() {
                    stack.push(path);
                }
            }
        }
        // 会话目录、日志、meta.json、锁、busy、子会话、blob、收件、MCP 日志、配置、learned.json 都在里面。
        assert!(seen >= 20, "umask {umask}：只看到 {seen} 样");
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// 这一步以前照 umask 建成 0755 的数据目录：列会话、开会话、建会话时收紧到 0700，里面原来 0644 的日志就没人进得去了。
#[test]
fn an_old_open_data_dir_is_tightened_when_sessions_are_listed() {
    let data = scratch("old-data");
    drop(crate::store::create(&data, "旧", Path::new("/w"), "p/m").expect("建得了"));
    for dir in [
        data.clone(),
        data.join("sessions"),
        data.join("sessions/旧"),
    ] {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    }
    let log = data.join("sessions/旧/log.jsonl");
    std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o644)).expect("改得了");
    crate::store::list(&data).expect("列得了");
    assert_eq!(mode(&data), 0o700, "数据目录那一层收紧了");
    assert_eq!(mode(&log), 0o644, "里面的不一个个改");
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    drop(
        crate::store::open(&data, "旧")
            .map_err(|_| "开不了")
            .expect("开得了"),
    );
    assert_eq!(mode(&data), 0o700, "开会话时也收紧");
    let _ = std::fs::remove_dir_all(&data);
}

/// 已经在的、0644 的崩溃记录这类追加的文件：再打开写的时候收回组和别人的那几位。
#[test]
fn an_old_appended_file_loses_the_bits_for_others() {
    let dir = scratch("old-file");
    std::fs::create_dir_all(&dir).expect("建得了");
    let path = dir.join("stderr.log");
    std::fs::write(&path, "旧的一行\n").expect("写得进");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("改得了");
    drop(crate::mcp::stderr_file(&path).expect("开得了"));
    assert_eq!(mode(&path), 0o600);
    let _ = std::fs::remove_dir_all(&dir);
}
