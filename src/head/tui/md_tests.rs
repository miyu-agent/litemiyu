//! md.rs、md_table.rs 的测试：每种写法排出来的字（期望的画面多数照搬旧版 `markdown/tests.rs`、`table.rs`），
//! 以及从任何一个记号接着排、只排一截，和整段排逐行相等。

use super::md::{Md, layout};
use super::md_table::Table;
use super::style::{BOLD, ITALIC, Line, Role, STRIKE, Sty, UNDER};
use super::{opt, text};
use super::win::{Mark, Win};

/// 表格要先看一遍：把 `src` 里从它要的地方起的行给它。
fn look(md: &mut Md, src: &str) {
    if let Some(from) = md.wants() {
        src[from as usize..].split('\n').all(|l| md.look(l));
        md.fit();
    }
}

/// 从记号 `from` 起把 `src` 排到头（`stop`：要的那一截 `lo..hi` 排够了就停），交回数到了第几行。
/// `rows` 里原有的行是记号以前的（`at` 是其中头一行的行号）。
fn pour(src: &str, width: u16, rows: &mut Vec<Line>, (at, lo, hi): (usize, usize, usize), marks: &mut Vec<Mark>, tab: &mut Table, from: Mark, stop: bool) -> usize {
    let mut win = Win { rows, meta: &mut Vec::new(), at, row: from.rows as usize, lo, hi, keep: 0 };
    let mut md = Md::new(width, &mut win, marks, tab, from);
    md.hand = true;
    look(&mut md, src);
    let mut off = from.off as usize;
    let done = src.strip_suffix('\n').unwrap_or(src)[off..].split('\n').all(|l| {
        md.line(l, off as u32);
        look(&mut md, src);
        off += l.len() + 1;
        !(stop && md.win.row >= hi)
    });
    if done {
        md.finish();
    }
    win.row
}

fn draw(src: &str, width: u16) -> Vec<Line> {
    let mut out = Vec::new();
    layout(src, width, &mut out);
    out
}

fn lines(src: &str, width: u16) -> Vec<String> {
    draw(src, width).into_iter().map(|l| l.text).collect()
}

/// 画面里写着 `word` 的那一段字的样式（链接的地址是第几个不算）。
fn style_of(src: &str, word: &str) -> Sty {
    for l in draw(src, 80) {
        if let Some(at) = l.text.find(word) {
            return Sty { link: 0, ..l.spans.iter().find(|s| s.0 as usize > at).unwrap().1 };
        }
    }
    panic!("画面里没有 {word}");
}

#[test]
fn headings_drop_their_hashes_and_blocks_are_spaced() {
    assert_eq!(lines("# 标题\n正文", 30), ["标题", "", "正文"]);
    assert_eq!(lines("### 小小节", 30), ["小小节"]);
    assert_eq!(lines("## 二级 ##\n\n# C#\n\n#不是标题", 30), ["二级", "", "C#", "", "#不是标题"]);
    assert_eq!(lines("标题\n===\n\n小节\n---\n正文", 30), ["标题", "", "小节", "", "正文"]);
    assert_eq!(style_of("# 标题", "标题"), Sty::of(Role::Heading).with(BOLD | UNDER));
    assert_eq!(style_of("## 小节", "小节"), Sty::of(Role::Heading).with(BOLD));
    assert_eq!(style_of("#### 小小节", "小小节"), style_of("## 小小节", "小小节"), "二级以下一个样");
}

#[test]
fn a_single_newline_stays_a_newline() {
    assert_eq!(lines("第一行\n第二行", 30), ["第一行", "第二行"]);
    assert_eq!(lines("第一行  \n第二行\\\n第三行😀", 30), ["第一行", "第二行", "第三行😀"]);
}

#[test]
fn paragraphs_wrap_by_words_and_mark_joined_lines() {
    let drawn = draw("hello wonderful world\n你好世界，这是一段比较长的中文。", 12);
    let text: Vec<&str> = drawn.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(text, ["hello ", "wonderful ", "world", "你好世界，这", "是一段比较长", "的中文。"]);
    let joined: Vec<bool> = drawn.iter().map(|l| l.joined).collect();
    assert_eq!(joined, [false, true, true, false, true, true]);
}

#[test]
fn lists_nest_and_align_their_continuations() {
    assert_eq!(lines("- 一\n  - 二\n- 三四五六七八", 10), ["▪ 一", "  • 二", "▪ 三四五六", "  七八"]);
    assert_eq!(lines("- a\n  - b\n    - c\n      - d", 40), ["▪ a", "  • b", "    ◦ c", "      ◦ d"]);
    assert_eq!(lines("3. a\n4. b", 20), ["3. a", "4. b"]);
    assert_eq!(lines("1) a\n1) b\n1) c", 20), ["1. a", "2. b", "3. c"], "编号从头一项起逐项加一，`1)` 也画成 `1.`");
    assert_eq!(lines("- [x] 好了\n- [ ] 没好", 20), ["☑ 好了", "☐ 没好"]);
    let _back = opt::Back;
    assert_eq!(opt::config(&[("icon.bullets", "*+-"), ("icon.checked", "x"), ("icon.unchecked", "o")]), []);
    assert_eq!(lines("- a\n  - b\n    - c\n      - d", 40), ["* a", "  + b", "    - c", "      - d"]);
    assert_eq!(lines("- [x] 好了\n- [ ] 没好", 20), ["x 好了", "o 没好"]);
    opt::config(&[]);
    assert_eq!(lines("* a\n+ b\n\n- c", 20), ["▪ a", "▪ b", "▪ c"], "隔着空行的项之间也不空行");
    assert_eq!(lines("9. 九\n10. 十五六七八九", 10), ["9. 九", "10. 十五六", "    七八九"]);
    assert_eq!(lines("1. 一\n   - 里\n2. 二", 20), ["1. 一", "   • 里", "2. 二"]);
    assert_eq!(lines("-\n- 空的上一项😀", 20), ["▪ ", "▪ 空的上一项😀"]);
    assert_eq!(style_of("- 苹果", "▪"), Sty::of(Role::Accent));
}

#[test]
fn lists_get_one_blank_line_before_the_outermost_only() {
    assert_eq!(lines("前言\n- a\n  - b\n\n后记", 20), ["前言", "", "▪ a", "  • b", "", "后记"]);
    assert_eq!(lines("- a\n\n  第二段\n- b", 20), ["▪ a", "", "  第二段", "▪ b"]);
    assert_eq!(lines("- a\n懒接续\n\n1. x", 20), ["▪ a", "  懒接续", "", "1. x"]);
    assert_eq!(lines("2026. 不是从一起的不打断段落\n- 这个打断", 40), ["2026. 不是从一起的不打断段落", "", "▪ 这个打断"]);
}

#[test]
fn quotes_have_a_dim_bar_and_italic_text() {
    assert_eq!(lines("> 引用的话\n> 第二行\n\n正文", 30), ["│ 引用的话", "│ 第二行", "", "正文"]);
    assert_eq!(lines("> 外\n> > 里😀\n> - 项", 30), ["│ 外", "│ ", "│ │ 里😀", "│ ", "│ ▪ 项"]);
    assert_eq!(lines("前😀\n\n> #\n\n后😀", 30), ["前😀", "", "后😀"], "没画出字的块不留下带竖线的空行");
    assert_eq!(style_of("> 引用的话", "引用"), Sty::of(Role::Quote).with(ITALIC));
    assert_eq!(style_of("> 引用的话", "│"), Sty::of(Role::Dim));
    assert_eq!(style_of("> 引用**粗**", "粗"), Sty::of(Role::Strong).with(ITALIC | BOLD));
}

/// 照搬旧版 `tests/quotes.rs`：引用套 1、8、64 层，排在 80、40、20 列里，每行都放得进窗口，字都在。
#[test]
fn deep_quotes_keep_their_text_visible_in_narrow_windows() {
    let said = "引用里的一句话，结尾是表情🐚";
    for depth in [1usize, 8, 64, 200] {
        let src = "> ".repeat(depth) + said;
        for width in [80u16, 40, 20] {
            let shown = lines(&src, width);
            assert!(shown.iter().all(|l| text::width(l) <= width as usize), "{depth} 层、{width} 列：{shown:?}");
            let words: String = shown.concat().replace(['│', ' ', '>'], "");
            assert_eq!(words, said, "{depth} 层、{width} 列");
            if depth * 2 + 10 <= width as usize {
                assert!(shown[0].starts_with(&"│ ".repeat(depth)), "放得下的几层就画几层");
            }
        }
    }
}

