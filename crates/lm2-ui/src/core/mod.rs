//! 界面和会话那一侧之间的缝（旧程序 `docs/00-设计.md` 第四节第 2 条）：界面发 [`Command`]，那一侧回 [`Update`]，都是 Rust
//! 的枚举，不经 JSON、不经套接字。
//!
//! 旧程序里缝下面是 `core/engine/`（经旧内核收事件、转成 [`Push`]），litemiyu2 不搬它。缝的类型
//! 原样留着，旧内核、旧引擎的类型换成 `crate::compat` 里的替身；缝下面是新写的 `engine`（阶段 2 块一的后一半 1b）：引擎线程
//! 收命令，会话线程跑回合，回合交出的事直接变成推送；块二接上了会话的进出（列会话、打开旧会话、读回）。块三到块五的命令还回
//! 「还没有接上」。

// 块三到块五、阶段 3 的命令和推送（压缩、后台任务……）缝下面还没人读、没人造（死代码的警告）：
// 那几块接上以后去掉这一行。
#![allow(dead_code)]

mod engine;
mod kinds;
mod limits;
mod models;
mod presets;
pub(crate) mod push;
mod update;

use lm2_core::mpsc;
use std::cell::{OnceCell, RefCell};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use kinds::{EndReason, ToolStatus};
pub use limits::Limits;
pub use models::{Choice, ChoiceState, Efforts};
pub use presets::{PinState, Pinned, Switch};
pub use push::{
    Asking, Block, CallError, ChildEnd, Compaction, JobEnd, JobStart, Push, ShellRan, Usage,
};
pub use update::{Running, Update};

#[cfg(test)]
pub(crate) use engine::replay_lines;

