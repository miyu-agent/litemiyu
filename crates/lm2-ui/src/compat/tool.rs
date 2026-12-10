//! 人附上的东西是什么（旧 `lm-engine/src/tool/attachment.rs` 的 `kind`、`Kind`）：粘贴的截图、复制的文件照内容认，是能发的
//! 图片、超了上限的图片、还是别的文件。认图、量宽高、上限在 `lm2_core::picture`（旧的 `tool/picture.rs`）。
//!
//! 旧的另认 PDF、纯文本，给不是图的文件定媒体类型：界面只分「图」和「不是图」，不看文件的媒体类型，这里不认，一律
//! `application/octet-stream`。

pub use lm2_core::picture;

/// 认出来的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// 能发的图片。
    Image {
        /// 媒体类型，例如 `image/png`。
        media_type: String,
        /// 宽。
        width: u32,
        /// 高。
        height: u32,
    },
    /// 别的文件。
    File {
        /// 媒体类型（界面不看，一律 `application/octet-stream`）。
        media_type: String,
    },
}

/// 是图片，但收不下：超过 5 MB，或者最长边超过 2000 像素（[`picture::admit`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooBig;

/// 照内容认（不看扩展名）；`given` 是旧的「给定的媒体类型」，界面一直给 `None`，留着照旧的写法。
///
/// # Errors
///
/// 是图片、收不下。
#[optimize(size)]
pub fn kind(bytes: &[u8], given: Option<&str>) -> Result<Kind, TooBig> {
    sized(bytes, bytes.len() as u64, given)
}

/// 照开头 `head` 和整个文件多大 `len` 认（2026-12-03 帮手一百三十八）：只看文件头（[`picture::admit`]），不解码。大小照 `len`
/// 算，不信文件头里写的（2026-12-08 起大图不再缩，超了上限的不收，PX-1）。
///
/// # Errors
///
/// 是图片、收不下。
#[optimize(size)]
pub fn sized(head: &[u8], len: u64, given: Option<&str>) -> Result<Kind, TooBig> {
    let _ = given;
    match picture::admit(head, len) {
        Ok((media_type, width, height)) => Ok(Kind::Image {
            media_type: media_type.to_string(),
            width,
            height,
        }),
        Err(picture::Refused::NotImage) => Ok(Kind::File {
            media_type: "application/octet-stream".to_string(),
        }),
        Err(picture::Refused::TooBig) => Err(TooBig),
    }
}
