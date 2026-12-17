//! 外层 `shell` 里经通道办的内层调用（CT-5，`transcript/inner.rs`）：每一次是一步；`apply_patch` 成了的照补丁拆成一个文件一步
//! （名字同原来的编辑），记进改过的文件的小账，撤销那一轮跟着不算；没成的不拆、不记；`!` 命令里的挂在那一条命令下面、不记账。

use crate::json::json;

use super::apply;
use crate::core::{EndReason, Push, ToolStatus};
use crate::transcript::{Changed, Lookup, StepKind, Transcript};

/// 补丁：改 a.txt（CRLF、中文、表情结尾的上下文）、b.txt 改名到 c/b2.txt、删 gone.txt、新建 new/n.txt。
const FOUR: &str = "*** Begin Patch\r\n*** Update File: /w/a.txt\r\n@@ 第一行\r\n-第二行\r\n+第二行改了😀\r\n+加一行\r\n 结尾🙂\r\n\
*** Update File: /w/b.txt\r\n*** Move to: /w/c/b2.txt\r\n-old\r\n+new\r\n*** Delete File: /w/gone.txt\r\n\
*** Add File: /w/new/n.txt\r\n+新的一行\r\n+第二行😀\r\n*** End Patch";

/// 外层 `shell`（调用编号 `call`）里经通道办了几次：（内层编号、名字、参数、结果），最后外层有了结果。
fn shell(call: &str, inner: &[(&str, &str, String, ToolStatus)]) -> Vec<Push> {
    let mut out = vec![
        Push::BlockStart {
            index: 0,
            block: crate::core::Block::ToolCall("shell".into()),
        },
        Push::Delta {
            index: 0,
            text: json!({"command": "litemiyu tool …", "description": "改"}).to_string(),
        },
        Push::BlockEnd(0),
        Push::Calls(vec![call.into()]),
    ];
    for (id, name, args, status) in inner {
        out.push(Push::Inner {
            call: call.into(),
            shell: None,
            id: (*id).into(),
            name: (*name).into(),
            args: args.clone(),
            cwd: String::new(),
        });
        out.push(Push::InnerDone {
            call: call.into(),
            shell: None,
            id: (*id).into(),
            status: *status,
            text: "Updated.\n".into(),
            said: None,
        });
    }
    out.push(Push::ToolResult {
        call_id: call.into(),
        status: ToolStatus::Ok,
        text: String::new(),
        said: None,
        display: Default::default(),
        detail: None,
    });
    out
}

fn patch(text: &str) -> String {
    json!({ "patch": text }).to_string()
}

fn turn(turn: u64, pushes: Vec<Push>) -> Vec<Push> {
    let mut out = vec![Push::TurnStarted(turn, None)];
    out.extend(pushes);
    out.push(Push::TurnEnded(EndReason::Completed));
    out
}

fn listed(t: &Transcript) -> Vec<(String, u32, u32)> {
    t.changed()
        .into_iter()
        .map(
            |Changed {
                 path,
                 added,
                 removed,
                 ..
             }| (path.to_string(), added, removed),
        )
        .collect()
}

/// 外层那一步下面的每一步：名字、参数里的 `file_path`、`op`。
fn inner_steps(t: &Transcript) -> Vec<(String, String, String)> {
    let step = t
        .entries
        .iter()
        .rev()
        .find_map(|e| {
            e.segment
                .as_ref()?
                .steps
                .iter()
                .find(|s| !s.inner.is_empty())
        })
        .expect("有内层调用的那一步");
    step.inner
        .iter()
        .map(|s| match &s.kind {
            StepKind::Tool { name, parsed, .. } => (
                name.clone(),
                parsed["file_path"].as_str().unwrap_or_default().to_owned(),
                parsed["op"].as_str().unwrap_or_default().to_owned(),
            ),
            _ => Default::default(),
        })
        .collect()
}

#[test]
fn a_patch_splits_into_one_edit_per_file_and_counts_in_the_ledger() {
    let ok = ToolStatus::Ok;
    let mut t = Transcript::default();
    apply(
        &mut t,
        turn(
            1,
            shell(
                "c1",
                &[
                    ("c1.i1", "view", json!({"path": "/w/a.txt"}).to_string(), ok),
                    ("c1.i2", "apply_patch", patch(FOUR), ok),
                ],
            ),
        ),
    );
    let s = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
    assert_eq!(
        inner_steps(&t),
        [
            s("view", "", ""),
            s("edit", "/w/a.txt", "update"),
            s("edit", "/w/c/b2.txt", "update"),
            s("edit", "/w/gone.txt", "delete"),
            s("edit", "/w/new/n.txt", "add"),
        ]
    );
    assert_eq!(
        listed(&t),
        [
            ("/w/a.txt".to_owned(), 2, 1),
            ("/w/c/b2.txt".to_owned(), 1, 1),
            ("/w/gone.txt".to_owned(), 0, 0),
            ("/w/new/n.txt".to_owned(), 2, 0),
        ]
    );
    // 差异：上下文行原样、删掉的、加上的照补丁的先后；新建的带行号。
    let step = t
        .entries
        .iter()
        .find_map(|e| {
            e.segment
                .as_ref()?
                .steps
                .iter()
                .find(|s| !s.inner.is_empty())
        })
        .unwrap();
    let StepKind::Tool { parsed, .. } = &step.inner[1].kind else {
        panic!()
    };
    let diff = crate::diff::build(parsed).expect("排得出差异");
    let lines: Vec<(crate::diff::Mark, &str)> = diff
        .lines
        .iter()
        .map(|l| (l.mark, l.text.as_str()))
        .collect();
    use crate::diff::Mark::{Added, Keep, Removed};
    assert_eq!(
        lines,
        [
            (Removed, "第二行"),
            (Added, "第二行改了😀"),
            (Added, "加一行"),
            (Keep, "结尾🙂")
        ]
    );
    let StepKind::Tool { parsed, .. } = &step.inner[4].kind else {
        panic!()
    };
    let numbers: Vec<Option<usize>> = crate::diff::build(parsed)
        .unwrap()
        .lines
        .iter()
        .map(|l| l.number)
        .collect();
    assert_eq!(numbers, [Some(1), Some(2)]);
    // 撤掉这一轮：不算了。
    apply(
        &mut t,
        vec![Push::Reverted {
            turns: vec![1],
            seq: 90,
            cause: None,
        }],
    );
    assert!(listed(&t).is_empty());
    apply(&mut t, vec![Push::Unreverted(vec![1])]);
    assert_eq!(listed(&t).len(), 4, "恢复了又算回来");
}

