//! 记忆什么时候交给模型（`session/memo.rs`），`session_tests.rs` 的一个子模块。两块长什么样在 `memory_tests.rs`。
use super::compact::{cached, first, keep_nothing};
use super::undo::body;
use super::*;
use crate::testkit::HOLD;

const INDEX: &str = "- [口味](taste.md) — 用中文回答😀";

impl Rig {
    /// 带着记忆的：目录里已经有一条。
    fn minded(name: &str, fake: &Fake) -> Rig {
        let mut r = rig(name, fake, false);
        r.core.conf.memory = Some(".testhost");
        r.note_down(INDEX);
        r
    }

    /// AI 自己改了目录。
    fn note_down(&self, index: &str) {
        std::fs::create_dir_all(self.dir.join("data/memory")).unwrap();
        std::fs::write(self.dir.join("data/memory/MEMORY.md"), index.to_owned() + "\n").unwrap();
    }

    fn minds(&self, s: SessionId) -> (u64, bool) {
        let s = &self.core.sessions[s.0 as usize];
        (s.told[0], s.stale)
    }

    /// 日志里带着记忆的几行，各是第几行。
    fn given(&self, s: SessionId) -> Vec<usize> {
        self.log_lines(s).iter().enumerate().filter(|(_, l)| field(l, &["context"]).contains("<memory folder=")).map(|x| x.0).collect()
    }
}

fn blocks(text: &str) -> usize {
    text.matches("<memory folder=").count()
}

#[test]
fn the_first_words_carry_the_memory_once_and_the_rest_of_the_session_never_reads_it_again() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::minded("mm-first", &fake);
    let s = r.new_session();
    r.core.prompt(s, "头一句，结尾是中文", &mut r.lp);
    assert!(r.core.busy(s) && r.core.log(s).len() == 0 && r.waiting(s).is_empty(), "还在读：头当作已经说出去了");
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    let context = field(&r.log_lines(s)[0], &["context"]);
    let at = |what: &str| context.find(what).unwrap_or_else(|| panic!("{what}\n{context}"));
    assert!(at("<model ") < at("Need the result") && at("--help`.\n<memory folder=") < at(INDEX) && context.ends_with(&["create it with the first memory)\n</memory>\n", prompt::WORDS_OF_USER].concat()), "{context}");
    assert_eq!((blocks(&context), first(&fake.bodies()[0])), (2, format!("{context}头一句，结尾是中文")));
    // AI 改了目录，文件夹没有了：后面的几句都一样，前面发过的一字不变。
    r.note_down("- 改过了");
    r.talk(s, "第二句😀");
    let _ = std::fs::remove_dir_all(r.dir.join("data/memory"));
    r.talk(s, "第三句");
    let all = fake.bodies();
    cached(&all[0], &all[1]);
    cached(&all[1], &all[2]);
    assert_eq!((r.given(s), blocks(&all[2])), (vec![0], 2));
    // 重开以后也不再带。
    let was = r.minds(s);
    let s = r.reopen(s);
    r.talk(s, "重开以后");
    assert_eq!((r.given(s), r.minds(s)), (vec![0], was));
    cached(&all[2], fake.bodies().last().unwrap());
}

/// 没有打开的（库的默认）、预设关掉的、运行不了命令的、应急模式的都不带，也不去读。
#[test]
fn nothing_is_read_or_said_where_memory_is_off() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::minded("mm-off", &fake);
    let config = "[presets.a]\nunlisted = \"on\"\n[presets.a.features]\nmemory = false\n[presets.b]\nunlisted = \"on\"\n[presets.b.features]\nshell = false\n[presets.c]\nunlisted = \"on\"\n[presets.c.features]\nenv-memory = false\n[presets.d]\nunlisted = \"off\"\n[presets.d.features]\nshell = true\n[presets.e]\nunlisted = \"on\"\n[presets.e.features]\nenv-memory = false\nmemory = true\n";
    std::fs::write(r.dir.join("config.toml"), config).unwrap();
    r.core.write_to(&r.dir.clone());
    let work = r.dir.join("work");
    for (name, given) in [("bare", false), ("a", false), ("b", false), ("c", false), ("d", true), ("e", true), ("full", true)] {
        let s = r.core.new_session_with(&work, name).unwrap().unwrap();
        r.core.prompt(s, "你好😀", &mut r.lp);
        assert_eq!(r.core.log(s).len() == 0, given, "{name}");
        r.pump(|seen| seen.iter().any(|l| l.starts_with(&format!("{} end ", s.0))));
        assert_eq!(blocks(fake.bodies().last().unwrap()), 2 * given as usize, "{name}");
    }
    let bare = fake.bodies()[0].clone();
    // 没有功能的一张，请求和没有这个功能的时候一个字节都不差。
    r.core.conf.memory = None;
    let s = r.core.new_session_with(&work, "bare").unwrap().unwrap();
    r.talk(s, "你好😀");
    assert_eq!(fake.bodies().last().unwrap(), &bare);
    let s = r.new_session();
    r.talk(s, "没有打开的😀");
    assert_eq!(blocks(fake.bodies().last().unwrap()), 0);
    r.core.conf.memory = Some(".testhost");
    r.core.aim(&fake.url(), "应急", "", "");
    let s = r.new_session();
    r.talk(s, "应急模式");
    assert_eq!(blocks(fake.bodies().last().unwrap()), 0);
}

