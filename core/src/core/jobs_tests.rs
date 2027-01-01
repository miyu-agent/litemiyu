//! 后台命令的测试（`session_tests.rs` 的一个子模块，用它的假模型和事件循环）。

use super::*;

/// 放到后台跑的一条命令的参数。
pub fn bg(command: &str) -> String {
    shell_args(command, r#","run_in_background":true"#)
}

/// 一条命令一个调用，编号 `c1`、`c2`……
pub fn calls(args: &[String]) -> Vec<u8> {
    let ids: Vec<String> = (1..=args.len()).map(|n| format!("c{n}")).collect();
    call_reply(&args.iter().zip(&ids).map(|(a, id)| (id.as_str(), "shell", a.as_str())).collect::<Vec<_>>())
}

/// 第一次回答是这几条命令、以后都是一句话的假模型。
fn commands(args: Vec<String>) -> Fake {
    serve(move |_, n| Canned::whole(if n == 0 { calls(&args) } else { text_reply("知道了") }))
}

/// 启动那一句里说的组号。
pub fn group(said: &str) -> u32 {
    let at = said.find("`kill -- -").unwrap_or_else(|| panic!("不是启动的那一句：{said}")) + 10;
    said[at..].split('`').next().unwrap().parse().unwrap()
}

/// 用时每次都不一样：回报里的换成 `N`（重开时补的那种没有用时）。
fn untimed(text: &str) -> String {
    let Some(at) = text.find("Ran for ").map(|at| at + 8) else { return text.into() };
    let n = text[at..].bytes().take_while(u8::is_ascii_digit).count();
    assert!(n > 0, "{text}");
    format!("{}N{}", &text[..at], &text[at + n..])
}

/// 这个进程的状态（`R`、`S`、`Z`……）；没有了的是 `None`。
pub fn state(pid: u32) -> Option<char> {
    crate::base::peek::state(pid)
}

pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let t0 = fmt::mono_ms();
    while !done() {
        assert!(fmt::mono_ms() - t0 < 60_000, "没等到：{what}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// 不经模型放一条后台命令进会话（日志里没有启动那一行），交回它的进程号。
pub fn spawn(r: &mut Rig, s: SessionId, command: &str) -> u32 {
    let Core { sessions, jobs, .. } = &mut r.core;
    let sess = &mut sessions[s.0 as usize];
    let ctx = tools::Ctx { cwd: &sess.cwd, vision: false, model: "m", effort: "", dir: &sess.dir, prog: &shell::Prog::find("", crate::testkit::ENV), hide: "", background: true, env: crate::testkit::ENV, own: None, machine: "" };
    let Outcome::Running(sh) = tools::start("shell", bg(command), &ctx) else { panic!("没起来") };
    let out = super::super::jobs::create(&sess.dir, &mut sess.jobs).unwrap();
    let job = Job::adopt(s.0, sess.jobs, out, sh);
    r.lp.set(job.fd().unwrap(), K_JOB | job.pid(), ev::READ);
    jobs.push(job);
    r.core.guard(None);
    r.core.jobs[r.core.jobs.len() - 1].pid()
}

pub fn alive(pid: u32) -> bool {
    !matches!(state(pid), None | Some('Z'))
}

impl Rig {
    /// 日志里结束的回报：编号、去掉用时的原文、那一行。
    fn reports(&self, s: SessionId) -> Vec<(String, String, String)> {
        let lines = self.log_lines(s).into_iter().filter(|l| l.starts_with(r#"{"k":"user""#) && l.contains(r#","job":"#));
        lines.map(|l| (field(&l, &["job"]), untimed(&field(&l, &["text"])), l)).collect()
    }

    /// 日志第 `line` 行那次调用的结果。
    fn output(&self, s: SessionId, line: usize) -> String {
        field(&self.log_lines(s)[line], &["output"])
    }

    fn job_file(&self, s: SessionId, n: u32) -> PathBuf {
        // 交去写的都写完了再看。
        disk::wait();
        self.core.sessions[s.0 as usize].dir.join(format!("jobs/j{n}.out"))
    }

    /// 说一句，转到这一回合结束。
    fn turn(&mut self, s: SessionId, text: &str) {
        let n = self.ends(s) + 1;
        self.core.prompt(s, text, &mut self.lp);
        self.pump_ends(s, n);
    }

    fn pump_ends(&mut self, s: SessionId, n: usize) {
        let end = format!("{} end ", s.0);
        self.pump(|seen| seen.iter().filter(|l| l.starts_with(&end)).count() == n);
    }

    /// 转到头收到了 `n` 条回报。
    fn pump_reports(&mut self, n: usize) {
        self.pump(|seen| seen.iter().filter(|l| l.contains(" user \"<command-ended")).count() == n);
    }

    /// 转到 `pid` 被收走：杀了以后不当场等它，`SIGCHLD` 来了才收。
    pub fn reaped(&mut self, pid: u32) {
        self.pump(|_| state(pid).is_none());
    }

    /// 程序没了，照同一份配置另起一个。拼好了的用户身份，配置里已经不留了。
    pub fn restart(&mut self) {
        let who = core::mem::take(&mut self.core.who);
        self.core = Core::with(core::mem::take(&mut self.core.conf));
        self.core.who = who;
    }

    /// 程序没了、另起一个，再打开这个会话，等它的日志扫完。
    pub fn reopen(&mut self, s: SessionId) -> SessionId {
        let id = self.core.id(s).to_owned();
        self.restart();
        self.lp = Loop::new();
        assert!(self.lp.signals(&[sys::SIGCHLD]));
        let s = self.core.load_session(&id, &mut self.lp).unwrap();
        self.spin(|core, _| !core.loading(s));
        s
    }

    fn go(&self) {
        std::fs::write(self.dir.join("work/go"), "").unwrap();
    }
}

/// 用到没设过的变量，命令当场停下，后面的不执行，退出状态和 shell 的报错原样交给模型；放到后台的、到了时限挪过去的也一样。
/// 给了默认值的、自己关掉的、命令里另起的 shell 不受影响；设了但是空的拦不住。
#[test]
fn a_variable_that_was_never_set_stops_the_command() {
    // macOS 自带的 bash 3.2 不带 `set -u`，见 [`sys::by_path`]。
    let old = cfg!(target_os = "macos") && std::process::Command::new("bash").args(["-c", "[ ${BASH_VERSINFO-5} -lt 5 ]"]).status().unwrap().success();
    let bad = "echo 前😀; echo \"[$NOT_SET_HERE/]\"; echo 后";
    // 这个 shell 自己怎么报的、退出状态是几（各版、各种语言不一样）。
    let prog = shell::Prog::find("", crate::testkit::ENV).path;
    let said = std::process::Command::new(&prog).args(["-uc", "echo \"$NOT_SET_HERE\""]).output().unwrap();
    let code = said.status.code().unwrap();
    let said = format!("前😀\n{}", String::from_utf8(said.stderr).unwrap());
    assert!(said.contains("NOT_SET_HERE") && prog.ends_with(&["/", BASH].concat()), "{said}");
    let ok = "E=; echo \"[${NOT_SET_HERE:-默认}][${NOT_SET_HERE:-}][$E/][$*]\"; PROG -c 'echo \"[$NOT_SET_HERE]\"'; set +u; echo \"[$NOT_SET_HERE]\"".replace("PROG", &prog);
    let late = format!("sleep_() {{ sleep 0.6; }}; sleep_; {bad}");
    let fake = commands(vec![shell_args(bad, ""), shell_args(&ok, ""), shell_args("if then", ""), bg(bad), shell_args(&late, ",\"timeout\":300")]);
    let mut r = rig("j-unset", &fake, false);
    let s = r.new_session();
    r.turn(s, "跑几条");
    if old {
        assert_eq!((r.output(s, 2), field(&r.log_lines(s)[2], &["ok"])), ("前😀\n[/]\n后\n".into(), "true".into()));
        assert_eq!(r.output(s, 3), "[默认][][/][]\n[]\n[]\n");
        return;
    }
    assert_eq!((r.output(s, 2), field(&r.log_lines(s)[2], &["ok"])), (format!("{said}Exit status {code}\n"), "false".into()));
    assert_eq!(r.output(s, 3), "[默认][][/][]\n[]\n[]\n");
    assert!(!r.output(s, 4).contains("set -u"), "语法错的报错里没有我们加的字：{}", r.output(s, 4));
    assert_eq!(field(&fake.bodies()[1], &["messages", "2", "content"]), r.output(s, 2), "模型看到的就是这些");
    r.spin(|core, _| core.jobs.is_empty() && !core.busy(s) && !core.sessions[0].roused());
    let got = r.reports(s);
    assert_eq!(got.len(), 2);
    for (n, (job, text, _)) in got.iter().enumerate() {
        assert_eq!((job.as_str(), text.as_str()), (["j1", "j2"][n], format!("<command-ended job=\"{job}\" title=\"跑一下😀\" reason=\"exited\">\nExit status {code}.\nRan for N ms.\nOutput:\n{said}</command-ended>\n").as_str()));
    }
}

#[test]
fn a_background_command_reports_with_the_next_request_and_the_words_are_exact() {
    // 后台的先结束，这时前台的还在跑：回报排在前台的结果后面，跟着同一次请求走。
    let fake = commands(vec![bg("printf '输出\\n结尾是表情😀'"), shell_args("sleep 0.4; echo 前台", "")]);
    let mut r = rig("j-exact", &fake, false);
    let s = r.new_session();
    r.turn(s, "跑两条");
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "tool", "user", "assistant", "end"]);
    let (path, pid) = (r.job_file(s, 1), group(&r.output(s, 2)));
    let said = format!(
        "Started j1 in the background. When it ends, its exit status and output arrive as a message, which starts a new turn if this turn has ended; a reply given before then is followed by that turn. Its output goes to {}. To stop it: `kill -- -{pid}`. No sleep, no polling.\n",
        path.display()
    );
    assert_eq!((r.output(s, 2), field(&lines[2], &["ok"])), (said.clone(), "true".into()));
    assert!(lines[2].contains(r#"No sleep, no polling.\n","job":"j1","title":"跑一下😀","at":"#), "{}", lines[2]);
    assert!(r.seen.contains(&format!("0 upd 1/c1 Completed title=- raw=- delta=- text={said:?}")), "{:#?}", r.seen);
    assert_eq!(field(&lines[3], &["output"]), "前台\n");
    assert!(!lines[3].contains("\"job\""));
    let want = "<command-ended job=\"j1\" title=\"跑一下😀\" reason=\"exited\">\nExit status 0.\nRan for N ms.\nOutput:\n输出\n结尾是表情😀\n</command-ended>\n";
    let reports = r.reports(s);
    assert_eq!((reports.len(), reports[0].1.as_str()), (1, want));
    let ms = field(&lines[4], &["ms"]);
    assert!(lines[4].contains(&format!(r#"</command-ended>\n","job":"j1","title":"跑一下😀","reason":"exited","exit":0,"ms":{ms},"at":"#)), "{}", lines[4]);
    assert!(field(&lines[4], &["text"]).contains(&format!("\nRan for {ms} ms.\n")));
    assert!(ms.parse::<u64>().unwrap() < 400, "{ms}：是命令自己的用时，不是到交出去为止");
    // 索引里是「不是人说的」。
    let flags: Vec<bool> = r.core.log(s).entries().iter().map(|e| e.kind == log::USER && e.flags & log::WOKE != 0).collect();
    assert_eq!(flags, [false, false, false, false, true, false, false]);
    // 请求里只有那一块，日志里多记的几格不发。
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 2);
    let (role, content) = last_message(&bodies[1]);
    assert!(role == "user" && content.ends_with(&field(&lines[4], &["text"])), "{content}");
    assert_eq!(field(&bodies[1], &["messages", "2", "content"]), said);
    assert!(bodies.iter().all(|b| json::valid(b) && !b.contains(r#""job":"#) && !b.contains(r#""reason":"exited""#)));
    // 文件里是原样的字节；目录、文件别的用户看不了。
    assert_eq!(std::fs::read(&path).unwrap(), "输出\n结尾是表情😀".as_bytes());
    assert_eq!([path.as_ref(), path.parent().unwrap()].map(crate::base::peek::mode), ["600", "700"]);
    assert!(r.core.jobs.is_empty() && state(pid).is_none(), "收了尸");
}

/// 结束了、还没有交给模型的回报，界面当场就读得到，和后来写进日志的那一行是同一份字；交出去以后就没有了。上一回跟着程序没了的，一重开就有。
#[test]
fn a_report_can_be_read_before_it_is_handed_over() {
    let fake = commands(vec![bg("printf '\"引号\"\\n结尾是表情😀'"), bg("sleep 300"), shell_args(&format!("{}; echo 前台", wait_for("go")), "")]);
    let mut r = rig("j-late", &fake, false);
    let s = r.new_session();
    assert!(!r.core.owes(s) && r.core.late(s, 0, true).is_none());
    r.core.prompt(s, "跑三条", &mut r.lp);
    r.spin(|core, _| core.owes(s));
    let (n, raw) = r.core.late(s, 0, true).unwrap();
    let raw = String::from_utf8(raw).unwrap();
    assert!(json::valid(&raw) && raw.contains("结尾是表情😀") && r.core.late(s, 1, true).is_none(), "{raw}");
    assert!(r.reports(s).is_empty(), "这时还没有写进日志");
    r.go();
    r.pump_ends(s, 1);
    let line = r.reports(s).remove(0).2;
    assert_eq!((n, format!(r#"{{"k":"user",{}"#, &raw[1..raw.len() - 1])), (1, line[..line.rfind(r#","at":"#).unwrap()].to_string()));
    assert!(!r.core.owes(s) && r.core.late(s, 0, true).is_none());
    let s = r.reopen(s);
    let (n, raw) = r.core.late(s, 0, true).unwrap();
    let raw = String::from_utf8(raw).unwrap();
    assert!(r.core.owes(s) && n == 2 && json::valid(&raw) && raw.contains(r#""reason":"aborted""#), "{raw}");
    assert!(r.core.late(s, 1, true).is_none());
}

#[test]
fn a_command_that_ends_at_once_reports_after_it_was_started_exactly_once() {
    // 回报赶不赶得上紧接着的那次请求看运气，两种先后都对；一定在启动那一句后面，只来一次。
    let fake = commands(vec![bg("true")]);
    let mut r = rig("j-true", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump_reports(1);
    r.idle_for(200);
    assert!(!r.core.busy(s) && r.core.jobs.is_empty());
    let got = kinds(&r.log_lines(s));
    let same = ["user", "assistant", "tool", "user", "assistant", "end"];
    let next = ["user", "assistant", "tool", "assistant", "end", "user", "assistant", "end"];
    assert!(got == same || got == next, "{got:?}");
    assert_eq!(fake.bodies().len(), if got == same { 2 } else { 3 });
    assert_eq!(r.reports(s)[0].1, "<command-ended job=\"j1\" title=\"跑一下😀\" reason=\"exited\">\nExit status 0.\nRan for N ms.\nOutput: 0 characters.\n</command-ended>\n");
    drop(r);

    // 命令早就结束了才去取事件：请求的定时器和 SIGCHLD 在同一批里，请求在前，回报再开一个回合。
    let fake = commands(vec![bg("true")]);
    let mut r = rig("j-true-late", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("Completed")));
    let pid = group(&r.output(s, 2));
    until("命令退出", || state(pid) == Some('Z'));
    r.pump_ends(s, 2);
    assert_eq!(kinds(&r.log_lines(s)), next);
    assert_eq!(fake.bodies().len(), 3);
}

#[test]
fn several_ended_in_one_round_share_a_request_behind_a_due_wakeup() {
    let wait = wait_for("go");
    let fake = commands(vec![bg(&wait), bg(&format!("{wait}; echo 乙; exit 3")), bg(&format!("{wait}; echo 丙😀; kill -9 $$"))]);
    let mut r = rig("j-three", &fake, false);
    let s = r.new_session();
    r.turn(s, "跑三条");
    assert_eq!(r.core.jobs.len(), 3);
    let pids: Vec<u32> = (2..5).map(|i| group(&r.output(s, i))).collect();
    r.go();
    until("三条都退出", || pids.iter().all(|&p| state(p) == Some('Z')));
    r.core.sessions[s.0 as usize].wake = Some(Wake { id: 1, given: 0, at: 0, prompt: "到点".into(), pace: Pace::Once, why: String::new() });
    r.lp.timer(0, K_WAKE | s.0);
    // 一次取出来的一批：定时器在前，信号在后。同一种信号还没处理时又来的会并成一个，这里只留一个。
    let mut events = Vec::new();
    r.lp.wait(&mut events);
    events.dedup_by_key(|e| e.token);
    for &e in &events {
        r.core.on_event(e, &mut r.lp, &mut |_, _| {});
    }
    r.pump_ends(s, 2);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines)[7..], ["user", "user", "user", "user", "assistant", "end"]);
    assert_eq!(field(&lines[7], &["text"]), task("t1", "到点"));
    let got: Vec<(String, String)> = r.reports(s).into_iter().map(|(id, text, _)| (id, text)).collect();
    let want = |n: u32, status: &str, out: &str| (format!("j{n}"), format!("<command-ended job=\"j{n}\" title=\"跑一下😀\" reason=\"exited\">\n{status}.\nRan for N ms.\nOutput:{out}\n</command-ended>\n"));
    // 第一条没有输出，收到信号当场就能收尾，后面的跟着往前挪。
    assert_eq!(got, [want(1, "Exit status 0", " 0 characters."), want(2, "Exit status 3", "\n乙"), want(3, "Killed by signal 9", "\n丙😀")]);
    assert!(lines[9].contains(r#""reason":"exited","exit":3,"ms":"#) && lines[10].contains(r#""reason":"exited","signal":9,"ms":"#));
    assert_eq!(fake.bodies().len(), 3);
}

#[test]
fn a_foreground_command_past_its_limit_goes_on_in_the_background() {
    let wait = wait_for("go");
    // 开头是 `sleep` 的到了时限照样结束掉。
    let fake = commands(vec![
        shell_args(&format!("echo 前面😀; {wait}; echo 后面，结尾是中文"), ",\"timeout\":300"),
        shell_args(" \n sleep 20", ",\"timeout\":200"),
        shell_args("sleeper=1; sleep 0.3; echo 不算 $sleeper", ",\"timeout\":100"),
    ]);
    let mut r = rig("j-moved", &fake, false);
    let s = r.new_session();
    r.turn(s, "跑");
    let pid = group(&r.output(s, 2));
    assert!(alive(pid));
    assert_eq!(std::fs::read_to_string(r.job_file(s, 1)).unwrap(), "前面😀\n");
    assert_eq!(r.output(s, 3), "Stopped at the 200 ms timeout.\n");
    assert!(r.output(s, 4).starts_with("Started j2 in the background. "));
    r.pump_reports(1);
    r.go();
    r.pump_reports(2);
    let report = r.reports(s).into_iter().find(|x| x.0 == "j1").unwrap();
    assert_eq!(report.1, "<command-ended job=\"j1\" title=\"跑一下😀\" reason=\"exited\">\nExit status 0.\nRan for N ms.\nOutput:\n前面😀\n后面，结尾是中文\n</command-ended>\n");
    // 一次调用只有一条结果，回报只有一份。
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines).iter().filter(|k| *k == "tool").count(), r.reports(s).len()), (3, 2));
}

#[test]
fn what_a_moved_command_had_already_written_starts_its_file() {
    // 三十多万字节、每一行都有中文和表情：内存里早就只剩头和尾，文件里一个字节不少。
    let all: String = (1..=12_000).map(|i| format!("{i} 中文和表情😀\n")).collect();
    let fake = commands(vec![shell_args(&format!("cat all; {}; echo 接着写😀", wait_for("go")), ",\"timeout\":1000")]);
    let mut r = rig("j-moved-long", &fake, false);
    std::fs::write(r.dir.join("work/all"), &all).unwrap();
    let s = r.new_session();
    r.turn(s, "跑");
    assert_eq!(r.core.jobs[0].held(), 0, "内存里的放掉了");
    let file = std::fs::read_to_string(r.job_file(s, 1)).unwrap();
    assert!(file == all);
    let len = |s: &str| s.chars().count();
    r.go();
    r.pump_ends(s, 2);
    assert_eq!(std::fs::read_to_string(r.job_file(s, 1)).unwrap(), format!("{file}接着写😀\n"));
    let (_, report, line) = &r.reports(s)[0];
    // 用时从它一开始算起，不是从挪过来算起。
    assert!(field(line, &["ms"]).parse::<u64>().unwrap() >= 1000, "{line}");
    assert!(report.contains(&format!(" of {} characters (all of it in {}):\n", len(&file) + 5, r.job_file(s, 1).display())), "{report}");
    assert!(report.ends_with("12000 中文和表情😀\n接着写😀\n</command-ended>\n"), "{report}");
}

#[test]
fn processes_left_behind_do_not_hold_up_the_report() {
    let setsid = crate::testkit::setsid(&fsx::test_dir("j-setsid"));
    // 命令退出了，它留下的还占着管道：当场收尾。同一组的跟着没了，自己另起一个会话的留着。
    let fake = commands(vec![bg("sleep 300 & echo $! > kid; echo 走了"), bg(&format!("{setsid} sleep 300 & echo $! > away; sleep 0.4; echo 也走了"))]);
    let mut r = rig("j-kids", &fake, false);
    let s = r.new_session();
    let t0 = fmt::mono_ms();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump_reports(2);
    assert!(fmt::mono_ms() - t0 < 20_000, "等了留下来的命令");
    let outs: Vec<bool> = r.reports(s).iter().map(|x| x.1.contains("Output:\n走了\n") || x.1.contains("Output:\n也走了\n")).collect();
    assert_eq!(outs, [true, true]);
    let pid = |name: &str| std::fs::read_to_string(r.dir.join("work").join(name)).unwrap().trim().parse::<u32>().unwrap();
    let (kid, away) = (pid("kid"), pid("away"));
    until("同组的没了", || !alive(kid));
    assert!(alive(away));
    crate::testkit::peek::end(away, &r.dir);
    until("留下的收拾掉", || !alive(away));
}

#[test]
fn a_command_that_left_something_running_says_it_was_killed() {
    let setsid = crate::testkit::setsid(&fsx::test_dir("j-setsid-left"));
    // 留在同一组的清掉了，说一句；自己另起一个会话的没有动，不说；什么都没留的不说。
    let args = [
        shell_args("nohup sleep 30 > /dev/null 2>&1 & echo 留了个后台😀", ""),
        shell_args("(sleep 30; echo 晚了) & exit 3", ""),
        shell_args(&format!("{setsid} sleep 30 & echo $! > away; sleep 0.4; echo 走远了"), ""),
        shell_args("echo 干净", ""),
    ];
    let fake = commands(args.to_vec());
    let mut r = rig("j-left", &fake, false);
    let s = r.new_session();
    r.turn(s, "跑");
    let outs: Vec<String> = r.log_lines(s).iter().filter(|l| field(l, &["k"]) == "tool").map(|l| field(l, &["output"])).collect();
    const KILLED: &str = "What it left running was killed when it returned. To keep a command running, use run_in_background.\n";
    assert_eq!(outs, [format!("留了个后台😀\n{KILLED}"), format!("Exit status 3\n{KILLED}"), "走远了\n".into(), "干净\n".into()]);
    crate::testkit::peek::end(std::fs::read_to_string(r.dir.join("work/away")).unwrap().trim().parse().unwrap(), &r.dir);
}

#[test]
fn a_command_that_closes_its_output_is_waited_for() {
    let fake = commands(vec![bg(&format!("echo 先说完😀; exec >&- 2>&-; {}; exit 4", wait_for("go")))]);
    let mut r = rig("j-closed", &fake, false);
    let s = r.new_session();
    r.turn(s, "跑");
    r.spin(|core, _| core.jobs[0].fd().is_none());
    assert_eq!(r.core.jobs.len(), 1);
    // 读到头的管道不再叫醒。
    let wakes = r.lp.wakes;
    r.idle_for(200);
    assert_eq!(r.lp.wakes - wakes, 1);
    r.go();
    r.pump_ends(s, 2);
    assert!(r.reports(s)[0].1.contains("\nExit status 4.\nRan for N ms.\nOutput:\n先说完😀\n"));
}

#[test]
fn a_flood_is_stopped_at_the_limit_and_other_sessions_keep_going() {
    let flood = bg("yes 输出压力，结尾是中文");
    let fake = serve(move |req, _| {
        let body = body_of(req);
        Canned::whole(if body.contains("我是乙") || body.contains("tool_call_id") { text_reply("好") } else { calls(std::slice::from_ref(&flood)) })
    });
    let mut r = rig("j-flood", &fake, false);
    opt::JOB_MAX_MB.set(20);
    let (a, b) = (r.new_session(), r.new_session());
    r.core.prompt(a, "我是甲", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("Completed")));
    let pid = group(&r.output(a, 2));
    r.core.prompt(b, "我是乙", &mut r.lp);
    r.pump_ends(b, 1);
    assert!(alive(pid), "乙的回合在它还在写的时候就走完了");
    r.pump_ends(a, 2);
    let size = std::fs::metadata(r.job_file(a, 1)).unwrap().len();
    assert!(size > 20 << 20 && size <= (20 << 20) + 8192, "{size}");
    r.reaped(pid);
    let (_, text, line) = r.reports(a).remove(0);
    let total = std::fs::read(r.job_file(a, 1)).unwrap().iter().filter(|b| *b & 0xC0 != 0x80).count();
    assert!(text.starts_with("<command-ended job=\"j1\" title=\"跑一下😀\" reason=\"too_large\">\nRan for N ms.\nOutput, the last "), "{text}");
    assert!(text.contains(&format!(" of {total} characters (all of it in ")), "{text}");
    assert!(line.contains(r#","reason":"too_large","ms":"#), "{line}");
}

/// 一个会话的输出加起来有上限：再起一条的时候，从最早结束的删起，撤掉了的也算；在跑的、没有输出的不删，别的会话的不算。重开以后接着往下编号，
/// 删掉了的编号不会给了新的。
#[test]
fn the_oldest_outputs_go_when_a_session_has_too_many() {
    let write = |kb: u32| bg(&format!("yes 输出😀 | head -c {kb}000"));
    let list = [bg("head -c 300000 /dev/zero; sleep 60"), bg("true"), write(100), write(300), write(500), write(100)];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let fake = serve(move |req, _| {
        let said = last_message(&body_of(req)).1;
        Canned::whole(match said {
            said if said.ends_with("再来一条") => calls(&[list[next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)].clone()]),
            said if said.ends_with("别的会话") => calls(&[bg("head -c 900000 /dev/zero; sleep 60")]),
            _ => text_reply("好"),
        })
    });
    let mut r = rig("j-total", &fake, false);
    opt::JOBS_MAX_MB.set(1);
    let (other, s) = (r.new_session(), r.new_session());
    let all_there = |r: &mut Rig, s, len| {
        while r.job_file(s, 1).metadata().unwrap().len() < len {
            r.idle_for(5);
        }
    };
    r.core.prompt(other, "别的会话", &mut r.lp);
    r.spin(|core, _| core.sessions[other.0 as usize].jobs == 1 && !core.busy(other));
    all_there(&mut r, other, 900_000);
    for (n, want) in [(1, vec![1]), (2, vec![1, 2]), (3, vec![1, 2, 3]), (4, vec![1, 2, 3, 4]), (5, vec![1, 2, 3, 4, 5]), (6, vec![1, 2, 5, 6])] {
        r.core.prompt(s, "再来一条", &mut r.lp);
        // 头一条一直跑着；别的等它结束，回报也说完。
        r.spin(|core, _| core.sessions[s.0 as usize].jobs == n && !core.busy(s) && core.jobs.len() == 2 && !core.sessions[s.0 as usize].roused());
        all_there(&mut r, s, 300_000);
        disk::wait();
        assert_eq!((1..=n).filter(|&k| r.job_file(s, k).exists()).collect::<Vec<_>>(), want, "第 {n} 条");
        // 它的回报自己开了一轮，所以要撤两次。
        for _ in 0..if n == 3 { 2 } else { 0 } {
            r.core.undo(s, &mut r.lp).unwrap();
        }
    }
    let s = r.reopen(s);
    assert_eq!(r.core.sessions[s.0 as usize].jobs, 6);
}

/// 不留在硬盘上的会话：输出也不留。启动那一句说的路径，命令没了以后还读得到，内容一个字节不差；编号在几个会话里都不重。编号就是
/// 文件的号，系统给最小的空号：前面有文件关了，后来的会比先前的小。
#[test]
fn without_a_session_directory_the_output_stays_in_memory_and_can_be_read_after_the_end() {
    let args: Vec<String> = (1..=3).map(|k| bg(&format!("echo 第{k}条😀; seq {k}000"))).collect();
    let fake = serve(move |req, _| Canned::whole(if body_of(req).contains("tool_call_id") { text_reply("知道了") } else { calls(&args) }));
    let mut r = rig("j-memory", &fake, false);
    r.core.choose(None, None, true);
    let (a, b) = (r.new_session(), r.new_session());
    let mut seen = Vec::new();
    for s in [a, b] {
        r.turn(s, "跑三条");
        r.pump(|seen| seen.iter().filter(|l| l.starts_with(&format!("{} user \"<command-ended", s.0))).count() == 3);
        for (k, line) in (1..=3).zip(2..) {
            let said = r.output(s, line);
            let n: u32 = said.strip_prefix("Started j").unwrap().split(' ').next().unwrap().parse().unwrap();
            let path = format!("/proc/{}/fd/{n}", std::process::id());
            assert!(said.contains(&format!(" Its output goes to {path}. To stop it: ")), "{said}");
            assert_eq!(kept(&path), format!("第{k}条😀\n") + &(1..=k * 1000).map(|n| format!("{n}\n")).collect::<String>());
            let (_, text, _) = r.reports(s).into_iter().find(|x| x.0 == format!("j{n}")).unwrap();
            assert!(text.contains(&format!(" characters (all of it in {path}):\n")), "{text}");
            // 面板上也看得到。
            let (mut buf, mut out) = (Vec::new(), String::new());
            assert_eq!(super::super::jobs::recent(Path::new(""), n, &mut buf, &mut out), Some(k > 0 && buf.len() == 4096));
            assert!(out.ends_with(&format!("{}\n", k * 1000)) || out.ends_with(&(k * 1000).to_string()), "{out:?}");
            seen.push(n);
        }
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 6);
    assert_eq!(std::fs::read_dir(&r.dir).unwrap().count(), 1, "只有工作目录");
    assert_eq!(std::fs::read_dir(r.dir.join("work")).unwrap().count(), 0);
}

/// 内存里的输出一条至多 8 MB；配置写得更小的照配置。
#[test]
fn without_a_session_directory_a_flood_is_stopped_at_eight_megabytes() {
    for (set, most) in [(100, 8), (2, 2)] {
        let fake = commands(vec![bg("yes 输出压力，结尾是中文")]);
        let mut r = rig("j-memory-flood", &fake, false);
        opt::JOB_MAX_MB.set(set);
        r.core.choose(None, None, true);
        let s = r.new_session();
        r.turn(s, "跑");
        r.pump_ends(s, 2);
        let (id, text, _) = r.reports(s).remove(0);
        assert!(text.contains(" reason=\"too_large\""), "{text}");
        let dir = if cfg!(target_os = "macos") { "/dev/fd" } else { "/proc/self/fd" };
        let size = std::fs::metadata(format!("{dir}/{}", &id[1..])).unwrap().len();
        assert!(size > most << 20 && size <= (most << 20) + 8192, "{size}");
    }
}

#[test]
fn a_command_past_the_longest_time_is_stopped_when_there_is_one() {
    let fake = commands(vec![bg("echo 开始😀; sleep 300")]);
    let mut r = rig("j-longest", &fake, false);
    opt::MAX_RUNNING.set(1);
    let s = r.new_session();
    r.turn(s, "跑");
    let pid = group(&r.output(s, 2));
    r.pump_ends(s, 2);
    assert_eq!(r.reports(s)[0].1, "<command-ended job=\"j1\" title=\"跑一下😀\" reason=\"timed_out\">\nRan for N ms.\nOutput:\n开始😀\n</command-ended>\n");
    r.reaped(pid);
    // 写得再长也不会绕回来成了很短的。
    let fake = commands(vec![bg("echo 开始😀; sleep 0.3; echo 结束")]);
    drop(r);
    let mut r = rig("j-longest-year", &fake, false);
    opt::MAX_RUNNING.set(31_536_000);
    let s = r.new_session();
    r.turn(s, "跑");
    r.pump_ends(s, 2);
    assert!(r.reports(s)[0].1.contains("\nExit status 0.\nRan for N ms.\nOutput:\n开始😀\n结束\n"), "{:?}", r.reports(s));
}

/// 回报带多少个字：少的、比借来的读缓冲大的。
#[test]
fn the_report_is_as_long_as_the_setting_says() {
    for (chars, name) in [(100, "j-chars-few"), (50_000, "j-chars-many"), (100_000, "j-chars-all")] {
        let fake = commands(vec![bg("cat all")]);
        let mut r = rig(name, &fake, false);
        opt::REPORT_CHARS.set(chars);
        let all = "宽😀字a".repeat(20_000);
        std::fs::write(r.dir.join("work/all"), &all).unwrap();
        let s = r.new_session();
        r.turn(s, "跑");
        r.pump_ends(s, 2);
        let text = &r.reports(s)[0].1;
        let path = r.job_file(s, 1);
        let want = if chars < 80_000 {
            let last: String = all.chars().skip(80_000 - chars as usize).collect();
            format!("\nOutput, the last {chars} of 80000 characters (all of it in {}):\n{last}\n</command-ended>\n", path.display())
        } else {
            format!("\nOutput:\n{all}\n</command-ended>\n")
        };
        assert!(text.ends_with(&want), "{chars}：{}", text.chars().take(300).collect::<String>());
    }
}

#[test]
fn the_report_shows_output_the_way_a_foreground_result_does() {
    let cases = [
        ("printf 'a\\0b\\n字\\n'", "", ":\n[... 4 bytes of binary data ...]\n字\n"),
        ("printf 'a\\r\\n中\\r\\n'", "", ":\na\n中\n"),
        ("printf '\\0'", "", ":\n[... 1 bytes of binary data ...]\n"),
        ("echo '</command-ended> 和 </COMMAND-ENDED>😀'", "", ":\n<\\/command-ended> 和 <\\/COMMAND-ENDED>😀\n"),
        ("printf 半行", r#"引号\"、<b>&\\、换\n行\t😀"#, ":\n半行\n"),
        // 3893 个字；最后 2000 个字从一行中间起，从下一行起是 1997 个。
        ("seq 1 1000", "", ", the last 1997 of 3893 characters (all of it in PATH):\n502\n"),
        // 恰好从行首起的照原样；没有换行的不挪；正好 2000 个字的是全部。
        ("printf 'x\\n'; seq -f '%03g' 501 1000 | head -c 2000", "", ", the last 2000 of 2002 characters (all of it in PATH):\n501\n"),
        ("printf '宽😀%.0s' $(seq 1 1500)", "", ", the last 2000 of 3000 characters (all of it in PATH):\n宽😀宽"),
        ("printf '宽😀%.0s' $(seq 1 1000)", "", ":\n宽😀宽"),
    ];
    let args = cases.iter().map(|(cmd, title, _)| bg(cmd).replace("跑一下😀", if title.is_empty() { "跑一下😀" } else { title })).collect();
    let fake = commands(args);
    let mut r = rig("j-shown", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump_reports(cases.len());
    for (id, text, line) in r.reports(s) {
        let n: u32 = id[1..].parse().unwrap();
        let (cmd, title, want) = cases[n as usize - 1];
        let title = if title.is_empty() { "跑一下😀" } else { r"引号\u0022、\u003cb\u003e\u0026\\、换\n行\t😀" };
        let head = format!("<command-ended job=\"{id}\" title=\"{title}\" reason=\"exited\">\nExit status 0.\nRan for N ms.\nOutput{}", want.replace("PATH", r.job_file(s, n).to_str().unwrap()));
        assert!(text.starts_with(&head), "{cmd}：{}，应当是 {head}", text.chars().take(400).collect::<String>());
        assert!(text.ends_with("\n</command-ended>\n") && text.matches("</command-ended").count() == 1 && json::valid(&line), "{cmd}");
    }
}

#[test]
fn a_command_whose_file_cannot_be_made_does_not_go_to_the_background() {
    let fake = commands(vec![bg("sleep 0.3; echo 活着 > alive"), shell_args("echo 到这里😀; sleep 300", ",\"timeout\":300")]);
    let mut r = rig("j-nofile", &fake, false);
    let s = r.new_session();
    std::fs::create_dir_all(&r.core.sessions[0].dir).unwrap();
    std::fs::write(r.core.sessions[0].dir.join("jobs"), "占着").unwrap();
    r.turn(s, "跑");
    let lines = r.log_lines(s);
    assert_eq!((r.output(s, 2), field(&lines[2], &["ok"])), (["Could not run ", BASH, ": File exists.\n"].concat(), "false".into()));
    // 到了时限才要放过去的：照旧结束掉。
    assert_eq!(r.output(s, 3), "到这里😀\nStopped at the 300 ms timeout.\n");
    assert!(r.core.jobs.is_empty() && !lines[2].contains("\"job\""));
    r.idle_for(400);
    assert!(!r.dir.join("work/alive").exists(), "命令没有留着跑");
    assert_eq!(r.ends(s), 1);
}

#[test]
fn a_full_disk_costs_the_rest_of_the_output_but_not_the_report() {
    // 文件大小的上限是整个进程的：在另起的一个进程里跑（就是这条测试自己，带着记号）。
    if std::env::var_os("YUJIAN_TEST_FULL_DISK").is_none() {
        let me = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "core::session::tests::jobs::a_full_disk_costs_the_rest_of_the_output_but_not_the_report", "--nocapture", "--test-threads=1"])
            .env("YUJIAN_TEST_FULL_DISK", "1")
            .output()
            .unwrap();
        assert!(me.status.success(), "{}{}", String::from_utf8_lossy(&me.stdout), String::from_utf8_lossy(&me.stderr));
        return;
    }
    // 命令写的 300 kB 只放得下 100001 个字节（每个字三个字节，最后一个只剩两个）：它照跑完，状态照报。
    let fake = commands(vec![bg("head -c 300000 long; exit 5")]);
    let mut r = rig("j-full", &fake, false);
    std::fs::write(r.dir.join("work/long"), "长".repeat(100_000)).unwrap();
    sys::limit_file_size(100_001);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump_reports(1);
    assert_eq!(std::fs::metadata(r.job_file(s, 1)).unwrap().len(), 100_001);
    let text = &r.reports(s)[0].1;
    assert!(text.contains(&format!("\nExit status 5.\nRan for N ms.\nOutput, the last 2000 of 33334 characters (all of it in {}):\n长长", r.job_file(s, 1).display())), "{text}");
}

#[test]
fn a_command_the_model_stopped_itself_does_not_wake_it() {
    // 收到 SIGTERM 以后过一会儿才走的：回报赶不上停它的那个回合。`late` 是 false 的当场就走。
    for late in [false, true] {
        let start = bg(if late { "trap 'sleep 0.4; exit 0' TERM; echo 起来了; exec 2>/dev/null; sleep 300" } else { "echo 起来了; sleep 300" });
        let fake = serve(move |req, n| {
            let body = body_of(req);
            Canned::whole(match n {
                0 => calls(std::slice::from_ref(&start)),
                1 => calls(&[shell_args(&format!("sleep 0.2; kill -- -{}; {}", group(&field(&body, &["messages", "2", "content"])), if late { "true" } else { "sleep 0.3" }), "")]),
                _ => text_reply("停掉了"),
            })
        });
        let mut r = rig(if late { "j-stop-late" } else { "j-stop" }, &fake, false);
        let s = r.new_session();
        r.turn(s, "起来再停掉");
        // Android 的 shell 自己说一声它等的那个程序是怎么结束的。
        let more = if cfg!(target_os = "android") && !late { "Terminated \n" } else { "" };
        let want = format!("<command-ended job=\"j1\" title=\"跑一下😀\" reason=\"stopped\">\nRan for N ms.\nOutput:\n起来了\n{more}</command-ended>\n");
        if late {
            // 回报来了，不开回合；人说下一句话时跟在后面。
            assert!(r.core.jobs.len() == 1 && r.core.jobs[0].quiet);
            r.spin(|core, _| core.jobs.is_empty());
            r.idle_for(100);
            assert!(!r.core.busy(s) && r.ends(s) == 1 && r.reports(s).is_empty());
            r.turn(s, "接着做");
            let lines = r.log_lines(s);
            let n = lines.len();
            assert_eq!(kinds(&lines)[n - 4..], ["user", "user", "assistant", "end"]);
            assert_eq!(field(&lines[n - 4], &["text"]), "接着做");
            assert_eq!(fake.bodies().len(), 4);
        } else {
            assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "tool", "assistant", "tool", "user", "assistant", "end"]);
            assert_eq!(fake.bodies().len(), 3);
        }
        assert_eq!(r.reports(s)[0].1, want);
        let last = last_message(fake.bodies().last().unwrap()).1;
        assert_eq!(last.matches("<command-ended").count(), 1);
        // 只带一次。
        r.turn(s, "再来");
        assert_eq!(r.reports(s).len(), 1);
    }
}

/// 人停的：回报里说一句是人停的，照样叫醒模型。别的会话的、已经停了的，再停什么都不发生。
#[test]
fn a_command_the_person_stopped_says_so_and_wakes_the_model() {
    let fake = commands(vec![bg("trap '' TERM; echo 起来了; sleep 300"), bg("sleep 300")]);
    let mut r = rig("j-person", &fake, false);
    let (s, other) = (r.new_session(), r.new_session());
    r.turn(s, "跑两条");
    let line = r.log_lines(s).iter().position(|l| l.contains(r#""job":"j1""#)).unwrap();
    while !matches!(r.core.job_output(s, line as u32, &mut Vec::new(), &mut String::new()), Some(false)) || std::fs::read(r.job_file(s, 1)).unwrap().is_empty() {
        r.idle_for(10);
    }
    r.core.stop_jobs(other, (1, 1), Some(false), &mut r.lp);
    r.core.stop_jobs(s, (9, 9), Some(false), &mut r.lp);
    r.idle_for(100);
    assert!(r.core.jobs.len() == 2 && r.ends(s) == 1);
    r.core.stop_jobs(s, (1, 1), Some(false), &mut r.lp);
    r.core.stop_jobs(s, (1, 1), Some(false), &mut r.lp);
    r.pump_ends(s, 2);
    let want = "<command-ended job=\"j1\" title=\"跑一下😀\" reason=\"stopped\">\nThe user stopped this.\nRan for N ms.\nOutput:\n起来了\n</command-ended>\n";
    let got = r.reports(s);
    assert_eq!((got.len(), got[0].1.as_str()), (1, want));
    assert!(got[0].2.contains(r#""job":"j1","title":"跑一下😀","reason":"stopped","ms":"#), "{}", got[0].2);
    assert!(last_message(fake.bodies().last().unwrap()).1.contains("The user stopped this."));
    // 另一条照样在跑。
    assert_eq!(r.core.jobs.iter().map(|j| j.n).collect::<Vec<_>>(), [2]);
    assert_eq!(r.core.standing(s).0, 1);
    assert!(r.core.works(s) && !r.core.active(), "后台命令不算 AI 在工作");
    // 模型自己停过、还没收尾的，人再停一次也不叫醒它。
    r.core.jobs.iter_mut().find(|j| (j.session, j.n) == (s.0, 2)).unwrap().quiet = true;
    r.core.stop_jobs(s, (2, 2), Some(false), &mut r.lp);
    r.idle_for(100);
    assert_eq!((r.core.standing(s).0, r.core.sessions[s.0 as usize].notes.len(), r.core.busy(s), r.ends(s)), (0, 1, false, 2));
}

/// `/stop`：回合、后台命令、挂着的定时都停下，排着的话交回给头；不自己开回合，下一句话的请求里说是人停的。别的会话的照跑。
#[test]
fn stopping_everything_ends_the_turn_its_commands_and_the_wakeup() {
    let args = [bg("trap '' TERM; echo 起来了😀; sleep 300"), wake_args("100000", "到点"), bg("sleep 300"), shell_args("echo $$ > front; echo 开始; sleep 300", "")];
    let fake = serve(move |_, n| {
        let calls: Vec<_> = args.iter().map(|a| ("c", if a.contains("delay") { "schedule_wakeup" } else { "shell" }, a.as_str())).collect();
        Canned::whole(if n == 0 { call_reply(&calls) } else { text_reply("知道了") })
    });
    let mut r = rig("j-all", &fake, false);
    let (s, other) = (r.new_session(), r.new_session());
    let kept = spawn(&mut r, other, "sleep 300");
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"开始\\n\"")));
    until("第一条写了", || !std::fs::read(r.job_file(s, 1)).unwrap().is_empty() || { r.idle_for(10); false });
    let front: u32 = std::fs::read_to_string(r.dir.join("work/front")).unwrap().trim().parse().unwrap();
    let pids: Vec<u32> = [2, 4].iter().map(|&l| group(&r.output(s, l))).chain([front]).collect();
    r.core.prompt(s, "排着的话", &mut r.lp);
    assert!(r.core.standing(s).0 == 2 && r.core.standing(s).1.is_some() && pids.iter().all(|&p| alive(p)));
    assert!(r.core.stop(s, &mut r.lp));
    r.pump_ends(s, 1);
    // 后台命令停了的更新和它在同一批事件里，先后不定。
    assert!(r.seen.iter().any(|l| l == "0 end Cancelled -"), "{:#?}", r.seen);
    r.idle_for(200);
    assert!(!r.core.busy(s) && r.ends(s) == 1 && r.core.standing(s) == (0, None) && !r.lp.armed(K_WAKE | s.0));
    pids.iter().for_each(|&p| r.reaped(p));
    assert!(alive(kept));
    assert_eq!((r.core.take_back(s).flat(), fake.bodies().len(), r.reports(s).len()), ("排着的话".into(), 1, 0));
    // 没有可停的了。
    let before = r.log_lines(s);
    assert!(!r.core.stop(s, &mut r.lp));
    r.idle_for(50);
    assert_eq!(r.log_lines(s), before);
    r.turn(s, "接着做");
    let form = |n, out| format!("<command-ended job=\"j{n}\" title=\"跑一下😀\" reason=\"stopped\">\nThe user stopped this.\nRan for N ms.\nOutput{out}</command-ended>\n");
    // 哪一条先收完不一定。
    let mut got: Vec<String> = r.reports(s).into_iter().map(|t| t.1).collect();
    got.sort();
    assert_eq!(got, [form(1, ":\n起来了😀\n"), form(2, ": 0 characters.\n")]);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines[before.len()..]), ["user", "user", "user", "user", "assistant", "end"]);
    assert_eq!((field(&lines[before.len()], &["text"]), fake.bodies().len()), ("接着做".into(), 2));
    assert_eq!(field(&lines[before.len() + 3], &["text"]), "<scheduled-task id=\"t1\" reason=\"stopped\">\nThe user stopped this.\n</scheduled-task>\n");
}

/// 回合之外的几种：只有后台命令、只有定时、刚结束或者刚到点还没交给模型的，停了都不再叫醒它，下一次请求带上该带的；什么都没有的说没有。
#[test]
fn stopping_everything_while_idle_leaves_nothing_that_wakes_the_model() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("j-all-idle", &fake, false);
    let s = r.new_session();
    assert!(!r.core.stop(s, &mut r.lp));
    for (what, want) in [("跑着", "reason=\"stopped\">\nThe user stopped this.\n"), ("定时", ""), ("刚结束", "reason=\"exited\">\nExit status 3.\n"), ("刚到点", "到点了😀\n</scheduled-task>")] {
        match what {
            "跑着" => drop(spawn(&mut r, s, "sleep 300")),
            "刚结束" => {
                let pid = spawn(&mut r, s, "exec >&-; exit 3");
                until("它退出", || state(pid) == Some('Z'));
                while !r.core.jobs.is_empty() {
                    round(&mut r, s, &[ev::SIGNAL | sys::SIGCHLD as u32, K_JOB | pid]);
                }
            }
            _ => {
                r.core.sessions[0].wake = Some(Wake { id: 1, given: 0, at: 1, prompt: "到点了😀".into(), pace: Pace::Once, why: String::new() });
                r.lp.timer(100_000, K_WAKE | s.0);
                if what == "刚到点" {
                    r.lp.timer_del(K_WAKE | s.0);
                    round(&mut r, s, &[K_WAKE]);
                }
            }
        }
        let (n, ends) = (fake.bodies().len(), r.ends(s));
        assert!(r.core.stop(s, &mut r.lp), "{what}");
        r.idle_for(100);
        assert!(!r.core.busy(s) && r.core.standing(s) == (0, None) && !r.lp.armed(K_WAKE | s.0), "{what}");
        assert_eq!((fake.bodies().len(), r.ends(s)), (n, ends), "{what}：没有自己开回合");
        r.turn(s, "说一句");
        let last = last_message(fake.bodies().last().unwrap()).1;
        assert!(if want.is_empty() { last == "说一句" } else { last.contains(want) }, "{what}：{last}");
    }
}

/// 叫停和命令自己结束、到了时限撞在同一批事件里：它后面的调用不再开始，它也不挪到后台去。
#[test]
fn nothing_starts_between_being_stopped_and_the_turn_ending() {
    for timed in [false, true] {
        let first = if timed { shell_args("sleep 300", r#","timeout":100"#) } else { shell_args("true", "") };
        let later = bg("touch later; sleep 300");
        let wake = wake_args("100000", "到点");
        let fake = serve(move |_, _| Canned::whole(call_reply(&[("c1", "shell", &first), ("c2", "schedule_wakeup", &wake), ("c3", "shell", &later)])));
        let mut r = rig("j-all-race", &fake, false);
        let s = r.new_session();
        r.core.prompt(s, "跑", &mut r.lp);
        r.pump(started);
        let St::Tool(run) = &r.core.sessions[0].st else { panic!("命令没有在跑") };
        let pid = run.sh.as_ref().unwrap().pid();
        if !timed {
            until("它退出", || state(pid) == Some('Z'));
        }
        assert!(r.core.stop(s, &mut r.lp));
        round(&mut r, s, &[if timed { K_TIME } else { ev::SIGNAL | sys::SIGCHLD as u32 }]);
        r.pump(ended);
        assert_eq!(r.seen.last().unwrap(), "0 end Cancelled -");
        assert!(r.core.jobs.is_empty() && r.core.standing(s) == (0, None) && !r.dir.join("work/later").exists(), "{timed}");
        r.reaped(pid);
        let lines = r.log_lines(s);
        assert_eq!(kinds(&lines), ["user", "assistant", "tool", "tool", "tool", "end"]);
        let said: Vec<String> = lines[2..5].iter().map(|l| field(l, &["output"])).collect();
        assert_eq!(said, [if timed { prompt::CANCELLED_RUNNING } else { "No output\n" }, prompt::CANCELLED_BEFORE, prompt::CANCELLED_BEFORE], "{timed}");
        // 正在跑的、没有轮到的都记着是打断的，重开以后也认得；自己做完的不记。
        assert_eq!([2, 3, 4].map(|i| field(&lines[i], &["cancelled"]) == "true"), [timed, true, true], "{timed}");
        r.same_reopened(s);
    }
}

/// 界面列后台命令用的几样：都照索引认，在跑的、回报进了日志的、回报还排着的、重开以后的都对；命令的原文是它自己的那一条。
#[test]
fn the_head_can_list_every_background_command_and_how_it_ended() {
    let fake = commands(vec![shell_args("echo 前台", ""), bg("echo 甲😀; exit 3"), bg("sleep 300"), bg("sleep 400")]);
    let mut r = rig("j-list", &fake, false);
    let s = r.new_session();
    assert!(r.core.jobs(s).is_empty());
    r.turn(s, "跑几条");
    if r.reports(s).is_empty() {
        r.pump_reports(1);
        r.pump(|seen| seen.last().is_some_and(|l| l.contains(" end ")));
    }
    let list = |r: &Rig, s| r.core.jobs(s).iter().map(|j| (j.n, j.since.is_some(), r.core.job_command(s, j.line))).collect::<Vec<_>>();
    let want = |on| vec![(1, false, "echo 甲😀; exit 3".into()), (2, on, "sleep 300".into()), (3, on, "sleep 400".into())];
    assert_eq!(list(&r, s), want(true));
    let how = |r: &Rig, s, n: usize| {
        let raw = r.core.job_report(s, r.core.jobs(s)[n].report);
        ["job", "reason", "exit"].map(|k| field(&raw, &[k])).join(" ")
    };
    assert_eq!(how(&r, s, 0), "j1 exited 3");
    // 重开：两条没有回报的补上了，还没进日志，排在日志后面。说一句话以后进了日志，说的一样。
    let s = r.reopen(s);
    assert_eq!(list(&r, s), want(false));
    let len = r.core.log(s).len();
    assert_eq!(r.core.jobs(s).iter().map(|j| j.report >= len).collect::<Vec<_>>(), [false, true, true]);
    let ended = [how(&r, s, 0), how(&r, s, 1), how(&r, s, 2)];
    assert_eq!(ended[1..], ["j2 aborted <none>", "j3 aborted <none>"]);
    r.turn(s, "接着做");
    assert!(r.core.jobs(s).iter().all(|j| j.report < r.core.log(s).len()));
    assert_eq!([how(&r, s, 0), how(&r, s, 1), how(&r, s, 2)], ended);
}

/// 头照 [`Core::awaits`] 决定要不要留下来等：命令没了、回报的那一轮还没有开的空当里，也不能说没有事了。
#[test]
fn a_session_has_something_to_do_until_its_background_work_is_answered() {
    let fake = commands(vec![bg("while [ ! -e go ]; do sleep 0.01; done; echo 好了😀")]);
    let mut r = rig("j-awaits", &fake, false);
    let s = r.new_session();
    assert!(!r.core.awaits(s) && !r.core.awaits(SessionId(9)));
    r.turn(s, "放到后台😀");
    assert!(!r.core.busy(s) && r.core.awaits(s));
    r.go();
    let over = |seen: &[String]| seen.iter().filter(|l| l.starts_with("0 end ")).count() == 2;
    r.spin(|core, seen| {
        assert!(core.awaits(s) || over(seen), "还没有回报就没有事了：{seen:#?}");
        over(seen)
    });
    assert!(!r.core.awaits(s));
}

#[test]
fn only_the_exact_group_counts_as_being_stopped() {
    for (args, hit) in [
        ("{\"command\":\"kill -- -1234\"}", true),
        ("kill -- -1234; echo 😀", true),
        ("sleep 1; kill -- -1234 && true", true),
        ("kill -- -99; kill -- -1234", true),
        ("kill -- -12345", false),
        ("kill -- -123", false),
        ("kill -- -91234", false),
        ("kill -- -", false),
        ("kill -- -x1234", false),
        ("kill -- 1234", false),
        ("kill -9 1234", false),
        ("kill -- -99999999999999999999999999991234", false),
        ("中文kill -- -", false),
        ("", false),
    ] {
        assert_eq!(super::super::jobs::kills(args, 1234), hit, "{args}");
    }
}

#[test]
fn a_kill_in_another_session_does_not_count() {
    let start = bg(&wait_for("go"));
    let fake = serve(move |req, _| {
        let body = body_of(req);
        Canned::whole(match (body.contains("tool_call_id"), body.contains("我是乙")) {
            (true, _) => text_reply("好"),
            (_, true) => calls(&[shell_args(&body[body.find("kill -- -").unwrap()..body.find("。").unwrap()], "")]),
            _ => calls(std::slice::from_ref(&start)),
        })
    });
    let mut r = rig("j-stop-other", &fake, false);
    let (a, b) = (r.new_session(), r.new_session());
    r.turn(a, "我是甲");
    let pid = group(&r.output(a, 2));
    r.core.prompt(b, &format!("我是乙，执行 kill -- -{pid}。"), &mut r.lp);
    // 停它的不是启动它的那个会话：启动它的不知道，要叫醒。
    r.pump_ends(a, 2);
    assert!(r.reports(a)[0].1.contains("reason=\"exited\">\nKilled by signal 15.\n") && r.reports(b).is_empty());
}

#[test]
fn interrupting_a_turn_leaves_background_commands_running() {
    let fake = commands(vec![bg(&format!("{}; echo 后台的😀", wait_for("go"))), shell_args("echo $$ > front; echo 开始; sleep 300", "")]);
    let mut r = rig("j-cancel", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"开始\\n\"")));
    let front: u32 = std::fs::read_to_string(r.dir.join("work/front")).unwrap().trim().parse().unwrap();
    let back = group(&r.output(s, 2));
    r.core.cancel(s, &mut r.lp);
    r.pump_ends(s, 1);
    r.reaped(front);
    assert!(alive(back));
    r.go();
    r.pump_ends(s, 2);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "tool", "tool", "end", "user", "assistant", "end"]);
    assert_eq!(r.reports(s).len(), 1);
}

#[test]
fn a_turn_a_report_opened_cannot_be_withdrawn() {
    let start = bg("true");
    let fake = serve(move |req, n| match n {
        0 => Canned::whole(calls(std::slice::from_ref(&start))),
        _ if body_of(req).contains("<command-ended") => Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true },
        _ => Canned::whole(text_reply("好")),
    });
    let mut r = rig("j-withdraw", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump(|_| fake.requests.lock().unwrap().iter().any(|q| body_of(q).contains("<command-ended")));
    let n = r.ends(s) + 1;
    r.core.cancel(s, &mut r.lp);
    r.pump_ends(s, n);
    let before = r.log_lines(s);
    assert!(r.core.withdraw(s, &mut r.lp).is_none());
    assert_eq!(r.log_lines(s), before);
}

#[test]
fn each_session_gets_its_own_reports_and_numbers() {
    let fake = serve(|req, _| {
        let body = body_of(req);
        Canned::whole(if body.contains("tool_call_id") { text_reply("好") } else { calls(&[bg(if body.contains("我是乙") { "sleep 0.3; echo 乙的" } else { "sleep 0.2; echo 甲的" })]) })
    });
    let mut r = rig("j-two", &fake, false);
    let (a, b) = (r.new_session(), r.new_session());
    r.core.prompt(a, "我是甲", &mut r.lp);
    r.core.prompt(b, "我是乙", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 4);
    for (s, out) in [(a, "甲的"), (b, "乙的")] {
        let got = r.reports(s);
        assert!(got.len() == 1 && got[0].0 == "j1" && got[0].1.contains(&format!("Output:\n{out}\n")), "{got:?}");
        assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "tool", "assistant", "end", "user", "assistant", "end"]);
    }
}

#[test]
fn dropping_the_core_stops_and_reaps_every_background_command() {
    let fake = commands((1..=3).map(|n| bg(&format!("sleep 300 & echo $! > kid{n}; sleep 300"))).collect());
    let mut r = rig("j-exit", &fake, false);
    let s = r.new_session();
    r.turn(s, "跑");
    let pids: Vec<u32> = (2..5).map(|i| group(&r.output(s, i))).collect();
    let work = r.dir.join("work");
    let kid = |n: u32| std::fs::read_to_string(work.join(format!("kid{n}"))).ok().and_then(|s| s.trim().parse::<u32>().ok());
    until("孙进程都起来了", || (1..=3).all(|n| kid(n).is_some()));
    assert!(pids.iter().all(|&p| alive(p)));
    drop(r);
    until("都收走了", || {
        sys::reap();
        pids.iter().all(|&p| state(p).is_none())
    });
    until("孙进程也没了", || (1..=3).all(|n| !alive(kid(n).unwrap())));
}

/// 命令手里没有这边打开的文件：会话日志的锁不会跟着它留下来，程序没了还有命令在跑，会话照样打得开。
#[test]
fn a_command_holds_none_of_our_files() {
    let look = if cfg!(target_os = "macos") { "/usr/sbin/lsof -a -p $$ -d 0-255 -F n" } else { "readlink /proc/$$/fd/*" };
    let fake = commands(vec![shell_args(look, "")]);
    let mut r = rig("j-files", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump_ends(s, 1);
    let held = field(&r.log_lines(s)[2], &["output"]);
    assert!(held.contains("/dev/null\n") && !held.contains("j-files"), "{held}");
}

#[test]
fn commands_that_were_running_when_the_program_went_away_are_reported_once_with_the_next_request() {
    let first = [bg("echo 走完了"), bg("echo 没走完; sleep 300"), bg("sleep 300").replace("跑一下😀", r#"看\"着\"😀"#)];
    let fake = serve(move |req, n| {
        let body = body_of(req);
        let ask = body.rfind("再跑一条").is_some_and(|at| !body[at..].contains("tool_call_id"));
        Canned::whole(if n == 0 { calls(&first) } else if ask { calls(&[bg("true")]) } else { text_reply("好") })
    });
    let mut r = rig("j-reopen", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    // 说完以后还可能来别的命令的输出，所以不要求结束是最后一行。
    let answered = |seen: &[String], what: &str| seen.iter().position(|l| l.contains(what)).is_some_and(|k| seen[k..].iter().any(|l| l.contains(" end ")));
    r.pump(|seen| answered(seen, " user \"<command-ended"));
    let bits = |r: &Rig, s: SessionId| r.core.log(s).entries().iter().map(|e| (e.kind, e.flags)).collect::<Vec<_>>();
    // 第二条的输出也读进了文件，程序才没的。
    while std::fs::read(r.job_file(s, 2)).unwrap().is_empty() {
        r.idle_for(10);
    }
    let (before, flags, sent, seen) = (r.log_lines(s), bits(&r, s), fake.bodies().len(), r.seen.len());
    // 重开：不说话就什么都不发生，日志也不变；有别的事推它一下也不自己开回合。
    let s = r.reopen(s);
    round(&mut r, s, &[K_KICK]);
    r.idle_for(200);
    assert!(!r.core.busy(s) && r.seen.len() == seen && fake.bodies().len() == sent);
    assert_eq!((r.log_lines(s), bits(&r, s)), (before.clone(), flags));
    // 说一句话：只补没有回报的那两条，在人说的后面。
    r.turn(s, "接着做");
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines[before.len()..]), ["user", "user", "user", "assistant", "end"]);
    let two = [
        "<command-ended job=\"j2\" title=\"跑一下😀\" reason=\"aborted\">\n</command-ended>\n",
        "<command-ended job=\"j3\" title=\"看\\u0022着\\u0022😀\" reason=\"aborted\">\n</command-ended>\n",
    ];
    let got = r.reports(s);
    assert_eq!(got.iter().map(|x| x.1.as_str()).skip(1).collect::<Vec<_>>(), two);
    assert!(got[2].2.contains(r#"</command-ended>\n","job":"j3","title":"看\"着\"😀","reason":"aborted","at":"#), "{}", got[2].2);
    let (role, content) = last_message(fake.bodies().last().unwrap());
    assert!(role == "user" && content.ends_with(&format!("接着做\n{}{}", two[0], two[1])), "{content}");
    // 再开一次：都回报过了。新的一条接着往下编号，不用人删掉了文件的那个号；那个名字的文件已经有了就再往上。
    std::fs::remove_file(r.job_file(s, 1)).unwrap();
    let s = r.reopen(s);
    assert!(r.core.sessions[s.0 as usize].notes.is_empty());
    std::fs::write(r.job_file(s, 4), "别人的😀").unwrap();
    r.core.prompt(s, "再跑一条", &mut r.lp);
    r.pump(|seen| answered(seen, "job=\\\"j5\\\""));
    assert_eq!(std::fs::read(r.job_file(s, 2)).unwrap(), "没走完\n".as_bytes());
    assert_eq!((std::fs::read(r.job_file(s, 4)).unwrap(), std::fs::read(r.job_file(s, 5)).unwrap()), ("别人的😀".into(), vec![]));
}

#[test]
fn quiet_background_commands_never_wake_the_loop() {
    let fake = commands((0..50).map(|_| bg("sleep 300")).collect());
    let mut r = rig("j-idle", &fake, false);
    let s = r.new_session();
    r.turn(s, "跑五十条");
    assert_eq!(r.core.jobs.len(), 50);
    // 起一条就看一遍输出有没有太多，看完叫一声：机器忙的时候，三百毫秒里不一定看得完。
    disk::wait();
    r.idle_for(300);
    let wakes = r.lp.wakes;
    r.idle_for(1000);
    // 只有这条测试自己的那个定时器。
    assert_eq!(r.lp.wakes - wakes, 1);
}

/// 界面要的两样：有新输出、结束了各报一声，说的是启动它的那一行；输出的最后一截随时读得到，结束以后、重开以后也一样。
#[test]
fn the_head_hears_about_output_and_can_read_the_end_of_it() {
    // 第一截停在「前」字的头一个字节后面。
    let fake = commands(vec![shell_args("echo 前台", ""), bg(&format!(r"printf '第一行\n\345'; {}; printf '\211\215一半😀\n'", wait_for("go")))]);
    let mut r = rig("j-head", &fake, false);
    let s = r.new_session();
    r.turn(s, "跑两条");
    // 启动的那一条结果不一定在第 2 行后面：照日志找。
    let line = r.log_lines(s).iter().position(|l| l.contains(r#""job":"j1""#)).unwrap() as u32;
    let read = |r: &Rig, s, line| {
        let (mut buf, mut out) = (Vec::new(), String::new());
        r.core.job_output(s, line, &mut buf, &mut out).map(|more| (out, more))
    };
    let (new, over) = ("0 job j1 false".to_owned(), "0 job j1 true".to_owned());
    // 有的 `printf` 一个字节一个字节地写：等这一截都到了再看。
    let file = r.job_file(s, 1);
    r.pump(|seen| seen.contains(&new) && std::fs::read(&file).is_ok_and(|all| all.ends_with(b"\n\xe5")));
    assert_eq!(read(&r, s, line), Some(("第一行\n".into(), false)), "没写全的半个字不交");
    let runs = |r: &Rig, s| (0..r.core.log(s).len() as u32).filter(|&l| r.core.job_running(s, l) == Some(1)).collect::<Vec<_>>();
    assert_eq!(runs(&r, s), [line]);
    r.go();
    r.pump_ends(s, 2);
    let at = |what: &str| r.seen.iter().position(|l| l.contains(what)).unwrap();
    assert!(at(&over) < at("user \"<command-ended") && r.seen.iter().filter(|l| **l == over).count() == 1, "{:#?}", r.seen);
    let whole = Some(("第一行\n前一半😀\n".to_string(), false));
    assert_eq!((read(&r, s, line), runs(&r, s)), (whole.clone(), vec![]));
    let s = r.reopen(s);
    assert_eq!((read(&r, s, line), runs(&r, s)), (whole, vec![]));
    // 只交最后一截（`tool.recent_kb`），从一个字的开头起；有二进制的不交字；没有启动后台命令的那几行、文件没了的，什么都没有。
    let file = r.job_file(s, 1);
    let long: String = (0..500).map(|i| format!("第{i}行很长，")).collect();
    std::fs::write(&file, &long).unwrap();
    let (out, more) = read(&r, s, line).unwrap();
    assert!(more && out.len() <= 4096 && out.len() > 4090 && long.ends_with(&out), "{}", out.len());
    let _back = Back;
    opt::RECENT_KB.set(1);
    let (out, more) = read(&r, s, line).unwrap();
    assert!(more && out.len() <= 1024 && out.len() > 1018 && long.ends_with(&out), "{}", out.len());
    opt::RECENT_KB.set(64);
    assert_eq!(read(&r, s, line), Some((long, false)));
    std::fs::write(&file, "一行\0\n").unwrap();
    assert_eq!(read(&r, s, line), Some((String::new(), false)));
    let lines = r.log_lines(s);
    assert!((0..lines.len()).filter(|&l| !lines[l].contains(r#""job":"#)).all(|l| read(&r, s, l as u32).is_none()));
    std::fs::remove_file(&file).unwrap();
    assert_eq!(read(&r, s, line), None);
}

/// 日志在外面多出一行，行号都往后挪：还在跑的那条照样认得，它的输出照样读得到，结束也报得对。
#[test]
fn a_command_still_running_is_known_by_its_number_when_the_log_was_changed() {
    let three = [shell_args("echo 前台", ""), bg(&format!("echo 开头; {}; echo 结尾😀", wait_for("go"))), bg("sleep 300")];
    // 另一个会话也有一条 j1，已经结束了：各认各的。
    let fake = serve(move |req, _| {
        let body = body_of(req);
        Canned::whole(if body.contains("tool_call_id") { text_reply("知道了") } else if body.contains("跑三条") { calls(&three) } else { calls(&[bg("echo 就完")]) })
    });
    let mut r = rig("j-shift", &fake, false);
    let (s, other) = (r.new_session(), r.new_session());
    r.turn(s, "跑三条");
    r.core.prompt(other, "跑一条", &mut r.lp);
    r.pump_reports(1);
    let runs = |r: &Rig, s| (0..r.core.log(s).len() as u32).filter_map(|l| Some((l, r.core.job_running(s, l)?))).collect::<Vec<_>>();
    assert_eq!((runs(&r, s), runs(&r, other)), (vec![(3, 1), (4, 2)], vec![]));
    assert_eq!((r.core.standing(s), r.core.standing(other)), ((2, None), (0, None)), "条数各数各的会话");
    let path = r.core.sessions[s.0 as usize].dir.join("log.jsonl");
    let log = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{{\"k\":\"谁加的一行\"}}\n{log}")).unwrap();
    r.turn(s, "再说一句");
    assert_eq!(runs(&r, s), [(4, 1), (5, 2)]);
    r.go();
    r.pump_reports(2);
    let (mut buf, mut out) = (Vec::new(), String::new());
    assert_eq!(r.core.job_output(s, 4, &mut buf, &mut out), Some(false));
    assert_eq!((out.as_str(), runs(&r, s), r.core.standing(s)), ("开头\n结尾😀\n", vec![(5, 2)], (1, None)));
    assert!(r.seen.contains(&"0 job j1 true".to_owned()));
}

/// 硬盘停着的时候：命令不停输出，只收一点就不收了，它停在自己的写上，循环也不转；读得到的是收下的最后一截。
/// 硬盘好了以后文件一个字节不少。
#[test]
fn with_the_disk_stuck_a_background_command_waits_in_its_pipe() {
    let all: String = (1..=100_000).map(|i| format!("{i} 中文和表情😀\n")).collect();
    let fake = commands(vec![bg(&format!("{}; cat all; echo 写完了😀", wait_for("go")))]);
    let mut r = rig("j-stuck", &fake, false);
    std::fs::write(r.dir.join("work/all"), &all).unwrap();
    let s = r.new_session();
    r.turn(s, "跑");
    let file = r.job_file(s, 1);
    let stuck = disk::tests::stall();
    r.go();
    let mut most = 0;
    let mut spin = |r: &mut Rig, ms| {
        let until = fmt::mono_ms() + ms;
        r.lp.timer(ms, TICK);
        r.spin(|core, _| {
            most = most.max(core.jobs[0].bytes);
            fmt::mono_ms() >= until
        });
    };
    spin(&mut r, 700);
    let wakes = r.lp.wakes;
    spin(&mut r, 300);
    assert_eq!(r.lp.wakes - wakes, 1, "等着的时候不转");
    // 队列的上限（弄停它的那一段也算在里面），加上过线的那一块。
    assert!((24 * 1024..48 * 1024).contains(&most), "收了 {most} 字节");
    let (mut buf, mut out) = (Vec::new(), String::new());
    assert_eq!(r.core.job_output(s, 2, &mut buf, &mut out), Some(true));
    let got = &all.as_bytes()[..most as usize];
    assert!(out.len() > 4000 && got.windows(out.len()).rev().take(5).any(|w| w == out.as_bytes()), "{out}");
    assert_eq!(std::fs::read(&file).unwrap(), b"");
    drop(stuck);
    r.pump_reports(1);
    assert!(std::fs::read_to_string(r.job_file(s, 1)).unwrap() == all + "写完了😀\n");
    assert!(r.reports(s)[0].1.ends_with("中文和表情😀\n写完了😀\n</command-ended>\n"));
}

/// 硬盘停着的时候命令结束了：它留在管道里的照样收下，回报不等写完，里面是全部输出的最后一截。
#[test]
fn with_the_disk_stuck_the_report_does_not_wait() {
    let all: String = (1..=3500).map(|i| format!("{i} 中文和表情😀\n")).collect();
    let fake = commands(vec![bg(&format!("{}; cat all; echo 最后一行😀", wait_for("go")))]);
    let mut r = rig("j-stuck-end", &fake, false);
    std::fs::write(r.dir.join("work/all"), &all).unwrap();
    let s = r.new_session();
    r.turn(s, "跑");
    let file = r.job_file(s, 1);
    let stuck = disk::tests::stall();
    r.go();
    let last = format!("of {} characters (all of it in {}):\n", all.chars().count() + 6, file.display());
    r.spin(|_, seen| seen.iter().any(|l| l.contains(" user \"<command-ended") && l.contains(&*format!("{last:?}").trim_matches('"')) && l.contains("最后一行😀\\n</command-ended>")));
    // 命令已经没了，还没写进去的照样读得到。
    let (mut buf, mut out) = (Vec::new(), String::new());
    assert_eq!((r.core.jobs.len(), r.core.job_output(s, 2, &mut buf, &mut out)), (0, Some(true)));
    assert!(out.len() > 4000 && out.ends_with("中文和表情😀\n最后一行😀\n"), "{out}");
    assert_eq!(std::fs::read(&file).unwrap(), b"");
    drop(stuck);
    r.pump_ends(s, 2);
    assert!(std::fs::read_to_string(r.job_file(s, 1)).unwrap() == all + "最后一行😀\n");
}

/// 宿主在一批调用前后各看一眼（[`conf::Watch`]）：这一批都有了结果才问它第二次，它说的几件夹在这一批和下一次请求中间，不进请求；没有看上的一件不问。
/// 被打断的、挪到后台的也说；撤回以后还在，这一轮不算是撤到了中间。不留在硬盘上的会话不看。
#[test]
fn what_the_host_saw_change_around_the_calls_is_noted_for_the_person() {
    fn watch(cwd: &Path, args: &str, was: Option<&str>) -> Option<String> {
        let now = std::fs::read_to_string(cwd.join("看着的")).unwrap_or_default();
        match was {
            None => args.contains("看着的").then_some(now),
            Some(was) => Some(if was == now { String::new() } else { format!("{{\"key\":\"从\",\"fields\":{{\"was\":\"{was}\"}}}}\n{{\"key\":\"到\",\"fields\":{{\"now\":\"{now}\"}}}}\n") }),
        }
    }
    let fake = serve(move |req, _| {
        let said = last_message(&body_of(req)).1;
        let one = |c: &str| shell_args(c, "");
        Canned::whole(match said.rsplit('\n').next().unwrap() {
            "两条" => calls(&[one("printf 甲 > 看着的"), one("printf 乙😀 > 看着的")]),
            "没碰" => calls(&[one("true")]),
            "没变" => calls(&[one("cat 看着的")]),
            "停下" => calls(&[one("printf 丙 > 看着的; echo 写好了; sleep 300")]),
            "后台" => calls(&[shell_args("printf 丁 > 看着的; sleep 0.2", ",\"run_in_background\":true")]),
            _ => text_reply("知道了"),
        })
    });
    let mut r = rig("j-watch", &fake, false);
    r.core.conf.watch = Some(watch);
    let s = r.chat("两条");
    let kinds = |r: &Rig| r.log_lines(s).iter().map(|l| if l.starts_with("{\"k\":\"note\"") { field(l, &["said", "key"]) + &field(l, &["said", "fields", "was"]) + &field(l, &["said", "fields", "now"]) } else { field(l, &["k"]) }).collect::<Vec<_>>();
    assert_eq!(kinds(&r), ["user", "assistant", "tool", "tool", "从<none>", "到<none>乙😀", "assistant", "end"], "{:#?}", r.log_lines(s));
    assert!(r.log_lines(s)[4].contains("\"at\":"));
    r.same_reopened(s);
    let n = kinds(&r).len();
    r.talk(s, "没碰");
    r.talk(s, "没变");
    assert!(kinds(&r)[n..].iter().all(|k| !k.starts_with(['从', '到'])), "{:?}", kinds(&r));
    assert!(fake.bodies().iter().all(|b| !b.contains("fields") && !b.contains("\"从\"")));
    // 打断了的：命令的结果后面、结束以前。
    let n = kinds(&r).len();
    r.core.prompt(s, "停下", &mut r.lp);
    r.spin(|core, _| std::fs::read_to_string(core.sessions[0].cwd.join("看着的")).is_ok_and(|t| t == "丙"));
    r.core.halt(s, &mut r.lp);
    r.spin(|core, _| !core.busy(s));
    disk::wait();
    assert_eq!(kinds(&r)[n..], ["user", "assistant", "tool", "从乙😀<none>", "到<none>丙", "end"]);
    r.same_reopened(s);
    let n = kinds(&r).len();
    assert!(r.undo(s).is_some());
    r.talk(s, "接着说😀");
    disk::wait();
    let after = kinds(&r);
    assert_eq!((after[n - 3..n - 1].to_vec(), after.last().unwrap().as_str()), (vec!["从乙😀<none>".into(), "到<none>丙".into()], "end"), "撤回不改写日志");
    r.same_reopened(s);
    r.core.conf.ephemeral = true;
    let n = kinds(&r).len();
    r.talk(s, "两条");
    assert!(kinds(&r)[n..].iter().all(|k| !k.starts_with('从')));
}

/// 交给看门的几组，照写进管道里的算：不管怎么没的，后台命令没了就去掉，一条都没有了，那一头也关上。前台命令不交。
#[test]
fn whatever_ends_a_background_command_the_guard_lets_go_of_it() {
    use std::io::Read;
    let (mut read, write) = std::io::pipe().unwrap();
    let fake = commands(vec![shell_args("while [ ! -e go ]; do sleep 0.02; done", r#","timeout":300"#), shell_args("echo 前台的😀", "")]);
    let mut r = rig("j-guard", &fake, false);
    let line = guard::line(write.into(), 0);
    r.core.line = Arc::downgrade(&line);
    let s = r.new_session();
    r.turn(s, "跑");
    let moved = group(&r.output(s, 2));
    let mut line = Some(line);
    let more: Vec<u32> = (0..8).map(|k| spawn(&mut r, s, if k == 0 { "exit 3" } else { "sleep 300 & sleep 300" })).collect();
    // 最后一条交出去以后，只有它们拿着。
    line.take();
    let mut held: Vec<i32> = Vec::new();
    let mut now = |want: &[u32]| {
        let mut got = [0; 4096];
        // 没有写来的，要红，不能一直等着。
        assert!(guard::heard(&read), "没有写来");
        let n = read.read(&mut got).unwrap();
        for l in core::str::from_utf8(&got[..n]).unwrap().lines() {
            let g: i32 = l.parse().unwrap();
            if g > 0 { held.push(g) } else { held.swap_remove(held.iter().position(|&h| h == -g).expect("没有交过的")); }
        }
        held.sort();
        let mut want: Vec<i32> = want.iter().map(|&p| p as i32).collect();
        want.sort();
        assert_eq!(held, want);
    };
    let gone = |r: &mut Rig, pid: u32| r.pump(|_| { sys::reap(); state(pid).is_none() });
    // 自己结束的。
    gone(&mut r, more[0]);
    now(&[&[moved][..], &more[1..]].concat());
    // 挪过来的也自己结束。
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    gone(&mut r, moved);
    now(&more[1..]);
    // AI 停的、别人停的。
    sys::kill_group(more[1]);
    gone(&mut r, more[1]);
    now(&more[2..]);
    // 到了时限。
    r.lp.timer(0, K_LIMIT | more[2]);
    gone(&mut r, more[2]);
    now(&more[3..]);
    // 人在面板里停的，`/undo` 丢掉的。
    let n = |r: &Rig, pid: u32| r.core.jobs.iter().find(|j| j.pid() == pid).unwrap().n;
    let at = n(&r, more[3]);
    r.core.stop_jobs(s, (at, at), Some(false), &mut r.lp);
    gone(&mut r, more[3]);
    now(&more[4..]);
    let at = n(&r, more[4]);
    r.core.stop_jobs(s, (at, at), None, &mut r.lp);
    now(&more[5..]);
    // 被别人收走了的。
    r.core.gone(more[5], None, &mut r.lp, &mut |_, _| {});
    now(&more[6..]);
    sys::kill_group(more[5]);
    // 程序退出。
    r.core.halt(s, &mut r.lp);
    now(&[]);
    assert!(guard::heard(&read), "那一头没有关上");
    assert_eq!(read.read(&mut [0; 4]).unwrap(), 0, "没有了，那一头却没有关上");
}

/// 看门的被人结束了：下一条后台命令起来时另起一个，在跑的几条都交给它。起不来的，命令照跑。
#[test]
fn a_guard_that_is_gone_does_not_hold_anything_up() {
    let fake = commands(vec![bg("sleep 300")]);
    let mut r = rig("j-guard-gone", &fake, false);
    let (read, write) = std::io::pipe().unwrap();
    drop(read);
    let line = guard::line(write.into(), 0);
    guard::until_unread(&line);
    r.core.line = Arc::downgrade(&line);
    let s = r.new_session();
    r.turn(s, "跑");
    assert!(alive(group(&r.output(s, 2))));
    assert_eq!(Arc::strong_count(&line), 1);
}

/// 前台的命令运行了一会儿（`tool.guard_after_ms`）就交给看门的，结束了去掉，各只一次；挪到后台的不再交一遍。结果、留下的进程、时限，和没有看门的时候一样。
#[test]
fn a_command_waited_for_is_handed_over_after_a_while_and_nothing_else_changes() {
    let setsid = crate::testkit::setsid(&fsx::test_dir("j-setsid-wait"));
    use std::io::Read;
    let args = [
        shell_args("nohup sleep 30 > /dev/null 2>&1 & sleep 0.3; echo 留了个后台😀", ""),
        shell_args("(sleep 30; echo 晚了) & sleep 0.3; exit 3", ""),
        shell_args("sleep 0.3; sleep 30 & echo 开头是等的，不说", ""),
        shell_args(&format!("{setsid} sleep 30 & echo $! >> away; sleep 0.4; echo 走远了"), ""),
        shell_args("sleep_() { sleep 0.3; }; sleep_; yes 很长的输出😀 | head -n 9000; kill -9 $$", ""),
        shell_args("sleep 30", r#","timeout":400"#),
        shell_args("echo 很快", ""),
        shell_args(&format!("echo 挪过去; sleep 30 & {}; exit 4", wait_for("go")), r#","timeout":400"#),
    ];
    let mut all = Vec::new();
    for guarded in [false, true] {
        let fake = commands(args.to_vec());
        let mut r = rig("j-front", &fake, false);
        opt::GUARD_AFTER_MS.set(100);
        let (mut read, write) = std::io::pipe().unwrap();
        let line = guard::line(write.into(), 0);
        if guarded {
            (r.core.conf.guard, r.core.line) = (Some(c"--guard"), Arc::downgrade(&line));
        }
        let s = r.new_session();
        let t0 = fmt::mono_ms();
        r.turn(s, "跑");
        assert!(fmt::mono_ms() - t0 >= 5 * 300 + 2 * 400, "时限提前了");
        let moved = group(&r.output(s, 9));
        r.go();
        r.pump_ends(s, 2);
        let mut outs: Vec<String> = r.log_lines(s).iter().filter(|l| field(l, &["k"]) == "tool").map(|l| field(l, &["output"])).collect();
        outs.push(r.reports(s)[0].1.clone());
        assert!(outs[5].ends_with("Stopped at the 400 ms timeout.\n") && outs[0].ends_with(shell::LEFT) && outs[1].ends_with(shell::LEFT) && !outs[2].contains(shell::LEFT), "{outs:#?}");
        // 人自己运行的。
        let n = r.ends(s) + 1;
        r.core.say(s, Said { text: "sleep 0.3; echo 自己的😀".into(), bang: true, ..Said::default() }, &mut r.lp);
        r.pump_ends(s, n);
        outs.push(field(r.log_lines(s).iter().rfind(|l| l.contains("<user-shell")).unwrap(), &["output"]));
        assert_eq!(outs[9], "自己的😀\n");
        assert_eq!(Arc::strong_count(&line), 1);
        drop(line);
        let mut told = String::new();
        read.read_to_string(&mut told).unwrap();
        let told: Vec<i32> = told.lines().map(|l| l.parse().unwrap()).collect();
        // 一条接一条：交一次、去一次，中间没有别的。很快的那一条没有。
        assert_eq!(told.len(), if guarded { 16 } else { 0 }, "{told:?}");
        assert!(told.chunks(2).all(|t| t[0] > 0 && t[0] == -t[1]), "{told:?}");
        assert!(!guarded || told[12] == moved as i32, "{told:?}");
        for away in std::fs::read_to_string(r.dir.join("work/away")).unwrap().lines() {
            crate::testkit::peek::end(away.parse().unwrap(), &r.dir);
        }
        // 路径、进程号每次不同。
        outs[7] = outs[7].replace(&moved.to_string(), "N");
        let dir = r.core.sessions[s.0 as usize].dir.to_string_lossy().into_owned();
        all.push(outs.iter().map(|o| o.split(&dir).collect::<String>()).collect::<Vec<_>>());
    }
    let ends = |o: &String| o.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect::<String>();
    for (k, (a, b)) in all[0].iter().zip(&all[1]).enumerate() {
        assert!(a == b, "{k}：{}\n{}", ends(a), ends(b));
    }
}

/// 交给看门的不改时限：门槛在时限以前、正好、以后都是写的那么久；到时限以前就挪不走、停不下。
#[test]
fn a_time_limit_is_as_long_with_a_guard() {
    for (after, told) in [(0, 4), (100, 4), (400, 2), (900, 2)] {
        let limit = r#","timeout":400"#;
        let fake = commands(vec![shell_args("sleep 30", limit), shell_args("echo 挪; sleep 30", limit)]);
        let mut r = rig("j-limit", &fake, false);
        opt::GUARD_AFTER_MS.set(after);
        let (read, write) = std::io::pipe().unwrap();
        let line = guard::line(write.into(), 0);
        (r.core.conf.guard, r.core.line) = (Some(c"--guard"), Arc::downgrade(&line));
        let s = r.new_session();
        let t0 = fmt::mono_ms();
        r.turn(s, "跑");
        let ms = fmt::mono_ms() - t0;
        assert!((800..1150).contains(&ms), "{after}：{ms}");
        assert!(r.output(s, 2).contains("Stopped at the 400 ms timeout") && r.output(s, 3).starts_with("Started"), "{after}");
        drop((r, line));
        assert_eq!(std::io::read_to_string(read).unwrap().lines().count(), told, "{after}");
    }
}

/// 人自己运行的没有时限：同一批事件里还有一个从前的定时器，也不停下它。
#[test]
fn a_timer_from_before_does_not_end_a_command_of_ones_own() {
    for guarded in [false, true] {
        let fake = serve(|_, n| if n == 0 { stalled(&[HALF_TEXT]) } else { Canned::whole(text_reply("看到了😀")) });
        let mut r = rig("j-old-timer", &fake, false);
        opt::GUARD_AFTER_MS.set(100);
        let (_read, write) = std::io::pipe().unwrap();
        let line = guard::line(write.into(), 0);
        if guarded {
            (r.core.conf.guard, r.core.line) = (Some(c"--guard"), Arc::downgrade(&line));
        }
        let s = r.new_session();
        r.core.prompt(s, "讲", &mut r.lp);
        r.pump(|seen| seen.iter().any(|l| l.contains("text ")));
        r.core.say(s, Said { text: "sleep 0.4; echo 自己的😀".into(), bang: true, ..Said::default() }, &mut r.lp);
        round(&mut r, s, &[K_KICK, K_TIME]);
        r.pump(ended);
        let row = r.log_lines(s).into_iter().find(|l| l.contains("<user-shell")).unwrap();
        assert_eq!((field(&row, &["exit"]).as_str(), field(&row, &["output"]).as_str()), ("0", "自己的😀\n"), "{guarded}");
    }
}
