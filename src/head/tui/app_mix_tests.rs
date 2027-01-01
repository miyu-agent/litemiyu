//! 随机走：说话、贴图、插话、打断、马上发送、取回、自己运行的命令、外部编辑器、子代理、后台命令、循环、定时、压缩、清空、撤回、重做、换预设、换模型、换强度、
//! 改配置、换会话、删会话、退出重开、翻页、改窗口大小，随便什么先后，都在一个界面里。核心、命令、子代理都是真的，模型是假的。
//!
//! 每一步核对：画面和刚切过来的一样，往上翻着看的不挪走，空闲时不醒，发出去的每个请求地址、密钥、模型是同一家的，内容对方收得下。隔几步停下来，再核对：
//! 说过的每一句都在（日志里、还在等、退回了输入框），不重；自己的命令至多运行一次；子代理派出几次就报回几次；再说一句，请求里的模型、强度、工具和状态行写的一样；
//! 退出重开以后，画面不变。
//!
//! 一个种子单独一个进程（要换环境变量，也不和别的测试抢全局的配置）。平常只走 [`SEEDS`] 那几颗和另外四十颗，和别的单元测试一起跑。改动合并以前再走一段长的：
//!
//! ```text
//! MI_AGENT_TEST_SEED=1 MI_AGENT_MIX_SEEDS=2000 MI_AGENT_MIX_STEPS=100 MI_AGENT_MIX_JOBS=8 <测试程序> everything_mixed_in_any_order --nocapture > 走.txt
//! ```
//!
//! | 环境变量 | 是什么 | 不写时 |
//! |---|---|---|
//! | `MI_AGENT_TEST_SEED` | 头一个种子 | 走平常的那些 |
//! | `MI_AGENT_MIX_SEEDS` | 从它起走几颗 | 1 |
//! | `MI_AGENT_MIX_STEPS` | 每颗几步 | 60 |
//! | `MI_AGENT_MIX_FOLD` | 上下文用到窗口的百分之几自动压缩，0 是不自动压。这里的对话多半占百分之 2 到 4：写 2 时 100 步平均压六次，写 6 以上一次也没有 | 0 |
//! | `MI_AGENT_MIX_JOBS` | 同时几个进程 | 4 |
//! | `MI_AGENT_MIX_SAY` | 写了就每一步印一行会话的状态，过了的也印 | |
//!
//! 红的那颗印出做过哪几步、日志和两边的画面，末尾写着怎么单独再走它。命令、网络快慢不一样，同一颗再走不一定还红，所以先看印出来的。
use super::*;
use crate::base::json;
use crate::testkit::{Fake, TOOL, body_of, legal, paired, serve_held, sse, wait_for};
use std::collections::{BTreeSet, HashMap};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// 平常总要走的：种子和 `MI_AGENT_MIX_FOLD`。在以前的代码上都红过；把改好的那一处改回去，这几颗多半又红。
#[rustfmt::skip]
const SEEDS: &[(u64, u32)] = &[
    // 说好先压缩再切换预设，这时按 `Ctrl+Enter`：下一句话丢下不发。
    (693, 0), (1638, 0), (2298, 0),
    // 刚说 `!`、还没有开始就 `/undo`：发出一次空的请求。
    (27, 0), (295, 0), (27, 2), (295, 2),
    // 接连两条 `!`：后一条画成前一条。
    (49, 0), (88, 0), (104, 0), (112, 0), (88, 2), (112, 2),
    // 子代理做完收走以后，删会话、换会话时崩溃。
    (39, 2), (42, 2), (50, 0), (54, 0), (63, 2),
];

/// 碰到过几次，记在一个数组里：头 63 个是每种操作各几次，后面是要凑巧才有的几样。
/// 自己的命令真的运行了。
const RAN: usize = 63;
/// 点一下，取回了等着的一句。
const TAKEN: usize = 64;
/// 重开前后的画面比过。
const REOPENED: usize = 65;
/// 和上一次回答用的模型、强度比过。
const KEPT: usize = 66;
/// 自动压缩。
const AUTO: usize = 67;
/// 贴着图说的。
const PICTURES: usize = 68;
/// 换成看不了图的模型以后，前面的图换成一句说明。
const UNSEEN: usize = 69;
/// 滚动条露着、按着。
const BARRED: usize = 70;
const HELD: usize = 71;
/// 图写成了文字，模型读到了。
const DESCRIBED: usize = 72;
/// 换成有侧边栏的窗口。
const BESIDE: usize = 73;
/// 侧边栏滚下去了、按着它。
const SIDED: usize = 74;
/// 比过累计的用量，里面有子代理报上来的。
const TOLD: usize = 75;
/// 画面比过，里面有添了一件工具的那一行。
const MADE: usize = 76;
/// 比过 `meta.json` 里存着的累计。
const KEEPS: usize = 77;
/// 带着对话派出去的子代理。
const FORKS: usize = 78;
const MET: usize = 79;

/// 同上，一个进程一颗。
static PAID: AtomicUsize = AtomicUsize::new(0);
static STORED: AtomicUsize = AtomicUsize::new(0);
static NOTED: AtomicUsize = AtomicUsize::new(0);

fn quote(s: &str) -> String {
    let mut v = Vec::new();
    json::esc(s, &mut v);
    String::from_utf8(v).unwrap()
}

fn field(body: &str, path: &[&str]) -> String {
    let mut out = String::new();
    match json::get(body, path) {
        Some(v) if v.0.starts_with('"') => _ = v.unescape_into(&mut out),
        Some(v) => out += v.0,
        None => {}
    }
    out
}

