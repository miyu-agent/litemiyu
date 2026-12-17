//! 起一条后台命令、读它的输出、等它结束（照旧程序 `jobs/run.rs`、`shell/background.rs`、`jobs/output.rs`）。
//!
//! 一条命令几条短命的线程，都用 `Builder` 给小的栈：读输出的（合在一起的一根管道；监视的标准输出、标准错误各一根），等它的
//! （拿着进程：隔一会儿看一眼退出了没有、到没到最长时间，停的话从通道来，整组杀、收尸都在这一条上，不会杀错号），监视的另有
//! 一条攒批（`batch.rs`）。线程拿着表的弱引用：表放下了（会话关了），等的那一条整组杀掉、不再报。
//!
//! 输出写进 `jobs/<编号>.out`，`\r\n` 换成 `\n`，不截；写过 100 MiB 的停下（`too_large`；旧程序是 5 GiB）。一个会话加起来过了
//! 500 MiB 的，每起一条新的先删最早的、已经结束了的（`budget.rs`）。前台命令也经同一个 [`Sink`]
//! 读，只留开头和结尾；前台到时挪到后台的（[`adopt`]），把到这时的那一段写进文件开头，接着往文件里写。

use crate::mpsc::{self, RecvTimeoutError};
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use super::place::Out;
use super::sink::{Held, counted, crlf};
pub(crate) use super::sink::{Sink, kill_pgid, pump, tail_bytes, watcher};
use super::{Jobs, Why, batch, locked};

/// 等命令的线程的栈：结束时数输出、拼回报、写日志、交给会话那一头。
const WAIT_STACK: usize = 128 * 1024;
/// 等的线程隔多久看一眼退出了没有。
const POLL: Duration = Duration::from_millis(50);
/// 读输出的那一头读到了结尾（[`Ctl::Eof`]）以后，隔多久再看一眼、最多看几回：进程关掉管道和变成能收的僵尸之间差一点点。
const SOON: (Duration, u32) = (Duration::from_millis(1), 100);
/// 命令退出以后读输出的最多再等多久（同旧程序 `DRAIN`）：还拿着管道的孙进程不等它。
pub(crate) const DRAIN: Duration = Duration::from_millis(500);
/// 回报里带的最后一段最多几个字（同旧程序 `TAIL`）。
pub(crate) const TAIL: usize = 2000;
pub(super) const TAIL_BYTES: usize = TAIL * 4 + 4;

/// 叫等的那条线程做的。
pub(crate) enum Ctl {
    /// 停下（整组杀），收完尾往 `done` 回一声。
    Stop(Why, Option<mpsc::Sender<()>>),
    /// 表放下了：整组杀，不报。
    Drop,
    /// 读输出的那一头读到了结尾：命令多半刚退出，马上看一眼，不等下一次 [`POLL`]（同旧程序等着进程退出，退出了当场报：回报
    /// 赶得上下一次请求，用时也不多算到看一眼的时候，2026-11-28 帮手四十九）。
    Eof,
}

/// 结束了的样子。
pub(crate) struct Ended {
    pub why: Why,
    pub exit: Option<i32>,
    pub signal: Option<i32>,
    pub took: Duration,
    /// 输出有多少个字、最后一段；读不出来的都没有。
    pub chars: Option<u64>,
    pub tail: Option<String>,
    /// 最后一段代表原来的多少个字：二进制段换成了一行的（CT-17）把换掉的算上；没有的照最后一段的字数。
    pub shown: Option<u64>,
}

/// 起一条后台命令（`command` 照前台一样造好，还没起），登记进表，交回编号。`watch` 的标准输出、标准错误分开读，标准输出另攒
/// 成批。起不来、表收不下（会话停了）的交回原因。
pub(crate) fn start(
    jobs: &Arc<Jobs>,
    mut command: Command,
    watch: bool,
    (title, call): (&str, &str),
) -> std::io::Result<String> {
    let (out, out_w) = std::io::pipe()?;
    let errors = if watch {
        let (err, err_w) = std::io::pipe()?;
        command.stdout(out_w).stderr(err_w);
        Some(err)
    } else {
        let err_w = out_w.try_clone()?;
        command.stdout(out_w).stderr(err_w);
        None
    };
    command.stdin(Stdio::null());
    // 命令在自己的会话里自成一组（`tools/shell/alone.rs`），组号是它的进程号。主程序没了命令跟着没：看门的后起、记着这一组
    // （起不来看门的照旧跑）。
    let mut child = crate::tools::shell::alone::spawn(&mut command)?;
    let group = child.id();
    let mut watch = watcher(group);
    // 起来以后造的命令里拿着的写的一头放掉：不然读的一头永远读不到完。
    drop(command);
    let (id, file, control, ctl) = match open(jobs, (title, call)) {
        Ok(opened) => opened,
        Err(e) => {
            abandon(&mut child, group, watch.as_mut());
            return Err(e);
        }
    };
    let sink = Sink::file(file, control);
    let (drained, read) = mpsc::channel();
    let readers = match readers(jobs, &id, &sink, (out, errors), drained) {
        Ok(readers) => readers,
        Err(e) => {
            // 起不了读输出的线程：命令已经起来了，整组杀掉、收尸（原来留着它跑，看门的到主程序退出时才杀）。
            abandon(&mut child, group, watch.as_mut());
            return Err(e);
        }
    };
    wait(jobs, &id, (child, group, watch), (sink, read, readers), ctl)?;
    Ok(id)
}

