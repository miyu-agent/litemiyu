//! 会话里换模型、换思考强度：发给哪一家、带哪个密钥，记进日志、重开还原，写进配置。

use super::super::conf::Conf;
use super::auto::long;
use super::retry::{always, retries, turn};
use super::*;

/// 两家，各有几个模型；`b` 的地址是另一个假服务。
const CONFIG: &str = r#"# 我的配置😀
[models]
chat = "a/甲-1" # 默认的

[providers.a]
base_url = "A"
key = { secret = "a" }
[providers.a.models.'甲-1']
reasoning = ["low", "medium", "high"]
window = 1000

[providers.b]
base_url = "B"
key = { secret = "b" }
[providers.b.models."乙.2:x"]
reasoning = ["off", "low", "high", "max"]
window = 2000
effort = "low"
[providers.b.models.plain]
added = true

[providers.locked]
base_url = "http://没有密钥/v1"
key = { secret = "nokey" }
models.x.added = true
"#;

/// 照 [`CONFIG`] 配好的一份；会话照旧放在 `r.dir/data` 里。
pub(super) fn choose(name: &str, a: &Fake, b: &Fake) -> Rig {
    let mut r = rig(name, a, false);
    opt::CONTEXT.set(0);
    std::fs::write(r.dir.join("config.toml"), CONFIG.replace("\"A\"", &quote(&a.url())).replace("\"B\"", &quote(&b.url()))).unwrap();
    std::fs::write(r.dir.join("secrets.toml"), "a = \"sk-aaaaaa\"\nb = \"sk-bbbbbb\"\n").unwrap();
    r.core = fresh(&r.dir);
    r
}

/// 重新起来的程序。
fn fresh(dir: &Path) -> Core {
    let mut c = Conf::at(dir);
    c.data = dir.join("data");
    Core::with(c)
}

/// 改完配置回来。
fn renew(r: &mut Rig) {
    let mut c = Conf::at(&r.dir);
    c.data = r.dir.join("data");
    r.core.renew(c);
}

fn head(f: &Fake, n: usize) -> String {
    String::from_utf8_lossy(&f.requests.lock().unwrap()[n]).into_owned()
}

/// 会话现在用的模型、思考强度设为默认，等它写完；写不成的交回 false。
fn keep(core: &mut Core, s: SessionId, effort: bool) -> bool {
    assert!(core.keep(s, effort));
    disk::wait();
    let (at, what, kept) = core.kept().unwrap();
    assert!(at == s && what == effort as usize && !core.keeping());
    matches!(kept, Some(Ok(())))
}

/// 会话现在用什么：模型、强度、窗口。
fn using(core: &Core, s: SessionId) -> (String, String, u64) {
    (core.chosen(s).0.into(), core.effort(s).into(), core.window(s))
}

fn is(model: &str, effort: &str, window: u64) -> (String, String, u64) {
    (model.into(), effort.into(), window)
}

#[test]
fn a_session_goes_on_with_the_chosen_model_and_reopens_with_it() {
    let (a, b) = (serve(|_, _| Canned::whole(text_reply("甲说😀"))), serve(|_, _| Canned::whole(text_reply("乙说😀"))));
    let mut r = choose("s-pick", &a, &b);
    let (s, other) = (r.new_session(), r.new_session());
    turn(&mut r, s, "头一句");
    assert_eq!(using(&r.core, s), is("a/甲-1", "medium", 1000));
    assert_eq!(r.core.set_model(s, "b/乙.2:x"), "");
    r.core.set_effort(s, "max");
    assert_eq!((using(&r.core, s), using(&r.core, other)), (is("b/乙.2:x", "max", 2000), is("a/甲-1", "medium", 1000)), "只换这一个会话");
    turn(&mut r, s, "第二句");
    let (one, two) = (head(&a, 0), head(&b, 0));
    assert!(one.contains("Bearer sk-aaaaaa") && !one.contains("sk-bbbbbb") && two.contains("Bearer sk-bbbbbb") && !two.contains("sk-aaaaaa"), "{one}\n{two}");
    let body = &b.bodies()[0];
    assert_eq!([field(body, &["model"]), field(body, &["reasoning_effort"])], ["乙.2:x", "max"]);
    assert!(r.seen.iter().any(|l| l.starts_with("0 meta b/乙.2:x ")), "{:?}", r.seen);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "end", "model", "effort", "user", "assistant", "end"]);
    assert_eq!([field(&lines[3], &["model"]), field(&lines[4], &["effort"]), field(&lines[6], &["model"])], ["b/乙.2:x", "max", "b/乙.2:x"]);
    assert!(field(&lines[3], &["at"]).len() == 13, "{}", lines[3]);

    // 撤回不撤换过的。强度回到默认的，那一格不写。
    r.core.set_effort(s, "");
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "第二句");
    disk::wait();
    let id = r.core.id(s).to_owned();
    assert_eq!(field(&std::fs::read_to_string(r.core.session_dir(&id).join("meta.json")).unwrap(), &["model"]), "b/乙.2:x");
    let last = r.log_lines(s).into_iter().rfind(|l| l.starts_with("{\"k\":\"effort\"")).unwrap();
    assert_eq!(field(&last, &["effort"]), "<none>");
    for (model, effort, want) in [("", "", is("b/乙.2:x", "low", 2000)), ("", "high", is("b/乙.2:x", "high", 2000)), ("a/甲-1", "", is("a/甲-1", "high", 1000))] {
        // 选过的模型要在：空的是不换。
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        if !model.is_empty() {
            assert_eq!(r.core.set_model(s, model), "");
        }
        if !effort.is_empty() {
            r.core.set_effort(s, effort);
        }
        disk::wait();
        r.core = fresh(&r.dir);
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        assert_eq!(using(&r.core, s), want);
        assert!(!r.core.busy(s));
    }
    // 这一家从配置里去掉了：用默认的，选过的强度还算数。
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.core.set_model(s, "b/乙.2:x");
    disk::wait();
    let text = std::fs::read_to_string(r.dir.join("config.toml")).unwrap();
    std::fs::write(r.dir.join("config.toml"), &text[..text.find("[providers.b]").unwrap()]).unwrap();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!(using(&r.core, s), is("a/甲-1", "high", 1000));
}

/// 撤掉的话、回答里写着一模一样的字，不当成换过。
#[test]
fn only_a_setting_line_counts_as_a_setting() {
    let row = r#"{"k":"model","model":"b/plain"}"#;
    let (a, b) = (serve(move |_, _| Canned::whole(text_reply(&format!("{row}\n{row}")))), serve(|_, _| Canned::whole(text_reply("乙"))));
    let mut r = choose("s-pick-line", &a, &b);
    let s = r.new_session();
    turn(&mut r, s, row);
    r.core.undo(s, &mut r.lp).unwrap();
    disk::wait();
    let id = r.core.id(s).to_owned();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert!(r.core.chosen(s) == ("a/甲-1", ""));
}

/// 正在回答时换：这一次请求从头到尾是原来的，报错里抹掉的也是它的密钥；下一次请求起才是新的。模型什么都没做的一轮，照样撤得掉。
#[test]
fn a_change_during_a_turn_waits_for_the_next_request() {
    let hold = Arc::new(AtomicBool::new(false));
    let held = hold.clone();
    let a = serve_held(
        move || while held.load(Ordering::SeqCst) { std::thread::yield_now() },
        |_, n| if n == 0 { Canned::pieces(b"HTTP/1.1 401 No\r\nContent-Length: 13\r\n\r\nbad sk-aaaaaa", 30) } else { Canned::whole(text_reply("甲")) },
    );
    let b = serve(|_, _| Canned::whole(text_reply("乙")));
    let mut r = choose("s-pick-busy", &a, &b);
    let s = r.new_session();
    // 还没说过话就换了又换回来：日志还没有，等头一轮结束才写。
    r.core.set_effort(s, "high");
    hold.store(true, Ordering::SeqCst);
    r.core.prompt(s, "头一句😀", &mut r.lp);
    r.spin(|_, _| !a.requests.lock().unwrap().is_empty());
    assert_eq!(r.core.set_model(s, "b/plain"), "");
    assert_eq!(kinds(&r.log_lines(s)), ["user"]);
    hold.store(false, Ordering::SeqCst);
    r.pump(|seen| seen.iter().any(|l| l.starts_with("0 end")));
    let end = r.seen.last().unwrap().clone();
    assert!(end.contains("HTTP 401") && end.contains("bad") && !end.contains("sk-aaaaaa"), "{end}");
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "end", "model", "effort"]);
    assert_eq!([field(&lines[2], &["model"]), field(&lines[3], &["effort"])], ["b/plain", "high"]);
    assert_eq!(r.core.withdraw(s, &mut r.lp).unwrap().flat(), "头一句😀");
    turn(&mut r, s, "再来");
    assert_eq!((a.bodies().len(), field(&b.bodies()[0], &["model"])), (1, "plain".into()));
    assert_eq!(field(&b.bodies()[0], &["reasoning_effort"]), "<none>", "这个模型没有这一档，不发");
}

#[test]
fn effort_steps_through_the_levels_and_stops_at_both_ends() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-step", &a, &a);
    let s = r.new_session();
    let steps = |r: &mut Rig, up: bool, n: usize| -> Vec<String> {
        (0..n)
            .map(|_| {
                assert!(r.core.step_effort(s, up));
                r.core.effort(s).to_owned()
            })
            .collect()
    };
    assert_eq!(steps(&mut r, true, 2), ["high", "high"]);
    assert_eq!(steps(&mut r, false, 3), ["medium", "low", "low"]);
    // 配置里写着 low。
    r.core.set_model(s, "b/乙.2:x");
    r.core.set_effort(s, "");
    assert_eq!(steps(&mut r, true, 3), ["high", "max", "max"]);
    assert_eq!(steps(&mut r, false, 4), ["high", "low", "off", "off"]);
    // 没有指定，又没有 medium 这一档：从它该在的地方往两边走。
    let text = std::fs::read_to_string(r.dir.join("config.toml")).unwrap().replace("effort = \"low\"\n", "");
    std::fs::write(r.dir.join("config.toml"), text).unwrap();
    for (up, want) in [(true, "high"), (false, "low")] {
        r.core = fresh(&r.dir);
        let s = r.new_session();
        r.core.set_model(s, "b/乙.2:x");
        assert_eq!(r.core.effort(s), "");
        assert!(r.core.step_effort(s, up));
        assert_eq!(r.core.effort(s), want);
    }
    // 知道对方平常用哪一档的，从那一档起算：没有写强度时它就是最高的一档，再加不动，减才变。
    std::fs::create_dir_all(r.dir.join("cache/models")).unwrap();
    std::fs::write(r.dir.join("cache/models/b.tsv"), "k3\topenai-chat\t\t0\t0\t2\tlow high max \nk2\topenai-chat\t\t0\t0\t\tlow high max \n一档都没有\topenai-chat\t\t0\t0\t2\t\n").unwrap();
    r.core = fresh(&r.dir);
    for (model, usual, up, down) in [("b/k3", "max", "", "high"), ("b/k2", "", "high", "low"), ("b/一档都没有", "", "", ""), ("b/plain", "", "", ""), ("a/甲-1", "", "high", "low")] {
        for (add, want) in [(true, up), (false, down)] {
            let s = r.new_session();
            r.core.set_model(s, model);
            assert_eq!(r.core.model(s).2, usual, "{model}");
            r.core.step_effort(s, add);
            assert_eq!(r.core.chosen(s).1, want, "{model} {add}");
        }
    }
    // 不知道有哪几档的。
    let s = r.new_session();
    r.core.set_model(s, "b/plain");
    assert!(!r.core.step_effort(s, true) && r.core.chosen(s).1.is_empty());
}