#[test]
fn deep_lists_stop_nesting_at_the_limit() {
    let src: String = (0..70).map(|i| "  ".repeat(i) + "- 第 " + &i.to_string() + " 层🙂\n").collect();
    let shown = lines(&src, 200);
    for i in 0..70 {
        let want = "第 ".to_string() + &i.to_string() + " 层🙂";
        assert_eq!(shown.iter().filter(|l| l.contains(&want)).count(), 1, "第 {i} 层自己一行");
    }
    assert!(shown.iter().all(|l| text::width(l) <= 200));
}

#[test]
fn inline_styles() {
    let b = |src, word| style_of(src, word);
    assert_eq!(b("这是**粗体**字", "粗体"), Sty::of(Role::Strong).with(BOLD));
    assert_eq!(b("这是*斜体*字", "斜体"), Sty::of(Role::Emph).with(ITALIC));
    assert_eq!(b("这是 _斜体_ 字", "斜体"), Sty::of(Role::Emph).with(ITALIC));
    assert_eq!(b("这是~~删掉~~字", "删掉"), Sty::of(Role::Text).with(STRIKE));
    assert_eq!(b("这是`代码`字", "代码"), Sty::of(Role::Code));
    assert_eq!(b("***又粗又斜***", "又粗"), Sty::of(Role::Strong).with(BOLD | ITALIC));
    assert_eq!(b("**粗里的`代码`**", "代码"), Sty::of(Role::Code).with(BOLD));
    assert_eq!(b("**粗 *里斜* 粗**", "里斜"), Sty::of(Role::Strong).with(BOLD | ITALIC));
    assert_eq!(b("*斜 **里粗** 斜*", "斜 "), Sty::of(Role::Emph).with(ITALIC));
    assert_eq!(b("# 标题里**粗**", "粗"), Sty::of(Role::Strong).with(BOLD | UNDER));
    assert_eq!(b("这是**粗体**字", "这是"), Sty::of(Role::Text));
    assert_eq!(b("这是**粗体**字", "字"), Sty::of(Role::Text));
    assert_eq!(lines("**粗**、*斜*、~~删~~、`码`、***全***、__粗__、_斜_ 完😀", 60), ["粗、斜、删、码、全、粗、斜 完😀"]);
}

#[test]
fn marks_that_do_not_pair_are_drawn_as_written() {
    for src in [
        "2 * 3 * 4",
        "snake_case_name 和 a_b_c",
        "**没收尾",
        "没开头**",
        "~单个波浪线~ 和 ~5 元",
        "a * b* c",
        "`没收尾的代码",
        "价格 5 * 3=15，6 * 2=12",
        "这是_不斜_的",
        "[不是链接] 和 [也不是](",
        "a < b 且 c > d，</br>、<abbr>Ctrl</abbr>",
        "结尾是星号😀*",
    ] {
        assert_eq!(lines(src, 80), [src]);
    }
    assert_eq!(lines("*a **b* c**", 80), ["a b c"], "交叉的照 CommonMark 的配对算法：三对都配上");
    assert_eq!(lines("\\*不是斜体\\* \\# \\| \\\\", 80), ["*不是斜体* # | \\"]);
    assert_eq!(lines("`` a`b `` 和 ` x `", 80), ["a`b 和 x"]);
    assert_eq!(lines("`**不加粗**` 和 `<br>`", 80), ["**不加粗** 和 <br>"]);
}

/// 照搬旧版 `tests/cjk_emphasis.rs` 的意思：中日韩文里紧挨标点的 `**`、`~~` 也能配上。
#[test]
fn emphasis_next_to_cjk_punctuation_still_pairs() {
    assert_eq!(lines("**遥测（telemetry）**是指😀", 60), ["遥测（telemetry）是指😀"]);
    assert_eq!(style_of("**遥测（telemetry）**是指", "遥测"), Sty::of(Role::Strong).with(BOLD));
    assert_eq!(style_of("**遥测（telemetry）**是指", "是指"), Sty::of(Role::Text));
    assert_eq!(lines("这是**重点。**后面和~~（删）~~字，**(半角)**后", 60), ["这是重点。后面和（删）字，(半角)后"]);
    assert_eq!(lines("**跨\n行（x）**是", 60), ["跨", "行（x）是"]);
    assert_eq!(lines("**没收尾（x）", 60), ["**没收尾（x）"]);
}

/// 每一段是链接的字，和它去哪里；折成几行的一行一个，一行里挨着、去同一处的算一个。
fn links(src: &str, width: u16) -> Vec<(String, String)> {
    let (mut rows, mut tab) = (Vec::new(), Table::default());
    pour(src, width, &mut rows, (0, 0, usize::MAX), &mut Vec::new(), &mut tab, Mark::default(), false);
    let mut out: Vec<(String, String)> = Vec::new();
    for l in rows {
        let (mut from, mut was) = (0, 0);
        for (end, sty) in l.spans {
            let said = &l.text[from..end as usize];
            if sty.link > 0 && sty.link == was {
                out.last_mut().unwrap().0 += said;
            } else if sty.link > 0 {
                out.push((said.to_string(), tab.links[sty.link as usize - 1].to_string()));
            }
            (from, was) = (end as usize, sty.link);
        }
    }
    out
}

/// 几种写法、折成几行、在表格的哪里，去的都是自己的地址；标题里写着别的地址的，去的是括号里那个。
#[test]
fn every_link_goes_to_its_own_address_wherever_it_is_drawn() {
    let own = |want: &[(&str, &str)]| -> Vec<_> { want.iter().map(|w| (w.0.to_string(), w.1.to_string())).collect() };
    let src = "看[文**档**😀](<https://a.example/x y> \"说明\")，<https://b.example/甲>和https://c.example/z(1)。[](https://d.example)";
    // 尖括号里的不能有汉字：照原文画，里面的裸地址到汉字为止。
    let want = [("文档😀", "https://a.example/x y"), ("https://b.example/", "https://b.example/"), ("https://c.example/z(1)", "https://c.example/z(1)"), ("https://d.example", "https://d.example")];
    assert_eq!(links(src, 100), own(&want));
    assert_eq!(links("[甲](u1)[乙](u2)[甲](u1)", 40), own(&[("甲", "u1"), ("乙", "u2"), ("甲", "u1")]));
    let near = ["https://a.example/1", "https://a.example/2", "https://a.example/3", "https://a.example/4"];
    assert_eq!(links("<https://a.example/1><https://a.example/2>https://a.example/3<https://a.example/4>", 100), own(&near.map(|a| (a, a))), "挨着的各是各的");
    assert_eq!(links("[说 [1] 明 [ 完](https://e.example) `https://f.example` [x](没有收尾", 60), own(&[(" 完", "https://e.example")]), "最近的一个 `[` 才是开头");
    assert_eq!(links("[说 [1] 明](https://e.example)后", 60), own(&[("说 [1] 明", "https://e.example")]));
    assert_eq!(links("[https://good.example](https://evil.example) https://c.example/[1]", 60), own(&[("https://good.example", "https://evil.example"), ("https://c.example/[1]", "https://c.example/[1]")]));
    assert_eq!(links("[一二三四五六七](https://a.example)", 6), own(&[("一二三", "https://a.example"), ("四五六", "https://a.example"), ("七", "https://a.example")]));
    let table = "| [头](h) | 二 |\n|---|---|\n| [甲乙丙丁](a) | https://b.example/长 |\n| 三 | [四](d) |";
    let all = own(&[("头", "h"), ("甲乙丙丁", "a"), ("https://b.example/", "https://b.example/"), ("四", "d")]);
    assert_eq!(links(table, 60), all);
    // 表头先排好，等量完整张表才画：量的时候清地址不能清掉它的。
    let long = String::from("| [头](h) |\n|---|\n") + &(0..200).map(|n| format!("| [{n}](u{n}) |\n")).collect::<String>();
    assert_eq!(links(&long, 60)[..2], own(&[("头", "h"), ("0", "u0")]));
    // 逐行写的：每一段都有表头当标题，那里的链接也去它自己的地址。
    let narrow = links(table, 12);
    assert!(narrow.iter().all(|l| l.0.is_empty() || all.iter().any(|w| w.1 == l.1 && w.0.contains(&l.0))), "{narrow:?}");
    let mut to: Vec<_> = narrow.iter().map(|l| &l.1[..]).collect();
    to.dedup();
    assert_eq!(to, ["h", "a", "https://b.example/", "h", "d"]);
}

