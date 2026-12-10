//! 解压和 Python 的 `zlib` 对拍（样本 `testdata/*.gz` 由 `tools/gzip_samples.py` 造，原文这里照同样的办法现造），坏数据一律报错。

use std::io::{self, BufRead, BufReader, Read};

use super::{Gunzip, crc32};

const CATALOG: &[u8] =
    include_bytes!("../../../lm2-core/src/catalog/testdata/models-dev-trimmed.json");

fn xorshift(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x & 0xff) as u8
        })
        .collect()
}

fn text() -> Vec<u8> {
    let lines: Vec<String> = (0..300)
        .map(|i| format!("第{i}行：模型目录 catalog 😀 {}", i * 7919 % 1000))
        .collect();
    format!("{}\n结尾😀", lines.join("\n")).into_bytes()
}

fn far() -> Vec<u8> {
    let block = xorshift(1_234_567, 10_000);
    let mut out = block.clone();
    out.extend((0..21_000).map(|i| b"abcdefghij"[(i * 7) % 10]));
    out.extend(block);
    out
}

/// 样本名字前面那一段对应的原文。
fn original(name: &str) -> Vec<u8> {
    match name.split('-').next() {
        Some("catalog") => CATALOG.to_vec(),
        Some("text") => text(),
        Some("random") => xorshift(0x9E37_79B9_7F4A_7C15, 3000),
        Some("far") => far(),
        Some("empty") => Vec::new(),
        other => panic!("不认得的样本：{other:?}"),
    }
}

fn samples() -> Vec<(String, Vec<u8>)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gzip/testdata");
    let mut out: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .expect("有样本")
        .map(|e| {
            let path = e.expect("读得了").path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(&path).expect("读得了"))
        })
        .collect();
    out.sort();
    out
}

fn sample(name: &str) -> Vec<u8> {
    samples()
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, d)| d)
        .expect("有这个样本")
}

fn gunzip(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    Gunzip::new(data).read_to_end(&mut out)?;
    Ok(out)
}

#[test]
fn every_sample_matches_python_zlib() {
    let all = samples();
    assert!(all.len() >= 40, "{}", all.len());
    for (name, data) in &all {
        let want = original(name);
        assert_eq!(gunzip(data).expect(name), want, "{name}");
        // 底下一次只给一个字节、上面一次只要七个字节：照样一样。
        let mut z = Gunzip::new(BufReader::with_capacity(1, &data[..]));
        let mut got = Vec::new();
        let mut piece = [0u8; 7];
        loop {
            let n = z.read(&mut piece).expect(name);
            if n == 0 {
                break;
            }
            got.extend_from_slice(&piece[..n]);
        }
        assert_eq!(got, want, "{name}（一个字节一个字节）");
        assert_eq!(z.total_out(), want.len() as u64);
    }
}

