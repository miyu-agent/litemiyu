//! 引擎那边交给界面的消息。

use super::Push;

/// 引擎那边的消息，交给界面。
#[derive(Debug)]
pub enum Update {
    /// 会话开好了，带着会话编号。
    Ready(String),
    /// 会话的 `meta.json` 写好了（更新的时间、标题、轮数、第一句话的开头，「最近会话」照它排、照它写）：界面记着列表旧了，下次
    /// 画侧边栏时重列（2026-11-27 帮手三十九）。一轮结束、起了名字这类改了它的时候才有，闲着不发。「一轮结束了」不等它：写
    /// `meta.json` 在忙的盘上可能要很久。
    Saved,
    /// 引擎起不来、会话开不成（配置读不懂、没配供应商、数据目录写不进）：原因。
    Failed(String),
    /// 一条命令被拒绝：原因码（没有的是 `None`）和原话。
    Refused {
        /// 原因码，例如 `nothing_to_compact`。
        reason: Option<String>,
        /// 原话。
        message: String,
    },
    /// 说的话没发出去（会话拒了）：和 [`Update::Refused`] 一样的两样；先画进正文的那句要撤掉，字放回输入框
    /// （Miyu 蓝图「输入框」第 12、13 条）。
    Unsent {
        /// 原因码，例如 `busy`。
        reason: Option<String>,
        /// 原话。
        message: String,
    },
    /// 会话里的事。
    Push(Push),
    /// 一个会话自己的会话线程推来的（会话的闸交的，带着它的编号，2026-11-28 帮手七十九，丁 2 第 3 处）：界面照编号认，切走了的
    /// 那个会话的不画（`app/updates.rs`）。`/new`、切会话时界面当场换了一份正文，引擎收到命令才关上旧会话的闸，这之间通道里
    /// 已经排着的旧会话的推送原来画进了新的那一份。
    PushOf {
        /// 哪个会话推的。
        session: String,
        /// 推的什么。
        push: Push,
    },
    /// 撤销成了（[`super::Command::Revert`]；`restore` 是恢复）：撤掉、改回的样子照推送画，这里说成了，撤销另带撤掉了几次
    /// 压缩、几次清空、停了几个任务（Miyu 收回应的 `Undone`、回应的 `Report` 里的 `compactions`、`clears`、`jobs`）。
    Undone {
        /// 是恢复。
        restore: bool,
        /// 撤掉了什么（内核撤销的回应带的，恢复、一样都没有的是空的）。
        undid: crate::compat::event::Undid,
    },
    /// 改好了名字（[`super::Command::Title`]）：新标题；去掉了标题的是 `None`。
    Renamed(Option<String>),
    /// 导出的结果（[`super::Command::Export`]）：写好的文件和它多大（字节），写不成的是原话。
    Exported(Result<(std::path::PathBuf, u64), String>),
    /// 删会话的结果（[`super::Command::Delete`]）：删不掉的是原话。
    Deleted(Result<(), String>),
    /// 改名没写进 `meta.json`（`/rename 名字`）：给人看的那一句（`core/sessions/retitle-failed`）、写盘的错（原话，接在后面，
    /// 同 miyu-tui `355ba92c`）。
    RetitleFailed {
        /// 给人看的那一句。
        said: crate::compat::event::Said,
        /// 写盘的错的原话；空的不接。
        error: String,
    },
    /// 一条斜杠命令的回执（`/loop`）：照界面语言换成字弹提示。
    Said(crate::compat::event::Said),
    /// 这个会话认不认 `/loop`（`Handle::loops`）：会话开好时交一次，命令列表照它列不列。
    Loops(bool),
    /// 循环这一刻的样子（`Handle::looping`）：会话推来一批以后变了才交；没开着的是 `None`。
    LoopNow(Option<crate::compat::session::Looping>),
    /// 主会话的账（`Handle::meter`，`engine/forward.rs`）：开会话、每次请求说完、一轮结束时交一次。
    Meter {
        /// 哪个会话的：换了会话以后到的旧账不要。
        session: String,
        /// 账。
        meter: Box<crate::compat::session::Meter>,
    },
    /// 开主会话以前它派过的子代理一共用掉的（`Handle::earlier_agents`，`engine/forward.rs`）：重开的会话开好时交一次，
    /// 没记着的不交。
    EarlierAgents {
        /// 哪个会话的：换了会话以后到的不要。
        session: String,
        /// 账。
        meter: Box<crate::compat::session::Meter>,
    },
    /// 切回、重开一个会话时，引擎照它的任务表交的子代理（SA-1a，`engine/open/agents.rs`）：读回日志以后各在不在跑（被留言
    /// 叫醒、还没再报的日志里看不出来），和各一共用了多少 token（引擎手上有它的账的照账，没有的照它的日志末尾往前读）。头一回交
    /// 在不在跑，token 另起一条线程算好再交一回，那一回 `running` 是空的。
    AgentsNow {
        /// 哪个会话的：换了会话以后到的不要。
        session: String,
        /// 子会话、在不在跑。
        running: Vec<(String, bool)>,
        /// 子会话、一共用了多少 token。
        tokens: Vec<(String, u64)>,
    },
    /// 主会话派的一个子会话推来的（`engine/children.rs`）：它的编号、推的什么。
    Child {
        /// 子会话的整个编号。
        session: String,
        /// 推的什么。
        push: Push,
    },
    /// 切进了子会话（[`super::Command::View`]）：它日志里落了盘的，照补发读成的推送一块块交（边读边交，同 [`Update::Replayed`]），
    /// 最后一块的最后一条是钟回到现在。头一条是 `first`、推送是空的：界面照它开始攒子会话的正文，钟回到现在那一块办完才换上屏幕。
    Viewed {
        /// 子会话的整个编号。
        session: String,
        /// 照先后的推送。
        pushes: Vec<Push>,
        /// 头一条。
        first: bool,
        /// 办完了回一声。
        done: lm2_core::mpsc::Sender<()>,
    },
    /// 切不进子会话（[`super::Command::View`]）：这个窗口里没有它，它的日志也读不了（目录被删了、`meta.json` 读不了）。
    /// 引擎照旧看着主会话；界面清掉「正在切换会话」、弹一句为什么（2026-11-28 帮手八十三，清单甲 5）。
    Unviewable {
        /// 子会话的整个编号。
        session: String,
        /// 原话。
        message: String,
    },
    /// 正在看的子会话之后推来的（在跑的接着出字）。
    ViewPush {
        /// 子会话的整个编号。
        session: String,
        /// 推的什么。
        push: Push,
    },
    /// 读到的后台命令的输出（[`super::Command::JobOutput`]）：读不到的是 `None`。
    JobOutput {
        /// 任务编号。
        job: String,
        /// 输出的末尾。
        text: Option<String>,
        /// 输出因为一个会话的总量过了上限删掉了（2026-11-28 帮手八十五）。
        cleared: bool,
    },
    /// 列出来的会话（[`super::Command::Sessions`]），最近有动静的在前；放会话的目录读不了的是原因。
    Sessions {
        /// 列出来的。
        listed: Result<Vec<crate::compat::session::Listed>, String>,
        /// 这个窗口里留在后台接着跑的会话的编号（LM-45）：列表里写「在后台运行中」，不写成别的窗口开着的。
        parked: Vec<String>,
    },
    /// 这个窗口里有没有事在运行（SA-1b，`engine/activity.rs`）：变了才交。
    Running(Running),
    /// 正在说话的会话钉着哪个预设（LM-29，`engine/presets.rs`）：开了新会话、打开了旧会话时交一次；配置换了、预设改了删了
    /// 的再交一次（名字后面的「已修改」「已删除」照它）。
    Preset(super::Pinned),
    /// 列出来的预设（[`super::Command::Presets`]，写了默认预设、删了一个以后也交）。
    Presets(crate::compat::presets::Listed),
    /// 当场换预设以前要人确认（[`super::Switch::Ask`]：这个会话有可压缩的内容）：要换成的预设、是不是回车按的。
    PresetAsk { name: String, default: bool },
    /// 当场换成了预设 `name`（[`super::Command::PresetSwitch`]）：`default` 是回车按的（界面接着把它设成默认预设）。
    PresetSwitched { name: String, default: bool },
    /// 旧会话打开了（[`super::Command::Open`]）：会话编号。界面换一份空的正文，接着来的推送是它从头补发的。
    Opened(String),
    /// 旧会话打不开（[`super::Command::Open`]）：正在说话的会话照旧。
    OpenFailed {
        /// 别的窗口开着它（`LoadError::Taken`）。
        taken: bool,
        /// 这一刻读不了（`LoadError::passing`），过一会儿再试也许就好了：界面照 Miyu 说「会话暂时无法读取，请稍后重试」。
        unavailable: bool,
        /// 原话。
        message: String,
    },
    /// 打开的旧会话日志中间坏了一行（[`super::Command::Open`] 的 `view_broken`，同 Miyu 核心 YC-6 的 `session_read_only`）：
    /// 坏行以前的补发完了，只能看、不能接着聊。坏在这一段的第几行（从 1 数）。
    ReadOnly {
        /// 第几行。
        line: usize,
    },
    /// 被忽略的几样（`app/checkup.rs`）：第一句话发出去以后，读配置、找技能、读 MCP 服务时记下的，只有查出了才交，一次运行
    /// 只交一次（LM-3补）。
    Ignored(crate::compat::checkup::Ignored),
    /// 刚发出去的那句话附了图片，而这个会话这时的模型看不了图（LM-28，旧引擎 `session::Attached` 的 `blind`）：界面提示一句。
    ImagesUnseen,
    /// 停不了这个任务（[`super::Command::StopJob`]）：原因码（`job_ended` 已经结束了，`unknown_job`）。
    StopRefused {
        /// 原因码。
        reason: String,
    },
    /// 读回来的一串段（[`super::Command::ReadBack`]）：哪个会话的、从第几段起、几段、照补发读成的推送；读不回来的是原因。
    ReadBack {
        /// 会话编号：换了会话以后才到的不要。
        session: String,
        /// 从第几段起。
        piece: u32,
        /// 几段。
        count: u32,
        /// 推送，或者读不回来的原因。
        pushes: Result<Vec<super::Push>, String>,
    },
    /// 读回来的一步工具的输出（[`super::Command::ToolOutput`]）：哪个会话、哪一段、哪个调用的第几个；读不回来的是原因。
    ToolOutput {
        /// 会话编号：换了会话以后才到的不要。
        session: String,
        /// 第几段。
        piece: u32,
        /// 调用编号。
        call: String,
        /// 那一段里同一个编号的第几个。
        nth: u32,
        /// 日志里那一份输出，或者读不回来的原因。
        text: Result<String, String>,
    },
    /// 打开旧会话时从日志补发的一块推送（边读边交，`core/engine/sessions.rs`）：界面照先后一条条办，办完了往 `done` 回一声，
    /// 读日志的那一头才接着交下一块（最多两块在路上：不攒整份推送）。
    Replayed {
        /// 推送，照先后。
        pushes: Vec<super::Push>,
        /// 办完了回一声。
        done: lm2_core::mpsc::Sender<()>,
    },
    /// 日志里你说的话（[`super::Command::Spoken`]）：哪个会话的；读不了的是原因。
    Spoken {
        /// 会话编号：换了会话以后才到的不要。
        session: String,
        /// 照先后。
        said: Result<Vec<crate::transcript::Said>, String>,
    },
    /// 日志里改过一个文件的那几步（[`super::Command::Changes`]）：哪个会话、哪个文件；读不了的是原因。
    Changes {
        /// 会话编号：换了会话以后才到的不要。
        session: String,
        /// 哪个文件。
        path: String,
        /// 照先后。
        found: Result<Vec<crate::transcript::Found>, String>,
    },
    /// `/model` 的一行行（[`super::Command::Choices`]）：池在前，再是每一家的模型；读不了配置的是空的。
    Choices(Vec<super::Choice>),
    /// 后台取到了模型目录的新一代（2026-12-01 帮手一百一十八）：`/model` 开着的再要一次一行行（窗口、目录里那一家的模型补上），
    /// 不说话。会话那一头照旧在下一轮开始时照新的一代重算窗口、价格。
    CatalogArrived,
    /// 一个模型有哪几档思考程度（[`super::Command::Efforts`]）：问的是默认的那个时 `reference` 是查到的引用。
    Efforts {
        /// 引用。
        reference: String,
        /// 几档，照模型目录的先后；池、不知道的是空的。
        levels: Vec<String>,
    },
    /// 这个会话的思考程度换成了（[`super::Command::Effort`]）：`None` 是回到跟着配置。
    EffortSet(Option<String>),
    /// 还没开会话时换了模型、思考强度：接下来开的那个会话头一次请求用的思考强度（引擎照开会话时的算法算的），底栏照它写。
    Upcoming {
        /// `/model` 先选了的模型（引用）；没选的是 `None`，照默认的聊天模型。
        model: Option<String>,
        /// 用的思考强度；什么都不发的是 `None`。
        effort: Option<String>,
    },
    /// 默认的聊天模型换成了 `reference`（`/model` 里回车）：它照配置用的思考强度，`/new` 以后的底栏照它写。
    DefaultEffort {
        /// 新的默认（引用）。
        reference: String,
        /// 照配置用的思考强度；什么都不发的是 `None`。
        effort: Option<String>,
    },
    /// 记默认（`/model`、`/effort`、`/preset` 里回车，PK-1）写完了：写不成的带着原因（界面照 `why` 换成给人看的话）。
    DefaultWritten(Result<(), String>),
    /// 晚到的「文件在不在」改了什么（`local/probe.rs`，不是引擎交的）：画一帧，排好的行照新的代数重排。
    Found,
}

/// 这个窗口里的会话这一刻有没有事在运行（[`Update::Running`]，SA-1b）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Running {
    /// 正在说话的、留在后台的会话里还有事在运行的（一轮在跑，或者派的子代理还有没报完的）：有一个就是这个窗口在工作中。
    pub busy: Vec<String>,
    /// 留在后台跑完了、人还没切过去看的。
    pub done: Vec<String>,
}
