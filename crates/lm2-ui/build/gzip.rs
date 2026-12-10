// 构建脚本共用的 gzip 压缩（ZT-1、ZT-2）：`crates/lm2-ui/build.rs`、`crates/lm2/build.rs` 用 `include!` 引这一份。DEFLATE 用
// `miniz_oxide`（构建依赖，不进成品；程序里本来就链着它解 PNG），头、尾照 RFC 1952 自己写：头 10 个字节（不记文件名、时刻，
// 同一份原文压出来一字不差），尾是 CRC-32 和原文长度。程序里经 `lm2_core::packed::unpack`（`lm2_net::Gunzip`）解开。

/// 压成一段 gzip，级别 10（最小）。
fn gzip(raw: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 2, 0xff];
    out.extend(miniz_oxide::deflate::compress_to_vec(raw, 10));
    let mut crc = !0u32;
    for &byte in raw {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                0xedb8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
        }
    }
    out.extend((!crc).to_le_bytes());
    out.extend(
        u32::try_from(raw.len())
            .expect("原文不到 4 GiB")
            .to_le_bytes(),
    );
    out
}