/// 起读输出的线程（监视的另起攒批的那一条），交回读的有几条。
fn readers(
    jobs: &Arc<Jobs>,
    id: &str,
    sink: &Arc<Sink>,
    (out, errors): (std::io::PipeReader, Option<std::io::PipeReader>),
    drained: mpsc::Sender<()>,
) -> std::io::Result<usize> {
    let mut readers = 1;
    let tee = match errors {
        Some(errors) => {
            readers = 2;
            pump(errors, Arc::clone(sink), None, drained.clone())?;
            let (tee, lines) = mpsc::channel();
            batch::spawn(Arc::downgrade(jobs), id.to_owned(), lines)?;
            Some(tee)
        }
        None => None,
    };
    pump(out, Arc::clone(sink), tee, drained)?;
    Ok(readers)
}

/// 起来了又不要了：整组杀掉、看门的收掉，再给命令收尸。
fn abandon(child: &mut Child, group: u32, watch: Option<&mut Child>) {
    kill_pgid(group);
    let _ = child.kill();
    unguard(watch);
    let _ = child.wait();
}

/// 看门的杀掉、收掉（它不在命令那一组里，整组杀不到它）。
fn unguard(watch: Option<&mut Child>) {
    if let Some(w) = watch {
        let _ = w.kill();
        let _ = w.wait();
    }
}

/// 一条命令、整组杀时认的组号、组里看门的（起不来的没有）：前台起的命令挪到后台时整个交过来。
pub(crate) type Guarded = (Child, u32, Option<Child>);

/// 前台到时挪到后台（同旧程序施工 7-12）：命令（连同它的组号、看门的）、读它的那一头交给表，到这时的输出 `so_far` 写进文件
/// 开头，交回编号。表收不下的交回命令和读完的那一头（`Err(Some)`，照前台到时的规矩整组杀掉）；起不了等的线程的已经整组杀掉
/// 了（`Err(None)`）。
#[allow(clippy::type_complexity)]
pub(crate) fn adopt(
    jobs: &Arc<Jobs>,
    guarded: Guarded,
    (sink, drained): (Arc<Sink>, mpsc::Receiver<()>),
    so_far: &str,
    (title, call): (&str, &str),
) -> Result<String, Option<(Guarded, mpsc::Receiver<()>)>> {
    let Ok((id, mut file, control, ctl)) = open(jobs, (title, call)) else {
        return Err(Some((guarded, drained)));
    };
    let mut cr = false;
    // 写不进去的（盘满了）照样接着往下：之后的输出照旧写不进去，命令照跑。
    let _ = file.write_all(&crlf(so_far.as_bytes(), &mut cr));
    *locked(&sink.held) = Held::File { file, cr };
    *locked(&sink.over) = Some(control);
    wait(jobs, &id, guarded, (sink, drained, 1), ctl).map_err(|_| None)?;
    Ok(id)
}

/// 登记、建输出文件：编号、文件、叫停的口子、等的线程收的那一头。
#[allow(clippy::type_complexity)]
fn open(
    jobs: &Arc<Jobs>,
    (title, call): (&str, &str),
) -> std::io::Result<(String, Out, mpsc::Sender<Ctl>, mpsc::Receiver<Ctl>)> {
    let (id, ctl) = jobs.register(title, call)?;
    jobs.trim_outputs(super::budget::TOTAL);
    let made = jobs.output_place(&id).create();
    let control = jobs
        .state()
        .entries
        .iter()
        .find(|e| e.id == id)
        .and_then(|e| e.control.clone());
    match (made, control) {
        (Ok(file), Some(control)) => Ok((id, file, control, ctl)),
        (made, _) => {
            if let Some(entry) = jobs.state().entries.iter_mut().find(|e| e.id == id) {
                entry.ended = Some(("aborted", Duration::ZERO));
                entry.control = None;
            }
            jobs.state().unlanded.retain(|c| c != call);
            Err(made
                .err()
                .unwrap_or_else(|| std::io::Error::other("job table")))
        }
    }
}

