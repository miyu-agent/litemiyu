//! 太长的输出另存的文件（见 `tools/shell.rs` 的 [`shell::Capture::push`]）的测试（`session_tests.rs` 的一个子模块）：里面有什么、什么时候有、告诉 AI 的那一句，
//! 硬盘慢、写不成、到了上限、挪到后台、打断、删会话时怎么样。

use super::bang::bang;
use super::jobs::calls;
use super::*;
use crate::base::disk::tests::{queued, stall};

/// 第一次回答是这几条命令、以后都是一句话的假模型。
fn commands(args: &[String]) -> Fake {
    let args = args.to_vec();
    serve(move |_, n| Canned::whole(if n == 0 { calls(&args) } else { text_reply("知道了😀") }))
}

/// 同 [`ended`]；输出末尾的那一句里也有 end 这个词，所以只看开头。
fn finished(seen: &[String]) -> bool {
    seen.iter().any(|l| l.starts_with("0 end "))
}

/// 每一行都有中文和表情，一共这么多行。
fn lines(n: usize) -> String {
    (1..=n).map(|i| format!("{i} 中文和表情😀\n")).collect()
}

/// 末尾那一句：一共多少个字，文件是第几个。
fn told(r: &Rig, s: SessionId, text: &str, n: u32) -> String {
    format!("(Showed the start and end of {} characters. Full output: {})\n", text.chars().count(), at(r, s, n).display())
}

/// 第 `n` 个文件的路径。不等写盘线程。
fn at(r: &Rig, s: SessionId, n: u32) -> PathBuf {
    r.core.sessions[s.0 as usize].dir.join(format!("jobs/j{n}.out"))
}

impl Rig {
    fn put(&self, name: &str, text: &str) {
        std::fs::write(self.dir.join("work").join(name), text).unwrap();
    }

    /// 日志里各次调用的结果。
    fn outputs(&self, s: SessionId) -> Vec<String> {
        self.log_lines(s).iter().filter(|l| field(l, &["k"]) == "tool").map(|l| field(l, &["output"])).collect()
    }

    /// 转这么久，不等写盘线程。
    fn turn_for(&mut self, ms: u64) {
        let until = fmt::mono_ms() + ms;
        self.lp.timer(ms, TICK);
        self.spin(|_, _| fmt::mono_ms() >= until);
    }

    fn say_on(&mut self, s: SessionId, text: &str) {
        let n = self.ends(s) + 1;
        self.core.prompt(s, text, &mut self.lp);
        let end = format!("{} end ", s.0);
        self.pump(|seen| seen.iter().filter(|l| l.starts_with(&end)).count() == n);
    }

    /// 这个会话的输出文件，本进程还开着几个。
    fn still_open(&self, s: SessionId) -> usize {
        disk::wait();
        let dir = self.core.sessions[s.0 as usize].dir.join("jobs");
        crate::base::peek::opened().iter().filter(|x| x.1.starts_with(&dir)).count()
    }
}

/// 正好到上限的照原样，什么都不建；多一个字的给头尾，全文在文件里。交出结果的那一刻文件已经写完了。
#[test]
fn an_output_one_character_too_long_is_kept_whole_in_a_file() {
    let fake = commands(&[shell_args("cat fits", ""), shell_args("cat over", ""), shell_args("cat over; exit 3", "")]);
    let mut r = rig("sp-edge", &fake, false);
    let fits = "字".repeat(9998) + "😀文";
    let over = "多".to_owned() + &fits;
    r.put("fits", &fits);
    r.put("over", &over);
    let s = r.new_session();
    r.core.prompt(s, "看", &mut r.lp);
    let mut made = Vec::new();
    let (first, second) = (at(&r, s, 1), at(&r, s, 2));
    r.spin(|_, seen| {
        let done = seen.iter().filter(|l| l.contains(" Completed ") || l.contains(" Failed ")).count();
        // 不等写盘线程：看见结果的时候有多少就是多少。
        while made.len() < done {
            made.push([&first, &second].map(|p| std::fs::read_to_string(p).unwrap_or_default()));
        }
        finished(seen)
    });
    let outs = r.outputs(s);
    assert_eq!(outs[0], fits.clone() + "\n");
    let (head, tail) = (over.chars().take(5000).collect::<String>(), over.chars().skip(5001).collect::<String>());
    let shown = |n| format!("{head}\n[... 1 characters omitted ...]\n{tail}\n{}", told(&r, s, &over, n));
    assert_eq!(outs[1], shown(1));
    assert_eq!(outs[2], shown(2) + "Exit status 3\n");
    assert!(made[1][0] == over && made[2][1] == over, "交出去的时候已经写完了");
    assert_eq!((std::fs::read_dir(first.parent().unwrap()).unwrap().count(), r.still_open(s)), (2, 0));
}