/// 一段里的链接超过 255 个：多的照样画成链接，只是点不开；没有行用到的地址让出位置，别的不挪。
#[test]
fn an_address_nobody_shows_gives_its_place_to_the_next() {
    let many: String = (0..300).map(|n| format!("[{n}](u{n}) ")).collect();
    let got = links(&many, 2000);
    assert_eq!(got.len(), 255);
    assert!(got.iter().all(|l| l.1 == format!("u{}", l.0)));
    let mut tab = Table::default();
    let line = |link| Line { spans: vec![(1, Sty { link, ..Sty::of(Role::Link) })], ..Line::new() };
    for n in 0..255 {
        assert_eq!(tab.link(&format!("甲{n}")), n as u8 + 1);
    }
    assert_eq!((tab.link("乙"), tab.link("")), (0, 0));
    tab.sweep(&[line(200), line(0)], &line(1), 256);
    assert_eq!(tab.links.len(), 255, "没有攒到那么多，不看");
    tab.sweep(&[line(200), line(0)], &line(1), 255);
    let said = |tab: &Table, k: usize| tab.links[k].to_string();
    assert_eq!((said(&tab, 0), said(&tab, 1), said(&tab, 199), tab.links.len()), ("甲0".into(), String::new(), "甲199".into(), 200));
    assert_eq!((tab.link("乙"), tab.link(""), tab.link("丙")), (2, 0, 3));
    tab.sweep(&[line(2)], &Line::new(), 0);
    assert_eq!((tab.links.len(), said(&tab, 1)), (2, "乙".into()));
}

#[test]
fn links_show_their_title_and_bare_addresses_are_underlined() {
    assert_eq!(lines("看[文档](https://a.example/x_y \"说明\")。", 60), ["看文档。"]);
    assert_eq!(style_of("看[文档](https://a.example)。", "文档"), Sty::of(Role::Link).with(BOLD | UNDER));
    assert_eq!(
        lines("见 <https://a.example/x> 和 https://b.example/a_b(c)。", 60),
        ["见 https://a.example/x 和 https://b.example/a_b(c)。"]
    );
    assert_eq!(style_of("见 https://b.example/a_b。", "https"), Sty::of(Role::Link).with(UNDER));
    assert_eq!(style_of("见 https://b.example/a_b。", "。"), Sty::of(Role::Text));
    assert_eq!(lines("[](https://a.example) 和 [**粗**标题](<a b.md>)", 60), ["https://a.example 和 粗标题"]);
    assert_eq!(lines("[a [b] c](x) xhttps://不是 (https://a.example/页)", 60), ["a [b] c xhttps://不是 (https://a.example/页)"]);
    assert_eq!(lines("&lt;div&gt; &amp;&nbsp;&quot;x&#39; &copy;", 60), ["<div> &\u{a0}\"x' &copy;"]);
    // 只写了一半的、后面紧跟着字的、落在末尾的。
    assert_eq!(lines("&amp😀 &#39 &&lt;中&gt;文&quot;&", 60), ["&amp😀 &#39 &<中>文\"&"]);
}

/// `![说明](地址)` 写成 `[图片: 说明]`，没有写说明的写文件名，从头到尾是一个链接（旧版后面还写地址，这里不写：链接点得开；测试照它的 `rules_images_and_breaks`、
/// `an_image_line_is_one_link_from_its_first_character`、`an_image_without_words_shows_its_file_name`）。
#[test]
fn a_picture_is_written_as_its_words() {
    let own = |want: &[(&str, &str)]| -> Vec<_> { want.iter().map(|w| (w.0.to_string(), w.1.to_string())).collect() };
    assert_eq!(lines("看![猫😀](https://a.example/c.png \"说明\")。", 60), ["看[图片: 猫😀]。"]);
    for word in ["[图", "猫", "]"] {
        assert_eq!(style_of("看![猫](a.png)。", word), Sty::of(Role::Link).with(BOLD | UNDER), "{word}");
    }
    assert_eq!(style_of("看![猫](a.png)。", "。"), Sty::of(Role::Text));
    // 说明里有别的记号：位置都不能错。
    for (words, shown) in [("**粗**说明", "粗说明"), ("a*b", "a*b"), ("3*4 网格", "3*4 网格"), ("_说明_", "说明"), ("~~旧~~", "旧"), ("my_photo", "my_photo"), ("`码`😀", "码😀"), ("看 [1] 处", "看 [1] 处")] {
        assert_eq!(lines(&format!("前![{words}](a.png)后"), 60), [format!("前[图片: {shown}]后")]);
        assert_eq!(links(&format!("前![{words}](a.png)后"), 60), own(&[(&format!("[图片: {shown}]"), "a.png")]));
    }
    // 说明就是地址的，后面紧跟的字也不算进去。
    assert_eq!(links("![a.png](a.png)后面的字很长很长", 60), own(&[("[图片: a.png]", "a.png")]));
    for (src, name) in [("/tmp/imgs/墙_01.png", "墙_01.png"), ("https://a.example/a/cat.jpg?w=200#top", "cat.jpg"), ("dir/", "dir"), ("", "")] {
        assert_eq!(lines(&format!("![]({src})"), 80), [format!("[图片: {name}]")]);
    }
    assert_eq!(lines("![](<a b/c d.png>)", 60), ["[图片: c d.png]"]);
    assert_eq!(links("前![图](a.png)中![](b/c.png)后[文](d)", 60), own(&[("[图片: 图]", "a.png"), ("[图片: c.png]", "b/c.png"), ("文", "d")]));
    // 徽章：标题是图片的链接去的是链接的地址；链接里不套链接，图片里可以套图片。
    assert_eq!(links("[![构建](x.svg) 状态](https://a.example) [乙](u)", 60), own(&[("[图片: 构建] 状态", "https://a.example"), ("乙", "u")]));
    assert_eq!(links("[甲 ![乙](u1)![丙](u2) 丁](u3)", 60), own(&[("甲 [图片: 乙][图片: 丙] 丁", "u3")]));
    assert_eq!(links("![甲 ![乙](u1) 丙](u2)", 60), own(&[("[图片: 甲 [图片: 乙] 丙]", "u2")]));
    assert_eq!(links("![甲 [乙](u1) 丙](u2)", 60), own(&[("乙", "u1")]));
    // 没有收尾的、转义的、代码里的照原文；光一个 `!` 是平常的字。
    for same in ["![没有收尾](https", "![没有地址]", "好!", "!", "a!b", "!!["] {
        assert_eq!(lines(same, 60), [same]);
    }
    assert_eq!(lines("\\![甲](u) `![乙](u)` !![丙](u) \\\\![丁](u)", 80), ["!甲 ![乙](u) ![图片: 丙] \\[图片: 丁]"]);
    assert_eq!(lines("**粗![图](a.png)粗**", 60), ["粗[图片: 图]粗"]);
    assert_eq!(style_of("*斜![图](a.png)*", "[图片"), Sty::of(Role::Link).with(BOLD | UNDER | ITALIC));
    assert_eq!(lines("| 图 |\n|---|\n| ![😀](a.png) |", 60)[3], "│ [图片: 😀] │");
}

#[test]
fn code_blocks_get_frames() {
    assert_eq!(lines("```python\nx = 1  # c\n```", 20), ["╭─ code python ─────", "x = 1  # c", "────────────────────"]);
    assert_eq!(lines("```\n\n中文😀\n```", 12), ["╭─ code ────", " ", "中文😀", "────────────"]);
    assert_eq!(lines("~~~~ rust ignore\n```\n~~~\n~~~~~\n后", 16), ["╭─ code rust ───", "```", "~~~", "────────────────", "", "后"]);
    // 放不下的语言名截掉，带省略号
    assert_eq!(lines("```averyveryverylonglanguage\n```", 10), ["╭─ code a…", "──────────"]);
    assert_eq!(lines("```语言名\n```", 12), ["╭─ code 语…─", "────────────"]);
    assert_eq!(style_of("```\nx\n```", "╭"), Sty::of(Role::Dim));
    assert_eq!(style_of("```\n**x**\n```", "**x**"), Sty::of(Role::Text));
}

/// 认得语言的代码块着色：框线照旧，折下来的行接着上半行的颜色；没有写语言的、不认得的照平常的字。
#[test]
fn code_is_colored_by_its_language() {
    assert_eq!(style_of("```rust\nlet x = 1;\n```", "let"), Sty::of(Role::Chip));
    assert_eq!(style_of("```rust\nlet x = 1;\n```", "╭"), Sty::of(Role::Dim));
    assert_eq!(style_of("- ```Rust ignore\n  let x = 1;\n  ```", "let"), Sty::of(Role::Chip));
    for lang in ["", "没有这种", "text"] {
        assert_eq!(style_of(&("```".to_string() + lang + "\nlet x = 1;\n```"), "let"), Sty::of(Role::Text));
    }
    let drawn = draw("```c\n/* 很长很长很长的注释😀 */ int 甲;\n```", 12);
    let faint: Vec<bool> = drawn.iter().map(|l| l.spans[0].1.role == Role::Faint).collect();
    assert_eq!(faint, [false, true, true, true, false], "{drawn:?}");
    // 注释跨过一行，没有字的行、收尾以后的都对。
    let drawn = draw("```c\n/* 头\n\nint 中\n尾 */ int 甲;\n```", 40);
    let roles: Vec<Vec<Role>> = drawn[1..5].iter().map(|l| l.spans.iter().map(|s| s.1.role).collect()).collect();
    assert_eq!(roles, [vec![Role::Faint], vec![Role::Faint], vec![Role::Faint], vec![Role::Faint, Role::Chip, Role::Text]], "{drawn:?}");
}

