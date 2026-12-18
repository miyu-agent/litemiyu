//! 供应商的模型列表（毛病一，配置 四；配置 五补上「打开时拉」）：列出来的模型存下（[`crate::compat::providers::lists`]，只记名字），
//! 「供应商和模型」、开头的「默认文本模型」、对话里的 `/model` 都照存下的列。
//!
//! 什么时候拉，照 Miyu：Miyu 的核心开配置页、选模型的框时（`model.list` 列整份的）在后台拉每一家用得上的（自己用不了的不拉），每家最多
//! 一分钟一次（`REFETCH`、`claim_list`），存进缓存的 `providers/<编号>.json`；新加、改了地址或 key 的存完马上拉；按「测试」列到的也存。
//! LiteMiyu 照这样：进「供应商和模型」、开头（有配好的一家时）和它挑默认模型的窗、对话里开 `/model` 时，配好的几家里用得上、到了时候的
//! （[`crate::compat::providers::lists::due`]：这一个进程一分钟里没拉过、存下的也不是一分钟以内拉的）在后台拉一次；导入完、存了一家、测试
//! 连接列到了照旧当场拉。只列模型（GET，不花额度），不发那一句话。
//!
//! 界面不等：拉、存（会等盘）都在一条做完就退的线程里，结果进通道，主循环照节拍醒来收（同 `probe.rs`）；状态行说「正在获取…」，
//! 拉不到的照实说一句，不挡别的。`/model` 那一头照 Miyu 不说话，列到了框里直接多出来（`app/models.rs`）。

use lm2_core::mpsc;
use std::time::Duration;

use crate::compat::providers::lists;
use crate::compat::providers::probe::{self, Outcome};
use crate::compat::settings::catalog::Catalog;

use super::{Settings, Tone};

/// 列一家最多等多久（同 Miyu 拉列表的 30 秒）。
pub(crate) const WAIT: Duration = Duration::from_secs(30);

/// 在后台拉的几家。
#[derive(Debug)]
pub struct Fetching {
    /// 还没拉完的几家：编号、给人看的名字。
    left: Vec<(String, String)>,
    /// 拉完一家交一份：编号、列出来的模型名或者没列成的原因。
    done: mpsc::Receiver<(String, Result<Vec<String>, Outcome>)>,
    /// 不出声的一批（重走开头时一起来拉的，2026-11-30）：在拉、拉到了、没拉成，状态行都不说。
    quiet: bool,
}

impl Settings {
    /// 在后台拉 `ids` 这几家的模型列表、存下（存了一家供应商、写线程写完以后调）：这几家照 `snapshot` 推（写完读回的那一份，
    /// key 已经在密钥文件里了）。推不出这一家的（没地址、key 取不到）照实说一句。
    #[optimize(size)]
    pub(crate) fn fetch_lists_with(
        &mut self,
        snapshot: &crate::compat::settings::Snapshot,
        ids: &[String],
    ) {
        if ids.is_empty() {
            return;
        }
        let Some(catalog) = self.catalog() else {
            return;
        };
        let env = |name: &str| std::env::var(name).ok();
        let mut targets = Vec::new();
        let mut failed = Vec::new();
        for id in ids {
            let name = self.provider_name(id);
            match probe::target(&self.service, snapshot, &catalog, id, None, &env) {
                Ok(target) => targets.push((id.clone(), name, target)),
                Err(why) => failed.push((name, Outcome::Config(why))),
            }
        }
        if !self.off_the_model_step() {
            for (name, why) in failed {
                self.say_list_failed(&name, &why);
            }
        }
        self.start_lists(targets, false);
    }

    /// 打开「供应商和模型」、开头、挑默认模型的窗时（配置 五）：配好的几家里用得上的、到了时候的（[`lists::due`]）在后台拉一次。
    /// 推不出这一家的（没地址、key 取不到）照 Miyu 不拉、不说话；目录读不了的照旧不拉（进页时已经说过原因）。照真的数据起的配置界面
    /// 才拉（[`Settings::auto_lists`]）。
    #[optimize(size)]
    pub(crate) fn refresh_lists(&mut self) {
        self.refresh(false);
    }