/// 没有超过的一条都不建文件，连目录都没有。
#[test]
fn a_short_output_leaves_nothing_on_the_disk() {
    let fake = commands(&[shell_args("cat fits", ""), shell_args("echo 短的😀", "")]);
    let mut r = rig("sp-short", &fake, false);
    r.put("fits", &"😀".repeat(10_000));
    let s = r.new_session();
    r.say_on(s, "看");
    assert!(r.outputs(s)[0].ends_with("😀\n") && !at(&r, s, 1).parent().unwrap().exists());
    assert_eq!(r.core.sessions[s.0 as usize].jobs, 0);
}

/// 二进制的照字节算：交给 AI 的换成说明，文件里是原来的字节。一段一段来的、一个字断在两段中间的也一样。
#[test]
fn the_file_has_the_bytes_the_command_wrote() {
    let fake = commands(&[shell_args("cat raw; sleep 0.1; head -c 20000 text; sleep 0.1; tail -c +20001 text", "")]);
    let mut r = rig("sp-bytes", &fake, false);
    let (raw, text) = ([0xA9u8, 0, 0xFF, b'\r', b'\n'].repeat(3000), lines(4000));
    std::fs::write(r.dir.join("work/raw"), &raw).unwrap();
    r.put("text", &text);
    assert!(!text.is_char_boundary(20_000), "断在一个字中间");
    let s = r.new_session();
    r.say_on(s, "看");
    assert!(std::fs::read(at(&r, s, 1)).unwrap() == [&raw, text.as_bytes()].concat());
    let out = &r.outputs(s)[0];
    assert!(out.contains(" bytes of binary data ...]\n") && out.ends_with(&format!(". Full output: {})\n", at(&r, s, 1).display())), "{}", &out[out.len() - 300..]);
}

/// 到了时限挪到后台：接着写同一个文件，编号也是它，前后接得上。
#[test]
fn a_command_moved_to_the_background_goes_on_in_the_same_file() {
    let fake = commands(&[shell_args(&format!("cat all; {}; cat all; echo 完了😀", wait_for("go")), ",\"timeout\":1000")]);
    let mut r = rig("sp-moved", &fake, false);
    let all = lines(12_000);
    r.put("all", &all);
    let s = r.new_session();
    r.say_on(s, "跑");
    assert!(r.outputs(s)[0].starts_with("Started j1 in the background. ") && r.outputs(s)[0].contains(&format!("goes to {}.", at(&r, s, 1).display())));
    assert!(std::fs::read_to_string(at(&r, s, 1)).unwrap() == all);
    assert_eq!((r.core.jobs[0].held(), r.core.jobs[0].bytes, r.still_open(s)), (0, all.len() as u64, 1));
    r.put("go", "");
    r.pump(|seen| seen.iter().any(|l| l.contains(" user \"<command-ended")));
    let whole = format!("{all}{all}完了😀\n");
    assert!(std::fs::read_to_string(at(&r, s, 1)).unwrap() == whole);
    let of = format!(" of {} characters (all of it in {}):", whole.chars().count(), at(&r, s, 1).display());
    assert!(r.log_lines(s).iter().any(|l| field(l, &["text"]).contains(&of)));
    assert_eq!((std::fs::read_dir(at(&r, s, 1).parent().unwrap()).unwrap().count(), r.still_open(s)), (1, 0));
}

