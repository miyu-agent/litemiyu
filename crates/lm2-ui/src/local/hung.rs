//! 测试里演挂死的网络盘（帮手七十四，2026-11-28，审计第一批第 5 条）：问到 [`PREFIX`] 下面的路径时，问的那一方等 [`HANG`]，
//! 之后当它在（盘恢复了）。别的路径照常问文件系统。

use std::time::Duration;

/// 这个前缀下面的路径在「挂死的盘」上。
pub const PREFIX: &str = "/lm2-test-hung";

/// 问一次要等多久。
pub const HANG: Duration = Duration::from_secs(3);

/// 在「挂死的盘」上的：等 [`HANG`]，交回在（打开时用的路径就是它自己）；别的交回 `None`，照常问。
pub fn look(bare: &str) -> Option<Option<String>> {
    if !bare.starts_with(PREFIX) {
        return None;
    }
    std::thread::sleep(HANG);
    Some(Some(bare.to_string()))
}
