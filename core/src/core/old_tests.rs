//! 旧版（2026.12 为止）留下的会话：读得对的照常打开，读不对的说出来，一个字节都不写、一个字都不发（`session_tests.rs` 的一个子模块）。
use super::*;

const ID: &str = "0199b3bc-fd40-7000-8000-000000000001";
pub const TAKEN: &str = "{\"k\":\"revert\",\"turn\":2,\"skip\":[[3,6]]}\n";
const GIVEN: &str = "{\"k\":\"unrevert\",\"turn\":2,\"skip\":[[3,6]]}\n";

/// 一轮：人说 `said`，答 `fill` 个字。
fn turn(said: &str, fill: usize) -> String {
    format!("{{\"k\":\"user\",\"text\":\"{said}\",\"at\":1}}\n{{\"k\":\"assistant\",\"text\":\"{}😀\",\"seen\":1,\"at\":2}}\n{{\"k\":\"end\",\"reason\":\"completed\",\"at\":2}}\n", "说".repeat(fill))
}

impl Rig {
    /// 盘上有一个编号是 [`ID`] 的会话，日志是 `log`。
    fn bygone(&mut self, log: &str) -> PathBuf {
        self.restart();
        let dir = self.dir.join("data/sessions").join(ID);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("log.jsonl"), log).unwrap();
        std::fs::write(dir.join("meta.json"), format!("{{\"id\":\"{ID}\",\"cwd\":{},\"updated\":2}}", quote(self.dir.join("work").to_str().unwrap()))).unwrap();
        dir
    }

    /// 打开它；大的扫到完。不行的交回为什么。
    fn try_open(&mut self) -> Result<SessionId, String> {
        let s = self.core.load_session(ID, &mut self.lp)?;
        self.seen.clear();
        self.spin(|core, seen| !core.loading(s) || seen.iter().any(|l| l.contains(" end ")));
        if self.core.loading(s) { Err(self.seen.pop().unwrap()) } else { Ok(s) }
    }
}

/// 目录里的每一个文件，和里面的字节。
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_file()).map(|p| (p.file_name().unwrap().to_string_lossy().into(), std::fs::read(&p).unwrap())).collect();
    all.sort();
    all
}

/// 撤回还没有转换过的：不管日志多大、怎么打开，都说同一句，什么都不写、不发。转换过的、恢复了的、行坏了的照常打开。
#[test]
fn a_session_with_undo_records_of_an_older_version_is_not_opened() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("o-undone", &fake, false);
    let two = |fill| [turn("留着的", fill), turn("撤回的", 1)].concat();
    // 大的在事件循环里才扫到末尾。
    for fill in [1, 60_000] {
        for tail in [TAKEN.to_owned(), TAKEN.trim_end().into(), [TAKEN, GIVEN, TAKEN].concat(), [TAKEN, TAKEN, GIVEN].concat(), [TAKEN, &turn("后来的，结尾是中文", 1)].concat(), [TAKEN, "{\"k\":\"user\",\"te"].concat()] {
            let dir = r.bygone(&(two(fill) + &tail));
            let was = files(&dir);
            let why = r.try_open().err().unwrap_or_default();
            assert!(why.contains(UNDONE), "{why} {tail}");
            // 别的程序改过，整份重读的也是。
            r.restart();
            assert_eq!(log::Log::open(&dir.join("log.jsonl"), &mut crate::testkit::Enc::meter(false)).err().map(|e| e.kind()), Some(std::io::ErrorKind::InvalidData));
            if fill > 1 {
                // 再打开、说话，还是这一句，话还给头。
                assert!(r.try_open().is_err_and(|e| e.contains(UNDONE)));
                let s = SessionId(0);
                r.seen.clear();
                r.core.prompt(s, "不该发出去😀", &mut r.lp);
                r.spin(|_, seen| seen.iter().any(|l| l.contains(" end ")));
                assert!(r.seen.pop().unwrap().contains(UNDONE));
                assert_eq!(r.core.take_back(s).flat(), "不该发出去😀");
            }
            assert!(r.core.load_last(&mut r.lp).is_err() || fill > 1);
            r.restart();
            let now: Vec<_> = files(&dir).into_iter().filter(|f| f.0 != "sock").collect();
            assert_eq!(now, was, "什么都没有写");
            assert_eq!(listed_titles(&mut r), ["留着的"], "列表里还在");
        }
        assert!(fake.bodies().is_empty());
    }
    let converted = TAKEN.replace("revert", "withdraw");
    for (fill, tail, gone) in [(1, "", false), (1, &*converted, true), (60_000, &converted, true), (1, &[TAKEN, GIVEN].concat(), false), (60_000, &[TAKEN, GIVEN].concat(), false), (1, &[TAKEN, GIVEN, &converted].concat(), true), (1, &[&TAKEN[..20], "\n"].concat(), false)] {
        r.bygone(&(two(fill) + tail));
        let s = r.try_open().unwrap();
        let n = r.core.log(s).entries().iter().filter(|e| e.kind == log::USER).count();
        assert_eq!(n, 2 - gone as usize, "{tail}");
    }
}