/// 空格不另起一段，留着的分段正好那么长：看着一屏代码的时候，占的和要写给终端的都是照它算的。
#[test]
fn spaces_in_code_take_no_part_of_their_own() {
    let drawn = draw("```rust\n    let mut x: u8 = 1; // 注释 😀 尾\n```", 60);
    let l = &drawn[1];
    let mut from = 0;
    let words: Vec<&str> = l.spans.iter().map(|s| &l.text[core::mem::replace(&mut from, s.0 as usize)..s.0 as usize]).collect();
    assert!(words[1..].iter().all(|w| !w.trim().is_empty()), "{words:?}");
    assert!(l.spans.windows(2).all(|s| s[0].1 != s[1].1), "{:?}", l.spans);
    assert_eq!(l.spans.capacity(), l.spans.len());
}

#[test]
fn an_unfinished_code_block_runs_to_the_end() {
    let shown = lines("看：\n```rust\nfn main() {", 20);
    assert_eq!(shown, ["看：", "", "╭─ code rust ───────", "fn main() {", "────────────────────"]);
}

#[test]
fn long_code_lines_wrap_and_tabs_expand() {
    let drawn = draw("```\nlet 变量 = \"一个很长的字符串😀\";\n```", 14);
    let text: Vec<&str> = drawn.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(text, ["╭─ code ──────", "let 变量 = \"一", "个很长的字符串", "😀\";", "──────────────"]);
    assert!(drawn[2].joined && drawn[3].joined && !drawn[1].joined);
    let code = "```go\nfunc f() {\n\tg()\n  \tx\n}\n```";
    assert_eq!(lines(code, 40)[2..4], ["    g()", "    x"]);
    let _back = opt::Back;
    opt::TAB.set(3);
    assert_eq!(lines(code, 40)[2..4], ["   g()", "   x"]);
    // 列表的缩进是 Markdown 的规矩，不跟着变：一个制表符还是够嵌一层。
    assert_eq!(lines("- 甲\n\t- 乙", 40), ["▪ 甲", "  • 乙"]);
}

#[test]
fn a_code_block_in_a_list_item_carries_the_marker_on_its_top_rule() {
    let shown = lines("- ```rust\n  let x = 1;\n  ```\n- 后", 20);
    assert_eq!(shown, ["▪ ╭─ code rust ─────", "  let x = 1;", "  ──────────────────", "▪ 后"]);
    assert_eq!(lines("> ```\n> 代码\n> ```", 12), ["│ ╭─ code ──", "│ 代码", "│ ──────────"]);
}

#[test]
fn rules_and_breaks() {
    assert_eq!(lines("a\n\n---\n\nb", 60), ["a", "", "─".repeat(20).as_str(), "", "b"]);
    assert_eq!(lines("a\n\n* * *\n___", 30)[2], "─".repeat(16));
    assert_eq!(lines("***", 200), ["─".repeat(40)]);
    assert_eq!(lines("上<br>下", 60), ["上", "下"]);
    assert_eq!(lines("上<br/>中<BR />下<br >尾😀", 60), ["上", "中", "下", "尾😀"]);
    assert_eq!(lines("- 项<br>续行", 60), ["▪ 项", "  续行"]);
}

/// 每一种块在每一种宽度下画出来的每一行都不超过宽度（分隔线、代码框的语言名、表格、深的列表和引用、长的链接）。
/// 从 6 列起：再窄连列表的记号加一个字都放不下，最窄的窗口里正文也有 6 列以上。
#[test]
fn no_row_is_wider_than_the_width() {
    let lang = "a".repeat(80) + "中";
    let samples = [
        "---".to_string(),
        "- 项\n\n  ***".to_string(),
        "```".to_string() + &lang + "\ncode 中文😀\n```",
        "> ```很长很长很长很长的语言名\n> x\n> ```".to_string(),
        "| 甲 | 乙乙乙乙乙乙 |\n|---|---|\n| 一二三四五六七八 | 😀😀😀 |".to_string(),
        "- a\n  - b\n    - c\n      > d\n      > > 结尾是中文的长长长长长长长长长长的一句话".to_string(),
        "# 标题标题标题标题标题标题标题标题\n[链接文字链接文字](https://example.com/很长很长的地址) 😀".to_string(),
        "`行内代码行内代码行内代码行内代码行内代码`".to_string(),
    ];
    for src in &samples {
        for w in 6..=60u16 {
            for l in draw(src, w) {
                // 折行处的 ASCII 空格可以挂在行外（见 text::wrap）
                assert!(text::width(l.text.trim_end_matches(' ')) <= w as usize, "{w} 列：{:?} 来自 {src:?}", l.text);
            }
        }
    }
}

#[test]
fn tables_are_drawn_with_rules() {
    assert_eq!(lines("| a | b |\n|---|--:|\n| 1 | 2 |", 30), ["┌───┬───┐", "│ a │ b │", "├───┼───┤", "│ 1 │ 2 │", "└───┴───┘"]);
    assert_eq!(
        lines("| 左 | 右 |\n|:--|--:|\n| a | b |\n| 长一点 | c |", 40),
        [
            "┌────────┬────┐",
            "│ 左     │ 右 │",
            "├────────┼────┤",
            "│ a      │  b │",
            "├────────┼────┤",
            "│ 长一点 │  c │",
            "└────────┴────┘"
        ]
    );
    assert_eq!(
        lines("a | 中\n:-: | :-:\n长长长长 | b\n\n后", 40),
        ["┌──────────┬────┐", "│    a     │ 中 │", "├──────────┼────┤", "│ 长长长长 │ b  │", "└──────────┴────┘", "", "后"]
    );
    assert_eq!(style_of("| a | b |\n|---|---|\n| 1 | 2 |", "┌"), Sty::of(Role::Dim));
    assert_eq!(style_of("| a | b |\n|---|---|\n| 1 | 2 |", "│"), Sty::of(Role::Dim));
}

#[test]
fn table_cells_keep_inline_styles_and_heads_are_bold() {
    let src = "| 名 | `码头` |\n|---|---|\n| **粗** | `a \\| b` 和 [链](u) |";
    assert_eq!(
        lines(src, 40),
        ["┌────┬─────────────┐", "│ 名 │ 码头        │", "├────┼─────────────┤", "│ 粗 │ a | b 和 链 │", "└────┴─────────────┘"]
    );
    assert_eq!(style_of(src, "名"), Sty::of(Role::TableHead).with(BOLD));
    assert_eq!(style_of(src, "码头"), Sty::of(Role::TableHead).with(BOLD), "表头里的代码也用表头色");
    assert_eq!(style_of(src, "粗"), Sty::of(Role::Strong).with(BOLD));
    assert_eq!(style_of(src, "a | b"), Sty::of(Role::Code));
    assert_eq!(style_of(src, "链"), Sty::of(Role::Link).with(BOLD | UNDER));
}

#[test]
fn wide_characters_and_emoji_count_two_columns_in_cells() {
    let shown = lines("| 项 | 值 |\n|---|---|\n| 全角：ＡＢ，。 | 😀👍🏽 |\n| e\u{301}x | 👨‍👩‍👧 |\n| abc | 末尾🎉 |", 60);
    assert_eq!(
        shown,
        [
            "┌────────────────┬────────┐",
            "│ 项             │ 值     │",
            "├────────────────┼────────┤",
            "│ 全角：ＡＢ，。 │ 😀👍🏽   │",
            "├────────────────┼────────┤",
            "│ e\u{301}x             │ 👨‍👩‍👧     │",
            "├────────────────┼────────┤",
            "│ abc            │ 末尾🎉 │",
            "└────────────────┴────────┘",
        ]
    );
    assert!(shown.iter().all(|l| text::width(l) == 27));
}

