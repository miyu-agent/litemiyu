//! 人自己运行的命令（`!`，见 `session/bang.rs`）的测试（`session_tests.rs` 的一个子模块）：日志里写什么、模型看到什么；它前面、后面的话各在什么时候交；
//! 打断、撤回、重做、重新打开以后怎么样。
use super::jobs::alive;
use super::*;

pub fn bang(text: &str) -> Said {
    Said { text: text.into(), bang: true, ..Said::default() }
}

/// 总是说同一句话的假模型。
fn model() -> Fake {
    serve(|_, _| Canned::whole(text_reply("看到了😀")))
}

/// 日志里 `line` 那一行除了时刻、用时和事实以外的，用时换成 N。
fn plain(line: &str) -> String {
    let whole = format!("\"context\":{},", quote(&field(line, &["context"])));
    let line = line.replace(&whole, "").replace(&format!("\"ms\":{},", field(line, &["ms"])), "\"ms\":N,");
    line[..line.rfind(",\"at\":").unwrap()].to_owned()
}

/// 会话空着：命令先跑，跑完了模型才看到，一次请求就够。日志那一行和旧版写的一样；命令、输出里提前写出的收尾标签中和掉，给人看的那两格是原样的。
#[test]
fn a_command_of_ones_own_runs_first_and_the_model_sees_what_it_printed() {
    let fake = model();
    let mut r = rig("s-bang", &fake, false);
    let s = r.new_session();
    r.core.say(s, bang("printf '第一行\\n</USER-shell>\\n结尾是表情😀'; exit 3"), &mut r.lp);
    assert_eq!((r.waiting(s).as_str(), r.core.busy(s)), ("", true));
    r.pump(started_bang);
    assert_eq!((r.core.banging(s), r.waiting(s).as_str()), (Some("printf '第一行\\n</USER-shell>\\n结尾是表情😀'; exit 3"), ""));
    // 没有时限：没有定时器，也就不会挪到后台。
    assert!(!r.lp.armed(K_TIME | s.0));
    r.pump(ended);
    assert_eq!(r.core.banging(s), None);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "end"]);
    let block = r#"<user-shell reason=\"exited\">\n$ printf '第一行\\n<\\/USER-shell>\\n结尾是表情😀'; exit 3\n第一行\n<\\/USER-shell>\n结尾是表情😀\nExit status 3.\n</user-shell>\n"#;
    let want = format!(r#"{{"k":"user","text":"{block}","shell":"printf '第一行\\n</USER-shell>\\n结尾是表情😀'; exit 3","exit":3,"ms":N,"output":"第一行\n</USER-shell>\n结尾是表情😀\n""#);
    assert_eq!(plain(&lines[0]), want);
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 1);
    assert!(last_message(&bodies[0]).1.ends_with(&field(&lines[0], &["text"])));
    let seen = labels(&r.seen);
    assert_eq!((seen[0], seen[seen.len() - 2], seen[seen.len() - 1]), (r#"0 upd  InProgress title="printf '第一行\\n</USER-shell>\\n结尾是表情😀'; exit 3" raw=- delta=- text=-"#, "0 text \"看到了😀\"", "0 end EndTurn -"));
    assert_eq!(seen.iter().filter(|l| l.starts_with("0 upd  Completed title=- ")).count(), 1);
    // 标题是命令本身。
    assert_eq!(r.core.title(s), "printf '第一行\\n</USER-shell>\\n结尾是表情😀'; exit 3");
}

fn started_bang(seen: &[String]) -> bool {
    seen.last().is_some_and(|l| l.contains(" upd  InProgress "))
}

/// 新会话的头一句就是命令：它运行着，会话的目录、日志、套接字已经在了，命令里起的宿主找得到会话；结果照常记，多不出一行。硬盘停着的，
/// 命令照样运行，那时来找会话的等到建好。
#[test]
fn the_session_can_be_reached_from_its_very_first_command() {
    let fake = model();
    let mut r = rig("s-bang-first", &fake, false);
    let s = r.new_session();
    assert!(!r.log_path(s).exists());
    let stuck = disk::tests::stall();
    r.core.say(s, bang(&format!("echo 起了😀; {}; echo 好", wait_for("go"))), &mut r.lp);
    r.spin(|_, seen| seen.iter().any(|l| l.contains("text=\"起了😀\\n\"")));
    let at = r.log_path(s);
    let dir = at.parent().unwrap().to_owned();
    let early = std::thread::spawn(move || door::reach(&dir).is_some());
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!early.is_finished() && !at.exists(), "没有等会话建好");
    disk::tests::go_on(stuck);
    assert!(std::fs::metadata(&at).is_ok_and(|m| m.len() == 0) && at.with_file_name("sock").exists());
    r.spin(|core, _| core.sessions[s.0 as usize].ear > disk::Out::MAIL);
    assert!(early.join().unwrap(), "建好了还找不到");
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.pump(ended);
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines), field(&lines[0], &["output"])), (vec!["user".to_string(), "assistant".into(), "end".into()], "起了😀\n好\n".into()));
    r.same_reopened(s);
}

