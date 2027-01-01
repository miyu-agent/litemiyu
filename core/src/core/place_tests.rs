//! 手机应用的 Linux 环境，会话里的样子（`session_tests.rs` 的一个子模块）：告诉模型什么、什么时候再说一遍，开关中途变了、停下来时怎么样。规格和假的
//! PRoot 见 `tools/linux_tests.rs`。
use super::bang::bang;
use super::jobs::{bg, calls};
use super::*;
use crate::core::tools::linux::{self, tests::{APP, Env, env}};

/// 每一回合先运行一条命令、再说一句话的假模型。
fn model(command: &str) -> Fake {
    let command = shell_args(command, "");
    serve(move |_, n| Canned::whole(if n % 2 == 0 { calls(&[command.clone()]) } else { text_reply("好了😀") }))
}

fn set(name: &str, fake: &Fake) -> (Rig, Env) {
    let mut r = rig(name, fake, false);
    r.core.conf.env = Some(env);
    let all = Env::new(r.dir.join("linux"));
    (r, all)
}

fn turn(r: &mut Rig, s: SessionId, text: &str) -> Vec<String> {
    let n = r.ends(s) + 1;
    r.core.prompt(s, text, &mut r.lp);
    let end = format!("{} end ", s.0);
    r.pump(|seen| seen.iter().filter(|l| l.starts_with(&end)).count() == n);
    r.log_lines(s)
}

/// 本机那一句的末尾说命令在哪里运行，变了才再说。一回合里关了开关的，下一条命令就在外面，输出前面说一声；重新打开会话不再说一遍。
#[test]
fn the_model_hears_where_commands_run_and_when_that_changes() {
    let fake = model("echo \"在 ${TESTHOST_LINUX-外面}\"; ! [ -e 关掉 ] || printf off > ../linux/spec");
    let (mut r, all) = set("s-place", &fake);
    APP.with(|a| a.borrow_mut()[1] = Some("Android 13".into()));
    let s = r.new_session();
    let outs = |lines: &[String]| lines.iter().filter(|l| l.starts_with("{\"k\":\"tool\"") || l.contains(",\"shell\":")).map(|l| field(l, &["output"])).collect::<Vec<_>>();
    let told = |lines: &[String]| lines.iter().filter(|l| l.starts_with("{\"k\":\"user\"")).map(|l| field(l, &["context"]).lines().find(|l| l.starts_with("The local machine")).unwrap_or("").to_owned()).collect::<Vec<_>>();
    let inside = ["The local machine runs Android 13.", &linux::told(Some(env))].concat();
    turn(&mut r, s, "一");
    let lines = turn(&mut r, s, "二");
    assert_eq!((told(&lines), outs(&lines)), (vec![inside.clone(), "".into()], vec!["在 ubuntu\n".to_owned(); 2]));
    // 这一回合里关掉。
    std::fs::write(r.dir.join("work/关掉"), "").unwrap();
    turn(&mut r, s, "三");
    all.write(&all.spec("Ubuntu 26.04.1", ""));
    std::fs::remove_file(r.dir.join("work/关掉")).unwrap();
    assert_eq!(told(&turn(&mut r, s, "四"))[2..], ["", ""]);
    all.write("off");
    let outside = ["The local machine runs Android 13.", &linux::told(Some(env))].concat();
    let lines = turn(&mut r, s, "五");
    assert_eq!((told(&lines).last(), outs(&lines).last().map(|s| &**s)), (Some(&outside), Some("在 外面\n")));
    all.write(&all.spec("Debian 13.8", ""));
    let lines = turn(&mut r, s, "六");
    assert_eq!((told(&lines)[5].as_str(), &*outs(&lines)[5]), (&*inside.replace("Ubuntu 26.04.1", "Debian 13.8"), "在 ubuntu\n"));
    let id = r.core.id(s).to_owned();
    r.restart();
    r.core.conf.env = Some(env);
    r.lp = Loop::new();
    assert!(r.lp.signals(&[sys::SIGCHLD]));
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(s));
    r.seen.clear();
    assert_eq!(told(&turn(&mut r, s, "七"))[6], "");
}