/// 界面要引擎做的事。
#[derive(Debug)]
pub enum Command {
    /// 现在就开会话，不等第一句话（`litemiyu acp` 的 `session/new`：编辑器要先拿到会话编号）。开好了交 [`Update::Ready`]，
    /// 开不成交 [`Update::Failed`]。已经开着的不办。
    Begin,
    /// 说一句话。还没开会话的先开一个。
    Send {
        /// 说的字。
        text: String,
        /// 附的图片，照先后（LM-28）：字里照留着块上的字（`[图片 1]`），会话把它们存成 blob、当图片交给模型。没有的是空的。
        images: Vec<crate::compat::session::Attach>,
        /// 收成块的粘贴：在 `text` 里的起止和块上写的字（[`crate::input::Draft::sent_blocks`]），日志里记下。
        pasted: Vec<(usize, usize, String)>,
    },
    /// 人用 `!` 打的一条命令（「人自己跑命令 `!`」第 2 条）：照说一句话发，会话听到它的那一刻跑，不判权限。
    Shell {
        /// 命令行，原样。
        text: String,
    },
    /// 全停（`/stop`）：打断这一轮，排着的话留着不发，记一条用了 `/stop`。
    Stop,
    /// 打断在进行的这一轮。`send` 为真时排着队的消息接着发（两下 Esc），为假时退回来（Ctrl+C）。
    Interrupt {
        /// 排着队的消息接着发。
        send: bool,
        /// 被打断的那一次请求已经带上、模型还一个字没回的话也接着发（只有 `Ctrl+Enter`，AF-4）。为假时它们留在被打断的这一轮，
        /// AI 不回应（两下 `Esc` 的规矩，`docs/zh/guide/interface.md`「排着的话」）。
        carried: bool,
    },
    /// 退回一句排着队、她还没听到的话：写了序号的退那一句，`None` 退最新的一条。退了会话推 `message.withdrawn`，
    /// 字照退回的那一套放回输入框。
    Withdraw(Option<u64>),
    /// 现在就压缩上下文（`/compact`），带着给摘要的要求。
    Compact(Option<String>),
    /// 清空上下文（`/clear`）。
    Clear,
    /// 开新会话（`/new`）：等第一句话再开。`preset` 是用哪个预设（设计第六节第 14 条，LM-29）：预设的名字（自带的是
    /// `full`、`bare`），`None` 照配置里的默认预设。
    New {
        /// 用哪个预设。
        preset: Option<String>,
    },
    /// 列预设（`/preset` 的框，`engine/presets.rs`）：照这一刻的配置文件读，交回 [`Update::Presets`]。
    Presets,
    /// 把这个预设记成默认预设（`sessions.default`，`/preset` 里回车选的）：写进配置，写完交 [`Update::DefaultWritten`]，再交一次
    /// [`Update::Presets`]。
    PresetDefault(String),
    /// 删掉这个自己定义的预设（`/preset` 里按 `d`、确认过的）：从配置里去掉，去完再交一次 [`Update::Presets`]。
    PresetDelete(String),
    /// 把说过话的会话当场换到预设 `name`（2026-11-30，`/preset` 里回车、`s`）：排在在跑的那一轮后面（同换模型），`how` 见
    /// [`Switch`]。换成了交 [`Update::PresetSwitched`]（`default` 原样带回：回车的另把它设成默认预设），要人确认的交
    /// [`Update::PresetAsk`]。
    PresetSwitch {
        name: String,
        default: bool,
        how: Switch,
    },
    /// 列磁盘上的会话，连这个窗口开着的也列（`/sessions` 的框、侧边栏「最近会话」，照 Miyu 当前这个照先后排在原位）：在
    /// 阻塞线程里扫，交回 [`Update::Sessions`]。
    Sessions,
    /// 打开一个旧会话（会话列表、侧边栏里点的）：会话编号。打开了交 [`Update::Opened`]，接着从头补发它的推送；打不开的
    /// 交 [`Update::OpenFailed`]，正在说话的会话照旧。
    Open {
        /// 会话编号。
        id: String,
        /// 日志中间坏了一行的只读打开（全屏界面，界面线第十八趟，同 Miyu 核心 YC-6）：停下正在说话的那个，交
        /// [`Update::Opened`]、补发坏行以前的，最后交 [`Update::ReadOnly`]；之后要会话办的一律照 `session_read_only` 拒。
        /// 不是的（命令行）照打不开报。
        view_broken: bool,
    },
    /// 配置界面存过（`app/settings.rs`）：重读配置交给开着的会话，下一轮、以后开的会话用上。还没起引擎的不用。
    Reconfigure,
    /// 对话里开 `/model` 时在后台拉到、存下了供应商的模型列表（`app/models.rs`）：重读存下的列表，`/model` 照新的列。还没起引擎的不用
    /// （起来时本来就读）。
    ReloadLists,
    /// `/loop` 和后面的字（`engine/looping.rs` 照引擎的读法读）。
    Loop(String),
    /// 读一条后台命令的输出（面板里展开它）：任务编号。
    JobOutput(String),
    /// 人停掉一个任务（面板里按 `x`）：任务编号。
    StopJob(String),
    /// 读回正文放掉的一串段（红线 5，`app/window.rs`）：从第几段起、几段，日志里序号在 `after` 之后、`upto` 为止的事件。
    ReadBack {
        /// 哪个会话的（主会话、切进去看着的子会话）。
        session: String,
        /// 从第几段起。
        piece: u32,
        /// 几段（连着的）。
        count: u32,
        /// 从这一条之后读起。
        after: u64,
        /// 读到这一条为止（含）。
        upto: u64,
    },
    /// 读回正文里一步工具的输出（放掉了、人点开了，`app/outputs.rs`）：第几段的、调用编号、这一段里同一个编号的第几个，日志里
    /// 序号在 `after` 之后、`upto` 为止的那一截里找。
    ToolOutput {
        /// 哪个会话的（主会话、切进去看着的子会话）。
        session: String,
        /// 第几段。
        piece: u32,
        /// 调用编号。
        call: String,
        /// 那一段里同一个编号的第几个（从 0 数）。
        nth: u32,
        /// 从这一条之后读起。
        after: u64,
        /// 读到这一条为止（含）。
        upto: u64,
    },
    /// 列日志里你说的话（`/jump`，`transcript/said.rs`）：序号到 `upto` 为止（含）；草稿里的旁白照 `texts` 写。
    Spoken {
        /// 哪个会话的（主会话、切进去看着的子会话）。
        session: String,
        /// 读到这一条为止（含）。
        upto: u64,
        /// 界面的字。
        texts: std::sync::Arc<crate::config::Texts>,
    },
    /// 找日志里改过一个文件的那几步（「文件修改」那一页，`transcript/changed.rs` 的 `Lookup`）：序号在 `after` 之后、`upto`
    /// 为止（含）的那一截；草稿里的旁白照 `texts` 写。
    Changes {
        /// 哪个会话的（主会话、切进去看着的子会话）。
        session: String,
        /// 哪个文件（参数里写的 `file_path`）。
        path: String,
        /// 从这一条之后读起。
        after: u64,
        /// 读到这一条为止（含）。
        upto: u64,
        /// 界面的字。
        texts: std::sync::Arc<crate::config::Texts>,
    },
    /// 切进主会话派的子会话看它（Miyu「切进子会话」）：它的整个编号；`None` 是退回主会话。切进去以后说话、`!` 跑命令、
    /// 打断、撤回、压缩、清空都交给它。
    View(Option<String>),
    /// 这一次运行里没人能确认、能回答（`litemiyu ask`）：开着的、以后开的会话和它们派的子会话
    /// 要问人的当场拒、提问当场跳过。快照、请求照旧，同全屏。
    Unattended,
    /// 换会话的模型（`litemiyu ask --model`，内核的 `Configure`）：模型 `<供应商>/<模型>` 或 `@池`，调的一方照配置查过。还没开会话
    /// 的先开一个；下一个回合起用它，以后都用它。
    Configure(String),
    /// 把正在说话的会话的工作目录换成这个进程现在的目录（内核的 `SetWorkspace`，施工线 shellhook）：shell 集成里人会 `cd`，
    /// 接着说的时候这一句要在 shell 现在的目录里办。和会话现在的一样的不记；没有会话的不办。下一轮开始生效。
    Workspace,
    /// 撤回到你最近发出的那一句话之前（`/undo`，内核的 `Revert`，UN-1）：撤成了交回 [`Update::Undone`]，被拒的照原因码报。
    Revert,
    /// 恢复刚撤销的那几轮（`/restore`，内核的 `Unrevert`）：恢复了交回 `Update::Undone { restore: true }`，被拒的照原因码报。
    Unrevert,
    /// 重做最后一轮（`/redo`、`/edit`，内核的 `Redo`）：`text` 是改过的那句（粘贴块换回了原文），`None` 原样重来。被拒的
    /// 照「没发出去」报（[`Update::Unsent`]），界面把先藏的那一轮显示回来、编辑的字放回输入框。
    Redo {
        /// 改过的那句；`None` 是原样。
        text: Option<String>,
        /// 改过的那句附的图片（LM-28）；`None` 是附件照原来的，空的是不要附件。
        images: Option<Vec<crate::compat::session::Attach>>,
    },
    /// 给正在说话的会话起名（`/rename`，内核的 `SetMeta`）。没有会话的不办。
    Title(String),
    /// 导出会话（`/export`）：编号、写到哪个文件。在引擎线程里直接写成 Markdown（`cli/export.rs`）；交回 [`Update::Exported`]。
    Export(String, std::path::PathBuf),
    /// 删掉会话（`/delete`，命令行线的 `remove_session`：拿着锁直接删目录）：会话的编号。先 [`Command::New`] 停下它再发这一条；
    /// 删好、删不掉都交回 [`Update::Deleted`]。
    Delete(String),
    /// 一道栅栏（shell 集成收尾前，`shellhook/run/step.rs`）：交给会话的事都办完了回一声。开着会话的，栅栏排在会话线程上
    /// 交给它的那些后面（会话线程照先后办）：回的时候，之前转出来的推送都已经交过了，接着开的那一轮也跑完了；没有会话的引擎
    /// 线程当场回。
    Barrier(lm2_core::mpsc::Sender<()>),
    /// 列 `/model` 的一行行（`engine/models.rs`）：交回 [`Update::Choices`]。
    Choices,
    /// 把这个引用记成新会话默认的聊天模型（`models.chat`，`/model` 里回车选的；同 Miyu 的 `SetChat`）：写完交
    /// [`Update::DefaultWritten`]。
    ChatDefault(String),
    /// 把这一档记成模型 `reference` 默认的思考程度（配置里这个模型的 `effort`，`/effort` 里回车选的，PK-1）：写完交
    /// [`Update::DefaultWritten`]。
    EffortDefault {
        /// 哪个模型（`供应商/模型`）。
        reference: String,
        /// 哪一档。
        level: String,
    },
    /// 列一个模型有哪几档思考程度（`/effort`）：`None` 照默认的聊天模型；交回 [`Update::Efforts`]。
    Efforts(Option<String>),
    /// 换这个会话的思考程度（`/effort`，内核的 `SetEffort`）：`None` 回到跟着配置。还没开会话的记着，开了再交。
    Effort(Option<String>),
    /// 回答一次确认或提问：问的会话、调用编号、答的什么。
    Answer {
        /// 问的那个会话的整个编号：主会话的，或者它派的子会话的（抽屉的 `owner`）。
        session: String,
        /// 调用编号。
        call: String,
        /// 答的什么。
        answer: crate::compat::event::Answer,
        /// 回答里贴的图（2026-11-28）：提问的一道一组、照题的先后，确认的一组（「不允许」的理由里的）；没贴的是空的。
        images: Vec<Vec<crate::compat::session::Attach>>,
    },
}

