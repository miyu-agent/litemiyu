//! 主循环（旧程序 `main.rs` 的 `run`、`frame`）：命令行在 `crates/lm2/src/cli`，读完参数交 [`Start`] 进来。
//!
//! 搬的时候去掉的（阶段 3 的外围）：`--preset`/`--bare`。shell 集成请来的引导（`Start::setup`）、和 herdr 报状态（`herdr.rs`，
//! P16）、`--rescue` 备应急模式（`rescue.rs`，P14）阶段 3 接上。

use lm2_core::mpsc::{self, RecvTimeoutError};
use std::io;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::app::App;
use crate::config::Config;
use crate::incoming::{Incoming, dispatch};
use crate::moves::Moves;
use crate::screen::Screen;
use crate::term::signals::{self, Quit};
use crate::terminal::Fullscreen;
mod inside;
mod paint;

use paint::{fast, frame};

use crate::{core, herdr, input, pacing, pixel_mouse, pointer, reader, settings, terminal, theme};

/// 命令行交给全屏界面的。
#[derive(Debug, Default)]
pub struct Start {
    /// `litemiyu config`：直接进配置界面，主菜单按 `Esc` 程序就退出。
    pub config: bool,
    /// `-s <编号>`、`-c`：直接打开的旧会话（命令行查过在、没被别的窗口开着）。
    pub open: Option<String>,
    /// 只走配置引导（`litemiyu shellhook setup`，shell 集成在还没配供应商、人按了 `Enter` 时起的）：走完了、中途退出了都
    /// 退出程序（回到 shell）。
    pub setup: bool,
    /// `--rescue`（阶段 3 的 P14）：命令行给的地址、模型、接口种类。不是应急模式的没有。
    pub rescue: Option<lm2_core::rescue::Args>,
    /// `--preset <名字>`、`--bare`（阶段 3 P7）：第一个新会话用的预设（命令行查过名字）。
    pub preset: Option<String>,
    /// 开头「shell 集成」那一步要的两件（命令行那一边给，`settings/opening/shell.rs`）；没有的不出现这一步。
    pub shell: Option<settings::opening::shell::ShellStep>,
}

