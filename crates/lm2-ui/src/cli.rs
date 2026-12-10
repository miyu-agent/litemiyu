//! 旧程序 `cli/` 里界面也用的那一样（`cli/words.rs` 的 `clean`）。命令行本身在 `crates/lm2/src/cli`（同一个函数在那边的
//! `cli/words.rs` 也有一份）；这里不搬命令行。

/// 给人看的名字里控制字符换成 `�`：配置里、命令行敲的名字可能混着终端的控制序列（Miyu `misuse`）；制表符照留。
pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\t' => c,
            c if c.is_control() => '\u{fffd}',
            c => c,
        })
        .collect()
}
