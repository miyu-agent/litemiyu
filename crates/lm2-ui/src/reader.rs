//! 读按键的线程：睡着等终端的事件，来一个往主循环送一个。不轮询（`docs/00-设计.md` 第四节）。
//!
//! 终端回问颜色的话也从这里进来（`theme/answer.rs`）：`term` 照 crossterm 的认法把回话读成一串按键，这里认出来换成
//! 颜色交出去，不漏给输入框。认到半截时不死等：停 [`HOLD`] 还没下文的，攒着的照按键交出去（人按的 Alt+`]`）。
//!
//! 能停下（[`Reader::pause`]）：让出终端给外部编辑器时，这条线程不再读终端，编辑器退出了再接着读（[`Reader::resume`]）。
//! Miyu 终端用 crossterm 的 `EventStream` 加 tokio 的 `select!` 敲门；那一套每次等事件另起一条线程（空闲时多一条），这里
//! 换成线程自己在一个能被叫醒的口子上等：`poll(2)` 同时等终端和一对本机套接字，主线程要它停时往套接字里写一个字。终端
//! 窗口变了大小（`SIGWINCH`）也往这对套接字里写（`signal-hook` 的 `pipe`）：`term` 自己的信号口子只在它自己等的时候
//! 看，这里先醒过来，再让 `term` 不等地读，它照旧交出 `Resize`。空闲时这条线程照旧睡着，不定时醒（界面线第二趟
//! 量过）。
//!
//! 全屏界面还把要结束的信号（`SIGTERM`、`SIGHUP`、`SIGINT`，`term/signals.rs`）的那一头交给它一起等（2026-11-27 帮手四十七）：
//! 不另起一条线程等信号，空闲时照旧只睡在这一个 `poll` 上；来了交给主循环 [`Got::Signal`]。
//!
//! 终端的前台被工具起的命令抢走了（2026-11-27 帮手五十五，`term/front.rs`）：读以前 `term` 先看一眼、拿回来；另外等子进程结束
//! （`SIGCHLD`）、被继续（`SIGCONT`）的两头，醒了看前台还是不是我们，拿回来的整屏重画。拿不回来的先不等终端（不然终端一直
//! 有字可读、读不了，空转），等下一次醒。

use lm2_core::mpsc;
use std::io::{self, Read, Write};

use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::term::event::{self, Event};

use crate::term::front::{self, Doors, Front};
use crate::term::signals::Quit;
use crate::theme::{Catch, Caught, Rgb, Which};
use crate::unbracketed::Bursts;

mod waiting;
use waiting::{Woke, hung, hung_up, wait};

/// 这条线程的栈。它只做读和送，用不着默认的 2 MB。
const STACK: usize = 64 * 1024;

/// 认回话认到半截，最多等下一个字多久：终端的回话一口气到，人按的 Alt+`]` 后面不会跟着这一串。
const HOLD: Duration = Duration::from_millis(50);

/// 问键盘协议以前最多等主线程说「可以了」多久。
const GO_WAIT: Duration = Duration::from_secs(1);

/// 读到的。
pub enum Got {
    /// 终端的事件；读不了终端的是错误。
    Event(io::Result<Event>),
    /// 终端回了它的一个颜色。
    Color(Which, Rgb),
    /// 终端答过问颜色的话了，接着要问它认不认 kitty 键盘协议（[`Ask`]）：主线程停笔以后才问。
    Keyboard(Ask),
    /// 收到了要结束的信号（编号）：起线程时给了 [`Quit`] 的才有。
    Signal(i32),
}

/// 问终端认不认 kitty 键盘协议（同 miyu-tui `main.rs` 的 `enter`：认得的打开，Shift+Enter 才分得出来）。问句由 `term` 直接
/// 写进标准输出，不经主线程的屏幕：主线程收到它先 [`Ask::answer`]（期间不写终端），读按键的线程问完交回结果。
/// 启动不等它：问颜色的回话到了才问，那时第一帧早画完了；不回颜色的终端（量尺、伪终端测试）不问，一直不开。
pub struct Ask {
    go: mpsc::Sender<()>,
    answered: mpsc::Receiver<bool>,
}

impl Ask {
    /// 叫读按键的线程问，等它问完：交回终端认不认。线程不在了的交回假。终端答了颜色却不答 DA1 的，`term` 最多等两秒。
    pub fn answer(self) -> bool {
        self.go.send(()).is_ok() && self.answered.recv().unwrap_or(false)
    }
}

