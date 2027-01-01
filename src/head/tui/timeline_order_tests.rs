//! 随便什么先后都和从头排一遍一样：随机造事件（思考、字、调用、输出、结果、后台命令的启动、输出、结束、回报、打断、掐断、断了再来、撤回、
//! 重做、压缩、换预设、日志从外面改过）和操作（滚动、点、改窗口、清屏、切走再切回），几个界面收同样的更新。头一个照常，第二个每画一帧就把留着的全扔掉，画的字、颜色、滚动位置
//! 都要一样；第三个一直跟着底，和刚切回来的一样。`MI_AGENT_TEST_SEED` 换一个种子就是另外一批。
use super::*;
use std::collections::VecDeque;

#[derive(Default, Clone)]
struct Req {
    /// 开始想了，可以还没有字。
    began: bool,
    thought: String,
    text: String,
    calls: Vec<(String, String)>,
}

fn up<'a>(status: ToolStatus, title: Option<&'a str>, delta: Option<&'a str>, text: Option<&'a str>) -> Update<'a> {
    Update::ToolCallUpdate { id: "c", status, title, raw_input: None, delta, text }
}

/// 用时照真的时钟走，两边差得到一格：抹掉再比。思考那一步只抹最后两格（用时、token 数），前面写着标题的，一个字不抹。
fn untimed(rows: Vec<String>) -> Vec<String> {
    let bare = |s: &str| {
        let mut digit = false; // 小数点也是数的一部分：`9.9s` 和 `10s`、只露出前几个字的 `1.…` 和 `12…`
        s.chars().filter(|&c| !(core::mem::replace(&mut digit, c.is_ascii_digit()) && c == '.' || c.is_ascii_digit() || c == 'k')).collect::<String>()
    };
    let tail = |r: &str| r.rmatch_indices(" · ").nth(1).filter(|_| r.contains('✳')).map(|m| m.0);
    rows.into_iter().map(|r| match tail(&r) {
        Some(i) => [&r[..i], &bare(&r[i..])].concat(),
        None if r.contains("思考") || r.contains("hought") => bare(&r),
        None => r,
    }).collect()
}

thread_local! {
    /// 画过几帧：有后台命令的预览、有点开着的正在跑的、有点开着的结束了的（读过它的输出）、有回合中间的回报那一步、有自成一条的回报、有它
    /// 点开着的；有几帧里留着滚出了屏幕、还没照新的重排的。
    static MET: core::cell::Cell<[usize; 7]> = const { core::cell::Cell::new([0; 7]) };
    /// 断了再来的几次：断在有正文的、只有思考的、有一个没收全的调用而没有正文的。
    static BROKE: core::cell::Cell<[usize; 3]> = const { core::cell::Cell::new([0; 3]) };
    /// 撤回几次、其中接着重做的、撤到一轮中间的。
    static UNDONE: core::cell::Cell<[usize; 3]> = const { core::cell::Cell::new([0; 3]) };
    /// 画过几帧有固定在顶上的那句话。
    static PINNED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// 画过几帧停着没有换成最新的后台命令。
    static HELD: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// 这一轮里的思考都是摘要。
    static SUMMARY: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// 压缩几次、撤回压缩几次、那一行画在屏上几帧；换预设的一行画在屏上几帧。
    static FOLDED: core::cell::Cell<[usize; 4]> = const { core::cell::Cell::new([0; 4]) };
}

