//! 开头里接模型那一步（照 Miyu 终端 `oobe/model/` 搬：`mod.rs` 的几屏和按键、`form.rs` 的格子、`rows.rs` 的几家、`plan.rs`
//! 的编号和要写的几项、`replies.rs` 的试的结果）：已经有主对话模型的问「使用」还是「更换」；选一家；填密钥或者自定义；试；
//! 选模型；存。画在 `ui/settings/opening/model.rs`。
//!
//! 和 Miyu 的几处不一样（Miyu 问核心的，这里照引擎办）：
//! - 几家照目录的常用几家（`featured.toml`），「已找到密钥」照目录写的环境变量这时有没有值，「已配置」照配置里有没有这一家；
//!   Miyu 另探本机跑着的服务（「本机」一段），LiteMiyu 不探，不列。缓存里还没有目录的（LM-9：程序不带目录）走到这一步时在
//!   后台取（`settings/catalog_fetch.rs`），这时只有「更多供应商…」「自定义…」，取到了几家补上；取不到的照「自定义…」手填。
//! - 试照引擎的 `probe`（同「供应商和模型」按 `r`）：先把这一家算进配置（不写盘）、新填的 key 只交给试的那条线程；填了模型名的
//!   列完也拿它真发一句（项目主人 2026-11-14 定，Miyu 只在列不出时发）。在试的时候 `Esc` 停（LiteMiyu 多的，同 `r`）。
//! - 存排给写线程（界面不等盘）；写完才进下一步（同 Miyu 等 `config.set` 回来）。试的时候列到的模型名存完一起存下，没列到的
//!   写完在后台列一遍（配置 四）。

use crate::compat::config::Value;
use crate::compat::config::secret::{Reference, Secret};

use super::field::{Edit, Field};
use super::nav::{self, Nav};
use super::{Move, Opening};
use crate::settings::models::forms::{name_ok, path_name, unique};
use crate::settings::{Settings, Tone, writer};

/// 自定义的接口，照这个先后左右换（Miyu `plan::DRIVERS`）。
pub const DRIVERS: [&str; 3] = ["openai-chat", "anthropic", "openai-responses"];

/// 一家供应商（Miyu `rows::Provider`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Provider {
    /// 目录里的编号。
    pub catalog: String,
    /// 名字。
    pub name: String,
    /// 这时有值的、目录里写的找 key 的环境变量。
    pub env: Option<String>,
    /// 配置里已经有的那一家的编号。
    pub configured: Option<String>,
    /// 接得上（有驱动、有地址）；接不上的暗着、选不了。
    pub supported: bool,
}

impl Provider {
    /// 不用填密钥、选了直接试：配好了的、找到 key 的。
    #[optimize(size)]
    pub fn ready(&self) -> bool {
        self.configured.is_some() || self.env.is_some()
    }
}

/// 选一家那一屏的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// 段名「其他」：选不了。
    Other,
    /// 一家。
    Provider(Provider),
    /// 「更多供应商…」。
    More,
    /// 「自定义…」。
    Custom,
}

impl Row {
    /// 光标停得上。
    #[optimize(size)]
    pub fn selectable(&self) -> bool {
        match self {
            Row::Other => false,
            Row::Provider(p) => p.supported,
            Row::More | Row::Custom => true,
        }
    }
}

/// 填的那一屏有哪几格（Miyu `form::Slot`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// 地址（自定义）。
    Url,
    /// 接口（自定义）：左右换。
    Driver,
    /// 编号（自定义）：空着的照地址自动起。
    Id,
    /// 显示名称（自定义）。
    Name,
    /// 密钥。
    Key,
    /// 模型名（列不出模型时）。
    Model,
    /// 「测试连接 →」。
    Test,
    /// 试不通以后多一行「仍然保存」。
    Anyway,
}

/// 填的那一屏（Miyu `form::Form`）。
#[derive(Debug)]
pub struct Form {
    /// 自定义的是 `None`。
    pub provider: Option<Provider>,
    /// 地址。
    pub url: Field,
    /// 接口：[`DRIVERS`] 里第几种。
    pub driver: usize,
    /// 编号（自定义）。
    pub id: Field,
    /// 显示名称（自定义）。
    pub name: Field,
    /// 密钥。
    pub key: Field,
    /// 模型名。
    pub model: Field,
    /// 列不出模型：多一格模型名。
    pub needs_model: bool,
    /// 试过、没通：多一行「仍然保存」。
    pub failed: bool,
    /// 光标在第几格。
    pub focus: usize,
}

