//! 一个会话的后台输出一共留多少（2026-11-28 帮手八十五，审计戊 1 选甲）：每条最多 [`super::sink::OUTPUT_LIMIT`]，一个会话的
//! `jobs/<编号>.out` 加起来过了 [`TOTAL`]，从最早派的、已经结束了的那一条删起，删到不超过为止；在跑的不删。删掉的那一条另留一个
//! 空的 `jobs/<编号>.cleared`（[`Jobs::cleared`] 照它认，重开会话也认得）：`jobs list`、`jobs output`、后台面板照实说「输出已清理」。
//!
//! 什么时候算：每起一条新的后台命令（建它的输出文件以前，[`super::run`] 的 `open`）。所以最多是 [`TOTAL`] 加上在跑的那几条各自
//! 的上限。只算、只删表里认得的后台命令（这一次运行派的，和照日志记下的以前派的）的那一个文件，别的文件不碰；旧会话里已经有的
//! 超大文件开会话时不动，等这个会话再起新的后台命令时照同一条规矩算。应急模式输出在内存里（每条至多
//! [`super::place::MEMORY_LIMIT`]，会话关了才放），不在这里算。

use super::Jobs;

/// 一个会话的后台输出加起来最多多少：500 MiB（单条上限的 5 倍，`jobs list` 列最近结束的 5 条，都放满也留得下）。
pub const TOTAL: u64 = 500 * 1024 * 1024;

impl Jobs {
    /// 删掉输出留下的记号文件。
    fn cleared_path(&self, job: &str) -> std::path::PathBuf {
        self.dir.join("jobs").join(format!("{job}.cleared"))
    }

    /// 这条后台命令的输出因为一个会话的总量过了上限删掉了（删的时候留了记号 `jobs/<编号>.cleared`）。应急模式的没有。
    pub fn cleared(&self, job: &str) -> bool {
        self.memory.is_none() && std::fs::symlink_metadata(self.cleared_path(job)).is_ok()
    }

    /// 加起来过了 `total` 的，从最早的、已经结束了的删起（见模块的说明）。交回删了几条。
    pub(super) fn trim_outputs(&self, total: u64) -> usize {
        if self.memory.is_some() {
            return 0;
        }
        // 表里的后台命令（子代理没有输出文件），照派的先后：编号、结束了没有。
        let commands: Vec<(String, bool)> = self
            .state()
            .entries
            .iter()
            .filter(|e| e.agent.is_none() && e.was_agent.is_none())
            .map(|e| (e.id.clone(), e.ended.is_some()))
            .collect();
        let sized: Vec<(String, bool, u64)> = commands
            .into_iter()
            .filter_map(|(id, ended)| {
                let meta = std::fs::symlink_metadata(self.output_path(&id)).ok()?;
                meta.is_file().then_some((id, ended, meta.len()))
            })
            .collect();
        let mut sum: u64 = sized.iter().map(|(_, _, len)| len).sum();
        let mut removed = 0;
        for (id, ended, len) in sized {
            if sum <= total {
                break;
            }
            if !ended || len == 0 {
                continue;
            }
            // 先留记号再删：记号写不进的不删（删了就说不清它去哪了）。
            if crate::private::create(&self.cleared_path(&id)).is_err() {
                continue;
            }
            if std::fs::remove_file(self.output_path(&id)).is_ok() {
                sum -= len;
                removed += 1;
            } else {
                let _ = std::fs::remove_file(self.cleared_path(&id));
            }
        }
        removed
    }
}

#[cfg(test)]
mod tests;
