//! 技能的列表什么时候交给模型（`session/memo.rs`），`session_tests.rs` 的一个子模块。文件怎样读、列表长什么样在 `skills_tests.rs`。
use super::compact::{cached, keep_nothing};
use super::jobs::until;
use super::*;
use crate::core::skills::{CHANGED, CLOSE, NONE, OPEN};
use crate::testkit::HOLD;

impl Rig {
    /// 带着技能的：用户自己有一个。
    fn skilled(name: &str, fake: &Fake) -> Rig {
        let mut r = rig(name, fake, false);
        r.core.conf.skills = r.dir.join("skills");
        r.teach("pdf", "读 PDF😀");
        r
    }

    fn teach(&self, name: &str, about: &str) {
        std::fs::create_dir_all(self.dir.join("skills").join(name)).unwrap();
        std::fs::write(self.dir.join("skills").join(name).join("SKILL.md"), format!("---\nname: {name}\ndescription: {about}\n---\n正文\n")).unwrap();
    }

    fn unteach(&self, name: &str) {
        std::fs::remove_dir_all(self.dir.join("skills").join(name)).unwrap();
    }

    fn line(&self, name: &str, about: &str) -> String {
        format!("- {name}: {about} ({})\n", self.dir.join("skills").canonicalize().unwrap().join(name).join("SKILL.md").display())
    }

    fn known(&self, s: SessionId) -> u64 {
        self.core.sessions[s.0 as usize].told[1]
    }
}

/// 最近一次请求里人最后说的一句，连着前面带的。
fn last(fake: &Fake) -> String {
    let all = fake.bodies();
    let body = all.last().unwrap();
    field(&body[body.rfind("{\"role\":\"user\"").unwrap()..], &["content"])
}

fn lists(fake: &Fake) -> usize {
    fake.bodies().last().unwrap().matches("Skills you can use").count()
}

#[test]
fn the_list_comes_with_the_first_words_and_again_only_when_it_changes() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::skilled("kn-first", &fake);
    let s = r.new_session();
    r.talk(s, "头一句，结尾是中文");
    let pdf = r.line("pdf", "读 PDF😀");
    assert!(last(&fake).ends_with(&format!("\n{OPEN}{pdf}{}头一句，结尾是中文", prompt::WORDS_OF_USER)), "{}", last(&fake));
    r.talk(s, "没有变");
    assert_eq!((last(&fake).as_str(), lists(&fake)), ("没有变", 1));
    // 加一个、改一个、删一个、全删、又有了：各交一份完整的，前面发过的一字不变。
    let changed = |all: &str, said: &str| format!("{CHANGED}{all}{CLOSE}{}{said}", prompt::WORDS_OF_USER);
    r.teach("doc", "写文档");
    r.talk(s, "加了😀");
    assert_eq!(last(&fake), changed(&format!("{OPEN}{}{pdf}", r.line("doc", "写文档")), "加了😀"));
    r.teach("doc", "换了说明");
    r.talk(s, "改了");
    assert_eq!(last(&fake), changed(&format!("{OPEN}{}{pdf}", r.line("doc", "换了说明")), "改了"));
    r.unteach("doc");
    r.talk(s, "删了");
    assert_eq!(last(&fake), changed(&format!("{OPEN}{pdf}"), "删了"));
    std::fs::remove_dir_all(r.dir.join("skills")).unwrap();
    r.talk(s, "全删了");
    assert_eq!(last(&fake), changed(NONE, "全删了"));
    r.talk(s, "还是没有");
    assert_eq!(last(&fake), "还是没有");
    r.teach("pdf", "读 PDF😀");
    r.talk(s, "又有了");
    assert_eq!(last(&fake), changed(&format!("{OPEN}{pdf}"), "又有了"));
    // 关掉的也从下一句起不列。
    r.core.conf.muted = "pdf\n".into();
    r.talk(s, "关了");
    assert_eq!(last(&fake), changed(NONE, "关了"));
    let all = fake.bodies();
    all.windows(2).for_each(|w| cached(&w[0], &w[1]));
    // 重开以后也记得带过的是哪一份。
    let was = r.known(s);
    let s = r.reopen(s);
    assert_eq!(r.known(s), was);
    r.talk(s, "重开以后");
    assert_eq!(last(&fake), "重开以后");
}