impl Default for Form {
    #[optimize(size)]
    fn default() -> Self {
        Self {
            provider: None,
            url: Field::url(),
            driver: 0,
            id: Field::line(),
            name: Field::line(),
            key: Field::secret(),
            model: Field::line(),
            needs_model: false,
            failed: false,
            focus: 0,
        }
    }
}

impl Form {
    /// 有哪几格，照画的先后；有格子的最后一行是「测试连接」。
    #[optimize(size)]
    pub fn slots(&self) -> Vec<Slot> {
        let mut out = match &self.provider {
            None => vec![Slot::Id, Slot::Name, Slot::Url, Slot::Driver, Slot::Key],
            Some(p) if p.ready() => Vec::new(),
            Some(_) => vec![Slot::Key],
        };
        if self.needs_model {
            out.push(Slot::Model);
        }
        if !out.is_empty() || self.failed {
            out.push(Slot::Test);
        }
        if self.failed {
            out.push(Slot::Anyway);
        }
        out
    }

    /// 光标那一格。
    #[optimize(size)]
    pub fn slot(&self) -> Option<Slot> {
        self.slots().get(self.focus).copied()
    }

    /// 打字的那几格。
    #[optimize(size)]
    pub fn field(&self, slot: Slot) -> Option<&Field> {
        match slot {
            Slot::Url => Some(&self.url),
            Slot::Id => Some(&self.id),
            Slot::Name => Some(&self.name),
            Slot::Key => Some(&self.key),
            Slot::Model => Some(&self.model),
            Slot::Driver | Slot::Test | Slot::Anyway => None,
        }
    }

    #[optimize(size)]
    fn field_mut(&mut self, slot: Slot) -> Option<&mut Field> {
        match slot {
            Slot::Url => Some(&mut self.url),
            Slot::Id => Some(&mut self.id),
            Slot::Name => Some(&mut self.name),
            Slot::Key => Some(&mut self.key),
            Slot::Model => Some(&mut self.model),
            Slot::Driver | Slot::Test | Slot::Anyway => None,
        }
    }

    /// 光标那一格正在编辑。
    #[optimize(size)]
    pub fn editing(&self) -> bool {
        self.slot()
            .and_then(|s| self.field(s))
            .is_some_and(Field::editing)
    }

    /// 试哪一家；自定义的地址不对交回 `None`。
    #[optimize(size)]
    fn target(&self) -> Option<Target> {
        match &self.provider {
            Some(p) => Some(Target::Listed(p.clone())),
            None => url(self.url.text()).map(|base_url| Target::Custom {
                driver: self.driver,
                base_url,
                id: Some(self.id.trimmed()).filter(|id| !id.is_empty()),
                name: Some(self.name.trimmed()).filter(|name| !name.is_empty()),
            }),
        }
    }
}

/// 试通了，选模型（Miyu `form::Models`）。
#[derive(Debug, Default)]
pub struct Models {
    /// 试的那一家、填的字。
    pub form: Form,
    /// 列出来的模型，试的那一个排第一。
    pub names: Vec<String>,
    /// 列出了几个；0 的是列不出、拿填的模型名发了一句通了的。
    pub listed: usize,
    /// 搜索。
    pub filter: Field,
    /// 选着对得上的第几个。
    pub cursor: usize,
}

impl Models {
    /// 照搜索的字对得上的，照原来的先后。
    #[optimize(size)]
    pub fn matches(&self) -> Vec<&String> {
        crate::fuzzy::rank(self.filter.text(), self.names.iter().collect(), |n| {
            vec![n.as_str()]
        })
    }
}

