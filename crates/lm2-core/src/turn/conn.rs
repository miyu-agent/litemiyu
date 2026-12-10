//! 连供应商要的（[`Conn`]，从 `turn.rs` 挪出来；阶段 2 块四加了接口、看不看得了图、思考强度）。换模型就换一个新的 `Conn`：
//! 编码器的长度缓存（`lens`）跟着作废重算（换了接口、换了看不看得了图，每一条编出来的长度都不一样）。

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use lm2_net::{Client, Url};

use crate::drivers::{Driver, Frame, Media};
use crate::mcp::{self, McpServer, Servers};
use crate::models::{self, Facts};
use crate::prompt;
use crate::setup::{Model, Paths};

/// 请求的开头、结尾，和拼它们用的系统提示、工具说明（阶段 3：MCP 服务的工具、说明每个回合开始时可能换，[`Conn::refresh_mcp`]）。
/// 一次请求从头到尾用同一份（[`Conn::ends`] 交出的 `Arc`）。
pub struct Ends {
    /// 系统提示：配置里的那一份接上 MCP 服务的说明。
    pub(super) system: String,
    /// 工具说明：OpenAI Chat 的写法的数组，自带的加上 MCP 服务的，照名字排（没有 MCP 服务的就是编进程序的那一份，不另存）。
    pub(super) tools: Cow<'static, str>,
    /// OpenAI Chat 的开头、结尾（平常的请求照记着的长度写，`body.rs`）。
    pub(super) head: Vec<u8>,
    pub(super) tail: Vec<u8>,
    /// 估用量时工具面、系统提示算多少 token（`estimate.rs`）：换了这一份才重算，不每次请求重读工具说明。
    pub(super) fixed: u64,
}

/// 这个会话的 MCP 服务（阶段 3）：调的一方另交进来的（`litemiyu acp` 的编辑器带来的）、第一个回合开始时照配置读的那一份
/// （配置里一个服务都没有的是 `None`，这个会话不再读）。
#[derive(Default)]
pub struct Mcp {
    handed: Vec<McpServer>,
    servers: OnceCell<Option<Arc<Servers>>>,
}

/// 编码器的缓存（[`Conn`] 的 `lens`）：会话的编号、每一条编出来多长、每一行是什么（`body/plan.rs`）、晚到的回答 `(seen, 第几行)`、
/// 每一条里有几个字节的字（估用量照它，`estimate.rs`）。
pub(super) type Lens = (String, Vec<u32>, Vec<u8>, Vec<(usize, usize)>, Vec<u32>);

mod carry;
mod learned;
mod preset;
mod wire;
pub use carry::Carried;
pub(crate) use wire::chat_effort;
use wire::with_venue;