#[test]
fn a_table_never_stretches_and_shrinks_its_widest_column_first() {
    let src = "| 短 | 说明 |\n|---|---|\n| a | 任何能执行命令的语言都行，比如 bash、Python |";
    // 自然宽：2 + 43 + 7 = 52 列。窗口再宽也不拉伸。
    for width in [52, 80, 200] {
        assert_eq!(lines(src, width)[0], "┌────┬─────────────────────────────────────────────┐", "宽 {width}");
    }
    assert_eq!(lines(src, 51)[0], "┌────┬────────────────────────────────────────────┐", "少一列就把最宽的那列收一格");
    // 宽 39：第二列收到 30 列，格内折行；折在空白上的那一行框线不歪（旧版 `a_cell_folded_on_a_space_keeps_the_rules_in_line`）。
    assert_eq!(
        lines(src, 39),
        [
            "┌────┬────────────────────────────────┐",
            "│ 短 │ 说明                           │",
            "├────┼────────────────────────────────┤",
            "│ a  │ 任何能执行命令的语言都行，比如 │",
            "│    │ bash、Python                   │",
            "└────┴────────────────────────────────┘",
        ]
    );
    // 两列的保底宽是 14：第二列收到 14 还放得下的最窄窗口是 2 + 14 + 7 = 23。
    assert_eq!(lines(src, 23)[0], "┌────┬────────────────┐");
    assert!(!lines(src, 22)[0].starts_with('┌'), "再窄就退化");
}

#[test]
fn br_breaks_lines_inside_cells() {
    assert_eq!(
        lines("| 步骤 | 说明 |\n|---|---|\n| 一<br>二 | 先装<br/>再跑😀 |\n| 三 | x |", 40),
        [
            "┌──────┬────────┐",
            "│ 步骤 │ 说明   │",
            "├──────┼────────┤",
            "│ 一   │ 先装   │",
            "│ 二   │ 再跑😀 │",
            "├──────┼────────┤",
            "│ 三   │ x      │",
            "└──────┴────────┘",
        ]
    );
    // 退化成逐行以后 `<br>` 照样换行。
    let wide = "| 步骤 | 很长的说明 |\n|---|---|\n| 一<br>二 | 这一格的字多到两列各收到十四列也放不下 abcdefghijklmnopqrstuvwxyz |";
    assert_eq!(lines(wide, 16)[..2], ["步骤：一", "二"]);
}

/// 照搬旧版 `a_table_that_cannot_fit_is_written_one_row_per_paragraph`。
#[test]
fn a_table_that_cannot_fit_is_written_one_row_per_paragraph() {
    let heads = ["臂", "次", "过", "严格", "超时", "未做", "请求", "输入M"];
    let row = |name: &str, n: usize| {
        let mut s = "| ".to_string() + name;
        (1..n).for_each(|i| s += &(" | ".to_string() + &i.to_string()));
        s + " |\n"
    };
    let table = |n: usize| {
        "| ".to_string() + &heads[..n].join(" | ") + " |\n" + &"|---".repeat(n) + "|\n" + &row("miyu 极简", n) + &row("dsh 极简", n)
    };
    let shown = lines(&table(8), 40);
    assert!(!shown.iter().any(|l| l.contains('┌')), "不画表格：{shown:#?}");
    assert!(shown.iter().all(|l| text::width(l) <= 40));
    assert_eq!(shown[0], "臂：miyu 极简");
    assert_eq!(shown[3], "严格：3");
    assert_eq!(shown[7], "输入M: 7");
    assert_eq!(shown[8], "─".repeat(16), "段间横线");
    assert_eq!(shown[9], "臂：dsh 极简");
    assert_eq!(shown.len(), 17, "表头那一行不另写");
    assert_eq!(draw(&table(8), 40)[0].spans, [(6, Sty::of(Role::TableHead).with(BOLD)), (17, Sty::of(Role::Text))]);
    assert!(lines(&table(2), 40)[0].starts_with('┌'), "放得下的照旧画表格");
    // 同一张表：窗口从宽到窄，先收列宽、再退化。
    assert!(lines(&table(8), 110)[0].starts_with('┌'));
    assert!(lines(&table(8), 73)[0].starts_with('┌'), "八列各 8 列的保底宽加框线是 73 列");
    let narrow = lines(&table(8), 12);
    assert!(narrow.contains(&"─".repeat(12)) && narrow.iter().all(|l| text::width(l) <= 12), "横线不超过窗口：{narrow:#?}");
}

/// 照搬旧版 `tables_with_wide_and_non_breaking_spaces_render_at_every_width`：格子里中英混排、表情，空白是全角空格、
/// 不间断空格、普通空格，各种宽度下每行一样宽。
#[test]
fn tables_with_wide_and_non_breaking_spaces_render_at_every_width() {
    for blank in ['\u{3000}', '\u{a0}', ' '] {
        for k in 0..64 {
            let b = blank.to_string();
            let cell = "a".repeat(k) + &b + "中文 mixed😀" + &b + &b + "tail_long_word_here";
            let src = "| col1 | col2 |\n|---|---|\n| ".to_string() + &"x".repeat(12) + " | " + &cell + " |";
            for width in 20..90 {
                let shown = lines(&src, width);
                if shown[0].starts_with('┌') {
                    let w = text::width(&shown[0]);
                    assert!(w <= width as usize && shown.iter().all(|l| text::width(l) == w), "{blank:?} k={k} 宽 {width}：{shown:#?}");
                } else {
                    assert!(shown.iter().all(|l| text::width(l.trim_end()) <= width as usize), "{blank:?} k={k} 宽 {width}：{shown:#?}");
                }
            }
        }
    }
}

/// 流到一半的表格：每一步都是表格的样子，不露出原文的竖线和横线。
#[test]
fn a_table_that_is_still_arriving_is_drawn_as_far_as_it_got() {
    // 表头正在写：先当一行表头画。
    assert_eq!(lines("前言\n| 名", 30), ["前言", "", "┌────┐", "│ 名 │", "└────┘"]);
    assert_eq!(lines("| 名 | 值", 30), ["┌────┬────┐", "│ 名 │ 值 │", "└────┴────┘"]);
    assert_eq!(lines("|", 30), [""; 0], "一个格子都没有时不画");
    // 分隔行没到齐：只画表头，不把 `|--` 画出来。
    let head = ["┌────┬────┐", "│ 名 │ 值 │", "└────┴────┘"];
    for half in ["|", "|-", "|--", "|---|", "|---|-", "|---|:", "|---|--:"] {
        assert_eq!(lines(&("| 名 | 值 |\n".to_string() + half), 30), head, "分隔行写到 {half}");
    }
    assert_eq!(lines("| 名 | 值 |\n|---|--:|\n", 30), head);
    // 最后一行没写完：缺的格子补空。
    assert_eq!(lines("| 名 | 值 |\n|---|--:|\n|", 30), ["┌────┬────┐", "│ 名 │ 值 │", "├────┼────┤", "│    │    │", "└────┴────┘"]);
    assert_eq!(
        lines("| 名 | 值 |\n|---|--:|\n| 甲😀", 30),
        ["┌──────┬────┐", "│ 名   │ 值 │", "├──────┼────┤", "│ 甲😀 │    │", "└──────┴────┘"]
    );
    // 某一行列数不对：少的补空，多的丢掉。
    assert_eq!(
        lines("| 名 | 值 |\n|---|--:|\n| 甲 |\n| 乙 | 2 | 多的 | 也丢 |", 30),
        ["┌────┬────┐", "│ 名 │ 值 │", "├────┼────┤", "│ 甲 │    │", "├────┼────┤", "│ 乙 │  2 │", "└────┴────┘"]
    );
    // 分隔行的列数和表头对不上：不是表格，照段落画（GFM 的规矩）。
    assert_eq!(lines("| 名 | 值 |\n|---|\n后面", 30), ["| 名 | 值 |", "|---|", "后面"]);
    // 表格后面没有空行紧跟着别的块：表格到此为止。
    assert_eq!(lines("| a |\n|---|\n| 1 |\n# 标题", 30)[4..], ["└───┘", "", "标题"]);
}

#[test]
fn blank_lines_at_either_end_are_not_drawn() {
    assert_eq!(lines("", 20), [""; 0]);
    assert_eq!(lines("\n\n你好\n\n世界\n\n\n", 20), ["你好", "", "世界"], "首尾的空行不画");
    assert_eq!(lines("a\r\n\r\nb\tc\u{1}d", 20), ["a", "", "b cd"]);
}