/// 走到哪一屏（Miyu `Phase`，没有「读回来以前」：这里照配置、目录当场排好）。
#[derive(Debug)]
pub enum Phase {
    /// 已经有主对话模型：选着「使用」（`true`）还是「更换」。
    Ready(bool),
    /// 选一家。
    List,
    /// 填密钥、自定义。
    Form(Form),
    /// 在试。
    Testing(Form),
    /// 选模型。
    Models(Models),
    /// 在存。
    Saving(Models),
}

/// 这一步。
#[derive(Debug)]
pub struct ModelStep {
    /// 走到哪一屏。
    pub phase: Phase,
    /// 选一家那一屏的一行行。
    pub rows: Vec<Row>,
    /// 选一家那一屏光标在第几行。
    pub cursor: usize,
    /// 红字。
    pub error: Option<String>,
    /// 黄字（列不出模型）。
    pub warn: Option<String>,
    /// 现在的主对话模型（`models.chat`）。
    pub chat: Option<String>,
    /// 这一次选好的模型：完成那一屏写它。
    pub chosen: Option<String>,
    /// 「更多供应商…」浮窗开着（Miyu `ModelStep::more`）。
    pub more: Option<super::more::More>,
    /// 在试的这一回有没有能拿来发一句的模型（点名的、照配置或目录挑得出的）：列不出模型时要不要人给模型名照它定（`opening_tested`）。
    pub(super) sendable: bool,
}

/// 试哪一家（Miyu `plan::Target`）。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    /// 列出来的一家。
    Listed(Provider),
    /// 自定义：接口是 [`DRIVERS`] 里第几种、地址、人起的编号、显示名称。
    Custom {
        driver: usize,
        base_url: String,
        id: Option<String>,
        name: Option<String>,
    },
}

/// 地址合不合：`http://`、`https://` 开头。交回去掉前后空白和末尾 `/` 的（Miyu `plan::url`）。
#[optimize(size)]
pub fn url(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches('/');
    (text.starts_with("http://") || text.starts_with("https://")).then(|| text.to_string())
}

/// 配置里的编号（Miyu `plan::config_id`）：列出来的照目录的编号，不合写法的改写（另交回要写的 `catalog`）；自定义的照人起的，
/// 没起的照地址的主机名；和已有的错开。
#[optimize(size)]
fn config_id(target: &Target, existing: &[String]) -> (String, Option<String>) {
    let (base, catalog) = match target {
        Target::Listed(p) => match &p.configured {
            Some(id) => return (id.clone(), None),
            None => {
                let id = path_name(&p.catalog);
                let catalog = (id != p.catalog).then(|| p.catalog.clone());
                (id, catalog)
            }
        },
        Target::Custom { id: Some(id), .. } => return (id.clone(), None),
        Target::Custom { base_url, .. } => (path_name(&host_name(base_url)), None),
    };
    (unique(base, existing), catalog)
}