/// 连供应商要的：客户端、地址、key、走哪种接口、请求的开头和结尾（系统提示、工具说明）。
pub struct Conn {
    pub(super) client: Client,
    pub(super) url: Url,
    /// 供应商的地址（列模型照它拼）。
    pub base: Url,
    pub(super) key: Option<String>,
    /// 走哪种接口（T17）。
    pub driver: Driver,
    /// 这时的开头、结尾（另两种接口照里面的系统提示、工具说明写开头）。
    ends: RefCell<Arc<Ends>>,
    /// 配置里的系统提示（`prompt.md` 那一份）接上会话定下的技能列表（[`Conn::pin`]），MCP 服务的说明接在它后面。
    base_system: RefCell<String>,
    /// 系统提示照的是哪一份技能列表（[`Conn::pin`]）：还没照的是 `None`。
    pinned: RefCell<Option<Option<String>>>,
    /// 用户身份那一块（`prompt/profile.rs`）：起这个 `Conn` 时照配置读的；没填的、普通子代理（[`Conn::as_child`]）的是 `None`。
    profile: Option<String>,
    /// 普通子代理接在系统提示里的那一段（[`Conn::as_child`]）：照技能列表重写系统提示时照样接上。
    venue: Option<String>,
    /// 自带的工具说明（OpenAI Chat 的数组）：编进程序的那一份；普通子代理去掉几件（阶段 3 P1，[`Conn::as_child`]）。
    builtin: Cow<'static, str>,
    /// 读配置、起 MCP 服务照它。
    paths: Paths,
    mcp: Mcp,
    /// `供应商/模型`。
    pub label: String,
    /// 会话用的引用（[`crate::setup::Model::reference`]）：照模型分级取的是那一档（`@flagship`），别的同 `label`。
    pub reference: String,
    /// 回合开始带的模型那一行写的供应商（[`crate::setup::Model::provider_shown`]）。
    pub provider_shown: String,
    /// 模型名（隔离式的摘要请求照它另写开头）。
    pub(super) model: String,
    pub window: Option<u64>,
    /// 模型最多输出多少：压缩线给它留出地方；Anthropic 的请求里照旧程序写上（另两种接口不写，[`Conn::output_limit`]）。
    pub(super) max_output: Option<u64>,
    /// 请求带的温度（[`crate::models::Facts::temperature`]）：主请求、摘要请求、子代理都带，同旧程序。
    pub(super) temperature: Option<f64>,
    /// 压缩触发线：窗口的百分之几（配置 `compaction.line`，出厂 85）。
    pub(super) line_percent: u64,
    /// 数据目录：`history` 读别的会话的日志、图的 blob 照它找。
    pub(super) data: PathBuf,
    /// 图的 blob 在哪（`<数据目录>/blobs`）。
    pub(crate) blobs: PathBuf,
    /// 价格：配置里写了的照配置，没写的照模型目录；本机的服务照 0（阶段 2 块四）。
    pub price: Option<crate::setup::Price>,
    /// 看得了图（T18）：看不了的换成占位的那一句。
    pub sees: bool,
    /// 这个模型的思考强度有哪几档、配置里默认的那一档（T16）。
    pub levels: Vec<String>,
    pub(super) default_effort: Option<String>,
    /// 会话自己定的那一档（`/effort`）：`None` 跟着配置。
    pub(super) session_effort: Option<String>,
    /// 日志里每一条编成 OpenAI Chat 的请求以后多长（带前面的逗号；不是消息的记 0），照会话的编号记。日志只追加，算过的不会变：
    /// 每次请求的「先数长度」只把新的几条编一遍（第 10 条红线）。换模型就换一个新的 `Conn`，长度跟着重算。后两格是每一行是什么、
    /// 晚到的回答（`body/plan.rs` 的 `fill_lens`：请求发出去以后、回答落盘以前又写进了几行的那几条，记 `(seen, 第几行)`）。
    pub(super) lens: std::cell::RefCell<Lens>,
    /// 模型看过的文件照到哪一行了（`step.rs` 的 `seen`）。
    pub(super) seen: RefCell<super::step::SeenCache>,
    /// 提前在后台压好一份（配置 `compaction.prepare`，`prepare.rs`）：开没开、在路上的那一次或者压好了的那一份。
    pub(super) prepare_on: bool,
    pub(super) prepare: Arc<super::prepare::Slot>,
    /// 这一次主请求的回答至多多少（`prepare.rs` 的 `cap`）：和模型的最大输出取小的写进请求。
    cap: std::cell::Cell<Option<u64>>,
    /// 这一次运行里从报错学到的窗口（[`Conn::learn`]）：配置里没写窗口的，压缩、提前压照它（界面的窗口下次开会话时跟上）。后一格是
    /// 这一轮学到、下一轮开始才换上的（同旧程序：学到的窗口到回合开始的挂接点才交给内核，这一轮的被动压缩照原来的算，2026-11-28
    /// 帮手四十九）。
    learned: std::cell::Cell<(Option<u64>, Option<u64>)>,
    /// 上一次主请求的系统提示和工具说明、每条消息的形状（[`Conn::changed`]）。
    shape: RefCell<Option<(u64, Vec<u64>)>>,
    /// 照它造的那个模型（另起一份连供应商要的，[`Conn::twin`]）。
    spec: Model,
    /// 会话的预设（阶段 3 P7，[`Conn::set_preset`]）：工具、技能、MCP 服务照它筛。
    preset: crate::presets::Chosen,
    /// OpenAI Chat 各家不一样的几处（[`models::Compat`]：开关思考的字段、思考怎么写回）。
    pub(super) compat: models::Compat,
    /// 替看不了图的模型看过的图（`sight.rs`）。
    pub(super) sight: RefCell<super::sight::Sight>,
    /// 上一次主请求里人这一边的外壳，下一次接着算（认模型编的下一轮，`body/shells.rs`）。
    pub(super) facing: RefCell<super::body::shells::Facing>,
    /// 撤掉重发（`supersede.rs`）：界面那一份交进来的（[`Conn::set_supersede`]），没交的谁也不撤。
    supersede: RefCell<super::Supersede>,
}

