//! `media.rs` 的测试（2026-12-03 帮手一百三十八从 `media.rs` 挪出来：那个文件到了 500 行）。

use super::*;

#[test]
fn base64_is_written_a_chunk_at_a_time_and_counted_from_the_size() {
    let dir = std::env::temp_dir().join(format!("lm2-media-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let bytes: Vec<u8> = (0..CHUNK * 2 + 5).map(|i| (i % 251) as u8).collect();
    let hex = put_blob(&dir, &bytes).expect("存得下");
    assert_eq!(put_blob(&dir, &bytes).expect("再存"), hex, "同一张只存一份");
    let image = Image {
        blob: hex,
        ..Image::default()
    };
    let mut media = Media {
        sees: true,
        blobs: &dir,
        counting: false,
        replay: crate::models::Replay::Echo,
    };
    let mut out = Vec::new();
    base64(&media, &image, &mut out).expect("写得出");
    assert_eq!(
        out,
        base64::engine::general_purpose::STANDARD
            .encode(&bytes)
            .into_bytes()
    );
    media.counting = true;
    let mut counted = Vec::new();
    base64(&media, &image, &mut counted).expect("数得出");
    assert_eq!(counted.len(), out.len());
    assert_eq!(sha256(b"abc").len(), 64);
    assert!(sha256(b"abc").starts_with("ba7816bf"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_blind_model_gets_the_placeholder_with_the_name_and_path() {
    let image = Image {
        name: Some("shot.png".into()),
        path: Some("/s/attachments/shot.png".into()),
        ..Image::default()
    };
    assert_eq!(
        omitted(&image),
        "An image was attached here (shot.png, from /s/attachments/shot.png), but this model cannot view images.\n"
    );
    let (open, close) = tags(&image).expect("带名字的有标签");
    assert_eq!(
        open,
        "<image name=\"shot.png\" path=\"/s/attachments/shot.png\">\n"
    );
    assert_eq!(close, "</image>\n");
}