/// 不留在硬盘上的会话读得到记忆，一个字节都不写：临时的线程里读的、`ask` 就地读的都是。
#[test]
fn a_session_that_is_not_kept_writes_nothing_while_reading() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::minded("mm-eph", &fake);
    let s = r.new_session();
    r.talk(s, "看项目的文件夹在哪");
    let said = field(&r.log_lines(s)[0], &["context"]);
    let at = &said[said.rfind("<memory folder=\"").unwrap() + 16..];
    let at = PathBuf::from(&at[..at.find('"').unwrap()]);
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join("MEMORY.md"), "- 这个项目的😀\n").unwrap();
    let tree = |r: &Rig| {
        disk::wait();
        let mut all = String::from_utf8(std::process::Command::new("find").arg(r.dir.join("data")).output().unwrap().stdout).unwrap().lines().map(String::from).collect::<Vec<_>>();
        all.sort();
        all
    };
    let was = tree(&r);
    r.core.choose(None, None, true);
    for ask in [true, false] {
        let s = r.new_session();
        if ask { r.core.ask(s, "不保存的😀", None, &mut r.lp) } else { r.core.prompt(s, "不保存的😀", &mut r.lp) }
        r.spin(|core, _| !core.busy(s));
        assert!(fake.bodies().last().unwrap().contains("- 这个项目的😀"));
        assert_eq!(tree(&r), was);
    }
    // 平常的照样记下是哪个项目的。
    r.core.choose(None, None, false);
    let s = r.new_session();
    r.talk(s, "保存的");
    assert!(at.with_file_name("origin").exists());
}

/// 盘很慢：打字、再说一句、打断都不等它。
#[test]
fn a_slow_disk_holds_back_only_the_words() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::minded("mm-slow", &fake);
    let s = r.new_session();
    let hold = HOLD.lock().unwrap();
    r.core.prompt(s, "先说的，结尾是中文", &mut r.lp);
    assert!(r.core.busy(s) && r.core.undo(s, &mut r.lp).is_none());
    assert!(r.core.opening(s) && r.core.resumable(s).is_none());
    r.core.prompt(s, "又说的😀", &mut r.lp);
    // 读得久了，排着的话看得到。
    std::thread::sleep(std::time::Duration::from_millis(110));
    assert_eq!((r.waiting(s).as_str(), r.core.opening(s)), ("先说的，结尾是中文\n\n又说的😀", false));
    // 打断：当场停，话还给人，日志里什么都没有。
    r.stops_at_once(s);
    assert_eq!((r.core.take_back(s).flat().as_str(), r.core.log(s).len()), ("先说的，结尾是中文\n\n又说的😀", 0));
    assert!(r.core.withdraw(s, &mut r.lp).is_none() && !r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl").exists());
    // 再说：等它读完才发，两句并成一句。那一次没有人要的读好了，不会混进来。
    r.core.prompt(s, "再说😀", &mut r.lp);
    r.core.prompt(s, "两句", &mut r.lp);
    drop(hold);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end EndTurn")));
    assert_eq!(fake.bodies().len(), 1);
    assert!(first(&fake.bodies()[0]).ends_with(&["</memory>\n", prompt::WORDS_OF_USER, "再说😀\n\n两句"].concat()));
    assert_eq!(r.given(s), [0]);
    // 一句都不剩了的，这一轮没有开成。
    let s = r.new_session();
    let hold = HOLD.lock().unwrap();
    r.core.prompt(s, "收回去", &mut r.lp);
    std::thread::sleep(std::time::Duration::from_millis(110));
    assert_eq!(r.core.unsay(s, 0).unwrap().text, "收回去");
    drop(hold);
    r.pump(|seen| seen.iter().any(|l| l.starts_with("1 end ")));
    assert_eq!((r.seen.last().unwrap().as_str(), r.core.busy(s), r.core.log(s).len()), ("1 end Cancelled -", false, 0));
}