/// 流式切分的样本：多数照搬旧版 `tests/split.rs` 的 `TRICKY`（后面的字会改前面排版的几种），加上表格流到一半的各种样子。
pub(super) const SAMPLES: &[&str] = &[
    "开头一段。\n\n```rust\nfn a() {}\n\nlet x = 1;\n```\n\n后面一段。\n\n````\n```\n里面\n```\n````\n\n~~~py\nprint(1)\n~~~\n紧跟着\n\n末尾",
    "段落\n\n    code1\n\n    code2\n\n后面\n    还是段落\n\n    又一块\n\n完",
    "- a\n- b\n\n- c\n\n段落\n\n1. x\n2. y\n\n3. z\n\n* 换记号\n+ 又换\n\n3. 从三起\n\n10. 十\n\n1) 括号\n2) 二\n\n- [ ] 没做\n- [x] 做了\n\n尾巴",
    "> 引一\n>\n> - 项\n>   > 更深\n\n> 引二\n懒接续\n\n段\n\n- 外\n  - 内\n    - 再内\n\n      内里的段\n\n结束\n\n> ```\n> 代码\n> ```\n\n收",
    "a | b\n--- | ---\n1 | 2\n\n下一段\n\n| x |\n|---|\n| y |\n表格后面没空行\n\n| 很长很长的一列标题 | 另一列也很长很长很长 | 第三列 |\n|:---|---:|:---:|\n| 一<br>二 | 3 | 四五六七八九十一二三四五 |\n\n完",
    "标题\n=====\n\n段落\n---\n\n段落二\n\n---\n\n分隔线上面\n\n***\n\n___\n\n- - -\n\n尾",
    "一行  \n二行\\\n三行<br>四行\n\n下一段  \n\n后面\n   \n隔着空格的空行\n \n最后",
    "a\tb\r\n\r\n\t缩进的?\r\n\r\n段\t有\t制表\r\n\r\n```\n\tx\n```\n\n完",
    "# 一级\n\n*强调\n\n没收尾*\n\n**粗** `代码\n\n跨段` 完\n\n## 二级 ##\n\n###### 六级\n\n正文",
    "**遥测（telemetry）**是指😀\n\n这是**重点。**后面和~~（删）~~字，**(半角)**后\n\n**跨\n行（x）**是\n\n| 甲 | **（x）**是 |\n|---|---|\n| 1 | 2 |\n\n`**（x）**是` 完\n\n**没收尾（x）",
    "\n\n\n你好\n\n世界\n\n\n",
    "- 项\n```\n- 不是项\n```\n\n# 标题\n- 一\n- 二\n\n段落\n```\n代码\n```\n完",
    "看 https://example.com/a_b 和 <https://example.com>。\n\n![图](a.png)\n\n[标题](https://example.com/x)\n\n`/etc/hosts` 和 /usr/bin\n\n完",
    "&amp; &lt; <foo>bar</foo>\n\n<div>\n块\n</div>\n\n段",
    "前言：\n\n```rust\n/* 多行\n注释 */ let a = \"字符串😀\";\nfn main() {\n    // 中文注释\n\n    let b = 1;\n}\n```\n\n后面😀",
    "```python\ns = \"\"\"多行\n字符串 ' 里面\n\"\"\"\nx = 1\n\n\ny = 2\n\n\n",
    "  ```js\n  let x = 1;\n    let y;\n let z;\n  ```\n\n尾",
    "~~~~\n```\n里面\n~~~\n还是代码\n~~~~~\n\n完",
    "- 项\n\n  ```\n  代码\n  更多代码\n  ```\n\n段",
    "段落\n```\n代码1\n代码2\n```\n紧跟😀\n\n```diff\n+ 加的\n- 删的\n```",
    "```\n很长很长很长很长很长很长的一行代码😀😀\n下一行也很长很长很长很长很长\n``\n````\n\n完",
    // 以下是本项目加的：表格流到一半的各种样子、列表后面紧跟像编号的行、空的列表项、嵌套里的表格。
    "说明：\n\n| 名字 | 说明😀 | 数 |\n|:--|:-:|--:|\n| 甲 | 第一行<br>第二行 | 1 |\n| 乙 | **粗** `码` |\n| 丙 | 多 | 3 | 4 |\n|\n\n表后一段😀",
    "| 臂 | 次 | 过 | 严格 | 超时 | 未做 | 请求 | 输入M |\n|---|---|---|---|---|---|---|---|\n| miyu 极简 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |\n| dsh 极简 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |\n\n尾😀",
    "1. 一\n2. 二\n\n3\n\n3. 三\n\n- a\n\n-\n\n- b\n\n2\n\n2) 另起\n\n末😀",
    "- 外\n  | a | b |\n  |---|---|\n  | 1 | 2 |\n- 后\n\n> | 引 | 用 |\n> |--|--|\n> | 表 | 格😀 |\n\n| 不是表格\n\n|---|\n\n| 孤零零一行 |",
    "### 小结\n\n1. **第一步**：安装\n   ```sh\n   cargo install x\n   ```\n2. **第二步**：运行 `x --help`\n   - 子项 *斜*\n   - 子项二\n\n> 提示：别忘了[看文档](https://example.com)。\n\n---\n\n完成 🎉",
];

/// 原文越来越长（正在收的回答）：每一步只从最后一个记号接着排，排出来的和整段排逐行相等。
/// 交回每次重排的原文最多有多长。
fn fed_in_steps(src: &str, width: u16, mut step: impl FnMut() -> usize) -> usize {
    let (mut rows, mut marks, mut tab) = (Vec::new(), vec![Mark::default()], Table::default());
    let (mut end, mut most) = (0, 0);
    while end < src.len() {
        end = (end + step()).min(src.len());
        while !src.is_char_boundary(end) {
            end += 1;
        }
        let now = &src[..end];
        // 最后一行还没写完，没收尾的表格里列宽还会变：那里的记号不作数（timeline 的 `lay_reply` 也是这样做的）。
        let last = now.rfind('\n').map_or(0, |i| i + 1) as u32;
        let from = marks[marks.len() - 1];
        most = most.max(end - from.off as usize);
        rows.truncate(from.rows as usize);
        let mut win = Win { rows: &mut rows, meta: &mut Vec::new(), at: 0, row: from.rows as usize, lo: 0, hi: usize::MAX, keep: 0 };
        let mut md = Md::new(width, &mut win, &mut marks, &mut tab, from);
        look(&mut md, now);
        let mut off = from.off as usize;
        for l in now.strip_suffix('\n').unwrap_or(now)[off..].split('\n') {
            md.line(l, off as u32);
            look(&mut md, now);
            off += l.len() + 1;
        }
        let loose = md.finish().map_or(last, |at| last.min(at + 1));
        marks.truncate(marks.partition_point(|m| m.off < loose).max(1));
        assert_eq!(rows, draw(now, width), "宽 {width}，喂到第 {end} 个字节：{now:?}");
    }
    most
}

/// 代码着色跨行的样本：没有收尾的块注释和字符串、长得要折行的、列表和引用里的、接着换一种语言的。
const COLORED: &[&str] = &[
    "```rust\n/* 一\n// 二 */ let a = \"/*\"; /* 三\n\n四 */ fn f() {}\n```\n中间\n\n```py\nx = 1 # 不接着上一块\n\"\"\"文档'''\n还是\"\"\" + None\n'''又\n```\n\n尾😀",
    "- 项\n  ```sh\n  echo \"hi $USER 很长很长很长很长的一行${HOME}😀\" --force # 注释\n  ```\n\n> ```c\n> /* 引用里\n> 的 */ #define MAX 1\n> ```\n\n```diff\n--- a\n+++ b\n@@ -1 +1 @@\n-旧的\n+新的\n```",
    "```js\n\tconst 变量 = `反引号`; // 注\n\t/* 没有收尾\n\n\tlet x = 1;\n",
];

#[test]
fn a_growing_text_laid_out_from_its_last_mark_equals_whole_layout_at_every_character() {
    for src in SAMPLES.iter().chain(COLORED) {
        for width in [80, 24, 9] {
            // 一个字一个字地来。
            fed_in_steps(src, width, || 1);
            // 一段一段地来（像模型送的那样，长短不一）。
            for seed in [1u32, 7] {
                let mut x = seed;
                fed_in_steps(src, width, || {
                    x = x.wrapping_mul(1103515245).wrapping_add(12345);
                    (x >> 16) as usize % 23 + 1
                });
            }
        }
    }
}

/// 一篇长回答：段落、列表、表格、代码块轮着来，共 `rounds` 轮。
fn long_answer(rounds: usize) -> String {
    let mut s = String::new();
    for i in 0..rounds {
        let n = i.to_string();
        s += &("## 第 ".to_string()
            + &n
            + " 节\n\n这一节讲**要点** "
            + &n
            + "，里面有 `code`、[链接](https://example.com/"
            + &n
            + ") 和一些中文字，还有表情😀。\n\n");
        s += "- 第一项，带*斜体*\n- 第二项\n  - 嵌套的一项\n\n";
        s += "| 名字 | 说明 | 数 |\n|:--|:-:|--:|\n| 甲 | 第一行<br>第二行 | 1 |\n| 乙 | 说明文字比较长一点点 | 22 |\n\n";
        s += "```rust\nfn main() {\n    println!(\"你好😀\");\n}\n```\n\n";
    }
    s
}

