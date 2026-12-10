//! 标准 base64 编码，接口照 `base64` crate 0.22 用到的那一截（`Engine::encode`、`engine::general_purpose::STANDARD`）。
//!
//! 旧的 `attach.rs` 用 `base64` crate（旧程序的正式依赖）把截图编成请求里那一段来比；新程序和测试都没有这个依赖，加开发依赖要改
//! `Cargo.toml`（这一步的边界外），所以在零件里写这一小截，`attach.rs` 只换 `use`。

/// 照 RFC 4648 的标准字母表编码、带 `=` 补齐。
pub trait Engine {
    /// 编成 base64 的字。
    fn encode<T: AsRef<[u8]>>(&self, input: T) -> String;
}

/// 标准字母表、带补齐的那一种。
pub struct Standard;

impl Engine for Standard {
    fn encode<T: AsRef<[u8]>>(&self, input: T) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bytes = input.as_ref();
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                chunk.get(1).copied().unwrap_or(0),
                chunk.get(2).copied().unwrap_or(0),
            ];
            let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
            for k in 0..4 {
                if k <= chunk.len() {
                    out.push(char::from(TABLE[(n >> (18 - 6 * k) & 63) as usize]));
                } else {
                    out.push('=');
                }
            }
        }
        out
    }
}

pub mod engine {
    pub mod general_purpose {
        /// 标准字母表、带补齐。
        pub const STANDARD: super::super::Standard = super::super::Standard;
    }
}