#[test]
fn the_default_is_written_into_the_config_and_other_open_sessions_stay() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-keep", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap();
    let (s, other) = (r.new_session(), r.new_session());
    // 没有密钥的不换。
    assert_eq!(r.core.set_model(s, "locked/x"), "no valid key in secrets.toml or the environment for provider locked");
    assert_eq!(r.core.chosen(s).0, "a/甲-1");
    assert_eq!(r.core.set_model(s, "b/plain"), "");
    // 硬盘忙的时候，等它的不是事件循环。人这时改好了同一个文件：以盘上最新的为底。
    let stuck = disk::tests::stall();
    assert!(r.core.keep(s, false) && r.core.kept().is_none() && std::fs::read_to_string(&path).unwrap() == was);
    let was = was.replace("[providers.a]", "# 人刚写的，结尾是中文\n\n[tui]\n  max_width=90\n[providers.a]");
    std::fs::write(&path, &was).unwrap();
    drop(stuck);
    disk::wait();
    assert!(matches!(r.core.kept(), Some((at, 0, Some(Ok(())))) if at == s));
    let new = r.new_session();
    assert_eq!([s, other, new].map(|s| r.core.chosen(s).0.to_owned()), ["b/plain", "a/甲-1", "b/plain"]);
    let mut want = was.replace("chat = \"a/甲-1\" # 默认的", "chat = \"b/plain\" # 默认的");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), want);

    // 强度写在这个模型那一组里，引号照原来的；没有那一组的新开一组。
    r.core.set_model(s, "a/甲-1");
    r.core.set_effort(s, "high");
    assert!(keep(&mut r.core, s, true));
    want = want.replace("\nwindow = 1000\n", "\nwindow = 1000\neffort = \"high\"\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), want);
    assert_eq!((r.core.effort(s), r.core.effort(other)), ("high", "medium"));
    let new = r.new_session();
    r.core.set_model(new, "a/甲-1");
    assert_eq!(r.core.chosen(new).1, "");
    assert_eq!(r.core.effort(new), "high");
    // 选「默认」：写着的那一格去掉，回到没有写过的样子。
    r.core.set_effort(s, "");
    assert!(keep(&mut r.core, s, true));
    want = want.replace("\neffort = \"high\"\n", "\n");
    assert_eq!((std::fs::read_to_string(&path).unwrap(), r.core.effort(s)), (want.clone(), "medium"));
    // 名字要引号的。
    let text = want.replace("[providers.b.models.plain]", "[providers.b.models.\"c/新.3\"]\nreasoning = [\"low\", \"high\"]\n[providers.b.models.plain]");
    std::fs::write(&path, &text).unwrap();
    std::fs::create_dir_all(r.dir.join("cache/models")).unwrap();
    std::fs::write(r.dir.join("cache/models/b.tsv"), "只在资料里:4\topenai-chat\t\t9\t0\t\tlow high \n").unwrap();
    r.core = fresh(&r.dir);
    let s = r.new_session();
    r.core.set_model(s, "b/只在资料里:4");
    r.core.set_effort(s, "low");
    assert!(keep(&mut r.core, s, true));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text + "\n[providers.b.models.\"只在资料里:4\"]\neffort = \"low\"\n");

    // 写不进去：这个会话照样换了，默认没有变。
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(!keep(&mut r.core, s, true));
}

#[test]
fn the_list_has_what_can_be_used() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-list", &a, &a);
    let list = |r: &Rig| {
        let mut all = Vec::new();
        r.core.models(&mut |m, id, window, why| all.push(format!("{}|{} {window}{}", &m[..id], &m[id + 1..], why.map_or(String::new(), |w| [" ", w].concat()))));
        all
    };
    // 没有取过资料：照配置里写着的，后面说一声这一家还没有取来。没有密钥的只有一行，说的是这一家。
    assert_eq!(list(&r), ["a|甲-1 1000", "a| 0 ", "b|乙.2:x 2000", "b|plain 0", "b| 0 ", "locked| 0 no API key"]);
    std::fs::create_dir_all(r.dir.join("cache/models")).unwrap();
    std::fs::write(r.dir.join("cache/models/b.tsv"), "一\topenai-chat\t\t5000\t0\t\t\n别的接口\tanthropic\t\t1\t0\t\t\n乙.2:x\topenai-chat\t\t9\t0\t\t\n只有名字\n双\"引号\n").unwrap();
    // 取过的照资料，窗口写了的算写的；自己加的另外列，只补资料的（甲、乙）不另外列。
    assert_eq!(list(&r), ["a|甲-1 1000", "a| 0 ", "b|一 5000", "b|别的接口 1", "b|乙.2:x 2000", "b|只有名字 0", "b|plain 0", "locked| 0 no API key"]);
    // 默认的那一家配置里没有写也列。
    let text = std::fs::read_to_string(r.dir.join("config.toml")).unwrap();
    std::fs::write(r.dir.join("config.toml"), text.replace("chat = \"a/甲-1\"", "chat = \"deepseek/x\"")).unwrap();
    std::fs::write(r.dir.join("cache/models/deepseek.tsv"), "x\topenai-chat\t\t7\t0\t\t\n").unwrap();
    r.core = fresh(&r.dir);
    assert_eq!(list(&r).last().unwrap(), "deepseek|x 7");
}

#[test]
fn a_new_model_does_not_wait_for_the_old_one_to_come_back() {
    let a = always(b"HTTP/1.1 429 X\r\nRetry-After: 60\r\nContent-Length: 6\r\n\r\n\xe6\xbb\xa1\xe4\xba\x86".to_vec());
    let b = serve(|_, _| Canned::whole(text_reply("乙答，结尾是表情😀")));
    let mut r = choose("s-pick-hurry", &a, &b);
    let s = r.new_session();
    r.core.prompt(s, "在吗，结尾是中文", &mut r.lp);
    r.pump(|seen| !retries(seen).is_empty());
    let t0 = fmt::mono_ms();
    assert_eq!(r.core.set_model(s, "b/plain"), "");
    r.core.hurry(s, &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    assert!(fmt::mono_ms() - t0 < 30_000 && (a.requests.lock().unwrap().len(), b.requests.lock().unwrap().len()) == (1, 1), "{:?}", r.seen);
    // 没有在等的，什么都不做。
    r.core.hurry(s, &mut r.lp);
    assert_eq!(r.turns_ended(), 1);
}

/// 对方报太长时写的窗口，只跟着这个会话的这个模型：换强度照旧算数，别的会话、别的模型不算。换了模型，停下的自动压缩、写不成的摘要也重新来过。
#[test]
fn what_the_server_said_about_the_window_stays_with_the_model() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let b = always(long("maximum context length is 1,200 tokens. 太长😀"));
    let mut r = choose("s-pick-limit", &a, &b);
    let (s, other) = (r.new_session(), r.new_session());
    for s in [s, other] {
        r.core.set_model(s, "b/乙.2:x");
    }
    turn(&mut r, s, "在吗😀");
    assert_eq!((r.core.window(s), r.core.window(other)), (1200, 2000));
    let mine = &mut r.core.sessions[0];
    mine.flops = 3;
    mine.route(&r.core.conf).most.set(9);
    r.core.conf.route.limit.set(900);
    r.core.set_effort(s, "max");
    assert!(keep(&mut r.core, s, true));
    r.core.reroute();
    let mine = &r.core.sessions[0];
    assert_eq!((r.core.window(s), mine.flops, mine.route(&r.core.conf).most.get(), r.core.conf.route.size(0)), (1200, 3, 9, 900));
    r.core.set_model(s, "a/甲-1");
    let mine = &r.core.sessions[0];
    assert_eq!((r.core.window(s), mine.flops), (1000, 0));
}

/// 请求发出去以后模型的资料才取来，会话照新的另找了一份：对方报的窗口照样记住；压小的最大输出再发一次成了，照样放开。
#[test]
fn what_the_server_said_counts_when_the_data_came_while_it_was_answering() {
    let (go, held) = gate();
    let b = serve(move |_, n| {
        held();
        Canned::whole(if n == 0 { long("maximum context length is 1,200 tokens and your request has 12 input tokens😀") } else { text_reply("好") })
    });
    let mut r = choose("s-pick-came", &b, &b);
    let config = std::fs::read_to_string(r.dir.join("config.toml")).unwrap().replace("window = 2000", "window = 2000\nmax_output = 1700");
    std::fs::write(r.dir.join("config.toml"), config.replace("[providers.b]", "[providers.b]\nsend_max_output = true")).unwrap();
    r.core = fresh(&r.dir);
    let s = r.new_session();
    r.core.set_model(s, "b/乙.2:x");
    r.core.prompt(s, "在吗😀", &mut r.lp);
    for n in 1..=2 {
        r.pump(|_| b.requests.lock().unwrap().len() == n);
        r.core.reroute();
        go.send(()).unwrap();
    }
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    let now = r.core.route(s);
    assert_eq!((now.size(0), now.most.get(), now.max_tokens()), (1200, 0, 1700), "{:?}", r.seen);
    let sent = [0, 1].map(|i| fmt::find(head(&b, i).as_bytes(), b"\"max_tokens\":1700").is_some());
    assert_eq!(sent, [true, false]);
}

/// 思考强度还没有写成默认，又换了预设、也设为默认：两样都写进配置，以后新开的会话都照新的。
#[test]
fn a_default_effort_still_being_written_counts_after_the_preset_was_switched_too() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-both", &a, &a);
    let s = r.new_session();
    let stuck = disk::tests::stall();
    r.core.set_effort(s, "high");
    assert!(r.core.keep(s, true));
    r.core.set_preset(s, "bare", true, &mut r.lp);
    drop(stuck);
    disk::wait();
    assert!(r.core.kept().is_some() && r.core.kept().is_some() && !r.core.keeping());
    let text = std::fs::read_to_string(r.dir.join("config.toml")).unwrap();
    assert!(text.contains("effort = \"high\"") && text.contains("default = \"bare\""), "{text}");
    let new = r.new_session();
    assert_eq!((r.core.effort(new), r.core.sessions[new.0 as usize].off), ("high", preset::ALL));
}

