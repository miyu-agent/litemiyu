//! 命令输出里的二进制内容（CT-17）：含 BEL、BS、TAB、LF、VT、FF、CR、ESC 以外的 C0 控制字节的行是二进制行，连着的（夹着的
//! 不足 64 字节的字一起）换成一行 `[... N bytes of binary data ...]`，别的字一个字节都不变。

use super::*;

fn captured(chunks: &[&[u8]]) -> Capture {
    let mut c = Capture::default();
    for chunk in chunks {
        c.push(chunk);
    }
    c
}

/// 改以前的 `body`（基点 `bac8fd95` 原样抄来），只当对照：全是文字的输出，现在的结果要和它逐字节一样。
fn old_body(c: &Capture) -> String {
    let text = c.text();
    if text.chars().count() <= LIMIT {
        return line(unix(&text));
    }
    let head = front(&text, LIMIT / 2);
    let tail = back(&text, LIMIT / 2);
    let shown = (head.chars().count() + tail.chars().count()) as u64;
    let omitted = c.chars.saturating_sub(shown).to_string();
    let total = c.chars.to_string();
    line(unix(head))
        + &said(text!("shell/omitted.txt"), &[("count", &omitted)])
        + &line(unix(tail))
        + &said(text!("shell/truncated.txt"), &[("total", &total)])
}

/// 像 ELF 开头的几十行：每行都有 NUL，带 0x80 以上的字节（不是 UTF-8）。
fn elf(lines: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for n in 0..lines {
        out.extend_from_slice(b"\x7fELF\x02\x01\x01\x00\x00\x00");
        out.extend(
            (0..50u32)
                .map(|i| ((n as u32 * 31 + i * 7) % 256) as u8)
                .filter(|&b| b != b'\n'),
        );
        out.push(b'\n');
    }
    out
}

fn marker(bytes: usize) -> String {
    format!("[... {bytes} bytes of binary data ...]\n")
}

#[test]
fn elf_lines_between_text_become_one_marker() {
    let bin = elf(40);
    let mut all = b"before \xe4\xb8\xad\xe6\x96\x87\n".to_vec();
    all.extend_from_slice(&bin);
    all.extend_from_slice("after 😀\n".as_bytes());
    // 分几段读进来，切在多字节字和二进制中间也一样。
    let (a, b) = all.split_at(9);
    let (b, c) = b.split_at(700);
    let body = captured(&[a, b, c]).body();
    assert_eq!(
        body,
        format!("before 中文\n{}after 😀\n", marker(bin.len()))
    );
}

#[test]
fn text_only_output_is_unchanged_byte_for_byte() {
    let numbered: String = (1..=20_000).map(|n| format!("{n}\n")).collect();
    let wide = "中文字符很长的一行😀\n".repeat(20_000);
    let crlf = "a\r\nb\r\n".repeat(30_000);
    let cases: Vec<Vec<u8>> = vec![
        b"ok".to_vec(),
        b"a\r\nb\r\n".to_vec(),
        b"".to_vec(),
        b"\xff\xfe x\n".to_vec(),
        b"3\n".to_vec(),
        numbered.into_bytes(),
        wide.into_bytes(),
        crlf.into_bytes(),
        // 带颜色的 ls、进度条（CR、BS）、TAB、BEL、VT、FF、DEL。
        b"\x1b[01;34mdir\x1b[0m  \x1b[01;32mrun.sh\x1b[0m\n".to_vec(),
        b"10%\r20%\r100%\x08\x08\x08done\n".to_vec(),
        b"a\tb\x07\x0b\x0c\x7f\n".to_vec(),
        // GBK 的「中文」两行。
        b"\xd6\xd0\xce\xc4\n\xd6\xd0\xce\xc4\n".to_vec(),
    ];
    for case in cases {
        let c = captured(&[&case]);
        assert_eq!(c.body(), old_body(&c), "{:?}", &case[..case.len().min(40)]);
    }
}

#[test]
fn utf16_text_counts_as_binary() {
    let utf16: Vec<u8> = "hi\nyo\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut all = b"top\n".to_vec();
    all.extend_from_slice(&utf16);
    let body = captured(&[&all]).body();
    // 每一行都有 NUL：一整段，最后不以换行结尾的一截也算进去。
    assert_eq!(body, format!("top\n{}", marker(utf16.len())));
}

