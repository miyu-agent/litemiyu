//! 太大的图（2026-12-03 帮手一百三十八，IM-1；2026-12-08 帮手一百五十九改，PX-1：大图不再缩）：一张 3840×2160 的截图进不来，
//! 一个会话里 21 张都不超过 2000 像素的图，发出去的请求照 Anthropic 那条规则（一次请求里的图超过 20 张时，每张每边不许超过 3000
//! 像素）查得过、每张的字节和存进来的一样；旧会话里已经存着的大图换成一句说明，以前的程序缩好过的照那一份发；原图不变。
//!
//! 测试用的 PNG 在这里现造：1 位灰度、不压缩的 deflate（存储块），3840×2160 的约 1 MB，不靠程序里的编码器。

use std::path::Path;

use base64::Engine;

use super::anthropic::testing::{blob_dir, encode, lines, with_images};
use super::media::{Image, blob_path, put_blob};
use super::{Driver, Frame, Media};
use crate::attach::{self, Source};
use crate::record::user;

fn frame() -> Frame<'static> {
    Frame {
        model: "claude-opus-5",
        system: Some("s"),
        tools: None,
        effort: None,
        max_output: None,
        temperature: None,
        thinks: false,
        stale_upto: None,
        drop_thinking: false,
    }
}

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

