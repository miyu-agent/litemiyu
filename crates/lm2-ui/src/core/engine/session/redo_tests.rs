//! `/redo` 写到一半写不进（2026-11-28 审计第 4 条补的 4b）：撤回那一条写下了、重发的那一句没写下时，原来屏幕上那一轮还在、请求
//! 里却没有了，同一个进程里 `/restore` 也找不回更早撤掉的那一轮（`redo` 一开头清掉了能恢复的）。要的：撤回和重发要么都写进去，
//! 要么都不写；没写成的这一轮照旧在，能恢复的照旧能恢复。
//!
//! 写不进用文件大小上限（`RLIMIT_FSIZE`）演：上限设在「现在的大小 + 撤回那一行」，撤回那一行正好写得满，重发的那一句一个字节都
//! 写不进（同报的人的 `lm05_redo.py`）。上限是整个进程的，另起一个只跑探针的子进程（测试程序自己），`SIGXFSZ` 经 `sh` 的
//! `trap ''` 忽略。

use std::sync::{Arc, Mutex};

use lm2_core::openai::Reply;
use lm2_core::record;
use lm2_core::setup::{Model, Paths};
use lm2_core::turn::Conn;

use super::super::super::live::Ctx;
use super::Owner;
use crate::core::{Push, Update};

/// 探针从这个环境变量拿临时目录；没有的（单跑 `--ignored` 时）什么都不做。
const DIR: &str = "LM2_REDO_PROBE_DIR";

type Got = Arc<Mutex<Vec<Update>>>;

fn owner(root: &std::path::Path, session: lm2_core::store::Session, got: &Got) -> Owner {
    let model = Model {
        provider: "fake".into(),
        name: "m1".into(),
        base_url: "http://127.0.0.1:9".into(),
        ..Model::default()
    };
    let conn = Conn::new(&Paths::under(root), &model).expect("备得好");
    let sink = Arc::clone(got);
    let deliver: crate::core::Deliver = Arc::new(move |u| {
        sink.lock().expect("锁").push(u);
        true
    });
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, root));
    Owner::new(session, conn, ctx)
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

/// 子进程里跑的那一半：三轮，撤掉第三轮，上限卡住以后重做第二轮（改过的中文），放开上限，再恢复第三轮。
#[test]
#[ignore = "4b 的探针：只由 a_redo_that_cannot_be_written_leaves_everything_as_it_was 带着环境变量起"]
fn redo_probe() {
    let Some(root) = std::env::var_os(DIR).map(std::path::PathBuf::from) else {
        return;
    };
    let data = Paths::under(&root).data;
    let session = lm2_core::store::create(&data, "s1", &root, "fake/m1").expect("建得了");
    let reply = || record::assistant(&Reply::default(), "fake/m1");
    for line in [
        record::user("😀第一句：苹果", Some("<env/>\n")),
        reply(),
        record::end("completed", None),
        record::user("第二句：香蕉", None),
        reply(),
        record::end("completed", None),
        record::user("第三句：橙子", None),
        reply(),
        record::end("completed", None),
    ] {
        session.append(&line).expect("写得进");
    }
    let log_path = Paths::under(&root).data.join("sessions/s1/log.jsonl");
    let got: Got = Arc::default();
    let mut o = owner(&root, session, &got);
    o.revert();
    assert_eq!(o.session.log().skips(), [(6, 9)], "撤了第三轮");
    let size = std::fs::metadata(&log_path).expect("有日志").len();
    let revert = record::revert_by(4, &[(3, 6)], Some("redo-4-0000000000000"));
    got.lock().expect("锁").clear();
    limit(Some(size + revert.len() as u64 + 1));
    o.redo(Some(super::super::super::live::Edited {
        text: "第二句，改过：香蕉😀".into(),
        ..Default::default()
    }));
    limit(None);
    let updates = std::mem::take(&mut *got.lock().expect("锁"));
    assert!(
        updates.iter().any(|u| matches!(u, Update::Unsent { .. })),
        "照没发出去报：{updates:?}"
    );
    assert!(
        !updates
            .iter()
            .any(|u| matches!(u, Update::Push(Push::Reverted { .. }))),
        "没写成的不说撤了：{updates:?}"
    );
    assert_eq!(o.session.log().skips(), [(6, 9)], "第二轮照旧在请求里");
    assert_eq!(o.session.log().len(), 10, "日志里一条都没多");
    assert_eq!(
        std::fs::metadata(&log_path).expect("有日志").len(),
        size,
        "一个字节都没多"
    );
    o.unrevert();
    assert!(o.session.log().skips().is_empty(), "第三轮照旧恢复得了");
}

#[test]
fn a_redo_that_cannot_be_written_leaves_everything_as_it_was() {
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/redo-torn"
    ))
    .join(std::process::id().to_string());
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("建得了");
    let exe = std::env::current_exe().expect("找得到测试程序");
    let status = std::process::Command::new("sh")
        .args(["-c", "trap '' XFSZ; exec \"$0\" \"$@\""])
        .arg(&exe)
        .args([
            "--exact",
            "core::engine::session::undo::redo_tests::redo_probe",
            "--ignored",
            "--test-threads=1",
            "--quiet",
        ])
        .env(DIR, &root)
        .status()
        .expect("起得了探针");
    assert!(status.success(), "探针跑完了：{status:?}");
    let data = Paths::under(&root).data;
    let reopened = lm2_core::store::open(&data, "s1").expect("开得了");
    assert!(reopened.log().skips().is_empty(), "重开以后三轮都在");
    assert_eq!(reopened.len(), 11, "九行、撤回第三轮、恢复第三轮");
    drop(reopened);
    let _ = std::fs::remove_dir_all(root);
}