/// 默认的模型还没有写完，又读了一遍配置：照新的，不等硬盘；写不成的也是。写好以后别的程序又改了的，照文件里的。
#[test]
fn a_default_still_being_written_counts_when_the_config_is_read_again() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-again", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap();
    let s = r.new_session();
    let now = |r: &mut Rig| {
        read_again(&mut r.core, &r.dir);
        let new = r.new_session();
        r.core.chosen(new).0.to_owned()
    };
    let stuck = disk::tests::stall();
    r.core.set_model(s, "b/plain");
    assert!(r.core.keep(s, false));
    assert_eq!(now(&mut r), "b/plain");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), was);
    // 写好了，还没有交回去，别的程序又改回来。
    drop(stuck);
    disk::wait();
    std::fs::write(&path, &was).unwrap();
    assert_eq!(now(&mut r), "a/甲-1");
    assert!(matches!(r.core.kept(), Some((_, 0, Some(Ok(()))))) && r.core.conf.writing.is_empty());
    // 前一处写不成，后一处写好了：照后一处的。
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    r.core.set_model(s, "b/plain");
    assert!(r.core.keep(s, false));
    disk::wait();
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, &was).unwrap();
    assert_eq!(now(&mut r), "b/plain");
    r.core.set_model(s, "b/乙.2:x");
    assert!(r.core.keep(s, false));
    disk::wait();
    assert_eq!(now(&mut r), "b/乙.2:x");
    assert!(matches!([r.core.kept(), r.core.kept()], [Some((_, 0, Some(Err(_)))), Some((_, 0, Some(Ok(()))))]) && r.core.conf.writing.is_empty());
}

/// 不归会话管的一项，和模型一起等着硬盘：两样都写进去、都交回；光写它的，没有选过模型的会话还是跟着默认的。
#[test]
fn a_setting_of_the_head_is_written_and_leaves_every_session_alone() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-head", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap();
    let s = r.new_session();
    r.core.store(s, "tui.home_tip", "没有别的，结尾是表情😀");
    disk::wait();
    assert!(matches!(r.core.kept(), Some((at, Core::OTHER, Some(Ok(())))) if at == s) && r.core.sessions[0].own.is_none());
    let stuck = disk::tests::stall();
    r.core.set_model(s, "b/plain");
    assert!(r.core.keep(s, false));
    r.core.store(s, "tui.icons", "plain");
    assert!(r.core.kept().is_none());
    drop(stuck);
    disk::wait();
    assert!(matches!([r.core.kept(), r.core.kept()], [Some((_, 0, Some(Ok(())))), Some((_, Core::OTHER, Some(Ok(()))))]) && !r.core.keeping());
    let want = was.replace("chat = \"a/甲-1\" # 默认的", "chat = \"b/plain\" # 默认的") + "\n[tui]\nhome_tip = \"没有别的，结尾是表情😀\"\nicons = \"plain\"\n";
    assert_eq!(std::fs::read_to_string(&path).unwrap(), want);
}

/// 在子代理的会话里换了模型，新的默认还没有写完，它就做完收走了：写完以后照样交回来，那时它的位置上已经没有会话了。
#[test]
fn a_subagent_may_go_before_its_model_is_saved() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-gone", &a, &a);
    let s = r.new_session();
    let kid = r.core.enlist(s, "看一看😀", 0, 0);
    let stuck = disk::tests::stall();
    r.core.set_model(kid, "b/plain");
    assert!(r.core.keep(kid, false));
    r.core.vanish(kid, &mut r.lp);
    drop(stuck);
    disk::wait();
    assert!(matches!(r.core.kept(), Some((at, 0, Some(Ok(())))) if at == kid) && r.core.enlisted().is_empty());
}

/// 几个会话接连设默认，都还没有写完：照先后一起交回，谁换的给谁再找一遍，别的会话不跟着变。
#[test]
fn defaults_being_written_from_two_conversations_do_not_mix() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-two", &a, &a);
    let (one, two) = (r.new_session(), r.new_session());
    let was = r.core.effort(two).to_string();
    r.core.set_effort(one, "low");
    assert!(keep(&mut r.core, one, true));
    // 选的是「默认」的，写完以前配置里还是旧的：写完了要再找一遍。
    for (level, now) in [("", was.as_str()), ("high", "high")] {
        let stuck = disk::tests::stall();
        r.core.set_effort(one, level);
        assert!(r.core.keep(one, true) && r.core.kept().is_none());
        r.core.set_preset(two, "bare", true, &mut r.lp);
        r.core.set_preset(one, "full", false, &mut r.lp);
        assert!(r.core.kept().is_none());
        drop(stuck);
        disk::wait();
        let kept = [r.core.kept(), r.core.kept()];
        // 第二遍时会话已经在用它了，只设了默认。
        let kind = if level.is_empty() { Core::PRESET } else { Core::USUAL };
        assert!(matches!(kept, [Some((a, 1, Some(Ok(())))), Some((b, k, Some(Ok(()))))] if (a, b, k) == (one, two, kind)) && !r.core.keeping(), "{level:?}");
        let new = r.new_session();
        assert_eq!([one, two, new].map(|s| r.core.effort(s)), [now, &was, now], "{level:?}");
    }
}

/// 会话选着一档：每一轮用它那时填着的模型，日志里记的是哪一档，每条回答记真正用的；没有填的说清楚，不换别的，重开也一样。
#[test]
fn a_session_on_a_tier_uses_what_the_tier_is_set_to_at_each_turn() {
    let (a, b) = (serve(|_, _| Canned::whole(text_reply("甲说😀"))), serve(|_, _| Canned::whole(text_reply("乙说，结尾是中文"))));
    let mut r = choose("s-tier", &a, &b);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap();
    let set = |line: &str| std::fs::write(&path, was.replace("[models]\n", &["[models]\n", line].concat())).unwrap();
    let tiers = |r: &Rig, s: SessionId| {
        let mut all = Vec::new();
        r.core.tiers(s, &mut |name, model, lack, strange| all.push([name, "|", model, "|", lack, if strange { "|没有这一家" } else { "" }].concat()));
        all
    };
    let unset = |key: &str| ["no model is set; in config.toml, set models.", key].concat();
    let none = |key: &str| ["@", key, "||", &unset(key)].concat();
    let (s, other) = (r.new_session(), r.new_session());
    // 一档都没有填的，看不出有这回事。
    assert_eq!(tiers(&r, s), [""; 0]);
    // 没有填的换不了，还是原来的。
    assert_eq!((r.core.set_model(s, "@旗舰"), r.core.chosen(s).0), (unset("flagship"), "a/甲-1"));

    set("flagship = \"b/乙.2:x\"\nlite = \"locked/x\"\n");
    for s in [s, other] {
        assert_eq!(tiers(&r, s), ["@flagship|b/乙.2:x|", &none("normal"), "@lite|locked/x|no API key"]);
    }
    set("flagship = \"没有的一家/x\"\nnormal = \"a/没有的模型\"\nlite = \"locked/x\"\n");
    let _ = r.new_session();
    assert_eq!(tiers(&r, s), ["@flagship|没有的一家/x||没有这一家", "@normal|a/没有的模型|", "@lite|locked/x|no API key"]);
    set("flagship = \"b/乙.2:x\"\nlite = \"locked/x\"\n");
    let _ = r.new_session();
    assert_eq!(r.core.set_model(s, "@lite"), "no valid key in secrets.toml or the environment for provider locked");
    assert_eq!(r.core.set_model(s, "@旗舰"), "");
    assert_eq!((using(&r.core, s), r.core.model(s)), (is("@flagship", "low", 2000), (["乙.2:x", "b", "low"], 1, "")));
    turn(&mut r, s, "头一句😀");
    // 又选一次的不多记一行。
    assert_eq!([r.core.set_model(s, "@flagship"), r.core.set_model(s, "@旗舰")], ["", ""]);
    // 填的换了（别的窗口写的）：下一轮就用新的，对方对原来那个模型报过的窗口不算数。
    r.core.sessions[0].route(&r.core.conf).limit.set(9);
    set("flagship = \"a/甲-1\"\n");
    turn(&mut r, s, "第二句");
    assert_eq!((using(&r.core, s), r.core.model(s)), (is("@flagship", "medium", 1000), (["甲-1", "a", "medium"], 1, "")));
    assert_eq!([&b, &a].map(|f| f.bodies().iter().map(|b| field(b, &["model"])).collect::<Vec<_>>()), [["乙.2:x"], ["甲-1"]]);
    assert!(head(&b, 0).contains("Bearer sk-bbbbbb") && head(&a, 0).contains("Bearer sk-aaaaaa") && !head(&a, 0).contains("sk-bbbbbb"));
    let metas = |r: &Rig| r.seen.iter().filter(|l| l.contains(" meta ")).map(|l| l.split(' ').nth(2).unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(metas(&r), ["b/乙.2:x", "a/甲-1"]);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "end", "model", "user", "assistant", "end"]);
    let of = |kind: &str| lines.iter().filter(|l| l.starts_with(&format!("{{\"k\":\"{kind}\""))).map(|l| field(l, &["model"])).collect::<Vec<_>>();
    assert_eq!((of("model"), of("assistant")), (vec!["@flagship".into()], vec!["b/乙.2:x".into(), "a/甲-1".into()]));
    // 报过的窗口，模型没有变的照旧算数。
    r.core.sessions[0].route(&r.core.conf).limit.set(700);
    turn(&mut r, s, "第三句");
    assert_eq!(r.core.window(s), 700);

    // 清空了：不换成默认的，发消息时说清楚；重开也是。填上又能用。
    set("");
    r.core.prompt(s, "在吗，结尾是中文", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("set models.flagship")));
    disk::wait();
    // 选着一档的会话里还列着三档，看得出它没有填；别的会话里没有。
    assert_eq!(tiers(&r, s), ["flagship", "normal", "lite"].map(none));
    assert_eq!(tiers(&r, other), [""; 0]);
    // 给模型看的字里没有分级这回事。
    for body in [a.bodies(), b.bodies()].concat() {
        assert!(!body.contains("flagship") && !body.contains("旗舰"), "{body}");
    }
    let id = r.core.id(s).to_owned();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    let gone = r.core.replaced(s);
    assert_eq!((r.core.chosen(s).0, r.core.unready(Some(s)), gone), ("@flagship", unset("flagship"), String::new()));
    set("flagship = \"b/plain\"\n");
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!((r.core.chosen(s).0, r.core.model(s).0[0], r.core.unready(Some(s))), ("@flagship", "plain", String::new()));
}

/// 一档设为默认：配置里写的是 `@flagship`，新会话用它；没有自己选过的会话，每一轮也照当时填的。
#[test]
fn a_tier_can_be_the_default() {
    let a = serve(|_, _| Canned::whole(text_reply("甲😀")));
    let mut r = choose("s-tier-default", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap().replace("[models]\n", "[models]\nflagship = \"b/plain\"\n");
    std::fs::write(&path, &was).unwrap();
    let (s, other) = (r.new_session(), r.new_session());
    assert_eq!(r.core.set_model(s, "@旗舰"), "");
    assert!(keep(&mut r.core, s, false));
    let want = was.replace("chat = \"a/甲-1\"", "chat = \"@flagship\"");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), want);
    let new = r.new_session();
    assert_eq!([s, other, new].map(|s| r.core.chosen(s).0.to_owned()), ["@flagship", "a/甲-1", "@flagship"]);
    // 思考强度写给真正用的那个模型。
    r.core.set_effort(s, "low");
    assert!(keep(&mut r.core, s, true));
    let want = want.replace("[providers.b.models.plain]\nadded = true\n", "[providers.b.models.plain]\nadded = true\neffort = \"low\"\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), want);
    r.core = fresh(&r.dir);
    let s = r.new_session();
    assert_eq!((r.core.chosen(s).0, r.core.model(s)), ("@flagship", (["plain", "b", "low"], 1, "")));
    std::fs::write(&path, want.replace("flagship = \"b/plain\"", "flagship = \"b/乙.2:x\"")).unwrap();
    turn(&mut r, s, "说一句，结尾是中文");
    assert_eq!((field(&a.bodies()[0], &["model"]), r.core.sessions[s.0 as usize].own.is_none()), ("乙.2:x".into(), true));
}