/// 一张 `w`×`h` 的 1 位灰度 PNG（左一半白、右一半黑），deflate 用不压缩的存储块。
pub(crate) fn gray_png(w: u32, h: u32) -> Vec<u8> {
    let stride = (w as usize).div_ceil(8);
    let mut raw = Vec::with_capacity((stride + 1) * h as usize);
    for _ in 0..h {
        raw.extend_from_slice(&[0]);
        for byte in 0..stride {
            let mut b = 0u8;
            for bit in 0..8 {
                let x = byte * 8 + bit;
                if x < w as usize / 2 {
                    b |= 0x80 >> bit;
                }
            }
            raw.push(b);
        }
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

/// 只有文件头的一张小 PNG（量宽高只看它，不超过 2000 的照原样发，不解码）。
fn small_png(w: u32, h: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&w.to_be_bytes());
    bytes.extend_from_slice(&h.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

/// 请求里每一张图（`"data":"…"`）解出来的字节，照先后。
fn pictures(body: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find(r#""type":"base64","media_type":"#) {
        rest = &rest[at..];
        let start = rest.find(r#""data":""#).expect("有 data") + 8;
        let end = start + rest[start..].find('"').expect("data 有结尾");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&rest[start..end])
            .expect("是 base64");
        out.push(bytes);
        rest = &rest[end..];
    }
    out
}

/// 照 Anthropic 的规则查一次请求里的图（官方文档 vision 一页）：每张每边不超过 8000；超过 20 张时每张每边不超过 3000。
fn anthropic_rule(sides: &[(u32, u32)]) -> Result<(), String> {
    let limit = if sides.len() > 20 { 3000 } else { 8000 };
    match sides.iter().find(|&&(w, h)| w > limit || h > limit) {
        Some(&(w, h)) => Err(format!(
            "{} 张图里有一张 {w}×{h}，超过了 {limit} 像素",
            sides.len()
        )),
        None => Ok(()),
    }
}

fn sides(pictures: &[Vec<u8>]) -> Vec<(u32, u32)> {
    pictures
        .iter()
        .map(|p| crate::picture::measure(p).expect("量得出宽高"))
        .collect()
}

fn media(blobs: &Path) -> Media<'_> {
    Media {
        sees: true,
        blobs,
        counting: false,
        replay: crate::models::Replay::Echo,
    }
}

#[test]
fn a_4k_screenshot_is_refused_and_twenty_one_pictures_within_the_limit_go_out_as_they_are() {
    let dir = blob_dir("fitted-21");
    let (blobs, attachments) = (dir.join("blobs"), dir.join("attachments"));
    let shot = gray_png(3840, 2160);
    assert_eq!(
        attach::store(
            &blobs,
            &attachments,
            "截图😀.png",
            Source::Held(&shot),
            true
        ),
        Err(attach::AttachError::TooBig("截图😀.png".into())),
        "4K 截图进来时就拦下，不缩"
    );
    let mut images = Vec::new();
    let mut sent = Vec::new();
    for i in 0..20 {
        let bytes = small_png(800 + i, 600);
        images.push(
            attach::store(
                &blobs,
                &attachments,
                &format!("小图{i}😀.png"),
                Source::Held(&bytes),
                true,
            )
            .expect("小图收得下"),
        );
        sent.push(bytes);
    }
    let edge = gray_png(2000, 1125);
    images.push(
        attach::store(
            &blobs,
            &attachments,
            "正好😀.png",
            Source::Held(&edge),
            true,
        )
        .expect("最长边正好 2000 的收得下"),
    );
    sent.push(edge);
    let record = with_images(user("看看这些图😀", None), &images);
    let body = encode(
        Driver::Anthropic,
        &frame(),
        &media(&blobs),
        &mut lines(vec![record]),
    );
    let got = pictures(&body);
    assert_eq!(got.len(), 21, "21 张图都在请求里");
    assert_eq!(anthropic_rule(&sides(&got)), Ok(()));
    assert_eq!(got, sent, "每张都是原来的字节，一个不变");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 一条旧记录：`hex` 那张 3840×2160 的图，记着宽高（`known`）或者没记（更早的记录）。
fn old(hex: &str, known: bool) -> Vec<u8> {
    let image = Image {
        blob: hex.to_owned(),
        media_type: "image/png".into(),
        name: Some("旧截图😀.png".into()),
        path: Some("/s/attachments/旧截图😀.png".into()),
        width: if known { 3840 } else { 0 },
        height: if known { 2160 } else { 0 },
    };
    with_images(user("以前贴过的截图😀", None), &[image])
}

#[test]
fn an_old_stored_4k_picture_is_left_out_unless_an_earlier_program_shrank_it() {
    let dir = blob_dir("fitted-old");
    let blobs = dir.join("blobs");
    let shot = gray_png(3840, 2160);
    let hex = put_blob(&blobs, &shot).expect("存得下");
    let original = blob_path(&blobs, &hex);
    let note = original.with_file_name(format!("{hex}.fit"));
    let body = |record: &Vec<u8>| {
        encode(
            Driver::Anthropic,
            &frame(),
            &media(&blobs),
            &mut lines(vec![record.clone()]),
        )
    };
    // 没缩过的：换成一句说明，记没记宽高都一样（没记的读 blob 的开头量）。
    for known in [true, false] {
        let sent = body(&old(&hex, known));
        assert!(pictures(&sent).is_empty(), "这张不发：{sent}");
        assert!(
            sent.contains("An image was attached here (旧截图😀.png, from /s/attachments/旧截图😀.png), but it is over 2000 pixels per side"),
            "换成一句说明：{sent}"
        );
    }
    // IM-1 到 PX-1 之间的程序缩好过一份：三种接口都照那一份发，连拼两次一样。
    let small = gray_png(2000, 1125);
    let shrunk = put_blob(&blobs, &small).expect("存得下");
    std::fs::write(&note, format!("ok {shrunk}\n")).unwrap();
    let record = old(&hex, true);
    let (first, second) = (pictures(&body(&record)), pictures(&body(&record)));
    assert_eq!(first, vec![small.clone()], "发的是以前缩好的那一份");
    assert_eq!(first, second);
    let encoded = base64::engine::general_purpose::STANDARD.encode(&small);
    let responses = encode(
        Driver::Responses,
        &frame(),
        &media(&blobs),
        &mut lines(vec![record.clone()]),
    );
    assert!(responses.contains(&encoded), "Responses 发的是同一份");
    let mut chat = Vec::new();
    crate::record::openai_chat(&record, &media(&blobs), &mut chat).expect("编得出");
    assert!(
        String::from_utf8_lossy(&chat).contains(&encoded),
        "OpenAI Chat 发的是同一份"
    );
    // 记着 `no` 的、记的那一份不在了的、记的不像哈希的：换成说明。
    for written in [
        "no\n".to_owned(),
        format!("ok {}\n", "0".repeat(64)),
        "ok ../x\n".to_owned(),
    ] {
        std::fs::write(&note, written).unwrap();
        let sent = body(&record);
        assert!(
            pictures(&sent).is_empty() && sent.contains("so it was left out"),
            "{sent}"
        );
    }
    assert_eq!(
        std::fs::read(&original).expect("原图还在"),
        shot,
        "原图不变"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_old_picture_within_the_limit_without_its_size_is_measured_and_sent_as_it_is() {
    let dir = blob_dir("fitted-unknown");
    let blobs = dir.join("blobs");
    let bytes = gray_png(1200, 900);
    let hex = put_blob(&blobs, &bytes).expect("存得下");
    let image = Image {
        blob: hex,
        media_type: "image/png".into(),
        name: Some("旧图😀.png".into()),
        ..Image::default()
    };
    let record = with_images(user("更早的记录😀", None), &[image]);
    let body = encode(
        Driver::Anthropic,
        &frame(),
        &media(&blobs),
        &mut lines(vec![record]),
    );
    assert_eq!(pictures(&body), vec![bytes]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_old_picture_that_cannot_be_shrunk_is_left_out_with_a_note() {
    let dir = blob_dir("fitted-gif");
    let blobs = dir.join("blobs");
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&2500u16.to_le_bytes());
    gif.extend_from_slice(&100u16.to_le_bytes());
    gif.extend_from_slice(&[0, 0, 0, 0x3B]);
    let hex = put_blob(&blobs, &gif).expect("存得下");
    let image = Image {
        blob: hex,
        media_type: "image/gif".into(),
        name: Some("动图😀.gif".into()),
        width: 2500,
        height: 100,
        ..Image::default()
    };
    let record = with_images(user("以前贴过的动图😀", None), &[image]);
    let body = encode(
        Driver::Anthropic,
        &frame(),
        &media(&blobs),
        &mut lines(vec![record]),
    );
    assert!(pictures(&body).is_empty(), "这张不发：{body}");
    assert!(
        body.contains(
            "An image was attached here (动图😀.gif), but it is over 2000 pixels per side"
        ),
        "换成一句说明：{body}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
