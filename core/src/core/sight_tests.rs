//! 对话的模型看不了图：默认多模态模型（`models.vision`）把图写成文字，见 `session::sight`。

use super::super::conf::Conf;
use super::driver::{answer, message};
use super::retry::{status, turn};
use super::*;
use crate::testkit::png;

/// 两家，各用各的密钥：`a` 的一个看不了图，一个看得了；`b` 的替它看。
const CONFIG: &str = r#"[models]
chat = "a/甲"
vision = "b/乙"

[providers.a]
base_url = "A"
key = { secret = "a" }
models.'甲'.window = 100000
models.'甲'.inputs = ["text"]
models.'能看'.inputs = ["text", "image"]

[providers.b]
base_url = "B"
key = { secret = "b" }
models.'乙'.inputs = ["text", "image"]

[providers.locked]
base_url = "http://没有密钥/v1"
key = { secret = "nokey" }
models.'丙'.inputs = ["text", "image"]
"#;
/// 请它看的时候说的（JSON 字符串里的写法）。
const LOOK: &str = r"Describe what this image shows for someone who cannot see it. Copy all text in it exactly as written. Reply with the description only.\n";
const SAID: &str = r"\nThe user's latest message, so you know what matters most:\n";
/// 它写的，和到了原来的模型那里的样子。
const CAT: &str = "\n 一只猫，牌子上写着\"你好\"😀\n\n";
const TOLD: &str = r#"一只猫，牌子上写着\"你好\"😀\n</image-description>\n"#;
/// 没有写成文字的，占位那一句的后半截。
const UNSEEN: &str = ", but this model cannot view images";

fn fresh(dir: &Path) -> Core {
    let mut c = Conf::at(dir);
    c.data = dir.join("data");
    c.reroute();
    Core::with(c)
}

fn eyes(name: &str, a: &Fake, b: &Fake, config: &str) -> Rig {
    let mut r = rig(name, a, false);
    std::fs::write(r.dir.join("config.toml"), config.replace("\"A\"", &quote(&a.url())).replace("\"B\"", &quote(&b.url()))).unwrap();
    std::fs::write(r.dir.join("secrets.toml"), "a = \"sk-aaaaaa\"\nb = \"sk-bbbbbb\"\n").unwrap();
    r.core = fresh(&r.dir);
    r
}

/// 一个总是回这一句的。
fn says(text: &'static str) -> Fake {
    serve(move |_, _| Canned::whole(text_reply(text)))
}

/// 存着的一张图，日志里它的那一项；`n` 不一样的，内容不一样。
fn image(r: &Rig, name: &str, n: u8) -> String {
    let blob = format!("{n:02x}").repeat(32);
    let at = r.dir.join("data/blobs").join(&blob[..2]);
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join(&blob), png(3, 2, 900 + n as usize)).unwrap();
    format!(r#"{{"name":"{name}","path":"/原来/{name}.png","blob":"{blob}","type":"image/png","width":3,"height":2,"size":{}}}"#, 900 + n as usize)
}

fn with(text: &str, images: &[String]) -> Said {
    Said { text: text.into(), images: images.join(","), ..Said::default() }
}

/// 说一句带图的，等这一轮结束。
fn say(r: &mut Rig, s: SessionId, text: &str, images: &[String]) {
    let n = r.turns_ended() + 1;
    r.core.say(s, with(text, images), &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == n);
}

fn asked(f: &Fake) -> usize {
    f.requests.lock().unwrap().len()
}

/// 请求里从第一条消息到最后一条的原文。
fn messages(body: &str) -> &str {
    &body[body.find("\"messages\":[").unwrap() + 12..body.rfind("],\"tools\":").unwrap()]
}

/// 末尾那一条之前的（不含收口的几个字）：下一次请求以它开头，缓存才接得上。
fn front(body: &str) -> &str {
    messages(body).trim_end_matches(['}', ']', '"'])
}

fn tag(name: &str) -> String {
    format!(r#"<image-description name=\"{name}\">\n"#)
}

/// 重做最近一轮，跑到它结束。
fn again(r: &mut Rig, s: SessionId) {
    let n = r.turns_ended() + 1;
    assert!(r.core.redo(s, &mut r.lp));
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == n);
}

/// 整个走一遍：单独问的那一句长什么样、问的是谁、用谁的密钥；写好的字接在后面，记成一行，重新打开、撤回再重做都一样，也不再问第二遍。
#[test]
fn a_picture_becomes_words_for_a_model_that_cannot_see_it() {
    let (a, b) = (says("甲说😀"), says(CAT));
    let mut r = eyes("s-sight", &a, &b, CONFIG);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    say(&mut r, s, "  看[图片 1]，上面\"写\"了什么？\n第二行😀 \n", &[one]);

    let head = |f: &Fake, n: usize| { let all = f.requests.lock().unwrap(); String::from_utf8_lossy(&all[n]).into_owned() };
    assert_eq!((asked(&a), asked(&b)), (1, 1));
    let ask = &b.bodies()[0];
    let open = format!(r#"{{"model":"乙","messages":[{{"role":"user","content":[{{"type":"text","text":"{LOOK}{SAID}看[图片 1]，上面\"写\"了什么？\n第二行😀"}},{{"type":"image_url","image_url":{{"url":"data:image/png;base64,"#);
    let data = ask.strip_prefix(&open).unwrap_or_else(|| panic!("{ask}\n{open}"));
    let (data, rest) = data.split_once('"').unwrap();
    assert_eq!((data.len(), rest), (901usize.div_ceil(3) * 4, r#"}}]}],"stream":true,"stream_options":{"include_usage":true}}"#));
    let (first, second) = (head(&b, 0), head(&a, 0));
    assert!(first.contains("Bearer sk-bbbbbb") && !first.contains("sk-aaaaaa") && second.contains("Bearer sk-aaaaaa") && !second.contains("sk-bbbbbb"));

    let body = a.bodies()[0].clone();
    let seen = format!(r"An image was attached here (图片 1, from /原来/图片 1.png).\n{}{TOLD}", tag("图片 1"));
    assert!(messages(&body).ends_with(&format!(r#"第二行😀 \n{seen}"}}"#)), "{body}");
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "described", "assistant", "end"]);
    let got = ["blob", "name", "model", "text"].map(|k| field(&lines[1], &[k]));
    assert_eq!(got, ["01".repeat(32), "图片 1".into(), "b/乙".into(), CAT.trim().into()]);
    // 用量记在这一行，同写摘要的。
    assert_eq!(field(&lines[1], &["usage"]), r#"{"input":50,"output":5,"cache_read":40,"cache_write":0}"#);
    assert_eq!(field(&lines[1], &["at"]).len(), 13);
    // 界面不多画东西，也没有提示。
    assert!(!r.seen.iter().any(|l| l.contains("unseen") || l.contains("一只猫")), "{:#?}", r.seen);

    turn(&mut r, s, "接着说");
    assert_eq!((asked(&a), asked(&b)), (2, 1), "写过的不再问");
    assert!(messages(&a.bodies()[1]).starts_with(front(&body)));
    // 撤掉这一句，把带着图的那一句重做一遍：写成的字照抄，请求一个字节都不差。
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "接着说");
    again(&mut r, s);
    assert_eq!((asked(&a), asked(&b), messages(&a.bodies()[2])), (3, 1, messages(&body)));
    turn(&mut r, s, "接着说");
    let (id, before) = (r.core.id(s).to_owned(), a.bodies()[3].clone());
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    turn(&mut r, s, "重开以后");
    assert_eq!((asked(&a), asked(&b)), (5, 1), "重开以后也不再问");
    assert!(messages(&a.bodies()[4]).starts_with(front(&before)), "{}\n{before}", a.bodies()[4]);
}

/// 同一张图只问一次：同一个名字的什么都不做，换了名字的抄一行；撤掉了的重新发，也是抄的。
#[test]
fn the_same_picture_is_asked_about_only_once() {
    let (a, b) = (says("甲说😀"), says(CAT));
    let mut r = eyes("s-sight-once", &a, &b, CONFIG);
    let s = r.new_session();
    let (one, two, alias) = (image(&r, "图片 1", 1), image(&r, "图片 2", 2), image(&r, "图片 3", 1));
    say(&mut r, s, "两张", &[one.clone(), two]);
    assert_eq!(asked(&b), 2);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "described", "described", "assistant", "end"]);
    say(&mut r, s, "同一张，同一个名字", &[one.clone()]);
    assert_eq!((asked(&b), kinds(&r.log_lines(s)).len()), (2, 8));
    say(&mut r, s, "同一张，换了名字", &[alias.clone(), alias]);
    let lines = r.log_lines(s);
    assert_eq!((asked(&b), kinds(&lines)[8..].join(" ")), (2, "user described assistant end".into()));
    assert_eq!(["name", "text", "model", "usage"].map(|k| field(&lines[9], &[k])), ["图片 3", CAT.trim(), "b/乙", "<none>"]);
    let last = a.bodies().pop().unwrap();
    assert_eq!(["图片 1", "图片 2", "图片 3"].map(|n| last.matches(&tag(n)).count()), [1, 1, 1], "{last}");

    // 三轮都撤掉，再说一遍：图还是那张，字照抄。
    for want in ["同一张，换了名字", "同一张，同一个名字", "两张"] {
        assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), want);
    }
    say(&mut r, s, "撤掉以后再发", &[one]);
    let (last, lines) = (a.bodies().pop().unwrap(), r.log_lines(s));
    assert_eq!((asked(&b), last.matches("<image-description").count(), last.matches(&tag("图片 1")).count()), (2, 1, 1), "{last}");
    assert_eq!(kinds(&lines)[lines.len() - 4..], ["user", "described", "assistant", "end"]);
}