/// 一个都没有的，头一句不用说没有；没有功能的预设、关了命令的、应急模式的不带，请求一个字节都不差。
#[test]
fn nothing_is_said_where_there_is_nothing_to_use() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::skilled("kn-off", &fake);
    r.core.conf.shipped = "---\nname: make-one\ndescription: x\n---\n";
    r.core.conf.cache = r.dir.join("cache");
    std::fs::write(r.dir.join("config.toml"), "[presets.a]\nunlisted = \"on\"\n[presets.a.features]\nskill-pdf = false\nskill-make-one = false\n[presets.b]\nunlisted = \"on\"\n[presets.b.features]\nshell = false\n[presets.c]\nunlisted = \"off\"\n[presets.c.features]\nshell = true\n[presets.d]\nunlisted = \"off\"\n[presets.d.features]\nshell = true\nskill-pdf = true\n").unwrap();
    r.core.write_to(&r.dir.clone());
    let work = r.dir.join("work");
    let mut asked = Vec::new();
    for (name, reads) in [("bare", false), ("b", false), ("a", true), ("c", true), ("d", true)] {
        let s = r.core.new_session_with(&work, name).unwrap().unwrap();
        r.core.prompt(s, "你好😀", &mut r.lp);
        assert_eq!(r.core.log(s).len() == 0, reads, "{name}");
        r.pump(|seen| seen.iter().any(|l| l.starts_with(&format!("{} end ", s.0))));
        assert_eq!((lists(&fake), r.known(s) > 0, last(&fake).contains(NONE)), ((name == "d") as usize, name == "d", false), "{name}");
        asked.push(fake.bodies().last().unwrap().clone());
    }
    assert!(!r.dir.join("cache/skills").exists() && !asked[4].contains("make-one"));
    r.core.conf.skills = PathBuf::new();
    for (name, was) in ["bare", "b"].iter().zip(&asked) {
        let s = r.core.new_session_with(&work, name).unwrap().unwrap();
        r.talk(s, "你好😀");
        let plain = |b: &str| b.split("<session id=").next().unwrap().len();
        assert_eq!((fake.bodies().last().unwrap().len(), plain(fake.bodies().last().unwrap())), (was.len(), plain(was)), "{name}");
    }
    r.core.conf.skills = r.dir.join("skills");
    r.core.aim(&fake.url(), "应急", "", "");
    let s = r.new_session();
    r.talk(s, "应急模式");
    assert_eq!(lists(&fake), 0);
}

/// 记忆和它一趟读完；读的时候打断，话还给人；中途换预设，下一句就照新的说。
#[test]
fn it_shares_one_trip_with_memory_and_stops_the_same() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::skilled("kn-both", &fake);
    r.core.conf.memory = Some(".testhost");
    let s = r.new_session();
    let hold = HOLD.lock().unwrap();
    r.core.prompt(s, "先说的，结尾是中文", &mut r.lp);
    r.stops_at_once(s);
    assert_eq!((r.core.take_back(s).flat().as_str(), r.core.log(s).len()), ("先说的，结尾是中文", 0));
    drop(hold);
    r.talk(s, "再说😀");
    let said = last(&fake);
    assert!(said.find("<memory folder=").unwrap() < said.find("</memory>\nSkills you can use").unwrap() && said.ends_with(&["SKILL.md)\n", prompt::WORDS_OF_USER, "再说😀"].concat()), "{said}");
    // 后来的每一回合还看技能，记忆不再看：慢的盘上话等着，不写进日志。
    let n = r.core.log(s).len();
    let hold = HOLD.lock().unwrap();
    r.teach("doc", "写文档");
    r.core.prompt(s, "第二句", &mut r.lp);
    assert!(r.core.busy(s) && r.core.log(s).len() == n);
    drop(hold);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 3);
    assert!(last(&fake).starts_with(CHANGED) && last(&fake).ends_with("第二句") && !last(&fake).contains("<memory "));
    std::fs::write(r.dir.join("config.toml"), "[presets.a]\nunlisted = \"on\"\n[presets.a.features]\nskill-pdf = false\n").unwrap();
    r.core.write_to(&r.dir.clone());
    r.core.set_preset(s, "a", false, &mut r.lp);
    r.talk(s, "换了预设");
    assert!(last(&fake).contains(&format!("{CHANGED}{OPEN}{}{CLOSE}", r.line("doc", "写文档"))), "{}", last(&fake));
}

/// 读着的时候把话收回去：读到的不留给下一句，那时加了的看得到，换了的预设关掉的不带。
#[test]
fn what_was_read_for_words_taken_back_is_not_kept() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::skilled("kn-back", &fake);
    r.core.conf.memory = Some(".testhost");
    std::fs::write(r.dir.join("config.toml"), "[presets.a]\nunlisted = \"on\"\n[presets.a.features]\nmemory = false\nskill-pdf = false\n").unwrap();
    r.core.write_to(&r.dir.clone());
    let s = r.new_session();
    let hold = HOLD.lock().unwrap();
    r.core.prompt(s, "收回去😀", &mut r.lp);
    r.core.unsay(s, 0).unwrap();
    drop(hold);
    r.spin(|core, _| !core.busy(s));
    r.teach("doc", "写文档");
    assert!(r.core.set_preset(s, "a", false, &mut r.lp) && r.core.soon(s).is_empty());
    r.talk(s, "再说😀");
    assert!(last(&fake).ends_with(&format!("\n{OPEN}{}{}再说😀", r.line("doc", "写文档"), prompt::WORDS_OF_USER)) && !last(&fake).contains("<memory folder="), "{}", last(&fake));
}