/// 告诉过在里面，回合还没有完就关掉了：在外面运行的那一条说明白，人自己运行的也是。
#[test]
fn a_command_that_ran_outside_after_all_says_so() {
    let command = [shell_args("echo 一; printf off > ../linux/spec", ""), shell_args("echo 二", ""), bg("until [ -e 四 ]; do sleep 0.02; done; echo 三😀")];
    let fake = serve(move |_, n| Canned::whole(if n < 3 { calls(&command[n..n + 1]) } else { text_reply("好了") }));
    let (mut r, _all) = set("s-place-out", &fake);
    let s = r.new_session();
    turn(&mut r, s, "做");
    r.core.say(s, bang("echo 四"), &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    // 后台那条的报告会另开一轮，那一轮告诉模型在外面了，以后的不再说：等人的那条完了再放它。
    std::fs::write(r.dir.join("work/四"), "").unwrap();
    r.pump(|seen| seen.iter().any(|l| l.contains("<command-ended")));
    let lines = r.log_lines(s);
    let outs: Vec<_> = lines.iter().filter(|l| l.starts_with("{\"k\":\"tool\"") || l.contains(",\"shell\":")).map(|l| field(l, &["output"])).collect();
    assert_eq!((&*outs[0], &*outs[1]), ("一\n", &*[linux::OUT, "二\n"].concat()));
    assert!(outs.contains(&[linux::OUT, "四\n"].concat()), "{outs:?}");
    disk::wait();
    assert_eq!(std::fs::read_to_string(r.core.sessions[s.0 as usize].dir.join("jobs/j1.out")).unwrap(), [linux::OUT, "三😀\n"].concat());
}

/// 反过来：这一轮告诉模型在外面，回合还没有完就打开了，在里面运行的说明白；下一轮告诉过了，不再说。
#[test]
fn a_command_that_ran_inside_after_all_says_so() {
    let command = [shell_args("echo 一; cp ../linux/on ../linux/spec", ""), shell_args("echo \"二 $TESTHOST_LINUX\"", ""), bg("until [ -e 四 ]; do sleep 0.02; done; echo 三😀")];
    let fake = serve(move |_, n| Canned::whole(if n < 3 { calls(&command[n..n + 1]) } else if n == 5 { calls(&command[1..2]) } else { text_reply("好了") }));
    let (mut r, all) = set("s-place-in", &fake);
    let s = r.new_session();
    std::fs::rename(all.dir.join("spec"), all.dir.join("on")).unwrap();
    turn(&mut r, s, "做");
    r.core.say(s, bang("echo 四"), &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    // 同上：等人的那条完了再放它。
    std::fs::write(r.dir.join("work/四"), "").unwrap();
    r.pump(|seen| seen.iter().any(|l| l.contains("<command-ended")));
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 3);
    let outs = |lines: &[String]| lines.iter().filter(|l| l.starts_with("{\"k\":\"tool\"") || l.contains(",\"shell\":")).map(|l| field(l, &["output"])).collect::<Vec<_>>();
    let got = outs(&r.log_lines(s));
    assert_eq!((&*got[0], &*got[1]), ("一\n", &*[linux::IN, "二 ubuntu\n"].concat()));
    assert!(got.contains(&[linux::IN, "四\n"].concat()), "{got:?}");
    disk::wait();
    assert_eq!(std::fs::read_to_string(r.core.sessions[s.0 as usize].dir.join("jobs/j1.out")).unwrap(), [linux::IN, "三😀\n"].concat());
    assert_eq!(outs(&turn(&mut r, s, "再做")).last().unwrap(), "二 ubuntu\n");
}

/// 打断、停掉后台命令、关会话：里面自己另开了一组的也一起没了。靠 `/proc` 找，macOS 上不试。
#[cfg(not(target_os = "macos"))]
#[test]
fn nothing_inside_outlives_the_command() {
    use super::jobs::alive;
    sys::PHONE.set(true);
    let leave = |name: &str| format!("setsid sh -c 'echo $$ > {name}; exec sleep 300' & sleep 300");
    let command = [bg(&leave("后台")), bg(&leave("留着")), shell_args(&leave("前台"), "")];
    let fake = serve(move |_, n| Canned::whole(if n == 0 { calls(&command) } else { text_reply("知道了") }));
    let (mut r, _all) = set("s-place-end", &fake);
    let s = r.new_session();
    r.core.prompt(s, "做", &mut r.lp);
    let pid = |name: &str| std::fs::read_to_string(r.dir.join("work").join(name)).ok().and_then(|t| t.trim().parse::<u32>().ok());
    let mut all = [0; 3];
    for (at, name) in all.iter_mut().zip(["后台", "留着", "前台"]) {
        // 转着事件循环等：后一条要等前一条放到了后台才起。
        r.lp.timer(1, TICK);
        while pid(name).is_none() {
            let mut events = Vec::new();
            r.lp.timer(5, TICK);
            r.lp.wait(&mut events);
            events.iter().for_each(|&e| r.core.on_event(e, &mut r.lp, &mut |s, u| note(&mut r.seen, show(s, u))));
        }
        *at = pid(name).unwrap();
    }
    r.lp.timer_del(TICK);
    let gone = |pid: u32| super::jobs::until(&format!("{:?} 里的 {pid} 没了", ["后台", "留着", "前台"][all.iter().position(|p| *p == pid).unwrap()]), || !alive(pid));
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    gone(all[2]);
    assert!(alive(all[0]) && alive(all[1]));
    r.core.stop_jobs(s, (1, 1), Some(true), &mut r.lp);
    gone(all[0]);
    assert!(alive(all[1]));
    let id = r.core.id(s).to_owned();
    r.core.put_away(&id, &mut r.lp);
    gone(all[1]);
}
