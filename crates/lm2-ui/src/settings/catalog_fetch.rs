//! 配置界面要用到模型目录时去取（LM-9：程序不带目录）：进「供应商和模型」、开头走到接模型那一步时，缓存里没有目录（补）、旧过
//! `[models.catalog] every`（刷新）、配置里的哪一家的资料本地没有（补）的，在后台线程里取一次
//! （`crate::compat::models::refresh::fetch_now`），界面不等。照列模型列表的做法（`lists.rs`）：起一条线程，主循环照节拍醒来收
//! （[`Settings::poll_catalog`]）。
//!
//! 取到的正文（压缩着的，约 0.7 MB）在配置界面开着的时候留着（`Kept`，2026-12-01 帮手一百一十八，设计第五节甲）：要列一家没落盘的
//! 模型（目录窗里选了一家没配的、开头里选了一家）时，在后台从它里面抽那一家；手里没有正文的补取一次（不带 `ETag`）、留下正文。
//! 配置界面关了一起放掉。
//!
//! - 缓存里没有目录的：说「正在获取模型目录…」（「供应商和模型」写在状态行，开头里画在几家上面）；取到了换上，常用的几家、
//!   全目录、开着的目录窗、开头里的几行跟着列出来，说「已获取模型目录」；没取到的照实说原因，接着说可以选「自定义…」手填地址
//!   和接口。缓存里有、只是旧了的在后台悄悄取，取到了照样换上，没取到不说话。
//! - 没取到的，半分钟里再进页不再取（[`AGAIN`]），过了再试。
//! - 取到了记下「换过目录」（`changed`）：回对话时核心照缓存换上（`core/engine/setup.rs` 的 `reconfigure`）。
//! - 测试照 [`Settings::at`] 造的不取（`auto_catalog` 关着：不许去连真的 models.dev），要测的自己打开、把地址指到本机。

use lm2_core::mpsc;
use std::time::{Duration, Instant, SystemTime};

use crate::compat::models::catalog::Loaded;
use crate::compat::models::refresh::{LIMIT, Unfetched, fetch_now};
use crate::compat::settings::catalog::Catalog;
use lm2_core::catalog::{How, Want};

use super::models::Popup;
use super::models::catalog::entry;
use super::{Settings, Tone};

/// 没取到以后多久再试。
pub const AGAIN: Duration = Duration::from_secs(30);

/// 在后台取着的那一趟。
pub struct Fetching {
    /// 取完交回：取到新的（读好的目录）、和缓存里的一样（没有）、没取到（哪一种）。
    done: mpsc::Receiver<Result<Option<Loaded>, Unfetched>>,
    /// 缓存里没有目录：状态行说着「正在获取」，取完照实说。
    announced: bool,
    /// 是去取了（不是从留着的正文里抽）：取到了算换过目录。
    network: bool,
    /// 这一趟为哪几家等着抽的（没取到的放下）。
    pending: Vec<String>,
}

impl Settings {
    /// 要用到模型目录了（进「供应商和模型」、开头走到接模型那一步）：缓存里没有的补、旧了的刷新、配置里哪一家的资料本地没有的
    /// 补，在后台取一次。关着 `update`、没有地址、正在取、刚没取到的不取。
    #[optimize(size)]
    pub(crate) fn want_catalog(&mut self) {
        if !self.auto_catalog || self.catalog_fetch.is_some() || self.snapshot.broken.is_some() {
            return;
        }
        if self
            .catalog_failed
            .is_some_and(|failed| failed.elapsed() < AGAIN)
        {
            return;
        }
        // 取不取、从哪取、隔多久照 `[models.catalog]`（同第一句话以后在后台取的那一条，`lm2_core::catalog::settings`、`due`）。
        let doc = crate::compat::models::provider::doc(&self.snapshot.resolved.values());
        let (update, url, every) = lm2_core::catalog::settings(&doc);
        let paths = self.service.paths();
        if !update || url.is_empty() {
            return;
        }
        let want = Want::from_config(paths, &doc, &self.lists);
        let how = if lm2_core::catalog::fetched_at(&paths.cache).is_none() {
            How::Need
        } else if lm2_core::catalog::due(&paths.cache, every, SystemTime::now(), None) {
            How::Refresh
        } else if lm2_core::catalog::missing(&paths.cache, &want) {
            How::Need
        } else {
            return;
        };
        let announced = self
            .models
            .as_ref()
            .and_then(|models| models.catalog.as_ref())
            .is_none_or(Catalog::is_empty);
        self.start_fetch(url, want, how, announced, Vec::new());
    }