fn say_it(text: &str, used: usize) -> Vec<u8> {
    let d = format!(r#"{{"choices":[{{"delta":{{"content":{}}}}}]}}"#, quote(text));
    sse(&[&d, r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#, &format!(r#"{{"choices":[],"usage":{{"prompt_tokens":{used},"completion_tokens":5}}}}"#), "[DONE]"])
}

fn calls(all: &[(&str, String)]) -> Vec<u8> {
    let mut ev = vec![r#"{"choices":[{"delta":{"role":"assistant","reasoning_content":"先想想😀"}}]}"#.to_owned()];
    for (i, (name, args)) in all.iter().enumerate() {
        ev.push(format!(r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":{i},"id":"c{i}","type":"function","function":{{"name":"{name}","arguments":{}}}}}]}}}}]}}"#, quote(args)));
    }
    ev.push(r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":2500,"completion_tokens":20}}"#.into());
    ev.push("[DONE]".into());
    sse(&ev.iter().map(String::as_str).collect::<Vec<_>>())
}

fn shell(c: &str, more: &str) -> (&'static str, String) {
    ("shell", format!(r#"{{"command":{},"description":"跑一下😀"{more}}}"#, quote(c)))
}

fn last(body: &str) -> (String, String) {
    let n = (0..).find(|i| json::get(body, &["messages", &i.to_string()]).is_none()).unwrap() - 1;
    let i = n.to_string();
    // 带着图的一句是一段一段的：字接起来。
    let parts = (0..).map(|k| k.to_string()).take_while(|k| json::get(body, &["messages", &i, "content", k]).is_some());
    let text = parts.map(|k| field(body, &["messages", &i, "content", &k, "text"])).filter(|t| t != "<none>").collect::<String>();
    (field(body, &["messages", &i, "role"]), if text.is_empty() { field(body, &["messages", &i, "content"]) } else { text })
}

/// 请求里带着图。
fn pictured(body: &str) -> bool {
    body.contains(";base64,")
}

const FOLDS: &str = "Respond with text only. Do not call any tool: a tool call is rejected and this request is wasted.";

/// 请默认多模态模型看图的那种请求。
fn looks(body: &str) -> bool {
    body.contains("Describe what this image shows for someone who cannot see it.")
}

/// 照最后一条消息决定答什么；`n` 是第几个请求。
fn does(body: &str, n: usize) -> Reply {
    let used = body.len() / 4;
    if body.contains(FOLDS) {
        return Reply::whole(match n % 5 {
            0 => b"HTTP/1.1 401 X\r\nContent-Length: 0\r\n\r\n".to_vec(),
            _ => say_it(&format!("<analysis>\n草稿\n</analysis>\n\n<summary>\n摘要 {n}，结尾是中文\n</summary>"), used),
        });
    }
    // 没有写明看不看得了图的那个：看不了。
    if pictured(body) && field(body, &["model"]) == "n" {
        return Reply::whole(b"HTTP/1.1 400 X\r\nContent-Length: 33\r\n\r\n{\"error\":{\"message\":\"no vision\"}}".to_vec());
    }
    if looks(body) {
        return Reply::whole(match n % 7 {
            0 => b"HTTP/1.1 500 X\r\nContent-Length: 0\r\n\r\n".to_vec(),
            1 => b"HTTP/1.1 401 X\r\nContent-Length: 0\r\n\r\n".to_vec(),
            _ => say_it("图里是一只猫😀", used),
        });
    }
    let (role, said) = last(body);
    let said = said.rsplit("</conversation-checkpoint>").next().unwrap();
    let after = |m: &str| said.rsplit_once(m).map(|x| x.1.split("\n<").next().unwrap().to_owned());
    Reply::whole(match &*role {
        "user" if said.contains("对一遍") => say_it(&format!("答 {n}，结尾是中文"), used),
        "user" if said.contains("<subagent-report") => say_it("收到报告了😀", used),
        "user" if let Some(c) = after("跑：") => calls(&[shell(&c, "")]),
        "user" if let Some(c) = after("后台：") => calls(&[shell(&c, r#","run_in_background":true"#)]),
        "user" if said.contains("慢：") => {
            let all = say_it(&"慢慢说\n\n".repeat(3), used);
            let cut = all.len() - 200;
            return Reply { parts: vec![all[..cut].to_vec(), all[cut..].to_vec()], gap_ms: 0, hold: false };
        }
        "user" if said.contains("定时：") => calls(&[("schedule_wakeup", r#"{"delay_seconds":60,"prompt":"到点了😀","reason":"等"}"#.into())]),
        _ if n % 2 == 0 => say_it(&format!("答 {n}：\n\n```rust\nfn 名字{n}() {{ /* 注释 {n}\n还是注释 */ let s = \"字😀\"; }}\n```\n\n1. 一\n   ```py\n   s = \"\"\"长\n   {n}\"\"\"\n   ```\n\n结尾是中文 ![图 {n}😀](a/{n}.png)"), used),
        _ => say_it(&format!("答 {n}，结尾是中文"), used),
    })
}

/// 配置：默认的模型、替看不了图的看图的模型、`p` 这一家在不在、`m`、`n` 的强度、有没有一档、默认的预设。
#[derive(Clone, Copy, Debug)]
struct Set {
    chat: &'static str,
    vision: &'static str,
    q: bool,
    effort: &'static str,
    tier: bool,
    preset: &'static str,
    own: bool,
}

fn config(dir: &Path, url: &str, s: Set) {
    let base = url.trim_end_matches("/v1");
    let mut t = format!("[models]\nchat = \"{}\"\n", s.chat);
    if !s.vision.is_empty() {
        t += &format!("vision = \"{}\"\n", s.vision);
    }
    if s.tier {
        t += "flagship = \"p/n\"\n";
    }
    if !s.preset.is_empty() {
        t += &format!("[sessions]\ndefault = \"{}\"\n", s.preset);
    }
    if s.own {
        t += "[presets.\"只看\"]\nunlisted = \"off\"\n[presets.\"只看\".features]\nview = true\n[presets.\"少一样\".features]\nschedule_wakeup = false\n";
    }
    t += &format!("[providers.p]\nbase_url = \"{base}/p\"\nkey = {{ secret = \"p\" }}\n[providers.p.models.m]\nwindow = 100000\ninputs = [\"text\", \"image\"]\nreasoning = [\"low\", \"high\"]\nprice.input = 3\nprice.output = 15\n");
    if !s.effort.is_empty() {
        t += &format!("effort = \"{}\"\n", s.effort);
    }
    // 它没有 `high`，`m` 没有 `medium`：选过一档再换过去，用的是换过去的那个默认的。两个默认的都会改。
    let n = if s.effort == "high" { "medium" } else { "low" };
    t += &format!("[providers.p.models.n]\nwindow = 100000\nreasoning = [\"low\", \"medium\"]\neffort = \"{n}\"\nprice.input = 1\nprice.output = 2\nprice.currency = \"CNY\"\n");
    if s.q {
        t += &format!("[providers.q]\nbase_url = \"{base}/q\"\nkey = {{ secret = \"q\" }}\n[providers.q.models.k]\nwindow = 100000\ninputs = [\"text\"]\n");
    }
    std::fs::write(dir.join("config.toml"), t).unwrap();
    std::fs::write(dir.join("secrets.toml"), "p = \"sk-pppppp\"\nq = \"sk-qqqqqq\"\n").unwrap();
}

/// 一张图：`n` 一样的内容一样。
fn picture(dir: &Path, n: usize) -> String {
    let path = dir.join(format!("图{n}😀.png"));
    let png = [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x03\0\0\0\x02\x08\x02\0\0\0", &[n as u8; 40][..]].concat();
    std::fs::write(&path, &png).unwrap();
    format!(r#"{{"name":"图片 {n}","path":"{}","type":"image/png","width":3,"height":2,"size":{}}}"#, path.display(), png.len())
}

/// 每个会话的日志。
fn logs(dir: &Path) -> Vec<String> {
    let all = dir.join("data/sessions");
    if all.exists() { left(&all).iter().filter_map(|id| std::fs::read_to_string(all.join(id).join("log.jsonl")).ok()).collect() } else { Vec::new() }
}

/// 是子代理的会话：列表里没有它，只能起来时点名打开。
fn led(dir: &Path, id: &str) -> bool {
    std::fs::read_to_string(dir.join("data/sessions").join(id).join("meta.json")).unwrap_or_default().contains("\"parent\"")
}

/// 整屏重画，每一行去掉颜色；数、盲文都抹平。侧边栏的接在后面，数照旧；最近的会话要等另一个线程列好，不算在内。
fn rows(app: &mut App) -> Vec<String> {
    let (w, h) = (app.geo.w, app.geo.h);
    app.scr.reset(w, h);
    app.dirty = true;
    app.draw();
    if app.dirty {
        app.draw();
    }
    app.scr.reset(w, h);
    app.dirty = true;
    app.draw();
    let bar = app.view.bar.is_some();
    let cut = |(y, r): (usize, &String)| if bar && y > 0 && y <= app.body_h as usize && text::width(r.trim_end()) == w as usize { r.trim_end().trim_end_matches(|c: char| matches!(c, '│' | '▔') || ('\u{2580}'..='\u{2588}').contains(&c)).to_owned() } else { r.clone() };
    let (main, side) = mates::halves(app);
    let still = |r: &str| r.chars().map(|c| if ('\u{2801}'..='\u{28ff}').contains(&c) { '⠋' } else { c }).collect::<String>();
    let main = main.iter().enumerate().map(cut).map(|r| still(&r.trim_end().chars().filter(|c| !c.is_ascii_digit() && *c != '.').collect::<String>()).replace("ms", "s"));
    main.collect::<Vec<_>>().into_iter().chain(side.iter().take_while(|r| !r.contains(tx::SIDE_RECENT.get())).map(|r| still(r))).collect()
}

/// 刚切过来的样子。
fn anew(app: &mut App) -> View {
    let sid = app.view.sid;
    let mut v = View::new(sid);
    v.sub = app.core.sub(sid);
    // 动过鼠标的，正文里的链接才记着地址（见 `App::forget_hand`）：停在链接上时状态行写的是它。
    v.hand = app.view.hand;
    v.sync_core(&app.core);
    if app.busy() || app.core.compacting(sid) {
        app.core.replay(sid, &mut |_, u| _ = v.update(u));
    }
    v.sync_core(&app.core);
    v.floored(&app.view);
    v
}

/// 换了模型，画过照本地历史估的用量，又换回来：写的还是它报过的那个数，和刚切过来的一样。
#[test]
fn the_usage_on_screen_comes_back_with_the_model() {
    let _back = opt::Back;
    let fake = crate::testkit::serve(|_, _| crate::testkit::Reply::whole(sse(&[
        r#"{"choices":[{"delta":{"content":"好😀"}}]}"#,
        r#"{"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":70,"completion_tokens":7}}"#,
    ])));
    let dir = fsx::test_dir("app-usage-back");
    config(&dir, &fake.url(), Set { chat: "p/m", vision: "", q: false, effort: "low", tier: false, preset: "", own: false });
    let mut core = Core::home(&dir);
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(90, 30);
    app.on_input(term::Input::Paste("说一句".into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    while app.busy() {
        frame(&mut app, 2, "");
    }
    let foot = |app: &mut App| rows(app)[app.foot_y as usize].clone();
    let was = foot(&mut app);
    assert_eq!(app.core.set_model(sid, "p/n"), "");
    assert!(foot(&mut app).contains('k') && !was.contains("k/"), "估的比报的大得多");
    assert_eq!(app.core.set_model(sid, "p/m"), "");
    // 界面还没有画，核心先问过一次。
    app.core.usage(sid);
    assert_eq!(foot(&mut app), was);
}

struct Seen {
    path: String,
    key: String,
    model: String,
    effort: String,
    tools: Vec<String>,
    body: String,
}

fn seen(raw: &[u8]) -> Seen {
    let head = String::from_utf8_lossy(raw).split("\r\n\r\n").next().unwrap().to_owned();
    let body = body_of(raw);
    let tools = (0..).map_while(|i| json::get(&body, &["tools", &i.to_string(), "function", "name"]).map(|v| v.0.trim_matches('"').to_owned())).collect();
    let key = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("authorization: bearer ").map(String::from)).unwrap_or_default();
    Seen { path: head.split(' ').nth(1).unwrap().into(), key, model: field(&body, &["model"]), effort: field(&body, &["reasoning_effort"]), tools, body }
}

fn whole(raw: &[u8]) -> bool {
    let text = String::from_utf8_lossy(raw);
    let (head, _) = text.split_once("\r\n\r\n").unwrap_or_default();
    let want: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ").and_then(|n| n.parse().ok())).unwrap_or(0);
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
    want > 0 && raw.len() >= at + 4 + want
}

/// 每个请求自己说得通：地址、密钥、模型是同一家的，内容对方收得下。
fn sound(fake: &Fake, from: &mut usize, did: &str) {
    let all = fake.requests.lock().unwrap();
    for raw in &all[*from..] {
        // 发到一半人打断了的，没有收全。
        if !whole(raw) {
            continue;
        }
        let r = seen(raw);
        let ok = match &*r.model {
            "m" | "n" => r.path.starts_with("/p/") && r.key == "sk-pppppp",
            "k" => r.path.starts_with("/q/") && r.key == "sk-qqqqqq",
            _ => false,
        };
        assert!(ok, "地址 {}、密钥 {}、模型 {} 对不上，做过的：{did}\n整个请求 {} 字节：{}", r.path, r.key, r.model, raw.len(), String::from_utf8_lossy(raw).chars().take(700).collect::<String>());
        assert!(legal(&r.body) && paired(&r.body), "对方会拒掉：{}\n做过的：{did}", r.body);
        assert!(r.model != "k" || !pictured(&r.body), "写明看不了图的，给它发了图：{}\n做过的：{did}", r.body);
    }
    *from = all.len();
}

/// 画一帧，再核对画面：和刚切过来的一样，空闲时不醒。
fn step(app: &mut App, ms: u64, did: &str) {
    if app.child.as_mut().is_some_and(|c| c.try_wait().is_some()) {
        app.composed();
        app.size(90, 44);
        app.unbar();
        assert!(app.draft.is_none() && app.child.is_none(), "{did}");
    }
    // 往上翻着的。自己运行的命令跑完了，变成了日志里的一条：固定在顶上的那句话跟着换，那一下不比。提示盖着正文的头几行，它换了的也不比。
    let parked = |app: &App| (!app.view.following() && !app.geo.small() && app.next.is_none()).then_some((app.view.sid, app.body_h, app.geo.w, app.view.has_own(), app.toast.as_ref().map(|t| t.text.clone())));
    // 屏上有还在走的（转圈的），它的预览照样往下滚，也不比。
    let was = parked(app).map(|p| (p, rows(app))).filter(|_| !app.view.spinning());
    frame(app, ms, did);
    if let Some((p, was)) = was
        && parked(app).as_ref() == Some(&p)
    {
        let now = rows(app);
        let top = |r: &[String]| r[1..p.1 as usize].iter().filter(|l| !l.is_empty() && !l.contains('⠋')).take(3).cloned().collect::<Vec<_>>();
        assert!(top(&was) == top(&now), "停着看的动了：\n{}\n---\n{}\n做过的：{did}", was.join("\n"), now.join("\n"));
    }
    if app.next.is_some() || app.core.loading(app.view.sid) {
        return;
    }
    let (busy, spins) = (app.busy(), app.spinning());
    // 窗口刚缩小的，还醒最后一次。
    if busy && !app.lp.armed(T_TICK) && !app.geo.small() {
        // 选了「压缩并切换」，还没有轮到它开始的那一下。
        for _ in 0..400 {
            frame(app, 2, did);
            if app.lp.armed(T_TICK) || !app.busy() {
                return;
            }
        }
    }
    assert!(app.geo.small() || app.lp.armed(T_TICK) == (busy || spins), "忙 {busy}、有转圈的 {spins}，做过的：{did}\n{}\n提示 {:?}，菜单 {}，等着换 {:?}\n{}", app.core.state(), app.toast.as_ref().map(|t| &t.text), app.menu.is_some(), app.core.soon(app.view.sid), app.core.rows_of(app.view.sid).join("\n"));
    let other = anew(app);
    assert_eq!(app.view.outline(), other.outline(), "条目和刚切过来的不一样，做过的：{did}\n{}", app.core.rows_of(app.view.sid).join("\n"));
}

/// 画面和刚切过来的一样。松开滚动条以后停在原处的不比；滚动条露着、窗口很窄或者鼠标在正文下面的也不比；
/// 按着它拖到了左边的也是：鼠标归它，底下的链接不写地址，刚切过来的没有滚动条，会写。
fn same(app: &mut App, did: &str) {
    if app.next.is_some() || app.core.loading(app.view.sid) || app.geo.small() || !app.view.following() || app.view.still || app.view.bar.is_some() && (app.geo.w < 40 || app.at.1 > app.body_h || app.at.0 + 1 < app.geo.w) {
        return;
    }
    let other = anew(app);
    // 累计的用量、花费：一直开着的、重开的、照日志一笔一笔加的（`session_usage` 就是这样加）一样。
    let sid = app.view.sid;
    if !app.busy() && !app.core.compacting(sid) {
        let paid = |v: &View| {
            let mut said = String::new();
            v.cost.put("", &mut said);
            (v.usage.input, v.usage.output, v.usage.cache, said)
        };
        let (mut all, mut cost) = (log::Usage::default(), core::mem::take(&mut View::new(sid).cost));
        app.core.log(sid).bills(0, &mut [0; 4096], &mut |_, row, own| {
            let u = row.usage();
            (all.input, all.output, all.cache_read) = (all.input + u.input, all.output + u.output, all.cache_read + u.cache_read);
            cost.add(&u.cost);
            if !own && u.input > 0 {
                PAID.fetch_add(1, Ordering::Relaxed);
            }
        });
        // 核心存着的累计、`meta.json` 里的，和这里一笔一笔加的也一样。
        crate::base::disk::wait();
        let [now, kept] = app.core.paid(sid);
        let from = |row: u32| {
            let mut n = 0;
            app.core.log(sid).bills(row as usize, &mut [0; 4096], &mut |_, row, _| n += row.usage().input + row.usage().output);
            n
        };
        let upto = |rows: u32| from(0) - from(rows);
        assert!(now.tokens == upto(now.rows) && kept.tokens == upto(kept.rows), "核心的 {now:?}，存着的 {kept:?}，做过的：{did}\n{}", app.core.rows_of(sid).join("\n"));
        STORED.fetch_add((kept.tokens > 0) as usize, Ordering::Relaxed);
        let mut mine = core::mem::take(&mut View::new(sid).cost);
        now.cost.iter().for_each(|c| mine.add(c));
        let mut sum = String::new();
        mine.put("", &mut sum);
        let mut said = String::new();
        cost.put("", &mut said);
        assert_eq!(sum, said, "{now:?}，做过的：{did}");
        let want = (all.input, all.output, all.cache_read, said);
        assert!(paid(&app.view) == want && paid(&other) == want, "一直开着的 {:?}，刚切过来的 {:?}，日志 {want:?}，做过的：{did}\n{}", paid(&app.view), paid(&other), app.core.rows_of(sid).join("\n"));
    }
    // 侧边栏滚下去了的、画着滚动条的不比它：一共几行要看列好了几个会话。
    let (h, still) = (app.geo.h, app.side.as_ref().is_none_or(|s| s.top == 0 && !(s.near && s.total >= app.geo.h)));
    let rows = |app: &mut App| {
        let mut all = rows(app);
        all.truncate(if still { all.len() } else { h as usize });
        all
    };
    let a = rows(app);
    let mine = (core::mem::replace(&mut app.view, other), app.side.take());
    let b = rows(app);
    NOTED.fetch_add(b.iter().any(|r| r.contains("新增了工具")) as usize, Ordering::Relaxed);
    (app.view, app.side) = mine;
    let c = rows(app);
    // 两次照自己画的都一样才比：中间到了时间的不算。
    if a == c && a != b {
        let k = (0..a.len()).find(|&k| a[k] != b[k]).unwrap();
        panic!("第 {k} 行不一样，一直开着的：\n{}\n刚切过来的：\n{}\n做过的：{did}\n{}\n{}", a.join("\n"), b.join("\n"), app.core.state(), app.core.rows_of(app.view.sid).join("\n"));
    }
}

/// 一个进程走一颗；不带 `MI_AGENT_MIX_ONE` 的是起它们的那一个。
#[test]
fn everything_mixed_in_any_order() {
    let given = |name: &str| std::env::var(name).ok().map(|s| s.parse::<u64>().unwrap());
    let (first, steps, fold) = (given(own!("TEST_SEED")), given(own!("MIX_STEPS")).unwrap_or(60), given(own!("MIX_FOLD")).unwrap_or(0) as u32);
    if std::env::var_os(own!("MIX_ONE")).is_some() {
        return walk(first.unwrap(), steps as usize, fold);
    }
    let list: Vec<_> = match first {
        Some(n) => (n..n + given(own!("MIX_SEEDS")).unwrap_or(1)).map(|n| (n, fold)).collect(),
        // 后面这些没有红过，凑数：每种情形都要走得到。
        None => SEEDS.iter().copied().chain((1001..=1040).map(|n| (n, n as u32 % 2 * 2))).collect(),
    };
    let (dir, t0) = (fsx::test_dir("mix"), fmt::mono_ms());
    // 外部编辑器：等一会儿，有的改几个字，有的改完了退出状态不是 0（草稿还回来）。
    let editor = dir.join("editor");
    std::fs::write(&editor, "sleep 0.0$(($$ % 4))\n[ $(($$ % 5)) != 0 ] || printf '改过的😀' > \"$1\"\n[ $(($$ % 5)) != 1 ] || exit 3\n").unwrap();
    let (next, red, met) = (AtomicUsize::new(0), Mutex::new(Vec::new()), Mutex::new(Vec::<usize>::new()));
    let one = || {
        while let Some(&(seed, fold)) = list.get(next.fetch_add(1, Ordering::Relaxed)) {
            let own = dir.join(format!("{seed}-{fold}"));
            std::fs::create_dir_all(&own).unwrap();
            // 环境变量只给用得着的：不碰人的配置、缓存、密钥，也不碰他的终端。
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args(["--exact", "--nocapture", "--test-threads=1", "head::tui::app::tests::mix::everything_mixed_in_any_order"]).env_clear().stdin(Stdio::null());
            c.envs([("PATH", std::env::var_os("PATH").unwrap()), ("HOME", own.clone().into()), ("EDITOR", format!("sh {}", editor.display()).into()), ("LANG", "zh_CN.UTF-8".into()), ("TERM", "xterm-256color".into())]);
            c.envs([(own!("MIX_ONE"), 1), (own!("TEST_SEED"), seed), (own!("MIX_STEPS"), steps), (own!("MIX_FOLD"), fold as u64)].map(|(k, v)| (k, v.to_string())));
            c.envs(std::env::var_os(own!("MIX_SAY")).map(|v| (own!("MIX_SAY"), v)));
            let out = c.output().unwrap();
            // 里面有给终端的字，原样印出来会弄乱人的终端。
            let said = [out.stdout, out.stderr].map(|o| String::from_utf8_lossy(&o).replace('\x1b', "␛"));
            let done = said[0].rsplit_once("碰到 [").and_then(|x| x.1.split_once(']')).filter(|_| out.status.success());
            if let Some((all, _)) = done {
                let mut met = met.lock().unwrap();
                met.resize(MET, 0);
                all.split(", ").zip(&mut *met).for_each(|(n, sum)| *sum += n.parse::<usize>().unwrap());
                let _ = std::fs::remove_dir_all(&own);
            } else {
                red.lock().unwrap().push((seed, fold));
            }
            if done.is_none() || std::env::var_os(own!("MIX_SAY")).is_some() {
                println!("== 种子 {seed}，MI_AGENT_MIX_FOLD={fold}，{}\n{}\n{}", out.status, said[0], said[1]);
            }
        }
    };
    std::thread::scope(|s| (0..given(own!("MIX_JOBS")).unwrap_or(4)).for_each(|_| _ = s.spawn(one)));
    let (red, met) = (red.into_inner().unwrap(), met.into_inner().unwrap());
    // 红的那几颗的会话、日志留着看。
    if red.is_empty() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    println!("走了 {} 颗，每颗 {steps} 步，{} 秒，碰到 {met:?}", list.len(), (fmt::mono_ms() - t0) / 1000);
    assert!(red.is_empty(), "红的（种子，MI_AGENT_MIX_FOLD）：{red:?}。单独走一颗：MI_AGENT_TEST_SEED=种子 MI_AGENT_MIX_STEPS={steps} MI_AGENT_MIX_FOLD=后一个数 <测试程序> everything_mixed_in_any_order --nocapture");
    // 自己指定种子的，碰不全不算错。
    assert!(first.is_some() || met.iter().all(|&n| n > 0), "有一种情形没有碰到：{met:?}");
}

fn walk(first: u64, steps: usize, fold: u32) {
    let dice = |mut seed: u64| {
        move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        }
    };
    // 贴不贴图、拖不拖滚动条、走完的步骤收不收、派出去的带不带对话另外掷：[`SEEDS`] 那几颗做的事、先后都照旧。
    let (mut rnd, mut pic, mut look, mut fork) = (dice(first), dice(!first), dice(first ^ 1 << 40), dice(first ^ 1 << 41));
    // 核心自己卡死了的，下面的时限等不到它：到时候也要退出，才知道是哪一颗。
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(2 * steps as u64 + 60));
        println!("种子 {first} 卡住了");
        std::process::exit(9)
    });
    let _back = opt::Back;
    let mut dress = || {
        opt::FOLD.set((look(3) > 0) as u32);
        format!("收 {} ", opt::FOLD.get())
    };
    let shown = dress();
    let go = Arc::new(AtomicBool::new(false));
    let count = AtomicUsize::new(0);
    let held = go.clone();
    let fake = serve_held(
        move || {
            while !held.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        },
        move |req, _| does(&body_of(req), count.fetch_add(1, Ordering::Relaxed)),
    );
    let dir = PathBuf::from(std::env::var_os("HOME").unwrap());
    let work = dir.join("work");
    // 自己有 `.git`：测试的目录在源码里面，源码是克隆来的时候，往上找到的不该是源码的那个。
    std::fs::create_dir_all(work.join(".git")).unwrap();
    let mut set = Set { chat: "p/m", vision: "p/m", q: true, effort: "high", tier: false, preset: "", own: true };
    config(&dir, &fake.url(), set);
    let make = |dir: &Path, id: Option<&str>| {
        let mut core = Core::home(dir);
        core.folds_at(fold);
        core.watched_by(crate::head::tool::watch);
        let mut lp = Loop::new();
        assert!(lp.signals(&[crate::base::sys::SIGCHLD]));
        let work = dir.join("work");
        let sid = match id {
            Some(id) => core.load_session(id, &mut lp).unwrap(),
            None => core.new_session(&work).unwrap(),
        };
        let mut app = App::new(core, lp, Term::none(), sid, &work);
        app.input = Input::default();
        app.geo = Geo::of(90, 44);
        app.scr.reset(90, 44);
        app.show(sid);
        app
    };
    let mut app = make(&dir, None);
    let home = dir.display().to_string();
    let run = |s: &str| format!("export MI_AGENT_HOME='{home}'; {TOOL}{s}");
    let mut did = format!("种子 {first}：{shown}");
    let mut met = [0usize; MET];
    // 每一句话、每一条自己的命令都带着编号 `〔几〕`。`spoke` 是说过的（后一个：是不是命令），`boxed` 是退回输入框、又被清掉的。
    let boxed = std::cell::RefCell::new(BTreeSet::<usize>::new());
    let mut spoke: Vec<(usize, bool)> = Vec::new();
    // 重做过的，撤掉的一句会再写一次。
    let mut redone = false;
    let marks = |s: &str| -> Vec<usize> { s.split('〔').skip(1).filter_map(|x| x.split('〕').next()?.parse().ok()).collect() };
    // 每个会话最后一次回答用的模型、强度；自己换过、配置里没有了的，下一次不比。
    let mut used: HashMap<String, (String, String)> = HashMap::new();
    let mut from = 0;
    macro_rules! until {
        ($what:expr, $done:expr) => {{
            let t0 = fmt::mono_ms();
            while !$done(&mut app) {
                step(&mut app, 3, &did);
                assert!(fmt::mono_ms() - t0 < 45_000, "{}一直没有完，忙 {}、正文 {}、别处 {}、有节拍 {}，做过的：{did}\n{}\n{}", $what, app.busy(), app.view.spinning(), app.turning(), app.lp.armed(T_TICK), app.core.state(), rows(&mut app).join("\n"));
            }
        }};
    }
    for k in 0..steps {
        let op = match rnd(74) { n @ 0..52 => n, n => 52 + (n - 52) % 11 };
        // 编辑器开着的时候按不了别的：命令照样放行，信照样来。
        let op = if app.child.is_some() { [37, 40, 41, 42][rnd(4)] } else { op };
        did += &format!("\n{k}:{op} ");
        met[op] += 1;
        redone |= op == 27;
        let mut added = None;
        let gate = wait_for(&format!("{home}/work/w{}", rnd(4)));
        // 框里还有退回来的字的先清掉。
        let clear = |app: &mut App| {
            (app.menu, app.panel) = (None, None);
            boxed.borrow_mut().extend(marks(&app.input.written()));
            // 没有放进框里的几条，按 ↑ 翻得到的。
            app.input.put_out().iter().for_each(|s| boxed.borrow_mut().extend(marks(&s.text)));
            app.input = Input::default();
        };
        match op {
            0..=2 => {
                clear(&mut app);
                added = Some((k, false));
                let text = format!("第 {k} 句〔{k}〕，结尾是表情😀");
                if pic(3) > 0 {
                    // 一两张，有的是贴过的。
                    let n = pic(6);
                    let images = (n..=n + pic(2)).map(|n| picture(&work, n)).collect::<Vec<_>>().join(",");
                    app.put_back(vec![Said { text, images, ..Default::default() }]);
                    app.menu = None;
                    app.on_input(term::Input::Key(Key::Enter, 0));
                    met[PICTURES] += 1;
                } else {
                    enter(&mut app, &text);
                }
            }
            3..=8 => {
                clear(&mut app);
                std::fs::write(work.join("里"), format!("跑：{}", run(&gate))).unwrap();
                let task = match rnd(4) {
                    0 => "跑：true".to_owned(),
                    1 => format!("跑：{}", run(&gate)),
                    2 => format!("跑：{}", run(&format!("tool agent --description 里面的 - < {home}/work/里; {gate}"))),
                    _ => format!("后台：{gate}"),
                };
                std::fs::write(work.join(format!("外{k}")), task).unwrap();
                // 有的顺手添一件工具，有的把它去掉、改个名：正文里多一行。
                let made = format!("{home}/work/.{}/tools", home!());
                let make = [String::new(), format!("mkdir -p {made}; echo > {made}/甲😀; chmod +x {made}/甲😀; "), format!("rm -f {made}/*; "), format!("mv {made}/甲😀 {made}/乙{k} || true; ")][k % 4].clone();
                let with = if first > 1000 && fork(2) == 0 { " --fork" } else { "" };
                enter(&mut app, &format!("跑：{}", run(&format!("{make}tool agent{with} --description '第 {k} 个😀' - < {home}/work/外{k}"))));
            }
            9..=11 => {
                clear(&mut app);
                enter(&mut app, &format!("后台：echo 输出{k}😀; {gate}; echo 完"));
            }
            12 | 13 => {
                clear(&mut app);
                added = Some((k, false));
                enter(&mut app, &format!("慢：第 {k} 句〔{k}〕"));
            }
            14 => {
                clear(&mut app);
                enter(&mut app, "定时：");
            }
            15 | 16 => {
                clear(&mut app);
                enter(&mut app, ["/loop 1m 看看😀", "/loop", "/loop off", "/loop 随便看看"][rnd(4)]);
            }
            17 | 18 => {
                clear(&mut app);
                enter(&mut app, ["/compact", "/compact 只留接口😀", "/clear"][rnd(3)]);
            }
            19..=21 => {
                clear(&mut app);
                enter(&mut app, ["/preset 只看", "/preset full", "/preset 少一样", "/preset full"][rnd(4)]);
                // 问要不要先压缩的：随便选一个。
                if app.menu.is_some() {
                    (0..rnd(3)).for_each(|_| app.on_input(term::Input::Key(Key::Down, 0)));
                    app.on_input(term::Input::Key(Key::Enter, 0));
                    app.menu = None;
                }
            }
            22 | 23 => {
                clear(&mut app);
                let to = ["/model p/m", "/model p/n", "/model q/k", "/model @flagship"][rnd(4)];
                did += to;
                enter(&mut app, to);
                app.menu = None;
                used.remove(app.core.id(app.view.sid));
            }
            24 => {
                clear(&mut app);
                match rnd(4) {
                    0 => app.on_input(term::Input::Key(Key::Up, SHIFT)),
                    1 => app.on_input(term::Input::Key(Key::Down, SHIFT)),
                    _ => enter(&mut app, ["/effort low", "/effort high"][rnd(2)]),
                }
                app.menu = None;
                used.remove(app.core.id(app.view.sid));
            }
            25 | 26 => {
                clear(&mut app);
                enter(&mut app, "/undo");
                clear(&mut app);
                used.remove(app.core.id(app.view.sid));
            }
            27 => {
                clear(&mut app);
                used.remove(app.core.id(app.view.sid));
                enter(&mut app, "/redo");
            }
            28 => {
                clear(&mut app);
                enter(&mut app, "/stop");
            }
            29 => {
                clear(&mut app);
                enter(&mut app, "/new");
            }
            // 切到盘上随便哪一个。
            30..=32 => {
                clear(&mut app);
                disk::wait();
                let all = if dir.join("data/sessions").exists() { left(&dir.join("data/sessions")) } else { Vec::new() };
                if !all.is_empty() {
                    let id = all[rnd(all.len())].clone();
                    if dir.join("data/sessions").join(&id).join("log.jsonl").exists() && !led(&dir, &id) {
                        did += &format!("→{} ", &id[32..]);
                        app.go(&id);
                    }
                }
            }
            33 | 34 => {
                clear(&mut app);
                disk::wait();
                let was = app.core.id(app.view.sid).to_owned();
                if rnd(2) == 0 {
                    enter(&mut app, "/delete");
                } else {
                    enter(&mut app, "/sessions");
                    until!("列会话", |a: &mut App| !a.look.is_some());
                    if app.menu.is_some() {
                        (0..rnd(3)).for_each(|_| app.on_input(term::Input::Key(Key::Down, 0)));
                        if rnd(3) == 0 {
                            app.on_input(term::Input::Key(Key::Char('a'), CTRL));
                        }
                        app.on_input(term::Input::Key(Key::Char('d'), CTRL));
                        app.on_input(term::Input::Key(Key::Char('d'), CTRL));
                        app.lp.timer_del(T_ERASE);
                        app.erase();
                    }
                }
                until!("删会话", |a: &mut App| !a.core.erasing() && a.next.is_none());
                did += &format!("删 {}：{} ", &was[32..], told(&app));
                // 日志里有了的，文件要等写盘线程写。
                disk::wait();
                assert!(dir.join("data/sessions").join(app.core.id(app.view.sid)).exists() || app.core.log(app.view.sid).len() == 0, "屏幕上的会话没有了，做过的：{did}\n{}\n{}", app.core.state(), app.core.rows_of(app.view.sid).join("\n"));
                app.menu = None;
            }
            35 | 36 => {
                set = Set {
                    chat: ["p/m", "p/n", "q/k"][rnd(3)],
                    vision: ["", "p/m", "p/m"][pic(3)],
                    q: rnd(3) > 0,
                    effort: ["", "low", "high"][rnd(3)],
                    tier: rnd(2) == 0,
                    preset: ["", "", "只看"][rnd(3)],
                    own: rnd(4) > 0,
                };
                if !set.own {
                    set.preset = "";
                }
                if !set.q && set.chat == "q/k" {
                    set.chat = "p/n";
                }
                did += &format!("{set:?} {}", dress());
                until!("写默认", |a: &mut App| !a.core.keeping());
                config(&dir, &fake.url(), set);
                app.core.reread(&dir);
                app.core.folds_at(fold);
                app.view.stale(&app.core);
                app.relist(true);
                app.dirty = true;
                if !set.q || !set.tier {
                    // 用着去掉了的那一家、那一档的，下一次用什么另外说。
                    used.retain(|_, v| v.0 != "k" && !v.0.starts_with('@'));
                }
            }
            37 => app.core.arrive(),
            38 => {
                clear(&mut app);
                (0..2).for_each(|_| app.on_input(term::Input::Key(Key::Esc, 0)));
            }
            // 看子代理、回来。
            39 => {
                let all = app.core.crew(app.view.sid).iter().map(|m| m.sid.0).collect::<Vec<_>>();
                app.visit(all[rnd(all.len())]);
            }
            40 | 41 => {
                for n in 0..4 {
                    if rnd(2) == 0 {
                        std::fs::write(work.join(format!("w{n}")), "").unwrap();
                    }
                }
            }
            42 => go.store(rnd(3) > 0, Ordering::Relaxed),
            // 翻上去看、回到底部、点开末尾的一条。
            44 | 45 => (0..1 + rnd(3)).for_each(|_| app.on_input(term::Input::Key(Key::PgUp, 0))),
            46 => (0..9).for_each(|_| app.on_input(term::Input::Key(Key::PgDn, 0))),
            // 窗口变小、变大。
            47 => {
                let (w, h) = ([90, 60, 20, 90][rnd(4)], [44, 20, 4, 30][rnd(4)]);
                // 有时宽得有侧边栏，它从多宽起也换。
                if pic(3) == 0 {
                    opt::SIDEBAR_FROM.set([0, 100, 120][pic(3)]);
                }
                app.size(if pic(2) == 0 { [100, 120, 160][pic(3)] } else { w }, h);
                app.unbar();
                met[BESIDE] += (app.scr.side > 0) as usize;
            }
            // 列表、后台面板开着放一会儿。
            48 => {
                clear(&mut app);
                enter(&mut app, ["/sessions", "/jobs", "/status", "/model"][rnd(4)]);
            }
            // 给子代理发话、停下它。
            49 | 50 => {
                clear(&mut app);
                let n = 1 + rnd(6);
                enter(&mut app, &format!("跑：{}", run(&[format!("tool send_message j{n} '跑：true'"), format!("tool jobs --action stop --id j{n}"), format!("tool send_message j{n} '再看看'")][rnd(3)])));
            }
            // 自己运行一条命令：等着放行的、马上完的、起不来的。
            52..=55 => {
                clear(&mut app);
                added = Some((k, true));
                app.input.turn(true);
                let c = [format!("echo 〔{k}〕 >> {home}/work/ran; echo 输出{k}😀; {gate}; echo 完"), format!("echo 〔{k}〕 >> {home}/work/ran; seq 40"), format!("echo 〔{k}〕 >> {home}/work/ran; {gate}; exit 3")][rnd(3)].clone();
                app.on_input(term::Input::Paste(c));
                assert!(app.input.bang(), "{did}");
                app.menu = None;
                app.on_input(term::Input::Key(Key::Enter, if rnd(4) == 0 { CTRL } else { 0 }));
            }
            // `Ctrl+Enter`：带着一句新的，或者只催等着的。
            56 | 57 => {
                clear(&mut app);
                if rnd(2) == 0 {
                    added = Some((k, false));
                    app.on_input(term::Input::Paste(format!("急：第 {k} 句〔{k}〕")));
                }
                app.menu = None;
                app.on_input(term::Input::Key(Key::Enter, CTRL));
            }
            // 点一下等着的一句，取回来。
            58 | 59 => {
                clear(&mut app);
                app.dirty = true;
                app.draw();
                if app.queued > 0 && !app.geo.small() {
                    let y = app.body_h + 3 + rnd(app.queued as usize) as u16;
                    if y < app.panel_at.y {
                        did += &format!("取回第 {} 句 ", y - app.body_h - 3);
                        let n = app.core.waiting(app.view.sid).len();
                        let x = app.geo.text_x + rnd(3) as u16;
                        click(&mut app, (x, y));
                        met[TAKEN] += (app.core.waiting(app.view.sid).len() < n) as usize;
                    }
                }
            }
            // 外部编辑器：开着的时候核心照走；有时先按两下 Esc。
            60 | 61 if !app.geo.small() => {
                clear(&mut app);
                if rnd(2) == 0 {
                    (0..2).for_each(|_| app.on_input(term::Input::Key(Key::Esc, 0)));
                }
                app.on_input(term::Input::Paste("草稿".into()));
                app.menu = None;
                app.on_input(term::Input::Key(Key::Char('g'), CTRL));
                assert!(app.child.is_some(), "编辑器没有开：{:?}，{did}", app.toast.as_ref().map(|t| &t.text));
            }
            // 两下 Esc，不清框。
            60..=62 => (0..2).for_each(|_| app.on_input(term::Input::Key(Key::Esc, 0))),
            // 退出、重开。
            _ => {
                clear(&mut app);
                app.toast = None;
                disk::wait();
                let boss = app.core.boss(app.view.sid);
                let quiet = app.core.at_rest() && boss == app.view.sid && app.core.log(boss).len() > 0 && app.next.is_none() && !app.view.cleared() && !app.core.owes(boss) && !app.core.leads() && app.view.following() && (app.geo.w, app.geo.h) == (90, 44);
                let mut id = app.core.resumable(boss).map(|x| x.0);
                let (mut quiet, mut alone) = (quiet && id.is_some(), false);
                // 有时单独打开一个子代理的会话。
                if rnd(5) == 0 && dir.join("data/sessions").exists() {
                    let all: Vec<String> = left(&dir.join("data/sessions")).into_iter().filter(|x| led(&dir, x)).collect();
                    if !all.is_empty() {
                        (id, quiet, alone) = (Some(all[rnd(all.len())].clone()), false, true);
                    }
                }
                did += &format!("重开 {:?} ", id.as_deref().map(|x| &x[32..]));
                let was = if quiet { rows(&mut app) } else { Vec::new() };
                let body = app.body_h as usize;
                // 还没有轮到的命令不记进日志，输入历史里有。
                boxed.borrow_mut().extend(marks(&app.core.held_words()));
                app.core.halt(boss, &mut app.lp);
                drop(app);
                disk::wait();
                app = make(&dir, id.as_deref());
                until!("重开", |a: &mut App| a.next.is_none() && !a.core.loading(a.view.sid));
                if quiet && !app.busy() && app.core.at_rest() {
                    app.toast = None;
                    let now = rows(&mut app);
                    let state = app.core.state();
                    // 循环、定时不跟着重开，它们那一行没有了，正文就高一行：从底下对着比，顶上固定的那一句不算。
                    let high = app.body_h as usize;
                    let n = if high == body { body - 1 } else { high.min(body).saturating_sub(4) };
                    assert_eq!(was[body - n..body], now[high - n..high], "重开以后画的不一样，正文 {body} 行，现在 {}\n{}\n---\n{}\n做过的：{did}\n{state}\n{}", app.body_h, was.join("\n"), now.join("\n"), app.core.rows_of(app.view.sid).join("\n"));
                    met[REOPENED] += 1;
                }
                // 子代理的会话不自动继续。
                for _ in 0..if alone { 9 } else { 0 } {
                    step(&mut app, 3, &did);
                    assert!(!app.busy(), "没有人说话，自己开始了，做过的：{did}\n{}\n{}", app.core.state(), app.core.rows_of(app.view.sid).join("\n"));
                }
            }
        }
        // 翻过以后，有时把鼠标停在滚动条那一列、按住、拖，不一定松开。
        if (44..=46).contains(&op) && pic(2) == 0 && !app.geo.small() {
            let (x, h) = (app.geo.w - 1, app.body_h as usize + 3);
            for _ in 0..1 + pic(5) {
                let (act, x) = [(Act::Move, x), (Act::Press, x), (Act::Drag, x), (Act::Drag, x), (Act::Drag, x / 2), (Act::Release, x)][pic(6)];
                let y = pic(h) as u16;
                did += &format!("{x}:{y}:{} ", act as u8);
                app.on_input(term::Input::Mouse(act, x, y));
                app.rest();
                met[BARRED] += app.view.bar.is_some() as usize;
                met[HELD] += app.view.held() as usize;
                if pic(2) == 0 {
                    app.dirty = true;
                    app.draw();
                }
            }
        }
        // 侧边栏上滚、按住拖、松开。松开的不和按下的在同一列：这里不点。
        if app.scr.side > 0 && !app.geo.small() && pic(3) == 0 {
            for _ in 0..1 + pic(6) {
                if app.scr.side == 0 || app.geo.small() {
                    break;
                }
                let (act, y) = (pic(5), pic(app.geo.h as usize) as u16);
                let x = app.geo.w + pic(app.scr.side as usize / 2) as u16 * 2 + (act == 3) as u16;
                did += &format!("侧 {x}:{y}:{act} ");
                match act {
                    0 => app.on_input(term::Input::Wheel([-1, 1][pic(2)])),
                    _ => app.on_input(term::Input::Mouse([Act::Move, Act::Press, Act::Drag, Act::Release, Act::Move][act], x, y)),
                }
                app.rest();
                met[SIDED] += app.side.as_ref().is_some_and(|s| s.top > 0 || s.held.is_some()) as usize;
                if pic(2) == 0 {
                    app.dirty = true;
                    app.draw();
                }
            }
        }
        // 窗口太小的时候键都不收。
        spoke.extend(added.filter(|_| !app.geo.small()));
        did += &added.map_or(String::new(), |_| format!("［{}｜框 {:?}］", told(&app), app.input.written()));
        if [33, 34].contains(&op) {
            spoke.clear();
        }
        (0..rnd(8)).for_each(|_| step(&mut app, 3, &did));
        for n in 0..4 {
            if rnd(6) == 0 {
                let _ = std::fs::remove_file(work.join(format!("w{n}")));
            }
        }
        if std::env::var_os(own!("MIX_SAY")).is_some() {
            eprintln!("到这里 {}｜看着 {:?} 要换到 {:?}｜{}", did.rsplit('\n').next().unwrap(), app.view.sid, app.next.as_ref().map(|v| v.sid), app.core.state());
        }
        if app.child.is_none() {
            same(&mut app, &did);
        }
        sound(&fake, &mut from, &did);
        // 隔几步停下来一次，把画面、日志、请求对一遍。
        if rnd(5) == 0 {
            did += "停 ";
            while app.child.is_some() {
                step(&mut app, 3, &did);
            }
            clear(&mut app);
            go.store(true, Ordering::Relaxed);
            (0..4).for_each(|n| std::fs::write(work.join(format!("w{n}")), "").unwrap());
            // 刚打开的，信、没有开始的事下一下才来：连着几下都停着才算。
            let mut calm = 0;
            until!("停下来", |a: &mut App| {
                a.core.unloop(&mut a.lp);
                disk::wait();
                calm = if a.next.is_none() && a.core.at_rest() && !a.look.is_some() { calm + 1 } else { 0 };
                calm > 5
            });
            disk::wait();
            clear(&mut app);
            // 一句也不丢，一句也不重；命令至多运行一次，运行过的都在日志里。
            let logs = logs(&dir);
            let ran = marks(&std::fs::read_to_string(work.join("ran")).unwrap_or_default());
            let held = marks(&app.core.held_words());
            for &(n, own) in &spoke {
                let m = format!("〔{n}〕");
                let lines = logs.iter().map(|l| l.lines().filter(|l| l.starts_with(r#"{"k":"user""#) && !l.contains(r#","from":"#) && l.contains(&m)).count()).max().unwrap_or(0);
                let any = lines > 0 || logs.iter().any(|l| l.contains(&m));
                assert!(any || boxed.borrow().contains(&n) || held.contains(&n), "第 {n} 句（命令 {own}）没有了，退回过 {boxed:?}，手里 {held:?}，做过的：{did}\n{}\n{}", app.core.state(), app.core.rows_of(app.view.sid).join("\n"));
                assert!(redone || lines <= 1, "第 {n} 句在日志里 {lines} 次，做过的：{did}\n{}", app.core.rows_of(app.view.sid).join("\n"));
                if own {
                    let times = ran.iter().filter(|&&x| x == n).count();
                    assert!(times <= 1 && (times == 0 || lines > 0), "第 {n} 条命令运行了 {times} 次，日志里 {lines} 次，做过的：{did}\n{}", app.core.rows_of(app.view.sid).join("\n"));
                    met[RAN] += times;
                }
            }
            app.size([90, 90, 140][pic(3)], 44);
            app.unbar();
            step(&mut app, 0, &did);
            app.toast = None;
            step(&mut app, 0, &did);
            assert!(!app.lp.armed(T_TICK), "都停了还醒着：忙 {}、正文 {}、别处 {}，做过的：{did}\n{}\n{}\n{}", app.busy(), app.view.spinning(), app.turning(), app.core.state(), rows(&mut app).join("\n"), app.core.rows_of(app.view.sid).join("\n"));
            assert!(!app.busy() && app.core.crew(app.view.sid).iter().all(|m| !m.busy), "{did}");
            same(&mut app, &did);
            // 说一句，看状态行写的和发出去的是不是一样。
            let sid = app.view.sid;
            let shown = words::used(&app.core, sid).map(String::from);
            let ([.., level], _, usual) = app.core.model(sid);
            let (level, usual) = (level.to_owned(), usual.to_owned());
            let (preset, reference) = (app.core.preset(sid), app.core.chosen(sid).0.to_owned());
            let gone = !set.q && reference.starts_with("q/");
            let lack = if gone { "那一家没有了".into() } else { app.core.unready(Some(sid)) };
            // 带着这一句的才算：刚打断的那个请求，假服务器可能现在才记下来。
            let asked = |said: &str| fake.requests.lock().unwrap().iter().map(|r| (r, body_of(r))).filter(|(r, b)| whole(r) && b.contains(said) && !b.contains(FOLDS) && !looks(b) && !(pictured(b) && field(b, &["model"]) == "n")).map(|x| x.0.clone()).collect::<Vec<_>>();
            let said = format!("对一遍 {k}");
            enter(&mut app, &said);
            until!("对一遍", |a: &mut App| {
                a.core.unloop(&mut a.lp);
                a.core.at_rest()
            });
            step(&mut app, 0, &did);
            same(&mut app, &did);
            let all = asked(&said);
            let id = app.core.id(sid).to_owned();
            if !lack.is_empty() {
                assert!(all.is_empty(), "缺东西（{lack}）还发了，做过的：{did}");
                used.remove(&id);
                continue;
            }
            // 看着的是子代理的，它做完报给派它的，那边又发一次；子代理自己的 `/loop` 也可能正好到点。
            let more = app.core.led(sid) || app.core.leads();
            let words = |r: &Vec<u8>| last(&body_of(r)).1.chars().take(200).collect::<String>();
            assert!(all.len() == 1 || more && all.len() > 1, "说一句，发了 {} 个请求，做过的：{did}\n{:?}\n{}", all.len(), all.iter().map(words).collect::<Vec<_>>(), app.core.rows_of(sid).join("\n"));
            let r = seen(&all[0]);
            let want = if reference.starts_with('@') { "n" } else { reference.split('/').nth(1).unwrap() };
            assert_eq!(r.model, want, "状态行 {shown:?}，做过的：{did}");
            if !reference.starts_with('@') {
                assert_eq!(shown[0], want, "状态行 {shown:?}，做过的：{did}");
            }
            // 请求里不写强度的，状态行写的是对方默认的那一档。
            assert_eq!((&r.effort, &shown[2]), (&level, if level.is_empty() { &usual } else { &level }), "状态行 {shown:?}，做过的：{did}");
            let has = |t: &str| r.tools.iter().any(|x| x == t);
            let wants = match &*preset {
                "只看" => [false, true, false],
                "少一样" => [true, true, false],
                "full" => [true, true, true],
                "bare" => [false, false, false],
                _ => panic!("{preset}"),
            };
            assert_eq!([has("shell"), has("view"), has("schedule_wakeup")], wants, "预设 {preset}，做过的：{did}");
            // 有过回答的会话，默认的改了、配置重新读过，都不换。
            if let Some(was) = used.get(&id).filter(|_| !reference.starts_with('@')) {
                let same = r.model == was.0 && r.effort == was.1;
                assert!(same, "自己没有换过，这次 {:?}，上次 {was:?}，会话 {id}，做过的：{did}\n{}", (&r.model, &r.effort), app.core.rows_of(sid).join("\n"));
            }
            if app.core.log(sid).entries().iter().any(|e| e.kind == log::ASSISTANT) && !reference.starts_with('@') {
                used.insert(id, (r.model.clone(), r.effort.clone()));
                met[KEPT] += 1;
            }
            // 每一行回答写着的模型，和那一次请求的一样。
            let line = app.core.rows_of(sid).into_iter().rev().find(|l| l.starts_with(r#"{"k":"assistant""#)).unwrap();
            assert!(field(&line, &["model"]).ends_with(want), "{line}\n做过的：{did}");
            // 派出去一次，报一次。
            let (sent, told) = app.core.tally(sid);
            if app.core.sub(sid) == 0 && !app.core.leads() && sent != told {
                panic!("派出 {:?}、报回 {:?}，做过的：{did}\n{}\n{}", &sent[..20], &told[..20], app.core.state(), app.core.rows_of(sid).join("\n"));
            }
        }
    }
    go.store(true, Ordering::Relaxed);
    (0..4).for_each(|n| std::fs::write(work.join(format!("w{n}")), "").unwrap());
    until!("收尾", |a: &mut App| {
        a.core.unloop(&mut a.lp);
        a.next.is_none() && a.core.at_rest()
    });
    disk::wait();
    // 有的请求核对的时候还没有收全：从头再对一遍。
    sound(&fake, &mut 0, &did);
    met[UNSEEN] = fake.requests.lock().unwrap().iter().filter(|r| body_of(r).contains("this model cannot view images")).count();
    met[DESCRIBED] = fake.requests.lock().unwrap().iter().filter(|r| body_of(r).contains("<image-description")).count();
    met[AUTO] = logs(&dir).iter().map(|l| l.matches(r#""trigger":"auto""#).count()).sum();
    met[FORKS] = logs(&dir).iter().map(|l| l.lines().filter(|l| l.starts_with(log::SENT) && l.contains(r#""fork":true"#)).count()).sum();
    met[TOLD] = PAID.load(Ordering::Relaxed);
    met[KEEPS] = STORED.load(Ordering::Relaxed);
    met[MADE] = NOTED.load(Ordering::Relaxed);
    println!("种子 {first} 走完，碰到 {met:?}");
}