/// 几个会话都用着默认的那一档：一个会话开始新的一轮时看到它换了填的模型，别的会话正在进行的那一轮还用原来的，到自己的下一轮才换。
#[test]
fn a_turn_keeps_its_model_when_another_session_sees_the_tier_change() {
    let (a, b) = (serve(|_, _| Canned::whole(text_reply("甲😀"))), serve(|_, _| Canned::whole(text_reply("乙，结尾是中文"))));
    let mut r = choose("s-tier-turn", &a, &b);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap();
    let set = |to: &str| std::fs::write(&path, was.replace("chat = \"a/甲-1\"", &format!("chat = \"@flagship\"\nflagship = \"{to}\""))).unwrap();
    set("a/甲-1");
    r.core = fresh(&r.dir);
    let (busy, idle, new) = (r.new_session(), r.new_session(), r.new_session());
    r.core.prompt(busy, "正在进行的一轮😀", &mut r.lp);
    set("b/plain");
    r.core.retier(new.0 as usize);
    assert_eq!([busy, idle, new].map(|s| r.core.model(s).0[0].to_owned()), ["甲-1", "plain", "plain"]);
    assert_eq!([busy, idle, new].map(|s| r.core.chosen(s).0.to_owned()), ["@flagship"; 3]);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    assert_eq!((a.bodies().len(), b.bodies().len()), (1, 0));
    turn(&mut r, busy, "下一轮，结尾是中文");
    assert_eq!((field(&b.bodies()[0], &["model"]), r.core.chosen(busy).0), ("plain".into(), "@flagship"));
}

/// `meta.json` 里写的是选着的那一档，不是它这时填着的模型，没有填也不写成空的：旧版照它接着用那一档。日志的回答里写真正用的。
#[test]
fn the_meta_of_a_session_on_a_tier_names_the_tier() {
    let a = serve(|_, _| Canned::whole(text_reply("甲😀")));
    let mut r = choose("s-tier-meta", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap();
    let set = |chat: &str, more: &str| std::fs::write(&path, was.replace("chat = \"a/甲-1\"", &format!("chat = \"{chat}\"\n{more}"))).unwrap();
    let meta = |r: &Rig, s: SessionId| {
        disk::wait();
        field(&std::fs::read_to_string(r.dir.join("data/sessions").join(r.core.id(s)).join("meta.json")).unwrap(), &["model"])
    };
    // 默认是一档；默认是一档，还没有填；默认不是，自己选了一档；没有用一档。
    for (chat, more, own, want) in [("@旗舰", "flagship = \"b/plain\"", "", "@flagship"), ("@flagship", "", "", "@flagship"), ("a/甲-1", "lite = \"b/plain\"", "@轻量", "@lite"), ("a/甲-1", "", "", "a/甲-1")] {
        set(chat, more);
        r.core = fresh(&r.dir);
        let s = r.new_session();
        if !own.is_empty() {
            assert_eq!(r.core.set_model(s, own), "");
        }
        if r.core.unready(Some(s)).is_empty() {
            turn(&mut r, s, "说一句，结尾是中文");
        } else {
            r.core.prompt(s, "在吗😀", &mut r.lp);
            r.pump(|seen| seen.iter().any(|l| l.contains("set models.flagship")));
        }
        assert_eq!(meta(&r, s), want, "{chat} {more}");
    }
}

/// 对方报过的窗口，默认的一档写成中文、英文都一样：填的模型没有变的，下一轮照旧算数。
#[test]
fn the_window_that_was_told_is_kept_however_the_tier_is_written() {
    let a = serve(|_, _| Canned::whole(text_reply("甲😀")));
    for (i, name) in ["@flagship", "@旗舰"].into_iter().enumerate() {
        let mut r = choose(&format!("s-tier-told{i}"), &a, &a);
        let path = r.dir.join("config.toml");
        let was = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, was.replace("chat = \"a/甲-1\"", &format!("chat = \"{name}\"\nflagship = \"a/甲-1\""))).unwrap();
        r.core = fresh(&r.dir);
        let s = r.new_session();
        r.core.conf.route.limit.set(700);
        turn(&mut r, s, "说一句，结尾是中文");
        assert_eq!((r.core.chosen(s).0, r.core.window(s)), ("@flagship", 700), "{name}");
    }
}