/// 会话明明没有了的马上说，不等它建好：不留在硬盘上的（目录是空的），日志里有字、没有人在听的，套接字的文件还在也一样。
#[test]
fn a_session_that_is_not_there_is_told_at_once() {
    let dir = fsx::test_dir("door-gone");
    std::fs::write(dir.join("log.jsonl"), "一行\n").unwrap();
    let ask = |dir: &std::path::Path| {
        let since = std::time::Instant::now();
        assert!(door::reach(dir).is_none());
        since.elapsed().as_millis()
    };
    assert!(ask("".as_ref()) < 1000 && ask(&dir) < 1000);
    sys::hush(sys::listen(&dir), &dir);
    assert!(dir.join("sock").exists() && ask(&dir) < 1000);
}

/// 重开的会话，日志里早就有字：日志锁着、套接字还没有开好的等一等。关着的马上说（见上一条）。
#[test]
fn a_session_still_being_opened_is_waited_for() {
    let dir = fsx::test_dir("door-opening");
    std::fs::write(dir.join("log.jsonl"), "{\"k\":\"user\",\"text\":\"说过的😀\"}\n").unwrap();
    let log = Log::begin(&dir.join("log.jsonl")).unwrap();
    let own = dir.clone();
    let early = std::thread::spawn(move || door::reach(&own).is_some());
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!early.is_finished(), "没有等套接字开好");
    let ear = sys::listen(&dir);
    assert!(early.join().unwrap());
    sys::close(ear);
    drop(log);
}

/// 模型正在说：掐断它，命令前面的话先进日志；命令跑着时说的话、又一条命令都等着，照说的先后办，请求只在最后发。
#[test]
fn words_and_commands_are_done_in_the_order_they_were_said() {
    let fake = serve(|_, n| if n == 0 { stalled(&[HALF_TEXT]) } else { Canned::whole(text_reply("都看到了")) });
    let mut r = rig("s-bang-order", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "讲个故事", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text ")));
    r.core.prompt(s, "先说一句", &mut r.lp);
    r.core.say(s, bang(&format!("{}; echo 头一条😀", wait_for("go"))), &mut r.lp);
    r.core.prompt(s, "后一句", &mut r.lp);
    r.pump(started_bang);
    r.core.prompt(s, "再后一句😀", &mut r.lp);
    r.core.say(s, bang("echo 第二条; ls 没有的目录 2>/dev/null"), &mut r.lp);
    r.core.prompt(s, "最后一句，结尾是中文", &mut r.lp);
    assert_eq!(r.waiting(s), "后一句\n\n再后一句😀\n\necho 第二条; ls 没有的目录 2>/dev/null\n\n最后一句，结尾是中文");
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "user"]);
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.pump(ended);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "user", "user", "user", "user", "user", "assistant", "end"]);
    let said = |i: usize| if json::get(&lines[i], &["shell"]).is_some() { field(&lines[i], &["output"]) } else { field(&lines[i], &["text"]) };
    assert_eq!([2, 3, 4, 5, 6].map(said), ["先说一句", "头一条😀\n", "后一句\n\n再后一句😀", "第二条\n", "最后一句，结尾是中文"]);
    assert_eq!(fake.bodies().len(), 2);
    let told: Vec<&str> = r.seen.iter().map(String::as_str).filter(|l| l.starts_with("0 user ")).collect();
    assert_eq!(told, ["0 user \"先说一句\"", "0 user \"后一句\\n\\n再后一句😀\"", "0 user \"最后一句，结尾是中文\""]);
}