/// 读着的时候从哪一条路停下来：读好了照常说；话收回去；打断；打断是为了马上发；收回去再打断。
const WAYS: [&str; 5] = ["读好", "收回", "打断", "马上发", "收回再打断"];
/// 里面关着记忆、看图的预设。
const PLAIN: &str = "\n[presets.a]\nunlisted = \"on\"\n[presets.a.features]\nmemory = false\nview = false\n";

impl Rig {
    /// 带着记忆、有预设 `a` 的。`spoken` 的先说过一句、又清空了：下一句同样重新读，日志却不是空的。
    fn parting(name: &str, fake: &Fake, spoken: bool) -> (Rig, SessionId) {
        let mut r = Rig::minded(name, fake);
        std::fs::write(r.dir.join("config.toml"), PLAIN).unwrap();
        r.core.write_to(&r.dir.clone());
        let s = r.new_session();
        if spoken {
            r.wipe(s);
        }
        (r, s)
    }

    fn wipe(&mut self, s: SessionId) {
        self.talk(s, "以前的😀");
        self.core.clear(s, &mut self.lp).unwrap();
    }

    /// 盘很慢，说一句，这时做 `mid`，再照 `way` 停下来，直到会话空着。没有用上的、等着的都不留。
    fn part(&mut self, s: SessionId, way: &str, mid: impl FnOnce(&mut Rig)) {
        let hold = HOLD.lock().unwrap();
        self.core.prompt(s, "读着的时候说的😀", &mut self.lp);
        mid(self);
        std::thread::sleep(std::time::Duration::from_millis(110));
        if way.starts_with("收回") {
            self.core.unsay(s, 0).unwrap();
        }
        if way.ends_with("打断") {
            self.stops_at_once(s);
        } else if way == "马上发" {
            self.core.send_now(s, &mut self.lp);
            self.spin(|_, seen| seen.last().is_some_and(|l| l.contains(" end EndTurn")));
        }
        drop(hold);
        self.spin(|core, _| !core.busy(s));
        disk::wait();
        let _ = self.core.take_back(s);
        let x = &self.core.sessions[s.0 as usize];
        assert_eq!((x.shelf.each_ref().map(String::len), x.cancel, self.core.soon(s).as_str()), ([0, 0], false, ""), "{way}");
    }
}

/// 没有用上的不留给下一句：那时记忆已经变了，读的是新的。
#[test]
fn what_was_read_is_used_by_that_turn_or_not_at_all() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    for spoken in [false, true] {
        let (mut r, _) = Rig::parting("mm-shelf", &fake, false);
        for way in WAYS {
            let s = r.new_session();
            if spoken {
                r.wipe(s);
            }
            r.note_down(INDEX);
            r.part(s, way, |_| {});
            assert_eq!((r.given(s).len(), r.minds(s).0 > 0), ((way == "读好") as usize + spoken as usize, way == "读好"), "{way}");
            r.note_down("- 后来写的😀");
            r.talk(s, "下一句");
            let last = fake.bodies().last().unwrap().clone();
            assert_eq!((blocks(&last), last.contains("- 后来写的😀"), last.contains(INDEX)), (2, way != "读好", way == "读好"), "{way} {last}");
        }
    }
}

/// 换了预设：这一轮开成了的，走完再换；没有开成的当场换，下一句就照新的。
#[test]
fn a_preset_chosen_while_reading_is_worn_when_the_turn_is_over_or_never_opened() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    for spoken in [false, true] {
        for way in WAYS {
            let (mut r, s) = Rig::parting("mm-preset", &fake, spoken);
            let n = fake.bodies().len();
            r.part(s, way, |r| assert!(r.core.set_preset(s, "a", false, &mut r.lp) && r.core.soon(s) == "a"));
            assert_eq!((r.core.preset(s).as_str(), r.core.sessions[0].due), ("a", 0), "{way}");
            r.talk(s, "下一句");
            let views: Vec<_> = fake.bodies()[n..].iter().map(|b| b.contains("\"name\":\"view\"")).collect();
            assert_eq!(views, if way == "读好" { vec![true, false] } else if way == "马上发" { vec![false, false] } else { vec![false] }, "{way}");
            assert_eq!(blocks(fake.bodies().last().unwrap()), 2 * (way == "读好") as usize, "{way}");
            let t = r.reopen(s);
            assert_eq!(r.core.preset(t), "a", "{way}");
        }
    }
}

