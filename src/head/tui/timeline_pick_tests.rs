//! 选中：反色的和复制到的是同一些字、折下来的行接回去、装饰不带；按着拖的时候画面停住；什么时候不作数。
use super::*;

pub fn copied(v: &mut View, log: &Log) -> String {
    let mut clip = Clip::new(usize::MAX);
    log.with(|s| v.copy_src(s, &mut clip));
    clip.said
}

/// 从第 `from` 条的开头选到第 `to` 条的末尾。
pub fn pick_items(v: &mut View, from: u32, to: u32) {
    v.sel = Some((pos(from, 0, 0), pos(to, UNK, UNK)));
}

impl View {
    /// 选中的字，和屏上反色的对得上：屏上的都在里面，两头都在屏上的一个不多一个不少。给界面那一层的测试用。
    pub fn pick_holds(&mut self, core: &Core, g: &Geo, did: &str) {
        let mut clip = Clip::new(usize::MAX);
        self.copy(core, &mut clip);
        let (shown, got) = (bare(&lit(self, g)), bare(&clip.said));
        // 收着的贴的字，抄的是原文：它的两边照先后都在就行。
        if shown.contains(FOLD) {
            let mut rest = &*got;
            for part in shown.split(FOLD) {
                rest = rest.split_once(part).unwrap_or_else(|| panic!("屏上反色的 {part}\n不在选中的里面：{got}\n做过的：{did}")).1;
            }
            return;
        }
        assert!(got.contains(&shown), "屏上反色的 {shown}\n不在选中的里面：{got}\n做过的：{did}");
        if let Some((a, b)) = self.sel.filter(|&(a, b)| [a, b].iter().all(|p| self.drawn.iter().any(|d| pos(d.0, d.1, 0) >> 16 == p >> 16))) {
            assert_eq!(shown, got, "{a:?}、{b:?}，做过的：{did}");
        }
    }
}

/// [`marked`] 里代表收着的贴的字。
const FOLD: &str = "\u{1}";

/// 上一帧里反色的字。
fn lit(v: &View, g: &Geo) -> String {
    marked(v, g, REVERSE)
}

/// 上一帧里带着 `attr` 的字。行末的空格是补的底色，不带。
pub fn marked(v: &View, g: &Geo, attr: u8) -> String {
    let (mut out, mut line) = (String::new(), Line::new());
    for (y, &(i, k, _)) in v.drawn.iter().enumerate().filter(|d| d.1.1 != UNK) {
        // 固定的那句话盖着、没有排的不画。
        let Some(at) = v.cache.iter().position(|l| l.item == i).filter(|&at| v.row_at(at, k as usize).is_some()) else { continue };
        v.compose(g, v.row_at(at, k as usize), 0, &mut line);
        let most = line.text.trim_end_matches(' ').len();
        v.tint(g, y as u16, &mut line);
        let mut from = 0;
        for &(end, sty) in &line.spans {
            if sty.attr & attr != 0 {
                assert!(end as usize <= most, "行末的空格也亮了：{:?}", line.text);
                out.push_str(if sty.bg == Bg::Chip && sty.link > 0 { FOLD } else { &line.text[from..end as usize] });
            }
            from = end as usize;
        }
    }
    out
}

