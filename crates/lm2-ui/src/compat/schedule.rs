//! 光打 `/loop` 开的循环到点交给模型的那一句（旧 `lm-engine/src/schedule.rs` 的 `autonomous`）：正文认出它，写成「由 AI
//! 自己决定」。字在 `resources/software/loop/autonomous.txt`（给模型看的字，一个不改）。

/// 那一句（去掉末尾的空白；空的是错，同旧的）。
///
/// # Errors
///
/// 编进程序的是空的（安装坏了才会有，测试守着）。
#[optimize(size)]
pub fn autonomous() -> Result<&'static str, String> {
    match include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/software/loop/autonomous.txt"
    ))
    .trim_end()
    {
        "" => Err("software/loop/autonomous.txt: empty".to_string()),
        text => Ok(text),
    }
}