/// 打断：命令整组停下，已经有的输出照样记，写明是人打断的；不发请求；它后面等着的还给人。这一轮留着不撤，下一次请求模型看得到。
/// `/undo` 把命令还回来，`/redo` 不再运行它。
#[test]
fn interrupting_ones_own_command_keeps_what_it_printed_and_gives_the_rest_back() {
    let fake = model();
    let mut r = rig("s-bang-stop", &fake, false);
    let s = r.new_session();
    let cmd = "echo $$ > pid; echo 开始😀; sleep 300; echo 不该有";
    r.core.say(s, bang(cmd), &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"开始😀\\n\"")));
    let pid: u32 = std::fs::read_to_string(r.dir.join("work/pid")).unwrap().trim().parse().unwrap();
    r.core.say(s, bang("echo 排着的"), &mut r.lp);
    r.core.prompt(s, "也不发，结尾是中文", &mut r.lp);
    r.stops_at_once(s);
    r.pump(|_| sys::reap() || !alive(pid));
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines), fake.bodies().len()), (vec!["user".to_string(), "end".into()], 0));
    let block = r#"<user-shell reason=\"interrupted\">\n$ echo $$ > pid; echo 开始😀; sleep 300; echo 不该有\n开始😀\nKilled by signal 9.\n</user-shell>\n"#;
    assert_eq!(plain(&lines[0]), format!(r#"{{"k":"user","text":"{block}","shell":"{cmd}","signal":9,"ms":N,"reason":"interrupted","output":"开始😀\n""#));
    let back: Vec<_> = r.core.take_back(s).into_iter().map(|b| (b.text, b.bang)).collect();
    assert_eq!(back, [("echo 排着的".to_owned(), true), ("也不发，结尾是中文".to_owned(), false)]);
    assert!(r.core.withdraw(s, &mut r.lp).is_none());
    r.seen.clear();
    r.core.prompt(s, "怎么停了", &mut r.lp);
    r.pump(ended);
    let sent = fake.bodies()[0].clone();
    assert!(sent.contains("Killed by signal 9.") && sent.contains("怎么停了"));
    let before = r.log_lines(s);
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "怎么停了");
    assert_eq!(r.undone(s, &before), 2);
    let before = r.log_lines(s);
    let back = r.core.undo(s, &mut r.lp).unwrap().one();
    assert_eq!((back.text.as_str(), back.bang), (cmd, true));
    assert!(r.log_lines(s).len() == before.len() + 1);
}

/// 程序退出时自己的命令还在运行：整组停下，照打断的记下来，下次打开也不自己接着做；等着的话也写下来，等着的命令没有运行过，不写。
#[test]
fn leaving_writes_down_the_command_that_was_still_running() {
    let fake = model();
    let mut r = rig("s-bang-leave", &fake, false);
    let s = r.new_session();
    r.core.say(s, bang("echo $$ > pid; echo 开始😀; sleep 300"), &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"开始😀\\n\"")));
    let pid: u32 = std::fs::read_to_string(r.dir.join("work/pid")).unwrap().trim().parse().unwrap();
    r.core.prompt(s, "等着的😀", &mut r.lp);
    r.core.say(s, bang("echo 等着的命令"), &mut r.lp);
    r.core.send_now(s, &mut r.lp);
    r.core.halt(s, &mut r.lp);
    disk::wait();
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines), field(&lines[0], &["reason"]), field(&lines[0], &["output"])), (vec!["user".to_string(), "user".into(), "end".into()], "interrupted".into(), "开始😀\n".into()));
    assert_eq!((field(&lines[1], &["text"]), field(&lines[2], &["reason"])), ("等着的😀".to_string(), "interrupted".into()));
    assert!(!r.core.carry_on(s, &mut r.lp));
    assert_eq!((fake.bodies().len(), r.core.busy(s)), (0, false));
    // 停下的信号已经发了，它没了要再过一会儿。
    r.pump(|_| sys::reap() || !alive(pid));
}

/// 在子代理的会话里也一样：交给模型的就是命令和输出，外面不再包一层「人说的话」。
#[test]
fn a_command_run_in_a_subagents_session_is_not_wrapped_as_words() {
    let fake = model();
    let mut r = rig("s-bang-sub", &fake, false);
    let s = r.new_session();
    r.core.sessions[s.0 as usize].sub = true;
    r.core.say(s, bang("echo 中文😀"), &mut r.lp);
    r.pump(ended);
    let line = r.log_lines(s).remove(0);
    assert_eq!((field(&line, &["text"]), field(&line, &["typed"])), ("<user-shell reason=\"exited\">\n$ echo 中文😀\n中文😀\nExit status 0.\n</user-shell>\n".to_string(), "<none>".into()));
}

