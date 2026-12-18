//! `shell`：跑命令。前台的合并标准输出和标准错误，超时杀掉，太长的只留开头和结尾；`run_in_background`、`watch` 的放到后台，
//! 交给会话的后台任务表（阶段 3 P2，[`crate::jobs`]）：当场交回编号，结束了、出了行由表写进日志、叫醒会话。前台的到时不杀、
//! 挪到后台接着跑（同旧程序施工 7-12，开头是 `sleep` 的照旧杀）。前台的 `sleep` 不另外拦（CL-2 删了超过 30 秒不跑的那一道：
//! 被拒以后模型换个写法照等，拆成几次短等只多几个请求；管住它的是提示词里的教法和这里的时限）。
//! 没有后台任务表的（会话外面的调用）不放到后台。
//!
//! 每条命令在自己的会话里自成一组（[`alone`]，2026-11-27 帮手五十九：没有控制终端，抢不了我们的前台）：停下、超时、收拾后台
//! 的时候整组杀掉，`sh -c` 起的子进程不漏下（只杀 `sh` 的话，它起的 `sleep` 会留着，还拿着输出的管道）；命令退出以后组里剩下的
//! 也杀掉（同旧程序 `leftovers`）。命令起来以后另起一个看门的 `/bin/sh`（同后台命令，[`crate::jobs`]），记着命令那一组，窗口被
//! `kill -9` 时它读到生命线的结尾、杀掉那一组，前台的命令跟着没。

pub(crate) mod alone;
pub(crate) mod binary;
pub(super) mod checks;
mod env;
#[cfg(any(target_os = "android", test))]
pub(crate) mod linux;
mod output;
pub(crate) mod program;

pub(crate) use output::Capture;

use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Args, Done, said, said_n};
use crate::jobs::{Jobs, run as job};

pub(super) const SHELL_TIMEOUT: u64 = 120_000;
pub(super) const SHELL_MAX: u64 = 600_000;

/// 交给模型、末尾带着换行的那几句（同旧程序：模板原样，每句占一行）。
macro_rules! line_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/software/basesystem/shell/",
            $path
        ))
    };
}

/// 跑这一次调用的后台任务表、调用编号、`description`（后台命令的标题）。
pub struct Port<'a> {
    pub jobs: &'a Arc<Jobs>,
    pub call: &'a str,
    /// 派子代理的那一头（阶段 3 P1）：会话那一头交进会话的；没有的派不了。
    pub agents: Option<&'a Arc<dyn crate::agents::Spawn>>,
    /// 发话、订「空了告诉我」的那一头（阶段 3 P3）：会话那一头交进会话的；没有的发不了。
    pub desk: Option<&'a Arc<crate::peers::desk::Desk>>,
    /// 开着的会话那一头（阶段 3 P6）：`schedule_wakeup` 照它改下一次、停；没有的（`ask`、ACP、子代理）用不了。
    pub wakeups: Option<&'a Arc<dyn crate::schedule::Wakeups>>,
    /// 另外告诉命令的几个环境变量（这一轮的模型、思考强度、会话日志的目录，旧程序 `env::told`，[`told`]）。
    pub told: &'a [(&'static str, String)],
    /// 这个会话这时实际在用的思考强度（[`crate::turn::Conn::effort`]，没有的是 `None`）：派同一个模型的子代理跟它（CT-9i）。
    pub effort: Option<&'a str>,
    /// 通道（CT-1，[`crate::door`]）：交给命令的环境变量，前台跑着时办经通道来的调用的回调。
    pub inner: Inner<'a>,
}

/// 办一次排着的经通道来的调用（`turn/inner.rs` 的 `serve`，外层被打断时内层的跟着停下）。办的时间算外层命令自己的时间（CT-9f2：
/// 内层调用不再等子代理、不再等后台任务结束，外层的时限不再顺延）。
pub type Serve<'a> = &'a dyn Fn();

/// 通道的那两样（CT-1）：交给命令的环境变量（程序的位置、套接字、令牌，[`crate::door::Door::vars`]），前台跑着时轮询的每一圈
/// 调的 [`Serve`]。没开通道的都是空的。
#[derive(Clone, Copy, Default)]
pub struct Inner<'a> {
    pub vars: &'a [(&'static str, String)],
    pub serve: Option<Serve<'a>>,
}