#[test]
fn the_crc_is_the_standard_one() {
    assert_eq!(crc32(0, b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(crc32(0, b"1234"), b"56789"), 0xCBF4_3926);
}

#[test]
fn a_cut_body_is_an_error_at_every_byte() {
    for name in [
        "text-l6.gz",
        "text-fixed.gz",
        "random-l0.gz",
        "empty-l6.gz",
        "text-flags.gz",
    ] {
        let data = sample(name);
        for k in 0..data.len() {
            let got = gunzip(&data[..k]);
            let e = got.expect_err(&format!("{name} 截在 {k}"));
            assert_eq!(
                e.kind(),
                io::ErrorKind::UnexpectedEof,
                "{name} 截在 {k}：{e}"
            );
        }
    }
}

#[test]
fn a_wrong_checksum_length_or_extra_bytes_are_errors() {
    let data = sample("text-l6.gz");
    let n = data.len();
    for at in n - 8..n {
        let mut bad = data.clone();
        bad[at] ^= 0x01;
        let e = gunzip(&bad).expect_err(&format!("尾的第 {} 个字节", at + 8 - n));
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
    }
    let mut more = data.clone();
    more.push(0);
    assert!(gunzip(&more).is_err(), "尾后面多一个字节");
    let mut twice = data.clone();
    twice.extend_from_slice(&data);
    assert!(gunzip(&twice).is_err(), "第二段 gzip");
    for (at, value) in [(0, 0x1e), (1, 0x8c), (2, 9), (3, 0x20), (3, 0x80)] {
        let mut bad = data.clone();
        bad[at] = value;
        assert!(gunzip(&bad).is_err(), "头的第 {at} 个字节写成 {value:#x}");
    }
    // 头里带 FHCRC 的：头改了一个字（文件名里），校验对不上。
    let mut flags = sample("text-flags.gz");
    assert!(gunzip(&flags).is_ok());
    flags[16] ^= 0x01;
    assert!(gunzip(&flags).is_err(), "头的校验");
}

#[test]
fn an_error_sticks() {
    let mut data = sample("text-l6.gz");
    let n = data.len();
    data[n - 5] ^= 0xff;
    let mut z = Gunzip::new(&data[..]);
    let mut out = Vec::new();
    assert!(z.read_to_end(&mut out).is_err());
    assert!(z.fill_buf().is_err(), "出过错以后照样报错");
}

/// 手写 DEFLATE 的位：低位先出；码表的码高位先出。
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl Bits {
    fn put(&mut self, value: u32, bits: u32) {
        self.acc |= value << self.n;
        self.n += bits;
        while self.n >= 8 {
            self.out.push((self.acc & 0xff) as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    fn code(&mut self, code: u32, len: u32) {
        for i in (0..len).rev() {
            self.put((code >> i) & 1, 1);
        }
    }

    /// 包成一段 gzip（尾照 `data` 算）。
    fn wrap(mut self, data: &[u8]) -> Vec<u8> {
        if self.n > 0 {
            self.put(0, 8 - self.n);
        }
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
        out.extend_from_slice(&self.out);
        out.extend_from_slice(&crc32(0, data).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out
    }
}

/// 固定码表的头：最后一块、类型 1。
fn fixed() -> Bits {
    let mut b = Bits::default();
    b.put(1, 1);
    b.put(1, 2);
    b
}

#[test]
fn hand_written_streams_good_and_bad() {
    // 好的：固定码表写一个 `A`（0x41 → 码 0x30+0x41，8 位），回看 1 抄 3 个（码 257 → 7 位的 1，距离码 0 → 5 位的 0）。
    let mut b = fixed();
    b.code(0x30 + 0x41, 8);
    b.code(1, 7);
    b.code(0, 5);
    b.code(0, 7);
    assert_eq!(gunzip(&b.wrap(b"AAAA")).expect("读得了"), b"AAAA");
    // 一开头就回看：距离超前。
    let mut b = fixed();
    b.code(1, 7);
    b.code(0, 5);
    b.code(0, 7);
    assert!(gunzip(&b.wrap(b"")).is_err(), "距离超前");
    // 距离码 30（固定码表里有码，规范不许用）。
    let mut b = fixed();
    b.code(0x30 + 0x41, 8);
    b.code(1, 7);
    b.code(30, 5);
    b.code(0, 7);
    assert!(gunzip(&b.wrap(b"AAAA")).is_err(), "距离码 30");
    // 长度码 286（固定码表的 8 位码 0xc0 + 6）。
    let mut b = fixed();
    b.code(0x30 + 0x41, 8);
    b.code(0xc0 + 6, 8);
    assert!(gunzip(&b.wrap(b"A")).is_err(), "长度码 286");
    // 块类型 3。
    let mut b = Bits::default();
    b.put(1, 1);
    b.put(3, 2);
    assert!(gunzip(&b.wrap(b"")).is_err(), "块类型 3");
    // 存储块的长度和它的反码对不上。
    let mut b = Bits::default();
    b.put(1, 1);
    b.put(0, 2);
    b.put(0, 5);
    b.put(1, 16);
    b.put(0, 16);
    b.put(u32::from(b'x'), 8);
    assert!(gunzip(&b.wrap(b"x")).is_err(), "存储块的长度");
    // 动态块：码长的码表超额（19 个码都是 1 位）。
    let mut b = Bits::default();
    b.put(1, 1);
    b.put(2, 2);
    b.put(0, 5);
    b.put(0, 5);
    b.put(15, 4);
    for _ in 0..19 {
        b.put(1, 3);
    }
    assert!(gunzip(&b.wrap(b"")).is_err(), "码长的码表超额");
    // 动态块：码长的码表没用满（只有一个码）。
    let mut b = Bits::default();
    b.put(1, 1);
    b.put(2, 2);
    b.put(0, 5);
    b.put(0, 5);
    b.put(0, 4);
    b.put(1, 3);
    b.put(0, 9);
    assert!(gunzip(&b.wrap(b"")).is_err(), "码长的码表没用满");
}

/// 头里对方定长度的几样（`FEXTRA`、`FNAME`、`FCOMMENT`）合起来最多 64 KiB：超了的是坏数据，不跟着读下去、不攒字节。
#[test]
fn a_long_header_is_bad_data() {
    let body = sample("empty-l6.gz");
    // 原样的身子和尾（去掉 10 字节的头），接在自己写的头后面。
    let rest = &body[10..];
    let head = |flags: u8, fields: &[u8]| {
        let mut out = vec![0x1f, 0x8b, 8, flags, 0, 0, 0, 0, 0, 255];
        out.extend_from_slice(fields);
        out.extend_from_slice(rest);
        out
    };
    let mut name = vec![b'n'; 60 * 1024];
    name.push(0);
    assert_eq!(
        gunzip(&head(0x08, &name)).expect("60 KiB 的名字读得了"),
        b""
    );
    let mut long = vec![b'n'; 70 * 1024];
    long.push(0);
    let e = gunzip(&head(0x08, &long)).expect_err("70 KiB 的名字");
    assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
    // 名字一直没有结尾的 0：读到 64 KiB 就停，报坏数据（不是读到底才报截断）。
    let endless = vec![b'n'; 1024 * 1024];
    let e = gunzip(&head(0x08, &endless)).expect_err("没完的名字");
    assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
    // 三样合起来算：额外的 40 KiB 加名字 30 KiB。
    let mut both = Vec::new();
    both.extend_from_slice(&(40 * 1024u16).to_le_bytes());
    both.extend(std::iter::repeat_n(b'x', 40 * 1024));
    both.extend(std::iter::repeat_n(b'n', 30 * 1024));
    both.push(0);
    let e = gunzip(&head(0x04 | 0x08, &both)).expect_err("合起来超了");
    assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
}
