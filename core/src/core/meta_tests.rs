use super::*;

/// 列一遍磁盘上的会话。
pub fn listed(core: &mut Core) -> Vec<Meta> {
    core.list();
    let t0 = fmt::mono_ms();
    loop {
        if let Some(found) = core.listed() {
            assert!(core.listing.is_none() && found.is_sorted_by(|a, b| a.updated >= b.updated));
            return found;
        }
        assert!(fmt::mono_ms() - t0 < 60_000, "列不完");
        std::thread::yield_now();
    }
}

/// 列出来的一个：编号、标题、在不在跑。
pub fn row(m: &Meta) -> (&str, &str, bool) {
    (&m.id, &m.title, m.live == Live::Busy)
}

impl Rig {
    /// 另一个进程（这里是另一个 [`Core`]）看同一个数据目录。
    pub fn other(&self) -> Core {
        Core::with(Conf { data: self.dir.join("data"), ..Conf::default() })
    }

    fn stored(&self, id: &str) -> String {
        std::fs::read_to_string(self.dir.join("data/sessions").join(id).join("meta.json")).unwrap()
    }
}

/// 列会话时说得出每一个在哪里开着、有没有事在运行：这个进程里的照内存，别的进程的看它的门和日志。只有后台命令在跑的也是在运行；上一次打开时
/// 没有跑完、跟着程序没了的不是。
#[test]
fn the_list_tells_where_every_session_is_open_and_whether_anything_runs_in_it() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        match role == "user" && said.contains("放到后台") {
            _ if said.contains("在跑的") => stalled(&[HALF_TEXT]),
            true => Canned::whole(call_reply(&[("c1", "shell", &super::jobs::bg("sleep 60"))])),
            _ => Canned::whole(text_reply("好😀")),
        }
    });
    let mut r = rig("m-live", &fake, false);
    let closed = "019b3bbc-fd40-7000-8000-000000000000";
    let dir = r.dir.join("data/sessions").join(closed);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("log.jsonl"), "{\"k\":\"user\",\"text\":\"关了的\"}\n").unwrap();
    let [idle, job, busy] = ["空闲的", "放到后台的", "在跑的"].map(|said| {
        let s = r.new_session();
        r.core.prompt(s, said, &mut r.lp);
        r.spin(|core, _| if said == "在跑的" { core.pending_len(s, true) > 0 } else { !core.busy(s) });
        r.open(s);
        s
    });
    let ids = [closed.to_owned(), r.core.id(idle).into(), r.core.id(job).into(), r.core.id(busy).into()];
    let live = |core: &mut Core| {
        let found = listed(core);
        ids.each_ref().map(|id| found.iter().find(|m| m.id == *id).unwrap().live)
    };
    assert_eq!(live(&mut r.core), [Live::Closed, Live::Idle, Live::Busy, Live::Busy]);
    assert!(r.core.works(job) && !r.core.busy(job) && !r.core.works(idle));
    assert_eq!(live(&mut r.other()), [Live::Closed, Live::Elsewhere, Live::BusyElsewhere, Live::BusyElsewhere]);
    // 程序没了，留下的命令没有回报。文件的时刻只准到几毫秒。
    std::thread::sleep(std::time::Duration::from_millis(30));
    let job = r.reopen(job);
    r.open(job);
    assert_eq!((live(&mut r.core), r.core.works(job)), ([Live::Closed, Live::Closed, Live::Idle, Live::Closed], false));
    assert_eq!(live(&mut r.other()), [Live::Closed, Live::Closed, Live::Elsewhere, Live::Closed]);
    // 又起一条：前面那一条的回报补上了，这一条在跑。
    r.talk(job, "再放到后台");
    disk::wait();
    assert_eq!(live(&mut r.other())[2], Live::BusyElsewhere);
}

#[test]
fn a_session_is_made_by_the_first_words_and_can_be_found_from_then_on() {
    let fake = serve(|_, _| stalled(&[HALF_TEXT]));
    let mut r = rig("m-first", &fake, false);
    let (quiet, s) = (r.new_session(), r.new_session());
    assert!(r.core.withdraw(s, &mut r.lp).is_none() && r.core.undo(s, &mut r.lp).is_none() && !r.core.redo(s, &mut r.lp));
    assert!(listed(&mut r.core).is_empty());
    disk::wait();
    assert!(!r.dir.join("data").exists(), "没说过话，什么都没留下");

    // 建不成的照实报；能建了再说就好了。
    std::fs::write(r.dir.join("data"), "占着").unwrap();
    let said = "没记下来的😀\n贴的\n第三行，结尾是中文";
    for sent in [false, true] {
        let stuck = disk::tests::stall();
        r.seen.clear();
        r.core.say(quiet, Said { text: said.into(), pasted: vec![(20, 26, 0)], ..Said::default() }, &mut r.lp);
        if sent {
            // 知道建不成以前，回答已经说到一半：当场停下，不等它说完。
            r.spin(|_, seen| seen.iter().any(|l| l.contains(" text ")));
        }
        drop(stuck);
        disk::wait();
        r.pump(ended);
        assert_eq!((r.seen.last().unwrap().as_str(), fake.bodies().len()), ("0 end EndTurn \"cannot write the session log; check disk space and directory permissions\"", sent as usize));
        let back = r.core.take_back(quiet).one();
        assert_eq!((&*back.text, back.pasted), (said, vec![(20, 26, 0)]), "贴的还是那一段");
    }
    std::fs::remove_file(r.dir.join("data")).unwrap();
    r.seen.clear();

    // 硬盘停着：盘上什么都还没有，说过话的照样在列表里，还没说过话的不在。
    let stuck = disk::tests::stall();
    r.core.prompt(s, "\n  第一句，结尾是表情😀\n第二行", &mut r.lp);
    let id = r.core.id(s).to_owned();
    assert!(!r.dir.join("data").exists(), "目录也不在说话的时候建");
    let want = "第一句，结尾是表情😀";
    // 没写成的那一句不当标题。
    let quiet_id = r.core.id(quiet).to_owned();
    // 两个都算刚刚更新的，先后不定。
    let found = listed(&mut r.core);
    let mut rows: Vec<_> = found.iter().map(row).collect();
    rows.sort_by_key(|r| r.2);
    assert_eq!(rows, [(&*quiet_id, "", false), (&*id, want, true)], "没等写盘就列得出来");
    drop(stuck);
    r.spin(|_, seen| seen.iter().any(|l| l.contains(" text ")));
    disk::wait();
    // 回答还没说完，程序这时没了：下一次起来也列得出来。
    let found = listed(&mut r.other());
    assert_eq!(found.iter().map(row).collect::<Vec<_>>(), [(&*id, want, false)], "没说过话的不在里面");
    assert!(fmt::now_ms() - found[0].updated < 60_000 && found[0].cwd == r.dir.join("work").to_str().unwrap());
    assert_eq!(fake.bodies().len(), 2);
    r.core.cancel(s, &mut r.lp);
    r.core.prompt(quiet, "这回记下来了", &mut r.lp);
    r.spin(|_, seen| seen.iter().any(|l| l.starts_with("0 text ")));
    assert_eq!(listed(&mut r.core).len(), 2);
    // 开着的照内存里的列，盘上没有了也在。
    disk::wait();
    std::fs::remove_dir_all(r.dir.join("data")).unwrap();
    let found = listed(&mut r.core);
    let mut titles: Vec<_> = found.iter().map(|m| &*m.title).collect();
    titles.sort();
    assert_eq!(titles, ["第一句，结尾是表情😀", "这回记下来了"]);
}

/// 旧版写的一个会话，不认识的行、不认识的键都在。交回日志和 `meta.json`。
fn old_version(id: &str, cwd: &str) -> (String, String) {
    let log = [
        r#"{"k":"user","context":"The local machine runs Arch Linux.\nYou run in TestHost 2026.12.3.\n<env time=\"2026-12-20 21:30\" timezone=\"Asia/Tokyo\" cwd=\"CWD\"/>\n<session id=\"ID\"/>\n<model provider=\"供应商\" name=\"模型\" effort=\"high\"/>\n","text":"\n 帮我看看这个目录😀\n第二行","images":[{"hash":"00ff","mime":"image/png","width":3,"height":2}],"pasted":[{"from":4,"to":9,"label":"贴的"}],"at":1766233800000,"preset":{"name":"full"}}"#,
        r#"{"k":"assistant","text":"我看看。","reasoning":"先列一下","calls":[{"id":"c1","name":"shell","args":"{\"command\":\"ls\"}"}],"usage":{"input":9,"output":5,"cache_read":0,"cache_write":0},"model":"供应商/模型","seen":1,"first":120,"ms":900,"spans":[[0,120,300]],"bound":"甲","at":1766233801000}"#,
        r#"{"k":"spent","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"供应商/模型","at":1766233801500}"#,
        r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"文件😀\n","said":{"title":"列目录"},"at":1766233802000}"#,
        r#"{"k":"assistant","text":"只有一个文件，结尾是中文","usage":{"input":9,"output":5,"cache_read":0,"cache_write":0},"model":"供应商/模型","at":1766233803000}"#,
        r#"{"k":"end","reason":"completed","at":1766233803001}"#,
        r#"{"k":"loop","on":false,"at":1766233803002}"#,
    ];
    let meta = r#"{"id":"ID","title":"","created":1766233800000,"updated":1766233803001,"cwd":"CWD","model":"供应商/模型","preview":"帮我看看这个目录😀","turns":1,"preset":{"name":"写代码","unlisted":true,"features":{"web":true,"parent":["不是这一层的"]}}}"#;
    let fill = |s: &str| s.replace("ID", id).replace("CWD", cwd);
    (log.map(|l| fill(l) + "\n").concat(), fill(meta))
}

#[test]
fn a_session_the_old_version_wrote_is_listed_and_goes_on_whatever_is_left_of_its_meta() {
    let fake = serve(|_, n| Canned::whole(if n % 2 == 0 { call_reply(&[("c1", "shell", &shell_args("pwd", ""))]) } else { text_reply("看到了😀") }));
    let mut r = rig("m-lm", &fake, false);
    let cwd = r.dir.join("work/中文 目录😀");
    std::fs::create_dir(&cwd).unwrap();
    let cwd = cwd.to_str().unwrap();
    let said = "帮我看看这个目录😀";
    let whole = |id: &str| old_version(id, cwd).1;
    let half = |id: &str| whole(id)[..whole(id).find("目录😀\",\"turns").unwrap()].to_owned();
    // 剩下的 `meta.json`（没有的是 `None`）、标题、最后更新的时刻是不是它里面记着的。
    type Left<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;
    let cases: [(Left, &str, bool); 9] = [
        (&|id| Some(whole(id).into()), said, true),
        // 改短了的在后面补空格。
        (&|id| Some((whole(id) + &" ".repeat(300)).into()), said, true),
        (&|id| Some(whole(id).replace("\"title\":\"\"", "\"title\":\"人起的名字😀\"").into()), "人起的名字😀", true),
        (&|id| Some(whole(id).replace("\"preview\"", "\"以前没有这一格\"").replace("\"title\"", "\"也没有\"").into()), said, true),
        (&|_| None, said, false),
        (&|_| Some(Vec::new()), said, false),
        (&|_| Some(b"\n[1,2]\0\0\0".to_vec()), said, false),
        (&|id| Some(half(id).into()), said, false),
        // 断在一个字的中间。
        (&|id| Some(half(id).as_bytes()[..half(id).len() - 1].to_vec()), said, false),
    ];
    for (n, (left, title, dated)) in cases.into_iter().enumerate() {
        let id = format!("019b3bbc-fd40-7000-8000-00000000000{n}");
        let dir = r.dir.join("data/sessions").join(&id);
        std::fs::create_dir_all(&dir).unwrap();
        let log = old_version(&id, cwd).0;
        std::fs::write(dir.join("log.jsonl"), &log).unwrap();
        let _ = left(&id).map(|m| std::fs::write(dir.join("meta.json"), m).unwrap());

        let updated = if dated { 1_766_233_803_001 } else { fsx::stat(&dir.join("log.jsonl")).unwrap().ms() };
        let found = listed(&mut r.core);
        let m = found.iter().find(|m| m.id == id).unwrap();
        assert_eq!((row(m), m.updated), ((&*id, title, false), updated), "第 {n} 种");
        assert!(std::fs::read(dir.join("meta.json")).ok() == left(&id) && std::fs::read_to_string(dir.join("log.jsonl")).unwrap() == log, "只是列一下，什么都不写");

        r.seen.clear();
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        r.spin(|core, _| !core.loading(s));
        r.core.prompt(s, "再看一眼，结尾是中文", &mut r.lp);
        r.pump(ended);
        let lines = r.log_lines(s);
        assert_eq!(field(&lines[9], &["output"]), format!("{cwd}\n"), "第 {n} 种：命令在原来的目录里跑");
        // 没变的事实不再带，变了的带上。
        assert!(!lines[7].contains("The local machine runs Arch Linux.") || prompt::os_name() != "Arch Linux", "{}", lines[7]);
        assert!(lines[7].contains("You run in TestHost ") && !lines[7].contains("<session id=") && !lines[7].contains("<model "), "{}", lines[7]);
        let body = &fake.bodies()[n * 2];
        assert!(json::valid(body) && ["第二行", "只有一个文件，结尾是中文", "再看一眼，结尾是中文"].iter().all(|w| body.contains(w)), "{body}");
        let now = r.stored(&id);
        let got = ["id", "created", "cwd", "model", "preview", "turns"].map(|k| field(&now, &[k]));
        assert_eq!(got, [&*id, "1766233800000", cwd, "供应商/模型", said, "2"], "第 {n} 种");
        assert_eq!(field(&now, &["title"]), if title == said { "" } else { title }, "人起的名字和第一句话各在各的格里");
    }
}