fn bare(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn pull(v: &mut View, log: &Log, w: u16, at: (u16, i32), rows: u16) {
    log.with(|s| v.pull_src(s, &Geo::flush(w, rows + 5), at, rows, 0));
}

/// 在正文区的一格按下，拖到另一格。
fn drag(v: &mut View, log: &Log, w: u16, from: (u16, u16), to: (u16, i32), rows: u16) {
    v.sel = v.pos(from.1, from.0).map(|p| (p, p));
    pull(v, log, w, to, rows);
}

const SAID: &str = "请看 src/main.rs 里的这一段，它很长很长，后面还有 English words in the middle  两个空格 和结尾的表情😀\n\n    缩进的一行\n第三行，结尾是中文";
const REPLY: &str = "开头一段，**粗体** and `code` 混排 with some English words，[标题在这里](https://example.com/a) 后面结尾是中文。\n\n> 引用里的一段话，也要够长才会折行，结尾是表情😀\n> 第二行\n\n- 第一条，也很长很长很长很长很长，结尾是中文\n  - 里面一条 with nested words\n- [x] 做完了\n\n1. 步骤一\n2. 步骤二\n\n```rust\nfn main() {\n    let s = \"很长的一行代码，后面还有很多字，要折行的 words words words\";\n\n}\n```\n\n最后一段😀";

/// 折行、引用竖线、列表记号、代码块的框都不带，宽窄都是同一份；代码自己的缩进、折行处的空格、空行留着。
#[test]
fn copying_gives_the_lines_back_as_they_were_whatever_the_width() {
    let log = Log(vec![format!(r#"{{"k":"user","text":"{}","at":1}}"#, esc(SAID)), asst(REPLY), END.into()], false, 0);
    let want = "开头一段，粗体 and code 混排 with some English words，标题在这里 后面结尾是中文。\n\n引用里的一段话，也要够长才会折行，结尾是表情😀\n第二行\n\n第一条，也很长很长很长很长很长，结尾是中文\n里面一条 with nested words\n做完了\n\n步骤一\n步骤二\n\nfn main() {\n    let s = \"很长的一行代码，后面还有很多字，要折行的 words words words\";\n\n}\n\n最后一段😀";
    for w in [120, 61, 47, 23, 14] {
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, w, 12);
        pick_items(&mut v, 0, 1);
        assert_eq!(copied(&mut v, &log), format!("{SAID}\n\n{want}"), "宽 {w}");
    }
}

/// 步骤：图标、竖线、连接线不带；思考折下来的行、点开的命令和输出接回去。
#[test]
fn copying_steps_leaves_their_marks_out() {
    let think = "先想一想这件事要怎么做，想得很长很长，长到要折成两行才放得下 words words\n再想，结尾是中文";
    let cmd = "echo 很长很长的一条命令，要折成两行 words words words words words\\necho 完";
    let ask = ASK.replace("先想\\n再想", &esc(think)).replace("ls -la\\\\necho 完", &esc(cmd));
    assert!(ask.contains("想得很长") && ask.contains("很长的一条命令"), "{ask}");
    let out = "输出的一行也很长很长很长很长很长很长很长很长，结尾是表情😀";
    let log = Log(vec![USER.into(), ask, TOOL1.replace("a.txt", out), TOOL2.into(), ANSWER.into(), END.into()], false, 0);
    for w in [120, 47] {
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, w, 40);
        v.items[1].flags |= EXPANDED;
        v.items[1].open = 2;
        v.touch(1, 2);
        screen(&mut v, &log, w, 40);
        pick_items(&mut v, 1, 1);
        let got = copied(&mut v, &log);
        let cmd = cmd.replace("\\n", "\n");
        let want = format!("列目录 · 1 tool · 1 thought · 1 err · 3s\n已思考 · 0.7s · 42\n{think}\n列目录\n{cmd}\n\n{out}\nb.txt\n查看 · /w/图.png");
        assert_eq!(got, want, "宽 {w}");
        assert_eq!(bare(&lit(&v, &Geo::flush(w, 45))), bare(&got), "宽 {w}");
    }
}

/// 随便从哪拖到哪、滚到哪、多宽：反色的字和复制到的是同一些；两头都在屏上的一个不多一个不少。
#[test]
fn what_is_lit_is_what_is_copied() {
    let log = long_log();
    let mut seed = 7u64;
    let mut rnd = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let (mut whole, mut cut) = (0, 0);
    for w in [120u16, 47, 14] {
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, w, 40);
        v.items[1].flags |= EXPANDED;
        v.touch(1, 2);
        for _ in 0..60 {
            log.with(|s| v.scroll_src(s, rnd(4000) as isize - 2200));
            screen(&mut v, &log, w, 40);
            v.sel = None;
            let g = Geo::flush(w, 45);
            drag(&mut v, &log, w, (rnd(w as usize) as u16, rnd(40) as u16), (rnd(w as usize) as u16, rnd(40) as i32), 40);
            screen(&mut v, &log, w, 40);
            let Some((a, b)) = v.sel.map(|(a, b)| (a.min(b), a.max(b))) else { continue };
            // 接着滚开一点：选中的有一头不在屏上了。
            if rnd(2) == 0 {
                log.with(|s| v.scroll_src(s, rnd(60) as isize - 30));
                screen(&mut v, &log, w, 40);
            }
            let (shown, got) = (bare(&lit(&v, &g)), bare(&copied(&mut v, &log)));
            let on = |p: Pos| v.drawn.iter().any(|d| pos(d.0, d.1, 0) >> 16 == p >> 16);
            if on(a) && on(b) {
                assert_eq!(shown, got, "宽 {w}，{a:?} 到 {b:?}");
                whole += (got.len() > 100) as u32;
            } else {
                assert!(got.contains(&shown), "宽 {w}，{a:?} 到 {b:?}：{shown}\n不在里面：{got}");
                cut += !shown.is_empty() as u32;
            }
        }
    }
    assert!(whole > 30 && cut > 10, "{whole} {cut}");
}

/// 碰到半个宽字算整个；两头反过来也一样；没有拖动过一格的不算选中。
#[test]
fn half_of_a_wide_character_takes_all_of_it() {
    let log = Log(vec![USER.into(), asst("ab汉字cd😀"), END.into()], false, 0);
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 60, 20);
    let y = rows.iter().position(|r| r.contains("汉字")).unwrap() as u16;
    for (a, b, want) in [(0, 1, "ab"), (3, 4, "汉字"), (2, 3, "汉"), (3, 2, "汉"), (1, 2, "b汉"), (5, 6, "字c"), (8, 9, "😀"), (7, 8, "d😀"), (9, 40, "😀"), (3, 3, ""), (20, 30, "")] {
        drag(&mut v, &log, 60, (a, y), (b, y as i32), 20);
        assert_eq!(copied(&mut v, &log), want, "{a} 到 {b}");
        assert_eq!(lit(&v, &Geo::flush(60, 25)), want, "{a} 到 {b}");
        assert_eq!(v.picked(), a != b);
    }
}