/// 2026.11 以前的会话：说出是旧的格式，不在它的目录里新开一个，列表、`-c` 里都没有它。真的没有的、日志在的照旧。
#[test]
fn a_session_in_segments_is_not_opened_and_not_mistaken_for_a_new_one() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("o-segments", &fake, false);
    let dir = r.bygone("");
    let work = r.dir.join("work");
    std::fs::remove_file(dir.join("log.jsonl")).unwrap();
    std::fs::remove_file(dir.join("meta.json")).unwrap();
    assert_eq!(r.core.load_session(ID, &mut r.lp).err(), Some(NO_SUCH));
    for name in ["000000000001.jsonl", "busy", "lock", "summary.json"] {
        std::fs::write(dir.join(name), turn("旧的，结尾是中文", 1)).unwrap();
    }
    let was = files(&dir);
    assert_eq!(r.core.load_session(ID, &mut r.lp).err(), Some(SEGMENTS));
    // shell 的提示符照编号接着说：没有的会新开一个。
    assert_eq!(r.core.rejoin((ID, ""), &work, &mut r.lp).err(), Some(SEGMENTS));
    assert_eq!(r.core.load_last(&mut r.lp).err(), Some(NO_LAST));
    assert!(listed_titles(&mut r).is_empty() && files(&dir) == was);
    // 转换过的，原来的几段还留着。
    std::fs::write(dir.join("log.jsonl"), turn("转换过的", 1)).unwrap();
    assert!(r.core.load_session(ID, &mut r.lp).is_ok());
}

/// 旧版的 `cut` 只有一个标记，字在这边补；`step_limit` 也说一句。字和旧版的一样，撤回这一轮时一起撤掉，三种接口的长度都对得上。
#[test]
fn a_reply_that_was_cut_off_and_a_turn_at_the_step_limit_are_told_the_way_the_old_version_did() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("o-cut", &fake, false);
    let row = |text: &str| format!("{{\"k\":\"assistant\",\"text\":\"{text}\",\"seen\":1,\"at\":2}}\n");
    let user = "{\"k\":\"user\",\"text\":\"问😀\",\"at\":1}\n";
    let end = "{\"k\":\"end\",\"reason\":\"completed\",\"at\":3}\n";
    let first = turn("更早的，结尾是中文", 1);
    for (rows, told) in [
        (format!("{}{{\"k\":\"cut\"}}\n{}{end}", row("前半"), row("后半")), prompt::REPLY_CUT),
        (format!("{}{{\"k\":\"cut\",\"why\":\"output_limit\"}}\n{}{end}", row("前半"), row("后半")), prompt::OUTPUT_LIMIT),
        (row("前半") + &end.replace("completed", "step_limit"), "<turn-ended reason=\"step_limit\">This turn stopped at the step limit.</turn-ended>\n"),
    ] {
        r.bygone(&[&first, user, &rows].concat());
        let s = r.try_open().unwrap();
        r.same_reopened(s);
        for e in r.core.log(s).entries().iter().filter(|e| e.kind == log::USER && e.n >= log::MARK) {
            assert_eq!(e.enc as usize, told.len(), "不带换行");
        }
        let n = fake.bodies().len();
        r.talk(s, "接着说");
        let body = fake.bodies()[n].clone();
        let at = 4;
        // `step_limit` 后面没有别的回答，和人接着说的在同一条里。
        let said = field(&body, &["messages", &at.to_string(), "content"]);
        let role = field(&body, &["messages", &at.to_string(), "role"]);
        assert!(role == "user" && said.starts_with(told), "{role} {said}");
        assert_eq!(body.matches(&*quote(told).trim_matches('"')).count(), 1, "{body}");
        assert_eq!(r.undo(s).as_deref(), Some("接着说"));
        assert_eq!(r.undo(s).as_deref(), Some("问😀"));
        r.talk(s, "换一句");
        let body = fake.bodies().pop().unwrap();
        assert!(!body.contains("前半") && !body.contains("-cut>") && !body.contains("-limit") && !body.contains("step_limit"), "{body}");
    }
}