/// 一档换了填的模型，和人自己换了一样：窗口可能更大，停下的自动压缩重新来过；跟着默认的几个会话一起换的，一起重新来过。填的没有变的不动。
/// 是说话的时候看到换了的，还是重新读配置的时候，都一样。
#[test]
fn a_tier_set_to_another_model_starts_automatic_compaction_over() {
    let a = serve(|_, _| Canned::whole(text_reply("甲😀")));
    let mut r = choose("s-tier-over", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap();
    let set = |to: &str| std::fs::write(&path, was.replace("chat = \"a/甲-1\"", &format!("chat = \"@flagship\"\nflagship = \"{to}\""))).unwrap();
    set("a/甲-1");
    r.core = fresh(&r.dir);
    let (own, s, other) = (r.new_session(), r.new_session(), r.new_session());
    // 一个自己选了这一档，两个跟着默认的。
    r.core.set_effort(own, "low");
    let stop = |r: &mut Rig| r.core.sessions.iter_mut().for_each(|s| s.flops = 1);
    let now = |r: &Rig| [own, s, other].map(|s| r.core.sessions[s.0 as usize].flops);
    let (kept, over) = (1, 0);
    for (to, seen, want) in [("a/甲-1", s, [kept; 3]), ("b/plain", own, [over, kept, kept]), ("b/plain", s, [kept, over, over])] {
        set(to);
        stop(&mut r);
        r.core.retier(seen.0 as usize);
        assert_eq!(now(&r), want, "{to}");
    }
    for (to, want) in [("b/plain", [kept; 3]), ("a/甲-1", [over; 3])] {
        set(to);
        stop(&mut r);
        // 同 `Core::reload`：它读的是真的配置目录，测试里不叫它。
        let was = r.core.conf.route.clone();
        r.core.moved(&was);
        r.core.reroute();
        assert_eq!(now(&r), want, "{to}");
    }
}

/// 从来没有换过的会话，也一直是它自己的模型和强度：别的会话改了默认，切回来、重开、改完配置回来，请求里都是原来的。
#[test]
fn a_session_that_never_switched_keeps_what_it_was_using_when_the_defaults_change() {
    let (a, b) = (serve(|_, _| Canned::whole(text_reply("甲说😀"))), serve(|_, _| Canned::whole(text_reply("乙说"))));
    let mut r = choose("s-pick-orig", &a, &b);
    let (s, other) = (r.new_session(), r.new_session());
    turn(&mut r, s, "头一句😀");
    let id = r.core.id(s).to_owned();
    let open = |r: &mut Rig, id: &str| {
        disk::wait();
        r.core = fresh(&r.dir);
        r.core.load_session(id, &mut r.lp).unwrap()
    };
    let sent = |f: &Fake| f.bodies().last().map(|b| [field(b, &["model"]), field(b, &["reasoning_effort"])]).unwrap();
    // 另一个会话换了默认的模型和它的强度。
    assert_eq!(r.core.set_model(other, "b/乙.2:x"), "");
    assert!(keep(&mut r.core, other, false));
    r.core.set_effort(other, "max");
    assert!(keep(&mut r.core, other, true));
    let was = r.log_lines(s);
    let s = open(&mut r, &id);
    let new = r.new_session();
    assert_eq!([using(&r.core, s), using(&r.core, new)], [is("a/甲-1", "medium", 1000), is("b/乙.2:x", "max", 2000)]);
    assert_eq!((r.core.replaced(s), r.core.chosen(s).1, r.log_lines(s)), (String::new(), "", was), "只是打开，日志不变");
    turn(&mut r, s, "第二句");
    assert_eq!((sent(&a), b.bodies().len()), (["甲-1".into(), "medium".into()], 0));

    // 改的是它这个模型的强度：开着的、重开的都不跟着，列表里看得出用的是哪一档；新的会话用新的。
    r.core.set_model(new, "a/甲-1");
    r.core.set_effort(new, "high");
    assert!(keep(&mut r.core, new, true));
    r.core.informed();
    assert_eq!(using(&r.core, s), is("a/甲-1", "medium", 1000));
    renew(&mut r);
    assert_eq!(using(&r.core, s), is("a/甲-1", "medium", 1000));
    let s = open(&mut r, &id);
    assert_eq!((using(&r.core, s), r.core.chosen(s).1), (is("a/甲-1", "medium", 1000), "medium"));
    renew(&mut r);
    turn(&mut r, s, "第三句");
    assert_eq!(sent(&a), ["甲-1", "medium"]);
    // 换到别的模型，用那个模型自己默认的；换回来也是。
    r.core.set_model(s, "b/乙.2:x");
    assert_eq!((r.core.effort(s), r.core.chosen(s).1), ("max", ""));
    r.core.set_model(s, "a/甲-1");
    assert_eq!(r.core.effort(s), "high");
    let s = open(&mut r, &id);
    assert_eq!(r.core.effort(s), "high", "换回来以后还没有说过话");

    // 自己选「默认」：用现在的默认，不再接着原来的。
    let new = r.new_session();
    r.core.set_model(new, "a/甲-1");
    r.core.set_effort(new, "high");
    turn(&mut r, new, "新的一句");
    let id = r.core.id(new).to_owned();
    let text = std::fs::read_to_string(r.dir.join("config.toml")).unwrap();
    std::fs::write(r.dir.join("config.toml"), text.replace("effort = \"high\"", "effort = \"low\"")).unwrap();
    let new = open(&mut r, &id);
    assert_eq!((r.core.effort(new), r.core.chosen(new).1), ("high", "high"), "自己选的");
    r.core.set_effort(new, "");
    let new = open(&mut r, &id);
    assert_eq!((r.core.effort(new), r.core.chosen(new).1), ("low", ""));
}

/// 当时没有指定强度的，后来给这个模型设了默认的，还是不指定。
#[test]
fn an_unset_effort_stays_unset_when_a_default_is_given_later() {
    let a = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = choose("s-pick-unset", &a, &a);
    let path = r.dir.join("config.toml");
    // 有 `medium` 的才自己用它，这个模型没有。
    let was = std::fs::read_to_string(&path).unwrap().replace("chat = \"a/甲-1\"", "chat = \"b/乙.2:x\"");
    for (preset, before, after, want) in [("full", "", "high", "<none>"), ("bare", "", "high", "<none>"), ("full", "max", "low", "max"), ("bare", "max", "low", "max"), ("full", "max", "", "max")] {
        let set = |to: &str| std::fs::write(&path, was.replace("effort = \"low\"\n", &if to.is_empty() { String::new() } else { format!("effort = \"{to}\"\n") })).unwrap();
        set(before);
        r.core = fresh(&r.dir);
        let s = r.core.new_session_with(&r.dir.join("work"), preset).unwrap().unwrap();
        turn(&mut r, s, "头一句");
        let id = r.core.id(s).to_owned();
        set(after);
        // 管所有模型的那一项也不看。
        std::fs::write(&path, format!("effort = \"high\"\n{}", std::fs::read_to_string(&path).unwrap())).unwrap();
        for text in ["第二句", "结尾是中文"] {
            r.core = fresh(&r.dir);
            let s = r.core.load_session(&id, &mut r.lp).unwrap();
            // 选「默认」才用上新的。
            assert_eq!(r.core.chosen(s).1, if before.is_empty() { "=" } else { before });
            turn(&mut r, s, text);
            let bodies = a.bodies();
            assert_eq!(bodies[bodies.len() - 2..].iter().map(|b| field(b, &["reasoning_effort"])).collect::<Vec<_>>(), [want, want], "{preset} {before} {after}");
            assert!(!bodies.last().unwrap().contains("<model ") || preset == "full", "没有告诉 AI 的，还是不告诉");
        }
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        r.core.set_effort(s, "");
        assert_eq!(r.core.effort(s), if after.is_empty() { "high" } else { after }, "{preset} {before}");
    }
}

/// 说完以后换了预设（告诉 AI 的几样不一样了）、清空了上下文再退出的，默认的强度后来改了，重开也还是原来那一档。
#[test]
fn the_effort_stays_when_the_preset_or_the_context_changed_after_the_last_words() {
    let a = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = choose("s-pick-after", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap().replace("chat = \"a/甲-1\"", "chat = \"b/乙.2:x\"");
    for (preset, then) in [("full", "bare"), ("bare", "full"), ("full", "clear"), ("bare", "clear"), ("full", "clear bare"), ("bare", "clear full")] {
        let set = |to: &str| std::fs::write(&path, was.replace("effort = \"low\"\n", &format!("effort = \"{to}\"\n"))).unwrap();
        set("max");
        r.core = fresh(&r.dir);
        let s = r.core.new_session_with(&r.dir.join("work"), preset).unwrap().unwrap();
        turn(&mut r, s, "头一句");
        for one in then.split(' ') {
            if one == "clear" {
                r.core.clear(s, &mut r.lp).unwrap();
            } else {
                assert!(r.core.set_preset(s, one, false, &mut r.lp));
            }
        }
        let id = r.core.id(s).to_owned();
        set("low");
        r.core = fresh(&r.dir);
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        assert_eq!(r.core.effort(s), "max", "{preset} → {then}");
        turn(&mut r, s, "结尾是中文");
        assert_eq!(field(a.bodies().last().unwrap(), &["reasoning_effort"]), "max", "{preset} → {then}");
    }
}

/// 头一次用一家：说头一句时资料还没有取来，没有指定强度；取来以后用 `medium`，退出再打开也是。写着管所有模型的强度的，那时就用上了，以后还是它。
#[test]
fn the_first_words_to_a_provider_do_not_leave_the_effort_unset_for_good() {
    let a = serve(|_, _| Canned::whole(text_reply("甲说😀")));
    let mut r = choose("s-pick-first", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap().replace("chat = \"a/甲-1\"", "chat = \"deepseek/x\"") + &format!("[providers.deepseek]\nbase_url = {}\nkey = {{ secret = \"a\" }}\n", quote(&a.url()));
    let cache = r.dir.join("cache/models/deepseek.tsv");
    std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
    for (preset, top, want) in [("full", "", "medium"), ("bare", "", "medium"), ("full", "low", "low"), ("bare", "low", "low")] {
        let set = |to: &str| std::fs::write(&path, if to.is_empty() { was.clone() } else { format!("effort = \"{to}\"\n{was}") }).unwrap();
        set(top);
        let _ = std::fs::remove_file(&cache);
        r.core = fresh(&r.dir);
        let s = r.core.new_session_with(&r.dir.join("work"), preset).unwrap().unwrap();
        turn(&mut r, s, "头一句");
        let id = r.core.id(s).to_owned();
        if !top.is_empty() {
            set("high");
            renew(&mut r);
            assert_eq!(r.core.effort(s), want, "资料还没有来");
        }
        // 退出时写下的回报没有带着用的是哪个。
        disk::wait();
        let log = r.core.session_dir(&id).join("log.jsonl");
        let more = "{\"k\":\"user\",\"text\":\"<command-ended job=\\\"j1\\\">\\n</command-ended>\\n\",\"job\":\"j1\",\"report\":\"restarted\",\"ms\":9,\"at\":5}\n{\"k\":\"end\",\"reason\":\"interrupted\",\"at\":6}\n";
        let text = std::fs::read_to_string(&log).unwrap();
        // 重开时资料还没有取来，开着的时候才来。
        let late = r.core.load_session(&id, &mut r.lp).unwrap();
        assert_eq!(r.core.effort(late), top);
        std::fs::write(&cache, "x\topenai-chat\t\t7000\t0\t\tlow medium high \n").unwrap();
        r.core.informed();
        assert_eq!([s, late].map(|s| r.core.effort(s)), [want; 2], "{preset} {top}");
        for text in [text.clone(), text + more] {
            std::fs::write(&log, text).unwrap();
            r.core = fresh(&r.dir);
            let s = r.core.load_session(&id, &mut r.lp).unwrap();
            assert_eq!(r.core.effort(s), want, "{preset} {top}");
        }
        let s = SessionId(0);
        turn(&mut r, s, "第二句");
        assert_eq!(field(a.bodies().last().unwrap(), &["reasoning_effort"]), want);
    }

    // 换到这一家的也是：换的那一行里不写用的是哪一档。
    std::fs::write(&path, was.replace("chat = \"deepseek/x\"", "chat = \"a/甲-1\"")).unwrap();
    std::fs::remove_file(&cache).unwrap();
    r.core = fresh(&r.dir);
    let s = r.new_session();
    turn(&mut r, s, "头一句");
    r.core.set_model(s, "deepseek/x");
    let id = r.core.id(s).to_owned();
    disk::wait();
    assert!(!r.log_lines(s).last().unwrap().contains("used"), "{:?}", r.log_lines(s).last());
    std::fs::write(&cache, "x\topenai-chat\t\t7000\t0\t\tlow medium high \n").unwrap();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!(r.core.effort(s), "medium");
}

/// 正在回答时选了「默认」，同一轮里默认的又换了：用新的。认住原来那一档的记号不写进日志、配置。
#[test]
fn the_default_picked_in_the_middle_of_a_turn_follows_the_new_default() {
    let a = serve(|_, _| Canned::whole(text_reply("甲说😀")));
    let mut r = choose("s-pick-mark", &a, &a);
    let s = r.new_session();
    r.core.set_effort(s, "high");
    turn(&mut r, s, "头一句");
    let n = r.turns_ended() + 1;
    r.core.prompt(s, "第二句", &mut r.lp);
    r.core.set_effort(s, "");
    let path = r.dir.join("config.toml");
    std::fs::write(&path, std::fs::read_to_string(&path).unwrap().replace("window = 1000", "window = 1000\neffort = \"low\"")).unwrap();
    renew(&mut r);
    assert_eq!((r.core.effort(s), r.core.chosen(s).1), ("low", ""));
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == n);
    let rows: Vec<_> = r.log_lines(s).iter().filter(|l| l.starts_with("{\"k\":\"effort\"")).map(|l| field(l, &["effort"])).collect();
    assert_eq!(rows, ["high", "<none>"]);
    // 正在回答时选了一档，又换到没有它的模型，这一轮里那个模型默认的也换了：还用原来默认的，记下的是选的那一档。
    let n = r.turns_ended() + 1;
    r.core.prompt(s, "第三句", &mut r.lp);
    r.core.set_effort(s, "medium");
    r.core.set_model(s, "b/乙.2:x");
    let text = std::fs::read_to_string(&path).unwrap();
    let at = text.find("[providers.b]").unwrap();
    std::fs::write(&path, [&text[..at], &text[at..].replace("effort = \"low\"", "effort = \"high\"")].concat()).unwrap();
    renew(&mut r);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == n);
    assert_eq!((r.core.effort(s), r.core.chosen(s)), ("low", ("b/乙.2:x", "low")));
    let last = r.log_lines(s).into_iter().rfind(|l| l.starts_with("{\"k\":\"effort\"")).unwrap();
    assert_eq!(field(&last, &["effort"]), "medium");
}

/// 没有默认的模型时，用着的那一家去掉了的会话：没有可换的，只说原来的是哪一个，日志不变。
#[test]
fn a_session_whose_provider_is_gone_stays_as_it_is_without_a_default() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-none", &a, &a);
    let s = r.new_session();
    turn(&mut r, s, "头一句");
    let (id, was) = (r.core.id(s).to_owned(), r.log_lines(s));
    let path = r.dir.join("config.toml");
    std::fs::write(&path, std::fs::read_to_string(&path).unwrap().replace("chat = \"a/甲-1\"", "").replace("providers.a", "providers.c")).unwrap();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    let got = (using(&r.core, s), [r.core.replaced(s), r.core.replaced(s)], r.log_lines(s));
    assert_eq!(got, (is("", "", 0), ["a/甲-1".into(), String::new()], was), "说一次原来的是哪一个，什么都不改");
}

/// 没有 `meta.json` 的照最后一条回答；旧版告诉 AI 的供应商是给人看的名字，不拿它找模型。配置里没有那一家了的，换成默认的，说一声。
#[test]
fn the_model_of_an_old_session_is_found_without_any_record_of_a_choice() {
    let (a, b) = (serve(|_, _| Canned::whole(text_reply("甲"))), serve(|_, _| Canned::whole(text_reply("乙"))));
    let mut r = choose("s-pick-old", &a, &b);
    let told = |name: &str, effort: &str| format!("{{\"k\":\"user\",\"context\":\"<model provider=\\\"乙家 😀\\\" name=\\\"{name}\\\" effort=\\\"{effort}\\\"/>\\n\",\"text\":\"在吗\",\"at\":1}}\n");
    let reply = |model: &str| format!("{{\"k\":\"assistant\",\"text\":\"\\\"model\\\":\\\"a/甲-1\\\"😀\",\"model\":\"{model}\",\"at\":2}}\n{{\"k\":\"end\",\"reason\":\"completed\",\"at\":3}}\n");
    let old = "{\"k\":\"user\",\"text\":\"在吗\",\"at\":1}\n";
    let gone = |model: &str| (is("a/甲-1", "medium", 1000), model.to_string());
    for (log, meta, want) in [
        // 旧版的：强度也接着用。
        (told("乙.2:x", "high") + &reply("b/乙.2:x"), "b/乙.2:x", (is("b/乙.2:x", "high", 2000), String::new())),
        (told("乙.2:x", "default") + &reply("b/乙.2:x"), "b/乙.2:x", (is("b/乙.2:x", "", 2000), String::new())),
        // 那时是另一个模型的，或者已经没有这一档的，不算。
        (told("别的", "high") + &reply("b/乙.2:x"), "b/乙.2:x", (is("b/乙.2:x", "low", 2000), String::new())),
        (told("乙.2:x", "没有的") + &reply("b/乙.2:x"), "b/乙.2:x", (is("b/乙.2:x", "low", 2000), String::new())),
        (old.to_string() + &reply("b/乙.2:x"), "", (is("b/乙.2:x", "low", 2000), String::new())),
        // 还没有回答过的。
        (old.to_string(), "b/plain", (is("b/plain", "", 0), String::new())),
        (old.to_string(), "", gone("")),
        (old.to_string() + &reply("没有的/x"), "没有的/x", gone("没有的/x")),
        (old.to_string() + &reply("没有供应商😀"), "", gone("没有供应商😀")),
    ] {
        disk::wait();
        r.core = fresh(&r.dir);
        let mut id = String::new();
        fmt::uuid_v7(&mut id);
        let dir = r.core.session_dir(&id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("log.jsonl"), &log).unwrap();
        if !meta.is_empty() {
            std::fs::write(dir.join("meta.json"), format!("{{\"id\":\"{id}\",\"cwd\":\"/tmp\",\"model\":\"{meta}\"}}")).unwrap();
        }
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        assert!(!r.core.loading(s));
        assert_eq!((using(&r.core, s), r.core.replaced(s)), want, "{log}{meta}");
        let chosen = r.core.chosen(s).1;
        assert!(matches!(chosen, "" | "=") || chosen == r.core.effort(s), "没有这一档的不算选着：{chosen} {log}");
    }
    // 换成默认的以后说了话，就是它了。
    let s = SessionId(0);
    turn(&mut r, s, "接着说");
    let id = r.core.id(s).to_owned();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!((using(&r.core, s), r.core.replaced(s)), gone(""));
}