/// 跟着最新的时候按着拖：新来的字不推着画面走，不出现固定的那句话；松开接着跟。一屏还没有满、新的字让它满了也停得住。
#[test]
fn the_screen_stays_put_while_dragging_and_follows_again_afterwards() {
    for n in [3, 40] {
        super::SAID.set(String::new());
        let log = Log(vec![USER.into()], true, 0);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 20);
        for i in 0..n {
            say(&mut v, &format!("- 第{i}条，结尾是宽字符😀\n"));
        }
        v.wrote = u32::MAX;
        let was = screen(&mut v, &log, 60, 20);
        let y = was.iter().position(|r| r.contains("第1条") || r.contains("第30条")).unwrap() as u16;
        drag(&mut v, &log, 60, (2, y), (7, y as i32 + 1), 20);
        let want = copied(&mut v, &log);
        assert!(want.starts_with('第') && want.contains('\n'), "{want}");
        for i in 0..40 {
            say(&mut v, &format!("- 又来{i}条\n"));
            v.wrote = u32::MAX;
            let now = screen(&mut v, &log, 60, 20);
            // 末尾几行是新来的字，画面本来就空着的那几行会填上。
            assert_eq!(now[..y as usize + 2], was[..y as usize + 2], "{n} {i}");
            assert!(v.following());
        }
        pull(&mut v, &log, 60, (7, y as i32 + 1), 20);
        assert_eq!(copied(&mut v, &log), want);
        v.let_go();
        let now = screen(&mut v, &log, 60, 20);
        assert!(now.iter().any(|r| r.contains("又来39条")), "{now:#?}");
        assert_eq!(copied(&mut v, &log), want);
    }
}

/// AI 还在说的时候拖到正文下面空着的地方：选到现在的末一行为止，以后再来的几行、几条不算，画面上也不反色。一个字还没有回来的、说到一半的都是。
#[test]
fn words_that_come_later_are_not_picked() {
    for said in [&[][..], &["- 第一条😀\n", "- 第二条，结尾是中文\n"]] {
        super::SAID.set(String::new());
        let log = Log(vec![USER.into()], true, 0);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 30);
        said.iter().for_each(|s| say(&mut v, s));
        v.wrote = u32::MAX;
        let rows = screen(&mut v, &log, 60, 30);
        let y = rows.iter().position(|r| r.contains("第二行😀")).unwrap() as u16;
        drag(&mut v, &log, 60, (0, y), (20, 29), 30);
        v.let_go();
        let want = ["第二行😀", "第二行😀\n\n第一条😀\n第二条，结尾是中文"][!said.is_empty() as usize];
        for i in 0..4 {
            let got = copied(&mut v, &log);
            assert_eq!((got.as_str(), bare(&lit(&v, &Geo::flush(60, 35)))), (want, bare(want)), "{i}");
            say(&mut v, &format!("- 又来{i}条\n"));
            v.wrote = u32::MAX;
            screen(&mut v, &log, 60, 30);
        }
    }
}

