//! 截短重试再截到哪（照旧程序 `kernel/session/shorten.rs` 的 `next_cut`；发行版的实测场景：摘要请求报超长两次，两边
//! 截到的都是同一句话起）。

use std::path::{Path, PathBuf};

use super::{first_is_reply, next_cut};
use crate::openai::{Call, Reply};
use crate::record;
use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/compact-shorten"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn groups_are_dropped_from_the_oldest_and_one_is_always_kept() {
    let root = scratch("cut");
    let paths = Paths::under(&root);
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let s = store::create(&paths.data, "s1", Path::new("/w"), "p/m").expect("建得了");
    let said = |t: &str| Reply {
        text: t.into(),
        ..Reply::default()
    };
    // 第 0 行一句话，1 行回答带一次调用，2 行结果，3 行回答；4、5 一组；6、7 一组。
    s.append(&record::user("一", None)).unwrap();
    let called = Reply {
        calls: vec![Call {
            id: "c".into(),
            name: "read".into(),
            arguments: "{}".into(),
        }],
        ..Reply::default()
    };
    s.append(&record::assistant(&called, "p/m")).unwrap();
    s.append(&record::tool("c", "read", true, &"x".repeat(4000)))
        .unwrap();
    s.append(&record::assistant(&said("好"), "p/m")).unwrap();
    for t in ["二", "三"] {
        s.append(&record::user(t, None)).unwrap();
        s.append(&record::assistant(&said("好"), "p/m")).unwrap();
    }
    let upto = s.len();
    // 切得开的地方：0、1、3、4、5、6、7 一共七组（结果那一行不切）；没报超了多少的截 20%，向上取整是两组，留下的从第 3 行起。
    assert_eq!(next_cut(&conn, &s, upto, 0, None), Some(3));
    // 报了超了多少的：截掉的估算刚好盖过它（结果那一行约 1000 token，在第二组里：截掉头两组，同上）。
    assert_eq!(next_cut(&conn, &s, upto, 0, Some(900)), Some(3));
    // 超得少的只截一组。
    assert_eq!(next_cut(&conn, &s, upto, 0, Some(1)), Some(1));
    // 盖不过的截到只剩一组。
    assert_eq!(next_cut(&conn, &s, upto, 0, Some(1_000_000)), Some(7));
    // 只剩一组的截不动。
    assert_eq!(next_cut(&conn, &s, upto, 7, None), None);
    assert!(first_is_reply(&s, 1, upto));
    assert!(!first_is_reply(&s, 4, upto));
}