/// 起等它的那条线程：退出了、到了最长时间、叫停了，收好尾报给表。
fn wait(
    jobs: &Arc<Jobs>,
    id: &str,
    (mut child, group, mut watch): Guarded,
    (sink, drained, readers): (Arc<Sink>, mpsc::Receiver<()>, usize),
    ctl: mpsc::Receiver<Ctl>,
) -> std::io::Result<()> {
    let table: Weak<Jobs> = Arc::downgrade(jobs);
    let job = id.to_owned();
    let path = jobs.output_place(id);
    let deadline = Instant::now() + jobs.longest();
    let started = Instant::now();
    let watcher_pid = watch.as_ref().map(Child::id);
    let spawned = std::thread::Builder::new()
        .name("job".into())
        .stack_size(WAIT_STACK)
        .spawn(move || {
            // 读到结尾以后还要快快地看几回。
            let mut soon = 0u32;
            let (why, status, done, took) = loop {
                let left = deadline.saturating_duration_since(Instant::now());
                let every = if soon > 0 { SOON.0 } else { POLL };
                // 每一条出路都先整组杀掉（命令还没收尸，组号占着），收掉看门的，再收尸（`tools/shell/alone.rs` 的 `ended`）。
                match ctl.recv_timeout(every.min(left)) {
                    Ok(Ctl::Stop(why, done)) => {
                        kill_pgid(group);
                        let _ = child.kill();
                        unguard(watch.as_mut());
                        let status = child.wait().ok();
                        break (why, status, done, started.elapsed());
                    }
                    Ok(Ctl::Drop) | Err(RecvTimeoutError::Disconnected) => {
                        abandon(&mut child, group, watch.as_mut());
                        sink.close();
                        return;
                    }
                    Ok(Ctl::Eof) => soon = SOON.1,
                    Err(RecvTimeoutError::Timeout) => soon = soon.saturating_sub(1),
                }
                match crate::tools::shell::alone::ended(&child) {
                    Ok(true) => {
                        // 用时算到看到它退出的时候（原来是收尸的时候，同一刻），不算后面杀、收的那一点。
                        let took = started.elapsed();
                        // 命令退出了：组里剩下的（它放到后台的孙进程）整组杀掉，同旧程序 `leftovers`。
                        kill_pgid(group);
                        unguard(watch.as_mut());
                        break (Why::Exited, child.wait().ok(), None, took);
                    }
                    Ok(false) if Instant::now() >= deadline => {
                        kill_pgid(group);
                        let _ = child.kill();
                        unguard(watch.as_mut());
                        let status = child.wait().ok();
                        break (Why::TimedOut, status, None, started.elapsed());
                    }
                    Ok(false) => {}
                    Err(_) => {
                        kill_pgid(group);
                        unguard(watch.as_mut());
                        break (Why::Exited, None, None, started.elapsed());
                    }
                }
            };
            if why == Why::Exited {
                // 读完它的输出（还拿着管道的孙进程不等）。
                let until = Instant::now() + DRAIN;
                for _ in 0..readers {
                    let _ = drained.recv_timeout(until.saturating_duration_since(Instant::now()));
                }
            }
            sink.close();
            let (exit, signal) = match (why, status) {
                (Why::Exited, Some(status)) => {
                    use std::os::unix::process::ExitStatusExt;
                    (
                        status.code(),
                        status.code().map_or(status.signal(), |_| None),
                    )
                }
                _ => (None, None),
            };
            let (chars, tail) = counted(&path);
            let (tail, shown) = tail.unzip();
            let ended = Ended {
                why,
                exit,
                signal,
                took,
                chars,
                tail,
                shown,
            };
            if let Some(jobs) = table.upgrade() {
                jobs.ended(&job, &ended);
            }
            if let Some(done) = done {
                let _ = done.send(());
            }
        });
    if let Err(e) = spawned {
        // 起不了等的线程：命令整组杀掉（进程已经交给那个没起来的闭包，照号杀，收尸交给 init），表里记成结束了。
        use rustix::process::{Pid, Signal, kill_process_group};
        if let Some(pid) = i32::try_from(group).ok().and_then(Pid::from_raw) {
            let _ = kill_process_group(pid, Signal::KILL);
        }
        // 看门的也杀掉：它记着的组号不能在命令被 init 收尸以后还留着。
        if let Some(pid) = watcher_pid
            .and_then(|w| i32::try_from(w).ok())
            .and_then(Pid::from_raw)
        {
            let _ = rustix::process::kill_process(pid, Signal::KILL);
        }
        if let Some(entry) = jobs.state().entries.iter_mut().find(|e| e.id == id) {
            entry.ended = Some(("aborted", Duration::ZERO));
            entry.control = None;
        }
        return Err(e);
    }
    Ok(())
}