/// 换了模型、强度：这一轮没有开成的也当场记下，重开还用它；一句话都没有说过的，和平常一样等头一轮走完再记。
#[test]
fn a_model_and_an_effort_chosen_while_reading_are_written_down() {
    let (a, b) = (serve(|_, _| Canned::whole(text_reply("甲😀"))), serve(|_, _| Canned::whole(text_reply("乙😀"))));
    for spoken in [false, true] {
        for way in WAYS {
            let mut r = super::pick::choose("mm-model", &a, &b);
            r.core.conf.memory = Some(".testhost");
            let s = r.new_session();
            if spoken {
                r.wipe(s);
            }
            r.part(s, way, |r| {
                assert_eq!(r.core.set_model(s, "b/乙.2:x"), "");
                r.core.set_effort(s, "max");
            });
            let said = |r: &Rig, s| kinds(&r.log_lines(s)).iter().filter(|k| *k == "model" || *k == "effort").count();
            let written = spoken || way == "读好" || way == "马上发";
            assert_eq!((said(&r, s), r.core.sessions[0].due), if written { (2, 0) } else { (0, 3) }, "{way}");
            if !written {
                r.talk(s, "头一句");
            }
            let t = r.reopen(s);
            assert_eq!((r.core.chosen(t).0, r.core.effort(t), said(&r, t)), ("b/乙.2:x", "max", 2), "{way}");
            let id = r.core.id(t).to_owned();
            assert_eq!(field(&std::fs::read_to_string(r.core.session_dir(&id).join("meta.json")).unwrap(), &["model"]), "b/乙.2:x", "{way}");
        }
    }
}

/// 先压缩、再换预设的，没有开成就当场开始压；排着要马上发的话等压完、换好才发。
#[test]
fn a_compaction_chosen_while_reading_goes_before_the_words_sent_at_once() {
    (opt::TAIL_TOKENS.set(0), opt::LEAST.set(0));
    let fake = serve(|_, _| Canned::whole(pondered("好😀")));
    let (mut r, s) = Rig::parting("mm-fold", &fake, false);
    r.talk(s, "以前的😀");
    // 像刚刚压缩过：下一句重新读。
    r.core.sessions[0].stale = true;
    let hold = HOLD.lock().unwrap();
    r.core.prompt(s, "马上发的😀", &mut r.lp);
    assert!(r.core.compact_then(s, "a", false, &mut r.lp) && r.core.soon(s) == "a");
    std::thread::sleep(std::time::Duration::from_millis(110));
    r.core.send_now(s, &mut r.lp);
    drop(hold);
    r.spin(|core, _| core.steady(s) && !core.busy(s) && core.preset(s) == "a");
    disk::wait();
    assert_eq!(kinds(&r.log_lines(s)).last_chunk::<5>().unwrap(), &["compact", "preset", "user", "assistant", "end"]);
    assert!(!fake.bodies().last().unwrap().contains("\"name\":\"view\""));
}

/// 读着的时候日志被别的程序删掉了：换过的强度不写进删掉的那一份，和一句话都没有说过的一样，跟着下一句记下。
#[test]
fn what_was_chosen_while_reading_is_not_written_into_a_deleted_log() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let (mut r, s) = Rig::parting("mm-gone", &fake, true);
    let log = r.core.session_dir(r.core.id(s)).join("log.jsonl");
    r.part(s, "收回", |r| {
        r.core.set_effort(s, "max");
        std::fs::remove_file(&log).unwrap();
    });
    r.talk(s, "下一句");
    assert_eq!(kinds(&r.log_lines(s)).iter().filter(|k| *k == "effort").count(), 1);
}

/// 删除：还在读的不删，停下来以后删得掉；关掉的（离开、退出）也一样干净。空出来的位置留给下一个会话，什么都不带过去。
#[test]
fn a_session_closed_while_reading_hands_nothing_to_the_next_one() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    for way in ["删除", "离开", "收回再离开", "打断的同时离开"] {
        let (mut r, s) = Rig::parting("mm-close", &fake, true);
        let id = r.core.id(s).to_owned();
        let hold = HOLD.lock().unwrap();
        r.core.prompt(s, "读着的时候说的😀", &mut r.lp);
        assert!(r.core.set_preset(s, "a", false, &mut r.lp));
        if way == "删除" {
            r.core.erase(&id, &mut r.lp);
            assert_eq!(r.core.erased(), [(id.clone(), Err(String::new()))]);
            r.stops_at_once(s);
            r.core.erase(&id, &mut r.lp);
        } else {
            std::thread::sleep(std::time::Duration::from_millis(110));
            if way != "离开" {
                r.core.unsay(s, 0).unwrap();
            }
            if way == "打断的同时离开" {
                r.core.cancel(s, &mut r.lp);
            }
            r.core.depart(s, &mut r.lp);
        }
        drop(hold);
        disk::wait();
        assert!(r.core.erased().iter().all(|e| e.1.is_ok()));
        // 界面每一圈都来取，取走了位置才让出来。
        while r.core.kept().is_some() {}
        assert_eq!(r.dir.join("data/sessions").join(&id).join("log.jsonl").exists(), way != "删除");
        let new = r.new_session();
        assert_eq!((new, r.core.soon(new).as_str(), r.core.preset(new).as_str()), (s, "", "full"), "{way}");
        r.talk(new, "新的会话");
        let last = fake.bodies().last().unwrap().clone();
        assert!(blocks(&last) == 2 && last.contains("\"name\":\"view\"") && r.core.preset(new) == "full", "{way} {last}");
        if way != "删除" {
            // 没有开成的那一轮不用接着做，选好的已经换了；写下了话的下次接着做，不换。
            let old = r.core.load_session(&id, &mut r.lp).unwrap();
            r.spin(|core, _| !core.loading(old));
            assert_eq!((r.core.preset(old).as_str(), r.core.carry_on(old, &mut r.lp)), if way == "离开" { ("full", true) } else { ("a", false) }, "{way}");
        }
    }
}