/// 自带的那一份只在会话还没有带过列表的时候核对：后来的每一句都不再读它、不再写它。
#[test]
fn the_shipped_one_is_looked_at_once_in_a_session() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::skilled("kn-ship", &fake);
    (r.core.conf.shipped, r.core.conf.cache) = ("---\nname: make-one\ndescription: x\n---\n现在的😀\n", r.dir.join("cache"));
    let s = r.new_session();
    r.talk(s, "头一句");
    let file = r.dir.join("cache/skills/make-one/SKILL.md");
    // 读技能的是临时的线程，它有自己的写盘线程，[`disk::wait`] 等不到。
    let written = || std::fs::read_to_string(&file).is_ok_and(|s| s.contains("现在的😀"));
    until("写好了", written);
    std::fs::write(&file, "别的版本写的").unwrap();
    r.talk(s, "第二句😀");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "别的版本写的");
    let s = r.new_session();
    r.talk(s, "新的会话");
    until("写好了", written);
}

/// 撤回带着它的那一句，下一句重新带；重做的带原来那一份，再下一句才说变了。
#[test]
fn undone_words_give_it_again_and_redone_ones_keep_their_copy() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::skilled("kn-undo", &fake);
    let s = r.new_session();
    r.talk(s, "头一句😀");
    let was = last(&fake);
    r.core.undo(s, &mut r.lp).unwrap();
    assert_eq!(r.known(s), 0);
    r.talk(s, "头一句😀");
    let list = |t: &str| t[t.find(OPEN).unwrap()..].to_owned();
    assert_eq!(list(&last(&fake)), list(&was));
    r.teach("doc", "写文档");
    assert!(r.core.redo(s, &mut r.lp) && r.core.busy(s) && r.core.log(s).len() > 3, "不用再读");
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 3);
    assert_eq!(list(&last(&fake)), list(&was));
    r.talk(s, "接着");
    assert!(last(&fake).starts_with(CHANGED) && last(&fake).contains("doc: 写文档"));
    // 变了的那一句重做：还是变了的那一份，不会带成平常的列表。
    let was = last(&fake);
    assert!(r.core.redo(s, &mut r.lp));
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 5);
    assert_eq!(last(&fake), was);
}

/// 压缩：检查点里抄着最后的完整列表，没有标签；没变的不再带。一个都没有了的不抄，下一句也不用说。
#[test]
fn a_checkpoint_keeps_the_list_without_its_tags() {
    let fake = serve(|_, _| Canned::whole(pondered("好😀")));
    let mut r = Rig::skilled("kn-fold", &fake);
    keep_nothing();
    let s = r.new_session();
    r.talk(s, "头一句😀");
    r.teach("doc", "写文档");
    r.talk(s, "变了");
    let was = r.known(s);
    assert!(r.compact(s));
    let list = format!("{OPEN}{}{}", r.line("doc", "写文档"), r.line("pdf", "读 PDF😀"));
    let row = field(&r.row(s), &["context"]);
    assert!(row.contains(&list) && !row.contains(CHANGED) && row.matches(OPEN).count() == 1 && r.known(s) == was, "{row}");
    let s = r.reopen(s);
    assert_eq!(r.known(s), was);
    r.talk(s, "没有变");
    assert_eq!((lists(&fake), last(&fake).contains(CHANGED)), (1, false));
    std::fs::remove_dir_all(r.dir.join("skills")).unwrap();
    r.talk(s, "没有了");
    assert!(last(&fake).contains(NONE));
    assert!(r.compact(s));
    let row = field(&r.row(s), &["context"]);
    assert!(!row.contains(NONE) && !row.contains(OPEN) && !row.contains("skills-changed"), "{row}");
    r.talk(s, "还是没有");
    assert_eq!((lists(&fake), last(&fake).contains(NONE)), (0, false));
}

/// 留着的几行里带过新的一份：换掉的那几行里的是旧的，压完不会当成带过的是它，下一句不用再带。
#[test]
fn a_newer_list_in_the_kept_lines_still_counts() {
    let fake = serve(|_, _| Canned::whole(pondered("好😀")));
    let mut r = Rig::skilled("kn-tail", &fake);
    keep_nothing();
    let s = r.new_session();
    r.talk(s, &"头一句很长😀".repeat(200));
    let old = r.known(s);
    r.teach("doc", "写文档");
    r.talk(s, "变了");
    let was = r.known(s);
    assert_ne!(was, old);
    opt::TAIL_TOKENS.set(1500);
    assert!(r.compact(s));
    let row = field(&r.row(s), &["context"]);
    assert!(row.contains("- pdf: ") && !row.contains("- doc: "), "换掉的只有头一句：{row}");
    assert_eq!(r.known(s), was);
    let n = lists(&fake);
    r.talk(s, "没有变");
    assert_eq!((lists(&fake), last(&fake).as_str()), (n, "没有变"));
}