/// 问认不认 kitty 键盘协议：先交给主线程 [`Got::Keyboard`]，等它说可以了再问（期间它不写终端），问完交回去。主循环不收了的不问。
fn ask_keyboard(send: &impl Fn(Got) -> bool) -> bool {
    let (go, wait) = mpsc::channel();
    let (tell, answered) = mpsc::channel();
    if !send(Got::Keyboard(Ask { go, answered })) {
        return false;
    }
    // 主线程这时正在叫它停（让出终端给编辑器、挂起）的，等不来「可以了」：等一会儿就不问了，免得两头互等。
    if wait.recv_timeout(GO_WAIT).is_ok() {
        let supported = crate::term::terminal::supports_keyboard_enhancement().unwrap_or(false);
        tell.send(supported).unwrap_or_default();
    }
    true
}

/// 主线程叫它做的。
enum Control {
    /// 停下：停好了（不再读终端）回一声。
    Pause(mpsc::Sender<()>),
    /// 接着读。
    Resume,
    /// 有计划地退出了：不再读，当看门的（退出码）。
    Watch(i32),
    /// 不读终端（终端让给了设置页的子进程，`terminal::embed`），信号照看：静下来了回一声。
    Mute(mpsc::Sender<()>),
    /// 接着读终端（子进程退出了）。
    Unmute,
}

/// 测试的口子：设了的，主线程敲门一律敲不响（[`spawn`]）。
const KNOCK_LOST: &str = "LITEMIYU_TEST_KNOCK_LOST";

/// 拿着读按键的线程：叫它停下、接着读。
pub struct Reader {
    control: mpsc::Sender<Control>,
    /// 敲门的一头：往里写一个字，等在 `poll` 上的线程醒过来看 `control`。
    knock: UnixStream,
}

impl Reader {
    /// 停下：等线程不再读终端了才回（让出终端以前调）。线程已经不在了的当场回。
    ///
    /// # Errors
    ///
    /// 敲门敲不响（[`Reader::ask`]）：没停，线程照旧读终端。
    pub fn pause(&self) -> io::Result<()> {
        self.ask(Control::Pause, b"p", Control::Resume)
    }

    /// 不读终端、信号照看（CF-1：终端让给设置页的子进程时，主循环照常收引擎的消息，`terminal::embed`）：等线程不再读终端了
    /// 才回。这时到的 `SIGINT` 是子进程里开的外部编辑器那头按的 `Ctrl+C`（发给整个进程组），不算（同 [`Reader::pause`]）。
    ///
    /// # Errors
    ///
    /// 敲门敲不响（[`Reader::ask`]）：没静下来，线程照旧读终端。
    pub fn mute(&self) -> io::Result<()> {
        self.ask(Control::Mute, b"m", Control::Unmute)
    }

    /// 交给线程一个要回话的命令、敲门、等它回（[`Reader::pause`]、[`Reader::mute`]）。线程已经不在了的当场回。
    ///
    /// 敲门写不进的（RD-1，2026-12-08）不等：线程睡在 `poll` 上，门不响它不会去看命令，原来没有期限地等，对话就一直停住（内存很紧时
    /// 发一个字节也可能 `ENOBUFS`、`ENOMEM`；排函数录只读数据时 `EFAULT`）。命令已经排进去了：跟着补一个撤销的（`undo`），线程
    /// 下次醒来（按键、信号，[`run`] 每次醒来都看命令）两个一起办，等于没办。交回敲门的错误，调的一方照「没停」办。
    fn ask(
        &self,
        order: fn(mpsc::Sender<()>) -> Control,
        byte: &[u8],
        undo: Control,
    ) -> io::Result<()> {
        let (done, wait) = mpsc::channel();
        if self.control.send(order(done)).is_err() {
            return Ok(());
        }
        if let Err(error) = (&self.knock).write_all(byte) {
            self.control.send(undo).unwrap_or_default();
            return Err(error);
        }
        wait.recv().unwrap_or_default();
        Ok(())
    }

    /// 接着读终端（[`Reader::mute`] 以后，子进程退出了）。
    pub fn unmute(&self) {
        if self.control.send(Control::Unmute).is_ok() {
            (&self.knock).write_all(b"u").unwrap_or_default();
        }
    }

    /// 接着读（收回终端以后调）。
    pub fn resume(&self) {
        self.control.send(Control::Resume).unwrap_or_default();
    }