/// 到了上限不再往文件里写，命令照样跑完；写明文件里只有开头的多少。
#[test]
fn a_file_at_its_limit_stops_growing_and_the_command_goes_on() {
    let moved = shell_args(&format!("cat big; {}; echo 又写了一点😀; sleep 300", wait_for("go")), ",\"timeout\":3000");
    let fake = commands(&[shell_args("cat big; echo 走到了最后😀", ""), moved]);
    let mut r = rig("sp-limit", &fake, false);
    opt::JOB_MAX_MB.set(1);
    let big = lines(120_000);
    assert!(big.len() > 2 << 20);
    r.put("big", &big);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump(finished);
    let out = &r.outputs(s)[0];
    let end = format!("走到了最后😀\n(Showed the start and end of {} characters. The first 1 MB of the output: {})\n", big.chars().count() + 7, at(&r, s, 1).display());
    assert!(out.ends_with(&end), "{}", &out[out.len() - 300..]);
    let whole = |r: &Rig, n| std::fs::read(at(r, s, n)).unwrap() == big.as_bytes()[..1 << 20];
    assert!(whole(&r, 1));
    // 挪到后台以后，照后台命令的规矩，再有输出就停掉它；中间缺了一段，后来的不接在后面。
    assert!(r.outputs(s)[1].starts_with("Started j2 in the background. "));
    r.put("go", "");
    r.pump(|seen| seen.iter().any(|l| l.contains(" user \"<command-ended")));
    assert!(r.log_lines(s).iter().any(|l| l.contains(r#""reason":"too_large""#)) && whole(&r, 2));
    assert_eq!(r.still_open(s), 0);
}

/// 文件建不成：只有头尾，不提文件，命令照样跑完。
#[test]
fn an_output_that_cannot_be_kept_does_not_mention_a_file() {
    let fake = commands(&[shell_args("cat all; exit 4", "")]);
    let mut r = rig("sp-nofile", &fake, false);
    let all = lines(3000);
    r.put("all", &all);
    let s = r.new_session();
    let dir = r.core.sessions[s.0 as usize].dir.clone();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("jobs"), "占着").unwrap();
    r.say_on(s, "跑");
    let out = &r.outputs(s)[0];
    assert!(out.ends_with(&format!("3000 中文和表情😀\n(Showed the start and end of {} characters.)\nExit status 4\n", all.chars().count())), "{}", &out[out.len() - 200..]);
}

/// 写到一半写不下了：文件不全，不提它，也不留着占地方；打断的也一样。
#[test]
fn a_file_the_disk_could_not_take_is_not_mentioned() {
    // 文件大小的上限是整个进程的：在另起的一个进程里跑（就是这条测试自己，带着记号）。
    if std::env::var_os("YUJIAN_TEST_FULL_DISK").is_none() {
        let me = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "core::session::tests::spill::a_file_the_disk_could_not_take_is_not_mentioned", "--nocapture", "--test-threads=1"])
            .env("YUJIAN_TEST_FULL_DISK", "1")
            .output()
            .unwrap();
        assert!(me.status.success(), "{}{}", String::from_utf8_lossy(&me.stdout), String::from_utf8_lossy(&me.stderr));
        return;
    }
    let fake = commands(&[shell_args("cat long; exit 5", ""), shell_args("cat long; touch 写了; sleep 300", "")]);
    let mut r = rig("sp-full", &fake, false);
    r.put("long", &"长".repeat(100_000));
    sys::limit_file_size(100_001);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    let (one, two, wrote) = (at(&r, s, 1), at(&r, s, 2), r.dir.join("work/写了"));
    r.pump(|_| wrote.exists() && std::fs::metadata(&two).is_ok_and(|m| m.len() == 100_001));
    assert!(!one.exists());
    r.core.cancel(s, &mut r.lp);
    r.pump(finished);
    disk::wait();
    assert!(!two.exists());
    let out = &r.outputs(s)[0];
    assert!(out.ends_with("长长\n(Showed the start and end of 100000 characters.)\nExit status 5\n"), "{}", &out[out.len() - 200..]);
    assert_eq!(r.still_open(s), 0);
}

