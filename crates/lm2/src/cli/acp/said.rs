//! `session/prompt` 交来的那几块内容凑成一句话和附的图，认这里的斜杠命令（照 litemiyu `cli/acp/mod.rs` 的 `said`、`slash`）。

use lm2_ui::json::Value;

/// 附的一张图：起好的名字（`image-1.png`……）和内容。
pub struct Picture {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// `session/prompt` 里认的斜杠命令。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slash {
    /// `/compact`：现在就压缩上下文（后面的字是给摘要的要求）。
    Compact,
    /// `/clear`：清空上下文。
    Clear,
    /// `/loop`：开、停循环（后面的字照终端读；只在 Android 上，`session/looping.rs`）。
    #[cfg(target_os = "android")]
    Loop,
}

/// 凑成一句话：文字原样；链接（`resource_link`）写它指的路径或地址；带着内容的资源（`resource`）写地址和内容；图片（`image`）
/// 照先后附上，名字照先后起，扩展名照 `mimeType`。音频握手时说了不支持，来了也不读。有一张图解不开的交回 `None`。
pub fn said(prompt: &Value) -> Option<(String, Vec<Picture>)> {
    let mut text = String::new();
    let mut images = Vec::new();
    let blocks = prompt.as_array().map_or(&[][..], Vec::as_slice);
    for block in blocks {
        let piece = match block["type"].as_str() {
            Some("text") => block["text"].as_str().unwrap_or_default().to_owned(),
            Some("resource_link") => place(block["uri"].as_str().unwrap_or_default()).to_owned(),
            Some("resource") => {
                let resource = &block["resource"];
                let uri = place(resource["uri"].as_str().unwrap_or_default());
                match resource["text"].as_str() {
                    Some(content) => format!("{uri}\n```\n{content}\n```"),
                    None => uri.to_owned(),
                }
            }
            Some("image") => {
                let data = block["data"].as_str().unwrap_or_default();
                let bytes = lm2_core::attach::from_base64(data)?;
                let kind = block["mimeType"].as_str().unwrap_or_default();
                let extension = match kind.strip_prefix("image/") {
                    Some("jpeg") => "jpg",
                    Some(known @ ("png" | "gif" | "webp")) => known,
                    _ => "png",
                };
                images.push(Picture {
                    name: format!("image-{}.{extension}", images.len() + 1),
                    bytes,
                });
                continue;
            }
            _ => continue,
        };
        if piece.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&piece);
    }
    Some((text, images))
}

/// 一句话是不是这里认的斜杠命令：`/compact`（后面的字是给摘要的要求）、`/clear`。别的斜杠开头的照平常的话发给模型。
pub fn slash(text: &str) -> Option<(Slash, Option<String>)> {
    let text = text.trim();
    let (name, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let rest = Some(rest.trim().to_owned()).filter(|rest| !rest.is_empty());
    match name {
        "/compact" => Some((Slash::Compact, rest)),
        "/clear" if rest.is_none() => Some((Slash::Clear, None)),
        #[cfg(target_os = "android")]
        "/loop" => Some((Slash::Loop, rest)),
        _ => None,
    }
}

/// 地址给模型看的写法：本机文件（`file://`）写成路径，别的原样。
fn place(uri: &str) -> &str {
    uri.strip_prefix("file://").unwrap_or(uri)
}

#[cfg(test)]
mod tests {
    use super::{Slash, said, slash};

    #[test]
    fn blocks_join_into_one_message_and_slashes_are_read() {
        let prompt = lm2_ui::json::from_str(
            r#"[{"type":"text","text":"看看"},{"type":"resource_link","uri":"file:///a/b.rs"},
                {"type":"resource","resource":{"uri":"file:///c.txt","text":"内容"}},
                {"type":"image","mimeType":"image/jpeg","data":"aGk="},{"type":"audio","data":"x"}]"#,
        )
        .expect("测试写的 JSON");
        let (text, images) = said(&prompt).expect("读得懂");
        assert_eq!(text, "看看\n/a/b.rs\n/c.txt\n```\n内容\n```");
        assert_eq!(images.len(), 1);
        assert_eq!(
            (images[0].name.as_str(), images[0].bytes.as_slice()),
            ("image-1.jpg", &b"hi"[..])
        );
        let bad = lm2_ui::json::from_str(r#"[{"type":"image","data":"不是"}]"#).expect("JSON");
        assert!(said(&bad).is_none());
        assert_eq!(
            slash(" /compact 只留结论 "),
            Some((Slash::Compact, Some("只留结论".to_owned())))
        );
        assert_eq!(slash("/clear"), Some((Slash::Clear, None)));
        assert_eq!(slash("/clear all"), None);
        assert_eq!(slash("/model x"), None);
    }
}