/// 引擎那一头交给界面的办法：交回假的是界面不收了（在退出）。
pub type Deliver = Arc<dyn Fn(Update) -> bool + Send + Sync>;

/// 退出时等引擎线程收尾最多多久：停不下的（卡在写盘上）不一直等（毛病二，配置 四：原来 30 秒，盘卡住时界面僵半分钟）。
/// 没等到的：概要没写出来的会话，下次列会话照日志现算。
pub const CLOSING: Duration = Duration::from_secs(3);

/// 界面拿着它发命令。会话那一侧的线程第一次要用时才起（旧程序 `docs/00-设计.md` 第七节「守红线要做的」第 1 条）。放下时
/// 等它收尾。
pub struct Core {
    /// 交给那一侧线程的通道，和那一侧线程退出时断开的那一头：起了线程才有。
    commands: OnceCell<(
        mpsc::Sender<Command>,
        mpsc::Receiver<()>,
        Arc<engine::Brake>,
    )>,
    /// 那一侧的消息怎么交回界面。
    deliver: Deliver,
    /// 界面语言（`zh`、`en`）：还没接上的命令回「还没有接上」时照它说。
    language: String,
    /// 第一个新会话的预设（`--preset`、`--bare`，阶段 3 P7）：起线程时交过去。
    preset: Option<String>,
    /// 配置还没写完、还没叫引擎换上时发的命令（[`Core::hold`]）：照先后排着，[`Core::release`] 时发。`None` 是没在排。
    parked: RefCell<Option<Vec<Command>>>,
}

