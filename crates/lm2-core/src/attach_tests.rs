//! 人附的图过上限（2026-12-08 帮手一百五十九，PX-1：大图不再缩）：本机的文件、手里的字节、抽屉里回答贴的，超过 5 MB 或者最长边
//! 超过 2000 像素的拦下（原因码 `attachment_too_big`），一个 blob 都不存；不超的原样存、原样交，字节一个不变。「头说很小、文件
//! 其实很大」的照文件的长度拦。

use super::{AttachError, Source, picture, store};
use crate::drivers::media::blob_path;

/// 一张 `w`×`h` 的 PNG 的开头（量宽高只看它），后面垫 `pad` 个字节。
fn png(w: u32, h: u32, pad: usize) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&w.to_be_bytes());
    bytes.extend_from_slice(&h.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes.resize(bytes.len() + pad, 0);
    bytes
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lm2-attach-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// blob 目录里有几个文件（连临时文件）。
fn files(dir: &std::path::Path) -> usize {
    let mut n = 0;
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                todo.push(entry.path());
            } else {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn a_picture_over_the_limit_is_refused_before_anything_is_stored() {
    let dir = scratch("over");
    let (blobs, attachments) = (dir.join("blobs"), dir.join("attachments"));
    let too_big = |name: &str| AttachError::TooBig(name.to_owned());
    // 手里的字节：太宽、太高、头说很小可是字节超过 5 MB。
    for (name, bytes) in [
        ("宽😀.png", png(2001, 10, 0)),
        ("高😀.png", png(10, 2001, 0)),
        ("重😀.png", png(10, 10, 5 * 1024 * 1024)),
    ] {
        assert_eq!(
            store(&blobs, &attachments, name, Source::Held(&bytes), true),
            Err(too_big(name))
        );
        assert_eq!(picture(name, Source::Held(&bytes)), Err(too_big(name)));
    }
    // 本机的文件：头说 10×10，文件撑到 6 MB（稀疏的，不占盘）；头说 4000×3000 的小文件。
    let heavy = dir.join("重的照片😀.png");
    std::fs::write(&heavy, png(10, 10, 0)).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&heavy)
        .unwrap()
        .set_len(6 << 20)
        .unwrap();
    let wide = dir.join("宽的照片😀.png");
    std::fs::write(&wide, png(4000, 3000, 0)).unwrap();
    for path in [&heavy, &wide] {
        assert_eq!(
            store(&blobs, &attachments, "图", Source::File(path), false),
            Err(too_big("图"))
        );
        assert_eq!(picture("图", Source::File(path)), Err(too_big("图")));
    }
    assert_eq!(files(&dir.join("blobs")), 0, "一个 blob、临时文件都没留");
    assert_eq!(too_big("x").code(), "attachment_too_big");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_picture_within_the_limit_is_stored_and_handed_over_byte_for_byte() {
    let dir = scratch("within");
    let (blobs, attachments) = (dir.join("blobs"), dir.join("attachments"));
    let edge = png(2000, 2000, 5 * 1024 * 1024 - 33);
    assert_eq!(edge.len(), 5 * 1024 * 1024, "正好 5 MB");
    let held = store(
        &blobs,
        &attachments,
        "正好😀.png",
        Source::Held(&edge),
        true,
    )
    .expect("正好在上限上的收");
    assert_eq!((held.width, held.height), (2000, 2000));
    assert_eq!(std::fs::read(blob_path(&blobs, &held.blob)).unwrap(), edge);
    let path = dir.join("本机的图😀.png");
    let small = png(800, 600, 64);
    std::fs::write(&path, &small).unwrap();
    let local = store(
        &blobs,
        &attachments,
        "本机的图😀.png",
        Source::File(&path),
        false,
    )
    .expect("收得下");
    assert_eq!(
        std::fs::read(blob_path(&blobs, &local.blob)).unwrap(),
        small
    );
    assert_eq!(local.media_type, "image/png");
    let given = picture("本机的图😀.png", Source::File(&path)).expect("收得下");
    assert_eq!(given.bytes, small, "交给工具结果的也是原样");
    let _ = std::fs::remove_dir_all(&dir);
}