/// `recent` 里现在写着的。
fn noted(r: &Rig) -> String {
    disk::wait();
    std::fs::read_to_string(r.dir.join("data/recent")).unwrap_or_default()
}

/// 切过去、不说话：`--continue` 接着的就是它，它自己的日志、`meta.json` 一个字节不动（没有的、读不懂的也不补），在列表里的先后不变。还没有说过话的不记。
#[test]
fn switching_to_a_session_makes_it_the_one_to_continue_and_touches_nothing_of_it() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("m-touch", &fake, false);
    let root = r.dir.join("data/sessions");
    let cwd = r.dir.to_str().unwrap().to_owned();
    let id = |n: usize| format!("019b3bbc-fd40-7000-8000-00000000000{n}");
    let (log, whole) = old_version(&id(0), &cwd);
    let kept: [Option<String>; 4] = [Some(whole.clone()), Some(whole.replace("1766233803001,\"cwd", "1766233999999,\"cwd")), None, Some("{\"updated\":17".into())];
    for (n, meta) in kept.iter().enumerate() {
        std::fs::create_dir_all(root.join(id(n))).unwrap();
        std::fs::write(root.join(id(n)).join("log.jsonl"), &log).unwrap();
        meta.iter().for_each(|m| std::fs::write(root.join(id(n)).join("meta.json"), m).unwrap());
    }
    // 后两个的时刻照日志文件的：放到前两个的前面去。
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_766_233_000);
    let _ = [2, 3].map(|n| std::fs::File::options().write(true).open(root.join(id(n)).join("log.jsonl")).unwrap().set_modified(old).unwrap());
    let order = [1, 0, 3, 2].map(id);
    let ids = |all: Vec<Meta>| all.into_iter().map(|m| m.id).collect::<Vec<_>>();
    assert_eq!((crate::core::meta::last(&root), ids(listed(&mut r.other()))), (Some(id(1)), order.to_vec()));
    for n in [3, 2, 0, 1, 0] {
        let s = r.core.load_session(&id(n), &mut r.lp).unwrap();
        r.spin(|core, _| !core.loading(s));
        std::thread::sleep(std::time::Duration::from_millis(2));
        r.core.touch(s);
        disk::wait();
        assert_eq!(crate::core::meta::last(&root), Some(id(n)));
        assert_eq!(std::fs::read_to_string(root.join(id(n)).join("meta.json")).ok(), kept[n]);
        assert!(std::fs::read_to_string(root.join(id(n)).join("log.jsonl")).unwrap() == log);
        // 这个进程里开着的、别的进程看到的，先后都没有变。
        assert_eq!((ids(listed(&mut r.core)), ids(listed(&mut r.other()))), (order.to_vec(), order.to_vec()));
    }
    let (s, was) = (r.new_session(), noted(&r));
    r.core.touch(s);
    disk::wait();
    assert_eq!((std::fs::read_dir(&root).unwrap().count(), noted(&r)), (4, was));
}

/// 记着的没有了、是派给子代理的、日志是空的，`--continue` 打开下一个；一个都不能用、文件坏了的，照每一个最后有过动静的时刻。
#[test]
fn what_is_noted_as_the_latest_but_cannot_be_opened_is_passed_over() {
    let r = rig("m-point", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let id = |n: u32| format!("019b3bbc-fd40-7000-8000-00000000000{n}");
    let root = r.dir.join("data/sessions");
    for (n, at, more, log) in [(1, 5, "", "{\"k\":\"user\",\"text\":\"说😀\"}\n"), (2, 9, "", "{\"k\":\"user\",\"text\":\"说\"}\n"), (3, 99, ",\"parent\":\"019b3bbc-fd40-7000-8000-000000000001\"", "{}\n"), (4, 99, "", "")] {
        std::fs::create_dir_all(root.join(id(n))).unwrap();
        std::fs::write(root.join(id(n)).join("log.jsonl"), log).unwrap();
        std::fs::write(root.join(id(n)).join("meta.json"), format!("{{\"updated\":{at},\"cwd\":\"/\"{more}}}")).unwrap();
    }
    for (on, ids, want) in [(1, vec![2, 1], 1), (0, vec![1, 2], 1), (9, vec![1, 2], 1), (3, vec![4, 9, 1, 2], 1), (3, vec![4, 9], 2), (0, vec![], 2)] {
        let on = if on > 0 { id(on) + " 7" } else { "-".into() };
        std::fs::write(r.dir.join("data/recent"), super::tools::join(&[&on, "\n", &ids.iter().map(|&n| id(n) + "\n").collect::<String>()])).unwrap();
        assert_eq!(crate::core::meta::last(&root), Some(id(want)), "{on} {ids:?}");
    }
    std::fs::write(r.dir.join("data/recent"), "坏了😀").unwrap();
    assert_eq!(crate::core::meta::last(&root), Some(id(2)));
}

/// 只在一个会话里说话：头一句记一次，以后不管说几轮、出错没出错、切换到它、看着它退出，都不再写；换一个会话说话才写。子代理的、不留在硬盘上的不记。
#[test]
fn talking_in_one_session_notes_the_order_once() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("m-once", &fake, false);
    let stamp = |r: &Rig| fsx::stat(&r.dir.join("data/recent")).ok();
    let s = r.new_session();
    r.talk(s, "头一句😀");
    disk::wait();
    let (id, was) = (r.core.id(s).to_owned(), stamp(&r));
    assert_eq!(noted(&r), format!("-\n{id}\n+\n"));
    for said in ["第二句", "第三句", "第四句😀"] {
        r.talk(s, said);
        r.core.touch(s);
    }
    r.core.halt(s, &mut r.lp);
    disk::wait();
    assert!(stamp(&r) == was);
    r.restart();
    let two = r.new_session();
    r.talk(two, "另一个");
    disk::wait();
    assert_eq!(noted(&r), format!("-\n{}\n{id}\n+\n", r.core.id(two)));
}

/// 用掉的跟着 `meta.json` 走，列出来就有，不读日志：撤回了的、换过模型的都在内。没有这一格的（旧会话、在旧版里说过一轮的）说一轮就从头加出来；写坏了
/// 的整格不算，也从头加；开始记这一格以前的版本把它原样留着，回来接着加后来的几行。
#[test]
fn what_a_session_has_used_is_kept_beside_its_log() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("m-spent", &fake, false);
    let s = r.new_session();
    r.talk(s, "头一句😀");
    let one = r.core.paid(s)[0].tokens;
    assert!(one > 0);
    r.talk(s, "第二句");
    r.undo(s);
    r.talk(s, "第三句");
    let id = r.core.id(s).to_owned();
    let listed_ = |r: &mut Rig| listed(&mut r.other()).into_iter().find(|m| m.id == id).unwrap().paid;
    let now = r.core.paid(s)[0].clone();
    assert_eq!((now.tokens, &listed_(&mut r)), (3 * one, &now));
    let at = r.dir.join("data/sessions").join(&id).join("meta.json");
    let good = std::fs::read_to_string(&at).unwrap();
    let key = field(&good, &["spent"]);
    assert_eq!(key, format!("{{\"rows\":{},\"tokens\":{}}}", now.rows, now.tokens));
    let mut s = s;
    for (k, bad) in ["", "null", "[]", "{}", "{\"rows\":-1,\"tokens\":5}", "{\"rows\":99999999999,\"tokens\":5}", "{\"rows\":3,\"tokens\":\"很多😀\"}", "{\"rows\":3,\"tokens\":5,\"cost\":[{\"n\":1,\"currency\":\"人民币\"}]}",
        "{\"rows\":3,\"tokens\":5,\"cost\":[{\"currency\":\"CNY\"}]}", "{\"rows\":3,\"tokens\":5,\"cost\":[{\"n\":1,\"currency\":\"人\"}]}", "{\"rows\":999,\"tokens\":5}"].into_iter().enumerate() {
        let text = std::fs::read_to_string(&at).unwrap();
        let was = format!(",\"spent\":{}", field(&text, &["spent"]));
        std::fs::write(&at, text.replace(&was, &if bad.is_empty() { String::new() } else { format!(",\"spent\":{bad}") })).unwrap();
        if k < 10 {
            assert_eq!(listed_(&mut r), log::Paid::default(), "{bad}");
        }
        s = r.reopen(s);
        r.talk(s, "再说一句");
        assert_eq!(listed_(&mut r).tokens, (4 + k as u64) * one, "{bad}");
    }
    // 对得上的接着加，不再从头：旧会话每次打开都读一遍全部的回答，太慢。
    let (now, text) = (listed_(&mut r), std::fs::read_to_string(&at).unwrap());
    std::fs::write(&at, text.replace(&format!("\"tokens\":{}", now.tokens), "\"tokens\":7000")).unwrap();
    s = r.reopen(s);
    r.talk(s, "再说一句");
    assert_eq!(listed_(&mut r).tokens, 7000 + one);
    // 开着的时候日志被别处改过、行数没有少：跟着日志从头加。
    let log = at.with_file_name("log.jsonl");
    let text = std::fs::read_to_string(&log).unwrap();
    std::fs::write(&log, text.replacen("\"usage\":{\"input\":", "\"usage\":{\"input\":8", 1)).unwrap();
    r.talk(s, "改过以后😀");
    let mut whole = log::Paid::default();
    let copy = r.dir.join("copy.jsonl");
    std::fs::copy(&log, &copy).unwrap();
    whole.count(&Log::open(&copy, &mut meter()).unwrap());
    let now = listed_(&mut r);
    assert_eq!(now, whole);
}

