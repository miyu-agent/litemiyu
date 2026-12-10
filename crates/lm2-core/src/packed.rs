//! 构建时压缩、用到时才解开的文字（ZT-1、ZT-2，2026-12-08 项目主人为了减小程序体积定的）：命令行的帮助和不常用的几句、
//! 设置页的字和配置项的说明、shell 集成的三份钩子。构建脚本（`crates/lm2-ui/build.rs`、`crates/lm2/build.rs`，压缩的写法在
//! `crates/lm2-ui/build/gzip.rs`）把它们压成 gzip 编进程序，用到时经 [`unpack`] 解成一份 `String`，用完由调用的一方丢掉。
//!
//! 平常聊天的那条路（起来、说话、出字、调工具）一个字节都不解：会被聊天的进程碰到的那几句不压（命令行的字拆成两份，见
//! `crates/lm2-ui/build.rs` 的 `COLD_PREFIXES`）。解压用 [`lm2_net::Gunzip`]（取模型目录时本来就用它，不多带代码）：解一次临时要它
//! 64 KiB 的缓冲加解出来的那一份，解完都还回去。
//!
//! 测试的口子：环境变量 `LITEMIYU_TEST_UNPACKED` 写了一个文件的，每解一次往那个文件末尾加一行（`tests/pty/packed.rs` 拿它断言
//! 聊天的路上一次都没解）。只在解的时候看这个变量，不解的路上不多做一件事。

use std::io::{Read, Write};

/// 解开构建脚本压好的一份 gzip（UTF-8 的文字）。编进程序的都是构建时自己压的，解不开的是构建出了错：交回空的（测试守着每一份
/// 都解得开、和原文一样）。
#[optimize(size)]
pub fn unpack(packed: &[u8]) -> String {
    if let Some(record) = std::env::var_os("LITEMIYU_TEST_UNPACKED") {
        let line = format!("{} {}\n", std::process::id(), packed.len());
        drop(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(record)
                .and_then(|mut file| file.write_all(line.as_bytes())),
        );
    }
    let mut text = String::new();
    match lm2_net::Gunzip::new(packed).read_to_string(&mut text) {
        Ok(_) => text,
        Err(_) => String::new(),
    }
}