impl Drop for Conn {
    /// 会话关了、换了模型：在路上的那一次提前压缩别等了。
    fn drop(&mut self) {
        self.prepare.cancel.cancel();
    }
}

impl Conn {
    pub fn new(paths: &Paths, model: &Model) -> Result<Conn, String> {
        // 被杀掉的进程留下的临时文件、贴图暂存目录：这个进程头一回开会话时清一遍（2026-11-28 帮手八十五）。
        crate::leftovers::sweep_once(paths);
        // 用不上的（`setup/usable.rs`）不联网：地址是用不到的一个（`request.rs` 的 `send` 不发），也不解证书库。
        let offline = model.unusable.is_some();
        let base = match offline {
            true => Url::parse(UNUSED).map_err(|e| e.to_string())?,
            false => Url::parse(&model.base_url).map_err(|e| format!("供应商的地址不对：{e}"))?,
        };
        let facts = models::facts(&paths.cache, model);
        let url = base.join(facts.driver.path());
        let client = crate::setup::client_for(&base, offline)?;
        // 技能列表在第一个回合开始时照会话定下的那一份接上（[`Conn::pin`]）：开会话、空闲时不找技能。
        let profile = prompt::profile::read(paths);
        let system = prompt::system(&paths.config, profile.as_deref(), None);
        // 应急模式（阶段 3 的 P14）：工具只带那几件，没有 MCP 服务（[`crate::rescue`]）。
        let builtin = match crate::rescue::on() {
            true => Cow::Owned(crate::rescue::tools(&prompt::tools())),
            false => prompt::tools(),
        };
        let mcp = Mcp::default();
        if crate::rescue::on() {
            let _ = mcp.servers.set(None);
        }
        let Facts {
            driver,
            window,
            max_output,
            sees,
            levels,
            effort,
            price,
            temperature,
            compat,
        } = facts;
        let mut conn = Conn {
            client,
            url,
            base,
            key: model.key.clone(),
            driver,
            ends: RefCell::new(Arc::new(Ends {
                system: system.clone(),
                tools: builtin.clone(),
                head: Vec::new(),
                tail: Vec::new(),
                fixed: 0,
            })),
            base_system: RefCell::new(system),
            pinned: RefCell::new(None),
            profile,
            venue: None,
            builtin,
            paths: paths.clone(),
            mcp,
            label: model.label(),
            reference: model.reference(),
            provider_shown: model.provider_shown().to_owned(),
            model: model.name.clone(),
            window,
            max_output,
            temperature,
            line_percent: model.compaction_line.unwrap_or(85),
            data: paths.data.clone(),
            blobs: paths.data.join("blobs"),
            price,
            sees,
            levels,
            default_effort: effort,
            session_effort: None,
            lens: std::cell::RefCell::new(Default::default()),
            seen: RefCell::default(),
            prepare_on: model.compaction_prepare.unwrap_or(true),
            prepare: Arc::default(),
            cap: std::cell::Cell::new(None),
            learned: std::cell::Cell::new((None, None)),
            shape: RefCell::new(None),
            spec: model.clone(),
            preset: crate::presets::Chosen::Full,
            compat,
            sight: RefCell::default(),
            facing: RefCell::default(),
            supersede: RefCell::default(),
        };
        conn.rebuild(None).map_err(|e| e.to_string())?;
        conn.drop_bad_learned();
        Ok(conn)
    }

