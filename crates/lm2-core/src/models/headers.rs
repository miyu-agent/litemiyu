//! 档案里另配的头（2026-11-27 帮手四十三，照 litemiyu `lm-kernel/src/models/headers.rs`、`models/provider.rs` 的 `headers`、
//! `lm-engine/src/session/route/choice.rs`）：出厂的档案给 opencode、opencode-go 写了会话头（`resources/models/profiles.toml`），
//! 这两家缺了它会拒掉请求。值是模板，只认 `{session_digest}` 一个字段：26 位小写十六进制，照 opencode 的会话编号的样子，前 12 位
//! 是种子里的时间照 opencode 的倒序编法，后 14 位是种子的 SHA-256 的十六进制前 14 位。
//!
//! 种子（[`seed`]）照旧程序：会话的请求（主请求、摘要）是会话编号；fork 的子代理照派它的会话（前缀和父会话一样，上游认
//! 同一个会话头才吃得到它的缓存）；普通子代理是它自己的编号；试连接那一句是 [`PROBE_SEED`]。种子不是 UUIDv7 的照一个固定的
//! 时间编前 12 位。

/// 模板里认得的那一个字段。
const SESSION_DIGEST: &str = "{session_digest}";

/// 试连接（配置界面的「测试连接」）用的种子：不属于哪个会话，固定一个（同旧程序）。
pub const PROBE_SEED: &str = "provider.test";

/// 种子不是 UUIDv7 的照这个时间编前 12 位：2026-01-01T00:00:00Z 的毫秒数（同旧程序 `FIXED_MS`）。
const FIXED_MS: u64 = 1_767_225_600_000;

/// 这个会话的请求照哪个种子换模板：fork 的子代理照派它的会话，别的照自己的编号。
pub fn seed(meta: &crate::store::Meta) -> &str {
    match meta.fork {
        Some(_) if !meta.parent.is_empty() => &meta.parent,
        _ => &meta.id,
    }
}

/// 种子 `seed` 的摘要（同旧程序 `digest`）。
pub fn digest(seed: &str) -> String {
    let hash = crate::drivers::media::sha256(seed.as_bytes());
    format!(
        "{}{}",
        time_part(uuid_v7_ms(seed).unwrap_or(FIXED_MS)),
        &hash[..14]
    )
}

/// 毫秒数 `ms` 照 opencode 的会话编号的前 12 位编：`ms × 4096` 按位取反，留低 48 位，写成 12 位十六进制。
fn time_part(ms: u64) -> String {
    let descending = !ms.wrapping_mul(0x1000) & 0xFFFF_FFFF_FFFF;
    format!("{descending:012x}")
}

/// `seed` 是 UUIDv7（`xxxxxxxx-xxxx-7xxx-…`）的，交回它前 48 位记的毫秒数。
fn uuid_v7_ms(seed: &str) -> Option<u64> {
    let hex: String = seed.chars().filter(|c| *c != '-').collect();
    match seed.len() == 36 && hex.len() == 32 && hex.as_bytes()[12] == b'7' {
        true => u64::from_str_radix(hex.get(..12)?, 16).ok(),
        false => None,
    }
}

/// 照种子 `seed` 换好模板 `template`。
pub fn fill(template: &str, seed: &str) -> String {
    match template.contains(SESSION_DIGEST) {
        true => template.replace(SESSION_DIGEST, &digest(seed)),
        false => template.to_owned(),
    }
}

/// 模板写得对不对（同旧程序 `check`）：去掉认得的字段以后不能再有 `{`、`}`。不对的交回原话。出厂的档案读进来时照它挑，不对的
/// 那一个头不带（旧程序读档案时就报错）。
///
/// # Errors
///
/// 写了别的字段、括号没配对。
pub fn check(template: &str) -> Result<(), String> {
    match template.replace(SESSION_DIGEST, "").contains(['{', '}']) {
        true => Err(format!(
            "only {SESSION_DIGEST} can be filled in, found {template:?}"
        )),
        false => Ok(()),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod seed_tests {
    use super::seed;

    #[test]
    fn a_fork_child_uses_its_parents_seed() {
        let mut meta = crate::store::Meta {
            id: "child".into(),
            ..crate::store::Meta::default()
        };
        assert_eq!(seed(&meta), "child");
        meta.parent = "parent".into();
        assert_eq!(seed(&meta), "child", "普通子代理照自己的编号");
        meta.fork = Some(3);
        assert_eq!(seed(&meta), "parent");
    }
}