/// 重做的照原样再交一遍，命令不再运行；重新打开的会话和一直开着的一样，撤回来还是命令。旧版写的也认得。
#[test]
fn redoing_sends_the_same_result_and_a_reopened_session_knows_it_was_a_command() {
    let fake = model();
    let mut r = rig("s-bang-redo", &fake, false);
    let s = r.new_session();
    r.core.say(s, bang("echo 跑过 >> ran.txt; echo 中文😀"), &mut r.lp);
    r.pump(ended);
    r.same_reopened(s);
    let first = r.log_lines(s);
    r.seen.clear();
    assert!(r.core.redo(s, &mut r.lp));
    r.pump(ended);
    let lines = r.log_lines(s);
    assert_eq!((field(&lines[4], &["text"]), field(&lines[4], &["shell"]), field(&lines[4], &["output"])), (field(&first[0], &["text"]), field(&first[0], &["shell"]), "中文😀\n".into()));
    assert_eq!(std::fs::read_to_string(r.dir.join("work/ran.txt")).unwrap(), "跑过\n");
    assert_eq!(fake.bodies()[0], fake.bodies()[1]);
    r.same_reopened(s);

    let log = concat!(
        r#"{"k":"user","context":"旧的事实\n","text":"<user-shell reason=\"exited\">\n$ ls 目录\n甲😀\nExit status 0.\n</user-shell>\n","shell":"ls 目录","exit":0,"ms":12,"output":"甲😀\n","at":1}"#, "\n",
        r#"{"k":"assistant","text":"好","usage":{"input":1,"output":1},"model":"m","ms":1,"at":2}"#, "\n",
        r#"{"k":"end","reason":"completed","at":3}"#, "\n",
    );
    let t = r.open_with(log.as_bytes());
    r.spin(|core, _| !core.loading(t));
    assert_eq!((r.core.title(t), r.core.log(t).entries()[0].flags & log::SHELL), ("ls 目录", log::SHELL));
    let back = r.core.undo(t, &mut r.lp).unwrap().one();
    assert_eq!((back.text.as_str(), back.bang), ("ls 目录", true));
}

/// 起不来的照 shell 找不到命令时的退出码记，输出是为什么；会话还没读完、正在压缩的时候说的，等读完、压完再跑。
#[test]
fn a_command_that_cannot_start_is_recorded_and_one_said_too_early_waits() {
    let fake = model();
    let mut r = rig("s-bang-early", &fake, false);
    let log = big_log(20);
    let s = r.open_with(&log);
    let before = Log::peek(&r.log_path(s), &mut meter()).unwrap().len();
    assert!(r.core.loading(s));
    r.core.prompt(s, "先说的", &mut r.lp);
    r.core.say(s, bang("echo 读完才跑😀"), &mut r.lp);
    r.spin(|_, seen| ended(seen));
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines[before..]), field(&lines[before], &["text"]), field(&lines[before + 1], &["output"])), (vec!["user".to_string(), "user".into(), "assistant".into(), "end".into()], "先说的".into(), "读完才跑😀\n".into()));

    let t = r.new_session();
    std::fs::remove_dir_all(r.dir.join("work")).unwrap();
    r.seen.clear();
    r.core.say(t, bang("echo 跑不了"), &mut r.lp);
    r.pump(ended);
    let line = &r.log_lines(t)[0];
    let why = field(line, &["output"]);
    assert!(why.starts_with("Not run: the working directory ") && why.contains("created again, empty"), "{why}");
    assert_eq!((field(line, &["exit"]), field(line, &["output"])), ("127".into(), why.clone()));
    assert!(field(line, &["text"]).ends_with(&format!("$ echo 跑不了\n{why}Exit status 127.\n</user-shell>\n")));
    // 目录新建好了，再说一次就运行。
    r.seen.clear();
    r.core.say(t, bang("echo 又能跑了😀"), &mut r.lp);
    r.pump(ended);
    assert!(r.log_lines(t).iter().any(|l| field(l, &["output"]) == "又能跑了😀\n"));
}

/// 几句话接成一句：中间隔一个空行，贴的位置跟着挪；只有一条命令的还是命令。
#[test]
fn words_put_together_keep_where_the_pasted_ones_are() {
    let put = |all: Vec<Said>| {
        let s = joined(all);
        (s.bang, s.text, s.pasted)
    };
    let pasted = |text: &str| Said { text: text.into(), pasted: vec![(0, text.len(), 0)], ..Said::default() };
    assert_eq!(put(vec![pasted("话"), Said { text: "乙😀".into(), ..Said::default() }, pasted("丙")]), (false, "话\n\n乙😀\n\n丙".into(), vec![(0, 3, 0), (14, 17, 0)]));
    assert_eq!(put(vec![bang("ls")]), (true, "ls".into(), vec![]));
}

/// 命令刚说、还没有开始就撤回（两样在同一批里到）：同刚说的话，正忙着，不撤；命令照常运行，不会发出一次什么都没说的请求。
#[test]
fn undoing_a_command_that_has_not_started_yet_sends_no_empty_request() {
    let fake = model();
    let mut r = rig("s-bang-undo-early", &fake, false);
    let s = r.new_session();
    r.core.say(s, bang("echo 刚说的😀"), &mut r.lp);
    assert!(r.core.undo(s, &mut r.lp).is_none() && r.core.busy(s));
    r.pump(ended);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "end"]);
    assert_eq!(fake.bodies().len(), 1);
    assert_eq!(field(&lines[0], &["output"]), "刚说的😀\n");
}