    /// 另一份连供应商要的（提前压好的那一次摘要请求在另一条线程上发，`prepare.rs`）：同一个模型、同一份开头和结尾（系统提示、工具
    /// 说明、思考强度），长度缓存另算。
    /// 人在回合进行中说话时撤掉还没回字的主请求（`supersede.rs`）：界面开一轮以前交进它那一份。
    pub fn set_supersede(&self, s: super::Supersede) {
        *self.supersede.borrow_mut() = s;
    }

    pub(super) fn supersede(&self) -> super::Supersede {
        self.supersede.borrow().clone()
    }

    pub(super) fn twin(&self) -> Result<Conn, String> {
        let mut twin = Conn::new(&self.paths, &self.spec)?;
        twin.session_effort.clone_from(&self.session_effort);
        twin.base_system = self.base_system.clone();
        twin.pinned = self.pinned.clone();
        twin.profile.clone_from(&self.profile);
        twin.venue.clone_from(&self.venue);
        twin.builtin = self.builtin.clone();
        twin.preset = self.preset.clone();
        let now = self.ends();
        // 结尾照它自己的重拼：不带这一次主请求的输出上限（摘要请求不压）。
        twin.rebuild(Some((now.system.clone(), now.tools.clone())))
            .map_err(|e| e.to_string())?;
        twin.prepare_on = false;
        Ok(twin)
    }

    /// 数据放的几处。
    pub(super) fn paths(&self) -> &Paths {
        &self.paths
    }

    /// 这一次主请求的回答至多多少（`None` 照模型的）：变了的重拼结尾。
    pub(super) fn set_cap(&self, cap: Option<u64>) {
        if self.cap.replace(cap) != cap {
            let _ = self.rebuild(None);
        }
    }

    /// 写进请求的输出上限（同旧程序 `route/base.rs` 的 `ready` 和 `exchange.rs` 的 `capped`）：只有 Anthropic 一定要写，照模型的
    /// 最大输出（配置里的、模型目录的），和这一次压的（[`Conn::set_cap`]）取小的；另两种接口不写模型的最大输出、照供应商的默认，
    /// 只有这一次压了的写压到的那个数。都没有的不写（Anthropic 的驱动另写保守值）。
    fn output_limit(&self) -> Option<u64> {
        let max = self
            .max_output
            .filter(|_| self.driver == crate::drivers::Driver::Anthropic);
        match (max, self.cap.get()) {
            (Some(max), Some(cap)) => Some(max.min(cap)),
            (max, cap) => max.or(cap),
        }
    }

    /// 交进来的 MCP 服务（`litemiyu acp`：编辑器在 `session/new` 里带来的，[`crate::mcp::editor::read`] 换好的）：第一个回合
    /// 开始以前交，和配置里的一起读（排在配置里的后面，重名的不要）。读过以后再交的不算。
    pub fn hand_mcp(&mut self, servers: Vec<McpServer>) {
        self.mcp.handed = servers;
    }

    /// 换模型（新的 `Conn`）时把旧的那一份 MCP 服务接过来：连着的服务不断、交进来的不丢。
    pub fn take_mcp_from(&mut self, old: &mut Conn) {
        self.mcp = std::mem::take(&mut old.mcp);
        // 系统提示照旧是会话定下的那一份（旧程序换模型不换快照）。
        if old.pinned.borrow().is_some() {
            self.base_system = old.base_system.clone();
            self.pinned = old.pinned.clone();
            self.venue.clone_from(&old.venue);
            let system = self.base_system.borrow().clone();
            let tools = self.ends().tools.clone();
            let _ = self.rebuild(Some((system, tools)));
        }
        let _ = self.rebuild(None);
    }