    /// 同 [`Settings::refresh_lists`]，状态行什么都不说（重走开头时一起来拉的那一次：人停在语言那一步，不知道这句话从哪来）。
    #[optimize(size)]
    pub(crate) fn refresh_lists_quietly(&mut self) {
        self.refresh(true);
    }

    #[optimize(size)]
    fn refresh(&mut self, quiet: bool) {
        if !self.auto_lists || self.snapshot.broken.is_some() {
            return;
        }
        let paths = self.service.paths().clone();
        let due: Vec<String> = self
            .providers()
            .into_iter()
            .filter(|id| !self.fetching_one(id))
            .collect();
        if due.is_empty() {
            return;
        }
        let Ok(catalog) = Catalog::load(&paths) else {
            return;
        };
        let env = |name: &str| std::env::var(name).ok();
        let mut targets = Vec::new();
        for id in due {
            let Ok(target) =
                probe::target(&self.service, &self.snapshot, &catalog, &id, None, &env)
            else {
                continue;
            };
            if lists::due(&paths, &self.claims, &id) {
                targets.push((id.clone(), self.provider_name(&id), target));
            }
        }
        self.start_lists(targets, quiet);
    }

    /// 这一家正在后台拉着。
    #[optimize(size)]
    fn fetching_one(&self, id: &str) -> bool {
        self.fetching
            .iter()
            .chain(&self.fetching_more)
            .any(|batch| batch.left.iter().any(|(one, _)| one == id))
    }

    /// 开头里人不在接模型那一步（2026-11-30）：拉列表这一类的话（在拉、拉到了、没拉成）不往别的步的状态行里写。
    #[optimize(size)]
    fn off_the_model_step(&self) -> bool {
        self.opening
            .as_ref()
            .is_some_and(|opening| opening.step != super::opening::Step::Model)
    }

    /// 起一条线程拉 `targets` 这几家、存下，状态行说「正在获取…」（`quiet` 的不说）。
    #[optimize(size)]
    fn start_lists(&mut self, targets: Vec<(String, String, probe::Target)>, quiet: bool) {
        if targets.is_empty() {
            return;
        }
        let (sender, done) = mpsc::channel();
        let paths = self.service.paths().clone();
        let left: Vec<(String, String)> = targets
            .iter()
            .map(|(id, name, _)| (id.clone(), name.clone()))
            .collect();
        let spawned = std::thread::Builder::new()
            .name("lists".to_string())
            // 栈 256 KiB：连 HTTPS（TLS 握手）、边读边解析模型列表（同测试连接的那一条）。
            .stack_size(256 * 1024)
            .spawn(move || {
                for (id, _, target) in targets {
                    let got = fetch(&paths, &id, &target, WAIT, &|| false);
                    // 界面不收了（关了配置界面）的不用交，照样接着拉、存。
                    if sender.send((id, got)).is_err() {}
                }
            });
        if let Err(error) = spawned {
            if !quiet {
                self.say_list_failed(&left[0].1, &Outcome::Other(error.to_string()));
            }
            return;
        }
        let names: Vec<&str> = left.iter().map(|(_, name)| name.as_str()).collect();
        let said = self
            .texts
            .models
            .status("listing")
            .replace("{name}", &names.join(&self.texts.separator));
        if !quiet && !self.off_the_model_step() {
            self.status = Some((said, Tone::Busy));
        }
        let batch = Fetching { left, done, quiet };
        match &mut self.fetching {
            // 上一批还在拉：这一批接在后面收（两条线程各拉各的，收的通道各一个）。
            Some(_) => self.fetching_more.push(batch),
            None => self.fetching = Some(batch),
        }
    }

