//! 贴一张 4K 截图（2026-12-03 帮手一百三十八，IM-1；2026-12-08 帮手一百五十九改，PX-1：大图不再缩）：剪贴板里是一张 3840×2160
//! 的 PNG，`Ctrl+V` 不收，说项目主人定的那一句，打的字不动；换成一张 2000×1125 的再贴、配一句话发出去，假模型收到的请求里那张图
//! 和剪贴板里的字节一模一样。剪贴板是 `attach.rs` 的假剪贴板；图在这里现造（1 位灰度、不压缩的 deflate，约 1 MB）。

use crate::attach::{Clipboard, config, posted};
use crate::replies::says;
use crate::support::{Session, served};

fn crc32(bytes: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in bytes {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// 一张 `w`×`h` 的 1 位灰度 PNG（左一半白、右一半黑）。
fn gray_png(w: u32, h: u32) -> Vec<u8> {
    let stride = (w as usize).div_ceil(8);
    let mut raw = Vec::with_capacity((stride + 1) * h as usize);
    for _ in 0..h {
        raw.push(0);
        raw.extend((0..stride).map(|byte| if byte * 8 < w as usize / 2 { 0xFF } else { 0 }));
    }
    let mut z = vec![0x78, 0x01];
    let parts: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, part) in parts.iter().enumerate() {
        z.push(u8::from(i + 1 == parts.len()));
        let len = part.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(part);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = w.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[1, 0, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    png
}

/// 解标准的 base64（测试里没有现成的解码）。
fn unbase64(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let mut out = Vec::new();
    for group in text.trim_end_matches('=').as_bytes().chunks(4) {
        let mut n = 0u32;
        for (i, &c) in group.iter().enumerate() {
            n |= u32::from(value(c)) << (18 - 6 * i);
        }
        out.extend_from_slice(&n.to_be_bytes()[1..group.len()]);
    }
    out
}

/// 请求里的每一张图（OpenAI Chat 的 `data:image/…;base64,…`）。
fn pictures(body: &str) -> Vec<Vec<u8>> {
    body.split("\"url\":\"data:image/")
        .skip(1)
        .map(|rest| {
            let data = rest.split_once(";base64,").expect("是 base64").1;
            unbase64(data.split('"').next().unwrap_or_default())
        })
        .collect()
}

#[test]
fn a_pasted_4k_screenshot_is_refused_and_one_at_the_limit_reaches_the_model_byte_for_byte() {
    let clipboard = Clipboard::holding("shot-4k", "image/png\n", &gray_png(3840, 2160));
    let server = served(vec![says(&["你好", "！"])]);
    let config = config("openai-chat", &server.base_url, true);
    let session = Session::launch_with(Some(&config), &[], &[], &clipboard.options());
    session.wait_for("❯", "输入框");
    session.type_text("看看这张截图😀 ");
    session.wait_for("看看这张截图😀", "打的字");
    session.press(&[0x16]);
    let screen = session.wait_for("大小上限 5 MB，最长边上限 2000 像素", "超了上限，说那一句");
    assert!(!screen.contains("[图片"), "一块都没收：\n{screen}");
    assert!(screen.contains("看看这张截图😀"), "打的字还在：\n{screen}");
    let edge = gray_png(2000, 1125);
    clipboard.hold("image/png\n", &edge);
    session.press(&[0x16]);
    session.wait_for("[图片 1]", "Ctrl+V 把正好 2000 的截图收成一块");
    session.press_enter();
    session.wait_until("回答了", |s| s.screen().contains("你好！"));
    let sent = posted(&server);
    assert_eq!(sent.len(), 1);
    assert_eq!(pictures(&sent[0]), vec![edge], "发出去的是原样的字节");
    assert!(sent[0].contains("看看这张截图😀 [图片 1]"), "字照留");
}