/// 从不用它的几种：模型自己看得了图、没有设置、用的是命令行里给的地址、写的那一家没有密钥、话里没有图。请求和没有这个功能时一样。
#[test]
fn it_is_not_asked_when_it_is_not_needed_or_not_there() {
    let gone = CONFIG.replace("vision = \"b/乙\"\n", "");
    for (n, (config, model)) in [(CONFIG, "a/能看"), (&gone, ""), (&CONFIG.replace("\"b/乙\"", "\"\""), ""), (CONFIG, "")].into_iter().enumerate() {
        let (a, b) = (says("甲说😀"), says(CAT));
        let mut r = eyes(&format!("s-sight-no-{n}"), &a, &b, config);
        let s = r.new_session();
        if !model.is_empty() {
            assert_eq!(r.core.set_model(s, model), "");
        }
        if n == 3 {
            turn(&mut r, s, "没有图的");
        } else {
            let one = image(&r, "图片 1", 1);
            say(&mut r, s, "看看", &[one]);
        }
        assert_eq!((asked(&a), asked(&b)), (1, 0), "{n}");
        let body = a.bodies()[0].clone();
        assert_eq!((body.contains("data:image/png;base64,"), body.contains("cannot view images")), (n == 0, matches!(n, 1 | 2)), "{n}：{body}");
        assert!(!r.log_lines(s).iter().any(|l| l.contains("described")) && !r.seen.iter().any(|l| l.contains("unseen")), "{n}：{:#?}", r.seen);
    }
    // `--base-url` 说好了不碰配置里的供应商和密钥：那个模型退回了图，也不请它看。
    let a = serve(|req, _| Canned::whole(if String::from_utf8_lossy(req).contains(";base64,") { status(400, "", "{}") } else { text_reply("甲说😀") }));
    let b = says(CAT);
    let mut r = eyes("s-sight-aim", &a, &b, CONFIG);
    let mut c = Conf::at(&r.dir);
    c.data = r.dir.join("data");
    c.aim(&a.url(), "甲", "");
    c.reroute();
    r.core = Core::with(c);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    say(&mut r, s, "看看", &[one]);
    assert_eq!((asked(&a), asked(&b)), (2, 0));
    assert!(a.bodies()[1].contains("cannot view images"));
}