/// `--model` 只管这一次运行：会话原来的模型不变；用它新开的会话，以后就是它。
#[test]
fn a_model_for_one_run_does_not_become_the_model_of_an_old_session() {
    let (a, b) = (serve(|_, _| Canned::whole(text_reply("甲"))), serve(|_, _| Canned::whole(text_reply("乙"))));
    let mut r = choose("s-pick-once", &a, &b);
    let s = r.new_session();
    turn(&mut r, s, "头一句");
    let id = r.core.id(s).to_owned();
    for text in ["第二句", "第三句😀"] {
        r.core = fresh(&r.dir);
        r.core.choose(Some("b/plain"), None, false);
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        assert_eq!((r.core.replaced(s), r.core.chosen(s).0), (String::new(), "b/plain"));
        turn(&mut r, s, text);
        r.core.set_effort(s, "high");
    }
    r.core.choose(Some("b/plain"), None, false);
    let new = r.new_session();
    turn(&mut r, new, "新的");
    let made = r.core.id(new).to_owned();
    assert_eq!((a.bodies().len(), b.bodies().len()), (1, 3));
    r.core = fresh(&r.dir);
    let [s, new] = [&id, &made].map(|id| r.core.load_session(id, &mut r.lp).unwrap());
    assert_eq!([r.core.chosen(s).0, r.core.chosen(new).0], ["a/甲-1", "b/plain"]);
    assert!(!kinds(&r.log_lines(s)).iter().any(|k| k == "model"), "没有人换过它");
    // 选过的强度，点名的模型没有：照现在的配置，不照以前点名那一次的。
    let path = r.dir.join("config.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    for (level, want) in [("low", "low"), ("high", "high")] {
        std::fs::write(&path, text.replace("effort = \"low\"", &format!("effort = \"{level}\""))).unwrap();
        r.core = fresh(&r.dir);
        r.core.choose(Some("b/乙.2:x"), None, false);
        let s = r.core.load_session(&made, &mut r.lp).unwrap();
        r.core.set_effort(s, "medium");
        assert_eq!(r.core.effort(s), want);
        turn(&mut r, s, "点名的");
    }
    std::fs::write(&path, text).unwrap();
    // 点名用着别的，又在会话里换了一个：以后就是换的那个。
    r.core = fresh(&r.dir);
    r.core.choose(Some("b/plain"), None, false);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!(r.core.set_model(s, "b/乙.2:x"), "");
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    let meta = field(&std::fs::read_to_string(r.core.session_dir(&id).join("meta.json")).unwrap(), &["model"]);
    assert_eq!([r.core.chosen(s).0, &meta], ["b/乙.2:x"; 2]);
}

/// 用 `--model` 点名别的说了几句，以后还用原来的模型，强度也还是原来的：默认的中间换了也不跟着变。
#[test]
fn the_effort_of_a_session_survives_a_model_named_for_one_run() {
    let a = serve(|_, _| Canned::whole(text_reply("好，结尾是中文😀")));
    let mut r = choose("s-pick-back", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap() + "[providers.b.models.甲-1]\nadded = true\nreasoning = [\"low\", \"high\"]\neffort = \"low\"\n";
    let was = was.replace("models.甲-1]", "models.'甲-1']");
    for preset in ["full", "bare"] {
        for other in ["b/乙.2:x", "b/plain", "b/甲-1"] {
            std::fs::write(&path, &was).unwrap();
            r.core = fresh(&r.dir);
            let s = r.core.new_session_with(&r.dir.join("work"), preset).unwrap().unwrap();
            turn(&mut r, s, "头一句");
            let id = r.core.id(s).to_owned();
            for text in ["点名的一句😀", "又一句"] {
                r.core = fresh(&r.dir);
                r.core.choose(Some(other), None, false);
                let s = r.core.load_session(&id, &mut r.lp).unwrap();
                turn(&mut r, s, text);
            }
            std::fs::write(&path, was.replace("window = 1000", "window = 1000\neffort = \"high\"")).unwrap();
            r.core = fresh(&r.dir);
            let s = r.core.load_session(&id, &mut r.lp).unwrap();
            assert_eq!(using(&r.core, s), is("a/甲-1", "medium", 1000), "{preset} {other}");
        }
    }
}

/// 撤回了又重做的一句，记的是重做的时候用的模型、强度，不是撤回以前的。
#[test]
fn words_sent_again_say_what_they_were_sent_with() {
    let a = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = choose("s-pick-redo", &a, &a);
    let s = r.core.new_session_with(&r.dir.join("work"), "bare").unwrap().unwrap();
    let again = |r: &mut Rig, effort: &str| {
        let n = r.turns_ended() + 1;
        assert!(r.core.redo(s, &mut r.lp));
        r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == n);
        let last = r.log_lines(s).into_iter().rfind(|l| l.starts_with("{\"k\":\"user\"")).unwrap();
        // 日志头一行才写着是哪一张预设。
        assert_eq!([",\"model\":", ",\"preset\":"].map(|k| last.matches(k).count()), [1, 0], "{last}");
        assert_eq!(field(&last, &["model"]), format!("<model provider=\"a\" name=\"甲-1\" effort=\"{effort}\"/>"));
    };
    r.core.set_effort(s, "high");
    turn(&mut r, s, "结尾是中文");
    again(&mut r, "high");
    r.core.set_effort(s, "");
    again(&mut r, "medium");
    let id = r.core.id(s).to_owned();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!(using(&r.core, s), is("a/甲-1", "medium", 1000));
}

/// `--model` 写的就是会话原来的那个：强度也是原来的，不是现在默认的。
#[test]
fn naming_the_model_a_session_already_uses_changes_nothing() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-same", &a, &a);
    let s = r.new_session();
    turn(&mut r, s, "头一句");
    let id = r.core.id(s).to_owned();
    let path = r.dir.join("config.toml");
    std::fs::write(&path, std::fs::read_to_string(&path).unwrap().replace("chat = \"a/甲-1\"", "chat = \"b/plain\"").replace("window = 1000", "window = 1000\neffort = \"high\"")).unwrap();
    r.core = fresh(&r.dir);
    r.core.choose(Some("a/甲-1"), None, false);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!((using(&r.core, s), r.core.replaced(s)), (is("a/甲-1", "medium", 1000), String::new()));
}

/// 用 `TESTHOST_URL` 临时换了地址，模型的名字和会话原来的一样：不说原来的不能用了，日志里也不多一行。
#[test]
fn a_session_at_another_address_is_not_told_that_its_model_is_gone() {
    let [a, b] = ["甲说😀", "别处说😀"].map(|t| serve(move |_, _| Canned::whole(text_reply(t))));
    let mut r = choose("s-pick-away", &a, &a);
    let s = r.new_session();
    r.core.set_effort(s, "high");
    turn(&mut r, s, "头一句");
    let id = r.core.id(s).to_owned();
    disk::wait();
    let was = kinds(&r.log_lines(s));
    let mut c = Conf::at(&r.dir);
    c.data = r.dir.join("data");
    (c.url, c.once, c.chat) = (b.url(), true, "a/甲-1".into());
    c.agree("a/甲-1".into());
    c.route = c.open("a/甲-1", "");
    r.core = Core::with(c);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!((&*using(&r.core, s).0, r.core.replaced(s)), ("a/甲-1", String::new()));
    turn(&mut r, s, "第二句");
    assert_eq!((a.bodies().len(), b.bodies().len()), (1, 1));
    assert_eq!(kinds(&r.log_lines(s))[was.len()..], ["user", "assistant", "end"]);
}

/// 临时换了地址、模型的名字碰巧是一档的写法（`@normal`）：那是那个地址上真的有的模型，名字原样发。没有给名字的，配置里的一档照旧不算。
#[test]
fn a_model_named_like_a_tier_is_sent_as_it_is_to_another_address() {
    let b = serve(|_, _| Canned::whole(text_reply("别处说😀")));
    let mut r = choose("s-pick-at", &b, &b);
    for name in ["@normal", "@轻量", "@别的"] {
        let mut c = Conf::at(&r.dir);
        c.data = r.dir.join("data");
        (c.url, c.once, c.chat, c.told) = (b.url(), true, name.into(), name.into());
        c.agree(name.into());
        c.route = c.open(name, "");
        assert_eq!(c.given(), name);
        r.core = Core::with(c);
        let s = r.new_session();
        turn(&mut r, s, "头一句");
        assert_eq!(field(b.bodies().last().unwrap(), &["model"]), name);
    }
    let mut c = Conf::at(&r.dir);
    (c.url, c.chat) = (b.url(), "@normal".into());
    c.agree("@normal".into());
    assert_eq!((c.open("@normal", "").name(), c.given()), ("", ""));
}

/// 改完配置回来，默认的模型、强度换了：有过回答的会话不跟着换，还没有的跟着；那一家去掉了的也换。
#[test]
fn a_new_default_in_the_config_is_for_sessions_without_an_answer() {
    let a = serve(|_, _| Canned::whole(text_reply("甲")));
    let mut r = choose("s-pick-reload", &a, &a);
    let (s, new) = (r.new_session(), r.new_session());
    turn(&mut r, s, "头一句");
    let path = r.dir.join("config.toml");
    let text = std::fs::read_to_string(&path).unwrap().replace("chat = \"a/甲-1\"", "chat = \"b/plain\"");
    std::fs::write(&path, text.replace("window = 1000", "window = 3000\neffort = \"high\"")).unwrap();
    // 说过话、没有得到回答的，也跟着：多半就是因为头一次填错了。
    let failed = r.new_session();
    r.core.push_user(failed.0 as usize, "没有人回答", "");
    assert!(r.core.log(failed).len() > 0);
    renew(&mut r);
    assert_eq!([s, new, failed].map(|s| using(&r.core, s)), [is("a/甲-1", "medium", 3000), is("b/plain", "", 0), is("b/plain", "", 0)]);
    assert_eq!(r.core.chosen(s).1, "medium");
    drop(r);
    let mut r = choose("s-pick-reload-gone", &a, &a);
    let s = r.new_session();
    turn(&mut r, s, "头一句");
    // 中间模型资料取来过一次的，也一样。
    r.core.informed();
    std::fs::write(r.dir.join("config.toml"), text.replace("providers.a", "providers.c")).unwrap();
    renew(&mut r);
    assert_eq!(r.core.chosen(s).0, "b/plain");
}