/// 列表里照什么排：人说了一句、一轮自己结束了（做完的、出错的、到点自己开的）才算有过动静。改名字、换模型、换预设、设窗口、撤回、打断、退出时停下、接着做，
/// 都不算；重新打开以后还是那个时刻。
#[test]
fn only_words_and_finished_turns_move_a_session_up() {
    let gate = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let how = gate.clone();
    let fake = serve(move |_, _| match how.load(std::sync::atomic::Ordering::Relaxed) {
        0 => Canned::whole(text_reply("好😀")),
        1 => Canned::whole(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 2\r\n\r\n{}".to_vec()),
        _ => Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true },
    });
    let set = |n| gate.store(n, std::sync::atomic::Ordering::Relaxed);
    let mut r = rig("m-moved", &fake, false);
    let s = r.new_session();
    let id = r.core.id(s).to_owned();
    // 列出来的、盘上写着的是同一个时刻（盘上的在一轮当中还没有写到）。
    let at = |r: &mut Rig, disk: bool| {
        crate::base::disk::wait();
        let at = listed(&mut r.core).iter().find(|m| m.id == id).unwrap().updated;
        assert!(!disk || field(&r.stored(&id), &["updated"]) == at.to_string());
        std::thread::sleep(std::time::Duration::from_millis(3));
        at
    };
    let ends = |r: &Rig| r.seen.iter().filter(|l| l.contains(" end ")).count();
    let turn = |r: &mut Rig, said: &str| {
        let n = ends(r);
        r.core.prompt(s, said, &mut r.lp);
        let said = at(r, false);
        r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() > n);
        said
    };
    let said = turn(&mut r, "头一句，结尾是表情😀");
    let done = at(&mut r, true);
    assert!(said < done);
    // 这几样都不算。
    r.core.rename(s, "名字😀");
    assert_eq!(at(&mut r, true), done, "改名字");
    r.core.set_window(s, 9000);
    assert_eq!(at(&mut r, true), done, "设窗口");
    r.core.set_effort(s, "high");
    assert_eq!(at(&mut r, true), done, "换强度");
    r.core.touch(s);
    assert_eq!(at(&mut r, true), done, "看着");
    r.core.halt(s, &mut r.lp);
    assert_eq!(at(&mut r, true), done, "空闲着退出");
    // 出错的一轮。
    set(1);
    let said = turn(&mut r, "第二句");
    let failed = at(&mut r, true);
    assert!(done < said && said < failed);
    r.core.undo(s, &mut r.lp).unwrap();
    assert_eq!(at(&mut r, true), failed, "撤回");
    // 打断的照说话的时刻。
    set(2);
    let n = ends(&r);
    r.core.prompt(s, "第三句，打断它", &mut r.lp);
    r.spin(|core, _| core.busy(s));
    let said = at(&mut r, false);
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() > n);
    assert_eq!(at(&mut r, true), said, "打断");
    // 退出时停下的也照说话的时刻；重新打开、接着做，直到它自己结束。
    r.core.prompt(s, "第四句，做到一半退出😀", &mut r.lp);
    r.spin(|core, _| core.busy(s));
    let said = at(&mut r, false);
    r.core.halt(s, &mut r.lp);
    assert_eq!(at(&mut r, true), said, "退出时停下");
    r.restart();
    set(0);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(s));
    assert_eq!(at(&mut r, true), said, "重新打开");
    let n = ends(&r);
    assert!(r.core.carry_on(s, &mut r.lp));
    assert_eq!(at(&mut r, false), said, "接着做");
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() > n);
    assert!(at(&mut r, true) > said, "接着做完了");
}

/// 旧版派给子代理的会话（`meta.json` 里写着派它的是哪一个）不列，它自己也不列；照编号打得开，这一次运行里就列着，时刻是它自己的。
/// 在这边说过话，不认识的格一个字节不变，别的进程照样不列它。
#[test]
fn a_session_of_a_subagent_of_the_old_version_is_not_listed_but_opens() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("m-sub", &fake, false);
    let cwd = r.dir.to_str().unwrap().to_owned();
    let id = |n: u32| format!("019b3bbc-fd40-7000-8000-00000000000{n}");
    // 后一格是以后才有的。
    let of = r#","parent":"019b3bbc-fd40-7000-8000-000000000000","job":"查\"资料\u4e2d😀","depth":1,"forks":12, "以后的\"格" : [1.50, {"title":"}"}, null]"#;
    for (n, parent) in ["", ",\"parent\":\"\"", of].into_iter().enumerate() {
        let dir = r.dir.join("data/sessions").join(id(n as u32));
        std::fs::create_dir_all(&dir).unwrap();
        let (log, meta) = old_version(&id(n as u32), &cwd);
        std::fs::write(dir.join("log.jsonl"), log).unwrap();
        std::fs::write(dir.join("meta.json"), meta.replace("\"title\":\"\"", "\"title\":\"人起的名字😀\"").strip_suffix('}').unwrap().to_owned() + parent + "}").unwrap();
    }
    let ids = |core: &mut Core| {
        let mut ids: Vec<_> = listed(core).into_iter().map(|m| m.id).collect();
        ids.sort();
        ids
    };
    assert_eq!(ids(&mut r.core), [id(0), id(1)]);
    let s = r.core.load_session(&id(2), &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(s));
    let found = listed(&mut r.core);
    let m = found.iter().find(|m| m.id == id(2)).unwrap();
    assert_eq!((row(m), m.updated), ((&*id(2), "人起的名字😀", false), 1_766_233_803_001));
    assert!(found.iter().all(|m| m.rest.capacity() == 0), "列表用不到的不攒着");

    r.core.prompt(s, "接着说，结尾是中文", &mut r.lp);
    r.pump(ended);
    disk::wait();
    let now = r.stored(&id(2));
    let head = format!(r#"{{"id":"{}","title":"人起的名字😀","created":1766233800000,"updated":{},"cwd":"{cwd}","model":"供应商/模型","preview":"帮我看看这个目录😀","turns":2"#, id(2), field(&now, &["updated"]));
    let preset = r#","preset":{"name":"写代码","unlisted":true,"features":{"web":true,"parent":["不是这一层的"]}}"#;
    assert_eq!(now, head + preset + &of.replace(", \"以后的\\\"格\" : ", ",\"以后的\\\"格\":") + &format!(",\"spent\":{}}}\n", field(&now, &["spent"])));
    assert_eq!((ids(&mut r.core), ids(&mut r.other())), (vec![id(0), id(1), id(2)], vec![id(0), id(1)]));
}

/// `--continue` 打开的：最后更新的一个，不管写在哪、在哪个目录里工作。派给子代理的、名字不是编号的（人拷出来的一份）再新也不算；没有
/// `meta.json` 的照日志的修改时间。
#[test]
fn the_latest_session_is_the_one_updated_last() {
    let mut r = rig("m-last", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let none = Err("there is no session to continue");
    assert_eq!(r.core.load_last(&mut r.lp), none, "连目录都没有");
    let id = |n: u32| format!("019b3bbc-fd40-7000-8000-00000000000{n}");
    let root = r.dir.join("data/sessions");
    let put = |name: &str, meta: &str| {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join("log.jsonl"), "{\"k\":\"user\",\"text\":\"说😀\"}\n").unwrap();
        std::fs::write(root.join(name).join("meta.json"), meta).unwrap();
    };
    put(&id(7), "{\"updated\":900,\"cwd\":\"/\",\"parent\":\"019b3bbc-fd40-7000-8000-000000000001\"}");
    put(&(id(1) + ".bak"), "{\"updated\":901,\"cwd\":\"/\"}");
    std::fs::create_dir_all(root.join(id(8))).unwrap();
    // 断电以后剩下的：日志是空的，`meta.json` 是好的，或者也是空的（时刻照日志，是最新的）。
    for (n, meta) in [(6, "{\"updated\":902,\"cwd\":\"/\"}"), (9, "")] {
        put(&id(n), meta);
        std::fs::write(root.join(id(n)).join("log.jsonl"), "").unwrap();
    }
    assert_eq!(r.core.load_last(&mut r.lp), none, "没有一个能算");
    for (n, at) in [(3, 5), (1, 700), (2, 6)] {
        put(&id(n), &format!("{{\"updated\":{at},\"cwd\":\"/别处😀\"}}"));
    }
    assert_eq!(crate::core::meta::last(&root), Some(id(1)));
    // 一样新的照编号。
    put(&id(4), "{\"updated\":700,\"cwd\":\"/\"}");
    assert_eq!(crate::core::meta::last(&root), Some(id(4)));
    put(&id(5), "读不懂");
    let s = r.core.load_last(&mut r.lp).unwrap();
    assert_eq!(r.core.id(s), id(5));
    // 开在别处的照样报错，不换一个。
    let mut other = r.other();
    assert_eq!(other.load_last(&mut r.lp), Err("the session is open in another window"));
}

/// `--continue`：刚说完、程序正要退出的会话，`meta.json` 里还是上一回合的时刻，照日志的时刻算。被强行结束的、有人在听的不这样算：日志的时刻拷贝
/// 一次就变了。等着它的时候它被删掉了，打开下一个。
#[test]
fn a_session_just_spoken_in_is_the_latest_before_its_time_is_written() {
    let mut r = rig("m-late", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let id = |n: u32| format!("019b3bbc-fd40-7000-8000-00000000000{n}");
    let root = r.dir.join("data/sessions");
    for (n, at) in [(1, 5), (2, 700), (3, 6)] {
        std::fs::create_dir_all(root.join(id(n))).unwrap();
        std::fs::write(root.join(id(n)).join("log.jsonl"), "{\"k\":\"user\",\"text\":\"说😀\"}\n").unwrap();
        std::fs::write(root.join(id(n)).join("meta.json"), format!("{{\"updated\":{at},\"cwd\":\"/别处😀\"}}")).unwrap();
    }
    let (dir, last) = (root.join(id(1)), || crate::core::meta::last(&root));
    assert_eq!(last(), Some(id(2)));
    sys::hush(sys::listen(&dir), &dir);
    assert_eq!(last(), Some(id(2)), "被强行结束的，留着套接字的文件");
    let held = std::fs::File::open(dir.join("log.jsonl")).unwrap();
    fsx::let_go(&held);
    fsx::lock(&held).unwrap();
    assert_eq!(last(), Some(id(1)), "正要退出");
    std::fs::remove_file(dir.join("sock")).unwrap();
    let ear = sys::listen(&dir);
    assert_eq!(last(), Some(id(2)), "有人在听");
    sys::hush(ear, &dir);
    assert_eq!(last(), Some(id(1)));
    opt::LEAVING_MS.set(600_000);
    let other = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::remove_dir_all(dir).unwrap();
        held
    });
    let s = r.core.load_last(&mut r.lp).unwrap();
    assert_eq!(r.core.id(s), id(2));
    other.join().unwrap();
}

/// `--continue`：照日志的时刻最近的是乙，可是开着它的程序正要退出，最后记下的是人正看着的甲：等它写完，打开的是甲。一直不放开的，说打不开。
#[test]
fn a_program_that_is_leaving_has_the_last_say_in_which_session_is_the_latest() {
    let mut r = rig("m-say", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let id = |n: u32| format!("019b3bbc-fd40-7000-8000-00000000000{n}");
    let root = r.dir.join("data/sessions");
    let put = |n: u32, at: u64| std::fs::write(root.join(id(n)).join("meta.json"), format!("{{\"updated\":{at},\"cwd\":\"/别处😀\"}}")).unwrap();
    for (n, at) in [(1, 5), (2, 700)] {
        std::fs::create_dir_all(root.join(id(n))).unwrap();
        std::fs::write(root.join(id(n)).join("log.jsonl"), "{\"k\":\"user\",\"text\":\"说😀\"}\n").unwrap();
        put(n, at);
    }
    let dir = root.join(id(2));
    sys::hush(sys::listen(&dir), &dir);
    let held = std::fs::File::open(dir.join("log.jsonl")).unwrap();
    fsx::let_go(&held);
    fsx::lock(&held).unwrap();
    opt::LEAVING_MS.set(30);
    assert_eq!(r.core.load_last(&mut r.lp), Err("the session is open in another window"));
    opt::LEAVING_MS.set(600_000);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            put(1, fmt::now_ms() + 60_000);
            std::fs::remove_file(dir.join("sock")).unwrap();
            drop(held);
        });
        let s = r.core.load_last(&mut r.lp).unwrap();
        assert_eq!(r.core.id(s), id(1));
    });
}

