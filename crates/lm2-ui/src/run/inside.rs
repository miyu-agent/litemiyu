//! 主循环里设置页那一路（CF-1，`embed.rs`）：开头就要进配置界面的开好、交给界面（`litemiyu config`、shell 集成请来的引导、对话里
//! 起的子进程）；对话进程让出终端起子进程、子进程退出了接回来。

use std::io;
use std::process::ExitCode;

use lm2_core::mpsc;

use crate::app::App;
use crate::embed::{Child, Page, Report};
use crate::incoming::Incoming;
use crate::screen::Screen;
use crate::{pixel_mouse, reader, settings, terminal};

/// 开头就要进配置界面的（`litemiyu config`、shell 集成请来的引导、对话里起的子进程）：开好放在堆上。不内联：平常起来不调它，它的
/// 栈帧一次都不碰（放在 `run` 的栈帧里的话，平常起来也要把整块栈探一遍，2026-11-30 帮手六十七）。`quit` 是主菜单按 `Esc` 退出程序。
#[inline(never)]
pub(super) fn open_at_start(language: &str, quit: bool) -> Box<Result<settings::Settings, String>> {
    let leave = match quit {
        true => settings::Outcome::Quit,
        false => settings::Outcome::Back,
    };
    Box::new(settings::Settings::open(language, leave))
}

/// 把开头开好的配置界面交给界面。不内联，理由同 [`open_at_start`]。
#[inline(never)]
pub(super) fn hand_over(
    app: &mut App,
    opened: Box<Result<settings::Settings, String>>,
    start: &super::Start,
    inside: Option<Child>,
) {
    if let Some(inside) = inside {
        return hand_over_inside(app, *opened, start, inside);
    }
    if start.config {
        // `litemiyu config`：直接进配置界面，主菜单按 Esc 退出程序（设计第五节第 13 条）。
        app.settings_opened(*opened);
    } else {
        // shell 集成请来的配置引导（`shellhook/front.rs`）：只走引导，走完了、中途退出了都退出程序（回到 shell）。
        app.opening_opened(*opened);
        app.setup_only = true;
    }
}

/// 对话里起的子进程（CF-1）：照交来的那一页开；回对话（主菜单 `Esc`、开头走完、`/preset` 进来的办完）就是这个进程退出。
#[optimize(size)]
fn hand_over_inside(
    app: &mut App,
    mut opened: Result<settings::Settings, String>,
    start: &super::Start,
    inside: Child,
) {
    let page = inside.page.clone();
    app.embedded = Some(Box::new(crate::app::Inside {
        child: inside,
        report: Report::default(),
    }));
    app.setup_only = true;
    match page {
        Page::Opening => {
            // 开头「shell 集成」那一步要的两件：命令行那一边照常交来（`main.rs`）。
            if let Ok(settings) = &mut opened {
                settings.shell_step = start.shell;
            }
            app.opening_opened(opened);
        }
        Page::Menu => app.settings_opened(opened),
        Page::PresetNew | Page::PresetEdit(_) | Page::PresetView(_) => {
            app.settings_opened(opened);
            if let Some(settings) = &mut app.settings {
                settings.open_preset(match page {
                    Page::PresetEdit(name) => settings::PresetTarget::Edit(name),
                    Page::PresetView(name) => settings::PresetTarget::View(name),
                    _ => settings::PresetTarget::New(None),
                });
            }
        }
    }
}

/// 对话里起的子进程开不了设置页（配置读不懂、找不到家目录）：不进全屏，原话写进回报交给对话进程（它在对话里提示，开头的退出
/// 以后打出来），照约定的退出码退。
#[optimize(size)]
pub(super) fn blocked_inside(inside: &Child, said: String) -> ExitCode {
    let report = Report {
        blocked: Some(said),
        ..Report::default()
    };
    crate::embed::write_report(inside, &report);
    ExitCode::from(crate::embed::CODE_BASE)
}

/// 对话进程：要开设置页的（[`App::open_config`]），让出终端起子进程。读按键的线程不读终端（信号照看），起不来的接着读、提示一句。
/// 子进程退出时等它的线程往 `wake` 里投一条，主循环醒来接回（[`back`]）。
#[optimize(size)]
pub(super) fn begin(app: &mut App, keys: &reader::Reader, wake: &mpsc::Sender<Incoming>) {
    let Some(page) = app.embed.take() else {
        return;
    };
    // 读按键的线程叫不停（敲门写不进，RD-1）：不起子进程（它和这里的线程会抢着读终端），同「起不来」那一路在这个进程里开。
    if let Err(error) = keys.mute() {
        crate::embed::note_fallback(&page, &error);
        app.config_in_process(page);
        return;
    }
    let wake = wake.clone();
    let started = crate::embed::start(page.clone(), terminal::keyboard(), move || {
        if wake.send(Incoming::Embedded).is_err() {}
    });
    match started {
        Ok(running) => app.embedding = Some(running),
        // 起进程这一下本身失败（没有执行的权限、读不到程序文件、进程数到了上限、被沙箱拦了）：退回在这个进程里开，同改前。
        Err(crate::embed::Unstarted::Spawn(error)) => {
            keys.unmute();
            crate::embed::note_fallback(&page, &error);
            app.config_in_process(page);
        }
        Err(crate::embed::Unstarted::Other(error)) => {
            keys.unmute();
            app.config_unstarted(&page, &error);
        }
    }
}

/// 对话进程：子进程退出了的（等它的线程交回了）接回终端：读按键的接着读，没照约定退出的（崩了、换成了别的版本的程序，它可能
/// 自己离开了备用屏）重进全屏，整帧重画，照盘上的配置换上。交回接回了没有（要整帧重画）。还开着的什么都不做。
#[optimize(size)]
pub(super) fn back(
    app: &mut App,
    screen: &mut Screen<io::Stdout>,
    keys: &reader::Reader,
) -> io::Result<bool> {
    let Some(running) = app.embedding.take() else {
        return Ok(false);
    };
    let ended = match running.ended() {
        Ok(ended) => ended,
        Err(running) => {
            app.embedding = Some(running);
            return Ok(false);
        }
    };
    if ended.report.is_none() {
        terminal::retake();
    }
    keys.unmute();
    let (width, height) = crate::term::terminal::size()?;
    screen.resize(width, height);
    app.terminal_back(pixel_mouse::cell());
    app.config_back(ended);
    Ok(true)
}

/// 对话里起的子进程正常关上时等配置写完最多等多久（CF-1，D3）：写盘卡住（坏盘、网络盘断了）的到点照「没存上」交回，不让对话一直
/// 等着。平常一次同步写几毫秒。
pub(super) const WRITES: std::time::Duration = std::time::Duration::from_secs(120);

/// 到 [`WRITES`] 还没写完：照「没存上」交回。
pub(super) fn writes_late(app: &mut App) {
    let said = app.config.text().settings_writes_late.clone();
    if let Some(inside) = &mut app.embedded {
        inside.report.unsaved.get_or_insert(said);
    }
}