#[test]
fn a_growing_answer_relays_out_a_bounded_tail_however_long_it_gets() {
    let block = long_answer(1).len();
    // 一个字一个字地来：每次重排的原文不超过最长的一块加一个空行和下一块的头一个字（这里取一整轮的长度当上界，和全文多长无关）。
    let most = fed_in_steps(&long_answer(15), 80, || 1);
    assert!(most <= block, "一次最多重排了 {most} 字节，一轮 {block} 字节");
    // 一次来 40 个字节：上界多出一段的长度。
    let most = fed_in_steps(&long_answer(60), 80, || 40);
    assert!(most <= block + 40, "一次最多重排了 {most} 字节");
    // 没收尾的长代码块：一行一个记号。
    let src = "开头\n\n```rust\n".to_string() + &(0..400).map(|i| format!("let 变量{i} = \"😀\";\n")).collect::<String>();
    let most = fed_in_steps(&src, 30, || 29);
    assert!(most < 64 + 29, "没收尾的长代码块里一次最多重排了 {most} 字节");
}

/// 整篇排一遍记下记号以后，任何一截都能从它前面最近的记号排出来，和整篇里的那一截逐行相等；
/// 排这一截读的原文不超过记号的间距加这一截加一块。
#[test]
fn any_span_laid_out_from_the_nearest_mark_equals_that_span_of_the_whole() {
    let big = big_answer();
    for (src, width) in SAMPLES.iter().chain(COLORED).map(|s| (*s, 24)).chain([(big.as_str(), 100), (big.as_str(), 37), (big.as_str(), 9)]) {
        let whole = draw(src, width);
        let (mut marks, mut tab) = (vec![Mark::default()], Table::default());
        let total = pour(src, width, &mut Vec::new(), (0, 0, 0), &mut marks, &mut tab, Mark::default(), false);
        assert_eq!(total, whole.len());
        assert!(marks.windows(2).all(|m| m[0].off < m[1].off && m[0].rows <= m[1].rows));
        let mut seed = 99u32;
        let mut most = 0;
        for k in 0..if src.len() > 9999 { 400 } else { whole.len() } {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let lo = if src.len() > 9999 { (seed >> 8) as usize % total } else { k };
            let hi = (lo + [1, 7, 40, 70][k % 4]).min(total);
            let at = marks.partition_point(|m| m.rows as usize <= lo).max(1) - 1;
            let mut got = Vec::new();
            // 留着的那张表换成别的：从表格中间接着排时自己重新量。
            let mut fresh = Table::default();
            let end = pour(src, width, &mut got, (lo, lo, hi), &mut marks.clone(), if k % 3 == 0 { &mut fresh } else { &mut tab }, marks[at], true);
            assert_eq!(got[..], whole[lo..hi], "宽 {width}：第 {lo} 到 {hi} 行，从第 {at} 个记号（{}，第 {} 行）排起", marks[at].off, marks[at].rows);
            assert!(end >= hi);
            if let Some(next) = marks.get(marks.partition_point(|m| (m.rows as usize) < end)) {
                most = most.max(next.off - marks[at].off);
            }
        }
        if src.len() > 9999 {
            // 长文里记号够密：表格的行、代码块的行、顶层的块边界上都有。间距之外只多出要的那一截和一块（这里最长的一块是那个 700 词的段落）。
            assert!(marks.len() > src.len() / 8192 && most < 48 * 1024, "{} 个记号，一截最多读了 {most} 字节", marks.len());
        }
    }
}

/// 计时，只打印不断言：`cargo test timing -- --nocapture` 看数。
#[test]
fn timing() {
    let src = long_answer(60);
    let t = std::time::Instant::now();
    let mut rows = 0;
    for _ in 0..20 {
        rows = draw(&src, 100).len();
    }
    let whole = t.elapsed() / 20;
    let t = std::time::Instant::now();
    let mut feeds = 0u32;
    fed_in_steps(&src, 100, || {
        feeds += 1;
        12
    });
    let fed = t.elapsed();
    let big = big_answer();
    let t = std::time::Instant::now();
    let total = pour(&big, 100, &mut Vec::new(), (0, 0, 0), &mut vec![Mark::default()], &mut Table::default(), Mark::default(), false);
    println!("整段：{} 字节、{rows} 行，一遍 {whole:?}；越来越长 {feeds} 次共 {fed:?}（每次还整段排一遍对照），每次 {:?}；只数不排 {} 字节 {total} 行 {:?}", src.len(), fed / feeds, big.len(), t.elapsed());
}

/// 照搬旧版 `deeply_nested_markdown_fits_a_small_stack` 的样本，加上审查找到的病态写法：模型写出的深套、不成对的
/// Markdown 排得出来，而且行内扫描看的字节数随长度线性地涨（长度翻倍，看的字节数不到 2.5 倍；按平方涨的是 4 倍）。
/// 不量墙钟时间：数的是扫描往前、往后看了多少个字节（`md::LOOKED`）。
#[test]
fn hostile_inputs_are_laid_out_in_linear_steps() {
    // 一层一层往深里套，到 100 层再从头来：总长和 n 成正比。
    let deep_list = |n: usize| (0..n / 100).map(|i| "  ".repeat(i % 100) + "- 第 " + &i.to_string() + " 层\n").collect::<String>();
    let samples: [(&str, &dyn Fn(usize) -> String); 24] = [
        ("图片", &|n| "![](a)".repeat(n / 6)),
        ("图片套图片", &|n| "![".repeat(n / 2) + "字" + &"](a)".repeat(n / 2)),
        ("图片前面的反斜线", &|n| "\\".repeat(n) + "![字](a)"),
        ("深引用", &|n| ">".repeat(n) + " 深引用"),
        ("深列表", &deep_list),
        ("一行的列表记号", &|n| "- ".repeat(n) + "最深处😀"),
        ("强调", &|n| "*_".repeat(n) + "字" + &"_*".repeat(n)),
        ("方括号", &|n| "[".repeat(n) + "字" + &"](x)".repeat(n)),
        ("方括号一个链接", &|n| "[".repeat(n) + "字](x)"),
        ("标签", &|n| "<b><i>".repeat(n) + "字" + &"</i></b>".repeat(n)),
        ("表格里的反引号", &|n| "| a |\n|---|\n| ".to_string() + &"`".repeat(n) + " |"),
        ("反引号", &|n| "` a `` b ".repeat(n / 4)),
        ("星号", &|n| "**a* ".repeat(n / 4)),
        ("宽表", &|n| "| a ".repeat(n / 4) + "|\n" + &"|---".repeat(n / 4) + "|\n" + &"| 1 ".repeat(n / 4)),
        // 审查 1.12 的三种
        ("地址后面全是右括号", &|n| "http://a".to_string() + &")".repeat(n)),
        ("[a](x 重复", &|n| "[a](x".repeat(n / 5)),
        ("[]( 重复", &|n| "[](".repeat(n / 3)),
        // 同一类：尖括号的地址、说明、尖括号裸地址、最后才有右括号、括号套括号的地址
        ("[a](<x 重复", &|n| "[a](<x".repeat(n / 6)),
        ("[a](x \" 重复", &|n| "[a](x \"".repeat(n / 7) + ")"),
        ("<http://a 重复", &|n| "<http://a".repeat(n / 9)),
        ("[a](x 重复再收尾", &|n| "[a](x".repeat(n / 5) + ")"),
        ("地址里的括号", &|n| "[a](".to_string() + &"(".repeat(n) + "x" + &")".repeat(n) + ")"),
        ("地址当标题", &|n| "[http://a](".repeat(n / 11)),
        ("地址后面全是右方括号", &|n| "看 https://a/".to_string() + &"]".repeat(n) + "结尾是中文"),
    ];
    for (name, make) in samples {
        let steps = |n: usize| {
            super::md::LOOKED.with(|c| c.set(0));
            let src = make(n);
            let shown = lines(&src, 60);
            assert!(!shown.is_empty() && shown.concat().contains(['字', '深', '层', 'a', 'h', '[', '<', '中']), "{name}");
            super::md::LOOKED.with(|c| c.get()) + src.len() as u64
        };
        let (one, two) = (steps(10_000), steps(20_000));
        assert!(two * 10 <= one * 25, "{name}：一万字节看了 {one} 个字节，两万字节看了 {two} 个");
    }
}