    /// 这个会话的 MCP 服务：还没读的不读（空闲的窗口什么都不读）。
    pub fn mcp_servers(&self) -> Option<&Arc<Servers>> {
        self.mcp.servers.get()?.as_ref()
    }

    /// 回合开始（[`crate::turn::run`] 调）：第一次照配置读这个会话的 MCP 服务（没缓存的在后台起一次列工具），之后照这一刻的
    /// 开关、各服务这时的工具换上请求的工具说明和系统提示的尾部。没变的什么都不动（供应商那一头的缓存照旧命中）。
    pub fn refresh_mcp(&self) {
        let servers = self.mcp.servers.get_or_init(|| {
            let servers = Servers::read_preset(&self.paths, &self.mcp.handed, &self.preset);
            if servers.is_empty() {
                return None;
            }
            servers.warm();
            Some(Arc::new(servers))
        });
        let Some(servers) = servers else {
            return;
        };
        let face = servers.face();
        let specs: Vec<&mcp::spec::Spec> = face.specs.iter().collect();
        let tools = match specs.is_empty() {
            true => self.builtin.clone(),
            false => Cow::Owned(mcp::spec::merged(&self.builtin, &specs)),
        };
        let system = mcp::instructions::appended(&self.base_system.borrow(), &face.blocks);
        let now = self.ends();
        if now.tools != tools || now.system != system {
            let _ = self.rebuild(Some((system, tools)));
        }
    }

    /// 跑模型调的一件 MCP 工具：不是 MCP 的名字交回 `None`（[`crate::mcp::Servers::call`]）。这个会话没有 MCP 服务的照「没有
    /// 这个工具」说。
    pub fn run_mcp(
        &self,
        name: &str,
        arguments: &str,
        stop: mcp::Stop<'_>,
    ) -> Option<crate::tools::Done> {
        mcp::spec::service_of(name)?;
        match self.mcp_servers() {
            Some(servers) => servers.call(name, arguments, stop),
            None => Some(mcp::unknown_tool(name)),
        }
    }

    /// 普通子代理（阶段 3 P1，[`crate::agents`]）：系统提示里接上 `venue`（在说本机的那几行前面，同旧程序 `with_venue` 以后才接
    /// 机器那一块），不带用户身份（同 Miyu，`conn/preset.rs`），工具里去掉名字在 `dropped` 里的几件。
    pub fn as_child(&mut self, venue: &str, dropped: &[&str]) {
        self.drop_profile();
        self.venue = Some(venue.to_owned());
        let system = with_venue(&self.base_system.borrow(), venue);
        *self.base_system.borrow_mut() = system.clone();
        self.builtin = Cow::Owned(crate::agents::without(&self.builtin, dropped));
        // 写进 Vec 不会出错。
        let _ = self.rebuild(Some((system, self.builtin.clone())));
    }

    /// 这时的系统提示、工具说明（测试看）。
    #[cfg(test)]
    pub(crate) fn ends_for_tests(&self) -> (String, String) {
        let ends = self.ends();
        (ends.system.clone(), ends.tools.to_string())
    }

    /// 这时的开头、结尾：一次请求从头到尾用这一份。
    pub(super) fn ends(&self) -> Arc<Ends> {
        Arc::clone(&self.ends.borrow())
    }

    /// 换这个会话的思考强度（`None` 回到跟着配置）：下一次请求起照它写。
    pub fn set_effort(&mut self, level: Option<String>) {
        self.session_effort = level;
        // 写进 Vec 不会出错。
        let _ = self.rebuild(None);
    }

    /// 会话自己定的那一档。
    pub fn session_effort(&self) -> Option<&str> {
        self.session_effort.as_deref()
    }

    /// 这一次请求用的思考强度（同旧程序 `effort::held`）：会话定的、这个模型有的那一档；不然照配置的默认；都没有的不写。
    pub fn effort(&self) -> Option<&str> {
        self.session_effort
            .as_deref()
            .filter(|e| self.levels.iter().any(|l| l == e))
            .or(self.default_effort.as_deref())
    }