#[test]
fn multibyte_text_right_next_to_binary_stays_whole() {
    let bin = elf(3);
    let mut all = "结尾😀\n".as_bytes().to_vec();
    all.extend_from_slice(&bin);
    all.extend_from_slice("中文🎉".as_bytes());
    assert_eq!(
        captured(&[&all]).body(),
        format!("结尾😀\n{}中文🎉\n", marker(bin.len()))
    );
}

#[test]
fn short_text_between_two_binary_runs_joins_them() {
    let bin = elf(2);
    let mut joined = bin.clone();
    joined.extend_from_slice(b"ok\n");
    joined.extend_from_slice(&bin);
    assert_eq!(captured(&[&joined]).body(), marker(joined.len()));
    let long = format!("{}\n", "x".repeat(100));
    let mut apart = bin.clone();
    apart.extend_from_slice(long.as_bytes());
    apart.extend_from_slice(&bin);
    assert_eq!(
        captured(&[&apart]).body(),
        format!("{}{long}{}", marker(bin.len()), marker(bin.len()))
    );
}

/// `cat` 一个大文件：二进制超过内存里留的头尾，头的末尾、尾的开头都在二进制里，当成一段，中间没留的字节也算进去。
#[test]
fn binary_longer_than_what_is_kept_is_one_marker_with_every_byte() {
    let bin = elf(6_000);
    assert!(bin.len() > 3 * KEEP);
    let mut all = b"start\n".to_vec();
    all.extend_from_slice(&bin);
    all.extend_from_slice(b"end\n");
    let chunks: Vec<&[u8]> = all.chunks(8192).collect();
    assert_eq!(
        captured(&chunks).body(),
        format!("start\n{}end\n", marker(bin.len()))
    );
}

/// 头是二进制、尾是文字：中间没留的照省略句说，所有的数加起来正好是一共的字数（这里全是 ASCII，字数等于字节数）。
#[test]
fn numbers_add_up_when_the_middle_is_not_kept() {
    let ascii_bin: Vec<u8> = (0..4_000)
        .flat_map(|n| {
            let mut l = format!("{n:05}").into_bytes();
            l.extend_from_slice(b"\x00\x01\x02 binary line\n");
            l
        })
        .collect();
    let text: String = (0..20_000).map(|n| format!("line {n}\n")).collect();
    let mut all = b"A\n".to_vec();
    all.extend_from_slice(&ascii_bin);
    all.extend_from_slice(text.as_bytes());
    let c = captured(&[&all]);
    let body = c.body();
    assert!(body.starts_with("A\n[... "), "{}", &body[..80]);
    assert!(body.ends_with(&format!(
        "line 19999\n(Showed the start and end of {} characters.)\n",
        all.len()
    )));
    // 露出来的文字、记号代表的字节、省略句说的字数加起来是一共的。
    let mut accounted = 0usize;
    for l in body.lines() {
        if let Some(n) = l
            .strip_prefix("[... ")
            .and_then(|r| r.strip_suffix(" bytes of binary data ...]"))
        {
            accounted += n.parse::<usize>().unwrap();
        } else if let Some(n) = l
            .strip_prefix("[... ")
            .and_then(|r| r.strip_suffix(" characters omitted ...]"))
        {
            accounted += n.parse::<usize>().unwrap();
        } else if !l.starts_with("(Showed the start and end of ") {
            accounted += l.len() + 1;
        }
    }
    assert_eq!(accounted, all.len(), "{body:.300}");
    assert!(!body.bytes().any(|b| b < 0x20 && b != b'\n'));
}

/// 到时挪到后台时写进输出文件开头的那一份也换过（之后的输出原样写进文件，读的时候再换）。
#[test]
fn what_is_handed_to_the_background_is_folded_too() {
    let bin = elf(5);
    let mut all = b"start\n".to_vec();
    all.extend_from_slice(&bin);
    all.extend_from_slice(b"still running");
    assert_eq!(
        captured(&[&all]).so_far(),
        format!("start\n{}still running", marker(bin.len()))
    );
}
