//! 什么算一张图（照 litemiyu `lm-engine/src/tool/picture.rs`）：工具读到的、人附上的（全屏界面粘贴的截图、`read` 读到的图），
//! 都照这一套认。
//!
//! 看开头的字节认格式，不看扩展名；只认 PNG、JPEG、GIF、WebP 四种。量宽高只看文件头，不解码（旧程序用 `imagesize`，这里
//! 自己读四种格式的头，不多一个依赖）。量不出宽高的（截断了、头坏了）不当图。上限取几家接口里最严的：一张被供应商拒掉的图会让
//! 这个会话以后的请求都失败，所以超了的进来时就拦下，不发给模型。
//!
//! 2026-12-08 帮手一百五十九（PX-1）：项目主人为了减小程序体积，拿掉了大图自动缩小（IM-1、CF-2 的解码、缩小、重新编码和缩图的
//! 子进程）；改成只看文件有多大、文件头里的宽高，超了 [`MAX_BYTES`] 或者最长边超过 [`MAX_SIDE`] 的不收，提示人自己裁剪或压缩。
//! 最长边的上限是原来缩到的 2000 像素：Anthropic 在一次请求里的图超过 20 张时（连以前发过的、工具结果里的一起算），每一张每边
//! 都不许超过 2000 像素（官方文档的说法；项目主人碰到的报错写的是 3000），不然整个请求被拒。

/// 认格式要看开头几个字节。
pub const HEAD: usize = 12;
/// 一张图最多多大（字节）。
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// 最长边最多几个像素。
pub const MAX_SIDE: u32 = 2000;

/// 收不下的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// 不是认得的图片：不是四种格式之一，或者量不出宽高。
    NotImage,
    /// 超过 [`MAX_BYTES`]，或者最长边超过 [`MAX_SIDE`]（[`fits`]）。
    TooBig,
}

/// 只看文件头定收不收：`head` 是开头（量得出宽高的那么多），`len` 是整个文件多大（照文件的长度、手里字节的个数算，不信文件头
/// 里写的）。交回媒体类型和宽高。
///
/// # Errors
///
/// 见 [`Refused`]。
#[optimize(size)]
pub fn admit(head: &[u8], len: u64) -> Result<(&'static str, u32, u32), Refused> {
    let media_type = kind(&head[..head.len().min(HEAD)]).ok_or(Refused::NotImage)?;
    let (width, height) = measure(head).ok_or(Refused::NotImage)?;
    if !fits(len, width, height) {
        return Err(Refused::TooBig);
    }
    Ok((media_type, width, height))
}

/// 照开头的字节认格式，交回媒体类型；不是这四种的是 `None`。
#[optimize(size)]
pub fn kind(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if head.len() >= HEAD && head.starts_with(b"RIFF") && head[8..12] == *b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// 照文件头量宽高；量不出（截断了、不认得）的是 `None`。
#[optimize(size)]
pub fn measure(bytes: &[u8]) -> Option<(u32, u32)> {
    match kind(bytes.get(..HEAD.min(bytes.len()))?)? {
        "image/png" => png(bytes),
        "image/gif" => Some((
            u32::from(u16::from_le_bytes([*bytes.get(6)?, *bytes.get(7)?])),
            u32::from(u16::from_le_bytes([*bytes.get(8)?, *bytes.get(9)?])),
        )),
        "image/webp" => webp(bytes),
        _ => jpeg(bytes),
    }
}

/// 在两个上限以内。
#[optimize(size)]
pub fn fits(bytes: u64, width: u32, height: u32) -> bool {
    bytes <= MAX_BYTES && width <= MAX_SIDE && height <= MAX_SIDE
}

#[optimize(size)]
fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[optimize(size)]
fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at + 3)?;
    Some(u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
}

/// PNG：签名后面第一块是 IHDR，宽高各 4 字节（大端）。
#[optimize(size)]
fn png(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    Some((be32(bytes, 16)?, be32(bytes, 20)?))
}

/// WebP：`VP8 `（有损）、`VP8L`（无损）、`VP8X`（扩展）三种头。
#[optimize(size)]
fn webp(bytes: &[u8]) -> Option<(u32, u32)> {
    match bytes.get(12..16)? {
        b"VP8 " => {
            // 关键帧的起始码 9d 01 2a 后面是两个 14 位的宽高。
            if bytes.get(23..26)? != [0x9d, 0x01, 0x2a] {
                return None;
            }
            let w = u16::from_le_bytes([*bytes.get(26)?, *bytes.get(27)?]) & 0x3fff;
            let h = u16::from_le_bytes([*bytes.get(28)?, *bytes.get(29)?]) & 0x3fff;
            Some((u32::from(w), u32::from(h)))
        }
        b"VP8L" => {
            if *bytes.get(20)? != 0x2f {
                return None;
            }
            let b = bytes.get(21..25)?;
            let bits = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" => Some((le24(bytes, 24)? + 1, le24(bytes, 27)? + 1)),
        _ => None,
    }
}

/// JPEG：一段段往下找帧头（SOF0～SOF15，去掉 DHT、JPG、DAC 那三个），高在前、宽在后。
#[optimize(size)]
fn jpeg(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        // 段之间可以有填充的 0xFF。
        while *bytes.get(at)? == 0xFF && *bytes.get(at + 1)? == 0xFF {
            at += 1;
        }
        if *bytes.get(at)? != 0xFF {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        if (0xD0..=0xD9).contains(&marker) || marker == 0x01 {
            at += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([
            *bytes.get(at + 2)?,
            *bytes.get(at + 3)?,
        ]));
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let h = u16::from_be_bytes([*bytes.get(at + 5)?, *bytes.get(at + 6)?]);
            let w = u16::from_be_bytes([*bytes.get(at + 7)?, *bytes.get(at + 8)?]);
            return Some((u32::from(w), u32::from(h)));
        }
        if len < 2 {
            return None;
        }
        at += 2 + len;
    }
}