/// 硬盘停着：只收一点就不收了，命令停在自己的写上，循环也不转；好了以后接着读完，一个字节不少。
#[test]
fn with_the_disk_stuck_a_command_waits_in_its_pipe() {
    let fake = commands(&[shell_args(&format!("{}; cat big; echo 写完了😀", wait_for("go")), "")]);
    let mut r = rig("sp-stuck", &fake, false);
    let big = lines(100_000);
    r.put("big", &big);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump(started);
    let stuck = stall();
    r.put("go", "");
    r.turn_for(700);
    let wakes = r.lp.wakes;
    r.turn_for(300);
    assert_eq!(r.lp.wakes - wakes, 1, "等着的时候不转");
    let St::Tool(run) = &r.core.sessions[s.0 as usize].st else { panic!("还没有跑完") };
    let sh = run.sh.as_ref().unwrap();
    // 过线以前的，加上过线的那一次事件。线是整个程序排着的加起来算的：同时跑着的别的测试也排着一些，这里就少收一些。
    assert!(disk::full() && (1..112 << 10).contains(&sh.cap.bytes) && queued(sh.cap.kept().unwrap()) == sh.cap.bytes as usize, "收了 {} 字节", sh.cap.bytes);
    drop(stuck);
    r.pump(finished);
    let whole = big + "写完了😀\n";
    assert!(std::fs::read_to_string(at(&r, s, 1)).unwrap() == whole);
    assert!(r.outputs(s)[0].ends_with(&told(&r, s, &whole, 1)));
}

/// 硬盘停着的时候命令没了（自己退出的、到了时限停掉的）：留在管道里的收下，结果等文件写完了再交，不然 AI 去看还没有。
#[test]
fn the_result_waits_until_the_file_is_written() {
    let all = lines(2000);
    let slow = format!("sleep 0; {}; cat all; sleep 300", wait_for("go"));
    let left = format!("{}; cat all; sleep 300 & exit 6", wait_for("go"));
    for (k, (args, last)) in [(shell_args(&left, ""), "Exit status 6\nWhat it left running was killed when it returned."), (shell_args(&slow, ",\"timeout\":1500"), "Stopped at the 1500 ms timeout.\n")].into_iter().enumerate() {
        let fake = commands(&[args]);
        let mut r = rig(&format!("sp-late-{k}"), &fake, false);
        r.put("all", &all);
        let s = r.new_session();
        r.core.prompt(s, "跑", &mut r.lp);
        r.pump(started);
        let stuck = stall();
        r.put("go", "");
        r.turn_for(2500);
        assert!(r.outputs(s).is_empty() && !r.seen.iter().any(|l| l.contains(" Completed ") || l.contains(" Failed ")), "没有写完，不交");
        assert_eq!(std::fs::read(at(&r, s, 1)).unwrap(), b"");
        drop(stuck);
        r.pump(finished);
        assert!(std::fs::read_to_string(at(&r, s, 1)).unwrap() == all);
        let out = &r.outputs(s)[0];
        assert!(out.contains(&(told(&r, s, &all, 1) + last)), "{}", &out[out.len() - 300..]);
        assert_eq!(r.still_open(s), 0);
    }
}

/// 打断 AI 的命令当场就停，不等硬盘，文件不留：结果里没有输出，也没有说它在哪里；已经退出、只等文件写完的那一条，结果照记，不提还没有写完的文件。
#[test]
fn interrupting_does_not_wait_for_the_disk() {
    let all = lines(2000);
    for (k, tail) in ["sleep 300", "true"].into_iter().enumerate() {
        let fake = commands(&[shell_args(&format!("{}; cat all; {tail}", wait_for("go")), ""), shell_args("echo 不该跑", "")]);
        let mut r = rig(&format!("sp-stop-{k}"), &fake, false);
        r.put("all", &all);
        let s = r.new_session();
        r.core.prompt(s, "跑", &mut r.lp);
        r.pump(started);
        let stuck = stall();
        r.put("go", "");
        r.turn_for(700);
        r.core.cancel(s, &mut r.lp);
        r.spin(|_, seen| finished(seen));
        let outs = r.outputs(s);
        assert_eq!((outs.len(), outs[1].as_str()), (2, prompt::CANCELLED_BEFORE));
        if k == 0 {
            assert_eq!(outs[0], prompt::CANCELLED_RUNNING);
        } else {
            assert!(outs[0].ends_with(&format!("2000 中文和表情😀\n(Showed the start and end of {} characters.)\n", all.chars().count())), "{}", outs[0]);
        }
        drop(stuck);
        assert_eq!(r.still_open(s), 0);
        disk::wait();
        assert_eq!(std::fs::read_to_string(at(&r, s, 1)).ok(), (k == 1).then(|| all.clone()));
    }
}

