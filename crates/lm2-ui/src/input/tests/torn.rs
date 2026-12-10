//! 输入历史（`history.jsonl`）写到一半写不进（磁盘满这一类）以后不留半行（2026-11-28 审计第 4 条一并查的）。
//!
//! 磁盘满用文件大小上限（`RLIMIT_FSIZE`）演，同 `lm2-core` 的 `store/tests/torn.rs`：上限是整个进程的，另起一个只跑探针的子进程
//! （测试程序自己），`SIGXFSZ` 经 `sh` 的 `trap ''` 忽略。不往真盘上写满任何东西。

use std::path::PathBuf;

use super::super::{Draft, Saved, Sent};

/// 探针从这个环境变量拿历史文件的路径；没有的（单跑 `--ignored` 时）什么都不做。
const FILE: &str = "LM2_TORN_HISTORY";

fn sent(text: &str) -> Sent {
    Sent {
        draft: Draft::plain(text),
        at: super::super::saved::now(),
        words: false,
    }
}

fn limit(to: Option<u64>) {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let hard = getrlimit(Resource::Fsize).maximum;
    setrlimit(
        Resource::Fsize,
        Rlimit {
            current: to.or(hard),
            maximum: hard,
        },
    )
    .expect("设得了文件大小上限");
}

/// 子进程里跑的那一半：记一句，上限设在再多 20 字节，记一句很长的中文（写到一半被截住），放开上限再记一句。
#[test]
#[ignore = "审计第 4 条的探针：只由 a_history_line_cut_short_is_not_left_behind 带着环境变量起"]
fn history_probe() {
    let Some(path) = std::env::var_os(FILE).map(PathBuf::from) else {
        return;
    };
    let saved = Saved::at(Some(path.clone()));
    assert!(saved.append(&sent("😀第一句：你好")).is_some());
    let size = std::fs::metadata(&path).expect("有文件").len();
    limit(Some(size + 20));
    let long = "粘贴的一大段日志😀".repeat(3000);
    assert!(saved.append(&sent(&long)).is_none(), "写不进的不记");
    limit(None);
    assert_eq!(
        std::fs::metadata(&path).expect("有文件").len(),
        size,
        "写不进的那一句一个字节都不留"
    );
    assert!(saved.append(&sent("空间回来以后的一句：继续😀")).is_some());
}

#[test]
fn a_history_line_cut_short_is_not_left_behind() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/lm2-ui-tests")
        .join(format!("torn-history-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建得了");
    let path = dir.join("history.jsonl");
    let exe = std::env::current_exe().expect("找得到测试程序");
    let status = std::process::Command::new("sh")
        .args(["-c", "trap '' XFSZ; exec \"$0\" \"$@\""])
        .arg(&exe)
        .args([
            "--exact",
            "input::tests::torn::history_probe",
            "--ignored",
            "--test-threads=1",
            "--quiet",
        ])
        .env(FILE, &path)
        .status()
        .expect("起得了探针");
    assert!(status.success(), "探针跑完了：{status:?}");
    let back = Saved::at(Some(path)).load(10);
    let texts: Vec<&str> = back.iter().map(|s| s.draft.text.as_str()).collect();
    assert_eq!(
        texts,
        ["😀第一句：你好", "空间回来以后的一句：继续😀"],
        "写成的两句都读得回来"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
