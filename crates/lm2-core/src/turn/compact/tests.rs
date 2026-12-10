//! 压缩的测试：换掉到哪、压完以后的请求、摘要请求、估的用量（不联网：摘要请求的来回由端到端测试管）。

use std::path::{Path, PathBuf};

use lm2_net::Body as _;

use super::{Trigger, plan, used};
use crate::openai::{Call, Reply};
use crate::record::{self, Usage};
use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;
use crate::turn::body::Body;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/compact"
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
        window: Some(100_000),
        ..Model::default()
    };
    Conn::new(&Paths::under(root), &model).expect("备得好")
}

/// 编出来的请求里 `messages` 那一截（去掉开头的系统提示和结尾的工具说明），和先报的长度对不对得上。
fn encoded(conn: &Conn, mut body: Body<'_>) -> String {
    let len = body.len().expect("数得出");
    let mut out = Vec::new();
    body.write_to(&mut out).expect("编得出");
    assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
    let text = String::from_utf8(out).expect("utf8");
    let start = String::from_utf8_lossy(&conn.ends().head).len();
    text[start..text.len() - conn.ends().tail.len()].to_owned()
}

fn reply(text: &str, input: u64) -> Vec<u8> {
    let said = Reply {
        text: text.into(),
        usage: Usage {
            input,
            output: 10,
            ..Usage::default()
        },
        ..Reply::default()
    };
    record::assistant(&said, "p/m")
}