/// 人自己运行的命令也一样：跑完的、打断的都写明文件在哪里。打断时硬盘停着的等它写完；再按一次就不等了。
#[test]
fn a_command_of_ones_own_keeps_its_output_too() {
    let fake = commands(&[]);
    let all = lines(2000);
    let mut r = rig("sp-bang", &fake, false);
    r.put("all", &all);
    let s = r.new_session();
    r.core.say(s, bang("cat all"), &mut r.lp);
    r.pump(finished);
    let said = |r: &Rig, k: usize| r.log_lines(s).into_iter().filter(|l| json::get(l, &["shell"]).is_some()).nth(k).unwrap();
    for key in ["text", "output"] {
        assert!(field(&said(&r, 0), &[key]).contains(&told(&r, s, &all, 1)), "{key}");
    }
    assert!(std::fs::read_to_string(at(&r, s, 1)).unwrap() == all);
    for (k, again) in [(1, false), (2, true)] {
        r.seen.clear();
        let _ = std::fs::remove_file(r.dir.join("work/go"));
        r.core.say(s, bang(&format!("{}; cat all; sleep 300", wait_for("go"))), &mut r.lp);
        r.pump(|seen| seen.iter().any(|l| l.contains(" InProgress ")));
        let stuck = stall();
        r.put("go", "");
        r.turn_for(700);
        r.core.cancel(s, &mut r.lp);
        r.turn_for(200);
        assert!(!finished(&r.seen), "等文件写完");
        if again {
            r.core.cancel(s, &mut r.lp);
            r.spin(|_, seen| finished(seen));
        }
        drop(stuck);
        r.pump(finished);
        let out = field(&said(&r, k), &["output"]);
        let want = if again { format!("(Showed the start and end of {} characters.)\n", all.chars().count()) } else { told(&r, s, &all, k as u32 + 1) };
        assert!(out.ends_with(&want), "{}", &out[out.len() - 300..]);
        assert!(said(&r, k).contains(r#""signal":9"#) && said(&r, k).contains(r#""reason":"interrupted""#));
        assert_eq!((r.still_open(s), r.core.banging(s)), (0, None));
        assert!(std::fs::read_to_string(at(&r, s, k as u32 + 1)).unwrap() == all);
    }
}

/// 重开会话以后，路径和里面的内容都还在；删掉了几个的，新的也不用它们的编号：早先说过的路径不会变成别的输出。总量照后台命令的办法收，刚写的这一个不删。
/// 删会话时一起删掉。
#[test]
fn the_files_last_as_long_as_the_session() {
    let fake = serve(|req, _| Canned::whole(if last_message(&body_of(req)).1.ends_with("再跑一次") { calls(&[shell_args("cat all", "")]) } else { text_reply("好😀") }));
    let mut r = rig("sp-last", &fake, false);
    opt::JOBS_MAX_MB.set(1);
    let all = lines(20_000);
    assert!((500_000..520_000).contains(&all.len()), "放得下两份：{}", all.len());
    r.put("all", &all);
    let mut s = r.new_session();
    let there = |r: &Rig, s| (1..=6).filter(|&n| at(r, s, n).exists()).collect::<Vec<u32>>();
    for want in [vec![1], vec![1, 2], vec![2, 3]] {
        r.say_on(s, "再跑一次");
        disk::wait();
        assert_eq!(there(&r, s), want);
    }
    s = r.reopen(s);
    assert!(r.outputs(s)[2].ends_with(&told(&r, s, &all, 3)) && std::fs::read_to_string(at(&r, s, 3)).unwrap() == all);
    std::fs::remove_file(at(&r, s, 2)).unwrap();
    r.seen.clear();
    r.say_on(s, "再跑一次");
    disk::wait();
    assert_eq!(there(&r, s), [3, 4]);
    assert!(r.outputs(s)[3].ends_with(&told(&r, s, &all, 4)));
    let (id, dir) = (r.core.id(s).to_owned(), r.core.sessions[s.0 as usize].dir.clone());
    r.core.erase(&id, &mut r.lp);
    disk::wait();
    assert_eq!((r.core.erased(), dir.exists()), (vec![(id, Ok(false))], false));
}

/// 不留在硬盘上的会话：太长的只给头尾，不另占内存；`!` 命令也一样。到了时限挪到后台的照后台命令的办法，从头尾接着写。
#[test]
fn without_a_session_directory_only_the_start_and_the_end_are_kept() {
    let moved = shell_args(&format!("cat all; {}; echo 完了😀", wait_for("go")), ",\"timeout\":1000");
    let fake = commands(&[shell_args("cat all", ""), moved]);
    let mut r = rig("sp-memory", &fake, false);
    r.core.choose(None, None, true);
    let all = lines(3000);
    r.put("all", &all);
    let s = r.new_session();
    r.say_on(s, "跑");
    let end = format!("3000 中文和表情😀\n(Showed the start and end of {} characters.)\n", all.chars().count());
    let outs = r.outputs(s);
    assert!(outs[0].ends_with(&end), "{}", &outs[0][outs[0].len() - 200..]);
    let path = outs[1].split("goes to ").nth(1).unwrap().split(". ").next().unwrap();
    disk::wait();
    let kept = kept(path);
    assert!(outs[1].starts_with("Started j") && kept.contains(" characters omitted ...]\n") && kept.ends_with("3000 中文和表情😀\n"), "{path} {}", outs[1]);
    r.put("go", "");
    r.pump(|seen| seen.iter().any(|l| l.contains(" user \"<command-ended")));
    r.seen.clear();
    r.core.say(s, bang("cat all"), &mut r.lp);
    r.pump(finished);
    let said = r.log_lines(s).into_iter().filter(|l| json::get(l, &["shell"]).is_some()).next_back().unwrap();
    assert!(field(&said, &["output"]).ends_with(&end));
    // 只有挪到后台的那一条占了编号。
    let n = outs[1]["Started j".len()..].split(' ').next().unwrap();
    assert_eq!((r.core.sessions[s.0 as usize].jobs.to_string().as_str(), r.core.jobs.len()), (n, 0));
}

/// 命令没了，只在等文件写完，这时到时限的那一件才轮到（别的程序里的 `Agent` 用定时器看子进程，两件会在同一批里）：不当它还在跑，
/// 不挪到后台，写完了照常交结果。
#[test]
fn a_late_time_limit_does_not_move_a_command_that_has_ended() {
    let fake = commands(&[shell_args(&format!("{}; cat all", wait_for("go")), ",\"timeout\":60000")]);
    let mut r = rig("sp-late", &fake, false);
    let all = lines(2000);
    r.put("all", &all);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump(started);
    let stuck = stall();
    r.put("go", "");
    r.turn_for(500);
    let Rig { core, lp, seen, .. } = &mut r;
    core.on_event(Event { token: K_TIME | s.0 }, lp, &mut |s, u| note(seen, show(s, u)));
    assert!(core.jobs.is_empty() && !finished(seen), "{seen:?}");
    drop(stuck);
    r.pump(finished);
    let outs = r.outputs(s);
    assert!(outs.len() == 1 && outs[0].ends_with(&told(&r, s, &all, 1)), "{}", &outs[0][outs[0].len() - 200..]);
}

/// 一份就比一个会话最多留的还大：别的都删了，刚写完的这一份留着，结果里正叫 AI 去看它。
#[test]
fn a_file_larger_than_all_a_session_may_keep_is_still_there_to_be_read() {
    opt::JOBS_MAX_MB.set(1);
    let fake = commands(&[shell_args("cat small", ""), shell_args("cat all", "")]);
    let mut r = rig("sp-large", &fake, false);
    let (small, all) = (lines(2000), lines(50_000));
    r.put("small", &small);
    r.put("all", &all);
    let s = r.new_session();
    r.say_on(s, "跑");
    disk::wait();
    assert!(all.len() > 1 << 20 && !Path::new(&at(&r, s, 1)).exists());
    assert_eq!(std::fs::read_to_string(at(&r, s, 2)).unwrap(), all);
    assert!(r.outputs(s)[1].ends_with(&told(&r, s, &all, 2)));
}