/// 撤掉的一行；换预设的不受影响，它不是说过的话；`spent` 本来就不画。
fn hide(l: &mut String) {
    if !l.starts_with(r#"{"k":"preset""#) && !l.starts_with(r#"{"k":"spent""#) {
        *l = l.replacen(r#"{"k":""#, r#"{"k":"没有了-"#, 1);
    }
}

/// 数一数这一帧里有哪几种。
fn meet(v: &View, rows: &[String]) {
    let mut met = MET.get();
    let seen: Vec<&Job> = (0..v.jobs.len()).filter(|&k| v.on_screen(k)).map(|k| &v.jobs[k]).collect();
    // 画着回报标题的：是段里的一步，还是自成一条的。
    let told = |kind: Kind| (0..rows.len()).filter(move |&y| ["● 后台命令", "✗ 后台命令"].iter().any(|s| rows[y].contains(s)) && v.items.get(v.drawn[y].0 as usize).is_some_and(|it| it.kind == kind));
    let has = [
        seen.iter().any(|j| !j.whole && !j.text.is_empty()),
        seen.iter().any(|j| j.whole),
        ENDED_READS.take() > 0,
        told(Kind::Steps).next().is_some(),
        told(Kind::User).next().is_some(),
        told(Kind::User).any(|y| v.items[v.drawn[y].0 as usize].open > 0),
        v.jobs.iter().any(|j| !j.fresh && v.steps_out(j.item)),
    ];
    has.iter().zip(&mut met).for_each(|(&h, m)| *m += h as usize);
    MET.set(met);
    let mut folded = FOLDED.get();
    folded[2] += rows.iter().any(|r| r.contains("上下文已压缩：")) as usize;
    folded[3] += rows.iter().any(|r| r.contains("已切换预设：")) as usize;
    FOLDED.set(folded);
}

/// 第 `k` 条后台命令点开着，视口最下面一行在它里面，它的末一行字还在下面：不看界面自己怎么判的，从头排一遍数出来。
fn below(v: &mut View, log: &Log, k: usize) -> bool {
    let (item, hit) = (v.jobs[k].item, v.jobs[k].hit);
    let Some(y) = v.drawn.last().filter(|d| v.top.is_some() && (d.0, d.2) == (item, hit)).map(|d| d.1) else { return false };
    let (mut rows, mut meta, mut subs, mut tab) = (Vec::new(), Vec::new(), Vec::new(), Table::default());
    let win = Win { rows: &mut rows, meta: &mut meta, at: 0, row: 0, lo: 0, hi: UNK as usize - 1, keep: 0 };
    log.with(|s| {
        let mut st = v.out(win, &mut subs, &mut tab, v.items[item as usize].open, (u32::MAX, 0));
        v.steps(s, item, &mut st, &mut Vec::new(), Mark::default(), false);
    });
    // 末一行字下面还有一行空的。
    meta.iter().rposition(|m| m.hit == hit).unwrap() > y as usize + 1
}

/// 画出来的后台命令都是照现在的样子。
fn jobs_hold(v: &mut View, log: &Log, name: &str) {
    for k in 0..v.jobs.len() {
        // 人往上翻着、它的末一行字还在视口下面的，停在原来的样子。
        let held = v.jobs[k].read && below(v, log, k);
        let j = &v.jobs[k];
        HELD.set(HELD.get() + (held && !j.fresh) as usize);
        assert!(j.fresh || !v.on_screen(k) || held, "{name}：第 {} 行启动的那条画在屏上，还是旧的", j.line);
        assert!(!j.over || !v.on_screen(k) || held, "{name}：结束了的不该留着");
        assert!(j.text.len() <= 4096 && (j.whole || j.text.lines().count() <= opt::BACKGROUND_ROWS.get() as usize || !j.fresh), "{name} {}", j.text.len());
    }
}

/// 往上翻过、正文区够高的时候，头一行写的是视口第一行往前最近的那句你说的话，第二行空着；那句话还露着的（只剩末尾那行空的竖线
/// 不算）、没有的，照平常画。
/// 是哪一句从日志里往前找，不照界面的索引。
fn pin_holds(v: &View, log: &Log, rows: &[String], w: u16, name: &str) {
    let pinned = v.drawn.first().is_some_and(|d| (d.1, d.2) == (UNK, 1));
    let top = v.top.filter(|_| rows.len() >= 4);
    let mut from = top.map_or(0, |t| v.items.get(t.0 as usize).map_or(log.0.len(), |it| (it.line as usize + 1).min(log.0.len())));
    let yours = |l: &&String| l.starts_with(r#"{"k":"user""#) && (l.contains(r#","typed":"#) || ![r#","cut":true"#, r#","job":"#, r#","woke":"#].iter().any(|k| l.contains(k)));
    // 和人的话一起送的回报，日志里在话后面，画在话上面。
    let report = |l: &String| l.starts_with(r#"{"k":"user""#) && l.contains(r#","job":"#);
    if let Some(it) = top.and_then(|t| v.items.get(t.0 as usize)).filter(|it| it.kind == Kind::User && log.0.get(it.line as usize).is_some_and(report)) {
        let last = |from: usize, is: &dyn Fn(&String) -> bool| log.0[..from].iter().rposition(|l| !is(l)).map_or(0, |k| k + 1);
        from = last(last(it.line as usize, &report), &|l| yours(&l));
    }
    let near = log.0[..from].iter().rposition(|l| yours(&l));
    let shown = top.is_some_and(|t| v.items.get(t.0 as usize).is_some_and(|it| Some(it.line as usize) == near && t.1 + 1 < it.h + (t.0 > 0) as u16));
    let want = near.filter(|_| !shown).map(|l| {
        let (mut said, mut row) = (String::new(), String::from("┃ "));
        // 开循环的那一句是敲的那一行。
        json::get(&log.0[l], &["typed"]).or_else(|| json::get(&log.0[l], &["text"])).unwrap().unescape_into(&mut said);
        text::truncate(said.lines().next().unwrap(), Geo::flush(w, 45).cw as usize, &mut row);
        row
    });
    assert_eq!(pinned, want.is_some(), "{name}\n{rows:?}");
    if let Some(row) = want {
        assert_eq!((rows[0].trim_start(), rows[1].as_str()), (row.trim_end(), ""), "{name}");
        PINNED.set(PINNED.get() + 1);
    }
}

/// 留着字的后台命令（没露过面的没有字，界面不一定知道它是第几步）。
fn job_states(v: &View) -> Vec<(u32, u32, u16, [bool; 3], &str)> {
    let mut all: Vec<_> = v.jobs.iter().filter(|j| !j.text.is_empty()).map(|j| (j.line, j.item, j.hit, [j.fresh, j.over, j.whole], j.text.as_str())).collect();
    all.sort();
    all
}

/// 核心的 `replay` 那样重放；`tool` 是正在跑命令。
fn reopen(log: &Log, req: &Option<Req>, tool: bool) -> View {
    let mut v = View::new(SessionId(0));
    log.with(|s| v.sync(s));
    if let Some(r) = req {
        if SUMMARY.get() && !r.thought.is_empty() {
            v.update(&Update::Summary);
        } else if r.began {
            v.update(&Update::AgentThoughtChunk { text: "" });
        }
        for p in pieces(&r.thought, 1500) {
            v.update(&Update::AgentThoughtChunk { text: p });
        }
        for p in pieces(&r.text, 1500) {
            v.update(&Update::AgentMessageChunk { text: p });
        }
        for c in &r.calls {
            v.update(&Update::ToolCall { id: "c", name: &c.0, title: "", kind: ToolKind::Other, raw_input: &c.1 });
        }
    } else if tool {
        v.update(&up(ToolStatus::InProgress, Some("正在跑的"), None, None));
        let out = RUN.with_borrow(|p| p.clone());
        if !out.is_empty() {
            v.update(&up(ToolStatus::InProgress, None, None, Some(&out)));
        }
    }
    log.with(|s| {
        v.live.note(SAID.with_borrow(|p| p.len()) as u32 * v.live.on as u32);
        v.sync(s)
    });
    v
}

fn pieces(s: &str, n: usize) -> Vec<&str> {
    let (mut out, mut a) = (Vec::new(), 0);
    while a < s.len() {
        let b = (a + n..).find(|&i| i >= s.len() || s.is_char_boundary(i)).unwrap().min(s.len());
        out.push(&s[a..b]);
        a = b;
    }
    out
}

/// 手里每一张步骤段的记号表：从头数到那个记号，行数要正好是它记的。
fn marks_hold(v: &mut View, log: &Log, name: &str) {
    for k in 0..v.cache.len() {
        let (item, stale, marks) = (v.cache[k].item, v.cache[k].stale, v.cache[k].marks.clone());
        let it = v.items[item as usize];
        let active = v.running(item) || it.flags & STAY != 0;
        if it.kind != Kind::Steps || stale != 0 || it.h == UNK || (!active && it.flags & EXPANDED == 0) {
            continue;
        }
        for m in marks.iter().skip(1) {
            let (mut rows, mut meta, mut subs, mut tab) = (Vec::new(), Vec::new(), Vec::new(), Table::default());
            let win = Win { rows: &mut rows, meta: &mut meta, at: 0, row: 0, lo: 0, hi: 0, keep: 0 };
            log.with(|s| {
                let mut st = v.out(win, &mut subs, &mut tab, it.open, (m.off, (m.aux >> 16) as u16));
                v.steps(s, item, &mut st, &mut Vec::new(), Mark::default(), false);
                assert_eq!((st.win.row.min(65534) as u16, st.no as u32), (m.rows, m.aux & NO), "{name}：第 {item} 条的记号 {}:{} 对不上", m.off, m.aux >> 16);
            });
        }
    }
}

/// 结束了、还没跟着请求走的回报，核心里排着的就是它们。
fn owe(notes: &[String]) {
    let no = |l: &String| l.split_once(r#","job":"j"#).unwrap().1.split('"').next().unwrap().parse().unwrap();
    OWED.set(notes.iter().map(|l| (no(l), l.clone())).collect());
}

fn looks(v: &View) -> Vec<String> {
    let row = |&(i, k, _): &(u32, u16, u16)| {
        let (l, m) = v.cache.iter().position(|l| l.item == i).and_then(|at| v.row_at(at, k as usize))?;
        Some(format!("{:?} {} {}", l.spans.iter().map(|s| s.1).collect::<Vec<_>>(), m.gut, m.shade))
    };
    v.drawn.iter().map(|d| row(d).unwrap_or_default()).collect()
}

fn seg_items(v: &View) -> Vec<(u32, u16, u8, u8)> {
    v.items.iter().map(|it| (it.line, it.n, it.kind as u8, it.flags & CALLS_ONLY)).collect()
}

/// 时间线的配置随便换一种。
fn settings(rnd: &mut dyn FnMut(usize) -> usize) {
    opt::THOUGHT_ROWS.set([15, 0, 3, 40][rnd(4)]);
    opt::PREVIEW_ROWS.set([10, 0, 2, 30][rnd(4)]);
    opt::OUTPUT_ROWS.set([0, 2, 10, 40][rnd(4)]);
    opt::BACKGROUND_ROWS.set([10, 0, 2, 40][rnd(4)]);
    opt::TAB.set([4, 1, 8][rnd(3)]);
    opt::STOP_AT_TOP.set((rnd(3) > 0) as u32);
    opt::FOLD.set((rnd(3) > 0) as u32);
    opt::EXPAND.set((rnd(2) > 0) as u32);
}

/// `vary`：每一轮换一种预览的行数（思考、命令、输出、后台命令的输出）、制表符的宽度、长回答停不停在开头，中途也换（重新读了配置）。
fn run(vary: bool, rounds: usize, steps: usize, seed0: u64) {
    let _back = opt::Back;
    let mut seed = std::env::var(own!("TEST_SEED")).map_or(seed0, |s| s.parse::<u64>().unwrap());
    let mut rnd = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let long = "很长的一行".repeat(30);
    let para = format!("\n    {}\n", "一段缩进的长思考，折成很多行；".repeat(120));
    let list: String = (0..60).map(|i| format!("- 第{i}条，结尾是宽字符😀\n")).collect();
    let words = ["一段说明，结尾是中文", "emoji😀", "\n", "\n\n", "- 列表项，结尾是宽字符\n", "word ", "| 甲 | 乙 |\n|--|--|\n| 一 | 二😀 |\n", &long, &para, &list, "\\n\\\\\"引号\\", "\t制表\x1b[31m红\x1b[0m\r回车\n", "\n\n**看 10k 个目录😀**\n\n", "**半截"];
    let usage = r#","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0,"cost":10000000000},"model":"m","first":1,"ms":2,"at":6400}"#;
    for round in 0..rounds {
        SUMMARY.set(round % 2 == 1);
        if vary {
            settings(&mut rnd);
        }
        let mut log = Log(Vec::new(), false, 0);
        let mut vs = [View::new(SessionId(0)), View::new(SessionId(0)), View::new(SessionId(0))];
        let (mut w, mut h) = (60, 20);
        let (mut req, mut left): (Option<Req>, usize) = (None, 0);
        // 结束了、还没跟着请求走的回报。
        let mut notes: Vec<String> = Vec::new();
        JOBS.with_borrow_mut(Vec::clear);
        owe(&[]);
        let mut trail = VecDeque::new();
        for step in 0..steps {
            fn both(vs: &mut [View; 3], u: Update) {
                vs.iter_mut().for_each(|v| {
                    v.update(&u);
                });
            }
            fn runs(vs: &mut [View; 3]) {
                RUN.set(String::new());
                both(vs, up(ToolStatus::InProgress, Some("下一个"), None, None));
            }
            fn fresh_req() -> Option<Req> {
                PENDING.set(String::new());
                SAID.set(String::new());
                CALLS.with_borrow_mut(|c| c.clear());
                Some(Req::default())
            }
            // 核心的 `start_request`：回报写在人的话后面，跟着这次请求走。
            fn report(vs: &mut [View; 3], log: &mut Log, notes: &mut Vec<String>) {
                owe(&[]);
                for n in notes.drain(..) {
                    log.0.push(n);
                    both(vs, Update::UserMessageChunk { text: "" });
                }
            }
            let line_of = |r: &Req, calls: bool| {
                let mut line = String::from(r#"{"k":"assistant""#);
                if !r.thought.is_empty() {
                    line.push_str(&format!(r#","reasoning":"{}""#, esc(&r.thought)));
                }
                if !r.text.is_empty() {
                    line.push_str(&format!(r#","text":"{}""#, esc(&r.text)));
                }
                if calls && !r.calls.is_empty() {
                    let all: Vec<String> = r.calls.iter().map(|c| format!(r#"{{"id":"c","name":"{}","args":"{}"}}"#, c.0, esc(&c.1))).collect();
                    line.push_str(&format!(r#","calls":[{}]"#, all.join(",")));
                }
                line + &usage.replace(r#","usage""#, if SUMMARY.get() { SUMMED } else { r#","usage""# })
            };
            if vary && rnd(25) == 0 {
                settings(&mut rnd);
                vs.iter_mut().for_each(|v| log.with(|s| v.relay(s)));
            }
            // 自成一条的回报只有一行，露着的时候不多：露着就常点它。
            let own = vs[0].drawn.iter().position(|d| d.2 > 1 && vs[0].items.get(d.0 as usize).is_some_and(|it| it.kind == Kind::User));
            let op = if own.is_some() && rnd(2) == 0 { 9 } else { rnd(24) };
            let mut draw = rnd(4) > 0;
            match (op, &mut req) {
                (0..=3, None) if !log.1 && !notes.is_empty() && rnd(2) == 0 => {
                    // 空闲时来的回报自己开一个回合。
                    log.1 = true;
                    report(&mut vs, &mut log, &mut notes);
                    req = fresh_req();
                }
                (0..=3, None) if !log.1 => {
                    // 十次里各有一次是定时、循环到了点自己开的，是开循环的那一句。
                    log.0.push(match rnd(10) {
                        0 => format!(r#"{{"k":"user","text":"<scheduled-task id=\"t{step}\">\n到点 {step}😀\n</scheduled-task>\n","woke":"t{step}","at":1000}}"#),
                        1 => format!(r#"{{"k":"user","text":"<loop-wakeup id=\"t{step}\">\n看看 {step}，结尾是中文\n</loop-wakeup>\n","woke":"t{step}","pace":"dynamic","at":1000}}"#),
                        2 => format!(r#"{{"k":"user","text":"<scheduled-task id=\"t{step}\">\n看看 {step}\n</scheduled-task>\n","typed":"/loop 5m 看看 {step}😀","woke":"t{step}","pace":"fixed","at":1000}}"#),
                        _ => format!(r#"{{"k":"user","text":"第 {step} 句\n{}","at":1000}}"#, "问题😀 ".repeat(rnd(40))),
                    });
                    log.1 = true;
                    both(&mut vs, Update::UserMessageChunk { text: "" });
                    report(&mut vs, &mut log, &mut notes);
                    req = fresh_req();
                }
                (0..=3, None) if left > 0 => {
                    let (shell, ok, n) = (rnd(4) > 0, rnd(4) > 0, [rnd(30), rnd(600)][(rnd(5) == 0) as usize]);
                    if rnd(2) == 0 {
                        let text = ["输出，结尾是表情😀\n", "输出，结尾是表情😀\n", "一直不换行，", "\n"][rnd(4)].repeat(n) + if rnd(9) == 0 { "\0" } else { "" };
                        RUN.with_borrow_mut(|p| p.push_str(&text));
                        both(&mut vs, up(ToolStatus::InProgress, None, None, Some(&text)));
                    } else {
                        let job = shell && rnd(3) == 0;
                        if job {
                            let (line, n) = (log.0.len() as u32, JOBS.with_borrow(Vec::len) + 1);
                            let out = ["", "挪到后台以前的输出，结尾是表情😀\n"][rnd(2)].repeat(rnd(300));
                            JOBS.with_borrow_mut(|j| j.push((line, File { out, runs: true, here: true })));
                            log.0.push(format!(r#"{{"k":"tool","id":"c","name":"shell","ok":true,"output":"Started j{n} in the background.\n","job":"j{n}","title":"说明{n}😀","at":7000}}"#));
                        } else {
                            log.0.push(format!(r#"{{"k":"tool","id":"c","name":"{}","ok":{ok},"output":"{}","at":7000}}"#, if shell { "shell" } else { "view" }, "一行输出，结尾是中文\\n".repeat(n)));
                        }
                        both(&mut vs, up(ToolStatus::Completed, None, None, None));
                        left -= 1;
                        if left > 0 {
                            runs(&mut vs);
                        } else {
                            report(&mut vs, &mut log, &mut notes);
                            req = fresh_req();
                        }
                    }
                }
                (0..=5, Some(r)) => {
                    let piece = words[rnd(words.len())];
                    match rnd(8) {
                        k @ 0..=2 if r.text.is_empty() => {
                            if SUMMARY.get() && r.thought.is_empty() {
                                both(&mut vs, Update::Summary);
                            }
                            // 想完了才给字的模型，开始想的时候发的是空的；给摘要的没有这一种。
                            let piece = if k == 0 && !SUMMARY.get() { "" } else { piece };
                            r.began = true;
                            r.thought.push_str(piece);
                            PENDING.set(esc(&r.thought));
                            both(&mut vs, Update::AgentThoughtChunk { text: piece });
                        }
                        3..=4 => {
                            r.text.push_str(piece);
                            SAID.set(esc(&r.text));
                            both(&mut vs, Update::AgentMessageChunk { text: piece });
                            vs.iter_mut().for_each(|v| v.live.note(SAID.with_borrow(|p| p.len()) as u32));
                        }
                        _ => {
                            let (name, n) = (["shell", "shell", "view"][rnd(3)], [1 + rnd(14), rnd(900)][(rnd(5) == 0) as usize]);
                            let cmd = format!("ls 第{step}个😀 \"引号\" \\反斜杠\n").repeat(n);
                            let args = format!(r#"{{"description":"{}","path":"/w/图.png","command":"{}"}}"#, "说明，结尾是中文".repeat(rnd(3)), esc(&cmd));
                            // 参数分几截到。
                            CALLS.with_borrow_mut(|c| c.push((name.into(), Vec::new())));
                            r.calls.push((name.into(), String::new()));
                            both(&mut vs, Update::ToolCall { id: "c", name, title: "", kind: ToolKind::Other, raw_input: "" });
                            for p in pieces(&args, 1 + args.len() / (1 + rnd(3))) {
                                r.calls.last_mut().unwrap().1.push_str(p);
                                CALLS.with_borrow_mut(|c| c.last_mut().unwrap().1 = esc(&r.calls.last().unwrap().1).into());
                                both(&mut vs, up(ToolStatus::InProgress, None, Some(p), None));
                            }
                        }
                    }
                }
                (6, Some(r)) if r.began || !(r.text.is_empty() && r.calls.is_empty()) => {
                    // 什么都没有说的不会算说完。
                    let how = rnd(14);
                    let how = if r.thought.is_empty() && r.text.is_empty() && r.calls.is_empty() { [0, 1, 12][how % 3] } else { how };
                    let any = !r.thought.is_empty() || !r.text.is_empty();
                    if how < 2 || how > 11 {
                        // 0 打断，1 掐断（人又说了一句），再大的是断了、过一会儿接着来：调用不留，一个字都没有的只记用量。
                        r.calls.iter().for_each(|_| both(&mut vs, up(ToolStatus::Failed, None, None, None)));
                        log.0.push(if any { line_of(r, false) } else { r#"{"k":"spent""#.to_owned() + &usage[1..] });
                        both(&mut vs, Update::TurnMeta { model: "m", ms: 2, usage: paid(1, 1, 0, ""), first_ms: 1 });
                        if how == 0 {
                            log.0.push(r#"{"k":"end","reason":"interrupted","at":6500}"#.into());
                            log.1 = false;
                            both(&mut vs, Update::TurnEnd { stop: StopReason::Cancelled, error: None });
                            (req, left) = (None, 0);
                        } else if how > 11 {
                            both(&mut vs, Update::Retry { attempt: 1, limit: 8, wait_ms: 1000, message: "断了" });
                            vs.iter_mut().for_each(|v| log.with(|s| v.sync(s)));
                            let mut broke = BROKE.get();
                            broke[if !r.text.trim().is_empty() { 0 } else { 1 + !r.calls.is_empty() as usize }] += 1;
                            BROKE.set(broke);
                            // 等的时候人说了话的、还没有正文的，没有「接着说」那一句。
                            if rnd(3) == 0 {
                                log.0.push(format!(r#"{{"k":"user","text":"等的时候说 {step}😀","at":6600}}"#));
                                both(&mut vs, Update::UserMessageChunk { text: "等的时候说" });
                            } else if !r.text.trim().is_empty() {
                                log.0.push(r#"{"k":"user","text":"<reply-cut>接着说</reply-cut>","cut":true,"at":6600}"#.into());
                                vs.iter_mut().for_each(|v| log.with(|s| v.sync(s)));
                            }
                            req = fresh_req();
                        } else {
                            log.0.push(format!(r#"{{"k":"user","text":"插一句 {step}😀","at":6600}}"#));
                            both(&mut vs, Update::UserMessageChunk { text: "插一句" });
                            report(&mut vs, &mut log, &mut notes);
                            req = fresh_req();
                        }
                    } else {
                        log.0.push(line_of(r, true));
                        left = r.calls.len();
                        req = None;
                        both(&mut vs, Update::TurnMeta { model: "m", ms: 2, usage: paid(1, 1, 0, ""), first_ms: 1 });
                        if left > 0 {
                            runs(&mut vs);
                        } else {
                            log.0.push(END.into());
                            log.1 = false;
                            both(&mut vs, Update::TurnEnd { stop: StopReason::EndTurn, error: None });
                        }
                    }
                    draw = true;
                }
                (7, _) => (w, h) = ([16, 24, 60, 100, 200][rnd(5)], [1, 2, 6, 20, 45][rnd(5)]),
                (8, _) => {
                    let by = [-3, 3, -17, 17, -200, 40, 5000][rnd(7)];
                    vs[..2].iter_mut().for_each(|v| log.with(|s| v.scroll_src(s, by)));
                }
                (9..=11, _) => {
                    let (mut y, x) = (rnd(h as usize) as u16, rnd(w as usize) as u16);
                    if let Some(k) = own {
                        y = k as u16;
                    }
                    vs[..2].iter_mut().for_each(|v| log.with(|s| v.click_src(s, y, x)));
                }
                (12, None) if !log.1 => vs[..2].iter_mut().for_each(View::clear),
                (22 | 23, None) if !log.1 && rnd(3) == 0 => {
                    let name = ["full", "bare", "审查脚本😀"][rnd(3)];
                    log.0.push(format!(r#"{{"k":"preset","preset":{{"name":"{name}"}},"at":7700}}"#));
                    vs.iter_mut().for_each(|v| log.with(|s| v.sync(s)));
                }
                (22 | 23, None) if !log.1 => {
                    let used = 1 + rnd(9999) as u64;
                    log.0.push(format!(r#"{{"k":"compact","upto":{},"trigger":"manual","list":1,"context":"事实😀\n","summary":"","before":{},"after":{used},"at":7600}}"#, log.0.len(), rnd(1_000_000)));
                    both(&mut vs, Update::UsageUpdate { used, size: 1_000_000 });
                    let mut folded = FOLDED.get();
                    folded[0] += 1;
                    FOLDED.set(folded);
                }
                (20 | 21, None) if !log.1 && vs[0].folded() => {
                    // 最后做的是压缩：只撤它。
                    let k = log.0.iter().rposition(|l| l.starts_with(r#"{"k":"compact""#)).unwrap();
                    let to = log.0.len();
                    log.0[k..].iter_mut().for_each(hide);
                    log.0.push(format!(r#"{{"k":"withdraw","skip":[[{k},{to}]]}}"#));
                    log.2 += 1;
                    let mut folded = FOLDED.get();
                    folded[1] += 1;
                    FOLDED.set(folded);
                }
                (13, None) if !log.0.is_empty() && rnd(3) == 0 => {
                    // 日志被外面改过：编号加一。空闲时还可能多出一行，后面的行号都往后挪。
                    if !log.1 && rnd(3) == 0 {
                        let k = rnd(log.0.len() + 1);
                        log.0.insert(k, r#"{"k":"没有了-","text":"谁加的一行😀"}"#.into());
                        JOBS.with_borrow_mut(|j| j.iter_mut().for_each(|j| j.0 += (j.0 >= k as u32) as u32));
                    } else if log.1 || rnd(2) == 0 {
                        let k = rnd(log.0.len());
                        log.0[k] = log.0[k].replace("说明", "改过的说明，长一点");
                    }
                    log.2 += 1;
                }
                (14, _) => {
                    // 切走再切回。
                    let v = reopen(&log, &req, left > 0);
                    vs[0] = v;
                    vs[1] = reopen(&log, &req, left > 0);
                    draw = true;
                }
                (15, _) => {
                    let room = rnd(6) as u16;
                    vs.iter_mut().for_each(|v| v.room = room);
                }
                (20 | 21, None) if !log.1 => {
                    // 核心的 `undo`、`redo`：从最后一轮里人最近说的一句（没有的从头一句）起都不算了；重做的把开头的几句再写一遍。
                    let said = |l: &String| l.starts_with(r#"{"k":"user""#) && !l.contains(r#","cut":true"#);
                    let person = |l: &String| said(l) && !l.contains(r#","job":"#) && (!l.contains(r#","woke":"#) || l.contains(r#","typed":"#));
                    let Some(last) = log.0.iter().rposition(said) else { continue };
                    let open = log.0[..last].iter().rposition(|l| l.starts_with(r#"{"k":"end""#)).map_or(0, |k| k + 1);
                    let turn = &log.0[open..];
                    let mut from = open + turn.iter().rposition(person).or_else(|| turn.iter().position(said)).unwrap();
                    while from > open && person(&log.0[from - 1]) {
                        from -= 1;
                    }
                    let (to, mut again) = (log.0.len(), log.0[from..].to_vec());
                    again.truncate(again.iter().position(|l| !l.starts_with(r#"{"k":"user""#)).unwrap_or(again.len()));
                    log.0[from..].iter_mut().for_each(hide);
                    log.0.push(format!(r#"{{"k":"withdraw","skip":[[{from},{to}]]}}"#));
                    log.2 += 1;
                    // 撤掉的几行里启动的后台命令停下，不再回报。
                    JOBS.with_borrow_mut(|j| {
                        for (n, j) in j.iter_mut().enumerate().filter(|(_, j)| j.0 as usize >= from && j.1.runs) {
                            j.1.runs = false;
                            notes.retain(|l| !l.contains(&format!(r#","job":"j{}""#, n + 1)));
                        }
                    });
                    owe(&notes);
                    let mut undone = UNDONE.get();
                    if rnd(2) == 0 {
                        log.0.append(&mut again);
                        log.1 = true;
                        req = fresh_req();
                        undone[1] += 1;
                    }
                    undone[0] += 1;
                    undone[2] += (from > open) as usize;
                    UNDONE.set(undone);
                    vs.iter_mut().for_each(|v| log.with(|s| v.sync(s)));
                }
                (16.., _) => {
                    // 随便一条正在跑的后台命令有新输出，或者结束了（文件可能被它自己删了）。
                    let live: Vec<usize> = JOBS.with_borrow(|j| (0..j.len()).filter(|&k| j[k].1.runs).collect());
                    if !live.is_empty() {
                        let (k, over) = (live[rnd(live.len())], op == 19);
                        JOBS.with_borrow_mut(|j| {
                            let f = &mut j[k].1;
                            f.out.push_str(&["后台的一行，结尾是表情😀\n", "进度 50%\r进度 100%😀", "\n", "\t一直不换行的中文，"][rnd(4)].repeat([rnd(4), rnd(700)][(rnd(4) == 0) as usize]));
                            (f.runs, f.here) = (!over, !over || rnd(4) > 0);
                        });
                        if over {
                            let how = [r#""reason":"exited","exit":0,"ms":81234"#, r#""reason":"exited","exit":2,"ms":5"#, r#""reason":"exited","signal":9,"ms":5"#, r#""reason":"stopped","ms":5"#, r#""reason":"aborted""#][rnd(5)];
                            notes.push(format!(r#"{{"k":"user","text":"<command-ended job=\"j{0}\">\n一共两行，结尾是中文\n</command-ended>\n","job":"j{0}","title":"说明{0}😀",{how},"at":7500}}"#, k + 1));
                            owe(&notes);
                        }
                        both(&mut vs, Update::JobUpdate { job: k as u32 + 1, over });
                    }
                }
                _ => {}
            }
            let it = vs[0].items.last().map(|it| (it.line, it.n, it.open, it.flags));
            trail.push_back(format!("{step}: 做 {op}，{w}×{h}，日志 {} 行（{}），收着 {:?}，还差 {left} 个结果，末条 {it:?}，顶 {:?} 画 {draw}", log.0.len(), log.2, req.as_ref().map(|r| (r.thought.len(), r.text.len(), r.calls.len())), vs[0].top));
            trail.drain(..trail.len().saturating_sub(16));
            let name = format!("第 {round} 轮第 {step} 步\n{}\n", Vec::from(trail.clone()).join("\n"));
            NAME.set(name.clone());
            if !draw {
                vs.iter_mut().for_each(|v| log.with(|s| v.sync(s)));
                continue;
            }
            let a = untimed(screen(&mut vs[0], &log, w, h));
            let v = &mut vs[1];
            (v.cache, v.near) = (Vec::new(), Vec::new());
            v.items.iter_mut().for_each(|it| it.h = UNK);
            let b = untimed(screen(v, &log, w, h));
            assert_eq!(a, b, "{name}");
            assert_eq!((vs[0].top, &vs[0].drawn), (vs[1].top, &vs[1].drawn), "{name}");
            assert_eq!(looks(&vs[0]), looks(&vs[1]), "{name}");
            assert_eq!(job_states(&vs[0]), job_states(&vs[1]), "{name}");
            vs[..2].iter_mut().for_each(|v| jobs_hold(v, &log, &name));
            // 每条命令只有一行回报：写进日志了的，或者画在末尾、还没有交给模型的，照来的先后。
            for v in &vs[..2] {
                let late: Vec<u32> = v.items[v.end()..].iter().map(|it| it.line).collect();
                assert_eq!(late, OWED.with_borrow(|o| o.iter().map(|o| o.0 | super::super::LATE).collect::<Vec<_>>()), "{name}");
                assert!(v.items[..v.end()].iter().all(|it| it.line < super::super::LATE), "{name}");
            }
            pin_holds(&vs[0], &log, &a, w, &name);
            meet(&vs[0], &a);
            marks_hold(&mut vs[0], &log, &name);
            let held: usize = vs[0].near.iter().map(Step::weight).sum();
            assert!(held <= NEAR_KEEP, "{name} {held}");
            // 切走再切回看到的和一直开着的一样。
            let mut f = reopen(&log, &req, left > 0);
            let v = &mut vs[2];
            log.with(|s| v.sync(s));
            assert_eq!(seg_items(v), seg_items(&f), "索引 {name}");
            let bill = |v: &View| (v.usage.used, v.usage.input, v.usage.output, owed(v));
            assert_eq!((v.pending, v.seen, bill(v)), (f.pending, f.seen, bill(&f)), "{name}");
            let on = |v: &View| {
                let mut on: Vec<_> = v.jobs.iter().filter(|j| !j.over).map(|j| (j.line, j.item)).collect();
                on.sort();
                on
            };
            assert_eq!(on(v), on(&f), "正在跑的 {name}");
            for v in [&mut *v, &mut f] {
                v.bottom();
                v.wrote = u32::MAX;
            }
            f.room = v.room;
            let (a, b) = (untimed(screen(v, &log, w, h)), untimed(screen(&mut f, &log, w, h)));
            assert_eq!(a, b, "切回 {name}{:?}\n{:?} {}", job_states(v), job_states(&f), opt::BACKGROUND_ROWS.get());
        }
    }
}

thread_local! {
    static NAME: core::cell::RefCell<String> = const { core::cell::RefCell::new(String::new()) };
}

/// 一批三十轮里少见的情形不一定都碰得到（量过，六十个种子里二十六个各漏一种）：漏了的换下一个种子接着来，最多五批，还没有碰到才算红。
/// 红了要看是怎么走到这里的：最后十六步。
fn guarded(vary: bool, seed: u64) {
    let given = std::env::var_os(own!("TEST_SEED")).is_some();
    let met = || PINNED.get() > 100 && MET.get().iter().chain(&BROKE.get()).chain(&UNDONE.get()).chain(&FOLDED.get()).all(|&n| n > 0);
    for k in 0..5 {
        if let Err(e) = std::panic::catch_unwind(|| run(vary, 30, 200, seed + k)) {
            println!("第 {k} 批，出事的地方：{}", NAME.with_borrow(|n| n.clone()));
            std::panic::resume_unwind(e);
        }
        if given || met() {
            break;
        }
    }
    println!("各种情形各画过几帧：{:?}，断了再来：{:?}，撤回：{:?}，压缩：{:?}，固定着一句话：{}，停着没有换的：{}", MET.get(), BROKE.get(), UNDONE.get(), FOLDED.get(), PINNED.get(), HELD.get());
    assert!(given || met(), "有一种情形没有碰到");
}

/// 出错的一步和下一步之间隔着没有步的一行（只来了空白就断了的回答、坏行）：从记号接着排的，中间那根连接线照样是红的。
#[test]
fn the_line_after_a_failed_step_stays_red_over_a_line_without_steps() {
    let call = |what: &str| format!(r#"{{"k":"assistant",{what}"calls":[{{"id":"c","name":"shell","args":"{}"}}]}}"#, esc(&format!(r#"{{"command":"{}"}}"#, "ls 😀\\n".repeat(30))));
    let bad = r#"{"k":"tool","id":"c","name":"shell","ok":false,"output":"没有这个文件😀"}"#;
    for between in [r#"{"k":"assistant","text":"\n\n"}"#, "坏行，结尾是中文"] {
        for next in ["", r#""reasoning":"想一想😀","#] {
            let mut log = Log([r#"{"k":"user","text":"问"}"#, &call(""), bad, &call(""), bad, between, &call(next)].map(String::from).to_vec(), true, 0);
            let mut v = reopen(&log, &None, true);
            screen(&mut v, &log, 60, 60);
            log.0.push(bad.into());
            v.update(&up(ToolStatus::Completed, None, None, None));
            let (a, mut f) = (screen(&mut v, &log, 60, 60), reopen(&log, &None, false));
            assert_eq!(a, screen(&mut f, &log, 60, 60));
            assert_eq!(looks(&v), looks(&f), "{between} {next}");
        }
    }
}

#[test]
fn any_order_of_events_draws_what_laying_out_from_scratch_draws() {
    guarded(false, 6);
}

#[test]
fn any_order_of_events_draws_the_same_with_other_preview_sizes() {
    guarded(true, 6);
}