/// 切换到别的会话：各读各的，各带各的，等着换的预设也不会换到另一个会话上。
#[test]
fn two_sessions_reading_at_once_keep_to_themselves() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let (mut r, s) = Rig::parting("mm-two", &fake, false);
    let other = r.new_session();
    r.part(s, "收回", |r| {
        r.core.set_preset(s, "a", false, &mut r.lp);
        r.core.prompt(other, "另一个会话说的", &mut r.lp);
    });
    r.spin(|core, _| !core.busy(other));
    assert_eq!((r.given(other), r.core.preset(other).as_str(), r.core.preset(s).as_str(), r.core.log(s).len()), (vec![0], "full", "a", 0));
    r.talk(s, "说一句");
    assert_eq!((fake.bodies().iter().map(|b| blocks(b)).collect::<Vec<_>>(), r.given(s).len()), (vec![2, 0], 0));
}

/// 读好了，人自己的命令还没有运行就打断：读到的同样不留。
#[test]
fn a_command_stopped_before_it_runs_leaves_nothing_behind() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let (mut r, s) = Rig::parting("mm-bang", &fake, false);
    r.core.say(s, Said { text: "touch ran".into(), bang: true, ..Said::default() }, &mut r.lp);
    r.spin(|core, _| matches!(core.sessions[0].st, St::Start));
    r.stops_at_once(s);
    assert_eq!((r.core.sessions[0].shelf.each_ref().map(String::len), r.dir.join("work/ran").exists()), ([0, 0], false));
    r.note_down("- 后来写的😀");
    r.talk(s, "下一句");
    assert!(blocks(fake.bodies().last().unwrap()) == 2 && fake.bodies().last().unwrap().contains("- 后来写的😀"));
}

/// 头一句还在读、没有写下的时候删掉正在用的预设：这一轮照原来的走完，和写下了一样。
#[test]
fn the_preset_deleted_while_reading_still_serves_that_session() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let (mut r, _) = Rig::parting("mm-drop", &fake, false);
    std::fs::write(r.dir.join("config.toml"), "[presets.b]\nunlisted = \"on\"\n[presets.b.features]\nview = false\n").unwrap();
    let work = r.dir.join("work");
    let s = r.core.new_session_with(&work, "b").unwrap().unwrap();
    let hold = HOLD.lock().unwrap();
    r.core.prompt(s, "头一句😀", &mut r.lp);
    r.core.drop_preset(s, "b", &mut r.lp);
    drop(hold);
    r.spin(|core, _| !core.busy(s));
    assert_eq!((r.core.preset(s).as_str(), fake.bodies()[0].contains("\"name\":\"view\"")), ("b", false));
}

/// 没有输入框的头（编辑器）：还在读的时候打断，这一句照样留在日志里，和读好了再打断一样；记忆下一句再带。
#[test]
fn words_with_nowhere_to_go_back_to_are_written_down() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::minded("mm-keep", &fake);
    r.core.keeps = true;
    let s = r.new_session();
    let hold = HOLD.lock().unwrap();
    r.core.prompt(s, "编辑器里说的😀", &mut r.lp);
    r.stops_at_once(s);
    drop(hold);
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines), field(&lines[0], &["text"]), field(&lines[1], &["reason"])), (vec!["user".into(), "end".into()], "编辑器里说的😀".into(), "interrupted".into()));
    assert_eq!((r.core.take_back(s).flat().as_str(), r.given(s).len(), fake.bodies().len()), ("", 0, 0));
    r.talk(s, "接着");
    let body = &fake.bodies()[0];
    assert!(body.contains("编辑器里说的😀") && blocks(body) == 2 && r.given(s) == [2], "{body}");
    // 开这一轮的一句以后又说的还没有交出去，照平常退回来，看得出一直在等。
    let s = r.new_session();
    let hold = HOLD.lock().unwrap();
    r.core.prompt(s, "头一句😀", &mut r.lp);
    r.core.prompt(s, "第二句", &mut r.lp);
    r.stops_at_once(s);
    drop(hold);
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines), field(&lines[0], &["text"])), (vec!["user".into(), "end".into()], "头一句😀".into()));
    let back = r.core.take_back(s);
    assert!(matches!(&back[..], [one] if one.row == acp::UNSENT && one.text == "第二句"));
}