/// 列出来的近的在前，同一毫秒的照编号，不管读到的先后、有几个。
#[test]
fn the_listing_is_in_order_however_many_there_are() {
    let dir = test_dir("m-sort");
    let mut dice = log::tests::dice(7);
    let mut want: Vec<(u64, String)> = Vec::new();
    for n in [1, 2, 3, 4, 40, 300] {
        while want.len() < n {
            let (at, id) = (1766233800000 + dice(n / 2 + 1) as u64, format!("019b3bbc-fd40-7000-8000-{:012}", (want.len() * 7919) % 100_003));
            std::fs::create_dir_all(dir.join(&id)).unwrap();
            std::fs::write(dir.join(&id).join("log.jsonl"), "").unwrap();
            std::fs::write(dir.join(&id).join("meta.json"), format!("{{\"preview\":\"话😀\",\"updated\":{at}}}\n")).unwrap();
            want.push((at, id));
        }
        want.sort();
        let mut got: Vec<_> = crate::core::meta::all(&dir).into_iter().map(|m| (m.updated, m.id)).collect();
        got.reverse();
        assert_eq!(got, want, "{n} 个");
    }
}

/// 只要最近几个的：和全部列出来再挑的一样，读到的先后随便。开着的、子代理的老会话也在内；没有开着的子代理、没有标题的不占名额。头一次全列一遍、把先后记
/// 下来，以后只照记着的读那几个：别的会话在不在、写着什么都不看。
#[test]
fn a_short_listing_reads_only_what_it_shows() {
    let r = rig("m-few", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let dir = r.dir.join("data/sessions");
    let mut dice = log::tests::dice(11);
    let id = |n: usize| format!("019b3bbc-fd40-7000-8000-{:012}", (n * 7919) % 100_003);
    let put = |n: usize, meta: &str, log: &str| {
        std::fs::create_dir_all(dir.join(id(n))).unwrap();
        std::fs::write(dir.join(id(n)).join("log.jsonl"), log).unwrap();
        std::fs::write(dir.join(id(n)).join("meta.json"), meta).unwrap();
    };
    for n in 0..200 {
        let (at, kind) = (1766233800000 + n as u64 * 7919 % 4001, dice(10));
        let (title, sub) = (if kind == 0 { "" } else { "话😀" }, if kind == 1 { ",\"parent\":\"019b3bbc-fd40-7000-8000-000000000001\"" } else { "" });
        let said = if n % 3 == 0 { "{\"k\":\"user\",\"text\":\"日志里的😀\"}\n" } else { "" };
        put(n, &format!("{{\"preview\":\"{title}\",\"updated\":{at}{sub}}}\n"), said);
    }
    let list = |mine: &[crate::core::meta::Own], most: usize| {
        let l = Listing::later(dir.clone(), mine.to_vec(), most, false);
        disk::wait();
        loop {
            if let Some(found) = l.take() {
                return found;
            }
            std::thread::yield_now();
        }
    };
    let rows = |all: Vec<Meta>| -> Vec<_> { all.into_iter().map(|m| (m.id, m.title, m.updated, m.sub)).collect() };
    let whole = crate::core::meta::all(&dir);
    let fit = |m: &Meta| !m.sub && !m.title.is_empty();
    let want: Vec<String> = whole.iter().filter(|m| fit(m)).map(|m| m.id.clone()).collect();
    for (most, open) in [(1, 0), (8, 1), (8, 3), (30, 5), (100, 2), (150, 200), (300, 4)] {
        let when = |id: &String| whole.iter().find(|m| m.id == *id).unwrap().updated;
        let mine: Vec<crate::core::meta::Own> = (0..open).map(|n| id(n * 37 % 200)).map(|id| (when(&id), id)).map(|(at, id)| (id, at, false)).collect();
        for old in [String::new(), "坏了😀".into(), format!("-\n{}\n+\n", want[0])] {
            std::fs::write(r.dir.join("data/recent"), old).unwrap();
            for _ in 0..2 {
                let mut left = most;
                let kept: Vec<Meta> = crate::core::meta::all(&dir).into_iter().filter(|m| { let top = fit(m) && left > 0; left -= top as usize; top || mine.iter().any(|x| x.0 == m.id) }).collect();
                let got = list(&mine, most);
                assert_eq!(rows(got), rows(kept), "{most} {open}");
            }
            if most > 1 {
                assert_eq!(noted(&r), format!("-\n{}\n", want.join("\n")), "{most}");
            }
        }
    }
    // 排不上的都换成一读就看得出来的：照样是那几个。
    let kept = rows(list(&[], 8));
    for x in &want[8..] {
        std::fs::write(dir.join(x).join("meta.json"), "{\"preview\":\"不该读\",\"updated\":9999999999999}").unwrap();
    }
    assert_eq!(rows(list(&[], 8)), kept);
    // 记着的里面有几个没有了：后面的补上来。
    for x in &want[..3] {
        std::fs::remove_dir_all(dir.join(x)).unwrap();
    }
    assert_eq!(list(&[], 6).into_iter().map(|m| m.id).collect::<Vec<_>>()[0], want[8]);
    // 全部列一遍的，照会话自己写着的改正。
    list(&[], usize::MAX);
    assert_eq!(noted(&r).lines().nth(1).unwrap(), crate::core::meta::all(&dir).iter().find(|m| fit(m)).unwrap().id);
}

/// 撤掉的（撤得再晚也算）、程序自己说的不是第一句话。没有 `meta.json` 和它里面没有字（头一回合没走完程序就没了，以前的程序留下的）一样，都照日志。
#[test]
fn the_title_comes_from_the_first_words_that_still_count() {
    let mut r = rig("m-title", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let long = format!("{{\"k\":\"user\",\"text\":\"撤掉的\"}}\n{{\"k\":\"assistant\",\"text\":\"{}\"}}\n{{\"k\":\"withdraw\",\"skip\":[[0,2]]}}\n{{\"k\":\"user\",\"text\":\"很久以后的😀\"}}\n", "长".repeat(40_000));
    let cases = [
        (&*long, "很久以后的😀"),
        ("{\"k\":\"user\",\"text\":\"撤掉的\"}\n{\"k\":\"end\",\"reason\":\"interrupted\"}\n{\"k\":\"withdraw\",\"skip\":[[0,2]]}\n{\"k\":\"user\",\"text\":\"留下的😀\"}\n", "留下的😀"),
        ("{\"k\":\"user\",\"text\":\"到点了\",\"woke\":true}\n{\"k\":\"user\",\"text\":\"人说的\"}\n", "人说的"),
        ("{\"k\":\"user\",\"text\":[\"不是字符串\"]}\n", ""),
        ("", ""),
        ("读不懂的一行\n{\"k\":\"user\",\"text\":\"写到一半", ""),
    ];
    for (n, (log, want)) in cases.into_iter().enumerate() {
        let dir = r.dir.join(format!("data/sessions/019b3bbc-fd40-7000-8000-00000000000{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("log.jsonl"), log).unwrap();
        for left in ["", "{\"title\":\"\",\"updated\":5,\"cwd\":\"/\",\"preview\":\"\"}"] {
            let found = listed(&mut r.core);
            assert_eq!(found.iter().find(|m| dir.ends_with(&m.id)).unwrap().title, want, "第 {n} 种，{left}");
            std::fs::write(dir.join("meta.json"), left).unwrap();
        }
        let s = r.core.load_session(dir.file_name().unwrap().to_str().unwrap(), &mut r.lp).unwrap();
        r.spin(|core, _| !core.loading(s));
        assert_eq!(r.core.sessions[s.0 as usize].preview, want, "打开的和列出来的一样，第 {n} 种");
    }
}

/// 人起的名字当场算数、写进 `meta.json` 的 `title`，第一句话的开头还在 `preview` 里；说话、撤回第一句、重开都不丢，不要名字了
/// 又是第一句话。写不成的报出来，下一回合结束时再写。
#[test]
fn a_name_outlives_the_first_words_and_a_restart() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("m-name", &fake, false);
    let s = r.new_session();
    let id = r.core.id(s).to_owned();
    let say = |r: &mut Rig, s, text: &str| {
        r.seen.clear();
        r.core.prompt(s, text, &mut r.lp);
        r.pump(ended);
        disk::wait();
    };
    // 名字写完了的结果；`meta.json` 的两格。
    let done = |r: &mut Rig| {
        disk::wait();
        assert!(r.core.keeping());
        let (_, kind, kept) = r.core.kept().unwrap();
        assert!(kind == Core::NAME && r.core.kept().is_none());
        kept.unwrap()
    };
    let cells = |r: &Rig| ["title", "preview"].map(|k| field(&r.stored(&id), &[k]));
    let seen = |r: &mut Rig| (r.core.title(s).to_owned(), r.core.name(s).map(str::to_owned), listed(&mut r.core).remove(0).title, listed(&mut r.other()).remove(0).title);
    let told = |title: &str, name: Option<&str>| (title.to_owned(), name.map(str::to_owned), title.to_owned(), title.to_owned());

    say(&mut r, s, "第一句😀\n第二行");
    assert_eq!(seen(&mut r), told("第一句😀", None));
    assert!(r.core.rename(s, "迁移 \"引号\"😀"));
    done(&mut r).unwrap();
    assert_eq!((seen(&mut r), cells(&r)), (told("迁移 \"引号\"😀", Some("迁移 \"引号\"😀")), ["迁移 \"引号\"😀".to_owned(), "第一句😀".into()]));
    // 说了话、第一句撤掉了、又说了别的，名字都在。
    say(&mut r, s, "又一句");
    assert!(r.core.undo(s, &mut r.lp).is_some() && r.core.undo(s, &mut r.lp).is_some());
    disk::wait();
    assert_eq!((seen(&mut r), cells(&r)), (told("迁移 \"引号\"😀", Some("迁移 \"引号\"😀")), ["迁移 \"引号\"😀".to_owned(), "".into()]));
    say(&mut r, s, "换了一句，结尾是中文");
    assert_eq!(cells(&r), ["迁移 \"引号\"😀", "换了一句，结尾是中文"]);
    // 另一个进程打开：名字在；`preview` 没有了的照日志补。
    let meta = r.dir.join("data/sessions").join(&id).join("meta.json");
    std::fs::write(&meta, r.stored(&id).replace("换了一句，结尾是中文", "")).unwrap();
    let other = r.other();
    drop(core::mem::replace(&mut r.core, other));
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!((r.core.title(s), r.core.name(s)), ("迁移 \"引号\"😀", Some("迁移 \"引号\"😀")));
    // 不要名字了：又是第一句话。
    assert!(r.core.rename(s, ""));
    done(&mut r).unwrap();
    assert_eq!((r.core.title(s), r.core.name(s), cells(&r)), ("换了一句，结尾是中文", None, ["".to_owned(), "换了一句，结尾是中文".into()]));

    // 排在后面的整份重写不会被它盖掉：写盘停着的时候连着改两次、撤回一句。
    say(&mut r, s, "要撤回的");
    let stuck = disk::tests::stall();
    r.core.rename(s, "甲");
    r.core.undo(s, &mut r.lp).unwrap();
    r.core.rename(s, "乙😀");
    r.core.redo(s, &mut r.lp);
    drop(stuck);
    r.seen.clear();
    r.pump(ended);
    disk::wait();
    while r.core.kept().is_some() {}
    assert_eq!(cells(&r), ["乙😀", "换了一句，结尾是中文"]);

    // 写不成：报出来，名字换回原来的；能写了，这一回合结束时写进去的也是它。
    std::fs::remove_file(&meta).unwrap();
    std::fs::create_dir(&meta).unwrap();
    r.core.rename(s, "丙");
    assert!(done(&mut r).is_err());
    assert_eq!(r.core.title(s), "乙😀");
    std::fs::remove_dir(&meta).unwrap();
    say(&mut r, s, "最后一句");
    assert_eq!(cells(&r)[0], "乙😀");
}

/// 不留在硬盘上的会话也能起名字，什么都不写。
#[test]
fn a_session_that_is_not_saved_can_be_named_too() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("m-name-gone", &fake, false);
    r.core.conf.ephemeral = true;
    let s = r.new_session();
    r.core.prompt(s, "一句", &mut r.lp);
    r.pump(ended);
    assert!(!r.core.rename(s, "名字😀") && !r.core.keeping());
    assert_eq!((r.core.title(s), r.dir.join("data").exists()), ("名字😀", false));
}

/// 等 `core` 读好这一段。
fn pack(id: &str) -> [u8; 16] {
    fmt::pack(id).unwrap()
}

fn turned(core: &Core, what: Ask) -> Page {
    let (a, t0) = (core.turn_to(what), fmt::mono_ms());
    loop {
        if let Some(page) = core.page(&a) {
            return page;
        }
        assert!(fmt::mono_ms() - t0 < 60_000, "读不完");
        std::thread::yield_now();
    }
}

/// 全部过一遍，标题里有 `word` 的：最后交来的那一段，和前后找到的标题。
fn passed(core: &Core, word: &str) -> (Page, Vec<String>) {
    let a = core.turn_to(Ask::All(crate::core::Fits(|m, w| m.title.contains(w), word.into())));
    let (mut found, t0) = (Vec::new(), fmt::mono_ms());
    loop {
        if let Some(p) = core.page(&a) {
            found.extend(p.metas.iter().map(|m| m.title.clone()));
            if p.last {
                found.sort();
                return (p, found);
            }
        }
        assert!(fmt::mono_ms() - t0 < 60_000, "读不完");
        std::thread::yield_now();
    }
}

/// 会话纵览一段一段读：先后照记着的，只读要看的那几个，会话再多，读的次数也一样；没有了的、没有标题的、子代理的去掉，后面的补上来。不知道编号的，全部过一遍才有。
#[test]
fn only_the_sessions_on_the_page_are_read() {
    let dir = fsx::test_dir("m-page");
    let root = dir.join("data/sessions");
    let id = |n: usize| format!("019b3bbc-fd40-7000-8000-{n:012}");
    let make = |n: usize, rest: &str| {
        std::fs::create_dir_all(root.join(id(n))).unwrap();
        std::fs::write(root.join(id(n)).join("log.jsonl"), "{\"k\":\"note\"}\n").unwrap();
        std::fs::write(root.join(id(n)).join("meta.json"), format!("{{\"cwd\":\"/\",\"updated\":{},\"preview\":\"第 {n} 个😀\"{rest}}}", 1_000_000 - n)).unwrap();
    };
    let core = Core::with(Conf { data: dir.join("data"), ..Conf::default() });
    assert!(matches!(turned(&core, Ask::Near(id(0), 5)), Page { ids, beyond: 0, metas, .. } if ids.is_empty() && metas.is_empty()), "一个会话都没有");
    let names = |p: &Page| p.metas.iter().map(|m| m.title.replace("第 ", "").replace(" 个😀", "").parse().unwrap()).collect::<Vec<usize>>();
    let order = |p: &Page| p.ids.iter().map(|id| fmt::unpack(id)[24..].parse().unwrap()).collect::<Vec<usize>>();
    let mut cost = Vec::new();
    for (from, upto) in [(0, 60), (60, 500), (500, 5000)] {
        (from..upto).for_each(|n| make(n, ""));
        std::fs::remove_file(dir.join("data/recent")).ok();
        // 没有记着先后的：全部读一遍，记下来。
        let p = turned(&core, Ask::Near(String::new(), 2));
        assert_eq!((order(&p).len(), order(&p).is_sorted(), names(&p), p.beyond), (upto, true, vec![0, 1, 2, 3], 0));
        // 以后只读要的那几个。
        let was = super::undo::reads();
        let p = Asked::at_once(root.clone(), Ask::Near(id(0), 20));
        cost.push(super::undo::reads() - was);
        let known = upto.min(500);
        assert_eq!((order(&p), names(&p), p.beyond), ((0..known).collect(), (0..40).collect(), upto - known));
    }
    assert!(cost[0] < 200 && cost.iter().all(|n| n.abs_diff(cost[0]) < 8), "{cost:?}");
    // 会话列表：选中的在哪里，读它前后的几个。五千个里只读三十个，别的几个知道有几个。
    let was = super::undo::reads();
    let p = Asked::at_once(root.clone(), Ask::Near(id(300), 10));
    let near = super::undo::reads() - was;
    assert_eq!((order(&p).len(), names(&p), p.beyond), (500, (290..320).collect(), 4500));
    assert!(near < 150, "{near}");
    // 当前的那一个不在里面（新开的），从头起。
    assert_eq!(names(&turned(&core, Ask::Near("没有这一个".into(), 10))), (0..20).collect::<Vec<_>>());
    // 头几个里有不在了的、没有标题的、子代理的、读不懂又没有日志的。
    std::fs::remove_dir_all(root.join(id(0))).unwrap();
    std::fs::write(root.join(id(2)).join("meta.json"), "{\"cwd\":\"/\"}").unwrap();
    make(3, ",\"parent\":\"x\"");
    std::fs::write(root.join(id(5)).join("meta.json"), "写坏了😀").unwrap();
    std::fs::remove_file(root.join(id(5)).join("log.jsonl")).unwrap();
    let p = turned(&core, Ask::Near(String::new(), 2));
    assert_eq!((names(&p), &order(&p)[..5], order(&p).len()), (vec![1, 4, 6, 7], &[1, 4, 6, 7, 8][..], 496));
    // 翻到哪里读到哪里，先后不变，不在了的没有。
    assert_eq!(names(&turned(&core, Ask::These([499, 3, 100, 0].map(|n| pack(&id(n))).into()))), [499, 100]);
    let (all, _) = passed(&core, "搜不到");
    assert_eq!(order(&all), [1, 4].into_iter().chain(6..5000).collect::<Vec<_>>());
    // 目录读不了的，一个都没有，记着的先后还在。
    let was = std::fs::read_to_string(dir.join("data/recent")).unwrap();
    std::fs::rename(&root, dir.join("data/搬走了")).unwrap();
    let p = turned(&core, Ask::Near(String::new(), 2));
    assert!(p.ids.is_empty() && p.metas.is_empty());
    assert!(passed(&core, "第").0.ids.is_empty());
    assert_eq!(std::fs::read_to_string(dir.join("data/recent")).unwrap(), was);
}

/// 一段里开着的几个照内存里的，不管盘上写到哪里：标题、用掉多少、在不在做事、等着什么。这个窗口里开着、没有记下来的排在末尾，没有说过话的不算。
#[test]
fn an_open_session_on_the_page_is_told_as_it_is_now() {
    let fake = serve(|req, _| match last_message(&body_of(req)) {
        (role, said) if role == "user" && said.contains("等一会儿") => Canned::whole(call_reply(&[("w1", "schedule_wakeup", r#"{"delay_seconds":99999,"prompt":"看看好了没有😀\n第二行","reason":"编译还要一阵😀\n别的"}"#)])),
        (role, said) if role == "user" && said.contains("改一下") => Canned::whole(call_reply(&[("w1", "schedule_wakeup", r#"{"delay_seconds":99999}"#)])),
        (_, said) if said.contains("别停") => stalled(&[HALF_TEXT]),
        _ => Canned::whole(text_reply("好😀")),
    });
    let mut r = rig("m-now", &fake, false);
    let [a, b] = ["等一会儿😀", "别停"].map(|said| {
        let s = r.new_session();
        r.core.prompt(s, said, &mut r.lp);
        r.spin(|core, _| if said == "别停" { core.pending_len(s, true) > 0 } else { !core.busy(s) });
        // 同一毫秒里的分不出先后。
        std::thread::sleep(std::time::Duration::from_millis(2));
        s
    });
    r.new_session();
    let p = turned(&r.core, Ask::Near(String::new(), 5));
    let told: Vec<_> = p.metas.iter().map(|m| (&*m.title, m.live, m.wakes, m.paid == r.core.paid(if m.id == r.core.id(a) { a } else { b })[0])).collect();
    assert_eq!(told, [("别停", Live::Busy, false, true), ("等一会儿😀", Live::Idle, true, true)]);
    assert!(p.metas[1].paid.tokens > 0 && p.ids.len() == 2);
    assert_eq!(turned(&r.core, Ask::Near(String::new(), 1)).ids.len(), 2, "没有说过话的不算在里面");
    // 别的窗口看到的是盘上的。
    assert_eq!(turned(&r.other(), Ask::These(p.ids.clone())).metas.iter().map(|m| m.live).collect::<Vec<_>>(), [Live::BusyElsewhere, Live::Elsewhere]);
    std::fs::write(r.dir.join("data/recent"), format!("-\n{}\n", r.core.id(a))).unwrap();
    assert_eq!(turned(&r.core, Ask::Near(String::new(), 5)).ids, [a, b].map(|s| pack(r.core.id(s))));
    // 等着什么：模型说的，只要头一行；改了时刻没有再说的，照到时候要办的那句话；没有约的没有。
    let at = r.core.standing(a).1.unwrap();
    assert_eq!((r.core.waking(a), r.core.waking(b)), (Some((at, "编译还要一阵😀".into())), None));
    r.talk(a, "改一下");
    assert_eq!(r.core.waking(a).unwrap().1, "看看好了没有😀");
    r.core.repeat(a, "", &mut r.lp).unwrap();
    assert_eq!(r.core.waking(a).unwrap().1, "");
}

/// 会话自己在做什么：命令写它的说明，自己运行的写那条命令；在想、在写的各说各的；歇着的、只有后台命令在跑的没有。
#[test]
fn an_open_session_tells_what_it_is_doing() {
    use super::crew::Doing;
    let fake = serve(|req, _| match last_message(&body_of(req)) {
        (role, said) if role == "user" && said.contains("跑一条") => Canned::whole(call_reply(&[("c1", "shell", r#"{"description":"等一个文件😀","command":"while [ ! -e go ]; do sleep 0.01; done"}"#)])),
        (role, said) if role == "user" && said.contains("放到后台") => Canned::whole(call_reply(&[("c1", "shell", &super::jobs::bg("sleep 60"))])),
        (_, said) if said.contains("写一半") => stalled(&[HALF_TEXT]),
        (_, said) if said.contains("想一想") => Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true },
        _ => Canned::whole(text_reply("好😀")),
    });
    let mut r = rig("m-doing", &fake, false);
    let [run, back, half, think, own] = ["跑一条", "放到后台", "写一半", "想一想", "好"].map(|said| {
        let s = r.new_session();
        assert_eq!(r.core.acting(s), None);
        r.core.prompt(s, said, &mut r.lp);
        assert!(r.core.acting(s).is_some());
        s
    });
    r.core.say(own, Said { text: "sleep 60 # 自己的😀".into(), bang: true, ..Said::default() }, &mut r.lp);
    r.spin(|core, _| core.acting(run).is_some_and(|a| a.0 == Doing::Calling && !a.2.is_empty()) && core.acting(own).is_some_and(|a| !a.2.is_empty()) && core.acting(half).unwrap().0 == Doing::Replying && !core.busy(back));
    let all = [run, back, half, think, own].map(|s| r.core.acting(s));
    assert_eq!(all, [Some((Doing::Calling, "shell", "等一个文件😀")), None, Some((Doing::Replying, "", "")), Some((Doing::Thinking, "", "")), Some((Doing::Calling, "shell", "sleep 60 # 自己的😀"))]);
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.spin(|core, _| core.acting(run).is_none());
}

/// 目录 `dir` 里的会话：日志、`meta.json` 的时刻是 `log`、`meta` 毫秒。
fn aged(dir: &std::path::Path, text: &str, updated: u64, [log, meta]: [u64; 2]) {
    std::fs::create_dir_all(dir).unwrap();
    let title = dir.file_name().unwrap().to_str().unwrap();
    for (name, text, at) in [("log.jsonl", text.to_owned(), log), ("meta.json", format!("{{\"cwd\":\"/\",\"updated\":{updated},\"preview\":\"{title}😀\"}}"), meta)] {
        std::fs::write(dir.join(name), text).unwrap();
        std::fs::File::options().write(true).open(dir.join(name)).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(at)).unwrap();
    }
}

/// 一轮还没有写结束、`meta.json` 又是以前的（说了一句、答到一半被杀了），照日志最后改动的时刻排；别的都照写着的，日志比它新也不看：改过设置、拷贝过一次的
/// 也会新。
#[test]
fn a_turn_that_was_cut_off_counts_from_the_last_write_of_its_log() {
    let root = fsx::test_dir("m-cut").join("data/sessions");
    let id = |n: usize| format!("019b3bbc-fd40-7000-8000-{n:012}");
    let turn = "{\"k\":\"user\",\"text\":\"问😀\"}\n{\"k\":\"assistant\",\"text\":\"答\"}\n{\"k\":\"end\",\"reason\":\"completed\"}\n";
    let (user, long) = ("{\"k\":\"user\",\"text\":\"又问，结尾是中文\"}\n", format!("{{\"k\":\"assistant\",\"text\":\"{}\"}}\n", "长".repeat(3000)));
    let set = "{\"k\":\"model\",\"model\":\"甲/乙\"}\n";
    let cases = [
        ("", false), (turn, false), (&[turn, set, set].concat(), false), (&[&*long, turn].concat(), false), (&[turn, &*set.repeat(500)].concat(), true),
        (user, true), (&[turn, user].concat(), true), (&[turn, user, set].concat(), true), (&[turn, user, &long].concat(), true),
        (&[turn, user, "{\"k\":\"tool\",\"text\":\"出\"}\n"].concat(), true), (&[turn, "{\"k\":\"user\",\"te"].concat(), true), (&[turn, &long[..5002]].concat(), true), (set, false),
    ];
    for (n, (text, cut)) in cases.into_iter().enumerate() {
        for (when, want) in [([9000, 5000], if cut { 9000 } else { 7 }), ([5000, 9000], 7), ([5000, 5000], 7)] {
            aged(&root.join(id(n)), text, 7, when);
            assert_eq!(crate::core::meta::read(&root.join(id(n)), true).unwrap().0.updated, want, "第 {n} 种，{when:?}");
        }
    }
}

/// 甲、乙各说一句，切回甲再说一句，答到一半被杀：记着的先后是对的，列一遍不改错。
#[test]
fn a_right_order_is_not_put_wrong_by_a_turn_that_was_cut_off() {
    let fake = serve(|req, _| if last_message(&body_of(req)).1.contains("一半") { stalled(&[HALF_TEXT]) } else { Canned::whole(text_reply("好😀")) });
    let mut r = rig("m-order", &fake, false);
    let [a, b] = ["甲", "乙😀"].map(|said| {
        let s = r.new_session();
        r.talk(s, said);
        std::thread::sleep(std::time::Duration::from_millis(20));
        s
    });
    let ids = [a, b].map(|s| r.core.id(s).to_owned());
    r.core.prompt(a, "答到一半", &mut r.lp);
    r.spin(|core, _| core.pending_len(a, true) > 0);
    r.restart();
    let order = |r: &Rig| listed(&mut r.other()).into_iter().map(|m| m.id).collect::<Vec<_>>();
    let was = noted(&r);
    assert_eq!((was.as_str(), order(&r)), (&*format!("-\n{}\n{}\n+\n", ids[0], ids[1]), ids.to_vec()));
    assert_eq!(noted(&r), format!("-\n{}\n{}\n", ids[0], ids[1]));
    assert_eq!(crate::core::meta::last(&r.dir.join("data/sessions")).as_ref(), Some(&ids[0]));
}

/// 答到一半被杀的，打开时补上一句「断了」：再打开、什么都不说就走，它还排在断掉的那时候。平常的打开一个字节都不写；子代理的不排先后，也不写。
#[test]
fn a_turn_that_was_cut_off_stays_first_after_it_is_only_looked_at() {
    let fake = serve(|req, _| if last_message(&body_of(req)).1.contains("一半") { stalled(&[HALF_TEXT]) } else { Canned::whole(text_reply("好😀")) });
    let mut r = rig("m-reopened", &fake, false);
    let nap = || std::thread::sleep(std::time::Duration::from_millis(20));
    let [a, b] = ["甲", "乙😀"].map(|said| {
        let s = r.new_session();
        r.talk(s, said);
        nap();
        s
    });
    let ids = [a, b].map(|s| r.core.id(s).to_owned());
    r.core.prompt(a, "答到一半", &mut r.lp);
    r.spin(|core, _| core.pending_len(a, true) > 0);
    // 先后由写盘的线程记，盘忙的时候晚一点。
    disk::wait();
    r.restart();
    let root = r.dir.join("data/sessions");
    let file = |id: &str, name: &str| root.join(id).join(name);
    let order = |r: &Rig| listed(&mut r.other()).into_iter().map(|m| (m.id, m.updated)).collect::<Vec<_>>();
    let was = order(&r);
    assert_eq!(was.iter().map(|x| &x.0).collect::<Vec<_>>(), ids.iter().collect::<Vec<_>>());
    // 头一遍补，后两遍是平常的打开。
    let mut stamp = None;
    for k in 0..3 {
        nap();
        let s = r.core.load_session(&ids[0], &mut r.lp).unwrap();
        r.spin(|core, _| !core.loading(s));
        disk::wait();
        assert_eq!(order(&r), was, "{k} 开着");
        r.core.halt(s, &mut r.lp);
        r.restart();
        assert_eq!(order(&r), was, "{k} 走了");
        assert_eq!((noted(&r), crate::core::meta::last(&root)), (format!("-\n{}\n{}\n", ids[0], ids[1]), Some(ids[0].clone())), "{k}");
        let now = ["meta.json", "log.jsonl"].map(|name| fsx::stat(&file(&ids[0], name)).ok());
        assert!(k == 0 || stamp.replace(now) == Some(now), "{k}");
        stamp = Some(now);
    }
    // 子代理的，也断在一半。
    let kid = "019b3bbc-fd40-7000-8000-000000000009";
    aged(&root.join(kid), "{\"k\":\"user\",\"text\":\"交代的😀\"}\n", 5, [1, 2]);
    std::fs::write(file(kid, "meta.json"), "{\"cwd\":\"/\",\"updated\":6,\"preview\":\"子代理😀\",\"parent\":\"x\"}").unwrap();
    let was = r.stored(kid);
    let s = r.core.load_session(kid, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(s));
    disk::wait();
    assert!(std::fs::read_to_string(file(kid, "log.jsonl")).unwrap().contains("aborted"));
    assert_eq!(r.stored(kid), was);
}

/// 改正先后时，正忙的照「还在的」数第几个：前面删掉的不占位置。
#[test]
fn a_busy_session_keeps_its_place_among_those_that_are_still_there() {
    let fake = serve(|req, _| if last_message(&body_of(req)).1.contains("忙") { stalled(&[HALF_TEXT]) } else { Canned::whole(text_reply("好😀")) });
    let mut r = rig("m-places", &fake, false);
    let ids = ["a", "忙B", "c", "忙D", "e", "忙F"].map(|said| {
        let s = r.new_session();
        r.core.prompt(s, said, &mut r.lp);
        r.spin(|core, _| if said.contains("忙") { core.pending_len(s, true) > 0 } else { !core.busy(s) });
        disk::wait();
        std::thread::sleep(std::time::Duration::from_millis(20));
        (&said[said.len() - 1..], r.core.id(s).to_owned())
    });
    // 不认识的几个是已经删掉的。
    let id = |k: &str| ids.iter().find(|x| x.0 == k).map_or_else(|| format!("019b3bbc-fd40-7000-8000-{:012}", k.as_bytes()[0]), |x| x.1.clone());
    let file = r.dir.join("data/recent");
    let mut other = r.other();
    for (was, want) in [("X Y Z B a c D e F", "B e c D a F"), ("a B c D e F", "e B c D a F"), ("B X D Y F Z a c e", "B D F e c a"), ("e c a X Y Z F D B", "e c a F D B"), ("X Y Z", "F e D c B a"), ("a X B c D Y F e", "e B c D F a")] {
        std::fs::write(&file, format!("-\n{}", was.split(' ').map(|k| id(k) + "\n").collect::<String>())).unwrap();
        for _ in 0..2 {
            listed(&mut other);
            assert_eq!(noted(&r), format!("-\n{}", want.split(' ').map(|k| id(k) + "\n").collect::<String>()), "{was}");
        }
    }
}

/// 别的窗口里正做着一轮的，原来记在第几个还放在第几个，别的照样改正；只有后台命令在跑的和闲着的一样。没有记着先后的头一遍就写下来，不会每次都全部读一遍。
/// 自己窗口里正在做的，照说话的时刻。
#[test]
fn one_busy_window_does_not_keep_the_order_wrong() {
    let fake = serve(|req, _| match last_message(&body_of(req)) {
        (_, said) if said.contains("一半") => stalled(&[HALF_TEXT]),
        (role, said) if role == "user" && said.contains("放到后台") => Canned::whole(call_reply(&[("c1", "shell", &super::jobs::bg("sleep 60"))])),
        _ => Canned::whole(text_reply("好😀")),
    });
    let mut r = rig("m-held", &fake, false);
    let ids = ["答到一半", "放到后台", "丙", "丁😀"].map(|said| {
        let s = r.new_session();
        r.core.prompt(s, said, &mut r.lp);
        r.spin(|core, _| if said == "答到一半" { core.pending_len(s, true) > 0 } else { !core.busy(s) });
        disk::wait();
        std::thread::sleep(std::time::Duration::from_millis(20));
        r.core.id(s).to_owned()
    });
    let [busy, job, c, d] = &ids;
    let file = r.dir.join("data/recent");
    let write = |ids: &[&String]| std::fs::write(&file, format!("-\n{}+\n", ids.iter().map(|x| format!("{x}\n")).collect::<String>())).unwrap();
    let mut other = r.other();
    write(&[c, busy, job, d]);
    let live = |found: &[Meta], id: &String| found.iter().find(|m| m.id == *id).unwrap().live;
    let found = listed(&mut other);
    assert_eq!((live(&found, busy), live(&found, job)), (Live::BusyElsewhere, Live::BusyElsewhere));
    assert_eq!(noted(&r), format!("-\n{d}\n{busy}\n{c}\n{job}\n"));
    // 读一段的那一种也一样；交回的先后和写下的是同一个。
    write(&[c, busy, job, d]);
    let p = turned(&other, Ask::Near(String::new(), 1));
    assert_eq!((noted(&r), p.ids), (format!("-\n{d}\n{busy}\n{c}\n{job}\n"), [d, busy, c, job].map(|id| pack(id)).into()));
    // 没有记着的：头一遍就写下来，下一遍不用再写。
    std::fs::remove_file(&file).unwrap();
    listed(&mut other);
    let now = noted(&r);
    assert!(now.lines().count() == 5 && ids.iter().all(|x| now.contains(&**x)), "{now}");
    let was = fsx::stat(&file).unwrap();
    listed(&mut other);
    assert!(fsx::stat(&file).unwrap() == was);
    // 自己窗口里的：日志后来又写过，先后照说话的时刻，内存里的。
    let log = r.dir.join("data/sessions").join(busy).join("log.jsonl");
    std::fs::File::options().append(true).open(&log).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
    write(&[c, busy, job, d]);
    listed(&mut r.core);
    assert_eq!(noted(&r), format!("-\n{d}\n{c}\n{job}\n{busy}\n"));
}

/// 头一段里的和 `/sessions` 列的是同样的几个，说得也一样：还在读日志的是空闲，日志写不进去的、单独打开的旧的子代理会话也在。
#[test]
fn a_page_and_the_list_agree() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("m-agree", &fake, false);
    let root = r.dir.join("data/sessions");
    let id = |n: usize| format!("019b3bbc-fd40-7000-8000-{n:012}");
    // 大得一次读不完的，上次退出时停在一半。
    aged(&root.join(id(1)), &(String::from_utf8(big_log(4)).unwrap() + "{\"k\":\"end\",\"reason\":\"restarted\"}\n"), 5, [1, 2]);
    let size = std::fs::metadata(root.join(id(1)).join("log.jsonl")).unwrap().len();
    std::fs::write(root.join(id(1)).join("meta.json"), format!("{{\"cwd\":\"/\",\"updated\":5,\"preview\":\"大的😀\",\"halted\":{size},\"spent\":{{\"rows\":999999,\"tokens\":777}}}}")).unwrap();
    aged(&root.join(id(2)), "{\"k\":\"user\",\"text\":\"旧的子代理\"}\n{\"k\":\"end\"}\n", 6, [1, 2]);
    std::fs::write(root.join(id(2)).join("meta.json"), "{\"cwd\":\"/\",\"updated\":6,\"preview\":\"旧的子代理😀\",\"parent\":\"x\"}").unwrap();
    let s = r.new_session();
    r.talk(s, "平常的");
    let sub = r.core.load_session(&id(2), &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(sub));
    // 同一毫秒里的分不出先后。
    std::thread::sleep(std::time::Duration::from_millis(2));
    let bad = r.new_session();
    std::fs::write(root.join(r.core.id(bad)), "占着").unwrap();
    r.talk(bad, "写不进去😀");
    assert!(r.core.ended_badly(bad) && !r.core.ended_badly(s));
    let big = r.core.load_session(&id(1), &mut r.lp).unwrap();
    assert!(r.core.loading(big));
    let rows = |all: Vec<Meta>| -> Vec<_> { all.into_iter().map(|m| (m.updated, m.id, m.title, m.live, m.paid.tokens)).collect() };
    let (page, list) = (turned(&r.core, Ask::Near(String::new(), 20)), listed(&mut r.core));
    assert!(r.core.loading(big));
    assert_eq!(page.ids, page.metas.iter().map(|m| pack(&m.id)).collect::<Vec<_>>());
    let (mut page, mut list) = (rows(page.metas), rows(list));
    page.sort_by(|a, b| a.1.cmp(&b.1));
    list.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(page, list);
    assert!(page.len() == 4 && page.iter().all(|x| x.3 == Live::Idle) && page.iter().any(|x| (&x.1, x.4) == (&id(1), 777)), "{page:?}");
    // 会话列表也是：写不进硬盘的、还没有扫完的都在，从哪里读起都一样。
    for at in [r.core.id(s).to_owned(), r.core.id(bad).to_owned(), String::new()] {
        let near = turned(&r.core, Ask::Near(at, 2));
        let mut ids = near.ids.clone();
        assert_eq!(ids[0], pack(r.core.id(bad)), "它最近，读的那一段从哪里起都排在最前");
        ids.sort();
        let mut want: Vec<_> = page.iter().map(|x| pack(&x.1)).collect();
        want.sort();
        assert_eq!(ids, want);
    }
    // 翻远了又翻回来，再要它们：说得和头一段里的一样。
    let again = rows(turned(&r.core, Ask::These(page.iter().map(|x| pack(&x.1)).collect())).metas);
    assert!(again.len() == 4 && again.iter().all(|x| page.contains(x)), "{again:?}");
    // 没有单独打开的子代理会话，照编号要也没有，不会因此列进来；没有要的也不多给。
    let other = r.other();
    assert_eq!(turned(&other, Ask::These([1, 2].map(|n| pack(&id(n))).into())).metas.iter().map(|m| &*m.title).collect::<Vec<_>>(), ["大的😀"]);
    assert_eq!(turned(&r.core, Ask::These(vec![pack(&id(1))])).metas.len(), 1);
    for p in [turned(&other, Ask::Near(id(2), 9)), passed(&other, "子代理").0] {
        assert!(!p.ids.contains(&pack(&id(2))) && p.metas.iter().all(|m| m.id != id(2)));
    }
    // 做完了、结束的那一行没有写进去的，也是出了错。
    disk::tests::only_read(&r.core.sessions[s.0 as usize].log.out(), &root.join(&r.core.sessions[s.0 as usize].id).join("log.jsonl"), true);
    r.core.sessions[s.0 as usize].log.append(&mut log::Pen::default(), &mut meter(), &mut |o| log::whole(o, "{\"k\":\"note\"")).unwrap();
    disk::wait();
    assert!(r.core.ended_badly(s));
}

/// 记着的先后写坏了、没有了、写到一半、多了几个、重复了几个：会话列表列出来的还是那些会话，一个不多、一个不少，也不重。少了几个又没有写明的，
/// 全部过一遍以后才有。
#[test]
fn a_list_that_was_noted_wrong_still_opens_right() {
    let dir = fsx::test_dir("m-wrong");
    let (root, file) = (dir.join("data/sessions"), dir.join("data/recent"));
    let id = |n: usize| format!("019b3bbc-fd40-7000-8000-{n:012}");
    for n in 0..12 {
        std::fs::create_dir_all(root.join(id(n))).unwrap();
        std::fs::write(root.join(id(n)).join("log.jsonl"), "{\"k\":\"user\",\"text\":\"一句😀\"}\n").unwrap();
        std::fs::write(root.join(id(n)).join("meta.json"), format!("{{\"cwd\":\"/\",\"updated\":{},\"preview\":\"第 {n} 个😀\"}}", 1_000_000 - n)).unwrap();
    }
    let lines = |of: &[usize]| of.iter().map(|&n| id(n) + "\n").collect::<String>();
    let whole: Vec<usize> = (0..12).collect();
    let good = format!("-\n{}", lines(&whole));
    let order = |p: &Page| p.ids.iter().map(|id| fmt::unpack(id)[24..].parse().unwrap()).collect::<Vec<usize>>();
    let core = Core::with(Conf { data: dir.join("data"), ..Conf::default() });
    let cases = [
        ("没有", None),
        ("空的", Some(String::new())),
        ("不像话", Some("看着😀\n+\n9\n".into())),
        ("以前的版本", Some(format!("-\n{}+\n", lines(&[0, 1, 2])))),
        ("写到一半", Some(format!("-\n{}{}", lines(&whole), &id(5)[..20]))),
        ("多了没有的", Some(format!("-\n{}{}{}", lines(&[0, 1, 77]), lines(&whole[2..]), lines(&[88])))),
        ("重复", Some(format!("-\n{}{}{}", lines(&[0, 1, 0]), lines(&whole[2..]), lines(&[3])))),
    ];
    for (why, text) in cases {
        match text {
            Some(text) => std::fs::write(&file, text).unwrap(),
            None => _ = std::fs::remove_file(&file),
        }
        let p = turned(&core, Ask::Near(id(4), 10));
        assert_eq!((order(&p), p.beyond, p.metas.len()), (whole.clone(), 0, 12), "{why}");
    }
    // 少了几个，写着没有别的了：照它；全部过一遍以后改正。
    std::fs::write(&file, format!("-\n{}", lines(&[0, 1, 2]))).unwrap();
    assert_eq!(order(&turned(&core, Ask::Near(id(1), 10))), [0, 1, 2]);
    let (last, found) = passed(&core, "第 1");
    assert_eq!((order(&last), found), (whole, vec!["第 1 个😀".to_string(), "第 10 个😀".into(), "第 11 个😀".into()]));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), good);
}

/// 列的那一刻读不了的（没有权限、盘出错）不当成没有了：没有记着先后的头一遍不照它写，记着的不去掉，好了以后几处都列得出来。子代理的、没有标题的、
/// 不是会话的，不算读不了。
#[test]
fn what_cannot_be_read_for_a_moment_is_not_forgotten() {
    let dir = fsx::test_dir("m-moment");
    let (root, file) = (dir.join("data/sessions"), dir.join("data/recent"));
    let id = |n: usize| format!("019b3bbc-fd40-7000-8000-{n:012}");
    (0..8).for_each(|n| aged(&root.join(id(n)), "{\"k\":\"user\",\"text\":\"一句😀\"}\n", 100 - n as u64, [1, 1]));
    std::fs::write(root.join(id(6)).join("meta.json"), "{\"cwd\":\"/\",\"updated\":9,\"preview\":\"派的\",\"parent\":\"x\"}").unwrap();
    aged(&root.join(id(7)), "{\"k\":\"note\"}\n", 5, [1, 1]);
    std::fs::write(root.join(id(7)).join("meta.json"), "{\"cwd\":\"/\"}").unwrap();
    std::fs::create_dir_all(root.join("别的")).unwrap();
    std::fs::write(root.join("一个文件"), "").unwrap();
    let mut core = Core::with(Conf { data: dir.join("data"), ..Conf::default() });
    let good = format!("-\n{}", (0..6).map(|n| id(n) + "\n").collect::<String>());
    let order = |p: Page| p.ids.iter().map(|id| fmt::unpack(id)[24..].parse().unwrap()).collect::<Vec<usize>>();
    let at = root.join(id(3));
    let ways: [(&str, &dyn Fn(&mut Core)); 4] = [
        ("ACP 的列表", &|core| assert_eq!(listed(core).iter().filter(|m| !m.title.is_empty()).count(), 5)),
        ("侧边栏", &|core| {
            let l = core.scan(8, false);
            while l.take().is_none() {
                std::thread::yield_now();
            }
        }),
        ("会话列表", &|core| assert_eq!(turned(core, Ask::Near(String::new(), 9)).metas.len(), 5)),
        ("搜索", &|core| assert_eq!(passed(core, "").1.len(), 5)),
    ];
    for (why, look) in ways {
        for noted in [false, true] {
            for whole in [false, true] {
                if noted { std::fs::write(&file, &good).unwrap() } else { std::fs::remove_file(&file).unwrap_or_default() }
                let what = |mode: &str| {
                    let of = if whole { vec![at.clone()] } else { vec![at.join("log.jsonl"), at.join("meta.json")] };
                    assert!(std::process::Command::new("chmod").arg(mode).args(of).status().unwrap().success());
                };
                what("0");
                look(&mut core);
                disk::wait();
                what("700");
                let now = std::fs::read_to_string(&file).unwrap_or_default();
                assert_eq!(now, if noted { &*good } else { "" }, "{why}，{noted}，{whole}");
                assert_eq!(order(turned(&core, Ask::Near(id(4), 1))), [0, 1, 2, 3, 4, 5], "{why}");
                // 都读得了的，头一遍就写下来。
                assert_eq!(std::fs::read_to_string(&file).unwrap(), good, "{why}");
            }
        }
    }
}

/// 排着要写的都写完了才列、才读一段：看到的是最后写下的。
#[test]
fn a_listing_waits_for_what_is_still_to_be_written() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("m-queue", &fake, false);
    let s = r.new_session();
    r.talk(s, "头一句😀");
    let stuck = disk::tests::stall();
    r.core.rename(s, "新名字😀");
    let (list, page) = (r.core.scan(8, false), r.core.turn_to(Ask::Near(String::new(), 8)));
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(list.take().is_none() && page.take().is_none());
    drop(stuck);
    let title = |mut take: Box<dyn FnMut() -> Option<String> + '_>| loop {
        if let Some(t) = take() {
            return t;
        }
        std::thread::yield_now();
    };
    let of = |all: Vec<Meta>| all.into_iter().next().unwrap().title;
    assert_eq!(title(Box::new(|| list.take().map(of))), "新名字😀");
    assert_eq!(title(Box::new(|| page.take().map(|p| of(p.metas)))), "新名字😀");
}

/// 删掉的会话不再占着最近用过的一个名额。
#[test]
fn a_deleted_session_leaves_the_latest_ones() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("m-forget", &fake, false);
    let ids = ["甲", "乙😀"].map(|said| {
        let s = r.new_session();
        r.talk(s, said);
        r.core.id(s).to_owned()
    });
    r.restart();
    // 原来那一个的日志在写盘的线程里才关上。
    disk::wait();
    assert!(!crate::core::meta::erase(&r.dir.join("data/sessions").join(&ids[1]), Vec::new()).unwrap());
    assert_eq!(noted(&r), format!("-\n{}\n+\n", ids[0]));
}

/// 这个线程到现在读了多少字节。
#[cfg(target_os = "linux")]
fn eaten() -> u64 {
    crate::base::peek::eaten().0
}

/// 开着的会话标题照内存里的写：刚说了头一句、`meta.json` 还没有写的，不去日志里找。还在读日志的照旧去找。
#[test]
fn a_title_that_memory_has_is_not_looked_for_in_the_log() {
    let dir = fsx::test_dir("m-titles").join("data/sessions");
    let id = "019b3bbc-fd40-7000-8000-000000000001";
    std::fs::create_dir_all(dir.join(id)).unwrap();
    std::fs::write(dir.join(id).join("log.jsonl"), "{\"k\":\"user\",\"text\":\"头一句😀\"}\n").unwrap();
    // 没有记着的全部列一遍；记着的只读它；最近的几个里轮不到它的，开着，也要。
    for (noted, most) in [("-\n+\n".to_owned(), 9), (format!("-\n{id}\n"), 9), (format!("-\n{id}\n"), 0)] {
        for (titled, want) in [(true, ""), (false, "头一句😀")] {
            std::fs::write(dir.with_file_name("recent"), &noted).unwrap();
            let l = Listing::later(dir.clone(), vec![(id.into(), 5, titled)], most, true);
            let found = loop {
                if let Some(found) = l.take() {
                    break found;
                }
                std::thread::yield_now();
            };
            assert_eq!(found.iter().map(|m| (&*m.id, &*m.title)).collect::<Vec<_>>(), [(id, want)], "{noted}");
        }
    }
}

/// 记着用掉多少的会话，再打开时接着加，不把以前的回答再读一遍：日志一块一块地扫，扫到头几块时记着的行数还比扫到的多。
#[cfg(target_os = "linux")]
#[test]
fn a_long_session_is_not_added_up_again_when_it_is_opened() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("m-again", &fake, false);
    let id = "019b3bbc-fd40-7000-8000-000000000000";
    let dir = r.dir.join("data/sessions").join(id);
    let turn = format!("{{\"k\":\"user\",\"text\":\"问😀\"}}\n{{\"k\":\"assistant\",\"text\":\"{}\",\"usage\":{{\"input\":10,\"output\":2}}}}\n{{\"k\":\"end\",\"reason\":\"completed\"}}\n", "答".repeat(300));
    aged(&dir, &turn.repeat(1500), 5, [1, 2]);
    let size = std::fs::metadata(dir.join("log.jsonl")).unwrap().len();
    assert!(size > 20 * (64 << 10));
    let open = |r: &mut Rig| {
        let was = eaten();
        let s = r.core.load_session(id, &mut r.lp).unwrap();
        r.spin(|core, _| !core.loading(s));
        (s, eaten() - was, r.core.paid(s)[0].clone())
    };
    let (s, first, paid) = open(&mut r);
    assert_eq!(paid.tokens, 1500 * 12);
    r.core.rename(s, "名字😀");
    disk::wait();
    assert_eq!(field(&r.stored(id), &["spent", "rows"]), "4500");
    r.restart();
    let (_, then, again) = open(&mut r);
    assert!(again == paid && first - then > size / 2, "头一次读了 {first}，记着以后 {then}，日志 {size}");
}

/// 别的窗口正在做的一轮是几时开始的。一轮里的输出再长、正好断在两段中间、还有半行没写完的，都找得到；没有的是 0。
#[test]
fn the_time_a_turn_began_is_found_from_the_end() {
    let path = fsx::test_dir("meta-spoke").join("log.jsonl");
    let user = |at: u64, text: &str| format!("{{\"k\":\"user\",\"text\":\"{text}\",\"at\":{at}}}\n");
    let tool = |n: usize| format!("{{\"k\":\"tool\",\"output\":\"\\n{{\\\"k\\\":\\\"user\\\",😀{}\",\"at\":9}}\n", "长".repeat(n));
    let spoke = |s: &str| {
        std::fs::write(&path, s).unwrap();
        crate::core::meta::spoke(&path)
    };
    assert_eq!([spoke(""), spoke(&tool(3)), spoke("{\"k\":\"user\",\"text\":\"没写完"), spoke(&user(7, "一句😀"))], [0, 0, 0, 7]);
    // 上一轮结束以后的头一句；做着的时候又插进去的不算。
    let over = || "{\"k\":\"end\",\"reason\":\"completed\",\"at\":7}\n".to_owned();
    assert_eq!(spoke(&[user(7, "一句"), over(), user(1766233800001, "后一句"), tool(1), user(1766233900002, "插一句"), tool(1), "{\"k\":\"assis".into()].concat()), 1766233800001);
    assert_eq!(spoke(&[user(7, "一句"), over(), user(8, &"很长的一句".repeat(20_000)), tool(50_000)].concat()), 8);
    assert_eq!([spoke(&[user(7, "头一句"), tool(9), user(8, "插一句")].concat()), spoke(&[user(7, "一句"), over()].concat())], [7, 0]);
    // 退出时停下了后台命令：回报写在结束的后面，又撤掉了。一轮中间撤掉的回答不算头。退出以后重新打开接着做的，从那时算起。
    let gone = "{\"k\":\"withdraw\",\"line\":3}\n".to_owned();
    assert_eq!(spoke(&[user(6, "一句"), over(), user(7, "后台命令停了"), gone.clone(), user(9, "三天以后")].concat()), 9);
    assert_eq!(spoke(&[over(), user(8, "一句"), tool(1), gone, tool(1)].concat()), 8);
    let again = "{\"k\":\"resume\",\"line\":3,\"at\":8}\n".to_owned();
    assert_eq!(spoke(&[user(7, "一句"), over(), again, tool(1), user(9, "插一句")].concat()), 8);
    // 那一行的开头挨着 64 kB 的边，一个字节一个字节地挪。
    for pad in 0..40 {
        let rest = (64 << 10) - 20 + pad;
        assert_eq!(spoke(&format!("{}{}{}{{\"k\":\"tool\",\"o\":\"{}\"}}\n", user(7, "一句"), over(), user(8, ""), "x".repeat(rest - 21))), 8, "{pad}");
    }
    // 太远的不找。
    assert_eq!(spoke(&[user(7, "一句"), tool(1_500_000)].concat()), 0);
    assert_eq!(crate::core::meta::spoke(&path.join("没有")), 0);
}

/// 旧版分段存的、没有权限读的，只写末尾几位也找得到：打不开的原因和写全了的一样，不说成会话不存在。
#[test]
fn a_session_that_cannot_be_opened_is_still_found_by_the_end_of_its_id() {
    let root = test_dir("meta-named-shut").join("sessions");
    let [old, shut] = ["0198c9a0-0000-7000-8000-00aabbccddee", "0198c9a0-0000-7000-8000-001122334455"];
    std::fs::create_dir_all(root.join(old)).unwrap();
    std::fs::write(root.join(old).join("000000000001.jsonl"), "").unwrap();
    // 自己指着自己的链接：谁来读都读不了，root 也一样。
    assert!(std::process::Command::new("ln").arg("-s").arg(root.join(shut)).arg(root.join(shut)).status().unwrap().success());
    for (to, id) in [("bbccddee", old), ("22334455", shut)] {
        assert_eq!(crate::core::meta::named(&root, to), [Some(id.to_owned()), None], "{to}");
    }
}

/// 人写的编号：末尾 8 位起就认，完整的也认；两个都是这样结尾的说得出有两个。日志没有了的、名字不是编号的不算。
#[test]
fn a_session_is_found_by_the_end_of_its_id() {
    let root = test_dir("meta-named").join("sessions");
    let [a, b, c, gone] = ["0198c9a0-0000-7000-8000-00aabbccddee", "0198c9a0-0000-7000-8000-0011bbccddee", "0198c9a0-0000-7000-8000-001122334455", "0198c9a0-0000-7000-8000-001166778899"];
    for id in [a, b, c, gone, "拷出来的-001122334455"] {
        std::fs::create_dir_all(root.join(id)).unwrap();
        if id != gone {
            std::fs::write(root.join(id).join("log.jsonl"), "").unwrap();
        }
    }
    let find = |to: &str| {
        let [one, two] = crate::core::meta::named(&root, to);
        (one.filter(|_| two.is_none()), two.is_some())
    };
    for (to, want) in [("22334455", Some(c)), ("001122334455", Some(c)), (c, Some(c)), ("00aabbccddee", Some(a)), ("2334455", None), ("66778899", None), ("99999999", None), ("0198c9a0", None), ("", None), ("..", None), ("../../sessions", None)] {
        assert_eq!(find(to), (want.map(str::to_owned), false), "{to}");
    }
    assert_eq!(find("bbccddee"), (None, true));
    assert_eq!(crate::core::meta::named(&root.join("没有"), "22334455"), [None, None]);
}

/// 改了名字没有写成：换回原来的，起过的名字、还没有起过名字的都是；会话接着说，不会把没有写成的名字带进文件。
#[test]
fn a_name_that_was_not_saved_goes_back() {
    let fake = serve(|_, _| Canned::whole(text_reply("好的😀")));
    let mut r = rig("m-name-back", &fake, false);
    let s = r.new_session();
    let say = |r: &mut Rig, s, text: &str| {
        r.seen.clear();
        r.core.prompt(s, text, &mut r.lp);
        r.pump(ended);
        disk::wait();
    };
    say(&mut r, s, "第一句😀");
    let id = r.core.id(s).to_owned();
    let block = r.dir.join("data/sessions").join(&id).join("meta.json.tmp");
    for (was, title) in [(None, "第一句😀"), (Some("原来的，结尾是中文"), "原来的，结尾是中文")] {
        if let Some(name) = was {
            assert!(r.core.rename(s, name));
            disk::wait();
            assert!(matches!(r.core.kept(), Some((_, Core::NAME, Some(Ok(()))))));
        }
        std::fs::create_dir(&block).unwrap();
        assert!(r.core.rename(s, "没有写成的"));
        assert_eq!(r.core.title(s), "没有写成的");
        disk::wait();
        assert!(matches!(r.core.kept(), Some((_, Core::NAME, Some(Err(_))))));
        assert_eq!((r.core.name(s), r.core.title(s)), (was, title));
        std::fs::remove_dir(&block).unwrap();
        say(&mut r, s, "又一句");
        assert_eq!(field(&r.stored(&id), &["title"]), was.unwrap_or_default());
    }
}