impl Core {
    /// 一个还没起那一侧线程的；那一侧的消息经 `deliver` 交回界面。
    pub fn new(deliver: impl Fn(Update) -> bool + Send + Sync + 'static) -> Self {
        Self {
            commands: OnceCell::new(),
            deliver: Arc::new(deliver),
            language: "zh".to_string(),
            preset: None,
            parked: RefCell::new(None),
        }
    }

    /// 别的线程叫醒界面画一帧：交一条 [`Update::Found`]（`local/probe.rs` 问文件在不在的线程用）。
    pub fn waker(&self) -> impl Fn() + Send + Sync + 'static {
        let deliver = self.deliver.clone();
        move || {
            if !deliver(Update::Found) {}
        }
    }

    /// 第一个新会话的预设（`--preset`、`--bare`）：起线程以前定。
    pub fn first_preset(&mut self, preset: Option<String>) {
        self.preset = preset;
    }

    /// 界面语言（回「还没有接上」用）：起线程以前定。
    pub fn language(&mut self, code: &str) {
        self.language = code.to_string();
    }

    /// 不起线程，发的命令都丢掉：测试用，另有 shell 集成的 `shellhook paste`（SP-1）借界面那一套收剪贴板，不说话、不开会话。
    pub fn idle() -> Self {
        let core = Self::new(|_| true);
        let (commands, _dropped) = mpsc::channel();
        let (_ends, ended) = mpsc::channel::<()>();
        let brake = Arc::new(engine::Brake::default());
        assert!(
            core.commands.set((commands, ended, brake)).is_ok(),
            "新造的还没起"
        );
        core
    }

    /// 测试用：不起线程，发的命令交给交回的那一头。
    #[cfg(test)]
    pub fn recording() -> (Self, mpsc::Receiver<Command>) {
        let core = Self::new(|_| true);
        let (commands, sent) = mpsc::channel();
        let (_ends, ended) = mpsc::channel::<()>();
        let brake = Arc::new(engine::Brake::default());
        assert!(
            core.commands.set((commands, ended, brake)).is_ok(),
            "新造的还没起"
        );
        (core, sent)
    }

    /// 起那一侧的线程（起过的不再起）：人敲了第一个字，顺手先起，发第一句话时不用再等。
    pub fn warm(&self) {
        self.sender();
    }

    /// 发一个命令；线程还没起的先起。打断、全停在这条线程上当场办，不排在引擎线程正办着的慢活后面（`engine/live/brake.rs`）。
    pub fn send(&self, command: Command) {
        // 配置还没写完：除了打断、停下、换配置本身，照先后排着（[`Core::hold`]）。
        let urgent = matches!(
            command,
            Command::Interrupt { .. } | Command::Stop | Command::Reconfigure
        );
        if !urgent && let Some(parked) = self.parked.borrow_mut().as_mut() {
            parked.push(command);
            return;
        }
        let (commands, _, brake) = self.started();
        if brake.apply(&command) {
            return;
        }
        // 收的一头只在那一侧线程退出时关掉，丢了也无妨。
        if commands.send(command).is_err() {}
    }

    /// 配置界面关了、配置还没写完盘（`app/settings.rs`）：之后发的命令先排着，换上新配置以后照先后发。说话、`/new`、切会话、
    /// 换预设、`/model`、列表这些都排：说话要用新配置；开旧会话、切进子会话时照那一刻盘上的配置认会话记着的模型，认不出的退回
    /// 默认、记进日志；别的虽然不读配置，跳到排着的话前面就乱了先后（`/new` 跳到前面，排着的那句落进新会话）。打断、停下不排
    /// （盘卡着时也要停得下来）。已经在排的接着排。
    pub fn hold(&self) {
        let mut parked = self.parked.borrow_mut();
        if parked.is_none() {
            *parked = Some(Vec::new());
        }
    }

    /// 不排了：排着的照先后发。先发的「换配置」不排（[`Core::send`]），调这里以前发了的在它们前面。
    pub fn release(&self) {
        let parked = self.parked.borrow_mut().take();
        for command in parked.into_iter().flatten() {
            self.send(command);
        }
    }

    /// 交给那一侧线程的通道，没起的当场起。
    fn sender(&self) -> &mpsc::Sender<Command> {
        &self.started().0
    }

    /// 那一侧线程的几样，没起的当场起。
    fn started(
        &self,
    ) -> &(
        mpsc::Sender<Command>,
        mpsc::Receiver<()>,
        Arc<engine::Brake>,
    ) {
        self.commands.get_or_init(|| {
            engine::spawn(
                Arc::clone(&self.deliver),
                &self.language,
                self.preset.clone(),
            )
        })
    }
}