    /// 起一条线程取：交回起没起来。
    #[optimize(size)]
    fn start_fetch(
        &mut self,
        url: String,
        want: Want,
        how: How,
        announced: bool,
        pending: Vec<String>,
    ) -> bool {
        let cache = self.service.paths().model_cache();
        let (sender, done) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("catalog".to_string())
            // 栈 256 KiB：下载、边下边解边抽只用小缓冲（`lm2_core::catalog::fetch`，同第一句话以后在后台取的那一条线程）。
            .stack_size(256 * 1024)
            .spawn(move || {
                // 界面不收了（关了配置界面）的不用交，取到的照样写进了缓存。
                if sender.send(fetch_now(&cache, &url, &want, how)).is_err() {}
            });
        if spawned.is_err() {
            return false;
        }
        self.catalog_fetch = Some(Fetching {
            done,
            announced,
            network: true,
            pending,
        });
        if announced {
            let said = self.texts.models.status("catalog_fetching");
            self.say_catalog(said, Tone::Busy);
        }
        true
    }

    /// 有几家等着抽（列它的模型时缓存里没有）：手里有正文的在后台从里面抽；没有的补取一次（不带 `ETag`，留下正文），状态行说
    /// 「正在获取」；取不了的（关着 `update`、刚没取到、测试造的不许连网）放下，下次要时再记。
    #[optimize(size)]
    fn want_pending(&mut self) {
        let pending = self.kept.pending();
        if pending.is_empty() || self.catalog_fetch.is_some() {
            return;
        }
        if let Some(body) = self.kept.body() {
            let cache = self.service.paths().cache.clone();
            let ids = pending.clone();
            let (sender, done) = mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("catalog".to_string())
                .stack_size(256 * 1024)
                .spawn(move || {
                    let extra = lm2_core::catalog::extract(&body, &ids);
                    let loaded = Loaded {
                        cache,
                        held: None,
                        extra,
                    };
                    if sender.send(Ok(Some(loaded))).is_err() {}
                });
            if spawned.is_ok() {
                self.catalog_fetch = Some(Fetching {
                    done,
                    announced: false,
                    network: false,
                    pending,
                });
            } else {
                self.kept.give_up(&pending);
            }
            return;
        }
        let doc = crate::compat::models::provider::doc(&self.snapshot.resolved.values());
        let (update, url, _) = lm2_core::catalog::settings(&doc);
        let can = self.auto_catalog
            && update
            && !url.is_empty()
            && self.snapshot.broken.is_none()
            && self
                .catalog_failed
                .is_none_or(|failed| failed.elapsed() >= AGAIN);
        if !can {
            self.kept.give_up(&pending);
            return;
        }
        let mut want = Want::from_config(self.service.paths(), &doc, &self.lists);
        want.extra = pending.clone();
        want.tidy();
        if !self.start_fetch(url, want, How::Need, true, pending.clone()) {
            self.kept.give_up(&pending);
        }
    }

    /// 取目录这件事说一句：「供应商和模型」写在状态行；开头里接模型那一步画在几家的上面（[`Settings::catalog_note`]：状态行会被
    /// 写完配置的那一句盖掉，开头里要一直看得见）。
    ///
    /// 开头里取到了的不说（2026-11-30 项目主人：程序自己在后台做成的事「静默、让用户无感」），原来在取的那一句也去掉；取不到的
    /// 照旧说（供应商、模型列得不全，人要知道原因）。
    #[optimize(size)]
    fn say_catalog(&mut self, said: String, tone: Tone) {
        if self.opening.is_none() {
            self.status = Some((said.clone(), tone));
        } else if tone == Tone::Good {
            self.catalog_said = None;
            return;
        }
        self.catalog_said = Some((said, tone));
    }

    /// 开头里接模型那一步画的那一句（LM-9）：在取、取到了、没取到；缓存里本来就有目录、没去取的没有。
    #[optimize(size)]
    pub fn catalog_note(&self) -> Option<&(String, Tone)> {
        self.catalog_said.as_ref()
    }

    /// 在后台取着目录：主循环照节拍醒来收。
    #[optimize(size)]
    pub fn fetching_catalog(&self) -> bool {
        self.catalog_fetch.is_some()
    }