/// 新的一截到了、还没有画出来，这时拖到下面空着的地方：选到画着的末一行为止。
#[test]
fn words_that_came_but_are_not_drawn_yet_are_not_picked() {
    super::SAID.set(String::new());
    let log = Log(vec![USER.into()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    say(&mut v, "- 第一条😀\n");
    v.wrote = u32::MAX;
    let rows = screen(&mut v, &log, 60, 30);
    let y = rows.iter().position(|r| r.contains("第一条😀")).unwrap() as u16;
    say(&mut v, "- 到了还没画\n");
    drag(&mut v, &log, 60, (0, y), (20, 29), 30);
    v.let_go();
    for i in 0..3 {
        say(&mut v, &format!("- 又来{i}条\n"));
        v.wrote = u32::MAX;
        screen(&mut v, &log, 60, 30);
    }
    assert_eq!(copied(&mut v, &log), "第一条😀");
}

/// 末一行还没有说完：接着在这一行里长出来的、代码块接着的几行都不算。拖到下面空着的地方、同一行字的右边、窗口下边以外，和从空着的地方往上拖，
/// 都一样。
#[test]
fn words_that_come_later_on_the_same_line_are_not_picked() {
    for (said, want, more) in [("一句话说到一半😀", "一句话说到一半😀", "接着说的"), ("```\n一行代码😀", "一行代码😀", "，还有\n下一行\n")] {
        for way in 0..4 {
            super::SAID.set(String::new());
            let log = Log(vec![USER.into()], true, 0);
            let mut v = View::new(SessionId(0));
            screen(&mut v, &log, 60, 30);
            say(&mut v, said);
            v.wrote = u32::MAX;
            let rows = screen(&mut v, &log, 60, 30);
            let y = rows.iter().position(|r| r.contains(want)).unwrap() as u16;
            let (from, to) = [((0, y), (20, 29)), ((0, y), (50, y as i32)), ((0, y), (20, 30)), ((20, 29), (0, y as i32))][way];
            drag(&mut v, &log, 60, from, to, 30);
            v.let_go();
            for _ in 0..3 {
                assert_eq!((copied(&mut v, &log).as_str(), bare(&lit(&v, &Geo::flush(60, 35)))), (want, bare(want)), "{way}");
                say(&mut v, more);
                v.wrote = u32::MAX;
                screen(&mut v, &log, 60, 30);
            }
        }
    }
}

/// 从字右边的空白按下，这一行接着长，再在这一行里往右拖：选到的是新长出来的那一截。
#[test]
fn dragging_over_words_that_came_after_the_press_takes_them() {
    super::SAID.set(String::new());
    let log = Log(vec![USER.into()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    say(&mut v, "一二三四五");
    v.wrote = u32::MAX;
    let rows = screen(&mut v, &log, 60, 30);
    let y = rows.iter().position(|r| r.contains("一二三四五")).unwrap() as u16;
    drag(&mut v, &log, 60, (30, y), (31, y as i32), 30);
    say(&mut v, "六七八九十，结尾是表情😀");
    v.wrote = u32::MAX;
    screen(&mut v, &log, 60, 30);
    pull(&mut v, &log, 60, (15, y as i32), 30);
    assert_eq!(copied(&mut v, &log), "六七八");
}

/// 拖到正文外面，每动一下往那边滚一行；固定的那句话盖住的两行算外面。滚到头就停。
#[test]
fn dragging_past_an_edge_scrolls_a_line_each_time() {
    let log = Log(vec![USER.into(), asst(&(0..60).map(|i| format!("第{i}行\n\n")).collect::<String>()), END.into()], false, 0);
    let mut v = View::new(SessionId(0));
    v.wrote = u32::MAX;
    screen(&mut v, &log, 60, 20);
    let end = v.drawn.iter().rposition(|d| d.0 == 1 && d.1 != UNK).unwrap() as u16;
    drag(&mut v, &log, 60, (30, end), (0, -1), 20);
    assert!(v.pos(0, 3).is_none() && v.pos(1, 3).is_none() && v.pos(2, 3).is_some(), "固定的那句话能选");
    let mut top = v.top;
    // 在盖住的第二行上也接着滚，滚到不再盖着：那里又是正文了。
    for (y, stop) in [(1, 2), (-1, 0)] {
        for _ in 0..200 {
            pull(&mut v, &log, 60, (0, y), 20);
            assert!(v.top <= top, "{:?} {top:?}", v.top);
            top = v.top;
            screen(&mut v, &log, 60, 20);
        }
        assert_eq!(top, Some((0, stop)), "{y}");
    }
    assert_eq!(v.sel.unwrap().1, pos(0, 0, 0));
    let got = copied(&mut v, &log);
    assert!(got.starts_with("你好\n第二行😀\n\n第0行\n\n第1行\n") && got.ends_with("第58行\n\n第59行"), "{got}");
    for _ in 0..200 {
        pull(&mut v, &log, 60, (0, 20), 20);
    }
    assert!(v.following());
    let got = copied(&mut v, &log);
    assert!(got.contains('▣') && !got.contains("第59行"), "{got}");
}

/// 选了几百轮：一边排一边交，手里不越攒越多，每行至多读两遍；没有要的了马上停。
#[test]
fn copying_hundreds_of_items_keeps_nothing() {
    let mut lines = Vec::new();
    for i in 0..300 {
        lines.extend([format!(r#"{{"k":"user","text":"问{i}","at":1}}"#), asst(&format!("答{i}，结尾是中文\n\n").repeat(30)), END.into()]);
    }
    let size: usize = lines.iter().map(String::len).sum();
    let log = Log(lines, false, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    let held = v.cache.len();
    pick_items(&mut v, 0, 899);
    let bytes = BYTES.get();
    let got = copied(&mut v, &log);
    assert!(v.cache.len() <= held && v.cache.capacity() <= 16, "{} {} {held}", v.cache.len(), v.cache.capacity());
    assert!(BYTES.get() - bytes < size * 3, "{} {size}", BYTES.get() - bytes);
    assert!(got.starts_with("问0\n\n答0，结尾是中文\n\n答0") && got.matches("答299，").count() == 30, "{}", &got[..200]);
    let bytes = BYTES.get();
    let mut clip = Clip::new(1000);
    log.with(|s| v.copy_src(s, &mut clip));
    let n = clip.bytes;
    assert!(n > 1000 && n < 1100 && BYTES.get() - bytes < 100_000, "{n} {}", BYTES.get() - bytes);
}

/// 宽度变了、选到的一段收起或者展开、撤回了，都不作数；只变了高度、后面又来了字的还在。
#[test]
fn a_selection_goes_when_its_rows_move() {
    let start = |w| {
        let log = whole();
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, w, 20);
        pick_items(&mut v, 1, 2);
        (v.top, v.still) = (Some((0, 0)), true);
        (v, log)
    };
    let (mut v, log) = start(60);
    screen(&mut v, &log, 60, 12);
    assert!(v.picked());
    screen(&mut v, &log, 50, 12);
    assert!(v.sel.is_none() && v.top.is_none() && !v.still);
    let (mut v, log) = start(60);
    let y = v.drawn.iter().position(|d| d.0 == 1 && d.2 == 1).unwrap();
    log.with(|s| v.click_src(s, y as u16, 0));
    assert!(v.sel.is_none() && v.top.is_none() && !v.still);
    let (mut v, log) = start(60);
    pick_items(&mut v, 2, 2);
    log.with(|s| v.click_src(s, y as u16, 0));
    assert!(v.picked(), "别的一段展开，不碰这一段的");
    let (mut v, mut log) = start(60);
    log.0.truncate(1);
    log.2 += 1;
    screen(&mut v, &log, 60, 20);
    assert!(v.sel.is_none() && v.top.is_none() && !v.still);
}