#[test]
fn a_failed_patch_stays_one_step_and_is_not_counted() {
    let mut t = Transcript::default();
    apply(
        &mut t,
        turn(
            1,
            shell(
                "c1",
                &[("c1.i1", "apply_patch", patch(FOUR), ToolStatus::Error)],
            ),
        ),
    );
    assert_eq!(
        inner_steps(&t),
        [("apply_patch".to_owned(), String::new(), String::new())]
    );
    assert!(listed(&t).is_empty());
}

#[test]
fn the_files_page_lookup_finds_a_patched_file_from_the_log() {
    let texts = crate::config::Config::builtin().unwrap().text_shared();
    let mut lookup = Lookup::new(texts, "/w/c/b2.txt".into());
    for push in turn(
        1,
        shell(
            "c1",
            &[("c1.i1", "apply_patch", patch(FOUR), ToolStatus::Ok)],
        ),
    ) {
        lookup.push(push);
    }
    let found: Vec<(u64, usize, usize)> = lookup
        .finish()
        .iter()
        .map(|f| (f.turn, f.diff.added, f.diff.removed))
        .collect();
    assert_eq!(found, [(1, 1, 1)]);
}

/// 在 shell 里 `cd` 了以后经命令打的补丁（CT-9d）：相对路径照调用时的目录算，会话的工作目录下面的写相对的、外面的写绝对的；没记
/// 目录的（CT-9d 以前的日志）照补丁里写的原样。
const CD: &str = "*** Begin Patch\n*** Add File: 笔记😀.txt\n+你好🙂\n*** Add File: ../../../外面.txt\n+外\n\
*** Update File: 旧.txt\n*** Move to: ../新.txt\n-一\n+壹😀\n*** End Patch";

/// 同 [`shell`]，内层调用带着调用时的目录 `cwd`。
fn shell_in(call: &str, cwd: &str, inner: &[(&str, &str, String, ToolStatus)]) -> Vec<Push> {
    let mut out = shell(call, inner);
    for push in &mut out {
        if let Push::Inner { cwd: at, .. } = push {
            *at = cwd.to_owned();
        }
    }
    out
}

#[test]
fn a_patch_after_cd_is_placed_from_the_directory_of_the_call() {
    let ok = ToolStatus::Ok;
    let s = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
    let mut t = Transcript {
        workdir: Some("/w".into()),
        ..Transcript::default()
    };
    let call = [("c1.i1", "apply_patch", patch(CD), ok)];
    apply(&mut t, turn(1, shell_in("c1", "/w/sub/中 文", &call)));
    assert_eq!(
        inner_steps(&t),
        [
            s("edit", "sub/中 文/笔记😀.txt", "add"),
            s("edit", "/外面.txt", "add"),
            s("edit", "sub/新.txt", "update"),
        ]
    );
    let from = t
        .entries
        .iter()
        .rev()
        .find_map(|e| {
            e.segment
                .as_ref()?
                .steps
                .iter()
                .find(|s| !s.inner.is_empty())
        })
        .and_then(|s| s.inner.get(2))
        .and_then(|s| s.arg(crate::transcript::inner::FROM).map(str::to_owned));
    assert_eq!(
        from.as_deref(),
        Some("sub/中 文/旧.txt"),
        "改名以前的也照它摆"
    );
    assert_eq!(
        listed(&t),
        [
            ("sub/中 文/笔记😀.txt".to_owned(), 1, 0),
            ("/外面.txt".to_owned(), 1, 0),
            ("sub/新.txt".to_owned(), 1, 1),
        ]
    );
    // 「文件修改」那一页照日志读：同一个会话目录摆出同样的路径。
    let texts = crate::config::Config::builtin().unwrap().text_shared();
    let mut lookup = Lookup::new(texts, "sub/新.txt".into()).within(Some("/w".into()));
    for push in turn(1, shell_in("c1", "/w/sub/中 文", &call)) {
        lookup.push(push);
    }
    assert_eq!(lookup.finish().len(), 1);
    // 调用时的目录就是会话目录的、没记的：照补丁里写的原样。
    for cwd in ["/w", ""] {
        let mut t = Transcript {
            workdir: Some("/w".into()),
            ..Transcript::default()
        };
        apply(&mut t, turn(1, shell_in("c1", cwd, &call)));
        assert_eq!(
            inner_steps(&t),
            [
                s("edit", "笔记😀.txt", "add"),
                s("edit", "../../../外面.txt", "add"),
                s("edit", "../新.txt", "update"),
            ],
            "{cwd:?}"
        );
    }
}
