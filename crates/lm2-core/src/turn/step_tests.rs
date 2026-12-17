//! 一次调用从头到尾（`step.rs`）：「跑完了」先交、再写日志；删掉的工具（CT-3b）不跑，回一句改用什么。原来这里还测模型看过的文件
//! 记在 `Conn` 上（`seen`，2026-11-28 帮手四十九），只为 `write`、`edit` 改之前核对，CT-3b 跟着删了。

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

/// 能收图片的模型（CT-7c 起看不了图、也没配转述的模型的会话不给 `view`）。
fn conn(root: &Path) -> Conn {
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        inputs: Some(vec!["text".into(), "image".into()]),
        ..Model::default()
    };
    Conn::new(&Paths::under(root), &model).expect("备得好")
}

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
        name: "view".into(),
        arguments: format!(r#"{{"path":"{}"}}"#, file.display()),
    };
    assert!(conn.offered("view"), "出厂的那一套给了 view");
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
    super::step::one(&mut s, &conn, &root, &call, &cancel, &mut |e| {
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

/// opencode 档案点名的占位 `read`（CT-3，`resources/models/profiles.toml`）：请求里留着，模型调了不跑，回一句读文件改用 `view`
/// 或 shell 里的 `cat` 那几个。
#[test]
fn the_placeholder_read_is_not_run_and_points_to_view_or_cat() {
    let root = scratch("placeholder");
    let paths = Paths::under(&root);
    let mut s = store::create(&paths.data.join("sessions"), "s1", &root, "p/m").expect("建得了");
    let mut conn = conn(&root);
    assert!(!conn.offered("read"), "出厂的那一套没有 read");
    conn.compat.placeholders = vec!["read".into(), "shell".into()];
    conn.set_effort(None);
    assert!(conn.offered("read"), "占位的补上了");
    let file = root.join("a.txt");
    std::fs::write(&file, "甲\n").expect("写得进");
    let call = crate::openai::Call {
        id: "c1".into(),
        name: "read".into(),
        arguments: format!(r#"{{"file_path":"{}"}}"#, file.display()),
    };
    let mut handed = None;
    let cancel = super::Cancel::new();
    super::step::one(&mut s, &conn, &root, &call, &cancel, &mut |e| {
        if let super::Event::StepDone { output, ok, .. } = e {
            handed = Some((ok, output));
        }
    })
    .expect("写得进日志");
    let (ok, output) = handed.expect("交了「跑完了」");
    assert!(!ok);
    assert_eq!(
        output,
        include_str!("../../../../resources/core/tool-results/read-moved.txt")
    );
    drop(s);
    let _ = std::fs::remove_dir_all(root);
}

/// CT-3b：旧会话里模型又调了删掉的四件（`read`、`write`、`edit`、`ask_user`），工具面上没有它们也不报「没有这件工具」，回一句改用
/// 什么（`resources/core/tool-results/*-moved.txt`），什么都不跑：文件没被写、没被改，日志里记的就是这一句。
#[test]
fn removed_tools_are_not_run_and_say_what_to_use_instead() {
    let root = scratch("moved");
    let paths = Paths::under(&root);
    let mut s = store::create(&paths.data.join("sessions"), "s1", &root, "p/m").expect("建得了");
    let conn = conn(&root);
    let file = root.join("甲🙂.txt");
    std::fs::write(&file, "原来的\r\n第二行😀").expect("写得进");
    let path = file.display().to_string();
    let cases = [
        (
            "read",
            format!(r#"{{"file_path":"{path}"}}"#),
            include_str!("../../../../resources/core/tool-results/read-moved.txt"),
            "core/tool-results/read-moved",
        ),
        (
            "write",
            format!(r#"{{"file_path":"{path}","content":"新的"}}"#),
            include_str!("../../../../resources/core/tool-results/write-moved.txt"),
            "core/tool-results/write-moved",
        ),
        (
            "edit",
            format!(r#"{{"file_path":"{path}","old_string":"原来的","new_string":"改了"}}"#),
            include_str!("../../../../resources/core/tool-results/edit-moved.txt"),
            "core/tool-results/edit-moved",
        ),
        (
            "ask_user",
            r#"{"questions":[{"question":"用哪个？😀","options":[{"label":"甲"}]}]}"#.to_owned(),
            include_str!("../../../../resources/core/tool-results/ask-user-moved.txt"),
            "core/tool-results/ask-user-moved",
        ),
    ];
    for (k, (name, arguments, wanted, key)) in cases.into_iter().enumerate() {
        assert!(!conn.offered(name), "出厂的那一套没有 {name}");
        let call = crate::openai::Call {
            id: format!("c{k}"),
            name: name.into(),
            arguments,
        };
        let mut handed = None;
        let cancel = super::Cancel::new();
        let before = s.len();
        super::step::one(&mut s, &conn, &root, &call, &cancel, &mut |e| {
            if let super::Event::StepDone {
                output, ok, said, ..
            } = e
            {
                handed = Some((ok, output, said.map(|said| said.key)));
            }
        })
        .expect("写得进日志");
        let (ok, output, said) = handed.expect("交了「跑完了」");
        assert_eq!(
            (ok, output.as_str(), said),
            (false, wanted, Some(key)),
            "{name}"
        );
        let mut line = Vec::new();
        s.read(before, &mut line).expect("读得回");
        let rec = crate::record::read::Record::parse(&line, false).expect("读得懂");
        assert_eq!((rec.name.as_str(), rec.output.as_str()), (name, wanted));
    }
    assert_eq!(
        std::fs::read(&file).expect("读得了"),
        "原来的\r\n第二行😀".as_bytes(),
        "文件一个字节都没动"
    );
    drop(s);
    let _ = std::fs::remove_dir_all(root);
}