/// 不等了马上发的，这一轮不带，下一轮补上。
#[test]
fn words_sent_without_waiting_get_the_memory_with_the_next_ones() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::minded("mm-now", &fake);
    let s = r.new_session();
    let hold = HOLD.lock().unwrap();
    r.core.prompt(s, "马上发😀", &mut r.lp);
    std::thread::sleep(std::time::Duration::from_millis(110));
    r.core.send_now(s, &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end EndTurn")));
    assert_eq!((blocks(&fake.bodies()[0]), r.core.take_back(s).flat().as_str()), (0, ""));
    drop(hold);
    r.talk(s, "下一句");
    assert_eq!((r.given(s).len(), blocks(&fake.bodies()[1])), (1, 2));
}

/// 不是人在输入框里说的也一样：人运行的命令、循环、重做、`ask`，子代理的头一封信。回合进行中插的话不带。
#[test]
fn whatever_opens_a_turn_carries_it() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::minded("mm-open", &fake);
    let ended = |s: SessionId| move |seen: &[String]| seen.iter().any(|l| l.starts_with(&format!("{} end ", s.0)));
    let s = r.new_session();
    r.core.say(s, Said { text: "echo 中文😀".into(), bang: true, ..Said::default() }, &mut r.lp);
    r.pump(ended(s));
    assert!(r.given(s) == [0] && field(&r.log_lines(s)[0], &["context"]).ends_with("</memory>\n") && first(&fake.bodies()[0]).contains("$ echo 中文😀\n中文😀\n"));
    let s = r.new_session();
    r.core.repeat(s, "1h 看一眼😀", &mut r.lp).unwrap();
    r.pump(ended(s));
    assert_eq!((r.given(s), r.log_lines(s).len(), r.ends(s)), (vec![0], 3, 1));
    assert!(!r.log_lines(s).concat().contains("The user's message:"), "不是人敲的话");
    let _ = r.core.repeat(s, "off", &mut r.lp);
    let s = r.new_session();
    r.core.ask(s, "问一句😀", None, &mut r.lp);
    assert_eq!(r.core.log(s).len(), 1, "就地读好的");
    r.pump(ended(s));
    assert_eq!(r.given(s), [0]);
    assert!(first(fake.bodies().last().unwrap()).ends_with(&[prompt::WORDS_OF_USER, "问一句😀"].concat()));
    // 重做头一句：带的还是原来那一份，马上就写下；下一回合再看一遍，目录变了，再带。
    let was = first(fake.bodies().last().unwrap());
    r.note_down("- 新的一条😀");
    assert!(r.core.redo(s, &mut r.lp) && r.core.busy(s) && r.given(s).len() == 2, "不用再读");
    let n = r.ends(s) + 1;
    r.pump(|seen| seen.iter().filter(|l| l.starts_with(&format!("{} end ", s.0))).count() == n);
    let last = fake.bodies().last().unwrap().clone();
    let memory = |text: &str| text[text.find("<memory ").unwrap()..].to_owned();
    assert_eq!((blocks(&last), memory(&first(&last))), (2, memory(&was)));
    r.talk(s, "再问😀");
    let last = fake.bodies().last().unwrap().clone();
    assert!(blocks(&last) == 4 && last.matches(INDEX).count() == 1 && last.matches("- 新的一条😀").count() == 1, "{last}");
    r.talk(s, "又问");
    assert_eq!(blocks(fake.bodies().last().unwrap()), 4);
}

/// 不是人直接说的（`/loop`）还在读的时候打断：那一句写下，照平常停。
#[test]
fn a_loop_stopped_while_reading_is_an_ordinary_interrupted_turn() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::minded("mm-stop", &fake);
    let s = r.new_session();
    let hold = HOLD.lock().unwrap();
    r.core.repeat(s, "1h 看一眼😀", &mut r.lp).unwrap();
    r.stops_at_once(s);
    drop(hold);
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines[lines.len() - 2..]), field(&lines[lines.len() - 2], &["text"]).contains("看一眼😀"), r.minds(s).0), (vec!["user".into(), "end".into()], true, 0));
    r.talk(s, "接着");
    assert_eq!((r.given(s).last(), blocks(fake.bodies().last().unwrap())), (Some(&(r.log_lines(s).len() - 3)), 2));
}

