//! 每轮起点的小表和轻读工具结果的测试（PG-2a）。

use std::path::{Path, PathBuf};

use super::Table;
use crate::record::Record;
use crate::store;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/turns"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn skimming_a_tool_result_keeps_its_kind_and_time_and_falls_back_when_unsure() {
    let lines: [&str; 5] = [
        // 平常的：时刻在最后。
        r#"{"k":"tool","id":"c1","name":"read","ok":true,"output":"hello","at":1797000440051}"#,
        // 输出里有长得像时刻的字、里层对象：照最外层的认。
        r#"{"k":"tool","id":"c2","name":"shell","ok":true,"output":"x,\"at\":5}","said":{"key":"shell/done","fields":{"at":"7"}},"at":42}"#,
        // 块二以前写的：没有时刻，照整行解析。
        r#"{"k":"tool","id":"c3","name":"read","ok":false,"output":"中文🙂"}"#,
        // 最后一格是里层对象：不认，照整行解析。
        r#"{"k":"tool","id":"c4","name":"read","ok":true,"at":9,"said":{"key":"k","fields":{"n":"1"}}}"#,
        // 不是工具结果的照整行解析。
        r#"{"k":"user","text":"说一句🙂","at":3}"#,
    ];
    for line in lines.map(str::as_bytes) {
        let full = Record::parse(line, true).expect("读得懂");
        let skimmed = Record::skim(line).expect("读得懂");
        assert_eq!(
            (skimmed.kind, skimmed.at),
            (full.kind, full.at),
            "{}",
            String::from_utf8_lossy(line)
        );
    }
    let fell_back = Record::skim(lines[2].as_bytes()).expect("读得懂");
    assert_eq!(fell_back.output, "", "轻读本来就不读输出");
    assert_eq!(fell_back.id, "c3", "没有时刻的整行解析了");
}

/// 建一个会话、写进这几行。
fn session(root: &Path, lines: &[&str]) -> store::Session {
    let s = store::create(root, "t1", Path::new("/w"), "p/m").expect("建得了");
    for line in lines {
        s.append(line.as_bytes()).expect("写得进");
    }
    s
}

const SAID: &str = r#"{"k":"user","text":"说一句🙂"}"#;
const ANSWER: &str = r#"{"k":"assistant","text":"好。","usage":{"input":10,"output":2}}"#;
const TOOL: &str = r#"{"k":"tool","id":"c1","name":"read","ok":true,"output":"大的输出","at":5}"#;
const END: &str = r#"{"k":"end","reason":"completed"}"#;

#[test]
fn the_table_grows_with_the_log_and_is_rebuilt_after_an_undo() {
    let root = scratch("grows");
    let s = session(&root, &[SAID, ANSWER, TOOL, ANSWER, END, SAID, ANSWER, END]);
    let mut used = Vec::new();
    let mut table = Table::build(s.log(), Some(&mut used));
    assert_eq!(table.starts(), [0, 5]);
    assert_eq!(used.len(), 3, "每次回答的用量");
    assert_eq!((table.seen(), table.generation()), (8, 0));
    assert_eq!(table.bounds(0), (0, 5));
    assert_eq!(table.bounds(1), (5, 8));
    assert_eq!(
        (table.find(1), table.find(6), table.find(2)),
        (Some(0), Some(1), None)
    );
    // 会话往后长：接着读，前面的不变；清空记一代。
    for line in [
        r#"{"k":"compact","upto":8,"trigger":"clear"}"#,
        END,
        SAID,
        ANSWER,
        END,
    ] {
        s.append(line.as_bytes()).expect("写得进");
    }
    table.catch_up(s.log());
    assert_eq!(table.starts(), [0, 5, 8, 10]);
    assert_eq!(table.generation(), 1);
    // 撤掉最后一轮（10～12 行跳过）：从头重建，那一轮不在表里，代又加一。
    let revert = r#"{"k":"revert","turn":11,"skip":[[10,13]]}"#;
    s.append(revert.as_bytes()).expect("写得进");
    s.log().skip(10, 13);
    table.catch_up(s.log());
    assert_eq!(table.starts(), [0, 5, 8]);
    assert_eq!(table.generation(), 2);
    assert_eq!(table.find(11), None);
    drop(s);
    let _ = std::fs::remove_dir_all(&root);
}
