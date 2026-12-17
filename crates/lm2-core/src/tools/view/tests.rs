//! `view` 的测试（CT-2）：`read/tests.rs` 用过的那几类文件（几种图、太大的、太宽的、量不出大小的、二进制、几种编码、中文和表情结尾、
//! CRLF、空的、目录、没有的、分页、参数不对），参数写 `path` 和写原来 `read` 的 `file_path` 交回的逐字节一样：结果、给人看的那一句、
//! 图、记下的文件（CT-2 时比的是 `view` 和 `read`，CT-3b 删了 `read`）。

use std::path::Path;

use crate::fs::tests::Scratch;
use crate::tools::{Done, run_in};

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

fn gif(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = b"GIF89a".to_vec();
    bytes.extend(width.to_le_bytes());
    bytes.extend(height.to_le_bytes());
    bytes.extend([0, 0, 0, 0x3B]);
    bytes
}

fn call(dir: &Path, name: &str, args: &str) -> Done {
    run_in(name, args, dir, &|| false, None)
}

/// 一次调用交回的全部，逐字节比用。
fn whole(done: &Done) -> String {
    let said = done.said.as_ref().map(|s| (s.key, s.fields.clone(), s.one));
    let images: Vec<_> = done
        .images()
        .iter()
        .map(|p| {
            (
                crate::drivers::media::sha256(&p.bytes),
                &p.media_type,
                p.width,
                p.height,
            )
        })
        .collect();
    format!(
        "{}\n{:?}\n{said:?}\n{images:?}\n{:?}",
        done.ok,
        done.output,
        done.files()
    )
}

#[test]
fn view_gives_the_same_under_path_and_file_path() {
    let s = Scratch::new("view-like-read");
    let mut big = png(10, 10);
    big.resize(6 * 1024 * 1024, 7);
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("a.png", png(3, 2)),
        ("b.gif", gif(4, 5)),
        ("big.png", big),
        ("wide.png", png(5000, 10)),
        ("odd.png", b"\x89PNG\r\n\x1a\nbroken".to_vec()),
        ("bin", b"a\x00b\xFF".to_vec()),
        ("u16.txt", b"\xFF\xFEx\x00\n\x00\x2d\x4e".to_vec()),
        ("bom.txt", b"\xEF\xBB\xBFx\r\ny\r\n".to_vec()),
        ("zh.txt", "一\n二\n三\n结尾😀".as_bytes().to_vec()),
        ("empty.txt", Vec::new()),
        (
            "long.txt",
            (1..=2500)
                .map(|i| format!("{i}\n"))
                .collect::<String>()
                .into_bytes(),
        ),
    ];
    std::fs::create_dir_all(s.0.join("dir/sub")).unwrap();
    std::fs::write(s.0.join("dir/f.txt"), "f").unwrap();
    for (name, bytes) in &files {
        std::fs::write(s.0.join(name), bytes).unwrap();
    }
    let mut cases: Vec<(String, String)> = files
        .iter()
        .map(|(name, _)| (format!("\"{name}\""), String::new()))
        .collect();
    for name in ["dir", "missing.txt", "a.pn"] {
        cases.push((format!("\"{name}\""), String::new()));
    }
    for window in [
        r#","offset":2,"limit":1"#,
        r#","offset":2001"#,
        r#","offset":9999"#,
        r#","limit":0"#,
    ] {
        cases.push(("\"long.txt\"".to_owned(), window.to_owned()));
        cases.push(("\"zh.txt\"".to_owned(), window.to_owned()));
    }
    cases.push(("\"dir\"".to_owned(), r#","offset":2"#.to_owned()));
    for (path, rest) in &cases {
        let view = call(&s.0, "view", &format!(r#"{{"path":{path}{rest}}}"#));
        // 原来的 `read` 的写法也认（CT-3b 删了 `read`，原来逐字节比的是 `read` 交回的）。
        let alias = call(&s.0, "view", &format!(r#"{{"file_path":{path}{rest}}}"#));
        assert_eq!(whole(&alias), whole(&view), "file_path: {path}{rest}");
    }
    // 参数不对的说哪一格、要什么（CT-18）。
    let done = call(&s.0, "view", r#"{"path":"zh.txt","offset":"x"}"#);
    assert!(!done.ok);
    assert!(
        done.output
            .contains("`offset` takes an integer; got the string `x`"),
        "{}",
        done.output
    );
    // 没写路径的说缺了 `path`。
    let done = call(&s.0, "view", "{}");
    assert!(!done.ok);
    assert!(
        done.output.contains("`path` is required"),
        "{}",
        done.output
    );
}

/// 给模型看的说明（CT-9h，项目主人定的原文）：固定是「View a file.」，不照会话能看的种类现场写、不写引导的话。
#[test]
fn the_description_is_view_a_file() {
    let tools = crate::prompt::TOOLS;
    let at = tools.find(r#""name":"view""#).expect("有 view");
    let rest = &tools[at..];
    let description = &rest[..rest.find(r#""parameters""#).expect("有参数")];
    assert_eq!(
        description,
        r#""name":"view","description":"View a file.","#
    );
}

/// 交回了这个模型收不了的种类（CT-9h）：图换成一句客观的话、算出错，不交图、不记读过；文字、目录、出错的照原样（中文、表情结尾、
/// CRLF、UTF-16 带 BOM 的都试）。
#[test]
fn what_the_model_cannot_take_becomes_one_plain_sentence() {
    let s = Scratch::new("view-untaken");
    std::fs::write(s.0.join("a.png"), png(3, 2)).unwrap();
    std::fs::write(s.0.join("zh.txt"), "一\r\n结尾😀").unwrap();
    std::fs::write(s.0.join("u16.txt"), b"\xFF\xFEx\x00\n\x00\x2d\x4e").unwrap();
    let image = call(&s.0, "view", r#"{"path":"a.png"}"#);
    assert_eq!(image.images().len(), 1);
    let done = crate::tools::view::untaken(image);
    assert!(!done.ok);
    assert_eq!(done.output, "This model cannot take this kind of file.\n");
    assert!(done.images().is_empty() && done.files().is_empty());
    assert_eq!(done.said.as_ref().map(|s| s.key), Some("view/untaken"));
    for args in [
        r#"{"path":"zh.txt"}"#,
        r#"{"path":"u16.txt"}"#,
        r#"{"path":"missing.txt"}"#,
        r#"{"path":"."}"#,
    ] {
        let before = whole(&call(&s.0, "view", args));
        let after = whole(&crate::tools::view::untaken(call(&s.0, "view", args)));
        assert_eq!(after, before, "{args}");
    }
}