    /// 有计划地退出（按键、`/quit`、终端那头断了，`run.rs`）：叫这条线程不再读按键，当看门的，到总期限加一点余量进程还在的以
    /// `status` 直接退（`term/signals.rs` 的 `Quit::stand_watch_with`）。不另起线程：内存紧的时候起一条线程要等好几秒（2026-11-27
    /// 量到按键退出 6～8 秒），这条线程闲着睡在 `poll` 上，叫醒它便宜。不等它回。起线程时没给信号那一套的什么都不做。交回叫到了
    /// 没有（线程已经不在了的，比如终端挂断了，是假）。
    pub fn watch(&self, status: i32) -> bool {
        let sent = self.control.send(Control::Watch(status)).is_ok();
        if sent {
            (&self.knock).write_all(b"w").unwrap_or_default();
        }
        sent
    }
}

/// 起读按键的线程：读到一个交给 `send`。`send` 交回假的（主循环那一头不收了），或者终端读不了了，线程自己结束。
///
/// # Errors
///
/// 系统不让起线程、开不了本机套接字、登记不了 `SIGWINCH`。
///
/// 给了 `quit` 的，信号那一头也在这里等（[`Got::Signal`]）。
pub fn spawn(
    send: impl Fn(Got) -> bool + Send + 'static,
    quit: Option<Arc<Quit>>,
) -> io::Result<Reader> {
    let (knock, door) = UnixStream::pair()?;
    door.set_nonblocking(true)?;
    signal_hook::low_level::pipe::register(signal_hook::consts::SIGWINCH, knock.try_clone()?)?;
    // 测试的口子（RD-1）：主线程敲门的那一头换成另一对里对面已经关掉的一头，敲门一律写不进（`EPIPE`），演内存很紧时发不出去
    // （`ENOBUFS`、`ENOMEM`）。`SIGWINCH` 照旧敲真的门。
    let knock = if std::env::var_os(KNOCK_LOST).is_some() {
        UnixStream::pair()?.0
    } else {
        knock
    };
    let doors = Doors::install()?;
    let (control, orders) = mpsc::channel();
    thread::Builder::new()
        .name("keys".into())
        .stack_size(STACK)
        .spawn(move || run(&send, (&door, &doors), &orders, quit.as_deref()))?;
    Ok(Reader { control, knock })
}