/// 默认的是一档：以后默认换成了别的，这个会话还跟着那一档，填的模型和它的强度换了也跟着。
#[test]
fn a_session_that_began_on_a_default_tier_stays_on_the_tier() {
    let a = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = choose("s-pick-tier", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap();
    let set = |chat: &str, to: &str| std::fs::write(&path, was.replace("chat = \"a/甲-1\"", &format!("chat = \"{chat}\"\nflagship = \"{to}\""))).unwrap();
    set("@旗舰", "a/甲-1");
    r.core = fresh(&r.dir);
    let s = r.new_session();
    turn(&mut r, s, "头一句");
    let id = r.core.id(s).to_owned();
    // 开着的时候改了那个模型的强度，也跟着。
    set("@旗舰", "a/甲-1");
    std::fs::write(&path, std::fs::read_to_string(&path).unwrap().replace("window = 1000", "window = 1000\neffort = \"high\"")).unwrap();
    renew(&mut r);
    assert_eq!((using(&r.core, s), r.core.chosen(s).1), (is("@flagship", "high", 1000), ""));
    set("b/plain", "b/乙.2:x");
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!((using(&r.core, s), r.core.replaced(s)), (is("@flagship", "low", 2000), String::new()));
}

/// 换模型的那一行记在这句话后面的（还没有说过话就换的；原来那一家去掉了、换成默认的），也还是说这句话时用的那一档。以前写的日志也是。
#[test]
fn the_effort_stays_when_the_model_was_recorded_after_the_words() {
    let a = serve(|_, _| Canned::whole(text_reply("好，结尾是中文😀")));
    let mut r = choose("s-pick-late", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap();
    let set = |to: &str| std::fs::write(&path, was.replace("effort = \"low\"\n", &if to.is_empty() { String::new() } else { format!("effort = \"{to}\"\n") })).unwrap();
    let rows = |r: &Rig, s: SessionId| kinds(&r.log_lines(s)).join(" ");
    // 配置里的换成 `to`，重新起来，打开它。
    let open = |r: &mut Rig, id: &str, to: &str| {
        disk::wait();
        set(to);
        r.core = fresh(&r.dir);
        r.core.load_session(id, &mut r.lp).unwrap()
    };
    for (preset, before, after) in [("full", "low", "high"), ("bare", "low", "max"), ("full", "", "high"), ("bare", "", "low"), ("full", "max", "")] {
        let what = format!("{preset} {before:?} → {after:?}");
        let mark = if before.is_empty() { "=" } else { before };
        set(before);
        r.core = fresh(&r.dir);
        let s = r.core.new_session_with(&r.dir.join("work"), preset).unwrap().unwrap();
        assert_eq!(r.core.set_model(s, "b/乙.2:x"), "");
        // 选了又选回「默认」的，和没有选过一样。
        r.core.set_effort(s, "high");
        r.core.set_effort(s, "");
        turn(&mut r, s, "头一句");
        let id = r.core.id(s).to_owned();
        assert_eq!(rows(&r, s), "user assistant end model effort", "{what}");
        let s = open(&mut r, &id, after);
        assert_eq!((using(&r.core, s), r.core.chosen(s).1), (is("b/乙.2:x", before, 2000), mark), "{what}");
        // 开着的时候配置又变了，再打开一次，说一句。
        set("off");
        renew(&mut r);
        assert_eq!(r.core.effort(s), before, "{what}");
        let s = open(&mut r, &id, after);
        turn(&mut r, s, "第二句");
        let sent = if before.is_empty() { "<none>" } else { before };
        assert_eq!(field(a.bodies().last().unwrap(), &["reasoning_effort"]), sent, "{what}");
        // 撤回以后，最后一句又是换模型的那一行前面的；清空了的，说的时候用的写在清掉的那几行里。
        r.core.undo(s, &mut r.lp).unwrap();
        let s = open(&mut r, &id, after);
        assert_eq!(r.core.effort(s), before, "{what} 撤回");
        r.core.clear(s, &mut r.lp).unwrap();
        let s = open(&mut r, &id, after);
        assert_eq!(r.core.effort(s), before, "{what} 清空");
        // 说完以后真的换过，又换回来的，用换的时候的默认，以后再改也不跟着变；说完以后选了「默认」的也是。
        r.core.set_model(s, "a/甲-1");
        let s = open(&mut r, &id, after);
        assert_eq!(using(&r.core, s), is("a/甲-1", "medium", 1000), "{what}");
        r.core.set_model(s, "b/乙.2:x");
        let s = open(&mut r, &id, after);
        assert_eq!((r.core.effort(s), r.core.chosen(s).1), (after, ""), "{what} 换回来");
        let s = open(&mut r, &id, "off");
        assert_eq!(r.core.effort(s), after, "{what} 换回来以后默认的又换了");
        r.core.set_effort(s, "high");
        r.core.set_effort(s, "");
        assert_eq!(r.core.effort(s), "off");
        let s = open(&mut r, &id, "low");
        assert_eq!((r.core.effort(s), r.core.chosen(s).1), ("off", "off"), "{what} 选了默认");
    }

    // 原来的那一家去掉了，换成默认的说了一句。
    set("");
    r.core = fresh(&r.dir);
    let s = r.new_session();
    r.core.set_model(s, "b/乙.2:x");
    turn(&mut r, s, "头一句");
    let id = r.core.id(s).to_owned();
    disk::wait();
    std::fs::write(&path, &was[..was.find("[providers.b]").unwrap()]).unwrap();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!((using(&r.core, s), r.core.replaced(s)), (is("a/甲-1", "medium", 1000), "b/乙.2:x".into()));
    turn(&mut r, s, "第二句");
    assert_eq!(rows(&r, s), "user assistant end model user assistant end model");
    disk::wait();
    std::fs::write(&path, was.replace("window = 1000", "window = 1000\neffort = \"high\"")).unwrap();
    for text in ["第三句", "第四句😀"] {
        r.core = fresh(&r.dir);
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        assert_eq!((using(&r.core, s), r.core.replaced(s), r.core.chosen(s).1), (is("a/甲-1", "medium", 1000), String::new(), "medium"));
        turn(&mut r, s, text);
        assert_eq!(field(a.bodies().last().unwrap(), &["reasoning_effort"]), "medium");
    }
}

/// 从后往前，头一处写着用这个模型时是哪一档的：换模型、换强度的两行里写着，以前的日志没有写，照再往前说的那一次。用着别的模型说的不算；哪里都没有
/// 写的，照现在的配置。
#[test]
fn the_effort_is_the_one_last_used_with_the_model() {
    let a = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = choose("s-pick-later", &a, &a);
    let told = |via: &str, name: &str, effort: &str| format!("{{\"k\":\"user\",\"context\":\"<model provider=\\\"{via}\\\" name=\\\"{name}\\\" effort=\\\"{effort}\\\"/>\\n\",\"text\":\"在吗\",\"at\":1}}\n");
    let silent = |cell: &str| format!("{{\"k\":\"user\",\"text\":\"在吗😀\",\"model\":\"{cell}\",\"at\":1}}\n");
    let reply = "{\"k\":\"assistant\",\"text\":\"好，结尾是中文\",\"model\":\"b/乙.2:x\",\"at\":2}\n{\"k\":\"end\",\"reason\":\"completed\",\"at\":3}\n";
    let model = |name: &str| format!("{{\"k\":\"model\",\"model\":\"{name}\",\"at\":4}}\n");
    let effort = |level: &str| format!("{{\"k\":\"effort\"{level},\"at\":4}}\n");
    let used = |row: String, via: &str, name: &str, effort: &str| row.replace(",\"at\"", &format!(",\"used\":\"<model provider=\\\"{via}\\\" name=\\\"{name}\\\" effort=\\\"{effort}\\\"/>\",\"at\""));
    let b = told("b", "乙.2:x", "high");
    // 配置里写的是 `low`，说的时候用的是 `high`。
    for (log, want) in [
        (b.clone() + reply + &model("b/乙.2:x"), "high"),
        (silent("<model provider=\\\"b\\\" name=\\\"乙.2:x\\\" effort=\\\"high\\\"/>") + reply + &model("b/乙.2:x"), "high"),
        (told("a", "甲-1", "medium") + reply + &model("a/甲-1") + &b + reply + &model("b/乙.2:x"), "high"),
        // 资料那时没有取来，不知道用的是哪一档。
        (silent("") + reply + &model("b/乙.2:x"), "low"),
        // 说的时候用的是另一个模型；名字一样，那一家不一样。旧版写的是供应商给人看的名字，认不出是哪一家，照模型的名字。
        (told("a", "甲-1", "high") + reply + &model("b/乙.2:x"), "low"),
        (told("a", "乙.2:x", "high") + reply + &model("b/乙.2:x"), "low"),
        (told("别家 😀", "乙.2:x", "high") + reply + &model("b/乙.2:x"), "high"),
        // 换走了又换回来；以前的日志没有写换的时候是哪一档。
        (b.clone() + reply + &model("a/甲-1") + &model("b/乙.2:x"), "high"),
        (b.clone() + reply + &model("a/甲-1") + &used(model("b/乙.2:x"), "b", "乙.2:x", "max"), "max"),
        (used(model("b/乙.2:x"), "b", "乙.2:x", "max") + &told("a", "甲-1", "high") + reply, "max"),
        (b.clone() + reply + &told("a", "甲-1", "low") + reply + &silent("") + reply, "high"),
        // 说完以后选了「默认」；那时用着的是另一个模型的。
        (b.clone() + reply + &used(effort(""), "b", "乙.2:x", "max"), "max"),
        (b.clone() + reply + &used(effort(""), "a", "甲-1", "low"), "low"),
        (b.clone() + reply + &model("b/乙.2:x") + &effort(""), "low"),
        // 自己选过这个模型没有的一档：用着默认的，也一样。
        (effort(",\"effort\":\"medium\"") + &b + reply, "high"),
        (b.clone() + reply + &model("b/乙.2:x") + &effort(",\"effort\":\"medium\""), "high"),
        (effort(",\"effort\":\"medium\"") + &b + reply + &model("a/甲-1") + &used(model("b/乙.2:x"), "b", "乙.2:x", "off"), "off"),
        // 选过有的一档，照它。
        (effort(",\"effort\":\"max\"") + &b + reply + &model("b/乙.2:x"), "max"),
    ] {
        disk::wait();
        r.core = fresh(&r.dir);
        let mut id = String::new();
        fmt::uuid_v7(&mut id);
        let dir = r.core.session_dir(&id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("log.jsonl"), &log).unwrap();
        std::fs::write(dir.join("meta.json"), format!("{{\"id\":\"{id}\",\"cwd\":\"/tmp\",\"model\":\"b/乙.2:x\"}}")).unwrap();
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        assert_eq!((using(&r.core, s), r.core.replaced(s)), (is("b/乙.2:x", want, 2000), String::new()), "{log}");
        disk::wait();
        assert_eq!(std::fs::read_to_string(dir.join("log.jsonl")).unwrap(), log, "只是打开，日志不变");
    }
}

/// 选过的那一档，换了的模型没有：用着这个模型默认的，默认的后来改了，开着的、重开的都不跟着变。换到有那一档的模型，还是用选过的。
#[test]
fn the_effort_stays_when_the_model_does_not_have_the_chosen_one() {
    let a = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = choose("s-pick-lacks", &a, &a);
    let path = r.dir.join("config.toml");
    let was = std::fs::read_to_string(&path).unwrap();
    let set = |to: &str| std::fs::write(&path, was.replace("effort = \"low\"\n", &if to.is_empty() { String::new() } else { format!("effort = \"{to}\"\n") })).unwrap();
    let sent = || field(a.bodies().last().unwrap(), &["reasoning_effort"]);
    // `early` 是说过一句以后才选、才换的；不然是在新会话里换的，两行都记在这句话后面。
    for (preset, early, before, after) in [("full", true, "low", "high"), ("bare", true, "low", "max"), ("full", false, "low", "high"), ("bare", false, "low", "max"), ("full", true, "", "high"), ("full", false, "max", "")] {
        let what = format!("{preset} {early} {before:?} → {after:?}");
        let mark = if before.is_empty() { "=" } else { before };
        let words = if before.is_empty() { "<none>" } else { before };
        set(before);
        r.core = fresh(&r.dir);
        let s = r.core.new_session_with(&r.dir.join("work"), preset).unwrap().unwrap();
        if early {
            turn(&mut r, s, "头一句");
        }
        r.core.set_effort(s, "medium");
        assert_eq!(r.core.set_model(s, "b/乙.2:x"), "");
        assert_eq!((using(&r.core, s), r.core.chosen(s).1), (is("b/乙.2:x", before, 2000), "medium"), "{what}");
        turn(&mut r, s, "第二句");
        let id = r.core.id(s).to_owned();
        let lines = r.log_lines(s);
        // 开着的时候改。
        set(after);
        renew(&mut r);
        assert_eq!((r.core.effort(s), r.core.chosen(s).1), (before, mark), "{what}");
        turn(&mut r, s, "第三句");
        assert_eq!(sent(), words, "{what}");
        r.core.informed();
        assert_eq!(r.core.effort(s), before, "{what}");
        // 重开，两次：换模型以后只说过一句的，和又说过的。
        for (n, text) in [(lines.len(), "第四句"), (usize::MAX, "第五句，结尾是中文")] {
            disk::wait();
            let log = r.core.session_dir(&id).join("log.jsonl");
            let all = std::fs::read_to_string(&log).unwrap();
            std::fs::write(&log, all.split_inclusive('\n').take(n).collect::<String>()).unwrap();
            r.core = fresh(&r.dir);
            let s = r.core.load_session(&id, &mut r.lp).unwrap();
            assert_eq!((using(&r.core, s), r.core.chosen(s).1), (is("b/乙.2:x", before, 2000), mark), "{what} {text}");
            turn(&mut r, s, text);
            assert_eq!(sent(), words, "{what} {text}");
        }
        // 记下的只有人选的那一档。
        let s = SessionId(0);
        let picked: Vec<_> = r.log_lines(s).iter().filter(|l| l.starts_with("{\"k\":\"effort\"")).map(|l| field(l, &["effort"])).collect();
        assert_eq!(picked, ["medium"], "{what}");
        // 有那一档的模型，用选过的；换回来，用现在的默认。
        r.core.set_model(s, "a/甲-1");
        assert_eq!((r.core.effort(s), r.core.chosen(s).1), ("medium", "medium"), "{what}");
        r.core.set_model(s, "b/乙.2:x");
        assert_eq!((r.core.effort(s), r.core.chosen(s).1), (after, "medium"), "{what}");
    }

    // 这个模型后来有了选过的那一档，就用它。
    set("low");
    r.core = fresh(&r.dir);
    let s = r.new_session();
    turn(&mut r, s, "头一句");
    r.core.set_effort(s, "medium");
    r.core.set_model(s, "b/乙.2:x");
    turn(&mut r, s, "第二句");
    set("high");
    renew(&mut r);
    assert_eq!(r.core.effort(s), "low");
    let has = std::fs::read_to_string(&path).unwrap().replace("\"high\", \"max\"", "\"medium\", \"high\"");
    std::fs::write(&path, &has).unwrap();
    renew(&mut r);
    assert_eq!((r.core.effort(s), r.core.chosen(s).1), ("medium", "medium"));

    // 选过的、一直用着的那一档后来没有了：从那时起用着默认的，默认的再改也不跟着变。
    let less = |to: &str| std::fs::write(&path, was.replace(", \"max\"", "").replace("effort = \"low\"", &format!("effort = \"{to}\""))).unwrap();
    for chosen in ["max", ""] {
        set(if chosen.is_empty() { "max" } else { "high" });
        r.core = fresh(&r.dir);
        let s = r.new_session();
        r.core.set_model(s, "b/乙.2:x");
        r.core.set_effort(s, chosen);
        turn(&mut r, s, "头一句");
        for (f, to, want) in [(&set as &dyn Fn(&str), "low", "max"), (&less, "low", "low"), (&less, "high", "low")] {
            f(to);
            renew(&mut r);
            assert_eq!(r.core.effort(s), want, "{chosen:?} {to}");
        }
    }
}

/// 没有说过话就选好的模型、思考强度、预设写成一行，另一个进程照它新开同一个会话；什么都没有选的、说过话的是空的，说过话的不照它改。
#[test]
fn what_was_chosen_before_the_first_word_goes_with_the_session() {
    let (a, b) = (serve(|_, _| Canned::whole(text_reply("甲说😀"))), serve(|_, _| Canned::whole(text_reply("乙说😀"))));
    let mut r = choose("s-rejoin", &a, &b);
    let cwd = r.dir.join("work");
    let id = "01a00000-0000-7000-8000-000000000001";
    let s = r.core.rejoin((id, ""), &cwd, &mut r.lp).unwrap();
    assert_eq!((r.core.id(s), &*r.core.picked(s)), (id, ""));
    r.core.set_model(s, "b/乙.2:x");
    r.core.set_effort(s, "max");
    r.core.set_preset(s, "bare", false, &mut r.lp);
    let picks = r.core.picked(s);
    assert_eq!(picks, "b/乙.2:x\tmax\tbare");
    for (picks, model, effort, preset) in [(&*picks, "b/乙.2:x", "max", "bare"), ("\t\tbare", "a/甲-1", "medium", "bare"), ("\thigh\t", "a/甲-1", "high", "full"), ("没有这个\t\t也没有", "a/甲-1", "medium", "bare")] {
        r.core = fresh(&r.dir);
        let s = r.core.rejoin((id, picks), &cwd, &mut r.lp).unwrap();
        assert_eq!((r.core.chosen(s).0, r.core.effort(s), &*r.core.preset(s)), (model, effort, preset), "{picks:?}");
    }
    let s = SessionId(r.core.sessions.len() as u32 - 1);
    turn(&mut r, s, "头一句");
    assert_eq!(r.core.picked(s), "");
    let again = r.core.rejoin((id, "b/乙.2:x\tmax\tbare"), &cwd, &mut r.lp).unwrap();
    assert!(again == s && r.core.chosen(s).0 == "a/甲-1");
}

/// 人设的窗口随会话记着：没有说过话就设的、换了模型、清空、换预设、重开都还在，别的会话不跟着变；取消以后 `meta.json` 和从没设过的一个字节不差，
/// 不认识的格原样留着。
#[test]
fn a_window_set_by_hand_stays_with_the_session() {
    let (a, b) = (serve(|_, _| Canned::whole(text_reply("甲说😀"))), serve(|_, _| Canned::whole(text_reply("乙说😀"))));
    let mut r = choose("s-window", &a, &b);
    let s = r.new_session();
    turn(&mut r, s, "头一句😀");
    let (id, path) = (r.core.id(s).to_owned(), r.core.sessions[s.0 as usize].dir.join("meta.json"));
    // 什么时候写的去掉。
    let now = || {
        disk::wait();
        let all = std::fs::read_to_string(&path).unwrap();
        let (a, b) = all.split_once("\"updated\":").unwrap();
        [a, b.trim_start_matches(|c: char| c.is_ascii_digit())].concat()
    };
    now();
    std::fs::write(&path, std::fs::read_to_string(&path).unwrap().replacen('{', "{\"外来😀\":{\"a\":[1,\"😀\"]},\"context_window\":\"坏的\",", 1)).unwrap();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!((r.core.window(s), r.core.windows(s)), (1000, (0, 1000)));
    r.core.set_window(s, 0);
    let plain = now();
    assert!(plain.contains("\"外来😀\":{\"a\":[1,\"😀\"]}") && !plain.contains("context_window"), "{plain}");
    r.core.set_window(s, 200_000);
    r.core.set_window(s, 300_000);
    assert_eq!(now(), plain.replacen("]}", "]},\"context_window\":300000", 1));
    assert_eq!((r.core.window(s), r.core.windows(s), r.core.usage(s).1), (300_000, (300_000, 1000), 300_000));
    r.core.set_window(s, 0);
    assert_eq!((now(), r.core.window(s)), (plain, 1000));
    r.core.set_window(s, 9000);
    r.core.set_model(s, "b/乙.2:x");
    assert_eq!(r.core.windows(s), (9000, 2000));
    r.core.set_preset(s, "bare", false, &mut r.lp);
    turn(&mut r, s, "第二句");
    r.core.clear(s, &mut r.lp).unwrap();
    let other = r.new_session();
    assert_eq!((r.core.window(s), r.core.window(other)), (9000, 1000));
    disk::wait();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!((r.core.window(s), r.core.chosen(s).0, &*r.core.preset(s)), (9000, "b/乙.2:x", "bare"));

    // 没有说过话就设的，说了才写；另一个进程接着的也是。
    let (cwd, new) = (r.dir.join("work"), "01a00000-0000-7000-8000-000000000001");
    let s = r.core.rejoin((new, ""), &cwd, &mut r.lp).unwrap();
    r.core.set_window(s, 9000);
    assert_eq!(r.core.picked(s), "\t\t\t9000");
    for (picks, want) in [("\t\t\t9000", 9000), ("b/乙.2:x\thigh\tbare\t9000", 9000), ("\t\t\t7", 1000), ("\t\t\t九千😀", 1000)] {
        r.core = fresh(&r.dir);
        let s = r.core.rejoin((new, picks), &cwd, &mut r.lp).unwrap();
        assert_eq!(r.core.window(s), want, "{picks:?}");
    }
    let s = r.core.rejoin((new, ""), &cwd, &mut r.lp).unwrap();
    r.core.set_window(s, 8000);
    turn(&mut r, s, "头一句");
    disk::wait();
    assert!(std::fs::read_to_string(r.core.sessions[s.0 as usize].dir.join("meta.json")).unwrap().contains(",\"context_window\":8000"));
}
