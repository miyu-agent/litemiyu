//! 「一轮结束了」不等写 `meta.json`，写好以后另交 [`Update::Saved`] 叫界面重列「最近会话」（2026-11-27 帮手三十九，
//! `recent::switching_to_a_recent_session_keeps_the_order_until_it_is_spoken_in` 偶尔红的那一处）。写得慢照 `Owner::hold` 演：
//! 测试说一声才写，不靠睡多久。

use lm2_core::mpsc;
use std::sync::Arc;
use std::time::Duration;

use lm2_core::openai::Reply;
use lm2_core::record;
use lm2_core::setup::{Model, Paths};
use lm2_core::turn::Conn;

use super::super::live::Ctx;
use super::Owner;
use crate::core::{Push, Update};

/// 交到界面的：一轮结束了（那一刻磁盘上的更新时间）、`meta.json` 写好了。
#[derive(Debug, PartialEq)]
enum Seen {
    Ended(u64),
    Saved,
}

#[test]
fn the_turn_ends_without_waiting_for_meta_and_the_list_is_told_when_it_is_written() {
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/saved-after-end"
    ));
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::under(&root);
    let model = Model {
        provider: "fake".into(),
        name: "m1".into(),
        base_url: "http://127.0.0.1:9".into(),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let session = lm2_core::store::create(&paths.data, "s1", &root, "fake/m1").expect("建得了");
    let created = session.meta.updated;
    for line in [
        record::user("一", None),
        record::assistant(&Reply::default(), "fake/m1"),
        record::end("completed", None),
    ] {
        session.append(&line).expect("写得进");
    }
    let updated = {
        let data = paths.data.clone();
        move || lm2_core::store::list(&data).expect("列得出")[0].updated
    };
    let (tx, seen) = mpsc::channel();
    let at_end = updated.clone();
    let deliver: crate::core::Deliver = Arc::new(move |update| {
        let got = match update {
            Update::Push(Push::TurnEnded(_)) => Some(Seen::Ended(at_end())),
            Update::Saved => Some(Seen::Saved),
            _ => None,
        };
        if let Some(got) = got {
            let _ = tx.send(got);
        }
        true
    });
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, &root));
    let mut owner = Owner::new(session, conn, ctx);
    let (release, hold) = mpsc::channel();
    owner.hold = Some(hold);
    let worker = std::thread::Builder::new()
        .spawn(move || {
            // 隔开几毫秒，这一轮写的更新时间和建会话时的不一样（等的是「说一声」，不是这一段）。
            std::thread::sleep(Duration::from_millis(5));
            owner.clear();
            owner
        })
        .expect("起得了线程");
    let wait = Duration::from_secs(10);
    assert_eq!(
        seen.recv_timeout(wait).expect("交了「一轮结束了」"),
        Seen::Ended(created),
        "「一轮结束了」先到，这时 meta.json 还没写"
    );
    assert!(
        seen.recv_timeout(Duration::from_millis(50)).is_err(),
        "还没写，不报写好了"
    );
    release.send(()).expect("还在等");
    assert_eq!(seen.recv_timeout(wait).expect("写好了来报"), Seen::Saved);
    assert!(updated() > created, "写好以后列出来的是这一轮的更新时间");
    drop(worker.join().expect("线程没崩"));
    let _ = std::fs::remove_dir_all(root);
}

impl Owner {
    /// 测试用：写 `meta.json` 以前先等 `hold` 来一声（`live/close_tests.rs` 照它让会话线程卡在不看取消的地方）。
    pub(in crate::core::engine) fn held(mut self, hold: mpsc::Receiver<()>) -> Owner {
        self.hold = Some(hold);
        self
    }
}