/// 主循环：画一帧，等事件；一次把攒着的都处理完再画，空闲时不重画。
///
/// 终端的事件在读按键的线程里读，会话那一侧的消息在它自己的线程里出，都送进同一个通道，主循环只等这一个口子。
///
/// # Errors
///
/// 进不了全屏、写不了终端、字表读不懂。
pub fn run(start: Start) -> io::Result<ExitCode> {
    // 配置先读：读不懂就别进全屏，错误照原样打在终端里。界面语言照系统语言（Miyu 蓝图「界面语言」）。
    let table = crate::language::LanguageTable::builtin().map_err(io::Error::other)?;
    // `ui.language` 手动选了的照它（只读 `config.toml` 的这一项，`settings/startup.rs`）。
    let startup = settings::startup::read(&table, |name| std::env::var(name).ok());
    let mut config = Config::load(&startup.language, startup.auto).map_err(io::Error::other)?;
    // 终端自己的几项（按键模式、时间线、明暗、铺底色……，`settings/prefs.rs`）：配置里写了的换上。
    settings::prefs::apply(&mut config, |key| startup.tui(key));
    // `--rescue`（阶段 3 的 P14）：备不好应急模式的说清缺什么就退出，不进全屏。
    let rescue = match &start.rescue {
        Some(args) => match crate::rescue::start(&config, args) {
            Ok(started) => Some(started),
            Err(code) => return Ok(code),
        },
        None => None,
    };
    // 颜色：照环境变量定色深，第一帧照上次记下的终端颜色画（没有就照 16 色那一套）；进了全屏再问终端，不等它回。应急模式
    // 不读也不记（`app/colors.rs`）。
    let recorded = match rescue {
        Some(_) => None,
        None => theme::record::path()
            .as_deref()
            .and_then(theme::record::read),
    };
    theme::start(
        theme::Depth::detect(|name| std::env::var(name).ok()),
        recorded,
    );
    // 要结束的信号（2026-11-27 帮手四十七）：进全屏以前装上，读按键的线程一起等。装不上的照系统默认的办（当场结束，终端
    // 不还原），同这一步以前。
    // 要进配置界面、开头的先开好：开不了、开头碰上读不懂的配置的说清为什么、以非零退出，不进全屏（清单己 3，`app/settings.rs`）。
    // 配置界面的那一份（`settings::Settings`，十几 kB）放在堆上、在不内联的函数里开（[`open_at_start`]）：放在这个函数的栈帧里的话，
    // 平常起来不进配置界面也要把整块栈探一遍、留在内存里（2026-11-30 帮手六十七量到空闲时主线程的栈 48～52 kB，这个函数的栈帧
    // 35 kB，红线第 1 条超的 12 kB 就在这里）。
    // 对话进程里不开（CF-1，`embed.rs`）：第一次运行的开头也在子进程里走（下面 `open_config`）；这里开的只有 `litemiyu config`（单独
    // 起来的、对话里起的子进程）和 shell 集成请来的引导。
    let inside = start
        .config
        .then(|| crate::embed::child(|name| std::env::var(name).ok()))
        .flatten();
    // 设置页的子进程不问终端：对话进程那头终端不答颜色的，照样用 Tokyo Night（TH-1）。
    if inside.as_ref().is_some_and(|i| i.quiet) {
        theme::hush();
    }
    let settings = (rescue.is_none() && (start.config || start.setup))
        .then(|| inside::open_at_start(config.language.code(), start.config && inside.is_none()));
    if let Some(opened) = &settings {
        let opening = inside
            .as_ref()
            .map_or(!start.config, |i| i.page == crate::embed::Page::Opening);
        if let Some(said) =
            crate::app::settings_blocked(opened, config.language.code(), (true, opening))
        {
            if let Some(inside) = &inside {
                return Ok(inside::blocked_inside(inside, said));
            }
            eprintln!("litemiyu: {said}");
            return Ok(ExitCode::from(1));
        }
    }
    let quit = install();
    // 对话里起的子进程（CF-1）接过对话进程的全屏，一个字节都不写、不问颜色（颜色照对话进程记下的那一份）。
    let fullscreen = match &inside {
        Some(i) => Fullscreen::adopt(i.parent, i.keyboard, i.tty.as_deref())?,
        None => Fullscreen::enter()?,
    };
    if inside.is_none() {
        theme::ask()?;
    }
    let (width, height) = crate::term::terminal::size()?;
    let mut screen = Screen::new(io::stdout(), width, height);
    let (sender, incoming) = mpsc::channel();
    let to_main = sender.clone();
    let wake = sender.clone();
    // 读终端的那一份先登记 `SIGWINCH`，排在读按键的线程那一对前面（`term/source.rs` 的 `prepare`：不然换窗口大小偶尔看不见）。
    crate::term::event::prepare()?;
    let keys = reader::spawn(
        move |got| {
            let message = match got {
                reader::Got::Event(event) => Incoming::Terminal(event),
                reader::Got::Color(which, rgb) => Incoming::Color(which, rgb),
                reader::Got::Keyboard(ask) => Incoming::Keyboard(ask),
                reader::Got::Signal(signal) => Incoming::Signal(signal),
            };
            to_main.send(message).is_ok()
        },
        // 测试的口子（`LITEMIYU_TEST_SIGNALS_UNSEEN`）：读按键的线程不等信号，演内存饿到极点、程序自己的线程都排不上（头一次
        // 信号没人看到），只给 `quit_signals.rs` 查第二次信号由内核办。
        quit.clone()
            .filter(|_| std::env::var_os("LITEMIYU_TEST_SIGNALS_UNSEEN").is_none()),
    )?;
    // 一段段的字并进通道里还没收走的那一条（审计 L-2：终端不读时原来一段一条地排）。
    let mut core = core::Core::new(move |update| {
        sender
            .send_merging(Incoming::Core(update), crate::incoming::merge)
            .is_ok()
    });
    // 晚到的「文件在不在」改了什么：经这个口子叫醒主循环（`local/probe.rs`）。
    crate::local::wake_with(core.waker());
    core.language(config.language.code());
    core.first_preset(start.preset.clone());
    let mut app = App::new(config, core);
    // 问过了颜色的，终端的配色变了时再问（`app/recolor.rs`）。
    if inside.is_none() {
        app.colors_asked();
    }
    // 一格几个像素：拖滚动条按像素报鼠标时换回格子用（`pixel_mouse.rs`）。
    app.screen.pixel.cell = pixel_mouse::cell();
    // 输入历史记在状态目录（`docs/00-设计.md` 第六节）；只记下路径，翻历史时才读。应急模式不记，只在这一次里翻得到。
    let history = match rescue {
        Some(_) => None,
        None => lm2_core::setup::Paths::from_env()
            .ok()
            .map(|paths| paths.state.join("history.jsonl")),
    };
    app.typing.input.keep_history(input::Saved::at(history));
    // 还没开会话时底栏写默认的聊天模型：照上面已经读进来的 `config.toml`（`settings/startup.rs`）。应急模式照它备好的那一个。
    if rescue.is_none() {
        app.link.default_effort.clone_from(&startup.effort);
        app.chat_configured(startup.chat.clone());
        app.link.default_preset.clone_from(&startup.preset);
    }
    if start.preset.is_some() {
        app.link.next_preset.clone_from(&start.preset);
        if start.preset.as_deref() == Some(crate::compat::presets::BARE) {
            app.talk.loops = Some(false);
        }
    }
    if let Some(started) = rescue {
        // 应急模式不进配置界面、不走开头：配置要写盘；没配置也照环境变量给的说话。
        let crate::rescue::Started { prepared, words } = started;
        app.enter_rescue(words, prepared.unreadable.as_deref(), prepared.keyless);
        app.chat_configured(prepared.chat);
    } else if let Some(opened) = settings {
        inside::hand_over(&mut app, opened, &start, inside);
    } else if startup.opening && !start.setup {
        // 第一次运行（没有配置，或者上次的开头没走完）：开头在子进程里走（CF-1），走完了照盘上的配置进对话。
        app.open_config(crate::embed::Page::Opening);
        app.opening_shell = start.shell;
    }
    // `litemiyu -s <编号>`、`-c`：直接打开那个旧会话，同会话列表里点它。
    if let Some(id) = start.open {
        app.open_session(id);
    }
    let mut pointer = pointer::Pointer::default();
    // 在 herdr 的窗格里（`herdr.rs`）：状态、恢复命令报给它。不在的是 `None`，下面什么都不做。
    // 对话里起的子进程不报（会把窗格报成空闲、退出时退还窗格，CF-1）。
    let mut herdr = match app.embedded {
        Some(_) => None,
        None => herdr::Herdr::detect(
            |name| std::env::var(name).ok(),
            || std::env::args_os().next()?.into_string().ok(),
        ),
    };
    let left = turn(
        (&mut screen, &mut app, &mut pointer),
        &mut herdr,
        (&keys, quit.as_deref()),
        (&incoming, &wake),
    );
    let code = leave(
        (&mut screen, &mut app, &mut pointer),
        (&keys, &mut herdr),
        quit.as_deref(),
        left.as_ref().ok(),
    );
    // 退出不放内存（内存紧时放一遍要把换出去的页一页页读回来）：界面、屏幕、读按键的那一份都不析构，进程退出时一起还给系统。
    // 终端已经还原过了，`Fullscreen` 的析构也不用再做。
    std::mem::forget(app);
    std::mem::forget(screen);
    std::mem::forget(keys);
    std::mem::forget(fullscreen);
    left.map(|_| code)
}

