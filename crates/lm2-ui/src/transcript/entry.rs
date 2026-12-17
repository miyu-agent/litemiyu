//! 正文里的一条：种类、字、属于哪一轮，和各种条目自己带的东西。

use super::{Chip, Progress, Segment};

/// 正文里一条的种类，决定怎么画。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// 你说的话。
    User,
    /// 她的回答。
    Reply,
    /// 时间线的一段：思考、调工具。
    Steps,
    /// 打断了、撤销了这类旁白。
    Note,
    /// 出错了。
    Error,
    /// 一轮做完的收尾行：模型、用时、做完的时刻。
    Done,
    /// 撤销说明那一行（`ui/undo_rows.rs`）：字是撤掉的那一句。
    Undo,
    /// 提问答了：旧版的引用块，行首暗色竖线、整块暗色（蓝图「确认和提问的抽屉」第 6 条）。
    Answered,
}

/// 到点交进来的一句是谁定的时间（LM-41）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Woke {
    /// 循环的一次。
    Loop,
    /// 光打 `/loop` 开的循环的一次（LM-44）：交进来的是出厂的那一句英文，正文里写成「由 AI 自己决定」。
    Auto,
    /// AI 自己定的到点继续。
    Once,
}

/// 正文里的一条。
#[derive(Debug, Clone)]
pub struct Entry {
    /// 生出来时发的编号，这次启动里不重复：排好的行按它记（`ui/row_cache`），不按它在正文里排第几。
    pub id: u64,
    /// 种类。
    pub kind: Kind,
    /// 字；时间线那一条没有字。
    pub text: String,
    /// 时间线那一条的一段；别的是 `None`。
    pub segment: Option<Segment>,
    /// 属于哪一轮；你刚说、还没开轮的，和撤销说明这类不属于哪一轮的，是 `None`。
    pub turn: Option<u64>,
    /// 这一轮被撤掉了：不画，恢复时再画。
    pub hidden: bool,
    /// 你说的话发出去时正在回答：先排着，列在运行状态行下面；随哪一次请求发出、开了它那一轮才进正文（`tui.md`「运行状态行和
    /// 排队的消息」第 5 条，QV-1）。
    pub queued: bool,
    /// 你说的话落盘以后的序号（`message.user`）：认它开了哪一轮、被退回的是哪一句。别的条是 `None`。
    pub seq: Option<u64>,
    /// 人点开了：撤销那一行下面铺底色写全文。
    pub open: bool,
    /// 你说的话里的块：粘贴块点开看全文，附件不展开（蓝图「正文」第 2 条、「输入框」第 12 条）。别的条是空的。
    pub pasted: Vec<Chip>,
    /// 她的回答里点过的 `<details>`（第几个，从 0 数）：和它写的 `open` 反过来（蓝图「她的回答：Markdown」第 15 条）。
    pub details: Vec<usize>,
    /// 正在压缩的那一行的进度（蓝图「正文」第 9 条）。压好了、失败了是 `None`。
    pub progress: Option<Progress>,
    /// 旁白前面绿色的记号（压好了的 `● `，蓝图「正文」第 9 条）；别的是 `None`。
    pub mark: Option<String>,
    /// 那个记号的颜色：压好了、后台任务完成的绿，失败的红，停了的暗（Miyu 蓝图「后台命令、子代理和侧边栏」第 5 条）。
    pub mark_tone: MarkTone,
    /// 你说的话什么时候说的：看着发的是发的那一刻，补发来的是事件的时刻（`/jump` 的列表右边写它）。别的条是 `None`。
    pub at: Option<crate::time::Timestamp>,
    /// 你用 `!` 打的命令（蓝图「人自己跑命令 `!`」第 4 条）：`text` 是命令行，跑完了带结果。别的条是 `None`。
    pub shell: Option<Shell>,
    /// 别处来的话（别的会话发来的）的来处那一句（Miyu「别处来的话」第 2 条）：照它画成别处来的样子。你说的、别的条是 `None`。
    pub from: Option<String>,
    /// 循环、定时触发到点交进来的一句（LM-41）：画成一行暗色的旁白。和别处来的话不同，撤回照样带走它。别的条是 `None`。
    pub woke: Option<Woke>,
    /// 点开看的全文（Miyu「后台命令、子代理和侧边栏」第 5 条）：子代理结束那一行带它交回来的报告。别的条是空的。
    pub detail: String,
    /// 后台任务、别的会话那几行（[`super::Transcript::marked_with`] 写的，Miyu `Kind::Job`）：一行，放不下截掉；有全文的能点开
    /// （`ui/report_rows.rs`）。
    pub report: bool,
    /// 属于第几段（`pieces.rs`）：记进正文时定。
    pub piece: u32,
    /// 她的回答还在流：这一块还没收全（`blocks.rs`）。流着时只重排后面没定下来的那一截，流完沿用流的时候排好的行
    /// （`ui/live_rows.rs`）。
    pub live: bool,
    /// `text` 被改写过几次：不是往后接字的改动（截短、换掉、改中间）都要加一。流式排版照它认记着的前一截还算不算
    /// （`markdown/split.rs` 的 `Stream::next`，不再每帧把前一截和字从头比一遍），按条记着的行照它重排（`ui/row_cache`）。
    pub rewrites: u64,
    /// 撤销说明那一行：撤销的回应说撤掉了几次压缩、清空，停了几个任务（Miyu `Entry.undo` 的 `Report` 里那三个数）。别的条、
    /// 一样都没有的、补发来的（日志里没有）是 `None`。
    pub undo: Option<Box<crate::compat::event::Undid>>,
    /// 日志里没有的旁白（界面那一头写的：会话列表、别处来的话、后台任务和子代理的回报、循环、提问这些）：放掉这一段时它留下来，
    /// 读回时放回原来的位置（`kept.rs`）。
    pub aside: bool,
}

