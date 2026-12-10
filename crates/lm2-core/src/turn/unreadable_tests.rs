//! 日志里有一条读不懂的记录时（2026-11-28 审计第 4 条补的事实），拼请求的这个错不算可重试的：原来照「读写出错」归成 `retryable`，
//! 腾出空间以后每一轮白重试五次、一个请求也发不出去。日志读不懂重试也一样，照「其他」报。

use std::io::Read as _;
use std::path::{Path, PathBuf};

use lm2_net::Body as _;

use super::body::Body;
use super::request::{To, send};
use crate::record;
use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;

fn root() -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test"
    ))
    .join(format!("unreadable-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn an_unreadable_record_is_not_retried() {
    // 一个只收不答的本机服务：读到对方关了为止（请求体写到一半出错，程序这一头会关）。
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("占得到端口");
    let port = listener.local_addr().expect("有端口").port();
    let serving = std::thread::Builder::new()
        .name("unreadable-sink".into())
        .spawn(move || {
            if let Ok((mut c, _)) = listener.accept() {
                let mut sink = Vec::new();
                let _ = c.read_to_end(&mut sink);
            }
        })
        .expect("起得了线程");
    let root = root();
    let paths = Paths::under(&root);
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: format!("http://127.0.0.1:{port}"),
        key: None,
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let s = store::create(&paths.data, "s1", Path::new("/w"), "p/m").expect("建得了");
    s.append(&record::user("😀第一句", None)).expect("写得进");
    // 半截的回答（旧版留下的、别的原因写坏的）：写日志的一层不看内容，照原样写得进。
    s.append(r#"{"k":"assistant","text":"长回答开头，写到一半"#.as_bytes())
        .expect("写得进");
    s.append(&record::user("第三句：中文结尾", None))
        .expect("写得进");
    let mut body = Body::new(&conn, &s, s.len());
    let mut out = Vec::new();
    let e = body.write_to(&mut out).expect_err("编不出来");
    assert!(record::unreadable::is(&e), "认得出是读不懂的记录：{e}");
    let mut body = Body::new(&conn, &s, s.len());
    let cancel = lm2_net::Cancel::new();
    let failed = send(&conn, &To::session(&s), &mut body, &cancel, &mut |_| {})
        .err()
        .expect("发不出去");
    let (failure, _) = *failed;
    assert_eq!(failure.class, "other", "不重试：{}", failure.detail);
    assert!(failure.detail.contains("读不懂"), "{}", failure.detail);
    assert_eq!(s.log().unsound().expect("核得了"), Some(1), "坏的是第二行");
    drop(serving);
    let _ = std::fs::remove_dir_all(root);
}
