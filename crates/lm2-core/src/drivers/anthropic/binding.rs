//! 思考块的签名绑在哪（CT-7a1）。
//!
//! Anthropic 的新模型（Claude Opus 5.5、Sonnet 5.5、Fable 5.1 以后等）回传的思考块带签名，签名绑定产生它时的顶层 `system`、
//! `tools`（照名字排的一组）和它前面的全部消息；之后这几样变了，回传它的请求在被强制核对的账号上整个报 400。官方允许的做法是
//! 从最前面连续去掉一段思考块，或者全部去掉，不能只去掉中间的。
//!
//! 这里有两样：[`fingerprint`] 照一次请求的系统提示和工具说明算一个指纹，每条回答记进日志（`bound`，
//! [`crate::record::Timing::bound`]），编码时和这一次的比（`encode.rs`）；[`unbound`] 认出这一类 400，调的一方去掉全部思考块
//! 再发一次（`turn/request.rs`）。

use super::common;
use crate::drivers::Frame;

/// 照这一次请求真发出去的系统提示（空的不发，同不带）和工具（照名字排，每件的名字、说明、参数的原文）算的指纹：FNV-1a 64 位
/// 的 16 位十六进制（[`crate::peers::spot::hex`]）。只用来认同一份，不当密码学的摘要用。工具说明读不懂的照原文算（编码那一头
/// 照样报错，这里不另报）。
pub fn fingerprint(frame: &Frame<'_>) -> String {
    let mut buf = Vec::new();
    if let Some(system) = frame.system.filter(|s| !s.is_empty()) {
        buf.extend_from_slice(system.as_bytes());
    }
    // 系统提示和工具之间、工具的各格之间用 0 字节隔开（JSON 的原文里没有裸的 0 字节）。
    buf.push(0);
    match common::tools(frame.tools) {
        Ok(mut tools) => {
            tools.sort_by(|a, b| a.name.cmp(b.name));
            for tool in tools {
                for part in [tool.name, tool.description, tool.parameters] {
                    buf.extend_from_slice(part);
                    buf.push(0);
                }
            }
        }
        Err(_) => buf.extend_from_slice(frame.tools.unwrap_or_default().as_bytes()),
    }
    crate::peers::spot::hex(&buf)
}

/// 这一次出错是不是思考块的签名对不上（`detail` 是分好类的错的原话，[`crate::drivers::classify`]）。依据是 Anthropic 文档里
/// 写的报错原文：签名绑在别的对话上的是 `messages.N.content.M: Invalid `signature` in `thinking` block. The block is bound to
/// a different conversation. …`；签名坏了、解不开的是同样的头一句、没有后一句。两种去掉全部思考块再发都不会再碰上，所以都认：
/// 含 `bound to a different conversation`，或者同时含 `signature` 和 `thinking`（不分大小写），而且是 400。
pub fn unbound(detail: &str) -> bool {
    let lower = detail.to_lowercase();
    lower.starts_with("http 400")
        && (lower.contains("bound to a different conversation")
            || (lower.contains("signature") && lower.contains("thinking")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame<'a>(system: Option<&'a str>, tools: Option<&'a str>) -> Frame<'a> {
        Frame {
            model: "m",
            system,
            tools,
            ..Frame::default()
        }
    }

    const A: &str = r#"{"type":"function","function":{"name":"a","description":"甲😀","parameters":{"type":"object"}}}"#;
    const B: &str =
        r#"{"type":"function","function":{"name":"b","description":"乙","parameters":{}}}"#;

    #[test]
    fn the_same_system_and_tool_set_give_the_same_fingerprint_whatever_the_order() {
        let ab = fingerprint(&frame(Some("你好😀"), Some(&format!("[{A},{B}]"))));
        let ba = fingerprint(&frame(Some("你好😀"), Some(&format!("[{B},{A}]"))));
        assert_eq!(ab, ba);
        assert_eq!(ab.len(), 16);
        // 换了系统提示、少了一件工具、工具的说明变了，都不一样。
        assert_ne!(
            ab,
            fingerprint(&frame(Some("你好"), Some(&format!("[{A},{B}]"))))
        );
        assert_ne!(
            ab,
            fingerprint(&frame(Some("你好😀"), Some(&format!("[{A}]"))))
        );
        let b2 = B.replace("乙", "乙２");
        assert_ne!(
            ab,
            fingerprint(&frame(Some("你好😀"), Some(&format!("[{A},{b2}]"))))
        );
        // 空的系统提示不发，同没有；没有工具同空的一组。
        assert_eq!(
            fingerprint(&frame(Some(""), None)),
            fingerprint(&frame(None, Some("[]")))
        );
    }

    #[test]
    fn only_a_400_about_the_thinking_signature_counts() {
        let bound = "HTTP 400: messages.5.content.0: Invalid `signature` in `thinking` block. The block is bound to a \
                     different conversation. Remove the block, or set `thinking.block_binding.prefix_mismatch_behavior` \
                     to \"drop_block\".";
        assert!(unbound(bound));
        assert!(unbound(
            "HTTP 400: messages.1.content.0: Invalid `signature` in `thinking` block."
        ));
        assert!(!unbound(&bound.replace("HTTP 400", "HTTP 500")));
        assert!(!unbound("HTTP 400: max_tokens: must be at most 128000"));
        assert!(!unbound(
            "HTTP 400: thinking: Extra inputs are not permitted"
        ));
    }
}
