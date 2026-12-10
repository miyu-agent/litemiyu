//! 构建时把 shell 集成的三份脚本（`resources/shellhook/hook.*`）抄进 `OUT_DIR/shellhook/`（同 litemiyu `crates/litemiyu/build.rs`
//! 的 `hooks`）：整行的注释和空行是写给改脚本的人看的，每次 shell 起来都要印一遍、让 shell 读一遍，编进去是白占。抄的时候
//! 去掉这两种行，别的一个字不动（行尾的注释照留：判不准 `#` 在不在引号里）。脚本里不许有「引号跨行、中间某一行以 `#` 打头」
//! 的写法，`cli/shellhook/tests.rs` 拿三种 shell 自己的语法检查守着。
//!
//! 2026-12-08 帮手一百六十一（ZT-2，项目主人为了减小程序体积定的「压缩 Bash Zsh Fish 三份钩子，输出时还原」）：去掉注释和空行
//! 以后再压成 gzip（`hook.<shell>.gz`，压法在 `crates/lm2-ui/build/gzip.rs`），印的时候（`shellhook script`）只解要印的那一份。
//! 程序别处要的只有这一版脚本的记号（`shellhook` 每条命令核对开着的 shell 里的脚本旧没旧）：照原来的算法（去过注释的三份接起来的
//! FNV-1a）在这里先算好，写进 `stamp`，程序里直接引，不为了看记号去解脚本。

use std::fs;
use std::path::Path;

include!("../lm2-ui/build/gzip.rs");

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("cargo 给了 CARGO_MANIFEST_DIR");
    let out = std::env::var("OUT_DIR").expect("cargo 给了 OUT_DIR");
    let from = Path::new(&manifest).join("../../resources/shellhook");
    let to = Path::new(&out).join("shellhook");
    println!("cargo::rerun-if-changed={}", from.display());
    println!(
        "cargo::rerun-if-changed={}",
        Path::new(&manifest)
            .join("../lm2-ui/build/gzip.rs")
            .display()
    );
    fs::create_dir_all(&to).expect("OUT_DIR 写得进");
    // 记号照 fish、bash、zsh 的先后接起来算（`cli/shellhook/script.rs` 原来的 `stamp`）。
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for name in ["hook.fish", "hook.bash", "hook.zsh"] {
        let text = fs::read_to_string(from.join(name)).expect("resources 的脚本是 UTF-8");
        let kept: String = text
            .lines()
            .filter(|line| {
                let line = line.trim_start();
                !line.is_empty() && !line.starts_with('#')
            })
            .flat_map(|line| [line, "\n"])
            .collect();
        for byte in kept.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        fs::write(to.join(format!("{name}.gz")), gzip(kept.as_bytes())).expect("OUT_DIR 写得进");
    }
    fs::write(to.join("stamp"), format!("{hash:016x}")).expect("OUT_DIR 写得进");
}