/// 线程的主体：先把 `term` 手里不用等就有的事件都读出来，收成一批交出去（不括起来的粘贴在这里认，`unbracketed.rs`），
/// 再睡在终端、门和信号那一头上等。
fn run(
    send: &impl Fn(Got) -> bool,
    (door, doors): (&UnixStream, &Doors),
    orders: &mpsc::Receiver<Control>,
    quit: Option<&Quit>,
) {
    let mut catch = Catch::default();
    let mut bursts = Bursts::default();
    let mut asked = false;
    // 问颜色那一轮跟着的 DA1 交过几次（[`event::attributes_ended`]）。
    let mut ends = 0;
    // 前台被抢了、拿不回来：先不等终端（`term/front.rs`）。
    let mut lost = false;
    // 终端让给了设置页的子进程（[`Reader::mute`]）：不读终端，只等门和信号。
    let mut muted = false;
    let pass = |events: Vec<Event>| events.into_iter().all(|e| send(Got::Event(Ok(e))));
    loop {
        // 不用等就读得到的：收成一批。
        let mut burst = Vec::new();
        loop {
            // 终端挂断了（窗口关了）：不交给 `term`（见 [`hung`]），照读不了报。
            if hung() {
                // 窗口关了：内核同时发 `SIGHUP`，已经到了的照信号报（退出码照它）；这一批读到的、留着认粘贴的先交出去。
                if let Some(quit) = quit
                    && let Some(signal) = quit.noticed()
                {
                    let mut before = bursts.end(std::mem::take(&mut burst), Instant::now());
                    before.extend(bursts.release());
                    before.extend(catch.flush());
                    if pass(before) {
                        send(Got::Signal(signal));
                    }
                    quit.stand_watch(signal);
                    return;
                }
                return fail(send, &pass, &mut catch, &mut bursts, burst, hung_up());
            }
            if lost || muted {
                break;
            }
            match event::poll(Duration::ZERO) {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) if front::is_taken(&error) => {
                    lose(&mut lost);
                    break;
                }
                Err(error) => return fail(send, &pass, &mut catch, &mut bursts, burst, error),
            }
            let caught = match event::read() {
                Ok(event) => catch.feed(event),
                Err(error) => return fail(send, &pass, &mut catch, &mut bursts, burst, error),
            };
            let color = match caught {
                Caught::Pass(events) => {
                    burst.extend(events);
                    continue;
                }
                Caught::Hold => continue,
                Caught::Color(which, rgb) => (which, rgb),
            };
            // 终端答了颜色：先把这一批、留着的交出去，再交颜色。
            let mut before = bursts.end(std::mem::take(&mut burst), Instant::now());
            before.extend(bursts.release());
            let alive = pass(before)
                && match color {
                    // 底色是问句的最后一句：答到这里，终端是会答话的，接着问键盘协议（只问一次）。
                    (Which::Bg, rgb) if !asked => {
                        asked = true;
                        send(Got::Color(Which::Bg, rgb)) && ask_keyboard(send)
                    }
                    (which, rgb) => send(Got::Color(which, rgb)),
                };
            if !alive {
                return;
            }
        }
        if !pass(bursts.end(burst, Instant::now())) {
            return;
        }
        // 问颜色那一轮最后的 DA1 到了（`term/parse.rs` 只记一笔）：答了的颜色排在它前面，上面已经交过；交一句「答完了」，没答颜色的
        // 终端主线程照它换成 Tokyo Night（`theme/mod.rs` 的 `answered`，TH-1）。
        let ended = event::attributes_ended();
        if ended > ends {
            ends = ended;
            if !send(Got::Color(Which::End, (0, 0, 0))) {
                return;
            }
        }
        // 认到半截的、留着认粘贴的、末尾单独一个 `ESC` 等下文的（KS-1，`term/parse.rs`）只等一会儿；别的一直睡着等。
        let held = [bursts.until(), event::esc_due()]
            .into_iter()
            .flatten()
            .min()
            .map(|until| until.saturating_duration_since(Instant::now()));
        let limit = match (catch.holding().then_some(HOLD), held) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let woke = match wait((door, doors, lost || muted), quit, limit) {
            Ok(woke) => woke,
            Err(error) => return fail(send, &pass, &mut catch, &mut bursts, Vec::new(), error),
        };
        // 不只门响了才看命令（RD-1）：敲门写不进时命令照样排着（[`Reader::ask`]），醒来就办，人按一下键就恢复。
        if !matches!(woke, Woke::Door) && !obey(None, orders, quit, &mut muted) {
            return;
        }
        // 到点的是留着认粘贴的那一批：交出去；没有留着的，是认到半截的回话等到了点。留着的还没到点（醒早了）：接着等。
        let alive = match woke {
            Woke::Timeout => match bursts.until() {
                Some(until) if Instant::now() >= until => pass(bursts.release()),
                Some(_) => true,
                // 等的是末尾单独的 `ESC`：回到上面读，到点的交成 `Esc`（`term/source.rs`）。
                None if event::esc_due().is_some() => true,
                None => pass(catch.flush()),
            },
            // 要停下（让出终端）、换了窗口大小：留着的先交出去。
            Woke::Door => pass(bursts.release()) && obey(Some(door), orders, quit, &mut muted),
            Woke::Terminal => true,
            // 子进程结束了、被继续了：看前台（`term/front.rs`）。
            // 终端在子进程手里（[`Reader::mute`]）：前台、模式归它管，这里不看（看了会写回备用屏、清屏，盖掉它画的）。
            Woke::Child | Woke::Cont if muted => own_exit_forgotten(doors, true),
            Woke::Child => recheck(send, &mut lost, false) && own_exit_forgotten(doors, lost),
            Woke::Cont => recheck(send, &mut lost, true) && own_exit_forgotten(doors, lost),
            // 收到了要结束的信号：留着的先交出去，再交给主循环；这条线程接着当看门的（不再读按键，正在退出）。
            Woke::Signal => {
                // 终端在子进程手里时到的 `SIGINT` 不算（[`Reader::mute`]）。
                let noticed = quit.and_then(|quit| match muted {
                    true => quit.noticed_while_editing(),
                    false => quit.noticed(),
                });
                if let Some(quit) = quit
                    && let Some(signal) = noticed
                {
                    let mut before = bursts.release();
                    before.extend(catch.flush());
                    if pass(before) {
                        send(Got::Signal(signal));
                    }
                    quit.stand_watch(signal);
                    return;
                }
                true
            }
        };
        if !alive {
            return;
        }
    }
}