#[cfg(test)]
mod tests {
    //! 前三条照 litemiyu `lm-engine/src/tool/picture/tests.rs` 搬来；后面几条是自己量宽高新加的。

    use super::{MAX_BYTES, MAX_SIDE, Refused, admit, fits, kind, measure};

    #[test]
    fn the_first_bytes_tell_the_kind() {
        assert_eq!(
            kind(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0d"),
            Some("image/png")
        );
        assert_eq!(kind(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(kind(b"GIF87a\x01\x00"), Some("image/gif"));
        assert_eq!(kind(b"GIF89a\x01\x00"), Some("image/gif"));
        assert_eq!(kind(b"RIFF\x00\x00\x00\x00WEBP"), Some("image/webp"));
        // 差一点的都不算。
        for not in [
            &b"\x89PNG\r\n\x1a"[..],
            &[0xFF, 0xD8, 0x00],
            b"GIF88a",
            b"RIFF\x00\x00\x00\x00WAVE",
            b"RIFF\x00\x00\x00\x00WEB",
            b"BM\x00\x00",
            b"",
        ] {
            assert_eq!(kind(not), None, "{not:?}");
        }
    }

    /// 一张 `width` × `height` 的 PNG 的开头：签名和 IHDR，量宽高只看它。
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        bytes
    }

    #[test]
    fn width_and_height_come_from_the_header() {
        assert_eq!(measure(&png(800, 600)), Some((800, 600)));
        assert_eq!(measure(&png(800, 600)[..12]), None, "截断了的量不出");
        assert_eq!(measure(b"hello"), None);
    }

    #[test]
    fn only_pictures_within_both_limits_fit() {
        assert!(fits(MAX_BYTES, MAX_SIDE, MAX_SIDE), "正好在线上的收");
        assert!(!fits(MAX_BYTES + 1, 1, 1));
        assert!(!fits(1, MAX_SIDE + 1, 1));
        assert!(!fits(1, 1, MAX_SIDE + 1));
    }

    #[test]
    fn gif_jpeg_and_the_three_webp_headers_are_measured() {
        assert_eq!(measure(b"GIF89a\x20\x03\x58\x02\x00\x00"), Some((800, 600)));
        // JPEG：SOI、一段 APP0、SOF0（高 600、宽 800）。
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x02, 0x58, 0x03, 0x20, 0x03]);
        assert_eq!(measure(&jpeg), Some((800, 600)));
        assert_eq!(measure(&jpeg[..12]), None);
        let riff = |chunk: &[u8], body: &[u8]| {
            let mut b = b"RIFF\x00\x00\x00\x00WEBP".to_vec();
            b.extend_from_slice(chunk);
            b.extend_from_slice(&[0; 4]);
            b.extend_from_slice(body);
            b
        };
        let lossy = riff(
            b"VP8 ",
            &[0, 0, 0, 0x9d, 0x01, 0x2a, 0x20, 0x03, 0x58, 0x02],
        );
        assert_eq!(measure(&lossy), Some((800, 600)));
        // VP8L：签名 0x2f，宽减一、高减一各 14 位。
        let bits: u32 = 799 | (599 << 14);
        let mut body = vec![0x2f];
        body.extend_from_slice(&bits.to_le_bytes());
        assert_eq!(measure(&riff(b"VP8L", &body)), Some((800, 600)));
        let extended = riff(b"VP8X", &[0, 0, 0, 0, 0x1f, 0x03, 0x00, 0x57, 0x02, 0x00]);
        assert_eq!(measure(&extended), Some((800, 600)));
    }