#[test]
fn undoing_the_words_that_carried_it_gives_it_again() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::minded("mm-undo", &fake);
    let s = r.new_session();
    r.talk(s, "头一句😀");
    r.talk(s, "第二句");
    let was = r.minds(s);
    r.core.undo(s, &mut r.lp).unwrap();
    assert_eq!(r.minds(s), was, "撤的那一句没有带过");
    r.core.undo(s, &mut r.lp).unwrap();
    assert_eq!(r.minds(s), (0, false));
    r.talk(s, "重新说😀");
    assert_eq!((r.minds(s), blocks(fake.bodies().last().unwrap())), (was, 2));
    // 外面把日志截短了：写这一句的时候才看出来，索引照剩下的重建，下一句再带。
    let path = r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl");
    std::fs::write(&path, "").unwrap();
    r.talk(s, "又说");
    assert_eq!(r.minds(s), (0, false));
    r.talk(s, "再下一句😀");
    assert_eq!(r.minds(s), was);
}

/// 压缩：检查点里抄着原来那一份；下一轮再读一遍，没变的不带，变了的带新的。
#[test]
fn a_checkpoint_keeps_the_copy_and_the_next_turn_looks_again() {
    let fake = serve(|_, _| Canned::whole(pondered("好😀")));
    let mut r = Rig::minded("mm-fold", &fake);
    keep_nothing();
    let s = r.new_session();
    r.talk(s, "头一句😀");
    r.talk(s, "第二句");
    let (was, context) = (r.minds(s), field(&r.log_lines(s)[0], &["context"]));
    // 检查点后面接着的不一定是人的话，那一行不抄。
    let context = context.strip_suffix(prompt::WORDS_OF_USER).unwrap().to_owned();
    assert!(r.compact(s));
    assert_eq!((field(&r.row(s), &["context"]), r.minds(s)), (context.clone(), (was.0, true)));
    let shut = r.reopen(s);
    assert_eq!(r.minds(shut), (was.0, true), "重开以后也记得要再看");
    r.talk(shut, "没有变");
    assert_eq!((r.given(shut).len(), r.minds(shut), blocks(fake.bodies().last().unwrap())), (2, was, 2));
    assert!(first(fake.bodies().last().unwrap()).ends_with("</memory>\n没有变"));
    // 又压一次：检查点抄上一个检查点里的。改过了，下一句带新的；再下一句不带。
    assert!(r.compact(shut));
    assert_eq!(field(&r.row(shut), &["context"]), context);
    r.note_down("- 只剩这一条😀");
    r.talk(shut, "变了");
    let last = fake.bodies().last().unwrap().clone();
    assert!(blocks(&last) == 4 && first(&last).contains(INDEX) && first(&last).ends_with(&["create it with the first memory)\n</memory>\n", prompt::WORDS_OF_USER, "变了"].concat()), "{last}");
    assert_ne!(r.minds(shut).0, was.0);
    r.talk(shut, "再说一句");
    assert_eq!(blocks(fake.bodies().last().unwrap()), 4);
    cached(&last, fake.bodies().last().unwrap());
    // 新的和旧的都换掉了：只抄最后的一份。
    assert!(r.compact(shut));
    let row = field(&r.row(shut), &["context"]);
    assert!(blocks(&row) == 2 && row.contains("- 只剩这一条😀"), "{row}");
    // 清空的不抄，头一句重新带。
    r.core.clear(shut, &mut r.lp).unwrap();
    assert_eq!(r.minds(shut).0, 0);
    r.talk(shut, "清空以后");
    let last = first(fake.bodies().last().unwrap());
    assert!(blocks(&last) == 2 && last.contains("- 只剩这一条😀"), "{last}");
}