/// `fork` 的子代理只有后半段对话，不打开，一个字节不写；别的子代理、预设里写着这几个字的照常。
#[test]
fn a_forked_subagent_of_an_older_version_is_not_opened() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("o-fork", &fake, false);
    let dir = r.bygone(&turn("子代理的话", 1));
    let meta = std::fs::read_to_string(dir.join("meta.json")).unwrap();
    for (more, open) in [(",\"fork\":5", false), (",\"fork\":0,\"以后的\":1", false), ("", true), (",\"title\":\",\\\"fork\\\":5\"", true)] {
        r.restart();
        let parent = ",\"parent\":\"0199b3bc-fd40-7000-8000-000000000009\",\"job\":\"j1\",\"depth\":1";
        std::fs::write(dir.join("meta.json"), [meta.strip_suffix('}').unwrap(), parent, more, "}"].concat()).unwrap();
        let was = files(&dir);
        let got = r.core.load_session(ID, &mut r.lp).err();
        assert_eq!(got, (!open).then_some(FORKED), "{more}");
        assert!(open || files(&dir) == was);
    }
}

/// 旧版还开着（锁着目录里的 `lock`）的：打不开，也删不掉，一个字节都不动；它关了以后照常。没有人锁着的 `lock` 不碍事，试过以后也不占着。
#[test]
fn a_session_still_open_in_an_older_version_is_open_elsewhere() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("o-lock", &fake, false);
    let dir = r.bygone(&turn("旧的，结尾是中文", 1));
    let lock = || std::fs::File::create(dir.join("lock")).unwrap();
    let mode = |m: &str| assert!(std::process::Command::new("chmod").arg(m).arg(dir.join("lock")).status().unwrap().success());
    let theirs = lock();
    fsx::lock(&theirs).unwrap();
    let was = files(&dir);
    // 照能写的打开：网络上的目录，只读打开的加不了锁。
    mode("200");
    assert_eq!(super::door::older(&dir).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    mode("600");
    for _ in 0..2 {
        assert_eq!(r.core.load_session(ID, &mut r.lp).err(), Some("the session is open in another window"));
        assert_eq!(r.core.load_last(&mut r.lp).err(), Some("the session is open in another window"));
    }
    assert_eq!(crate::core::meta::erase(&dir, Vec::new()).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(files(&dir), was);
    drop(theirs);
    // 不让写的不拦着。
    mode("400");
    assert!(super::door::older(&dir).is_ok());
    mode("600");
    // 别的测试正在起子进程的话，锁着的那个描述符在它那边还多开着一瞬间。
    let soon = |mut ok: Box<dyn FnMut() -> bool + '_>| (0..500).any(|_| ok() || (std::thread::sleep(std::time::Duration::from_millis(10)), false).1);
    assert!(soon(Box::new(|| r.try_open().is_ok())) && soon(Box::new(|| fsx::lock(&lock()).is_ok())));
    r.talk(SessionId(0), "接着说😀");
    // 这边开着以后，它又打开了：它不看这边的锁。
    let (held, theirs) = (vec![r.core.log(SessionId(0)).out()], lock());
    assert!(soon(Box::new(|| fsx::lock(&theirs).is_ok())));
    assert_eq!(crate::core::meta::erase(&dir, held).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    drop(theirs);
    r.restart();
    assert!(soon(Box::new(|| crate::core::meta::erase(&dir, Vec::new()).is_ok_and(|left| !left))) && !dir.exists());
}

fn listed_titles(r: &mut Rig) -> Vec<String> {
    super::meta::listed(&mut r.core).into_iter().map(|m| m.title).collect()
}