    /// 平常的请求里不从日志来的那几样（系统提示、工具说明照 `ends` 那一份）。
    pub(super) fn frame<'a>(&'a self, ends: &'a Ends) -> Frame<'a> {
        Frame {
            model: &self.model,
            system: Some(&ends.system),
            tools: Some(&ends.tools),
            effort: self.effort(),
            max_output: self.output_limit(),
            temperature: self.temperature,
            // 有思考档位的会思考（施工 PH-1）：Responses 照它没定强度也要加密的思考。
            thinks: !self.levels.is_empty(),
        }
    }

    /// 写图要的：`counting` 的只数字节。
    pub(super) fn media(&self, counting: bool) -> Media<'_> {
        Media {
            sees: self.sees,
            blobs: &self.blobs,
            counting,
            replay: self.compat.replay,
        }
    }

    /// 请求头（[`wire::headers`]）：档案另配的照种子 `seed`（[`models::headers::seed`]）换。
    pub(super) fn headers(&self, seed: &str) -> Vec<(String, String)> {
        wire::headers(
            self.driver.auth(self.key.as_deref()),
            &self.compat.headers,
            seed,
        )
    }

    /// 列模型用的：客户端、地址、请求头（[`crate::models`]）。
    pub fn listing(&self) -> (&Client, Url, Vec<(&'static str, String)>) {
        (
            &self.client,
            self.base.join(self.driver.models_path()),
            self.driver.auth(self.key.as_deref()),
        )
    }

    /// 照系统提示、工具说明（`given`；没给的照这时的）重拼 OpenAI Chat 的开头、结尾（同旧程序 `openai_chat.rs` 的 `head`、
    /// `rest`：`model`、`messages`、`tools`、`stream`、`stream_options`、输出上限、思考强度）。
    fn rebuild(&self, given: Option<(String, Cow<'static, str>)>) -> io::Result<()> {
        let (system, tools) = given.unwrap_or_else(|| {
            let now = self.ends();
            (now.system.clone(), now.tools.clone())
        });
        // 档案点名的占位工具（opencode）：工具说明里缺的补上（`models::with_placeholders`）。
        let tools = match models::with_placeholders(&tools, &self.compat.placeholders) {
            Some(filled) => Cow::Owned(filled),
            None => tools,
        };
        let mut head = Vec::new();
        let mut w = lm2_json::Writer::new(&mut head);
        w.begin_object()?;
        w.key("model")?;
        w.string(&self.model)?;
        w.key("messages")?;
        w.begin_array()?;
        w.begin_object()?;
        w.key("role")?;
        w.string("system")?;
        w.key("content")?;
        w.string(&system)?;
        w.end_object()?;
        // 一件工具都没有的（无功能的预设）不写 `tools`（同发行版）。
        let listed = match &*tools {
            "[]" => String::new(),
            tools => format!(",\"tools\":{tools}"),
        };
        let mut tail =
            format!("]{listed},\"stream\":true,\"stream_options\":{{\"include_usage\":true}}")
                .into_bytes();
        if let Some(limit) = self.output_limit() {
            tail.extend_from_slice(format!(",\"max_tokens\":{limit}").as_bytes());
        }
        // 写进 Vec 不会出错。
        let _ = crate::drivers::write_temperature(&mut tail, self.temperature);
        chat_effort(&mut tail, self.effort(), self.compat.toggle.as_ref());
        tail.push(b'}');
        let fixed = super::estimate::face(&tools) + super::estimate::tokens(system.len() as u64);
        *self.ends.borrow_mut() = Arc::new(Ends {
            system,
            tools,
            head,
            tail,
            fixed,
        });
        Ok(())
    }
}

/// 用不上的模型的地址：用不到（它的回合不发 HTTP 请求）。
const UNUSED: &str = "http://127.0.0.1:9";
