//! `mi acp` 的配置项。不写在界面的那张表里：那张表的名字平常也要查，多一项每个进程就多占一点。属于 head 层。

use crate::base::opt::{self, Kind::*, Why, opts};
use crate::base::split::lean;

opts! {
    "cold";
    LINE_MAX_MB = "acp.line_max_mb", 64, Num(0, 1024); // 编辑器发来的一行最多多长；0 是不限
    EXIT_WAIT_S = "acp.exit_wait_s", 30, Num(1, 3600); // 编辑器关了以后，至多等多久让会话停下
    CONFIG_IDLE_S = "acp.config_idle_s", 60, Num(1, 3600); // 改配置用的配置程序，闲多久就关掉
}

/// 收下一项。
#[lean]
pub fn item(key: &str, val: &str) -> Result<(), Why> {
    let i = opt::index(TABLE.names, b'\n', key).ok_or(Why::Unknown)?;
    opt::store(&TABLE.now[i], opt::value(SPEC[i].0, val)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_is_in_the_docs_with_its_range_and_default() {
        assert_eq!(opt::against_docs(&TABLE, |key| key.starts_with("acp."), |_| String::new()), [""; 0]);
        assert_eq!((LINE_MAX_MB.get(), EXIT_WAIT_S.get(), CONFIG_IDLE_S.get()), (64, 30, 60));
        for (key, val, want) in [("acp.line_max_mb", "1025", Err(Why::Value(Num(0, 1024)))), ("acp.exit_wait_s", "30", Ok(())), ("acp.exit_wait", "30", Err(Why::Unknown))] {
            assert_eq!(item(key, val), want, "{key}");
        }
    }
}