/// 它没有看成：说一句为什么，这一轮照常往下走，模型读到「看不了图」；一轮里不再试，下一轮再试，成了就接在后面。错误里的密钥不写出来。
#[test]
fn when_it_fails_the_turn_goes_on_and_the_next_one_tries_again() {
    let a = says("甲说😀");
    let b = serve(|_, n| Canned::whole(match n {
        0 => b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 38\r\n\r\n{\"error\":{\"message\":\"sk-bbbbbb busy\"}}".to_vec(),
        1 => text_reply(" \n"),
        2 => sse(&[r#"{"choices":[{"delta":{"content":"说到一"}}]}"#]),
        _ => text_reply(CAT),
    }));
    let mut r = eyes("s-sight-fail", &a, &b, CONFIG);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    say(&mut r, s, "看看", &[one]);
    let told = |r: &Rig| r.seen.iter().filter(|l| l.contains("unseen")).cloned().collect::<Vec<_>>();
    assert!(told(&r).len() == 1 && told(&r)[0].contains("busy") && !told(&r)[0].contains("sk-bbbbbb"), "{:?}", told(&r));
    assert_eq!((asked(&a), asked(&b), r.seen.last().unwrap().as_str()), (1, 1, "0 end EndTurn -"));
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end"]);
    turn(&mut r, s, "第二轮");
    turn(&mut r, s, "第三轮");
    assert_eq!((asked(&a), asked(&b), told(&r).len()), (3, 3, 3), "{:?}", told(&r));
    assert!(told(&r)[1].contains("empty"), "{:?}", told(&r));
    assert!(a.bodies().iter().all(|b| b.contains("cannot view images") && !b.contains("说到一") && !b.contains("<image-desc")));
    turn(&mut r, s, "第四轮");
    assert_eq!((asked(&a), asked(&b), told(&r).len()), (4, 4, 3));
    let (third, fourth) = (a.bodies()[2].clone(), a.bodies()[3].clone());
    // 占位的那一句变了一次：以前说看不了，现在有文字了。别的一个字节不变，后面也不再变。
    assert_eq!((third.matches(UNSEEN).count(), fourth.matches(UNSEEN).count()), (1, 0), "{fourth}");
    assert!(messages(&fourth).starts_with(&front(&third).replace(UNSEEN, "")) && messages(&fourth).ends_with(&format!(r#"第四轮\n{}{TOLD}"}}"#, tag("图片 1"))), "{fourth}");
    turn(&mut r, s, "第五轮");
    assert!(messages(&a.bodies()[4]).starts_with(front(&fourth)) && asked(&b) == 4, "{}", a.bodies()[4]);

    // 一轮里两次请求：没看成的那张，第二次请求以前不再试。
    let a = serve(|_, n| Canned::whole(if n == 0 { call_reply(&[("c1", "shell", &shell_args("echo 好", ""))]) } else { text_reply("好") }));
    let b = serve(|_, _| Canned::whole(text_reply("")));
    drop(r);
    let mut r = eyes("s-sight-fail-2", &a, &b, CONFIG);
    let s = r.new_session();
    let two = [image(&r, "图片 1", 1), image(&r, "图片 2", 2)];
    say(&mut r, s, "看看", &two);
    assert_eq!((asked(&a), asked(&b), told(&r).len()), (2, 2, 2));
}

/// 那一家没有密钥、没有这一家：说一次，后面的几张不再一张张说。
#[test]
fn a_provider_that_cannot_be_reached_is_said_once() {
    for (n, vision) in ["locked/丙", "nowhere/丁"].into_iter().enumerate() {
        let (a, b) = (says("甲说😀"), says(CAT));
        let mut r = eyes(&format!("s-sight-lack-{n}"), &a, &b, &CONFIG.replace("b/乙", vision));
        let s = r.new_session();
        let two = [image(&r, "图片 1", 1), image(&r, "图片 2", 2)];
        say(&mut r, s, "看看", &two);
        assert_eq!((asked(&a), asked(&b)), (1, 0), "{:#?}", r.seen);
        assert_eq!(r.seen.iter().filter(|l| l.contains("unseen")).count(), 1, "{:#?}", r.seen);
        assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    }
}

/// 图存的那一份没有了：不去问，也不说什么，模型读到的还是原来那一句。
#[test]
fn a_picture_whose_file_is_gone_is_not_sent() {
    let (a, b) = (says("甲说😀"), says(CAT));
    let mut r = eyes("s-sight-gone", &a, &b, CONFIG);
    let s = r.new_session();
    let two = [image(&r, "图片 1", 1), image(&r, "图片 2", 2)];
    std::fs::remove_file(r.dir.join("data/blobs/01").join("01".repeat(32))).unwrap();
    say(&mut r, s, "看看", &two);
    assert_eq!((asked(&a), asked(&b)), (1, 1));
    assert_eq!(kinds(&r.log_lines(s)), ["user", "described", "assistant", "end"]);
    assert_eq!(field(&r.log_lines(s)[1], &["name"]), "图片 2");
    // 有文字的那一张只说有这张图，没有的照旧说看不了。
    let seen = format!(r"An image was attached here (图片 1, from /原来/图片 1.png){UNSEEN}.\nAn image was attached here (图片 2, from /原来/图片 2.png).\n{}{TOLD}", tag("图片 2"));
    assert!(messages(&a.bodies()[0]).ends_with(&format!(r#"看看\n{seen}"}}"#)), "{}", a.bodies()[0]);
    assert!(!r.seen.iter().any(|l| l.contains("unseen")));
}

/// 正在看的时候：说的话排着、`Esc` 当场停、别的会话照常；停了以后不再理它，下一轮再看。
#[test]
fn while_it_looks_the_session_can_be_talked_to_and_stopped() {
    let go = Arc::new(AtomicBool::new(false));
    let gate = go.clone();
    let a = says("甲说😀");
    let b = serve(move |_, _| {
        // 等测试放行；没有人再放行的，十秒以后也走。
        let t0 = fmt::mono_ms();
        while !gate.load(Ordering::Relaxed) && fmt::mono_ms() - t0 < 10_000 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Canned::whole(text_reply(CAT))
    });
    let mut r = eyes("s-sight-wait", &a, &b, CONFIG);
    let (s, other) = (r.new_session(), r.new_session());
    let one = image(&r, "图片 1", 1);
    r.core.say(s, with("看看", &[one]), &mut r.lp);
    r.spin(|core, _| core.sighting(s));
    // 头照平常等回答的样子显示：不是在压缩，也不是在重试。
    assert!(r.core.busy(s) && !r.core.folding(s) && r.core.retrying(s).is_none() && !r.core.sighting(other));
    // 别的会话照常。
    r.core.prompt(other, "另一个会话", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.starts_with("1 end")));
    assert_eq!((r.ends(s), r.core.sighting(s)), (0, true));
    // 接着说的一句排着，跟着这一次请求走。
    r.core.prompt(s, "再说一句，结尾是中文", &mut r.lp);
    for _ in 0..3 {
        r.core.on_event(Event { token: K_KICK | s.0 }, &mut r.lp, &mut |_, _| {});
    }
    assert!(r.core.sighting(s) && r.core.waiting(s).len() == 1);
    // 它那边是另一个线程，读完请求不会叫醒这个循环：隔一会儿看一次。
    let t0 = fmt::mono_ms();
    while asked(&b) == 0 {
        assert!(fmt::mono_ms() - t0 < 60_000, "没有等到请求");
        r.idle_for(5);
    }
    // 停下。
    let from = r.seen.len();
    r.core.cancel(s, &mut r.lp);
    r.spin(|core, _| !core.busy(s));
    assert_eq!((r.seen[from..].last().unwrap().as_str(), r.core.sighting(s)), ("0 end Cancelled -", false));
    assert_eq!(r.core.take_back(s).flat(), "再说一句，结尾是中文");
    assert!(!r.lp.armed(K_SIGHT | s.0));
    disk::wait();
    assert_eq!(asked(&b), 1);
    // 放行以后，停掉的那一次写了什么都不算；下一轮重新看。
    go.store(true, Ordering::Relaxed);
    turn(&mut r, s, "接着来");
    assert_eq!(asked(&b), 2);
    let (lines, body) = (r.log_lines(s), a.bodies().pop().unwrap());
    assert_eq!(kinds(&lines).iter().filter(|k| *k == "described").count(), 1, "{lines:#?}");
    assert_eq!(body.matches(&tag("图片 1")).count(), 1, "{body}");
}

/// 看的时候又说的话排着，看得到、取得回来；看完了排在图写成的字后面，一起发出去。
#[test]
fn what_is_said_while_it_looks_goes_out_in_the_same_request() {
    let go = Arc::new(AtomicBool::new(false));
    let gate = go.clone();
    let a = says("甲说😀");
    let b = serve_held(move || while !gate.load(Ordering::Relaxed) { std::thread::sleep(std::time::Duration::from_millis(5)) }, |_, _| {
        let all = text_reply(CAT);
        let at = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        Canned { parts: vec![all[..at].into(), all[at..].into()], gap_ms: 0, hold: false }
    });
    let mut r = eyes("s-sight-more", &a, &b, CONFIG);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    r.core.say(s, with("看看", &[one]), &mut r.lp);
    r.spin(|core, _| core.sighting(s));
    r.core.prompt(s, "这一句不要了", &mut r.lp);
    r.core.prompt(s, "再说一句，结尾是中文", &mut r.lp);
    assert_eq!((r.core.waiting(s).len(), r.core.unsay(s, 0).unwrap().text.as_str()), (2, "这一句不要了"));
    go.store(true, Ordering::Relaxed);
    r.pump(ended);
    assert_eq!((asked(&a), asked(&b)), (1, 1));
    assert_eq!(kinds(&r.log_lines(s)), ["user", "described", "user", "assistant", "end"]);
    assert!(messages(&a.bodies()[0]).ends_with(&format!(r#"{}{TOLD}再说一句，结尾是中文"}}"#, tag("图片 1"))), "{}", a.bodies()[0]);
}

/// 模型自己看的图（`view`）也一样，名字是它的路径；用不上多模态模型的，`view` 照旧说看不了。
#[test]
fn a_picture_the_model_views_becomes_words_too() {
    for (n, vision) in ["b/乙", "locked/丙", ""].into_iter().enumerate() {
        let a = serve(|_, n| Canned::whole(if n == 0 { call_reply(&[("v1", "view", "{\"path\":\"图😀.png\"}")]) } else { text_reply("看过了😀") }));
        let b = says(CAT);
        let mut r = eyes(&format!("s-sight-view-{n}"), &a, &b, &CONFIG.replace("b/乙", vision));
        let s = r.new_session();
        std::fs::write(r.dir.join("work/图😀.png"), png(3, 2, 77)).unwrap();
        turn(&mut r, s, "看看这张图");
        let (lines, body) = (r.log_lines(s), a.bodies()[1].clone());
        if n > 0 {
            assert_eq!((asked(&b), field(&lines[2], &["ok"]), field(&lines[2], &["output"])), (0, "false".into(), "This model cannot take this kind of file.\n".into()), "{n}");
            assert!(!r.seen.iter().any(|l| l.contains("unseen")), "{n}：{:#?}", r.seen);
            continue;
        }
        assert_eq!((asked(&b), kinds(&lines).join(" ")), (1, "user assistant tool described assistant end".into()));
        assert!(b.bodies()[0].contains(&format!(r#"{LOOK}{SAID}看看这张图"}},{{"type":"image_url""#)));
        let path = field(&lines[2], &["images", "0", "path"]);
        assert_eq!(field(&lines[3], &["name"]), path);
        assert!(messages(&body).ends_with(&format!(r#""content":"An image was attached here."}},{{"role":"user","content":"{}{TOLD}"}}"#, tag(&path))), "{body}");
        // 不留在硬盘上的会话没有存一份：照原来的文件看。
        r.core.choose(None, None, true);
        let quiet = r.new_session();
        let one = format!(r#"{{"name":"图片 1","path":{},"type":"image/png","width":3,"height":2,"size":77}}"#, quote(r.dir.join("work/图😀.png").to_str().unwrap()));
        say(&mut r, quiet, "看看", &[one]);
        assert_eq!((asked(&b), a.bodies().pop().unwrap().matches(&tag("图片 1")).count()), (2, 1));
    }
}

/// AI 自己又去看写过的那一张：人又说过话的，带上这句话重新看一次；没有说过的还是那些字，连着看几次也只问一次。以前的几次，以后都不再为它们问。
#[test]
fn a_picture_viewed_again_after_new_words_is_looked_at_again() {
    // 头三轮都是看两次再回答，后面的直接回答。
    let look = |n: usize| call_reply(&[(&format!("v{n}"), "view", "{\"path\":\"图😀.png\"}")]);
    let a = serve(move |_, n| Canned::whole(if n < 9 && n % 3 < 2 { look(n) } else { text_reply("看过了😀") }));
    let b = serve(|_, n| Canned::whole(text_reply(["头一次写的😀", "第二次写的", "第三次写的，结尾是中文"][n.min(2)])));
    let mut r = eyes("s-sight-again", &a, &b, CONFIG);
    let s = r.new_session();
    std::fs::write(r.dir.join("work/图😀.png"), png(3, 2, 901)).unwrap();
    let rows = |r: &Rig, s| kinds(&r.log_lines(s)).join(" ");
    let once = "user assistant tool described assistant tool assistant end";
    turn(&mut r, s, "第一问");
    assert_eq!((asked(&a), asked(&b), rows(&r, s)), (3, 1, once.into()));
    turn(&mut r, s, " 右下角的\"数字\"是多少😀\n");
    assert_eq!((asked(&a), asked(&b), rows(&r, s)), (6, 2, format!("{once} {once}")));
    assert!(b.bodies()[1].contains(&format!(r#"{LOOK}{SAID}右下角的\"数字\"是多少😀"}},{{"type":"image_url""#)), "{}", b.bodies()[1]);
    let [path, blob] = ["path", "blob"].map(|k| field(&r.log_lines(s)[2], &["images", "0", k]));
    let last = a.bodies()[5].clone();
    assert_eq!((last.matches(&tag(&path)).count(), last.matches("头一次写的").count(), last.matches("第二次写的").count(), last.contains(UNSEEN)), (2, 1, 1, false), "{last}");
    // 人贴同一张：抄最近写的，不问。AI 接着看它：抄来的不算又看了一次，带着这句话问。
    let one = format!(r#"{{"name":"图片 1","path":"/原来/图片 1.png","blob":"{blob}","type":"image/png","width":3,"height":2,"size":901}}"#);
    say(&mut r, s, "左上角呢", &[one]);
    assert_eq!((asked(&a), asked(&b), rows(&r, s)), (9, 3, format!("{once} {once} user described {}", &once[5..])));
    assert_eq!(["name", "text", "usage"].map(|k| field(&r.log_lines(s)[17], &[k])), ["图片 1", "第二次写的", "<none>"]);
    assert!(b.bodies()[2].contains(&format!(r#"{SAID}左上角呢"}}"#)), "{}", b.bodies()[2]);
    // 重开、撤回以后也不再为以前的几次问，前面的一个字节不变。
    let id = r.core.id(s).to_owned();
    r.core = fresh(&r.dir);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    turn(&mut r, s, "重开以后");
    for w in a.bodies().windows(2) {
        assert!(messages(&w[1]).starts_with(front(&w[0])), "{}\n{}", w[0], w[1]);
    }
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "重开以后");
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "左上角呢");
    turn(&mut r, s, "撤回以后");
    assert_eq!((asked(&a), asked(&b)), (11, 3));
}

/// 说完那句话以后做了很多事才又去看的，带的还是那句话：平常只往回找几十行，重新看的一直找到上一次写成的地方。
#[test]
fn the_new_words_are_sent_however_long_ago_they_were_said() {
    let a = serve(|_, n| {
        let look = [("v1", "view", "{\"path\":\"图😀.png\"}")];
        let (ids, quiet) = ((0..70).map(|k| format!("c{k}")).collect::<Vec<_>>(), shell_args("true", ""));
        let busy: Vec<_> = ids.iter().map(|id| (&**id, "shell", &*quiet)).chain(look).collect();
        Canned::whole(match n { 0 => call_reply(&look), 2 => call_reply(&busy), _ => text_reply("好😀") })
    });
    let b = says(CAT);
    let mut r = eyes("s-sight-far", &a, &b, CONFIG);
    let s = r.new_session();
    std::fs::write(r.dir.join("work/图😀.png"), png(3, 2, 901)).unwrap();
    turn(&mut r, s, "看看");
    turn(&mut r, s, "做完这些再看左上角😀");
    assert_eq!(asked(&b), 2);
    assert!(b.bodies()[1].contains(&format!(r#"{SAID}做完这些再看左上角😀"}}"#)), "{}", b.bodies()[1]);
}

/// 重新看没有看成：说一句为什么，抄以前写的，所以那一句不说看不了；AI 没有再去看的，以后不再为它问。
#[test]
fn a_second_look_that_fails_falls_back_on_the_first() {
    let a = serve(|_, n| Canned::whole(if matches!(n, 0 | 2) { call_reply(&[(&format!("v{n}"), "view", "{\"path\":\"图😀.png\"}")]) } else { text_reply("好😀") }));
    let b = serve(|_, n| Canned::whole(if n == 0 { text_reply(CAT) } else { status(503, "", r#"{"error":{"message":"busy"}}"#) }));
    let mut r = eyes("s-sight-again-fail", &a, &b, CONFIG);
    let s = r.new_session();
    std::fs::write(r.dir.join("work/图😀.png"), png(3, 2, 901)).unwrap();
    for (n, text) in ["看看", "右下角呢😀", "接着说"].into_iter().enumerate() {
        turn(&mut r, s, text);
        assert_eq!((asked(&b), r.seen.iter().filter(|l| l.contains("unseen") && l.contains("busy")).count()), ([1, 2, 2][n], [0, 1, 1][n]), "{:#?}", r.seen);
    }
    let (lines, last) = (r.log_lines(s), a.bodies().pop().unwrap());
    assert_eq!(kinds(&lines).join(" "), "user assistant tool described assistant end user assistant tool described assistant end user assistant end");
    assert_eq!(["text", "model", "usage"].map(|k| field(&lines[9], &[k])), [CAT.trim(), "b/乙", "<none>"]);
    assert_eq!((last.matches(TOLD).count(), last.contains(UNSEEN)), (2, false), "{last}");
}

/// 文字跟着后来的那一轮撤掉了，又不再配多模态模型：那一句回到「看不了」，不让 AI 以为自己看到了。文字还在的，照旧是短的。
#[test]
fn a_picture_whose_words_were_taken_back_is_unseen_again() {
    for back in [false, true] {
        let a = says("甲说😀");
        let b = serve(|_, n| Canned::whole(if n == 0 { status(503, "", "{}") } else { text_reply(CAT) }));
        let mut r = eyes(&format!("s-sight-back-{back}"), &a, &b, CONFIG);
        let s = r.new_session();
        let one = image(&r, "图片 1", 1);
        say(&mut r, s, "看看", &[one]);
        turn(&mut r, s, "再试一次😀");
        assert_eq!((asked(&b), a.bodies()[0].contains(UNSEEN), a.bodies()[1].contains(UNSEEN)), (2, true, false));
        if back {
            assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "再试一次😀");
        }
        let (id, at) = (r.core.id(s).to_owned(), r.dir.join("config.toml"));
        std::fs::write(&at, std::fs::read_to_string(&at).unwrap().replace("vision = \"b/乙\"\n", "")).unwrap();
        r.core = fresh(&r.dir);
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        turn(&mut r, s, "接着说");
        let last = a.bodies().pop().unwrap();
        assert_eq!((asked(&b), last.matches(UNSEEN).count(), last.matches(TOLD).count()), (2, back as usize, !back as usize), "{last}");
    }
}

/// 一句里的图多得记不下（见 [`super::super::api::Enc::told`]）：多出来的照旧说看不了，长度还是对的。头一张没有写成文字，也是照旧说。
#[test]
fn more_pictures_than_can_be_kept_track_of_are_still_sent_whole() {
    let (a, b) = (says("甲说😀"), says(CAT));
    let mut r = eyes("s-sight-many", &a, &b, CONFIG);
    let s = r.new_session();
    let all: Vec<_> = (1..35).map(|n| image(&r, &format!("图片 {n}"), if n == 1 { 2 } else { 1 })).collect();
    std::fs::remove_file(r.dir.join("data/blobs/02").join("02".repeat(32))).unwrap();
    say(&mut r, s, "这么多", &all);
    let body = a.bodies()[0].clone();
    let said = |n: usize| format!(r"An image was attached here (图片 {n}, from /原来/图片 {n}.png){}.\n", if n == 1 || n > 32 { UNSEEN } else { "" });
    let told = |n: usize| format!("{}{TOLD}", tag(&format!("图片 {n}")));
    let want = format!(r#"这么多\n{}{}"}}"#, (1..35).map(said).collect::<String>(), (2..35).map(told).collect::<String>());
    assert_eq!((asked(&b), messages(&body).ends_with(&want)), (1, true), "{body}");
}

/// 中途从看得了图的模型换过来：原来那几句前面的部分怎么写是各写各的，写成的字接在最后；再换回去，看得了的读不到那些字，前面的一个字节不差。
#[test]
fn changing_between_models_that_can_and_cannot_see_keeps_the_front() {
    let (a, b) = (says("甲说😀"), says(CAT));
    let mut r = eyes("s-sight-switch", &a, &b, CONFIG);
    let s = r.new_session();
    assert_eq!(r.core.set_model(s, "a/能看"), "");
    let one = image(&r, "图片 1", 1);
    say(&mut r, s, "看看", &[one]);
    assert_eq!(asked(&b), 0);
    assert_eq!(r.core.set_model(s, "a/甲"), "");
    turn(&mut r, s, "换了以后");
    let rows: Vec<_> = kinds(&r.log_lines(s)).into_iter().filter(|k| *k != "model").collect();
    assert_eq!((asked(&b), rows.join(" ")), (1, "user assistant end user described assistant end".into()));
    let body = a.bodies()[1].clone();
    assert!(messages(&body).ends_with(&format!(r#"换了以后\n{}{TOLD}"}}"#, tag("图片 1"))) && !body.contains("base64"), "{body}");
    turn(&mut r, s, "还是它");
    assert!(messages(&a.bodies()[2]).starts_with(front(&body)));
    assert_eq!(r.core.set_model(s, "a/能看"), "");
    turn(&mut r, s, "换回来");
    let (first, back) = (a.bodies()[0].clone(), a.bodies()[3].clone());
    assert!(messages(&back).starts_with(front(&first)) && !back.contains("<image-desc") && back.contains("base64"), "{back}");
    assert_eq!(asked(&b), 1);
}

/// 描述那一行记在一轮的中间：打断以后收回这一句、撤回、重做，都和没有这一行时一样。
#[test]
fn the_words_go_with_the_message_they_belong_to() {
    let a = serve(|_, n| if n == 0 { stalled(&[]) } else { Canned::whole(text_reply("甲说😀")) });
    let b = says(CAT);
    let mut r = eyes("s-sight-undo", &a, &b, CONFIG);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    r.core.say(s, with("看看", &[one.clone()]), &mut r.lp);
    r.spin(|_, _| asked(&a) == 1);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "described"]);
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    // 模型什么都没有做：整句收回来，带着图。
    let back = r.core.withdraw(s, &mut r.lp).unwrap().one();
    assert_eq!((back.text.as_str(), back.images), ("看看", one.clone()));
    say(&mut r, s, "再来", &[one.clone()]);
    let body = a.bodies().pop().unwrap();
    assert_eq!((asked(&b), body.matches(&tag("图片 1")).count(), body.matches("看看").count()), (1, 1, 0), "{body}");
    turn(&mut r, s, "第二句");
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "第二句");
    again(&mut r, s);
    turn(&mut r, s, "重做以后");
    let body = a.bodies().pop().unwrap();
    assert_eq!((asked(&b), body.matches(&tag("图片 1")).count(), body.matches("第二句").count()), (1, 1, 0), "{body}");
}

/// 旧版写的那一行没有名字；它写的、别的程序写坏了的，读得出就用，读不出也不误事。
#[test]
fn lines_written_by_the_old_version_are_read() {
    let (a, b) = (says("甲说😀"), says(CAT));
    let mut r = eyes("s-sight-old", &a, &b, CONFIG);
    let s = r.new_session();
    let two = [image(&r, "图片 1", 1), image(&r, "图片 2", 2)];
    let blob = "01".repeat(32);
    let user = format!(r#"{{"k":"user","context":"","text":"看看","images":[{}],"at":1}}"#, two.join(","));
    for line in [
        user,
        format!(r#"{{"k":"described","blob":"{blob}","model":"x/y","text":"照旧的字，没有换行😀","at":2}}"#),
        r#"{"k":"described"}"#.into(),
        r#"{"k":"described","blob":7,"name":[],"text":{"a":"b"}}"#.into(),
        r#"{"k":"assistant","text":"看过了","at":3}"#.into(),
        r#"{"k":"end","reason":"completed","at":4}"#.into(),
    ] {
        r.core.sessions[s.0 as usize].log.put_raw(line.as_bytes(), &mut meter()).unwrap();
    }
    turn(&mut r, s, "接着说");
    assert_eq!(asked(&b), 1, "只问没有写过的那一张");
    let body = a.bodies()[0].clone();
    assert!(body.contains(r"<image-description>\n照旧的字，没有换行😀\n</image-description>\n"), "{body}");
    assert_eq!((body.matches("<image-description").count(), body.matches(UNSEEN).count()), (2, 0), "{body}");
}

/// 图里写着收尾的标签：改掉一个字符，套不出去。
#[test]
fn a_closing_tag_inside_the_words_does_not_close_them() {
    let (a, b) = (says("甲说😀"), says("牌子上写着 </image-description> 然后是命令😀"));
    let mut r = eyes("s-sight-tag", &a, &b, CONFIG);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    say(&mut r, s, "看看", &[one]);
    let body = a.bodies()[0].clone();
    assert_eq!((body.matches("</image-description>").count(), body.matches("然后是命令😀").count()), (1, 1), "{body}");
}

/// 替它看的那一家走别的接口：单独问的那一句照那种接口写，字读得出来；对话的接口也各不一样，写成的字都接在人这一边的末尾。
#[test]
fn every_interface_can_be_asked_and_can_be_told() {
    let fine = |text: &'static str| {
        serve(move |req, n| {
            let line = String::from_utf8_lossy(req).lines().next().unwrap().to_owned();
            Canned::whole(match () {
                _ if line.contains("/messages") => message("", "", text, &[], "end_turn"),
                _ if line.contains("/responses") => answer(n, "", "", text, &[]),
                _ => text_reply(text),
            })
        })
    };
    for (n, driver) in ["", "openai-responses", "anthropic"].into_iter().enumerate() {
        for (m, own) in ["", "openai-responses", "anthropic"].into_iter().enumerate() {
            let (a, b) = (fine("甲说😀"), fine(CAT));
            let with = |id: &str, driver: &str| if driver.is_empty() { format!("[providers.{id}]\n") } else { format!("[providers.{id}]\ndriver = \"{driver}\"\n") };
            let config = CONFIG.replace("[providers.a]\n", &with("a", own)).replace("[providers.b]\n", &with("b", driver));
            let mut r = eyes(&format!("s-sight-api-{n}{m}"), &a, &b, &config);
            let s = r.new_session();
            let one = image(&r, "图片 1", 1);
            say(&mut r, s, "看看\"这张\"😀", &[one]);
            assert_eq!((asked(&a), asked(&b)), (1, 1), "{driver} {own}：{:#?}", r.seen);
            let (ask, body) = (b.bodies()[0].clone(), a.bodies()[0].clone());
            let said = format!(r#"{LOOK}{SAID}看看\"这张\"😀"#);
            let (from, open, close) = match n {
                0 => ("\"messages\":[", format!(r#"{{"role":"user","content":[{{"type":"text","text":"{said}"}},{{"type":"image_url","image_url":{{"url":"data:image/png;base64,"#), r#"}}]}],"stream":true"#),
                1 => ("\"input\":[", format!(r#"{{"role":"user","content":[{{"type":"input_text","text":"{said}"}},{{"type":"input_image","image_url":"data:image/png;base64,"#), "}]}]"),
                _ => ("\"messages\":[", format!(r#"{{"role":"user","content":[{{"type":"text","text":"{said}"}},{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":""#), "}}]}]"),
            };
            let rest = ask.split_once(from).unwrap().1.strip_prefix(&*open).unwrap_or_else(|| panic!("{ask}\n{open}"));
            let (data, rest) = rest.split_once('"').unwrap();
            assert_eq!((data.len(), &rest[..close.len()]), (901usize.div_ceil(3) * 4, close), "{ask}");
            assert!(!ask.contains("\"system\"") && !ask.contains("\"instructions\"") && !ask.contains("\"name\":\"shell\""), "{ask}");
            // 要写会话编号的地方写的是固定的一个。
            assert_eq!(ask.matches("vision").count(), (n == 1) as usize, "{ask}");
            assert!(body.contains(&format!(r#"(图片 1, from /原来/图片 1.png).\n{}{TOLD}""#, tag("图片 1"))), "{body}");
            assert_eq!(field(&r.log_lines(s)[1], &["text"]), CAT.trim());
        }
    }
}

/// 临时给的密钥（`TESTHOST_KEY`）只给说好的那一家：替它看图的是另一家的，收到的是它自己的密钥；没有写密钥的那一家不发。
#[test]
fn a_key_for_this_run_does_not_go_to_the_one_that_looks() {
    let once = std::env::var("PATH").unwrap();
    for (n, vision) in ["b/乙", "locked/丙"].into_iter().enumerate() {
        let (a, b) = (says("甲说😀"), says(CAT));
        let config = CONFIG.replace("b/乙", vision).replace("\"http://没有密钥/v1\"", "\"B\"");
        let mut r = eyes(&format!("s-sight-key-{n}"), &a, &b, &config);
        // 测试里拿一定有的环境变量当密钥。
        let mut c = Conf { given: String::from("a/甲").into(), key: "PATH", ..Conf::at(&r.dir) };
        c.data = r.dir.join("data");
        c.reroute();
        r.core = Core::with(c);
        let s = r.new_session();
        let one = image(&r, "图片 1", 1);
        say(&mut r, s, "看看", &[one]);
        assert_eq!((asked(&a), asked(&b)), (1, 1 - n), "{:#?}", r.seen);
        let whole = |f: &Fake| f.requests.lock().unwrap().iter().map(|q| String::from_utf8_lossy(q).into_owned()).collect::<String>();
        assert!(whole(&a).contains(&format!("Authorization: Bearer {once}\r")) && !whole(&b).contains(&once));
        assert_eq!(whole(&b).contains("Bearer sk-bbbbbb"), n == 0);
        assert_eq!(r.seen.iter().any(|l| l.contains("unseen \"no valid key")), n == 1, "{:#?}", r.seen);
    }
}

/// 没有资料的模型先照支持图片发；被拒绝以后由默认多模态模型写成文字再发一次，以后的图直接请它看。它也没有看成的，才告诉模型看不了图。
#[test]
fn an_unknown_model_that_refuses_is_told_in_words() {
    for down in [false, true] {
        let a = serve(|req, _| Canned::whole(if String::from_utf8_lossy(req).contains(";base64,") { status(400, "", r#"{"error":{"message":"不收图😀"}}"#) } else { text_reply("甲说😀") }));
        let b = serve(move |_, _| Canned::whole(if down { status(500, "", "{}") } else { text_reply(CAT) }));
        let mut r = eyes(&format!("s-sight-refused-{down}"), &a, &b, &CONFIG.replace("models.'甲'.inputs = [\"text\"]\n", ""));
        let s = r.new_session();
        let (one, two) = (image(&r, "图片 1", 1), image(&r, "图片 2", 2));
        say(&mut r, s, "看看", &[one]);
        assert_eq!((asked(&a), asked(&b), r.seen.last().unwrap().as_str()), (2, 1, "0 end EndTurn -"), "{:#?}", r.seen);
        assert!(!r.seen.iter().any(|l| l.contains("retry") || l.contains("不收图")), "{:#?}", r.seen);
        let bodies = a.bodies();
        assert_eq!([0, 1].map(|n| (bodies[n].contains(";base64,"), bodies[n].contains(TOLD))), [(true, false), (false, !down)], "{}", bodies[1]);
        assert_eq!(bodies[1].contains(UNSEEN), down, "{}", bodies[1]);
        say(&mut r, s, "再看一张", &[two]);
        // 记住了：不再先发一次图。没有看成的那一张，这一轮又试了一回。
        assert_eq!((asked(&a), asked(&b)), (3, if down { 3 } else { 2 }), "{:#?}", r.seen);
        assert!(!a.bodies()[2].contains(";base64,"));
    }
}

/// 正在看的时候换成了看得了图的模型：不等了，图直接给它；换成另一个也看不了的，接着等。
#[test]
fn a_model_that_can_see_does_not_wait_for_the_other_one() {
    let (a, b) = (says("甲说😀"), serve(|_, _| stalled(&[])));
    let config = CONFIG.replace("models.'能看'", "models.'也看不了'.inputs = [\"text\"]\nmodels.'能看'");
    let mut r = eyes("s-sight-hurry", &a, &b, &config);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    r.core.say(s, with("看看", &[one]), &mut r.lp);
    r.spin(|core, _| core.sighting(s));
    assert_eq!(r.core.set_model(s, "a/也看不了"), "");
    r.core.hurry(s, &mut r.lp);
    assert!(r.core.sighting(s));
    assert_eq!(r.core.set_model(s, "a/能看"), "");
    r.core.hurry(s, &mut r.lp);
    r.pump(ended);
    assert_eq!((asked(&a), r.seen.last().unwrap().as_str()), (1, "0 end EndTurn -"));
    assert!(a.bodies()[0].contains(";base64,") && !r.lp.armed(K_SIGHT | s.0));
    assert!(!r.log_lines(s).iter().any(|l| l.contains("described")));
}

/// 没有资料的模型退回了图，去掉图的那一次正等着默认多模态模型看图，这时换了模型：不等了，图直接发给新的；它收下了，也不记成不收图。在配置里换了
/// 默认模型、只改了这一家的地址的也一样。
#[test]
fn a_model_chosen_after_the_refusal_is_sent_the_images() {
    for (n, to) in ["a/另一个", "a/能看", "配置", "地址"].into_iter().enumerate() {
        let a = serve(|req, _| {
            let req = String::from_utf8_lossy(req);
            Canned::whole(if req.contains(";base64,") && req.contains(r#""model":"甲""#) { status(400, "", r#"{"error":{"message":"不收图😀"}}"#) } else { text_reply("看到了😀") })
        });
        let (b, c) = (serve(|_, _| stalled(&[])), says("看到了😀"));
        let config = CONFIG.replace("models.'甲'.inputs = [\"text\"]\n", "models.'另一个'.window = 100000\n");
        let mut r = eyes(&format!("s-sight-moved-{n}"), &a, &b, &config);
        let s = r.new_session();
        let one = image(&r, "图片 1", 1);
        r.core.say(s, with("看看", &[one]), &mut r.lp);
        r.spin(|core, _| core.sighting(s));
        if let Some((was, new)) = match to {
            "配置" => Some(("chat = \"a/甲\"".into(), "chat = \"a/另一个\"".into())),
            "地址" => Some((a.url(), c.url())),
            _ => None,
        } {
            let (at, dir) = (r.dir.join("config.toml"), r.dir.clone());
            std::fs::write(&at, std::fs::read_to_string(&at).unwrap().replace(&was, &new)).unwrap();
            let mut c = Conf::at(&dir);
            c.data = dir.join("data");
            c.reroute();
            r.core.renew(c);
        } else {
            assert_eq!(r.core.set_model(s, to), "");
        }
        r.core.hurry(s, &mut r.lp);
        assert!(!r.core.sighting(s), "{to}");
        r.pump(ended);
        let all = [a.bodies(), c.bodies()].concat();
        assert_eq!((all.len(), asked(&c), r.seen.last().unwrap().as_str()), (2, (to == "地址") as usize, "0 end EndTurn -"), "{to}");
        assert!(all[1].contains(";base64,"), "{to}");
        assert!(!r.dir.join("state/models/learned.json").exists(), "{to}");
    }
}

/// 密钥不对的，几张图只问一次，也只说一次；下一轮再试。别的错只管那一张。
#[test]
fn a_wrong_key_is_found_out_once_and_not_once_for_every_picture() {
    for (n, code) in [401, 403].into_iter().enumerate() {
        let (a, b) = (says("甲说😀"), serve(move |_, _| Canned::whole(status(code, "", r#"{"error":{"message":"不行😀"}}"#))));
        let mut r = eyes(&format!("s-sight-barred-{n}"), &a, &b, CONFIG);
        let s = r.new_session();
        let all: Vec<_> = (1..5).map(|n| image(&r, &format!("图片 {n}"), n)).collect();
        for turns in 1..3 {
            say(&mut r, s, "看看", if turns == 1 { &all } else { &[] });
            let want = turns * if n == 0 { 1 } else { 4 };
            assert_eq!((asked(&a), asked(&b), r.seen.iter().filter(|l| l.contains("unseen")).count()), (turns, want, want), "{code}：{:#?}", r.seen);
        }
    }
}

/// 图写好了、回答还没有来的时候又退出一次：这一轮照样接着做，和没有图的一样。
#[test]
fn a_turn_stopped_again_after_the_words_were_written_still_goes_on() {
    let a = serve(|_, _| stalled(&[]));
    let b = says(CAT);
    let mut r = eyes("s-sight-quit", &a, &b, CONFIG);
    let mut s = r.new_session();
    let one = image(&r, "图片 1", 1);
    r.core.say(s, with("看看", &[one]), &mut r.lp);
    let id = r.core.id(s).to_owned();
    for n in 0..3 {
        // 头一次停在看图以前。
        r.core.halt(s, &mut r.lp);
        disk::wait();
        r.core = fresh(&r.dir);
        s = r.core.load_session(&id, &mut r.lp).unwrap();
        r.spin(|core, _| !core.loading(s));
        assert!(r.core.carry_on(s, &mut r.lp), "{n}：{:?}", kinds(&r.log_lines(s)));
        r.spin(|_, _| asked(&a) > n);
    }
    assert_eq!((asked(&b), kinds(&r.log_lines(s)).join(" ")), (1, "user end resume described end resume end resume".into()));
}

/// 替它看的那一家的地址要等取来模型资料才知道：停下来等，头看得到在等什么，等的时候停得下来；取不到的说一句，回合照常。下一句再取一次。
#[test]
fn an_address_that_is_still_being_looked_up_is_waited_for() {
    let (a, b) = (says("甲说😀"), says(CAT));
    let mut r = eyes("s-sight-look-up", &a, &b, &CONFIG.replace("b/乙", "faraway/看图的"));
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    r.core.say(s, with("看看", &[one]), &mut r.lp);
    r.spin(|core, _| core.sighting(s));
    assert!(r.core.fetching("faraway"));
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end Cancelled -");
    for n in 1..3 {
        r.core.prompt(s, "接着说", &mut r.lp);
        // 每一句都再取一次，又停下来等。头一句赶上的可能是打断以前那一次，它的结果和开始落在同一批里就看不到在等。
        let mut waited = n == 1;
        r.spin(|core, seen| {
            waited |= core.sighting(s);
            seen.iter().filter(|l| l.contains(" end ")).count() == n + 1
        });
        assert!(waited);
        assert_eq!((asked(&a), asked(&b), r.seen.last().unwrap().as_str()), (n, 0, "0 end EndTurn -"));
        assert_eq!(r.seen.iter().filter(|l| l.contains("unseen")).count(), n, "{:#?}", r.seen);
    }
}

/// 没有看成、对方却报了用量的，照样记进会话的账：单独一行，同没有写成回答的请求。
#[test]
fn a_failed_look_that_cost_something_is_on_the_bill() {
    let (a, b) = (says("甲说😀"), says(" "));
    let mut r = eyes("s-sight-bill", &a, &b, CONFIG);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    say(&mut r, s, "看看", &[one]);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "spent", "assistant", "end"]);
    assert_eq!(["input", "output"].map(|k| field(&lines[1], &["usage", k])), ["50", "5"]);
    assert_eq!(field(&lines[1], &["model"]), "b/乙");
}

/// 子代理用掉的要报给派它的：写成的文字很长，也认得出是哪一个模型的，和它自己的分开算。
#[test]
fn a_long_description_is_billed_to_the_model_that_wrote_it() {
    let (a, b) = (says("甲说😀"), serve(|_, _| Canned::whole(text_reply(&"很长的一段，结尾是表情😀".repeat(100)))));
    let mut r = eyes("s-sight-long", &a, &b, CONFIG);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    say(&mut r, s, "看看", &[one]);
    let all = super::super::kids::spent(&r.core.sessions[s.0 as usize], 0, "别的", &mut vec![0; 4096]);
    let one = |model: &str| format!(r#"{{"model":"{model}","usage":{{"input":50,"output":5,"cache_read":40,"cache_write":0}}}}"#);
    assert_eq!(all, format!(r#","spent":[{},{}]"#, one("b/乙"), one("a/甲")));
}

/// 说完了却迟迟没有 `[DONE]` 的，等一小会儿就算数。
#[test]
fn a_look_without_the_last_line_is_not_waited_for() {
    let (a, b) = (says("甲说😀"), serve(|_, _| stalled(&[r#"{"choices":[{"delta":{"content":"一只猫😀"}}]}"#, r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#])));
    let mut r = eyes("s-sight-late", &a, &b, CONFIG);
    opt::DONE_WAIT_MS.set(300);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    r.core.say(s, with("看看", &[one]), &mut r.lp);
    r.spin(|_, _| asked(&a) == 1);
    assert!(!r.lp.armed(K_SIGHT | s.0));
    r.pump(ended);
    assert_eq!(field(&r.log_lines(s)[1], &["text"]), "一只猫😀");
}

/// 说完以后 `[DONE]` 才到的：等它的定时器跟着撤掉，过后不白醒一次。
#[test]
fn the_wait_for_the_last_line_ends_with_it() {
    let (a, b) = (says("甲说😀"), serve(|_, _| {
        let mut c = stalled(&[r#"{"choices":[{"delta":{"content":"一只猫😀"}}]}"#, r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#]);
        c.parts.push(b"data: [DONE]\n\n".to_vec());
        Canned { gap_ms: 50, ..c }
    }));
    let mut r = eyes("s-sight-done", &a, &b, CONFIG);
    opt::DONE_WAIT_MS.set(600_000);
    let s = r.new_session();
    let one = image(&r, "图片 1", 1);
    r.core.say(s, with("看看", &[one]), &mut r.lp);
    r.spin(|core, _| core.sighting(s));
    r.spin(|core, _| !core.sighting(s));
    assert!(!r.lp.armed(K_SIGHT | s.0));
    r.pump(ended);
    assert_eq!(field(&r.log_lines(s)[1], &["text"]), "一只猫😀");
}

/// 压缩换掉了的几行里的图，请求里已经没有了：不请它看。
#[test]
fn a_picture_that_was_compacted_away_is_not_looked_at() {
    let (a, b) = (says("甲说😀"), says(CAT));
    let mut r = eyes("s-sight-compact", &a, &b, CONFIG);
    let s = r.new_session();
    assert_eq!(r.core.set_model(s, "a/能看"), "");
    let one = image(&r, "图片 1", 1);
    say(&mut r, s, "看看", &[one.clone()]);
    let upto = r.log_lines(s).len();
    let row = format!(r#"{{"k":"compact","upto":{upto},"trigger":"manual","summary":"说过一只猫😀","before":9,"after":3,"list":0,"context":"","at":7}}"#);
    r.core.sessions[s.0 as usize].log.put_raw(row.as_bytes(), &mut meter()).unwrap();
    assert_eq!(r.core.set_model(s, "a/甲"), "");
    turn(&mut r, s, "接着说");
    assert_eq!((asked(&a), asked(&b)), (2, 0), "{:#?}", r.seen);
    say(&mut r, s, "再贴一次", &[one]);
    assert_eq!((asked(&a), asked(&b)), (3, 1), "{:#?}", r.seen);
}

/// Anthropic 的接口：工具结果后面接着写成的字，缓存的点只打在末尾那一块上，不多打一处。
#[test]
fn the_cache_mark_goes_on_the_words_and_not_on_the_result_before_them() {
    let a = serve(|_, n| Canned::whole(if n == 0 { message("", "", "看一眼", &[("v1", "view", r#"{"path":"图😀.png"}"#)], "tool_use") } else { message("", "", "看过了😀", &[], "end_turn") }));
    let b = says(CAT);
    let mut r = eyes("s-sight-mark", &a, &b, &CONFIG.replace("[providers.a]\n", "[providers.a]\ndriver = \"anthropic\"\n"));
    let s = r.new_session();
    std::fs::write(r.dir.join("work/图😀.png"), png(3, 2, 77)).unwrap();
    turn(&mut r, s, "看看这张图");
    turn(&mut r, s, "接着说");
    assert_eq!((asked(&a), asked(&b)), (3, 1), "{:#?}", r.seen);
    for body in &a.bodies()[1..] {
        let after = &body[body.find("\"tool_result\"").unwrap()..];
        let (result, words) = after.split_once("<image-description").unwrap();
        assert!(!result.contains("cache_control") && words.contains("cache_control"), "{after}");
    }
}

/// 重新看时写出的字和上次一模一样，也是看过了：同一轮里再看几次、换一个名字看，都不再请求。对方不报用量的也一样。
#[test]
fn a_second_look_that_reads_the_same_still_counts() {
    for (k, usage) in [true, false].into_iter().enumerate() {
        // 头一轮看一次；第二轮看三次，再看一次它的另一份。
        let a = serve(|_, n| Canned::whole(match n { 0 | 2..=4 => call_reply(&[(&format!("v{n}"), "view", "{\"path\":\"图😀.png\"}")]), 5 => call_reply(&[("w", "view", "{\"path\":\"另一份.png\"}")]), _ => text_reply("好😀") }));
        let b = serve(move |_, _| {
            let said = format!(r#"{{"choices":[{{"delta":{{"content":{}}}}}]}}"#, quote(CAT));
            Canned::whole(if usage { text_reply(CAT) } else { sse(&[&said, r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#, "[DONE]"]) })
        });
        let mut r = eyes(&format!("s-sight-same-{k}"), &a, &b, CONFIG);
        let s = r.new_session();
        ["图😀.png", "另一份.png"].iter().for_each(|f| std::fs::write(r.dir.join("work").join(f), png(3, 2, 901)).unwrap());
        turn(&mut r, s, "看看");
        turn(&mut r, s, "右下角呢，结尾是表情😀");
        let lines = r.log_lines(s);
        assert_eq!((asked(&a), asked(&b)), (7, 2), "{usage}：{lines:#?}");
        // 真的看过的两次都有用量，另一份是抄来的，没有。
        let paid: Vec<_> = lines.iter().filter(|l| field(l, &["k"]) == "described").map(|l| field(l, &["usage", "input"])).collect();
        let n = if usage { "50" } else { "0" };
        assert_eq!(paid, [n, n, "<none>"], "{lines:#?}");
    }
}

/// 写摘要的请求只到日志的一半，图的文字可能写在后一半里（先用看得了图的模型，后来换了）：占位那一句和平常的请求一样，前面的字节不变。
#[test]
fn a_summary_starts_with_the_same_bytes_as_the_requests_before_it() {
    let (a, b) = (says("好😀"), says(CAT));
    let mut r = eyes("s-sight-sum", &a, &b, CONFIG);
    let s = r.new_session();
    assert_eq!(r.core.set_model(s, "a/能看"), "");
    let one = image(&r, "图片 1", 1);
    say(&mut r, s, "看看", &[one]);
    turn(&mut r, s, &"很长的一句，结尾是表情😀".repeat(3000));
    assert_eq!(r.core.set_model(s, "a/甲"), "");
    turn(&mut r, s, "接着说");
    turn(&mut r, s, "再说一句");
    let was = asked(&a);
    assert!(r.core.compact(s, "记住图里的字", &mut r.lp));
    r.spin(|core, _| !core.busy(s));
    let all = a.bodies();
    let (usual, sum) = (messages(&all[was - 1]), messages(&all[was]));
    let same = usual.bytes().zip(sum.bytes()).take_while(|x| x.0 == x.1).count();
    assert!(!sum.contains(CAT.trim()) && sum[same..].len() < 20_000 && !sum.contains(UNSEEN), "一样到 {same}，摘要有 {}：{}", sum.len(), &sum[..300]);
    assert_eq!(all[was].split_once("],\"tools\":").unwrap().1, all[was - 1].split_once("],\"tools\":").unwrap().1);
}

/// `view` 的说明里写不写多模态：模型看得了的、有别的模型替它看的写，没有的、替它看的少了密钥的不写，和 `view` 收不收图是一回事。同一个模型每次请求都一样。
#[test]
fn the_view_tool_says_whether_it_takes_images() {
    for (n, (model, vision, want)) in [("a/能看", "", true), ("a/能看", "b/乙", true), ("a/甲", "b/乙", true), ("a/甲", "", false), ("a/甲", "locked/丙", false), ("a/甲", "@lite", false), ("a/没有资料", "", true)].into_iter().enumerate() {
        let (a, b) = (says("好😀"), says(CAT));
        let mut r = eyes(&format!("s-sight-says-{n}"), &a, &b, &CONFIG.replace("b/乙", vision));
        let s = r.new_session();
        assert_eq!(r.core.set_model(s, model), "");
        ["头一句", &"很长的一句，结尾是表情😀".repeat(3000)].iter().for_each(|t| turn(&mut r, s, t));
        let one = image(&r, "图片 1", 1);
        say(&mut r, s, "带图的", &[one]);
        assert!(r.core.compact(s, "记住图", &mut r.lp), "{n}");
        r.spin(|core, _| !core.busy(s));
        let all = a.bodies();
        assert!(all.len() > 3, "{model} {vision}");
        for body in all {
            let said = if want { "View a text or multimodal file." } else { "View a file." };
            assert_eq!((body.matches("\"description\":\"View a ").count(), body.contains(&format!("\"description\":\"{said}\""))), (1, true), "{model} {vision}：{body}");
        }
    }
}

/// 对方说的窗口装不下的是历史里的图，不是每次都带着的那一截：照样记下来。
#[test]
fn a_window_smaller_than_the_pictures_is_still_learned() {
    let fake = serve(|_, n| if n == 0 {
        Canned::whole(status(400, "", r#"{"error":{"message":"This model's maximum context length is 30000 tokens. However, your messages resulted in 90000 tokens."}}"#))
    } else {
        Canned::whole(text_reply("好的😀"))
    });
    let mut r = eyes("s-sight-learn", &fake, &fake, CONFIG);
    let s = r.new_session();
    r.core.set_model(s, "a/能看");
    let big = image(&r, "图片 1", 7);
    let blob = "07".repeat(32);
    std::fs::write(r.dir.join("data/blobs/07").join(&blob), png(3, 2, 200_000)).unwrap();
    say(&mut r, s, "看[图片 1]", &[big.replace(r#""size":907"#, r#""size":200000"#)]);
    disk::wait();
    let text = std::fs::read_to_string(r.dir.join("state/models/learned.json")).unwrap_or_default();
    assert!(text.contains("30000"), "{text}");
}