/// 照这一轮的模型 `model`、思考强度 `effort`（没有的写 `default`）、会话目录 `log`（只在内存里的会话没有）另外告诉命令的那几个
/// （同旧程序 `basesystem/shell/env.rs` 的 `told`）。
pub fn told(model: &str, effort: Option<&str>, log: Option<&Path>) -> Vec<(&'static str, String)> {
    let mut vars = vec![
        ("LITEMIYU_MODEL", model.to_owned()),
        ("LITEMIYU_EFFORT", effort.unwrap_or("default").to_owned()),
    ];
    if let Some(log) = log {
        vars.push(("LITEMIYU_SESSION_LOG", log.display().to_string()));
    }
    vars
}

/// 停掉全部后台命令（每个会话的表有计划地停下）和 MCP 服务的进程，交回停了几个还在跑的命令。
pub fn stop_jobs() -> usize {
    // 程序退出前的收拾也管 MCP 服务的进程（阶段 3）：当场整组杀掉。
    crate::mcp::stop_all();
    crate::jobs::stop_all()
}

/// 照这台机器的 shell（[`program`]：有 bash 用 bash，没有的用 `sh`）跑 `text`，在 `cwd` 里、在新的会话里自成一组（[`alone`]，
/// 起的时候用 [`alone::spawn`]）；环境照 [`env::passed`]（去掉像密钥的、LiteMiyu 自己的，阶段 3 的 P14），另设上 `told`（[`told`]）。
pub(crate) fn command(
    text: &str,
    cwd: &Path,
    told: &[(&'static str, String)],
    vars: &[(&'static str, String)],
) -> Command {
    // Android 上装了、开着 Linux 环境的经 PRoot 进去跑（[`linux`]，AD-53）；通道的环境变量（CT-1）同 `told` 一起交进去。
    #[cfg(any(target_os = "android", test))]
    if let linux::Mode::Linux(spec) = linux::mode() {
        return linux::command(&spec, text, cwd, &[told, vars].concat());
    }
    let mut c = alone::command(program::this().command(text));
    env::apply(&mut c, std::env::vars_os());
    c.envs(told.iter().chain(vars).map(|(k, v)| (k, v)));
    #[cfg(any(target_os = "android", test))]
    linux::pass_run(&mut c);
    c.current_dir(cwd).stdin(Stdio::null());
    c
}

fn spawn_failed(e: &std::io::Error) -> Done {
    // 起不来的是这个程序自己的文件（跳板，[`alone::Gone`]）：说清是它、原来在哪，不说成是 shell。
    if let Some(alone::Gone(path)) = e.get_ref().and_then(|e| e.downcast_ref::<alone::Gone>()) {
        let path = path.display().to_string();
        return super::failed(
            crate::jobs::render::fill(line_text!("no-program.txt"), &[("path", &path)]),
            said("shell/no-program", &[("path", path)]),
        );
    }
    let error = e.to_string();
    super::failed(
        output::said(
            text!("shell/failed.txt"),
            &[("shell", program::this().name()), ("error", &error)],
        ),
        said("shell/failed", &[("error", error)]),
    )
}

/// 放到后台：交给表，当场交回编号。`watch` 的说清每一行都会叫醒她、只认标准输出、跑到几分钟停下。
fn background(text: &str, cwd: &Path, watch: bool, port: Option<&Port<'_>>, title: &str) -> Done {
    let Some(port) = port else {
        return super::failed(
            line_text!("no-background.txt").to_owned(),
            said("shell/no-background", &[]),
        );
    };
    match job::start(
        port.jobs,
        command(text, cwd, port.told, port.inner.vars),
        watch,
        (title, port.call),
    ) {
        Ok(id) => {
            let output = if watch {
                let minutes = port.jobs.longest().as_secs().div_ceil(60).to_string();
                crate::jobs::render::fill(
                    line_text!("started-watch.txt"),
                    &[("job", &id), ("minutes", &minutes)],
                )
            } else {
                crate::jobs::render::fill(line_text!("started.txt"), &[("job", &id)])
            };
            super::ok(output, said("shell/background", &[("job", id)]))
        }
        Err(e) => spawn_failed(&e),
    }
}

/// 跑完一条前台的命令：怎么结束的、输出（开头和结尾各至多 64 kB，一共多少字节、多少个字）；到时挪到了后台的是它的编号。
pub(crate) struct Ran {
    /// 退出的样子；等不到的（收尸出错）是 `None`。
    pub status: Option<std::process::ExitStatus>,
    /// 到了时限被杀掉。
    pub timed_out: bool,
    /// 被叫停（`stop` 交回真）杀掉。
    pub stopped: bool,
    /// 合在一起的标准输出和标准错误（[`Capture`]）。
    pub output: Capture,
    /// 到时挪到了后台（[`execute`] 给了 `adopt` 的）：编号。
    pub moved: Option<String>,
}

/// 在 `cwd` 里用 `sh -c` 跑 `text`，至多 `timeout` 毫秒；`stop` 交回真时整组杀掉。模型调的 `shell` 和人用 `!` 打的命令
/// （[`crate::bang`]）都走它。给了 `adopt` 的（后台任务表、调用编号、标题）到时不杀，挪到后台。起不来的交回给模型看的那一句。
/// 跑着时多久交一次最近的输出给 `live`（U-1、U-2：人的 `!` 命令跑着时界面跟着刷新）：只在有新的输出时交。
const LIVE_EVERY: Duration = Duration::from_millis(100);
/// 交给 `live` 的最近的输出最多多少字节。
const LIVE_BYTES: usize = 8 * 1024;

/// 跑一条前台命令。`timeout` 是最多跑多久（毫秒；`None` 的不限，人的 `!` 命令：人自己中断，U-1）；`live` 有的，进程起来
/// 以后先交一次空的（U-5：界面照它知道命令已经起来了，打断时不再撤回这一轮），跑着时每 [`LIVE_EVERY`] 在有新输出时交给它
/// 最近的一截（[`LIVE_BYTES`]，原样的字节照 UTF-8 解，洗由界面办）。
pub(crate) fn execute(
    text: &str,
    cwd: &Path,
    timeout: Option<u64>,
    stop: &dyn Fn() -> bool,
    adopt: Option<(&Port<'_>, &str)>,
    live: Option<&dyn Fn(&str)>,
    inner: Inner<'_>,
) -> Result<Ran, Done> {
    let (reader, writer) = std::io::pipe().map_err(|e| spawn_failed(&e))?;
    let err = writer.try_clone().map_err(|e| spawn_failed(&e))?;
    let mut spawning = command(
        text,
        cwd,
        adopt.map_or(&[], |(port, _)| port.told),
        inner.vars,
    );
    spawning.stdout(writer).stderr(err);
    let mut child = match alone::spawn(&mut spawning) {
        Ok(child) => child,
        Err(e) => return Err(spawn_failed(&e)),
    };
    // 命令那一组的组号是它自己的进程号。主程序没了命令跟着没（同旧程序施工 7-8，后台命令同一套）：看门的记着这一组（跨会话
    // 加不进看门的那一组，所以看门的后起）；起不来看门的照旧跑。
    let group = child.id();
    let mut watch = job::watcher(group);
    // 造命令时拿着的写的一头放掉：不然读的一头永远读不到完。
    drop(spawning);
    // 读输出在一条短命的线程上（只留开头和结尾）：命令写满管道会卡住，读的一方不能等它退出才读。栈给小的。
    let sink = job::Sink::keep();
    let (drained, mut read) = crate::mpsc::channel();
    if let Err(e) = job::pump(reader, Arc::clone(&sink), None, drained) {
        // 起不了读输出的线程：命令已经起来了，整组杀掉、收尸再报错。
        kill(&mut child, group);
        reap(watch.as_mut());
        let _ = child.wait();
        return Err(spawn_failed(&e));
    }
    if let Some(live) = live {
        live("");
    }
    let deadline = timeout.map(|t| Instant::now() + Duration::from_millis(t));
    let (mut timed_out, mut stopped) = (false, false);
    // 上一次交给 `live` 时一共读到了多少字节、什么时候交的。
    let mut shown = (0u64, Instant::now());
    // 每一条出路都先整组杀掉、收掉看门的，再给命令收尸（[`alone::ended`] 不收尸：组号在杀以前不会被别的进程用上）。
    loop {
        match alone::ended(&child) {
            Ok(true) => {
                // 命令结束了：组里剩下的（它放到后台的孙进程）整组杀掉，同旧程序 `leftovers`。
                job::kill_pgid(group);
                break;
            }
            Ok(false) if stop() => {
                // 被取消：整组杀掉，照下面收尸、交回已经有的输出。
                stopped = true;
                kill(&mut child, group);
                break;
            }
            Ok(false) if deadline.is_some_and(|d| Instant::now() >= d) => {
                if let Some((port, title)) = adopt {
                    let so_far = sink.take_kept().so_far();
                    let handed = (Arc::clone(&sink), read);
                    match job::adopt(
                        port.jobs,
                        (child, group, watch),
                        handed,
                        &so_far,
                        (title, port.call),
                    ) {
                        Ok(id) => {
                            return Ok(Ran {
                                status: None,
                                timed_out: false,
                                stopped: false,
                                output: Capture::default(),
                                moved: Some(id),
                            });
                        }
                        Err(Some(((back, _, kept), drained))) => {
                            (child, watch, read) = (back, kept, drained);
                        }
                        Err(None) => return Err(spawn_failed(&std::io::Error::other("job"))),
                    }
                }
                timed_out = true;
                kill(&mut child, group);
                break;
            }
            Ok(false) => {
                // 经通道来的调用（CT-1）：办掉排着的。
                if let Some(serve) = inner.serve {
                    serve();
                }
                if let Some(live) = live
                    && shown.1.elapsed() >= LIVE_EVERY
                {
                    shown.1 = Instant::now();
                    if let Some((bytes, recent)) = sink.recent(LIVE_BYTES)
                        && bytes != shown.0
                    {
                        shown.0 = bytes;
                        live(&recent);
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                kill(&mut child, group);
                reap(watch.as_mut());
                let _ = child.wait();
                return Err(spawn_failed(&e));
            }
        }
    }
    // 看门的收掉、不留僵尸，再给命令收尸。
    reap(watch.as_mut());
    let status = child.wait().ok();
    // 读完它的输出：孙进程杀掉以后管道很快读到结尾，最多再等 [`job::DRAIN`]。
    let _ = read.recv_timeout(job::DRAIN);
    Ok(Ran {
        status,
        timed_out,
        stopped,
        output: sink.take_kept(),
        moved: None,
    })
}

/// 整组杀掉（组号是命令自己的进程号），命令自己也杀一下（组号认不到它时）。已经没了的不碍事。
fn kill(child: &mut std::process::Child, group: u32) {
    job::kill_pgid(group);
    let _ = child.kill();
}

/// 看门的杀掉、收掉，不留僵尸（它不在命令那一组里，整组杀不到它）。
fn reap(watch: Option<&mut std::process::Child>) {
    if let Some(w) = watch {
        let _ = w.kill();
        let _ = w.wait();
    }
}

/// 参数里的 `timeout`：没写、写 0 的照默认，最多 [`SHELL_MAX`]（同旧程序的 `limit`）。
fn limit(timeout: Option<u64>) -> u64 {
    match timeout {
        None | Some(0) => SHELL_TIMEOUT,
        Some(t) => t.min(SHELL_MAX),
    }
}

pub(super) fn run(
    (arguments, args): (&str, &Args),
    cwd: &Path,
    stop: &dyn Fn() -> bool,
    port: Option<&Port<'_>>,
) -> Result<Done, Done> {
    // 同旧程序：参数照它的 serde 读（`description` 必填），工作目录没了的照实说、不换到别处跑。
    if let Some(why) = checks::bad_args(arguments) {
        // 填进去的那一句照旧程序的模板转义（引号写成 `\u0022`，`jobs::render::fill`）。
        return Err(super::failed(
            super::line(crate::jobs::render::fill(
                text!("common/bad-args.txt"),
                &[("error", &why)],
            )),
            said("common/bad-args", &[("error", why)]),
        ));
    }
    if !cwd.is_dir() {
        let shown = cwd.display().to_string();
        return Err(super::failed(
            crate::jobs::render::fill(line_text!("no-cwd.txt"), &[("cwd", &shown)]),
            said("shell/no-cwd", &[("cwd", shown)]),
        ));
    }
    let text = args.need("command")?;
    let title = args.str("description").unwrap_or_default();
    let watch = args.flag("watch");
    if args.flag("run_in_background") || watch {
        #[cfg(not(any(target_os = "android", test)))]
        return Ok(background(text, cwd, watch, port, title));
        // 开着 Linux 环境但用不了的，「已开始」前面另说一句（AD-53）。
        #[cfg(any(target_os = "android", test))]
        return Ok(linux::noting(|| background(text, cwd, watch, port, title)));
    }
    // 写成字符串的数旧内核先修正成数（`checks.rs`）。
    let timeout = limit(
        args.num("timeout")
            .or_else(|| args.str("timeout").and_then(|t| t.parse().ok())),
    );
    // 有后台的到时挪过去；开头是 `sleep` 的照旧杀：等着本来就是它要做的。
    let adopt = port.filter(|_| !sleeps(text)).map(|p| (p, title));
    let inner = port.map(|p| p.inner).unwrap_or_default();
    // 开着 Linux 环境但用不了的，输出前面另说一句（AD-53）。
    #[cfg(any(target_os = "android", test))]
    let linux_note = linux::note(&linux::mode());
    let ran = execute(text, cwd, Some(timeout), stop, adopt, None, inner)?;
    if let Some(id) = ran.moved {
        let output = crate::jobs::render::fill(line_text!("started.txt"), &[("job", &id)]);
        #[cfg(not(any(target_os = "android", test)))]
        return Ok(super::ok(output, said("shell/moved", &[("job", id)])));
        #[cfg(any(target_os = "android", test))]
        return Ok(linux::moved(output, id, linux_note.as_deref()));
    }
    if ran.stopped {
        // 跑着的时候人打断了这一轮：同旧内核（调用被丢掉，照「跑着时打断了」说，不交已经有的输出）。
        return Ok(super::guard::cancelled_running());
    }
    // 拼法同旧程序 `results.rs` 的 `ended`：输出（每一段以换行结尾），后面接怎么结束的那一句；正常结束又什么都没输出的只说
    // 「没有输出」。
    let (status, timed_out) = (ran.status, ran.timed_out);
    let quiet = ran.output.bytes == 0;
    let lines = usize::try_from(ran.output.lines()).unwrap_or(usize::MAX);
    let mut out = ran.output.body();
    let mut note = |line: String| out.push_str(&line);
    let said = if timed_out {
        note(output::said(
            text!("shell/timed-out.txt"),
            &[
                ("timeout", &timeout.to_string()),
                ("max", &SHELL_MAX.to_string()),
            ],
        ));
        said("shell/timed-out", &[("seconds", seconds(timeout))])
    } else {
        match status.map(|s| (s.code(), s.signal())) {
            Some((Some(0), _)) | None if quiet => {
                note(output::said(text!("shell/empty.txt"), &[]));
                said("shell/quiet", &[])
            }
            Some((Some(0), _)) | None => said_n("shell/done", "count", lines),
            Some((Some(code), _)) => {
                let code = code.to_string();
                note(output::said(text!("shell/exit.txt"), &[("code", &code)]));
                said("shell/exited", &[("code", code)])
            }
            Some((None, signal)) => {
                let signal = signal.map_or_else(|| "?".to_owned(), |s| s.to_string());
                note(output::said(
                    text!("shell/signal.txt"),
                    &[("signal", &signal)],
                ));
                said("shell/signal", &[("signal", signal)])
            }
        }
    };
    // firefox 截图写了相对路径的另接一句提醒（同旧程序 `results.rs` 的 `screenshot`）。
    if checks::relative_screenshot(text) {
        out.push_str(line_text!("firefox-screenshot.txt"));
    }
    let ok = matches!(said.key, "shell/quiet" | "shell/done");
    #[cfg(any(target_os = "android", test))]
    linux::prefix(&mut out, linux_note.as_deref());
    Ok(Done {
        ok,
        output: out,
        said: Some(said),
        ..Done::default()
    })
}

/// 开头是 `sleep` 的（照 Claude Code）：到时照旧杀，不挪到后台（施工 7-12）。
fn sleeps(command: &str) -> bool {
    command.split_whitespace().next() == Some("sleep")
}

/// 给人看的秒数（同旧程序 `basesystem/shell.rs` 的 `seconds`，C-10）：整秒的写整数，不是整秒的写一位小数（`1500` 写 `1.5`，不截成
/// `1`；不到一秒的不写成 `0`）。
fn seconds(millis: u64) -> String {
    match millis % 1000 {
        0 => (millis / 1000).to_string(),
        _ => format!("{:.1}", millis as f64 / 1000.0),
    }
}

#[cfg(test)]
#[test]
fn timed_out_seconds_keep_one_decimal_like_the_old_program() {
    assert_eq!(seconds(1500), "1.5");
    assert_eq!(seconds(300), "0.3");
    assert_eq!(seconds(120_000), "120");
    assert_eq!(seconds(1000), "1");
}