/// 旁白前面那个记号的颜色。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum MarkTone {
    /// 绿：好了。
    #[default]
    Good,
    /// 红：失败了。
    Bad,
    /// 暗：停了。
    Quiet,
    /// 强调色：监视的命令出了一批行（Miyu `JobMark::Lines`）。
    Accent,
}

/// 你用 `!` 打的一条命令。
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Shell {
    /// 跑完了的结果；还在跑、还排着的是 `None`。
    pub ran: Option<crate::core::ShellRan>,
    /// 跑着时最近的输出（U-2，`Push::ShellLive`，原样的字）：跑完了不再用，跑完那一刻扔掉。
    pub live: Option<String>,
    /// 命令的进程起来了（U-5：引擎在进程起来以后先推一次空的 `Push::ShellLive`）。起来了就算这一轮做了事：打断时照
    /// 「已中断」留下这一块，不撤回（`transcript/queue.rs` 的 `started_work`）。
    pub started: bool,
    /// 命令跑着时经通道办的内层调用，照先后（CT-1d、CT-5）：同外层那一步的 [`super::Step::inner`]。
    pub inner: Inner,
}

/// `!` 命令下面的内层调用（CT-5）：比较、哈希（按条缓存的行照它认变没变）只看画出来要用的几样：每一步的编号、名字、参数长度、
/// 状态、结果那一句。
#[derive(Debug, Clone, Default)]
pub struct Inner(pub Vec<super::Step>);

impl Inner {
    fn key(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|s| match &s.kind {
                super::StepKind::Tool {
                    name,
                    args,
                    state,
                    said,
                    ..
                } => format!("{:?}|{name}|{}|{state:?}|{said:?}", s.call_id, args.len()),
                _ => String::new(),
            })
            .collect()
    }
}

impl PartialEq for Inner {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for Inner {}

impl std::hash::Hash for Inner {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

impl Entry {
    /// 排着时退得回：你打的话。循环、定时触发交进来的（同叫醒她的回报，WD-1）、别的会话发来的（不是你打的，WD-2）退不回，不写
    /// 「点击撤回」，`Ctrl+C`、`/undo` 也跳过它们。
    pub fn withdrawable(&self) -> bool {
        self.woke.is_none() && self.from.is_none()
    }

    /// 只有种类和字的一条，别的都空着。
    pub fn new(id: u64, kind: Kind, text: String) -> Entry {
        Entry {
            id,
            kind,
            text,
            segment: None,
            turn: None,
            hidden: false,
            queued: false,
            seq: None,
            open: false,
            pasted: Vec::new(),
            details: Vec::new(),
            progress: None,
            mark: None,
            mark_tone: MarkTone::Good,
            at: None,
            shell: None,
            from: None,
            woke: None,
            detail: String::new(),
            report: false,
            piece: 0,
            live: false,
            rewrites: 0,
            undo: None,
            aside: false,
        }
    }

    /// 放回输入框、记进输入历史时的样子：跑命令的前面加 `!`（「人自己跑命令 `!`」第 5 条）。
    pub fn typed(&self) -> String {
        match self.shell {
            Some(_) => format!("!{}", self.text),
            None => self.text.clone(),
        }
    }

    /// 放回输入框的这一句（[`Returned`]）：字照 [`Entry::typed`]，连同粘贴块。
    pub fn returned(&self) -> Returned {
        Returned {
            text: self.typed(),
            chips: self.pasted.clone(),
            words: self.shell.is_none() && self.text.starts_with('!'),
        }
    }

    /// `/jump` 列的样子：跑命令的写成「! 命令行」（「人自己跑命令 `!`」第 5 条）。
    pub fn listed(&self) -> String {
        match self.shell {
            Some(_) => format!("! {}", self.text),
            None => self.text.clone(),
        }
    }
}

/// 放回输入框的一句（排着被退回的、撤掉这一轮放回的，`app/takeback.rs`）：字（跑命令的前面加了 `!`，[`Entry::typed`]）、粘贴块；
/// `words` 是 `!` 打头的话、不是命令（粘进来照话发的）：放回框里不进跑命令的模式，同输入历史的 `Sent::words`（2026-11-30 帮手
/// 九十七：原来退回来的 `!` 话一律进跑命令的模式，再回车就照命令跑了）。
#[derive(Clone, Debug, PartialEq)]
pub struct Returned {
    /// 放回框里的字。
    pub text: String,
    /// 里面的粘贴块。
    pub chips: Vec<Chip>,
    /// `!` 打头的是话。
    pub words: bool,
}
