//! 列会话（`Command::Sessions`：`/sessions` 的框、侧边栏「最近会话」，T5、T6）和删会话（`Command::Delete`）。列表只读每个会话的
//! `meta.json`（标题、第一句话的开头、更新的时间、工作目录、轮数），不读日志；开着、在跑照锁和 `busy` 认。

use lm2_core::setup::Paths;
use lm2_core::store::{self, OpenError};

use super::{Engine, Update};
use crate::compat::session::Listed;
use crate::time::Timestamp;

impl Engine {
    /// 列磁盘上的会话（连这个窗口开着的），最近有动静的在前；这个窗口里留在后台接着跑的另外交编号（列表里写「在后台运行中」）。
    pub(super) fn list(&mut self) {
        self.reap();
        let mine: Vec<String> = self
            .live
            .iter()
            .chain(&self.parked)
            .map(|l| l.id().to_owned())
            .collect();
        let listed = Paths::from_env().and_then(|paths| {
            let metas = store::list(&paths.data).map_err(|e| e.to_string())?;
            Ok(metas
                .into_iter()
                .map(|m| {
                    // 这个窗口自己开着的不算「别的窗口开着」。
                    let elsewhere = !mine.contains(&m.id) && store::taken_now(&paths.data, &m.id);
                    let busy = elsewhere && store::marked_busy(&paths.data, &m.id);
                    let last_active = i64::try_from(m.updated)
                        .ok()
                        .and_then(|ms| Timestamp::from_millisecond(ms).ok())
                        .unwrap_or_else(Timestamp::now);
                    Listed {
                        id: m.id,
                        title: m.title,
                        cwd: m.cwd,
                        last_active,
                        turns: m.turns,
                        preview: m.preview,
                        open: elsewhere,
                        busy,
                    }
                })
                .collect())
        });
        let parked = self.parked.iter().map(|l| l.id().to_owned()).collect();
        let _ = (self.deliver)(Update::Sessions { listed, parked });
    }

    /// 删掉会话 `id`（`/delete`、列表里 `Ctrl+D`）：这个窗口里开着的先停下、放开锁（界面删正在说话的那个以前先发了 `New`），
    /// 再拿着锁删整个目录。原因照旧引擎的原话，界面照 `why` 换成句子。
    pub(super) fn delete(&mut self, id: &str) {
        if let Some(at) = self.parked.iter().position(|l| l.id() == id) {
            self.parked.remove(at).close();
        }
        if self.live.as_ref().is_some_and(|l| l.id() == id) {
            self.close();
        }
        if self.view.as_ref().is_some_and(|v| v.id == id) {
            self.view = None;
        }
        self.activity.forget(id);
        let done = Paths::from_env().and_then(|paths| {
            store::remove(&paths.data, id).map_err(|e| match e {
                OpenError::Missing => "no such session".to_owned(),
                OpenError::Taken | OpenError::ParentTaken(_) => {
                    "the session is open in another window".to_owned()
                }
                OpenError::Io(e) => e.to_string(),
                OpenError::Broken { .. } => "session log broken".to_owned(),
            })
        });
        let _ = (self.deliver)(Update::Deleted(done));
    }
}
