//! 块四的命令（阶段 2 块四，T16～T20；旧程序 `core/engine/models.rs`、`engine.rs` 的 `send`、`setup.rs` 的 `want_catalog`）：
//! 说话带图、列 `/model` 的一行行、列思考程度、换模型、换思考强度、把选的记成新会话的默认；第一句话以后在后台取模型目录。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lm2_core::attach::{self, Source};
use lm2_core::catalog;
use lm2_core::catalog::How;
use lm2_core::drivers::media::Image;
use lm2_core::setup::{self, Paths};
use lm2_core::turn::Cancel;

use super::live::{Edited, Job};
use super::{Engine, Update};
use crate::compat::config::Value;
use crate::compat::config::key::fill;
use crate::compat::session::{Attach, AttachSource};

/// 还没开会话时选了、开会话时照它的（[`Engine::set_effort`]、[`Engine::configure`]）。
#[derive(Default)]
pub(super) struct Pending {
    /// `/effort` 选的那一档（`None` 是回到跟着配置）。
    pub effort: Option<Option<String>>,
    /// `/model` 选的模型（引用）：开会话时照它开，不照默认的聊天模型。
    pub model: Option<String>,
}

/// 照这一刻的配置文件改一项（同配置界面、`/preset`，[`crate::compat::settings::Settings::set`]）：写不成的交回原因（界面照
/// `why` 换成给人看的话）。
fn write_one(key: &str, value: Value) -> Result<(), String> {
    write_edit(crate::compat::settings::Edit::Set(key.to_owned(), value))
}