/// 地址的主机名起编号（Miyu `plan::host_name`）：本机的是 `local`；别的取倒数第二段，倒数第二段是通用的二级域名的再往前一段。
#[optimize(size)]
fn host_name(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest
        .split(['/', ':'])
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let local =
        host == "localhost" || host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[');
    if local {
        return "local".to_string();
    }
    let parts: Vec<&str> = host.split('.').collect();
    let generic = ["co", "com", "net", "org", "edu", "gov", "ac"];
    match parts.as_slice() {
        [.., a, b, _] if generic.contains(b) => (*a).to_string(),
        [.., a, _] => (*a).to_string(),
        [one] => (*one).to_string(),
        [] => "custom".to_string(),
    }
}

/// 要写的几项和新存的 key（Miyu `plan::save_params`，`models.chat` 另加）：配好了的一家什么都不写；找到环境变量的写引用，
/// 贴了 key 的写密钥文件里的名字（`secret`：编号、预计存成的名字、明文）；自定义的写接口、地址、显示名称；编号不合写法的写
/// `catalog`。
struct Plan {
    id: String,
    edits: Vec<crate::compat::settings::Edit>,
    secret: Option<(String, String, Secret)>,
}

impl ModelStep {
    /// 进这一步：照配置、目录排好一行行，有主对话模型的问用它还是换。
    #[optimize(size)]
    pub fn new(settings: &Settings) -> ModelStep {
        let chat = match settings.snapshot.written.get("models.chat") {
            Some(Value::Text(chat)) => Some(chat.to_string()),
            _ => None,
        };
        let mut step = ModelStep {
            phase: if chat.is_some() {
                Phase::Ready(true)
            } else {
                Phase::List
            },
            rows: Vec::new(),
            cursor: 0,
            error: None,
            warn: None,
            chat,
            chosen: None,
            more: None,
            sendable: false,
        };
        step.arrange(settings);
        step
    }

    /// 选一家那一屏的一行行（Miyu `rows::rows`）：常用的几家（标上找到的 key、配好的），「其他」、更多、自定义。
    #[optimize(size)]
    pub fn arrange(&mut self, settings: &Settings) {
        let configured = settings.providers();
        let env = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let featured = settings
            .models
            .as_ref()
            .and_then(|m| m.catalog.as_ref())
            .and_then(|catalog| catalog.featured(&settings.language).ok())
            .unwrap_or_default();
        let mut rows: Vec<Row> = featured
            .into_iter()
            .map(|listed| {
                let id = path_name(&listed.id);
                Row::Provider(Provider {
                    env: listed.env.iter().find(|name| env(name).is_some()).cloned(),
                    configured: configured.contains(&id).then_some(id),
                    supported: listed.supported,
                    name: listed.name,
                    catalog: listed.id,
                })
            })
            .collect();
        rows.extend([Row::Other, Row::More, Row::Custom]);
        // 重排（换了语言、目录取到了，LM-9）：光标还停在原来那一行上（上面多出几家时照那一行找）。停在第一行停得上的（没动过，
        // 或者回到了头上）照旧停在第一行停得上的：目录取到、几家刷出来时落在第一家，不留在「更多供应商…」（LM-9补）。
        let at_top = self.rows.iter().position(Row::selectable) == Some(self.cursor);
        let before = self.rows.get(self.cursor).cloned();
        self.rows = rows;
        if at_top {
            self.cursor = self.rows.iter().position(Row::selectable).unwrap_or(0);
        } else if let Some(at) =
            before.and_then(|before| self.rows.iter().position(|row| *row == before))
        {
            self.cursor = at;
        }
        if !self.rows.get(self.cursor).is_some_and(Row::selectable) {
            self.cursor = self.rows.iter().position(Row::selectable).unwrap_or(0);
        }
    }

    /// 自定义的一家照地址自动起的编号（「编号」那一格空着时暗色写它）；地址还不对的是 `None`。
    #[optimize(size)]
    pub fn auto_id(&self, form: &Form, existing: &[String]) -> Option<String> {
        let base_url = url(form.url.text())?;
        let target = Target::Custom {
            driver: form.driver,
            base_url,
            id: None,
            name: None,
        };
        Some(config_id(&target, existing).0)
    }

    /// 打着字：格子在编辑、在搜模型、在「更多供应商…」里搜。
    #[optimize(size)]
    pub fn writing(&self) -> bool {
        if let Some(more) = &self.more {
            return more.filter.editing();
        }
        match &self.phase {
            Phase::Form(form) => form.editing(),
            Phase::Models(models) => models.filter.editing(),
            _ => false,
        }
    }
}

mod keys;
mod tested;

#[cfg(test)]
mod tests {
    use super::{Target, config_id, url};

    /// 同 Miyu `oobe/model/plan.rs` 的 `ids_come_from_the_catalog_or_the_host_and_never_collide`。
    #[test]
    fn ids_come_from_the_catalog_or_the_host_and_never_collide() {
        assert_eq!(
            url(" https://api.example.invalid/v1/ "),
            Some("https://api.example.invalid/v1".into())
        );
        assert_eq!(url("api.example.invalid"), None);
        let custom = |u: &str| Target::Custom {
            driver: 0,
            base_url: u.into(),
            id: None,
            name: None,
        };
        assert_eq!(
            config_id(&custom("https://api.example.co.uk/v1"), &[]).0,
            "example"
        );
        assert_eq!(config_id(&custom("http://127.0.0.1:9/v1"), &[]).0, "local");
        assert_eq!(
            config_id(&custom("http://localhost:8/v1"), &["local".into()]).0,
            "local-2"
        );
    }
}