/// 一批排好的行的指纹：字、样式的分段、是不是折下来的行，都算进去（FNV-1a）。
pub(super) fn print_of<'a>(rows: impl Iterator<Item = &'a Line>, mut h: u64) -> u64 {
    let mut eat = |bytes: &[u8]| bytes.iter().for_each(|&b| h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    for l in rows {
        eat(l.text.as_bytes());
        for s in &l.spans {
            eat(&s.0.to_le_bytes());
            eat(&[s.1.role as u8, s.1.attr, s.1.bg as u8]);
        }
        eat(&[0xff, l.joined as u8]);
    }
    h
}

pub(super) const PRINT_SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// 一篇约 200 kB 的长回答：五百行的表格、几百行的代码块、套了几层的列表和引用、很长的段落，
/// 中文、全角标点、表情（带连接符的、国旗）、组合字符都有，各种块的边界上都放了多字节的字。
pub(super) fn big_answer() -> String {
    let mut s = String::from("\n\n# 长回答😀\n\n开头一段，带**粗体**、*斜体*、`代码` 和[链接](https://example.com/a_(b))。\n第二行是同一段，结尾是中文\n\n");
    let mut seed = 7u32;
    let mut next = move |n: u32| {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        (seed >> 16) % n
    };
    let words = ["结尾是中文", "word", "混排 mixed，文字", "👨‍👩‍👧", "🇨🇳", "e\u{301}", "（全角括号）", "supercalifragilisticexpialidocious", "`行内 code`", "**粗**", "~~删~~", "…", "　", "<br>", "a|b", "https://example.com/x?y=1", "😀🎉"];
    let mut phrase = |n: u32, bar: bool, s: &mut String| {
        for k in 0..n {
            let w = words[next(words.len() as u32) as usize];
            if bar && (w.contains('|') || w == "<br>" && k % 2 == 0) {
                continue;
            }
            s.push_str(w);
            if next(3) > 0 {
                s.push(' ');
            }
        }
    };
    for round in 0..3 {
        let r = round.to_string();
        s += &format!("## 第 {r} 节：表格\n\n| 序号 | 名字😀 | 说明 | 数 |\n|---:|:--|:-:|--:|\n");
        for i in 0..500 {
            s += &format!("| {i} | 第{i}行 | ");
            phrase(1 + (i as u32 * 7 + round) % 9, true, &mut s);
            s += if i % 11 == 3 { " |\n" } else if i % 13 == 5 { " | 9 | 多出来 |\n" } else { " | 7 |\n" };
        }
        s += "表格后面紧跟的一行，结尾是中文\n\n";
        s += &format!("```rust\n// 第 {r} 段代码，结尾是中文\n");
        for i in 0..400 {
            match i % 9 {
                0 => s += "\n",
                1 => s += &format!("\tlet 变量{i} = \"😀👨‍👩‍👧\";\t// 制表符\n"),
                2 => {
                    s += "    let long = \"";
                    phrase(30, false, &mut s);
                    s += "\";\n";
                }
                3 => s += "``` 不是收尾\n",
                _ => s += &format!("    call({i}, \"结尾是中文\");\n"),
            }
        }
        s += "```\n紧跟着的段落😀\n\n";
        for i in 0..60 {
            s += &format!("{}. 第{i}项：", i + 1);
            phrase(4 + i % 17, false, &mut s);
            s += "\n";
            if i % 3 == 0 {
                s += "   - 子项，带*斜体*\n     - 再深一层☑\n       续行，结尾是中文\n   - [x] 做了\n   - [ ] 没做\n";
            }
            if i % 7 == 2 {
                s += "\n   ```sh\n   echo 列表里的代码😀\n   ```\n\n";
            }
            if i % 10 == 9 {
                s += "\n   | 表 | 在列表里 |\n   |---|---|\n   | 甲 | 乙😀 |\n\n";
            }
            if i % 16 == 5 {
                s += "\n";
            }
        }
        s += "\n> 引用的第一行😀\n> 第二行，结尾是中文\n>\n> - 引用里的列表\n>   > 再套一层引用\n\n";
        s += "一个很长的段落：";
        phrase(700, false, &mut s);
        s += "\n同一段的下一行。\n\n标题\n===\n\n小标题\n---\n\n***\n\n";
        s += "| 臂 | 次 | 过 | 严格 | 超时 | 未做 | 请求 | 输入M | 输出k | 花费 |\n|---|---|---|---|---|---|---|---|---|---|\n";
        for i in 0..40 {
            s += &format!("| 第{i}臂 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 结尾是中文 |\n");
        }
        s += "\n- 松散的项\n\n- 另一项\n\n  项里的第二段\n\n* 换了记号\n+ 又换\n\n10. 从十起\n11. 十一\n\n";
    }
    s + "末尾一段，结尾是表情🎉\n\n\n"
}

/// 代码着色是后来加的，以前留的指纹、和别的排法对着比的，照不着色的算：语言名的末一个字母换成 `Z`，就不认得了（[`dull`]）；排好的行再换回来
/// （[`bright`]）。
const LANGS: [(&str, &str); 6] = [("rust", "rusZ"), ("python", "pythoZ"), ("py", "pZ"), ("js", "jZ"), ("diff", "difZ"), ("sh", "sZ")];

/// `src` 是原文，或者解转义以前的（换行写成 `\n`）。
pub(super) fn dull(src: &str) -> String {
    let mut s = src.to_string();
    for (l, z) in LANGS {
        for (fence, end) in [("```", "\n"), ("~~~", "\n"), ("```", "\\n")] {
            s = s.replace(&[fence, l, end].concat(), &[fence, z, end].concat());
        }
    }
    s
}

pub(super) fn bright(rows: &mut [Line]) {
    for r in rows {
        for (l, z) in LANGS {
            r.text = r.text.replace(&("code ".to_string() + z), &("code ".to_string() + l));
        }
    }
}

/// 改成只排视口那一截以前，整条排出来的每一行（照这三个宽度）的指纹。以后怎么排都得和它一样；代码着色是后来加的，只许改颜色。
#[test]
fn whole_layouts_are_what_they_were_before_windowing() {
    let draw = |src: &str, width: u16| {
        let (mut rows, colored) = (draw(&dull(src), width), draw(src, width));
        bright(&mut rows);
        assert!(rows.iter().map(|l| (&l.text, l.joined, l.lead)).eq(colored.iter().map(|l| (&l.text, l.joined, l.lead))));
        rows
    };
    let big = big_answer();
    assert!(big.len() > 200_000, "{}", big.len());
    for (width, want) in [(100u16, 0x907a_ee09_0b88_f5edu64), (37, 0xc0fb_df17_9e2e_7248), (9, 0x32d8_fce7_0d85_96bc)] {
        let mut h = print_of(draw(&big, width).iter(), PRINT_SEED);
        for src in SAMPLES {
            // 那时图片画成 `!` 和一个链接，现在这样写才是它。
            h = print_of(draw(&src.replace("![", "\\!["), width).iter(), h);
        }
        h = print_of(draw(&long_answer(40), width).iter(), h);
        assert_eq!(h, want, "宽 {width}：{h:#x}");
    }
}

/// 回答里的转义序列和控制字符一个都不进排好的行：正文、行内代码、链接地址、代码块和它的语言名、表格格子、标题。
#[test]
fn escapes_and_control_characters_in_an_answer_never_reach_a_row() {
    let src = "正文\x1b[31m红\u{9b}2J字\u{7f}，`代码\x1b]52;c;aGk=\x07里`，[](http://x\x1b[1my)，<http://a\x1b[0m>\n\n\
               ```sh\x1b]0;t\x07\n\techo \x1b[32m绿\u{85}\n```\n\n| 甲\x1b[1m | 乙 |\n|---|---|\n| `丙\x1b[7m` | 丁\u{9d}x\u{9c} |\n\n\
               # 标题\x1b[5m😀\n\n> 引用\u{90}q\x1b\\结尾是中文\n\n反着\u{202e}排，`代\u{2066}码`\n\n```\necho \u{202d}二\n```\n";
    for width in [80u16, 20, 7] {
        for l in draw(src, width) {
            assert!(!l.text.contains(|c: char| c.is_control() || "\u{202d}\u{202e}\u{2066}".contains(c)), "宽 {width}：{:?}", l.text);
        }
    }
    let shown = lines(src, 80).join("\n");
    for want in ["正文红字，代码里，", "echo 绿", "甲", "丙", "丁", "标题😀", "引用结尾是中文", "反着排，代码", "echo 二", "╭─ code sh "] {
        assert!(shown.contains(want), "{want:?} 不在：\n{shown}");
    }
    // 代码块里的制表符照旧展开到下一个 4 列
    assert!(shown.contains("    echo 绿"), "{shown}");
}