/// 照这一刻的配置文件改一项或者删一项（[`write_one`]；删的只删那一行，别的字节不动，CT-9c）。
fn write_edit(edit: crate::compat::settings::Edit) -> Result<(), String> {
    let paths = Paths::from_env()?;
    crate::compat::settings::Settings::new(paths, |name| std::env::var(name).ok())
        .set(&[edit])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// 取模型目录的那一趟（[`Engine::want_catalog`]）。
#[derive(Default)]
pub(super) struct CatalogTry {
    /// 正在取。
    running: Arc<AtomicBool>,
    /// 上次失败的时刻和那一趟是补还是刷新。
    failed: Arc<Mutex<Option<(std::time::SystemTime, How)>>>,
    /// 「本地有没有要的模型资料」上次看过、都有的那一刻的样子（[`checked_key`]）：没变的不再看。
    checked: Option<Checked>,
}

/// 取模型目录那条线程的栈：连 HTTPS（TLS 握手）、边读边解析。
const FETCH_STACK: usize = 256 * 1024;

impl Engine {
    /// 说一句话，带着附的图：图先存好（blob、剪贴板贴的另拷一份进会话目录），有一张附不上的整句不发，照原因码报；这时的模型
    /// 看不了图的照发（换成占位的那一句），告诉人一声。第一句话以后在后台取模型目录。
    pub(super) fn say(
        &mut self,
        text: String,
        images: Vec<Attach>,
        pasted: Vec<(usize, usize, String)>,
    ) {
        if let Err(message) = self.ensure() {
            return self.unsent(None, message);
        }
        let stored = match self.stored(&images) {
            Ok(stored) => stored,
            Err(code) => return self.unsent(Some(code), code.to_owned()),
        };
        let Some(live) = self.live.as_ref() else {
            return;
        };
        if let Err(message) = live.say(Job::Say(text, stored, pasted)) {
            return self.unsent(None, message);
        }
        // 一次运行的头一句话发出去了：被忽略的几样交给界面提示（阶段 3 的 P12，`checkup.rs`）。
        self.tell_ignored();
        self.want_catalog();
    }

    /// 开会话时配置里没有能用的模型（没写 `models.chat`，或者还指着退役的池）：照「没有可用的模型」说；写了却用不了的另交
    /// 一条「已忽略」点名 `models.chat`（同旧程序）。别的原因照原话。
    pub(super) fn no_model(&self, why: String) -> String {
        if why != super::live::NO_MODEL {
            return why;
        }
        let written = Paths::from_env()
            .ok()
            .and_then(|paths| setup::config(&paths).ok().flatten())
            .is_some_and(|doc| doc.str(&["models", "chat"]).is_some());
        if written && !std::mem::replace(&mut *self.told_ignored.borrow_mut(), true) {
            self.report(Update::Ignored(crate::compat::checkup::Ignored {
                settings: vec!["models.chat".to_owned()],
                ..Default::default()
            }));
        }
        // 去过空白的那一份（`crate::embedded::CLI`），和命令行读的是同一份。
        let json = if self.language == "zh" {
            crate::embedded::CLI[0].1
        } else {
            crate::embedded::CLI[1].1
        };
        let value: crate::json::Value = crate::json::from_str(json).unwrap_or_default();
        value["cli"]["class.no_model"]
            .as_str()
            .unwrap_or("no usable model")
            .to_owned()
    }

    /// 附的图存好（blob、剪贴板贴的另拷一份进会话目录）；这时的模型看不了图的告诉人一声。有一张附不上的交回它的原因码。没有会话的
    /// 什么都不存。
    fn stored(&self, images: &[Attach]) -> Result<Vec<Image>, &'static str> {
        let Some(live) = self.live.as_ref().filter(|_| !images.is_empty()) else {
            return Ok(Vec::new());
        };
        let (blobs, attachments) = live.places();
        let mut stored = Vec::with_capacity(images.len());
        for image in images {
            let source = match &image.source {
                AttachSource::File(path) => Source::File(path),
                AttachSource::Held(bytes) => Source::Held(bytes),
            };
            match attach::store(&blobs, &attachments, &image.name, source, image.keep) {
                Ok(one) => stored.push(one),
                Err(e) => return Err(e.code()),
            }
        }
        if !live.sees() {
            self.report(Update::ImagesUnseen);
        }
        Ok(stored)
    }

    /// 重做最后一轮（`/redo`、`/edit`）：在回答的、还没有会话的当场照「没发出去」报；编辑过的那一句附的图先存好（同 [`Engine::say`]，
    /// 有一张附不上的照原因码报），再交给会话线程（RI-1）。
    pub(super) fn redo(
        &mut self,
        text: Option<String>,
        images: Vec<Attach>,
        pasted: Vec<(usize, usize, String)>,
    ) {
        let refused = match &self.live {
            Some(live) if live.running() => Some("turn_running"),
            Some(_) => None,
            None => Some("not_redoable"),
        };
        if let Some(reason) = refused {
            return self.unsent(Some(reason), reason.to_owned());
        }
        let edited = match text {
            None => None,
            Some(text) => match self.stored(&images) {
                Ok(images) => Some(Edited {
                    text,
                    images,
                    pasted,
                }),
                Err(code) => return self.unsent(Some(code), code.to_owned()),
            },
        };
        if let Some(live) = &self.live {
            live.hand_held(Job::Redo(edited));
        }
    }

    fn unsent(&self, reason: Option<&str>, message: String) {
        self.report(Update::Unsent {
            reason: reason.map(str::to_owned),
            message,
        });
    }

    /// 列 `/model` 的一行行。有哪一行要的模型目录资料本地没有的，在后台补取；在用的那几家的资料旧过 `every` 的，在后台刷新
    /// （带 `ETag`）。取到了新的一代交 [`Update::CatalogArrived`]，界面再要一次（2026-12-01 帮手一百一十八）。
    pub(super) fn choices(&mut self) {
        let Ok(paths) = Paths::from_env() else {
            return self.report(Update::Choices(Vec::new()));
        };
        let (listed, lacking) = super::models::listing(&paths);
        self.report(Update::Choices(listed));
        let now = std::time::SystemTime::now();
        let Some((doc, url, every)) = self.catalog_allowed(&paths) else {
            return;
        };
        let fetched = catalog::fetched_at(&paths.cache);
        let how = if lacking || fetched.is_none() {
            How::Need
        } else if fetched.is_some_and(|at| at + every <= now) {
            How::Refresh
        } else {
            return;
        };
        if self.may_try(how, now) {
            let lists = crate::compat::providers::lists::stored(&paths);
            let want = catalog::Want::from_config(&paths, &doc, &lists);
            self.fetch_catalog(paths, url, want, how);
        }
    }

    /// 列一个模型有哪几档思考程度：没给的照正在说话的会话用的、没开会话的照默认的聊天模型。
    pub(super) fn efforts(&self, reference: Option<String>) {
        let reference = reference.or_else(|| self.live.as_ref().map(super::live::Live::reference));
        let (reference, levels) = match Paths::from_env() {
            Ok(paths) => super::models::efforts(&paths, reference),
            Err(_) => (reference.unwrap_or_default(), Vec::new()),
        };
        self.report(Update::Efforts { reference, levels });
    }

    /// 换这个会话的思考强度：还没开会话的记着，开了会话再交（同旧程序）。
    pub(super) fn set_effort(&mut self, level: Option<String>) {
        match &self.live {
            Some(live) => live.hand_switch(Job::Effort(level.clone())),
            None => self.pending.effort = Some(level.clone()),
        }
        self.report(Update::EffortSet(level));
        self.tell_upcoming();
    }

    /// 还没开会话：接下来开的那个会话（[`Engine::ensure`]：照 `/model` 先选了的，没选的照默认的聊天模型）头一次请求用的
    /// 思考强度交给界面（[`Update::Upcoming`]），底栏照它写。算法和开会话时备连接的是同一份（`setup::model`、
    /// `models::facts`、`models::held`，同 `Conn::new`、`Conn::effort`）：底栏写的和头一次请求带的对得上。原来界面在这时
    /// 换了模型只换模型名，思考强度还写着上一个模型的，说了一句才照推来的改对。开了会话的由会话线程交（`tell_model`）；
    /// 配置读不了的不交，开会话时照原因报。
    pub(super) fn tell_upcoming(&self) {
        if self.live.is_some() {
            return;
        }
        let Ok(paths) = Paths::from_env() else {
            return;
        };
        let Ok(model) = setup::model(&paths, self.pending.model.as_deref()) else {
            return;
        };
        let facts = lm2_core::models::facts(&paths.cache, &model);
        let own = self.pending.effort.clone().flatten();
        let effort = lm2_core::models::held(&facts.levels, own.as_deref(), facts.effort.as_deref());
        self.report(Update::Upcoming {
            model: self.pending.model.clone(),
            effort: effort.map(str::to_owned),
        });
    }

    /// 开了会话：交上还没开时选的思考强度。
    pub(super) fn hand_pending_effort(&mut self) {
        if let (Some(level), Some(live)) = (self.pending.effort.take(), &self.live) {
            // 新开的会话头一句前面要多接一行（同发行版：会话照开的时候的那一档造好，换的那一档到回合开始的挂接点才交上）。
            if let Some(chosen) = &level
                && live.ctx().fresh()
            {
                *live
                    .ctx()
                    .first_effort
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some((live.ctx().now().held, chosen.clone()));
            }
            live.hand_switch(Job::Effort(level));
        }
    }

    /// 换这个会话的模型：照配置查过的（配置里没有的照原因拒）；还没开会话的先开一个。
    pub(super) fn configure(&mut self, reference: String) {
        let model = Paths::from_env().and_then(|paths| {
            let doc = setup::config(&paths)?.ok_or("no config.toml")?;
            // 配置里要有这一家（同旧程序 `reference::record`）；地址、key 用不上的照换，到发请求时报「没有可用的模型」。
            match setup::resolve(&paths, &doc, &reference)? {
                m if m.unusable.is_some()
                    && m.tier.is_none()
                    && !setup::usable::listed(&doc, &m.provider) =>
                {
                    Err(setup::usable::no_provider(&m.provider))
                }
                m => Ok(m),
            }
        });
        let model = match model {
            Ok(model) => model,
            Err(message) => {
                return self.report(Update::Refused {
                    reason: None,
                    message,
                });
            }
        };
        // 还没开会话（还没说过话，PK-1 的 `s`、回车）：记着，开会话时照它开，不先开一个空会话。
        if self.live.is_none() {
            self.pending.model = Some(reference);
            return self.tell_upcoming();
        }
        if let Err(message) = self.ensure() {
            return self.unsent(None, message);
        }
        if let Some(live) = &self.live {
            live.hand_switch(Job::Configure(Box::new(model)));
        }
    }

    /// 把 `reference` 记成新会话默认的聊天模型（`models.chat`，只改这一行）：写完交 [`Update::DefaultWritten`]，写不成的带着
    /// 原因（PK-1：原来照「起不来」报，界面写「无法继续运行」）。写法同配置界面、`/preset`（[`write_one`]）。
    pub(super) fn chat_default(&self, reference: &str) {
        // 应急模式只记在这一次运行里（`/new` 照它开），不写配置。
        let written = match lm2_core::rescue::on() {
            true => {
                lm2_core::rescue::set_chat(reference);
                Ok(())
            }
            false => write_one("models.chat", Value::Text(reference.to_owned().into())),
        };
        let done = written.is_ok();
        self.report(Update::DefaultWritten(written));
        // 新的默认照配置用哪一档思考强度：界面记着，`/new` 以后的底栏照它写（原来换了默认的聊天模型就不写这一档了）。
        let Some(paths) = Paths::from_env().ok().filter(|_| done) else {
            return;
        };
        if let Ok(model) = setup::model(&paths, Some(reference)) {
            self.report(Update::DefaultEffort {
                reference: reference.to_owned(),
                effort: lm2_core::models::facts(&paths.cache, &model).effort,
            });
        }
    }

    /// 把 `level` 记成模型 `reference`（`供应商/模型`）默认的思考程度（配置里这个模型的 `effort`，PK-1）：这个模型在配置里还没有
    /// 自己的那张表的新建一张、只写这一项（同配置界面改这个模型的思考程度）。`level` 是 `None` 的（「默认」那一行上回车，
    /// CT-9c）删掉这一项，别的字节不动；本来就没有的不写盘。写完交 [`Update::DefaultWritten`]。应急模式不写配置（界面在应急
    /// 模式里不交这一条）。`reference` 是引擎列几档时解析过的真模型（模型分级的一档 `@normal` 照它填的那个模型，[`super::models::efforts`]）。
    pub(super) fn effort_default(&self, reference: &str, level: Option<String>) {
        use crate::compat::settings::Edit;
        let written = match (lm2_core::rescue::on(), reference.split_once('/')) {
            (true, _) => Ok(()),
            (false, Some((provider, model))) => {
                let key = fill("providers.<id>.models.<model>.effort", &[provider, model]);
                write_edit(match level {
                    Some(level) => Edit::Set(key, Value::Text(level.into())),
                    None => Edit::Unset(key),
                })
            }
            (false, None) => Err(setup::usable::not_a_model(reference)),
        };
        if written.is_ok() && !lm2_core::rescue::on() {
            super::live::reconfigured();
            if let Some(live) = &self.live {
                live.hand_switch(Job::Reconfigure);
            }
        }
        self.report(Update::DefaultWritten(written));
        // 还没开会话的：接下来那个会话照配置用的那一档可能就是刚改的这一项。
        self.tell_upcoming();
    }

    /// 说了一句话（同旧程序 `want_catalog`；`ask` 不走这里）：配好的几家里有目录帮得上的、`[models.catalog]` 开着更新的，配置里
    /// 要的模型目录资料本地没有的（这个会话正用着的、`/model` 列的那些），在一条做完就退的线程里补取一次，存进缓存。没有谁等它：
    /// 会话下一轮开始时看见目录换了一代，照新目录重算窗口、价格（`session.rs`）。说话本身不再因为「旧过 `every`」去取
    /// （2026-12-01 项目主人：只在用得到的时候取；刷新只在 `/model`、配置界面里）。「本地有没有要的」只在目录换了一代、配置或者
    /// 存下的模型列表变了以后才重看（`CatalogTry::checked`），平常一句话只看几个文件的时刻。
    pub(super) fn want_catalog(&mut self) {
        let Ok(paths) = Paths::from_env() else {
            return;
        };
        let Some((doc, url, _)) = self.catalog_allowed(&paths) else {
            return;
        };
        let key = checked_key(&paths);
        if self.catalog_tried.checked.as_ref() == Some(&key) {
            return;
        }
        let lists = crate::compat::providers::lists::stored(&paths);
        let want = catalog::Want::from_config(&paths, &doc, &lists);
        if !catalog::missing(&paths.cache, &want) {
            self.catalog_tried.checked = Some(key);
            return;
        }
        if self.may_try(How::Need, std::time::SystemTime::now()) {
            self.fetch_catalog(paths, url, want, How::Need);
        }
    }

    /// 能不能去取：不是应急模式、没在取、配好的几家里有目录帮得上的、`[models.catalog]` 开着更新。交回配置、地址、`every`。
    fn catalog_allowed(
        &self,
        paths: &Paths,
    ) -> Option<(lm2_core::toml::Doc, String, std::time::Duration)> {
        // 应急模式不联网取模型目录（缓存里有的照读，`lm2_core::catalog`）。正在取的不再起一趟。
        if lm2_core::rescue::on() || self.catalog_tried.running.load(Ordering::SeqCst) {
            return None;
        }
        let doc = setup::config(paths).ok().flatten()?;
        if !catalog::wants_catalog(&doc) {
            return None;
        }
        let (update, url, every) = catalog::settings(&doc);
        update.then_some((doc, url, every))
    }

    /// 上次没取到以后隔够了没有：补的，上次失败五分钟以后（`catalog::RETRY_EMPTY`）；刷新的，上次补失败五分钟、刷新失败一小时
    /// 以后（`catalog::RETRY`）。
    fn may_try(&self, how: How, now: std::time::SystemTime) -> bool {
        let failed = *self
            .catalog_tried
            .failed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some((at, last)) = failed else {
            return true;
        };
        let wait = match (how, last) {
            (How::Refresh, How::Refresh) => catalog::RETRY,
            _ => catalog::RETRY_EMPTY,
        };
        now.duration_since(at).unwrap_or_default() >= wait
    }

    /// 在一条做完就退的线程里取一次：取到了新的一代交 [`Update::CatalogArrived`]；没取到的不打扰，记下时刻和取法。
    fn fetch_catalog(&mut self, paths: Paths, url: String, want: catalog::Want, how: How) {
        let (running, failed) = (
            Arc::clone(&self.catalog_tried.running),
            Arc::clone(&self.catalog_tried.failed),
        );
        running.store(true, Ordering::SeqCst);
        self.catalog_tried.checked = None;
        let deliver = self.deliver.clone();
        let spawned = std::thread::Builder::new()
            .name("catalog".into())
            .stack_size(FETCH_STACK)
            .spawn(move || {
                // 取不到的不打扰（同旧程序）：没有目录时窗口、价格照配置的；记下失败的时刻，过一阵再试。
                let got = catalog::fetch(&paths.cache, &url, &want, how, &Cancel::new());
                *failed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    got.is_err().then(|| (std::time::SystemTime::now(), how));
                running.store(false, Ordering::SeqCst);
                if got == Ok(catalog::Fetched::Replaced) && !deliver(Update::CatalogArrived) {}
            });
        if spawned.is_err() {
            self.catalog_tried.running.store(false, Ordering::SeqCst);
        }
    }
}

/// 「本地有没有要的」看过的那一刻的样子：目录的代、配置文件和存下的模型列表那一处的大小和修改时刻。都没变的不用再看。
pub(super) type Checked = (
    Option<u64>,
    Option<(u64, std::time::SystemTime)>,
    Option<std::time::SystemTime>,
);

fn checked_key(paths: &Paths) -> Checked {
    let config = std::fs::metadata(paths.config_file())
        .ok()
        .and_then(|m| Some((m.len(), m.modified().ok()?)));
    let lists = std::fs::metadata(paths.model_cache().join("providers"))
        .ok()
        .and_then(|m| m.modified().ok());
    (catalog::generation(&paths.cache), config, lists)
}