    /// 主循环醒来时收一下：拉完的一家记下、重拼这一页，状态行说一句；交回收到了没有。
    #[optimize(size)]
    pub fn poll_lists(&mut self) -> bool {
        let mut got_any = false;
        loop {
            let Some(fetching) = &mut self.fetching else {
                return got_any;
            };
            let got = match fetching.done.try_recv() {
                Ok(got) => got,
                Err(mpsc::TryRecvError::Empty) => return got_any,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.fetching =
                        (!self.fetching_more.is_empty()).then(|| self.fetching_more.remove(0));
                    continue;
                }
            };
            got_any = true;
            let (id, result) = got;
            let name = fetching
                .left
                .iter()
                .find(|(one, _)| *one == id)
                .map_or_else(|| id.clone(), |(_, name)| name.clone());
            fetching.left.retain(|(one, _)| *one != id);
            // 开头里离开了接模型那一步以后才到的：照样记下，不说（2026-11-30，配色方案那一屏出现过「未能获取 … 的模型列表」）。
            let quiet = fetching.quiet || self.off_the_model_step();
            match result {
                Ok(names) if quiet => self.list_got(&id, names),
                Err(_) if quiet => {}
                Ok(names) => {
                    let said = self
                        .texts
                        .models
                        .counted("tested", names.len())
                        .replace("{name}", &name);
                    self.status = Some((said, Tone::Good));
                    self.list_got(&id, names);
                }
                Err(why) => self.say_list_failed(&name, &why),
            }
        }
    }

    /// 在后台拉列表：主循环照节拍醒来收。
    #[optimize(size)]
    pub fn fetching_lists(&self) -> bool {
        self.fetching.is_some()
    }

    /// 还没拉完的几家的编号（CF-1：对话里起的子进程关上时交回对话进程，它在后台接着拉）。
    #[optimize(size)]
    pub fn lists_pending(&self) -> Vec<String> {
        self.fetching
            .iter()
            .chain(&self.fetching_more)
            .flat_map(|batch| batch.left.iter().map(|(id, _)| id.clone()))
            .collect()
    }

    /// 列到了一家（后台拉的、测试连接列到的）：记下，重拼这一页，照新的列表再看一次目录缺不缺（CM-1）；回对话时引擎重读存下的
    /// 列表（`/model` 照新的列）。
    #[optimize(size)]
    pub(crate) fn list_got(&mut self, id: &str, names: Vec<String>) {
        if names.is_empty() {
            return;
        }
        self.lists.insert(id.to_string(), names.clone());
        self.changed = true;
        self.catalog_recheck = true;
        self.models_listed(id, names);
    }

    /// 没列成：状态行照实说一句（原因照测试连接的那一套说）。
    #[optimize(size)]
    fn say_list_failed(&mut self, name: &str, why: &Outcome) {
        let why = self.probe_why(why);
        let said = self
            .texts
            .models
            .status("list_failed")
            .replace("{name}", name)
            .replace("{why}", &why);
        self.status = Some((said, Tone::Bad));
    }
}

/// 拉一家的模型列表、存下（从 [`Settings::start_lists`] 的线程里抽出来，ACP 的设置扩展也照它拉，`crate::remote`）：等 `wait`
/// 为止，`stop` 说停了就停（停了的照「stopped」交回）。交回列出来的模型名，或者没列成、没存成的原因。
#[optimize(size)]
pub(crate) fn fetch(
    paths: &lm2_core::setup::Paths,
    id: &str,
    target: &probe::Target,
    wait: Duration,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Vec<String>, Outcome> {
    let got = probe::list_until(target, wait, stop)
        .unwrap_or_else(|| Err(Outcome::Other("stopped".to_string())));
    got.and_then(|names| {
        lists::store(paths, id, &names)
            .map(|()| names)
            .map_err(|error| Outcome::Other(error.to_string()))
    })
}

#[cfg(test)]
mod tests;