    /// 主循环醒来时收一下：取到了换上、重排列着的几样，状态行说一句；交回收到了没有。
    #[optimize(size)]
    pub fn poll_catalog(&mut self) -> bool {
        self.want_pending();
        self.recheck_catalog();
        let Some(fetching) = &self.catalog_fetch else {
            return false;
        };
        let got = match fetching.done.try_recv() {
            Ok(got) => got,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err(Unfetched::Other("stopped".to_string())),
        };
        let announced = fetching.announced;
        let network = fetching.network;
        let pending = fetching.pending.clone();
        self.catalog_fetch = None;
        match got {
            Ok(fresh) => {
                self.catalog_failed = None;
                // 抽不出的（目录里没有这一家）也放下，免得每一拍再抽。
                self.kept.give_up(&pending);
                if let Some(loaded) = fresh {
                    self.catalog_arrived(loaded);
                    self.changed |= network;
                }
                if announced {
                    let said = self.texts.models.status("catalog_fetched");
                    self.say_catalog(said, Tone::Good);
                }
            }
            Err(why) => {
                self.catalog_failed = Some(Instant::now());
                self.kept.give_up(&pending);
                if announced {
                    let said = self
                        .texts
                        .models
                        .status("catalog_unreachable")
                        .replace("{why}", &self.catalog_why(&why));
                    self.say_catalog(said, Tone::Bad);
                }
            }
        }
        self.recheck_catalog();
        true
    }

    /// 拉到了一家的模型列表以后（[`Settings::list_got`]）照新的列表再看一次目录（CM-1）：新列出来的模型本地还没有答案的（取目录
    /// 的那一趟还不知道它们，第 3、4 层的答案只算要的那几个），补取一次，资料才照别家借得上。正在取的等它取完再看。
    #[optimize(size)]
    fn recheck_catalog(&mut self) {
        if self.catalog_recheck && self.catalog_fetch.is_none() {
            self.catalog_recheck = false;
            self.want_catalog();
        }
    }

    /// 没取到的原因写给人看（LM-9补）：照 [`Unfetched`] 的那一种挑一句短的；连不上、写不进的带上原话最里面那一层（同测试连接
    /// 说「无法连接（…）」，`probe.rs`），别的只说是哪一种。
    #[optimize(size)]
    fn catalog_why(&self, why: &Unfetched) -> String {
        catalog_why(&self.texts, &self.language, why)
    }

    /// 取到了新目录：换给「供应商和模型」（重拼这一页，开着的目录窗换上常用的几家、全目录），开头里接模型那一步的几行重排。
    #[optimize(size)]
    fn catalog_arrived(&mut self, mut loaded: Loaded) {
        if let Some(body) = loaded.held.take() {
            self.kept.hold(body);
        }
        self.kept.took(std::mem::take(&mut loaded.extra));
        let Ok(catalog) = Catalog::with(loaded) else {
            return;
        };
        let catalog = catalog.keeping(std::sync::Arc::clone(&self.kept));
        let language = self.language.clone();
        if let Some(models) = &mut self.models {
            if let Some(Popup::Catalog(pick)) = &mut models.popup {
                let providers = match pick.all {
                    true => catalog.providers(),
                    false => catalog.featured(&language).unwrap_or_default(),
                };
                pick.replace(providers.into_iter().map(entry).collect());
            }
            models.catalog = Some(catalog);
            models.refresh(&self.snapshot);
        }
        if let Some(mut opening) = self.opening.take() {
            opening.model.arrange(self);
            if let Some(more) = opening.model.more.as_mut() {
                more.replace(self.vendors());
            }
            self.opening = Some(opening);
        }
    }
}

/// 没取到目录的原因写给人看（从 [`Settings::catalog_why`] 抽出来，ACP 的设置扩展也照它说，`crate::remote`）：照 [`Unfetched`]
/// 的那一种挑一句短的；连不上、写不进的带上原话最里面那一层（照 `language` 换成句子），别的只说是哪一种。
#[optimize(size)]
pub(crate) fn catalog_why(texts: &super::texts::Texts, language: &str, why: &Unfetched) -> String {
    let say = |raw: &str| crate::human::why::table(language).say(raw);
    let (key, n) = match why {
        Unfetched::Connect(cause) => ("connect", say(cause)),
        Unfetched::Timeout => ("timeout", String::new()),
        Unfetched::Status(status) => ("status", status.to_string()),
        Unfetched::TooLarge => ("too_large", (LIMIT / (1024 * 1024)).to_string()),
        Unfetched::Cut => ("cut", String::new()),
        Unfetched::NotCatalog(_) => ("not_catalog", String::new()),
        Unfetched::Write(cause) => ("write", say(cause)),
        Unfetched::Other(cause) => ("other", say(cause)),
    };
    texts
        .models
        .catalog_why
        .get(key)
        .map_or_else(|| n.clone(), |text| text.replace("{n}", &n))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_kept;

#[cfg(test)]
mod tests_listed;
