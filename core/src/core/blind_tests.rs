//! 不知道看不看得了图的模型（`session_tests.rs` 的一个子模块）：带着图发，退回来的去掉图再发一次；记住、忘掉、报哪一个错。
use super::driver::{answer, message};
use super::retry::{retries, status};
use super::*;
use crate::core::route::Image::{No, Refused, Unsure, Yes};
use crate::testkit::png;

/// 请求里有没有图。
fn shown(req: &str) -> bool {
    req.contains("iVBORw0KGgo")
}

fn no(what: &str) -> Vec<u8> {
    status(400, "", &format!(r#"{{"error":{{"message":"{what}","type":"x"}}}}"#))
}

/// 照请求发到哪个接口，回一句好了。
fn fine(req: &str, n: usize) -> Vec<u8> {
    match req.lines().next().unwrap() {
        l if l.contains("/messages") => message("", "", "好了😀", &[], "end_turn"),
        l if l.contains("/responses") => answer(n, "", "", "好了😀", &[]),
        _ => text_reply("好了😀"),
    }
}

/// `say` 照有没有图、是第几个请求回；交回 `None` 的就是一句好了。
fn model(say: impl Fn(bool, usize) -> Option<Vec<u8>> + Send + Sync + 'static) -> Fake {
    serve(move |req, n| {
        let req = String::from_utf8_lossy(req);
        Canned::whole(say(shown(&req), n).unwrap_or_else(|| fine(&req, n)))
    })
}

/// 看不了图的模型。
fn blind_model() -> Fake {
    model(|pic, _| pic.then(|| no("不收图，结尾是表情😀")))
}

impl Rig {
    /// 三种接口里的第 `api` 种；`image` 见 [`Route`]。
    fn sees(&mut self, fake: &Fake, api: usize, image: Image) {
        let to = Route::to(fake.url(), "供应商/模型", "high", "sk-测试");
        to.image.set(image);
        self.core.conf.route = match api {
            0 => to,
            1 => to.responses(None),
            _ => to.anthropic(),
        }
        .into();
    }

    /// 说一句带着一张图的，跑到回合结束。
    fn show(&mut self, s: SessionId, text: &str) -> &str {
        let (path, n) = (self.dir.join("图😀.png"), self.ends(s) + 1);
        std::fs::write(&path, png(3, 2, 60)).unwrap();
        let images = format!(r#"{{"name":"图片 1","path":"{}","type":"image/png","width":3,"height":2,"size":60}}"#, path.display());
        self.core.say(s, Said { text: format!("{text}[图片 1]"), images, ..Said::default() }, &mut self.lp);
        let end = format!("{} end ", s.0);
        self.pump(|seen| seen.iter().filter(|l| l.starts_with(&end)).count() == n);
        self.seen.last().unwrap()
    }

    fn image(&self, s: SessionId) -> Image {
        self.core.route(s).image.get()
    }
}

/// 每个请求有没有图。
fn pics(fake: &Fake) -> Vec<bool> {
    fake.bodies().iter().map(|b| shown(b)).collect()
}

const NOT_SEEN: &str = "but this model cannot view images.";
const REFUSED: &str = "0 end EndTurn \"HTTP 400: 不收图，结尾是表情😀\"";

#[test]
fn refused_images_are_left_out_once_and_never_sent_again() {
    for api in 0..3 {
        let fake = blind_model();
        let mut r = rig("b-refused", &fake, false);
        r.sees(&fake, api, Unsure);
        let s = r.new_session();
        let other = r.new_session();
        assert_eq!(r.show(s, "看😀"), "0 end EndTurn -");
        // 不算重试，界面上不提；AI 知道图没有看到。
        assert!(!r.seen.iter().any(|l| l.contains("retry")), "{:?}", r.seen);
        assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end"]);
        let bodies = fake.bodies();
        assert_eq!((pics(&fake), bodies[0].contains(NOT_SEEN), bodies[1].contains(NOT_SEEN)), (vec![true, false], false, true), "{api}");
        assert_eq!(r.image(s), Refused);
        // 以后不再试，别的会话也是。
        r.show(s, "再看");
        r.show(other, "我也看");
        assert_eq!(pics(&fake), [true, false, false, false]);
    }
}

#[test]
fn when_leaving_the_images_out_does_not_help_the_first_error_is_told() {
    for api in 0..3 {
        let fake = model(|pic, _| Some(if pic { no("不收图，结尾是表情😀") } else { status(503, "", r#"{"error":{"message":"别的错"}}"#) }));
        let mut r = rig("b-both", &fake, false);
        r.sees(&fake, api, Unsure);
        let s = r.new_session();
        assert_eq!(r.show(s, "看😀"), REFUSED);
        // 去掉图的只发一次，它自己能不能重试都一样；什么都没有记住，下一句照样带着图。
        assert_eq!((pics(&fake), r.image(s)), (vec![true, false], Unsure), "{api}");
        assert!(!r.seen.iter().any(|l| l.contains("retry")), "{:?}", r.seen);
        assert_eq!(field(&r.log_lines(s)[1], &["error"]), "HTTP 400: 不收图，结尾是表情😀");
        r.ask(s, "再试");
        assert_eq!(pics(&fake), [true, false, true, false]);
    }
}

/// 先被限速、重试过一次，再说不收图的：照样去掉图。
#[test]
fn images_are_left_out_after_a_retry_too() {
    let fake = model(|pic, n| match n {
        0 => Some(status(429, "", r#"{"error":{"message":"rate limit"}}"#)),
        _ => pic.then(|| no("不收图，结尾是表情😀")),
    });
    let mut r = rig("b-after", &fake, false);
    r.core.second_ms = 5;
    r.sees(&fake, 0, Unsure);
    let s = r.new_session();
    assert_eq!(r.show(s, "看😀"), "0 end EndTurn -");
    assert_eq!((pics(&fake), r.image(s)), (vec![true, true, false], Refused));
}

/// 带着图的请求还没有回来就换了模型，回来的是「不收图」：说的是原来的那个。图照样发给换过去的，不记到它的头上。换了供应商、模型的名字一样的，
/// 名字全一样、地址换了的（用着 `TESTHOST_URL` 的换到配置里的一家，配置里改了地址），也是换了。
#[test]
fn a_refusal_that_comes_after_a_switch_is_not_about_the_new_model() {
    for (k, name) in ["供应商/另一个", "另一家/模型", "供应商/模型"].into_iter().enumerate() {
        let go = Arc::new(AtomicBool::new(false));
        let gate = go.clone();
        let fake = model(move |pic, n| {
            let t0 = fmt::mono_ms();
            while n == 0 && !gate.load(Ordering::Relaxed) && fmt::mono_ms() - t0 < 10_000 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            (pic && n == 0).then(|| no("不收图，结尾是表情😀"))
        });
        let other = model(|_, _| None);
        let mut r = rig(&format!("b-moved-{k}"), &fake, false);
        r.sees(&fake, 0, Unsure);
        let s = r.new_session();
        let path = r.dir.join("图😀.png");
        std::fs::write(&path, png(3, 2, 60)).unwrap();
        let images = format!(r#"{{"name":"图片 1","path":"{}","type":"image/png","width":3,"height":2,"size":60}}"#, path.display());
        r.core.say(s, Said { text: "看看".into(), images, ..Said::default() }, &mut r.lp);
        while fake.requests.lock().unwrap().is_empty() {
            r.idle_for(5);
        }
        let to = Route::to(if k == 2 { other.url() } else { fake.url() }, name, "high", "sk-测试");
        to.image.set(Unsure);
        r.core.sessions[s.0 as usize].own = Some(to.into());
        go.store(true, Ordering::Relaxed);
        r.pump(ended);
        assert_eq!((r.seen.last().unwrap().as_str(), r.image(s)), ("0 end EndTurn -", Yes), "{name}：{:#?}", r.seen);
        assert_eq!([pics(&fake), pics(&other)], if k == 2 { [vec![true], vec![true]] } else { [vec![true, true], vec![]] }, "{name}");
    }
}

#[test]
fn a_model_known_to_see_is_not_doubted() {
    // 资料里写了支持的；猜的，但是收过一张的。
    for taken in [false, true] {
        let fake = model(move |pic, n| (pic && n >= taken as usize).then(|| no("不收图，结尾是表情😀")));
        let mut r = rig("b-known", &fake, false);
        r.sees(&fake, 0, if taken { Unsure } else { Yes });
        let s = r.new_session();
        if taken {
            assert_eq!(r.show(s, "看"), "0 end EndTurn -");
            assert_eq!(r.image(s), Yes);
        }
        assert_eq!(r.show(s, "看😀"), REFUSED);
        assert_eq!((pics(&fake), r.image(s)), (vec![true; 1 + taken as usize], Yes));
    }
    // 配置里写了 `vision = true` 的，也不去掉。
    let fake = blind_model();
    let mut r = rig("b-forced", &fake, true);
    r.sees(&fake, 0, Unsure);
    let s = r.new_session();
    assert_eq!((r.show(s, "看😀"), pics(&fake)), (REFUSED, vec![true]));
}

#[test]
fn a_model_known_not_to_see_is_never_sent_one() {
    let fake = blind_model();
    let mut r = rig("b-not", &fake, false);
    r.sees(&fake, 0, No);
    let s = r.new_session();
    assert_eq!((r.show(s, "看😀"), pics(&fake)), ("0 end EndTurn -", vec![false]));
}

/// llama.cpp 的服务不收图时回的是 500，对面忙的时候也是：先照平常重试一次，还不行才去掉图。
#[test]
fn a_server_error_is_tried_again_before_the_images_go() {
    let bad = || status(500, "", r#"{"error":{"message":"image input is not supported😀"}}"#);
    let fake = model(move |pic, _| pic.then(bad));
    let mut r = rig("b-500", &fake, false);
    r.core.second_ms = 1;
    r.sees(&fake, 0, Unsure);
    let s = r.new_session();
    assert_eq!(r.show(s, "看😀"), "0 end EndTurn -");
    assert_eq!((pics(&fake), r.image(s)), (vec![true, true, false], Refused));
    assert_eq!(retries(&r.seen), ["1/16 1 \"HTTP 500: image input is not supported😀\""]);
    drop(r);
    // 去掉图也不行的，照平常的次数重试完，图还在。
    let fake = model(move |_, _| Some(bad()));
    let mut r = rig("b-500-down", &fake, false);
    r.core.second_ms = 1;
    r.sees(&fake, 0, Unsure);
    let s = r.new_session();
    assert_eq!(r.show(s, "看😀"), "0 end EndTurn \"HTTP 500: image input is not supported😀\"");
    let sent = pics(&fake);
    assert_eq!((sent.len(), sent.iter().position(|p| !p), sent.iter().filter(|p| !**p).count()), (18, Some(2), 1));
    assert_eq!((retries(&r.seen).len(), r.image(s)), (16, Unsure));
}

/// 有的中转站先回 200，再在流里报错。
#[test]
fn a_refusal_inside_the_stream_counts_too() {
    for code in ["", r#","code":400"#] {
        let bad = format!(r#"{{"error":{{"message":"不收图，结尾是中文"{code}}}}}"#);
        let fake = model(move |pic, _| pic.then(|| sse(&[&bad])));
        let mut r = rig("b-inside", &fake, false);
        r.core.second_ms = 1;
        r.sees(&fake, 0, Unsure);
        let s = r.new_session();
        assert_eq!(r.show(s, "看😀"), "0 end EndTurn -");
        assert_eq!((pics(&fake), r.image(s)), (if code.is_empty() { vec![true, true, false] } else { vec![true, false] }, Refused));
    }
}

/// `view` 看的图也一样；没有带着图的请求被退回来，和图没有关系。
#[test]
fn an_image_the_model_opened_is_left_out_too() {
    let fake = model(|pic, n| if n == 0 { Some(call_reply(&[("v", "view", "{\"path\":\"图.png\"}")])) } else { (pic || n == 3).then(|| no("不收图，结尾是表情😀")) });
    let mut r = rig("b-view", &fake, false);
    r.sees(&fake, 0, Unsure);
    let s = r.new_session();
    std::fs::write(r.dir.join("work/图.png"), png(3, 2, 60)).unwrap();
    assert_eq!(r.ask(s, "看看😀"), "0 end EndTurn -");
    assert_eq!(pics(&fake), [false, true, false]);
    assert_eq!(field(&fake.bodies()[2], &["messages", "2", "content"]), "An image was attached here, but this model cannot view images.");
    r.sees(&fake, 0, Unsure);
    let s = r.new_session();
    let n = fake.bodies().len();
    assert_eq!(r.ask(s, "没有图😀"), "1 end EndTurn \"HTTP 400: 不收图，结尾是表情😀\"");
    assert_eq!((fake.bodies().len(), r.image(s)), (n + 1, Unsure));
}

/// 图的文件没有了，发的是一句话：退回来和图没有关系，不再发，也不记。
#[test]
fn an_image_that_was_not_sent_is_not_to_blame() {
    let fake = model(|_, _| Some(no("不收图，结尾是表情😀")));
    let mut r = rig("b-gone", &fake, false);
    r.sees(&fake, 0, Unsure);
    let s = r.new_session();
    let images = r#"{"name":"图片 1","path":"/没有/图😀.png","type":"image/png","width":3,"height":2,"size":60}"#;
    r.core.say(s, Said { text: "看[图片 1]😀".into(), images: images.into(), ..Said::default() }, &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    assert_eq!((r.seen.last().unwrap().as_str(), pics(&fake), r.image(s)), (REFUSED, vec![false], Unsure));
}

/// 去掉图的那一次正等着，人停下了：不知道成没成，什么都不记。
#[test]
fn stopping_the_second_try_remembers_nothing() {
    let fake = serve(|req, n| {
        let pic = shown(&String::from_utf8_lossy(req));
        Canned { hold: true, ..Canned::whole(if pic && n == 0 { no("不收图😀") } else if !pic { Vec::new() } else { text_reply("好了😀") }) }
    });
    let mut r = rig("b-stop", &fake, false);
    r.sees(&fake, 0, Unsure);
    let s = r.new_session();
    let images = format!(r#"{{"name":"图片 1","path":"{}","type":"image/png","width":3,"height":2,"size":60}}"#, r.dir.join("图.png").display());
    std::fs::write(r.dir.join("图.png"), png(3, 2, 60)).unwrap();
    r.core.say(s, Said { text: "看[图片 1]😀".into(), images, ..Said::default() }, &mut r.lp);
    r.spin(|core, _| core.sessions[0].retry.bare && matches!(core.sessions[0].st, St::Req(_)));
    r.stops_at_once(s);
    assert_eq!(r.image(s), Unsure);
    r.ask(s, "接着说😀");
    let sent = pics(&fake);
    assert_eq!((sent.first(), sent.last(), r.image(s)), (Some(&true), Some(&true), Yes));
}

/// 写摘要的那一次：头一次没有写成就去掉图，还是同一份摘要。一直没有写成、每次只再试一份的，那一份就不带图。
#[test]
fn a_summary_refused_for_its_images_is_written_without_them() {
    let long: Arc<str> = "很长的回答".repeat(3000).into();
    for dud in [false, true] {
        let long = long.clone();
        let fake = serve(move |req, n| {
            let req = String::from_utf8_lossy(req);
            let ask = req.contains("<summary>");
            Canned::whole(match (ask, shown(&req)) {
                (true, true) => no("不收图😀"),
                (true, false) => text_reply(&format!("<title>题目😀</title>\n<summary>\n{}\n</summary>", "摘要，结尾是中文".repeat(20))),
                _ => text_reply(if n < 3 { &long } else { "好" }),
            })
        });
        let mut r = rig("b-sum", &fake, false);
        r.sees(&fake, 0, No);
        let s = r.new_session();
        r.show(s, "一😀");
        ["二", "三"].iter().for_each(|t| drop(r.ask(s, t).to_owned()));
        // 重开以后头一件事就是压缩。
        r.sees(&fake, 0, Unsure);
        r.core.sessions[s.0 as usize].dud = dud;
        assert!(r.core.compact(s, "写短一点", &mut r.lp));
        r.spin(|core, _| !core.compacting(s));
        disk::wait();
        assert_eq!(pics(&fake)[3..], *if dud { &[false][..] } else { &[true, false] });
        assert!(r.log_lines(s).last().unwrap().contains("摘要，结尾是中文"), "{:?}", r.log_lines(s).last());
    }
}

/// 记在文件里：重开以后不再试。后来取到了资料，写着支持的照资料。
#[test]
fn what_was_found_out_is_still_known_after_a_restart() {
    let fake = blind_model();
    let mut r = rig("b-restart", &fake, false);
    let url = fake.url();
    std::fs::write(r.dir.join("config.toml"), format!("models.chat = \"p/甲😀\"\nmodels.catalog.update = false\n[providers.p]\nbase_url = \"{url}\"\nkey = \"k\"\n")).unwrap();
    // 有这一行，才不去问它有哪些模型。
    std::fs::create_dir_all(r.dir.join("cache/models")).unwrap();
    let rows = |marks: &str| std::fs::write(r.dir.join("cache/models/p.tsv"), format!("甲😀\t\t\t0\t0\t{marks}\t?\n")).unwrap();
    rows("u");
    let dir = r.dir.clone();
    read_again(&mut r.core, &dir);
    let s = r.new_session();
    assert_eq!((r.image(s), r.show(s, "看😀").to_owned()), (Unsure, "0 end EndTurn -".into()));
    assert_eq!(pics(&fake), [true, false]);
    read_again(&mut r.core, &dir);
    let s = r.new_session();
    assert_eq!(r.image(s), Refused);
    r.show(s, "还看");
    assert_eq!(pics(&fake), [true, false, false]);
    std::fs::write(r.dir.join("cache/models/p.tsv"), "甲😀\t\t\t0\t0\ti\t?\n").unwrap();
    read_again(&mut r.core, &dir);
    assert_eq!(r.image(s), Yes);
}