#[test]
fn a_long_turn_is_replaced_by_the_summary_and_the_short_tail_stays() {
    let root = scratch("cut");
    let conn = conn(&root);
    let s = store::create(&Paths::under(&root).data, "s1", Path::new("/w"), "p/m").expect("建得了");
    let long = "长".repeat(40_000);
    for line in [
        record::user(&long, Some("<env/>\n")),
        reply("第一答", 50_000),
        record::end("completed", None),
        record::user("第二句", None),
        reply("第二答", 50_100),
        record::end("completed", None),
    ] {
        s.append(&line).expect("写得进");
    }
    let plan = plan(&s, &conn, false).expect("读得了").expect("有能压的");
    assert_eq!(plan.upto, 1, "长的那一句压掉，后面短的几组留作尾巴");
    let estimate = used(&s, &conn).expect("读得了");
    assert!(estimate >= 50_110, "锚是最近一次报的用量：{estimate}");
    s.append(&record::compact(&record::Compaction {
        upto: 1,
        trigger: "manual".into(),
        summary: "说了一大段长字。".into(),
        notes: super::texts::notes(&[], 1),
        ..record::Compaction::default()
    }))
    .expect("写得进");
    let after = encoded(&conn, Body::new(&conn, &s, s.len()));
    assert!(!after.contains("长长长"), "压掉的不再发");
    assert!(
        after.starts_with(r#",{"role":"user","content":"<conversation-checkpoint>"#),
        "{after}"
    );
    assert!(after.contains("说了一大段长字。"));
    // 同发行版：环境说明随被换掉的那一句一起没了，摘要那一块自己成一条（后面是回答）；压缩以后头一个回合开始时另带
    // （`prompt::facts`，旧程序内核每个回合开始照有效历史查一遍）。
    assert!(
        after.contains(r#"</conversation-checkpoint>\n"},{"role":"assistant""#)
            && !after.contains("<env/>"),
        "摘要那一块不接环境说明：{after}"
    );
    assert!(
        after.contains(r#"{"role":"assistant","content":"第一答"}"#),
        "尾巴原样留着"
    );
    let summary = encoded(&conn, Body::summary(&conn, &s, 4, "写摘要", false));
    assert!(
        summary.ends_with(r#",{"role":"user","content":"第二句\n写摘要"}"#),
        "指令并进最后一句：{summary}"
    );
    // 撤掉压缩那一条以后照旧整份发。
    s.log().skip(6, 7);
    let whole = encoded(&conn, Body::new(&conn, &s, s.len()));
    assert!(whole.contains("长长长") && !whole.contains("conversation-checkpoint"));
    drop(s);
    let reopened = store::open(&Paths::under(&root).data, "s1").expect("开得了");
    assert_eq!(
        reopened.log().checkpoint(reopened.len()).map(|c| c.upto),
        Some(1),
        "重开以后照日志里的标记认出压缩"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_call_and_its_result_are_not_split_and_unheard_words_are_not_compacted() {
    let root = scratch("groups");
    let conn = conn(&root);
    let s = store::create(&Paths::under(&root).data, "s1", Path::new("/w"), "p/m").expect("建得了");
    let calls = Reply {
        calls: vec![Call {
            id: "c1".into(),
            name: "read".into(),
            arguments: r#"{"file_path":"a.txt"}"#.into(),
        }],
        ..Reply::default()
    };
    let big = "大".repeat(30_000);
    for line in [
        record::user("一", Some("<env/>\n")),
        record::assistant_timed(
            &calls,
            "p/m",
            Some(&record::Timing {
                seen: 1,
                ..record::Timing::default()
            }),
        ),
        record::tool("c1", "read", true, &big),
        record::assistant_timed(
            &Reply {
                text: "读完了".into(),
                ..Reply::default()
            },
            "p/m",
            Some(&record::Timing {
                seen: 3,
                ..record::Timing::default()
            }),
        ),
        record::end("completed", None),
        record::user("还没被听到的一句", None),
    ] {
        s.append(&line).expect("写得进");
    }
    let plan = plan(&s, &conn, false).expect("读得了").expect("有能压的");
    assert_eq!(plan.upto, 3, "调用和它的结果一起压掉，切在下一次回答前面");
    assert_eq!(plan.paths, ["a.txt"], "压掉的那一截读过的文件记进清单");
    // 还没被听到的那一句不压：边界在它前面，只有它的那一截压不了。
    let s2 =
        store::create(&Paths::under(&root).data, "s2", Path::new("/w"), "p/m").expect("建得了");
    s2.append(&record::user("只有一句", Some("<env/>\n")))
        .expect("写得进");
    assert!(plan_none(&s2, &conn), "一句话都没回过：没有能压的");
    assert_eq!(Trigger::Overflow.name(), "overflow");
    let _ = std::fs::remove_dir_all(root);
}

fn plan_none(s: &store::Session, conn: &Conn) -> bool {
    plan(s, conn, false).expect("读得了").is_none()
}

#[test]
fn the_line_leaves_room_for_the_output_and_follows_the_config() {
    let root = scratch("line");
    let mut c = conn(&root);
    c.window = Some(1_000_000);
    assert_eq!(super::line(&c), Some(850_000), "1M 窗口：窗口的 85%");
    c.window = Some(100_000);
    assert_eq!(super::line(&c), Some(75_000), "小窗口：减去输出预留和余量");
    c.line_percent = 50;
    assert_eq!(super::line(&c), Some(50_000));
    c.window = None;
    assert_eq!(super::line(&c), None, "不知道窗口的不主动压");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_environment_lines_are_not_carried_into_the_lead() {
    // 同发行版（2026-11-25 帮手二十四拿发行版比过 `/compact`）：被换掉的那几句带着的环境说明（头一句的整段、shell 集成 `cd` 以后
    // 单带的一行）不接在摘要后面；摘要那一块和后面挨着的你说的话并成一条。环境说明在压缩以后头一个回合开始时另带
    // （`prompt::facts`）。
    let root = scratch("moved");
    let conn = conn(&root);
    let s = store::create(&Paths::under(&root).data, "s1", Path::new("/w"), "p/m").expect("建得了");
    for line in [
        record::user("第一句", Some("<env cwd=\"/a\"/>\n<session/>\n")),
        reply("第一答", 100),
        record::end("completed", None),
        record::user("第二句", Some("<env cwd=\"/b\"/>\n")),
        reply("第二答", 200),
        record::end("completed", None),
        record::user("第三句", None),
        reply("第三答", 300),
        record::end("completed", None),
    ] {
        s.append(&line).expect("写得进");
    }
    s.append(&record::compact(&record::Compaction {
        upto: 6,
        trigger: "manual".into(),
        summary: "前两句。".into(),
        notes: super::texts::notes(&[], 1),
        ..record::Compaction::default()
    }))
    .expect("写得进");
    let after = encoded(&conn, Body::new(&conn, &s, s.len()));
    assert!(
        after.contains(r#"</conversation-checkpoint>\n第三句"}"#),
        "{after}"
    );
    assert!(
        !after.contains("/a") && !after.contains("/b") && !after.contains("<session/>"),
        "{after}"
    );
}