    /// 2026-12-08 帮手一百五十九（PX-1）：`testdata/` 里是 Pillow 编的真图（几十到几百字节）：PNG、基线 JPEG、带 EXIF 的渐进式
    /// JPEG（帧头在 APP1 后面）、GIF、三种 WebP（有损、无损、带透明的扩展头）。
    /// 一张：文件名、内容、媒体类型、宽高。
    type Real = (&'static str, &'static [u8], &'static str, (u32, u32));

    const REAL: [Real; 7] = [
        (
            "small.png",
            include_bytes!("picture/testdata/small.png"),
            "image/png",
            (3, 2),
        ),
        (
            "small.jpg",
            include_bytes!("picture/testdata/small.jpg"),
            "image/jpeg",
            (5, 4),
        ),
        (
            "progressive-exif.jpg",
            include_bytes!("picture/testdata/progressive-exif.jpg"),
            "image/jpeg",
            (6, 3),
        ),
        (
            "small.gif",
            include_bytes!("picture/testdata/small.gif"),
            "image/gif",
            (7, 5),
        ),
        (
            "lossy.webp",
            include_bytes!("picture/testdata/lossy.webp"),
            "image/webp",
            (9, 4),
        ),
        (
            "lossless.webp",
            include_bytes!("picture/testdata/lossless.webp"),
            "image/webp",
            (10, 6),
        ),
        (
            "alpha.webp",
            include_bytes!("picture/testdata/alpha.webp"),
            "image/webp",
            (11, 7),
        ),
    ];

    #[test]
    fn real_small_pictures_are_measured_and_admitted_as_they_are() {
        for (name, bytes, media_type, size) in REAL {
            assert_eq!(measure(bytes), Some(size), "{name}");
            assert_eq!(
                admit(bytes, bytes.len() as u64),
                Ok((media_type, size.0, size.1)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_cut_or_garbled_header_is_not_a_picture_and_never_panics() {
        for (name, bytes, _, size) in REAL {
            // 截在每一个位置：要么量不出（不当图），要么已经量出来的就是真的宽高（宽高在前面，后面截掉的是像素）。
            for end in 0..bytes.len() {
                let cut = &bytes[..end];
                match measure(cut) {
                    None => assert_eq!(
                        admit(cut, end as u64),
                        Err(Refused::NotImage),
                        "{name} {end}"
                    ),
                    Some(got) => assert_eq!(got, size, "{name} 截在 {end}"),
                }
            }
        }
        // JPEG：段长写成 0、1 的（不往下走，不死循环），段长指到文件外的，没有帧头就到头的。
        for bad in [
            &[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x00][..],
            &[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x01, 0xFF, 0xC0],
            &[0xFF, 0xD8, 0xFF, 0xE1, 0xFF, 0xFF, 0x00, 0x00],
            &[0xFF, 0xD8, 0xFF, 0xD9],
            &[0xFF, 0xD8, 0x12, 0x34],
        ] {
            assert_eq!(
                admit(bad, bad.len() as u64),
                Err(Refused::NotImage),
                "{bad:?}"
            );
        }
        // PNG 的头一块不是 IHDR；WebP 有损的起始码不对；不认得的 WebP 块。
        let mut png_bad = png(10, 10);
        png_bad[12..16].copy_from_slice(b"IDAT");
        assert_eq!(measure(&png_bad), None);
        let mut lossy = REAL[4].1.to_vec();
        lossy[23] = 0;
        assert_eq!(measure(&lossy), None);
        let mut odd = REAL[4].1.to_vec();
        odd[12..16].copy_from_slice(b"ABCD");
        assert_eq!(measure(&odd), None);
    }

    #[test]
    fn the_size_comes_from_the_file_not_from_what_the_header_says() {
        // 头说是 10×10 的小图，文件其实超过 5 MB：照文件的长度拦。
        let tiny = png(10, 10);
        assert_eq!(admit(&tiny, MAX_BYTES + 1), Err(Refused::TooBig));
        assert_eq!(
            admit(&tiny, MAX_BYTES),
            Ok(("image/png", 10, 10)),
            "正好 5 MB 的收"
        );
        let mut padded = REAL[1].1.to_vec();
        padded.resize(usize::try_from(MAX_BYTES).unwrap() + 1, 0);
        assert_eq!(admit(&padded, padded.len() as u64), Err(Refused::TooBig));
        // 最长边：正好 2000 的收，多一个像素的不收（宽、高都看）；造假的头说 4000×3000 的 JPEG、65535 宽的 GIF 也照头里写的拦。
        assert_eq!(admit(&png(2000, 2000), 100), Ok(("image/png", 2000, 2000)));
        assert_eq!(admit(&png(2001, 10), 100), Err(Refused::TooBig));
        assert_eq!(admit(&png(10, 2001), 100), Err(Refused::TooBig));
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        jpeg.extend_from_slice(&[0xFF, 0xC2, 0x00, 0x11, 0x08, 0x0B, 0xB8, 0x0F, 0xA0, 0x03]);
        assert_eq!(measure(&jpeg), Some((4000, 3000)));
        assert_eq!(admit(&jpeg, 2_000_000), Err(Refused::TooBig));
        assert_eq!(
            admit(b"GIF89a\xff\xff\x01\x00\x00\x00", 13),
            Err(Refused::TooBig)
        );
        assert_eq!(admit(b"hello, not a picture", 20), Err(Refused::NotImage));
    }
}
