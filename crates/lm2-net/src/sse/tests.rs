use std::io::{BufReader, Read};

use super::*;

/// 读出全部事件：`(event, data)`。`chunk` 是底下每次最多交几个字节（测行尾、BOM 被切开的样子）。
fn events(text: &[u8], chunk: usize) -> Vec<(String, String)> {
    let mut src = BufReader::with_capacity(chunk, text);
    let mut sse = Sse::new(&mut src);
    let mut out = Vec::new();
    while let Some(data) = sse.next().expect("读得出") {
        let data = data.to_owned();
        out.push((sse.event().to_owned(), data));
    }
    out
}

fn check(text: &str, want: &[(&str, &str)]) {
    let want: Vec<(String, String)> = want
        .iter()
        .map(|(e, d)| (e.to_string(), d.to_string()))
        .collect();
    for chunk in [1, 2, 3, 7, 4096] {
        assert_eq!(
            events(text.as_bytes(), chunk),
            want,
            "{text:?} 每次 {chunk} 字节"
        );
    }
}

#[test]
fn lines_and_events() {
    check("data: a\n\ndata: b\n\n", &[("", "a"), ("", "b")]);
    // 多行 data 用 \n 接起来；冒号后面只去一个空格
    check(
        "data: one\ndata:two\ndata:  three\n\n",
        &[("", "one\ntwo\n three")],
    );
    // 空的 data 也是一个事件；没有 data 的事件不交
    check("data\n\nevent: x\n\ndata:\n\n", &[("", ""), ("", "")]);
    // 注释、id、retry、不认识的格不管
    check(
        ": ping\nid: 7\nretry: 100\nfoo: bar\ndata: x\n\n:only comment\n\n",
        &[("", "x")],
    );
}

#[test]
fn line_endings() {
    check(
        "data: a\r\n\r\ndata: b\r\rdata: c\n\n",
        &[("", "a"), ("", "b"), ("", "c")],
    );
    check("data: a\r\ndata: b\r\n\r\n", &[("", "a\nb")]);
    // \r 之后不是 \n 的，后面是新的一行
    check("data: a\rdata: b\r\r", &[("", "a\nb")]);
}

#[test]
fn last_event_without_blank_line() {
    check("data: a\n\ndata: tail", &[("", "a"), ("", "tail")]);
    check("data: a\n\ndata: tail\n", &[("", "a"), ("", "tail")]);
    check("", &[]);
    check("\n\n", &[]);
}

#[test]
fn bom_is_dropped_only_at_the_start() {
    check("\u{feff}data: a\n\n", &[("", "a")]);
    check("\u{feff}: hi\ndata: a\n\n", &[("", "a")]);
    // 中间的 U+FEFF 是字，不去
    check("data: a\n\n\u{feff}data: b\n\n", &[("", "a")]);
    check("data: \u{feff}b\n\n", &[("", "\u{feff}b")]);
}

#[test]
fn event_names() {
    check(
        "event: delta\ndata: 1\n\ndata: 2\n\nevent: done\nevent: end\ndata: 3\n\n",
        &[("delta", "1"), ("", "2"), ("end", "3")],
    );
    // 没 data 的事件的名字不带到下一个
    check("event: lost\n\ndata: x\n\n", &[("", "x")]);
}

#[test]
fn not_utf8_is_an_error() {
    let mut src: &[u8] = b"data: \xff\n\n";
    let mut sse = Sse::new(&mut src);
    let e = sse.next().expect_err("不是 UTF-8");
    assert_eq!(e.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn read_errors_pass_through() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::TimedOut, "慢"))
        }
    }
    let mut src = BufReader::new(Broken);
    let mut sse = Sse::new(&mut src);
    assert_eq!(
        sse.next().expect_err("出错").kind(),
        io::ErrorKind::TimedOut
    );
}

#[test]
fn long_lines_across_many_reads() {
    let long = "x".repeat(100_000);
    let text = format!("data: {long}\n\ndata: y\n\n");
    assert_eq!(
        events(text.as_bytes(), 1000),
        vec![(String::new(), long), (String::new(), "y".into())]
    );
}

#[test]
fn an_event_without_its_blank_line_at_the_end_is_cut() {
    // 2026-11-28 帮手四十九：同旧程序 `sse.finish()` 冲出来的那一条，解码器照它分「半段 JSON」和「不是 JSON」。
    let mut src: &[u8] = b"data: a\n\ndata: b";
    let mut sse = Sse::new(&mut src);
    assert_eq!(sse.next().unwrap(), Some("a"));
    assert!(!sse.cut());
    assert_eq!(sse.next().unwrap(), Some("b"));
    assert!(sse.cut());
    assert_eq!(sse.next().unwrap(), None);
}

/// 读到出错为止：交回读出的 `data` 和那个错（清单戊 2）。
fn until_error(text: &[u8], event: usize, total: u64) -> (Vec<String>, std::io::Error) {
    let mut src = BufReader::with_capacity(64, text);
    let mut sse = Sse::new(&mut src).limits(event, total);
    let mut out = Vec::new();
    loop {
        match sse.next() {
            Ok(Some(data)) => out.push(data.to_owned()),
            Ok(None) => panic!("没超上限：{out:?}"),
            Err(e) => return (out, e),
        }
    }
}

/// 一直吐数据不换行的（`base_url` 指错了）：一行攒过上限就停，不一直涨内存 📈。
#[test]
fn a_line_without_end_stops_at_the_limit() {
    let mut text = "data: 开头的中文🙂".as_bytes().to_vec();
    text.extend(std::iter::repeat_n(b'x', 1 << 20));
    let (got, e) = until_error(&text, 64 * 1024, u64::MAX);
    assert!(got.is_empty());
    assert!(Sse::too_big(&e), "{e}");
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    let mut src: &[u8] = b"data: \xff\n\n";
    let bad = Sse::new(&mut src).next().expect_err("不是 UTF-8");
    assert!(!Sse::too_big(&bad), "别的读不懂不算超了上限");
}

/// 一个事件由很多行 `data` 接起来、接过上限的也停；没超的照常交出。原话照旧程序（界面照它换成英文）。
#[test]
fn an_event_of_many_lines_stops_at_the_limit() {
    let mut text = String::from("data: 第一个事件 ✅\n\n");
    for _ in 0..200 {
        text.push_str("data: 中文一行，表情 🎉，再来一些字把它拉长一点点\n");
    }
    text.push('\n');
    let (got, e) = until_error(text.as_bytes(), 4096, u64::MAX);
    assert_eq!(got, ["第一个事件 ✅"]);
    assert!(Sse::too_big(&e));
    assert_eq!(e.to_string(), "流里一条事件超过 0 MiB，不再往下读");
    let (_, e) = until_error(text.as_bytes(), 2 << 20, 4096);
    assert!(Sse::too_big(&e));
    // 默认的上限：16 MiB 一个事件。
    assert_eq!(super::EVENT_LIMIT, 16 << 20);
}

/// 每个事件都不大、加起来过了一次回答的上限的也停。
#[test]
fn the_whole_reply_stops_at_the_total_limit() {
    let one = "data: 一段回答的字🙂\n\n";
    let text = one.repeat(100);
    let (got, e) = until_error(text.as_bytes(), 1 << 20, 1000);
    let each = "一段回答的字🙂".len();
    assert_eq!(got.len(), 1000 / each, "过了上限的那一个不交");
    assert!(Sse::too_big(&e));
    assert!(e.to_string().starts_with("一次回答超过"), "{e}");
}