/// 上下文里多半是要照抄的记忆、列表：压了也短不了多少，说出来的长度也是这样算的。
#[test]
fn what_is_copied_again_counts_in_the_length_after_compacting() {
    let fake = serve(|_, _| Canned::whole(pondered("好😀")));
    let mut r = Rig::skilled("kn-poor", &fake);
    keep_nothing();
    let s = r.new_session();
    (0..60).for_each(|i| r.teach(&format!("s{i}"), &"很长的说明".repeat(60)));
    r.talk(s, "短😀");
    assert!(r.compact(s));
    let said: Vec<u64> = r.seen.iter().rfind(|l| l.starts_with("0 compacted ")).unwrap().rsplitn(3, ' ').take(2).map(|n| n.parse().unwrap()).collect();
    assert!(said[0] < said[1] && said[0] * 10 > said[1] * 9, "{said:?}");
}

/// 该是文件的地方是没有人写的管道、目录、读不了的、指向自己的链接、读不完的设备：读的线程一样都不等，话照样发出去，别的技能照样列着。
#[test]
fn what_is_not_a_file_never_holds_the_words() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::skilled("kn-odd", &fake);
    r.core.conf.memory = Some(".testhost");
    let (dir, sh) = (r.dir.clone(), |cmd: &str, at: &std::path::Path| {
        assert!(std::process::Command::new("sh").args(["-c", cmd, "sh"]).arg(at).status().unwrap().success(), "{cmd} {at:?}");
    });
    let kinds = ["mkfifo \"$1\"", "mkdir \"$1\"", "echo x > \"$1\"; chmod 0 \"$1\"", "ln -s \"$1\" \"$1\"", "ln -s /dev/zero \"$1\"", "ln -s /dev/ptmx \"$1\""];
    std::fs::create_dir_all(dir.join("data/memory")).unwrap();
    for kind in kinds {
        for (at, whole) in [("data/memory/MEMORY.md", false), ("skills/odd/SKILL.md", false), ("skills/odd", false), ("data/memory", true), ("skills", true)] {
            let at = dir.join(at);
            // 整个文件夹换掉的，原来的先放在一边。
            let aside = dir.join("aside");
            if whole {
                std::fs::rename(&at, &aside).unwrap();
            }
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            sh(kind, &at);
            let (s, was) = (r.new_session(), std::time::Instant::now());
            r.talk(s, "说一句，结尾是中文😀");
            let said = last(&fake);
            assert!(was.elapsed().as_secs() < 5 && said.contains("(empty") && said.ends_with("说一句，结尾是中文😀"), "{kind} {at:?} {said}");
            assert_eq!(said.contains("- pdf: 读 PDF😀 ("), at != dir.join("skills"), "{kind} {at:?} {said}");
            sh("rm -r -- \"$1\"", &at);
            if whole {
                std::fs::rename(&aside, &at).unwrap();
            } else if at.ends_with("SKILL.md") {
                std::fs::remove_dir(at.parent().unwrap()).unwrap();
            }
        }
    }
}

/// 自己打开了的，也用家目录里别的程序共用的那一处；同名的用自己的。
#[test]
fn the_shared_folder_is_used_only_when_turned_on() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = Rig::skilled("kn-agents", &fake);
    let home = r.dir.join("家");
    let get: Option<fsx::Var> = Some(|k| (k == "HOME").then(|| test_home()));
    r.core.conf.env = get;
    *HOME.lock().unwrap() = home.clone().into_os_string();
    for (name, about) in [("pdf", "别处的"), ("web", "共用的😀")] {
        std::fs::create_dir_all(home.join(".agents/skills").join(name)).unwrap();
        std::fs::write(home.join(".agents/skills").join(name).join("SKILL.md"), format!("---\nname: {name}\ndescription: {about}\n---\n")).unwrap();
    }
    let s = r.new_session();
    r.talk(s, "默认😀");
    assert!(!last(&fake).contains("共用的"));
    opt::AGENTS_DIR.set(1);
    r.talk(s, "打开了");
    let said = last(&fake);
    opt::AGENTS_DIR.set(0);
    assert!(said.contains(&format!("{OPEN}{}- web: 共用的😀 (", r.line("pdf", "读 PDF😀"))) && !said.contains("别处的"), "{said}");
}

static HOME: std::sync::Mutex<std::ffi::OsString> = std::sync::Mutex::new(std::ffi::OsString::new());

fn test_home() -> std::ffi::OsString {
    HOME.lock().unwrap().clone()
}