/// 子进程结束了（`cont` 是假）、被继续了（真）以后看前台（`term/front.rs`）：被抢了的拿回来；拿回来了、原来拿不回来现在又是我们
/// 的、被继续了（`fg` 回来，外面的 shell 可能在屏幕上写过字）的，终端模式重新设好，交给主循环一个窗口大小的事件整屏重画。
/// 交回主循环还收不收。
fn recheck(send: &impl Fn(Got) -> bool, lost: &mut bool, cont: bool) -> bool {
    let redraw = match front::look() {
        Front::Stolen if front::take_back() => {
            *lost = false;
            true
        }
        Front::Stolen => {
            lose(lost);
            false
        }
        Front::Ours => std::mem::take(lost) || cont,
        Front::Away => false,
    };
    if !redraw {
        return true;
    }
    crate::terminal::regained();
    match crate::term::terminal::size() {
        Ok((columns, rows)) => send(Got::Event(Ok(Event::Resize(columns, rows)))),
        Err(_) => true,
    }
}

/// 看过前台还是拿不回来：拿前台的帮手自己退出时到的 `SIGCHLD`（[`recheck`] 里起的那一个）读掉，不再拿它叫醒自己去重看
/// （2026-11-28 帮手八十二；退避本身在 `term/front.rs` 的 `Tries`）。交回真（主循环接着收）。
fn own_exit_forgotten(doors: &Doors, lost: bool) -> bool {
    if lost {
        let mut drained = [0u8; 64];
        while matches!((&doors.child).read(&mut drained), Ok(n) if n > 0) {}
    }
    true
}

/// 前台被抢了、拿不回来：记下，头一回在屏幕上留一句说明（`terminal.rs` 的 `cannot_take_back`）。
fn lose(lost: &mut bool) {
    if !std::mem::replace(lost, true) {
        crate::terminal::cannot_take_back();
    }
}

/// 读不了了：攒着的、留着的、这一批读到的先交出去，再报错；主循环不收了的就不报。
fn fail(
    send: &impl Fn(Got) -> bool,
    pass: &impl Fn(Vec<Event>) -> bool,
    catch: &mut Catch,
    bursts: &mut Bursts,
    burst: Vec<Event>,
    error: io::Error,
) {
    let mut events = bursts.end(burst, Instant::now());
    events.extend(bursts.release());
    events.extend(catch.flush());
    if pass(events) {
        send(Got::Event(Err(error)));
    }
}

/// 有人敲门（`door` 是门，醒来不是因为门响的给 `None`、不读门）：门里的字读干净，看主线程有没有话。要停的：回一声，等到「接着读」（或者主线程不在了）再回。交回还接不接着跑。
///
/// 停着的时候（让出终端给编辑器）到的 `SIGINT` 是编辑器那头按的 `Ctrl+C`（发给整个进程组）：接着读以前扔掉（[`Quit::forget_interrupt`]）。
fn obey(
    door: Option<&UnixStream>,
    orders: &mpsc::Receiver<Control>,
    quit: Option<&Quit>,
    muted: &mut bool,
) -> bool {
    if let Some(mut door) = door {
        let mut drained = [0u8; 64];
        while matches!(door.read(&mut drained), Ok(n) if n > 0) {}
    }
    while let Ok(order) = orders.try_recv() {
        let done = match order {
            Control::Pause(done) => done,
            Control::Resume => continue,
            Control::Mute(done) => {
                *muted = true;
                done.send(()).unwrap_or_default();
                continue;
            }
            Control::Unmute => {
                *muted = false;
                if let Some(quit) = quit {
                    quit.forget_interrupt();
                }
                continue;
            }
            Control::Watch(status) => {
                if let Some(quit) = quit {
                    quit.stand_watch_with(status);
                }
                continue;
            }
        };
        done.send(()).unwrap_or_default();
        loop {
            match orders.recv() {
                Ok(Control::Resume) => {
                    if let Some(quit) = quit {
                        quit.forget_interrupt();
                    }
                    break;
                }
                Ok(Control::Pause(done) | Control::Mute(done)) => if done.send(()).is_err() {},
                Ok(Control::Unmute) => {}
                // 停着的时候不当看门的（让出终端给编辑器时不会退出）。
                Ok(Control::Watch(_)) => {}
                Err(_) => return false,
            }
        }
    }
    true
}
