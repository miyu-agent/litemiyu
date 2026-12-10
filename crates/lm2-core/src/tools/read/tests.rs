//! `read`：读图片的几条照旧程序 `lm-engine/tests/basesystem/read_image.rs` 搬来（2026-11-27 帮手四十一，断言照搬：说法的编号去掉
//! `software/basesystem/`，效果换成这一步记下的 `files`）；读文本的编码、目录分页、相近的名字、参数照 serde 报错几条是照发行版的
//! 结果新写的（`bench/toolcmp.py` 比过）。临时目录在 `target/lm2-test/` 下。

use std::path::PathBuf;

use crate::fs::tests::Scratch;
use crate::tools::{Done, Seen, run, run_in};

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

fn jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08];
    bytes.extend(height.to_be_bytes());
    bytes.extend(width.to_be_bytes());
    bytes.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xFF, 0xD9]);
    bytes
}

fn webp(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"RIFF\x00\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x00\x00\x00\x00".to_vec();
    bytes.extend(&(width - 1).to_le_bytes()[..3]);
    bytes.extend(&(height - 1).to_le_bytes()[..3]);
    bytes
}

fn read(s: &Scratch, name: &str) -> Done {
    run(
        "read",
        &format!(r#"{{"file_path":"{name}"}}"#),
        &s.0,
        &|| false,
    )
}

/// 读过一个文件：真实的位置、整份内容的哈希。
fn read_effect(s: &Scratch, name: &str, bytes: &[u8]) -> Vec<(PathBuf, String)> {
    vec![(
        crate::fs::real_path(&s.0.join(name)).expect("换得了"),
        crate::drivers::media::sha256(bytes),
    )]
}

#[test]
fn each_kind_comes_back_as_a_picture_whatever_its_name() {
    let s = Scratch::new("read-image-kinds");
    let cases = [
        ("a.png", png(3, 2), "image/png", 3, 2),
        ("b.gif", gif(5, 4).to_vec(), "image/gif", 5, 4),
        ("c.jpg", jpeg(32, 16), "image/jpeg", 32, 16),
        ("d.webp", webp(7, 9), "image/webp", 7, 9),
        // 看开头的字节认，不看扩展名。
        ("photo.dat", png(1, 1), "image/png", 1, 1),
    ];
    for (name, bytes, media_type, width, height) in cases {
        std::fs::write(s.0.join(name), &bytes).unwrap();
        let done = read(&s, name);
        assert!(done.ok, "{name}");
        assert!(done.output.is_empty(), "只交图，不另写字：{name}");
        assert_eq!(done.images().len(), 1, "{name}");
        let picture = &done.images()[0];
        assert_eq!(picture.bytes, bytes, "{name}");
        assert_eq!(picture.media_type, media_type, "{name}");
        assert_eq!((picture.width, picture.height), (width, height), "{name}");
        let said = done.said.as_ref().expect("有说法");
        assert_eq!(said.key, "read/image");
        assert_eq!(
            said.fields,
            [("width", width.to_string()), ("height", height.to_string())]
        );
        assert_eq!(done.files(), read_effect(&s, name, &bytes), "{name}");
    }
    // offset、limit 不管。
    let done = run(
        "read",
        r#"{"file_path":"a.png","offset":5,"limit":1}"#,
        &s.0,
        &|| false,
    );
    assert_eq!(done.images().len(), 1);
}

#[test]
fn too_big_files_are_refused_but_read_through_for_the_hash() {
    let s = Scratch::new("read-image-big");
    let mut big = png(10, 10);
    big.resize(6 * 1024 * 1024, 7);
    std::fs::write(s.0.join("big.png"), &big).unwrap();
    let done = read(&s, "big.png");
    assert!(!done.ok);
    assert!(done.images().is_empty());
    assert_eq!(
        done.output,
        "\"big.png\" is 6.0 MiB, over the 5 MiB image limit. A smaller copy made with a command can be read.\n"
    );
    let said = done.said.as_ref().expect("有说法");
    assert_eq!(said.key, "read/image-too-big");
    assert!(said.fields.contains(&("size", "6.0 MiB".to_owned())));
    assert_eq!(done.files(), read_effect(&s, "big.png", &big));
    // 多一个字节就拦；正好 5 MiB 的照读。
    let mut over = png(10, 10);
    over.resize(5 * 1024 * 1024 + 1, 0);
    std::fs::write(s.0.join("over.png"), &over).unwrap();
    assert!(!read(&s, "over.png").ok);
    let mut edge = png(10, 10);
    edge.resize(5 * 1024 * 1024, 0);
    std::fs::write(s.0.join("edge.png"), &edge).unwrap();
    assert_eq!(read(&s, "edge.png").images().len(), 1);
}

#[test]
fn too_wide_images_are_refused() {
    let s = Scratch::new("read-image-wide");
    std::fs::write(s.0.join("wide.png"), png(9000, 10)).unwrap();
    let done = read(&s, "wide.png");
    assert!(!done.ok);
    assert!(done.images().is_empty());
    // 2026-12-08 帮手一百五十九（PX-1）：上限从 8000 改成 2000，这一句跟着改（给模型看的字，等项目主人过目）。
    assert_eq!(
        done.output,
        "\"wide.png\" is 9000×10 pixels, over the 2000-pixel image side limit. A smaller copy made with a command can be read.\n"
    );
    let said = done.said.as_ref().expect("有说法");
    assert_eq!(said.key, "read/image-too-wide");
    assert!(said.fields.contains(&("width", "9000".to_owned())));
    assert!(said.fields.contains(&("height", "10".to_owned())));
    assert_eq!(done.files(), read_effect(&s, "wide.png", &png(9000, 10)));
    // 正好在上限上的读得出、多一个像素的拦下（PX-1：上限 2000，不再解码，夹具回到只有文件头的假图）。
    std::fs::write(s.0.join("square.png"), png(2000, 2000)).unwrap();
    assert_eq!(read(&s, "square.png").images().len(), 1);
    std::fs::write(s.0.join("tall.png"), png(10, 2001)).unwrap();
    assert!(!read(&s, "tall.png").ok);
}

#[test]
fn an_image_that_cannot_be_measured_is_binary() {
    let s = Scratch::new("read-image-broken");
    let broken = b"\x89PNG\r\n\x1a\nnot really".to_vec();
    std::fs::write(s.0.join("broken.png"), &broken).unwrap();
    let done = read(&s, "broken.png");
    assert!(!done.ok);
    assert!(done.images().is_empty());
    assert_eq!(done.output, "\"broken.png\" is a binary file.\n");
    assert_eq!(done.said.as_ref().expect("有说法").key, "read/binary");
    assert_eq!(done.files(), read_effect(&s, "broken.png", &broken));
}

#[test]
fn the_description_says_images_are_read_too() {
    assert!(crate::prompt::TOOLS.contains("Read a text file or an image, or list a directory."));
}

/// 照发行版：UTF-16（带 BOM）、不是 UTF-8 的单字节编码都照字读（坏字节换成替代字），开头 8 KiB 里有 NUL 的才算二进制；带 BOM
/// 的 UTF-8 不印 BOM；超长的行截在 2000 个字、接一个 `…`。
#[test]
fn encodings_are_read_as_text_like_the_release() {
    let s = Scratch::new("read-encodings");
    let put = |name: &str, bytes: &[u8]| std::fs::write(s.0.join(name), bytes).unwrap();
    let mut wide: Vec<u8> = vec![0xFF, 0xFE];
    wide.extend("hello\n".encode_utf16().flat_map(u16::to_le_bytes));
    put("u16.txt", &wide);
    put("latin1.txt", b"caf\xe9\n");
    put("bom.txt", b"\xef\xbb\xbfwith bom\n");
    put("nul.txt", b"text then\x00nul\n");
    put("long.txt", "x".repeat(2001).as_bytes());
    assert_eq!(read(&s, "u16.txt").output, "1\thello\n");
    assert_eq!(read(&s, "latin1.txt").output, "1\tcaf\u{FFFD}\n");
    assert_eq!(read(&s, "bom.txt").output, "1\twith bom\n");
    let nul = read(&s, "nul.txt");
    assert_eq!(
        (nul.ok, nul.output.as_str()),
        (false, "\"nul.txt\" is a binary file.\n")
    );
    assert_eq!(
        read(&s, "long.txt").output,
        format!("1\t{}…\n", "x".repeat(2000))
    );
}

/// 照发行版：目录 2000 项一页，`offset` 翻页、过了末尾说一句；空目录说是空的。
#[test]
fn directories_are_paged_like_the_release() {
    let s = Scratch::new("read-dirs");
    std::fs::create_dir(s.0.join("big")).unwrap();
    std::fs::create_dir(s.0.join("none")).unwrap();
    for n in 0..2100 {
        std::fs::write(s.0.join(format!("big/f{n:04}")), "").unwrap();
    }
    let first = read(&s, "big").output;
    assert!(first.starts_with("f0000\n"));
    assert!(first.ends_with("f1999\n(Entries 1-2000 of 2100. Next: offset=2001.)\n"));
    let next = run(
        "read",
        r#"{"file_path":"big","offset":2001}"#,
        &s.0,
        &|| false,
    )
    .output;
    assert!(
        next.starts_with("f2000\n") && next.ends_with("f2099\n"),
        "{next}"
    );
    let past = run(
        "read",
        r#"{"file_path":"big","offset":5000}"#,
        &s.0,
        &|| false,
    )
    .output;
    assert_eq!(
        past,
        "(offset 5000 is past the directory's 2100 entries.)\n"
    );
    assert_eq!(read(&s, "none").output, "(It is empty.)\n");
}

/// 照发行版：找不到的列同一个目录里相近的名字（最多 3 个）；路径写模型给的原样。
#[test]
fn a_missing_file_lists_near_names() {
    let s = Scratch::new("read-similar");
    std::fs::write(s.0.join("a.txt"), "x").unwrap();
    std::fs::write(s.0.join("README.md"), "x").unwrap();
    assert_eq!(
        read(&s, "a.tx").output,
        "There is no file or directory at \"a.tx\".\nDid you mean \"a.txt\"?\n"
    );
    // 不分大小写的文件系统（macOS 默认的 APFS）上 `readme.md` 打开的就是 `README.md`：照常读到，同发行版；分大小写的才报找不到、
    // 列出只差大小写的那一个。
    let case_blind = s.0.join("readme.md").exists();
    let expected = match case_blind {
        true => "1\tx\n",
        false => "There is no file or directory at \"readme.md\".\nDid you mean \"README.md\"?\n",
    };
    assert_eq!(read(&s, "readme.md").output, expected);
    assert_eq!(
        read(&s, "./nothing").output,
        "There is no file or directory at \"./nothing\".\n"
    );
}

/// 照发行版：参数照 serde 的写法报错（带位置）；写成字符串的整数先照参数格式修正；负数、0 照默认。
#[test]
fn arguments_are_read_like_serde() {
    let s = Scratch::new("read-args");
    std::fs::write(s.0.join("a.txt"), "1\n2\n3\n").unwrap();
    let out = |args: &str| run("read", args, &s.0, &|| false).output;
    assert_eq!(
        out("{}"),
        "Bad arguments: missing field `file_path` at line 1 column 2.\n"
    );
    assert_eq!(
        out(r#"{"file_path":3}"#),
        "Bad arguments: invalid type: integer `3`, expected a string at line 1 column 14.\n"
    );
    assert_eq!(
        out(r#"{"file_path":"a.txt","offset":1.5}"#),
        "Bad arguments: invalid type: floating point `1.5`, expected i64 at line 1 column 33.\n"
    );
    assert_eq!(
        out(r#"{"file_path":"a.txt","offset":"2","limit":"1"}"#),
        "2\t2\n(Lines 2-2 of 3. Next: offset=3.)\n"
    );
    assert_eq!(
        out(r#"{"file_path":"a.txt","offset":-3,"limit":0}"#),
        "1\t1\n2\t2\n3\t3\n"
    );
}

/// 太大的图（开头是 PNG）撑成几 GB 的稀疏文件（LM-40）：算哈希时叫停了就不往下读，照读不了交回、不记读过。数的是问了几次叫停。
#[test]
fn a_huge_picture_stops_hashing_when_asked() {
    let s = Scratch::new("read-image-huge");
    let path = s.0.join("巨大的图🙂.png");
    std::fs::write(&path, png(10, 10)).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(4 << 30)
        .unwrap();
    let asked = std::cell::Cell::new(0u32);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() >= 3
    };
    let done = run("read", r#"{"file_path":"巨大的图🙂.png"}"#, &s.0, &stop);
    assert!(!done.ok);
    assert_eq!(
        done.said.as_ref().expect("有说法").key,
        "common/failed",
        "{}",
        done.output
    );
    assert!(done.files().is_empty(), "没读完的不记读过");
    assert_eq!(asked.get(), 3, "问到第三次就停下");
    std::fs::remove_file(&path).unwrap();
}

/// 读过的二进制文件（整份算了哈希）`write` 盖得了；读到一半被叫停的不记成读过，`write` 回「先读」（LM-40 和 WG-1 挨着的那一处）。
#[test]
fn a_binary_read_through_can_be_overwritten_but_a_cancelled_one_cannot() {
    let s = Scratch::new("read-binary-then-write");
    std::fs::write(s.0.join("权重🙂.bin"), b"\0\x01\xE4\xB8\xAD").unwrap();
    let done = read(&s, "权重🙂.bin");
    assert_eq!(done.files().len(), 1, "读完的记成读过");
    let mut seen = Seen::default();
    seen.note(done.files());
    let wrote = run_in(
        "write",
        r#"{"file_path":"权重🙂.bin","content":"新的😀\n"}"#,
        &s.0,
        &|| false,
        None,
        Some(&seen),
    );
    assert!(wrote.ok, "{}", wrote.output);
    let big = s.0.join("大的🙂.bin");
    std::fs::write(&big, b"\0binary").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&big)
        .unwrap()
        .set_len(1 << 30)
        .unwrap();
    let asked = std::cell::Cell::new(0u32);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() >= 3
    };
    let done = run("read", r#"{"file_path":"大的🙂.bin"}"#, &s.0, &stop);
    assert!(done.files().is_empty(), "叫停的不记成读过");
    let mut seen = Seen::default();
    seen.note(done.files());
    let wrote = run_in(
        "write",
        r#"{"file_path":"大的🙂.bin","content":"新的😀\n"}"#,
        &s.0,
        &|| false,
        None,
        Some(&seen),
    );
    assert!(!wrote.ok);
    assert_eq!(
        wrote.said.as_ref().expect("有说法").key,
        "common/not-read",
        "{}",
        wrote.output
    );
    std::fs::remove_file(&big).unwrap();
}

/// 2026-12-08 帮手一百五十九（PX-1）：大图不再缩。一张真的 3840×2160 截图拦下、说宽高和上限，不交图，照样记读过；最长边正好
/// 2000 的真图原样交，字节一个不变；GIF 超过 2000 的同样拦下（以前说「缩不了」）。文件名带中文和表情。
#[test]
fn a_4k_screenshot_is_refused_and_one_within_the_limit_is_given_byte_for_byte() {
    let s = Scratch::new("read-image-limit");
    let shot = crate::drivers::tests_fitted::gray_png(3840, 2160);
    std::fs::write(s.0.join("截图😀.png"), &shot).unwrap();
    let done = read(&s, "截图😀.png");
    assert!(!done.ok);
    assert!(done.images().is_empty(), "超了的不交给模型");
    assert_eq!(
        done.output,
        "\"截图😀.png\" is 3840×2160 pixels, over the 2000-pixel image side limit. A smaller copy made with a command can be read.\n"
    );
    assert_eq!(
        done.said.as_ref().expect("有说法").key,
        "read/image-too-wide"
    );
    assert_eq!(
        done.files(),
        read_effect(&s, "截图😀.png", &shot),
        "照样记读过"
    );
    let edge = crate::drivers::tests_fitted::gray_png(2000, 1125);
    std::fs::write(s.0.join("正好😀.png"), &edge).unwrap();
    let done = read(&s, "正好😀.png");
    assert!(done.ok);
    assert!(done.output.is_empty(), "只交图，不另写字");
    let picture = &done.images()[0];
    assert_eq!(picture.bytes, edge, "原样交");
    assert_eq!((picture.width, picture.height), (2000, 1125));
    let said = done.said.as_ref().expect("有说法");
    assert_eq!(said.key, "read/image");
    std::fs::write(s.0.join("动图😀.gif"), gif(2500, 10)).unwrap();
    let done = read(&s, "动图😀.gif");
    assert!(!done.ok);
    assert!(done.images().is_empty());
    assert_eq!(
        done.output,
        "\"动图😀.gif\" is 2500×10 pixels, over the 2000-pixel image side limit. A smaller copy made with a command can be read.\n"
    );
}