/// 主循环退出的原因。
enum Left {
    /// 人退出的（`Ctrl+D`、`/quit`……）。
    Quit,
    /// 收消息的通道断了（读按键的、引擎的都不在了）。
    Gone,
    /// 收到了要结束的信号：编号、收到的时刻（总期限从这一刻算）。
    Signal(i32, Instant),
}

/// 装要结束的信号（`term/signals.rs`）：读按键的线程看到了才上膛（让出终端给编辑器时那头按的 `Ctrl+C` 发给整个进程组，接着读
/// 以前扔掉，不算）。看门的线程到点以前先还原终端。
fn install() -> Option<Arc<Quit>> {
    use signals::{SIGHUP, SIGINT, SIGTERM};
    // 第二次 `SIGTERM`、`SIGHUP` 照系统默认的动作结束（处理函数里办，不靠线程被调度，2026-11-28 帮手四十九）；登记不上的照旧
    // 由看门的线程办。
    let quit = signals::install_with(
        &[SIGTERM, SIGHUP, SIGINT],
        &[SIGTERM, SIGHUP],
        signals::conventional,
        crate::terminal::leave_last,
    )
    .ok()?;
    Some(Arc::new(quit))
}

/// 退出（2026-11-27 帮手四十七：先还原终端，再在总期限里收尾，到点照退），交回退出码。先后照便宜的在前：
/// 1. 上膛（从这以后再来一个信号直接退），叫读按键的线程看门（到总期限加一点余量还没退完的，它替主线程直接退；收到信号的，
///    它已经在看门了；它不在了的另起一条）；
/// 2. 有计划的退出（按键、`/quit`、终端读到结尾）先画一帧「正在退出」（同旧程序的毛病二，`opening.rs` 的测试查它），收到信号的、
///    出了错的不画；
/// 3. 还原终端（[`crate::terminal::leave_now`]，写不进去的不等）：人马上拿回一个能用的终端；
/// 4. 人退出的向 herdr 退还窗格（交给它的线程，不等）；
/// 5. 关掉配置界面（没存的照常交给写配置的线程）、等还没写完的配置、叫引擎收尾（它先叫停各个会话、再整组杀掉子进程、
///    再等会话把日志落盘、写 `meta.json`，`core/engine.rs`），都等到总期限为止；
/// 6. 删掉这个界面暂存的贴进来的图片（原来在界面析构时删，现在界面不析构）。
///
/// 期限从决定退出的那一刻算：收到信号的从主循环收到它的那一刻，别的从现在（看门的线程从读按键的线程看到信号的那一刻算）。
/// 到点没收完的不等：日志里已经写下的行都完整（每一行一次 `write`），后台命令、MCP 服务挂在看门的进程上，进程一没它们跟着没。
fn leave(
    (screen, app, pointer): (&mut Screen<io::Stdout>, &mut App, &mut pointer::Pointer),
    (keys, herdr): (&reader::Reader, &mut Option<herdr::Herdr>),
    quit: Option<&Quit>,
    left: Option<&Left>,
) -> ExitCode {
    let (from, code) = match left {
        Some(Left::Signal(signal, at)) => (
            *at,
            u8::try_from(signals::conventional(*signal)).unwrap_or(1),
        ),
        Some(_) => (Instant::now(), 0),
        // 出了错的（终端读不了、写不进）：`main.rs` 照错误以 1 退出。
        None => (Instant::now(), 1),
    };
    // 开着设置页的子进程（CF-1）：先叫它结束（它只写不画字的三句），再还原终端。
    if let Some(running) = app.embedding.take() {
        running.stop(Instant::now() + signals::quit_by());
    }
    let planned = matches!(left, Some(Left::Quit | Left::Gone));
    // 对话里起的子进程正常关上（CF-1）：等配置写完再退（D3），不叫看门的到点替它退。
    let inside = planned && app.embedded.is_some();
    if let Some(quit) = quit {
        quit.arm();
        if !inside && !keys.watch(i32::from(code)) {
            quit.watch(i32::from(code));
        }
    }
    // 对话里起的子进程不画「正在退出」那一帧（会露出它自己的空对话页）。
    if planned && !inside {
        app.closing();
        // 画不出来的不管：马上就要离开全屏。
        drop(frame(screen, app, pointer));
    }
    crate::terminal::leave_now();
    if !planned {
        app.closing();
    }
    // 人退出的才向 herdr 退还窗格；读终端的那一头断了（终端被挂断）、被信号结束的不退还，herdr 重启时照恢复命令接回来。
    if matches!(left, Some(Left::Quit))
        && let Some(herdr) = herdr.as_mut()
    {
        herdr.release();
    }
    let until = from
        + if inside {
            inside::WRITES
        } else {
            signals::quit_by()
        };
    if app.writes.is_some() && app.finish_writes(until) && inside {
        inside::writes_late(app);
    }
    // 等配置写完时排着的话（`core::Core::hold`）：退出前照先后交给引擎（改前它们早就交过去了）。
    app.send_before_exit();
    app.link.core.finish(until);
    drop(app.typing.staging.take());
    // 开头开不了（子进程交回的原话，CF-1）：终端还原了以后打出来。
    if let Some(said) = app.blocked.take() {
        eprintln!("litemiyu: {said}");
        return ExitCode::from(1);
    }
    match app.inside_leave() {
        Some(agreed) if code == 0 => ExitCode::from(agreed),
        _ => ExitCode::from(code),
    }
}