/// 界面退出（`/exit`、主循环出错返回）：关掉通道，那一侧停下开着的会话再退出，等它退完。最多等 `CLOSING`。
impl Drop for Core {
    fn drop(&mut self) {
        self.finish(Instant::now() + CLOSING);
    }
}

impl Core {
    /// 叫那一侧收尾，等它退完，最多等到 `until`；交回到点时还没退完。没起过的不等。
    pub fn finish(&mut self, until: Instant) -> bool {
        let Some((commands, ended, _)) = self.commands.take() else {
            return false;
        };
        drop(commands);
        // 线程退出时发的一头跟着放下：断开了就是退完了；到点没退完的不再等。从不发东西。
        let left = until.saturating_duration_since(Instant::now());
        matches!(
            ended.recv_timeout(left),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    }
}

#[cfg(test)]
mod closing_tests {
    //! 退出时等引擎收尾（毛病二）：引擎卡住（盘卡在同步上）的，到点照退，不等满原来的 30 秒；退完了的不等到点。

    use std::time::{Duration, Instant};

    use super::{CLOSING, Core};

    #[test]
    fn a_stuck_engine_is_waited_for_until_the_deadline_only() {
        assert_eq!(CLOSING, Duration::from_secs(3));
        let mut core = Core::new(|_| true);
        let (commands, _engine_inbox) = lm2_core::mpsc::channel();
        // 引擎线程一直不退：发的一头一直拿着。
        let (_never_ends, ended) = lm2_core::mpsc::channel::<()>();
        assert!(
            core.commands
                .set((commands, ended, std::sync::Arc::default()))
                .is_ok()
        );
        let started = Instant::now();
        assert!(
            core.finish(started + Duration::from_millis(200)),
            "到点没退完：照退"
        );
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(200), "{took:?}");
        assert!(took < CLOSING, "不等满三秒：{took:?}");
        assert!(!core.finish(Instant::now() + CLOSING), "收过尾的不再等");
    }

    #[test]
    fn an_engine_that_ends_is_not_waited_for_to_the_deadline() {
        let mut core = Core::new(|_| true);
        let (commands, engine_inbox) = lm2_core::mpsc::channel::<super::Command>();
        let (ends, ended) = lm2_core::mpsc::channel::<()>();
        assert!(
            core.commands
                .set((commands, ended, std::sync::Arc::default()))
                .is_ok()
        );
        // 假的引擎线程：通道关了就退（同真的：收完尾放下发的一头）。
        let engine = std::thread::Builder::new().spawn(move || {
            while engine_inbox.recv().is_ok() {}
            drop(ends);
        });
        let engine = engine.expect("起得了线程");
        let started = Instant::now();
        assert!(!core.finish(started + Duration::from_secs(60)), "退完了");
        assert!(started.elapsed() < Duration::from_secs(30));
        engine.join().unwrap();
    }
}