/// 压缩以前关掉了的不抄；又开了的重新带。没有压缩过的，关了再开不用再带一遍：模型还看得到。
#[test]
fn turning_it_off_and_on_again() {
    let fake = serve(|_, _| Canned::whole(pondered("好😀")));
    let mut r = Rig::minded("mm-turn", &fake);
    keep_nothing();
    std::fs::write(r.dir.join("config.toml"), "[presets.a]\nunlisted = \"on\"\n[presets.a.features]\nmemory = false\n").unwrap();
    r.core.write_to(&r.dir.clone());
    let s = r.new_session();
    r.talk(s, "头一句😀");
    let was = r.minds(s);
    r.core.set_preset(s, "a", false, &mut r.lp);
    r.talk(s, "关了");
    r.core.set_preset(s, "full", false, &mut r.lp);
    r.talk(s, "又开了");
    assert_eq!((r.given(s), r.minds(s)), (vec![0], was));
    r.core.set_preset(s, "a", false, &mut r.lp);
    assert!(r.compact(s));
    assert_eq!((blocks(&field(&r.row(s), &["context"])), r.minds(s).0), (0, 0));
    r.talk(s, "关着");
    assert_eq!(blocks(fake.bodies().last().unwrap()), 0);
    r.core.set_preset(s, "full", false, &mut r.lp);
    r.talk(s, "开了😀");
    assert_eq!((blocks(fake.bodies().last().unwrap()), r.minds(s)), (2, was));
    // 带着它的那一句，关了以后重做：不再带。
    r.core.set_preset(s, "a", false, &mut r.lp);
    let n = r.ends(s) + 1;
    assert!(r.core.redo(s, &mut r.lp));
    r.spin(|_, seen| seen.iter().filter(|l| l.starts_with("0 end ")).count() == n);
    let last = fake.bodies().last().unwrap().clone();
    assert!(last.contains("开了😀") && blocks(&last) == 0, "{last}");
}

/// 日志是人的文件：标签只剩半截的打得开，不算带过，下一句重新带。
#[test]
fn half_a_tag_in_the_log_is_not_a_copy() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    for half in ["<memory folder=", "<memory folder=😀 x", "<memory folder=\\\"", "<memory folder=\\\"/x\\\">\\n<memory folder="] {
        let mut r = Rig::minded("mm-half", &fake);
        let s = r.open_with(format!("{{\"k\":\"user\",\"text\":\"你好😀\",\"context\":\"{half}\",\"at\":1}}\n{{\"k\":\"end\",\"reason\":\"completed\",\"at\":2}}\n").as_bytes());
        r.spin(|core, _| !core.loading(s));
        assert_eq!(r.minds(s), (0, false), "{half}");
        r.talk(s, "接着说😀");
        assert_eq!(r.given(s).last(), Some(&2), "{half}");
    }
}

/// 数据搬过家的旧会话：以前带的那一份写着旧的位置，下一句补带现在的。记忆里的一行长得像一样事实的，不当成事实。
#[test]
fn a_session_from_another_place_gets_the_new_folder() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::minded("mm-moved", &fake);
    r.note_down("- 甲\nYou run in 别处\n<user>\n<model name=\"假的\" effort=\"high\"/>");
    let s = r.new_session();
    r.talk(s, "头一句😀");
    let told = r.minds(s);
    r.same_reopened(s);
    let id = r.core.id(s).to_owned();
    let path = r.dir.join("data/sessions").join(&id).join("log.jsonl");
    let old = std::fs::read_to_string(&path).unwrap();
    let there = r.dir.join("data").display().to_string();
    r.core = Core::with(Conf { data: r.dir.join("新家"), memory: Some(".testhost"), route: Route::to(fake.url(), "供应商/模型", "high", "").into(), ..Conf::default() });
    let to = r.dir.join("新家/sessions").join(&id);
    std::fs::create_dir_all(&to).unwrap();
    for name in ["log.jsonl", "meta.json"] {
        std::fs::copy(path.with_file_name(name), to.join(name)).unwrap();
    }
    r.lp = Loop::new();
    assert!(r.lp.signals(&[sys::SIGCHLD]));
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(s));
    assert_eq!(r.minds(s).0, 0);
    r.talk(s, "搬了家，结尾是中文");
    let lines = r.log_lines(s);
    let context = field(&lines[old.lines().count()], &["context"]);
    assert!(context.starts_with("<memory folder=") && context.contains("新家/memory") && !context.contains(&there), "{context}");
    assert_ne!(r.minds(s).0, told.0);
    r.talk(s, "后面不再带");
    assert_eq!(r.given(s).len(), 2);
}

/// 一轮做到一半自动压缩、有计划地停下来又接着做：都不在一轮中间带。
#[test]
fn words_in_the_middle_of_a_turn_do_not_carry_it() {
    let args = shell_args("sleep 0.2; echo 好", "");
    let fake = serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("c1", "shell", &args)]) } else { text_reply("好😀") }));
    let mut r = Rig::minded("mm-mid", &fake);
    let s = r.new_session();
    r.core.prompt(s, "头一句😀", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" InProgress title=\"跑")));
    // 装作压缩刚换掉了它：回合里插的话也不去读。
    r.core.sessions[0].told[0] = 0;
    r.core.prompt(s, "插一句", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    assert_eq!(r.given(s), [0]);
    r.talk(s, "下一轮");
    assert_eq!(r.given(s).len(), 2);
    assert_eq!(blocks(&body(r.core.log(s))), 4);
}
