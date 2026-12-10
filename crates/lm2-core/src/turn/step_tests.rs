//! 模型看过的文件记在 `Conn` 上（`step.rs` 的 `seen`，2026-11-28 帮手四十九）：接着记的和每次从头重建的一样，撤回、恢复撤回、换会话
//! 都照得上。

use std::path::{Path, PathBuf};

use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/step"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn conn(root: &Path) -> Conn {
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        ..Model::default()
    };
    Conn::new(&Paths::under(root), &model).expect("备得好")
}

fn read(id: &str, path: &str, hash: &str) -> Vec<u8> {
    format!(r#"{{"k":"tool","id":"{id}","name":"read","ok":true,"output":"x","files":[["{path}","{hash}"]]}}"#)
        .into_bytes()
}

#[test]
fn files_kept_across_steps_match_a_fresh_rebuild() {
    let root = scratch("seen");
    let paths = Paths::under(&root);
    let s = store::create(&paths.data.join("sessions"), "s1", &root, "p/m").expect("建得了");
    let kept = conn(&root);
    let fresh = |s: &store::Session| super::step::seen(&conn(&root), s);
    s.append(&read("c1", "/w/a", "h1")).expect("写得进");
    s.append(br#"{"k":"tool","id":"c2","name":"shell","ok":true,"output":"y"}"#)
        .expect("写得进");
    let first = super::step::seen(&kept, &s);
    assert_eq!(first.get(Path::new("/w/a")), Some("h1"));
    // 外面改了文件、她又读了一遍：后来的那一条盖掉先前的。
    s.append(&read("c3", "/w/a", "h2")).expect("写得进");
    s.append(&read("c4", "/w/b", "h3")).expect("写得进");
    let second = super::step::seen(&kept, &s);
    assert_eq!(second, fresh(&s));
    assert_eq!(second.get(Path::new("/w/a")), Some("h2"));
    // 撤掉后两条：照前面的。
    s.log().skip(2, 4);
    let undone = super::step::seen(&kept, &s);
    assert_eq!(undone, fresh(&s));
    assert_eq!(undone.get(Path::new("/w/a")), Some("h1"));
    assert_eq!(undone.get(Path::new("/w/b")), None);
    // 恢复撤回。
    s.log().unskip(2, 4);
    assert_eq!(super::step::seen(&kept, &s), second);
    // 换了一个会话：从头重建。
    let other = store::create(&paths.data.join("sessions"), "s2", &root, "p/m").expect("建得了");
    other.append(&read("d1", "/w/c", "h9")).expect("写得进");
    let elsewhere = super::step::seen(&kept, &other);
    assert_eq!(elsewhere, fresh(&other));
    assert_eq!(elsewhere.get(Path::new("/w/a")), None);
    drop((s, other));
    let _ = std::fs::remove_dir_all(root);
}

/// 「跑完了」把输出整份交出去（帮手五十八，2026-11-27，原来交的是借来的、界面再拷一份）：交的时候日志里还没有这一条（界面照
/// 后面的推送认日志里有了它），交的就是随后写进日志的那一份输出。
#[test]
fn step_done_hands_over_the_output_before_it_is_logged() {
    let root = scratch("done");
    let paths = Paths::under(&root);
    let mut s = store::create(&paths.data.join("sessions"), "s1", &root, "p/m").expect("建得了");
    let conn = conn(&root);
    let file = root.join("a.txt");
    std::fs::write(&file, "甲\n乙\n").expect("写得进");
    let call = crate::openai::Call {
        id: "c1".into(),
        name: "read".into(),
        arguments: format!(r#"{{"path":"{}"}}"#, file.display()),
    };
    assert!(conn.offered("read"), "出厂的那一套给了 read");
    let before = s.len();
    let log = s.dir().to_path_buf();
    let lines = move || {
        std::fs::read_dir(&log)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
            .map(|t| t.matches("\"k\":\"tool\"").count())
            .sum::<usize>()
    };
    let mut handed = None;
    let cancel = super::Cancel::new();
    super::step::one(&mut s, &conn, &root, &call, None, &cancel, &mut |e| {
        if let super::Event::StepDone { output, ok, .. } = e {
            handed = Some((ok, output, lines()));
        }
    })
    .expect("写得进日志");
    let (ok, output, logged) = handed.expect("交了「跑完了」");
    assert!(ok);
    assert_eq!(logged, 0, "交的时候日志里还没有这一条");
    assert_eq!(lines(), 1, "随后写进去了");
    assert_eq!(s.len(), before + 1);
    let mut line = Vec::new();
    s.read(before, &mut line).expect("读得回");
    let rec = crate::record::read::Record::parse(&line, false).expect("读得懂");
    assert_eq!(rec.output, output, "交的就是写进日志的那一份");
    assert!(output.contains('乙'));
    drop(s);
    let _ = std::fs::remove_dir_all(root);
}