/// 主循环：画一帧，等事件；一次把攒着的都处理完再画，空闲时不重画。交回为什么退出；进不了全屏、写不了终端、终端读不了了的
/// 是错误（照样先收尾再报）。
fn turn(
    (screen, app, pointer): (&mut Screen<io::Stdout>, &mut App, &mut pointer::Pointer),
    herdr: &mut Option<herdr::Herdr>,
    (keys, quit): (&reader::Reader, Option<&Quit>),
    (incoming, wake): (&mpsc::Receiver<Incoming>, &mpsc::Sender<Incoming>),
) -> io::Result<Left> {
    // 上一帧以后有没有屏幕上会变的（[`App::quiet`] 的消息不算），上一帧画完时要在什么时候再画（转圈、用时跳秒这类节拍），
    // 那时要醒来的是不是只有转圈、跳秒这两种节拍（`ui/live.rs` 的快路径）。
    let mut dirty = true;
    let mut due: Option<Instant> = None;
    let mut ticks_only = false;
    let mut drawn_at = Instant::now();
    while !app.quit {
        if let Some(herdr) = herdr.as_mut()
            && let Some((state, session)) = app.herdr_now()
        {
            herdr.sync(state, session);
        }
        // `/jump` 跳到放掉的段里的一句，上一帧跳过去了：等的时候攒着的键接着办，办完画这一帧（`app/jump.rs`）。
        let held = app.held_events();
        app.release_held();
        dirty |= app.held_events() != held;
        // 开好的旧会话还在收补发：不画，屏幕上照旧是上一帧，补完了当场画（`app/sessions.rs` 的 `Opening`）。
        // 上一帧以后来的都是屏幕上不会变的（没人看着的子代理在出字这类，`app/quiet.rs`）、节拍也还没到：不画（帮手三十四）。
        // 要开设置页的（CF-1）：画下一帧以前让出终端起子进程；开着时终端在它手里，不画（引擎的消息照收）。
        inside::begin(app, keys, wake);
        let away = app.embedding.is_some();
        let drew = (dirty || due.is_some_and(|d| d <= Instant::now())) && !app.holding() && !away;
        if drew {
            // 上一帧以后什么都没变、到点的只有转圈和跳秒：只改随时间变的那几格（`ui/live.rs`），拿不准的照旧整帧画。
            let quick =
                !dirty && ticks_only && app.deadlines().1.is_none() && fast(screen, app, pointer)?;
            if !quick {
                frame(screen, app, pointer)?;
            }
            dirty = false;
        }
        // 正文只留视口上下几屏（红线 5，`app/window.rs`）：照这一帧的视口放掉、要读回。
        app.keep_window();
        app.send_wanted();
        if drew || dirty || app.holding() {
            drawn_at = Instant::now();
            let (ticks, others) = app.deadlines();
            // 不画的时候（设置页的子进程开着）不为转圈、跳秒醒。
            due = ticks.filter(|_| !away).into_iter().chain(others).min();
            ticks_only = others.is_none();
            // 她正在写字（流式一秒二三十帧）、很快还要画的留着整屏的缓冲；别的时候（闲着、只在转圈、跑工具）放掉：跑工具时
            // 结果那几份大块的缓冲正多，不和它叠在一起抬高运行中的最高点（红线第 8 条，`screen.rs`）。
            let soon = due.is_some_and(|d| d.saturating_duration_since(drawn_at) <= KEEP);
            screen.settle(soon && app.talk.transcript.writing());
        }
        let wait = due.map_or(Duration::from_secs(3600), |d| {
            d.saturating_duration_since(Instant::now())
        });
        let mut next = match incoming.recv_timeout(wait) {
            Ok(message) => Some(message),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(Left::Gone),
        };
        let mut urgent = false;
        // 挨着的几个鼠标移动只办最后一个（`moves.rs`）：一批收完、画以前办掉留着的那个。
        let mut moves = Moves::default();
        while let Some(message) = next {
            if let Incoming::Signal(signal) = message {
                return Ok(Left::Signal(signal, Instant::now()));
            }
            urgent |= message.urgent();
            for message in moves.push(message).into_iter().flatten() {
                let (changed, now) = deliver(app, screen, message)?;
                urgent |= now;
                dirty |= changed;
            }
            next = incoming.try_recv().ok();
        }
        // 离上一帧还不到 `frame_ms`：接着收，到点一起画（Miyu 蓝图「每一帧」：一段段推来的字每段画一帧，一秒上百帧）。
        // 按了键、粘贴的不等这一拍，只再等 `key_burst_ms` 把一串一起到的收齐就画。
        let beat = Duration::from_millis(app.config.layout.frame_ms);
        let burst = Duration::from_millis(app.config.layout.key_burst_ms);
        let mut until = pacing::deadline(drawn_at, beat, Instant::now(), burst, urgent);
        while let Some(left) = until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
        {
            match incoming.recv_timeout(left) {
                Ok(Incoming::Signal(signal)) => {
                    return Ok(Left::Signal(signal, Instant::now()));
                }
                Ok(message) => {
                    for message in moves.push(message).into_iter().flatten() {
                        let key = message.urgent();
                        let (changed, now) = deliver(app, screen, message)?;
                        dirty |= changed;
                        if key || now {
                            until = pacing::deadline(drawn_at, beat, Instant::now(), burst, true)
                                .min(until);
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Ok(Left::Gone),
            }
        }
        if let Some(message) = moves.flush() {
            dirty |= deliver(app, screen, message)?.0;
        }
        app.tick();
        // 终端的配色可能变了（`app/recolor.rs`）：再问一次。设置页的子进程开着时终端归它，不问。
        if app.embedding.is_none() && app.colors_wanted() {
            theme::ask()?;
        }
        // 设置页的子进程退出了（CF-1）：接回终端、整帧重画。
        if inside::back(app, screen, keys)? {
            dirty = true;
        }
        if std::mem::take(&mut app.suspend) {
            dirty = true;
            terminal::suspend()?;
            let (width, height) = crate::term::terminal::size()?;
            screen.resize(width, height);
            app.terminal_back(pixel_mouse::cell());
        }
        // 让出终端给编辑器（`Ctrl+G`、配置界面里改提示词）：读按键的停下，编辑器退出了收回终端、整屏重画。
        if let Some(edit) = app.edit.take() {
            let edited = terminal::edit(keys, &edit.editor, &edit.file, quit);
            let signal = edited.as_ref().ok().and_then(|edited| edited.signal);
            let lost = edited.as_ref().is_ok_and(|edited| edited.lost);
            let (width, height) = crate::term::terminal::size()?;
            screen.resize(width, height);
            app.terminal_back(pixel_mouse::cell());
            app.edited(edit, edited.map(|edited| edited.ran));
            dirty = true;
            // 编辑器抢了前台、拿不回来（`terminal.rs` 的 `edit`）：先整屏画一帧，再叫读按键的接着读，它在最下面一行留的说明不被
            // 这一帧盖掉。
            if lost {
                frame(screen, app, pointer)?;
                dirty = false;
                keys.resume();
            }
            // 编辑器开着时收到了要结束的信号（叫编辑器结束了）：照收到信号退出。
            if let Some(signal) = signal {
                return Ok(Left::Signal(signal, Instant::now()));
            }
        }
    }
    Ok(Left::Quit)
}

/// 办一条收到的：交回屏幕上会不会变（[`App::quiet`] 的不算；办的时候要当场画的也算）、要不要当场画。
fn deliver(
    app: &mut App,
    screen: &mut Screen<io::Stdout>,
    message: Incoming,
) -> io::Result<(bool, bool)> {
    let changed = !app.quiet(&message);
    dispatch(app, screen, message)?;
    let now = std::mem::take(&mut app.screen.draw_now);
    // 终端答的颜色真的换了（`app/colors.rs`）：要重画，照平常的节拍。
    let recolored = app.recolor.take_repaint();
    Ok((changed || now || recolored, now))
}

/// 下一次醒来在这么久以内的，整屏的缓冲留到下一帧（运行状态行的用时一秒一跳）。
const KEEP: Duration = Duration::from_secs(1);
