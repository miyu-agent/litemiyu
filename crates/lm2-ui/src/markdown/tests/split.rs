//! 流式时只重排最后一块的差分测试（帮手四十）：每一份样本在每一个字的位置截断，照界面那样一帧帧往下排
//! （[`Stream`]），「记着的前一截接上后一截」和「整段排」排出来的行一字不差：引子、片段的字和样子、链接、折行、复制、
//! `<details>` 的编号。另照随机的段长（像模型一段段送）再走两遍。

use super::Stream;
use crate::config::Config;
use crate::markdown::{Kit, MdLine, render};

/// 专门挑的写法：后面的字会改前面排版的几种，和本项目自己的规矩（编号、折行、表格太宽、代码块的框）。
const TRICKY: &[&str] = &[
    // 代码块：没收尾到收尾，围栏里有空行；长围栏套短围栏；波浪线；收尾的围栏后面紧跟正文。
    "开头一段。\n\n```rust\nfn a() {}\n\nlet x = 1;\n```\n\n后面一段。\n\n````\n```\n里面\n```\n````\n\n~~~py\nprint(1)\n~~~\n紧跟着\n\n末尾",
    // 缩进代码块隔空行接着；段落后面的缩进行是懒接续。
    "段落\n\n    code1\n\n    code2\n\n后面\n    还是段落\n\n    又一块\n\n完",
    // 列表：紧的、隔空行变松的、有序的接着数、换记号另起一个、任务列表。
    "- a\n- b\n\n- c\n\n段落\n\n1. x\n2. y\n\n3. z\n\n* 换记号\n+ 又换\n\n3. 从三起\n\n10. 十\n\n1) 括号\n2) 二\n\n- [ ] 没做\n- [x] 做了\n\n尾巴",
    // 嵌套的列表、引用、懒接续、引用里的代码。
    "> 引一\n>\n> - 项\n>   > 更深\n\n> 引二\n懒接续\n\n段\n\n- 外\n  - 内\n    - 再内\n\n      内里的段\n\n结束\n\n> ```\n> 代码\n> ```\n\n收",
    // 表格：分隔行来了才成表；表格后面紧跟一行；太宽的表；格子里的 `<br>`。
    "a | b\n--- | ---\n1 | 2\n\n下一段\n\n| x |\n|---|\n| y |\n表格后面没空行\n\n| 很长很长的一列标题 | 另一列也很长很长很长 | 第三列 |\n|:---|---:|:---:|\n| 一<br>二 | 3 | 四五六七八九十一二三四五 |\n\n完",
    // setext 标题：下一行的 `===`、`---` 把上一段变成标题；空行隔开的 `---` 是分隔线。
    "标题\n=====\n\n段落\n---\n\n段落二\n\n---\n\n分隔线上面\n\n***\n\n___\n\n- - -\n\n尾",
    // 引用式链接、脚注的定义（后面才出现的定义改前面的链接）：整段排。
    "看 [a][1] 和 [b]。\n\n再一段。\n\n[1]: http://x.example\n[b]: http://y.example\n\n脚注[^n]。\n\n[^n]: 注\n",
    // HTML：`<details>`（编号接着数）、居中、没收尾的行内标签、`<svg>`、注释块、`<pre>`。
    "<details>\n<summary>标题</summary>\n\n里面 **粗**\n\n</details>\n\n段落\n\n<details open>\n\nx\n\n</details>\n\n<center>\n\n中间\n\n</center>\n\n结尾 <b>粗\n\n下一段</b>\n\n前\n\n<svg width=\"1\">\n<rect/>\n\n</svg>\n\n后\n\n<!-- 注释\n\n还是注释 -->\n\n段\n\n<pre>\n\nx\n\n</pre>\n\n末",
    // 硬换行：两个空格、反斜杠、`<br>`；行尾的空格；空白的空行。
    "一行  \n二行\\\n三行<br>四行\n\n下一段  \n\n后面\n   \n隔着空格的空行\n \n最后",
    // 公式和链接里的 `$`：整段排。
    "公式 \\[x^2\\] 和 \\(y\\)。\n\n下一段 $a$ [链接](u$)\n\n$$\nE=mc^2\n$$\n\n完",
    // 制表符、回车换行。
    "a\tb\r\n\r\n\t缩进的?\r\n\r\n段\t有\t制表\r\n\r\n```\n\tx\n```\n\n完",
    // 强调、行内代码跨段落（不成对）。
    "# 一级\n\n*强调\n\n没收尾*\n\n**粗** `代码\n\n跨段` 完\n\n## 二级 ##\n\n###### 六级\n\n正文",
    // 中日韩文里紧挨着标点的强调（MD-2）：放宽的加粗、删除线，跨行的，代码、公式、表格里的，没收尾的。
    "**遥测（telemetry）**是指😀\n\n这是**重点。**后面和~~（删）~~字，**(半角)**后\n\n**跨\n行（x）**是\n\n| 甲 | **（x）**是 |\n|---|---|\n| 1 | 2 |\n\n`**（x）**是` 和 $a**（b）**c$ 完\n\n**没收尾（x）",
    // 开头的空行、结尾的空行。
    "\n\n\n你好\n\n世界\n\n\n",
    // 图格字（去掉时连后面的零宽字一起去）、国旗的标签串、控制字符。
    "a\u{10EEEE}\u{0301}\nb\n\nc\u{1}d\n\n🏴\u{E0067}\u{E0062}\u{E007F} 旗\n\n末",
    // 列表后面紧跟代码块、代码块里像列表的行、标题后面紧跟列表。
    "- 项\n```\n- 不是项\n```\n\n# 标题\n- 一\n- 二\n\n段落\n```\n代码\n```\n完",
    // 裸地址、路径、图片、链接标题独占一行。
    "看 https://example.com/a_b 和 <https://example.com>。\n\n![图](a.png)\n\n[标题](https://example.com/x)\n\n`/etc/hosts` 和 /usr/bin\n\n完",
    // 上下标、实体、认不得的标签。
    "H<sub>2</sub>O 和 x<sup>2</sup>\n\n&amp; &lt; <foo>bar</foo>\n\n<div>\n块\n</div>\n\n段",
    // 代码块里的 `]:`、`\(`、`](`（S3，2026-11-28）：不是定义、`dollars.rs` 不换，照样切；行内代码里的 `]:` 也不是定义。
    "开头：\n\n```python\nfor line in lines[1:]:\n    pass\ndef f() -> dict[str, int]:\n    return {}\n```\n\n中间一段 $5 元😀\n\n```\n[a](b$c) \\(x\\) \\[y\\]\n```\n\n看 `a[1]:` 这里。\n\n末尾一段😀",
    // 缩进四格的 `` ``` ``：CommonMark 是缩进代码块，`dollars.rs` 当围栏开了；后面真的围栏它当收尾，里面的 `\(` 它照换。
    "    ```\n\n段落 \\(x\\) 😀\n\n```\n\\(y\\)\n```\n\n尾巴😀",
    // 没收尾的围栏代码块里切（S3）：块注释、三引号字符串跨行，代码块里的空行、末尾的空行，缩进的围栏，长围栏里的短围栏、
    // 比开头长的收尾，紧跟在段落后面的围栏，折行的长代码行，列表里的代码块（不切）。
    "前言：\n\n```rust\n/* 多行\n注释 */ let a = \"字符串😀\";\nfn main() {\n    // 中文注释\n\n    let b = 1;\n}\n```\n\n后面😀",
    "```python\ns = \"\"\"多行\n字符串 ' 里面\n\"\"\"\nx = 1\n\n\ny = 2\n\n\n",
    "  ```js\n  let x = 1;\n    let y;\n let z;\n  ```\n\n尾",
    "~~~~\n```\n里面\n~~~\n还是代码\n~~~~~\n\n完",
    "- 项\n\n  ```\n  代码\n  更多代码\n  ```\n\n段",
    "段落\n```\n代码1\n代码2\n```\n紧跟😀\n\n```diff\n+ 加的\n- 删的\n```",
    "```\n很长很长很长很长很长很长的一行代码😀😀\n下一行也很长很长很长很长很长\n``\n````\n\n完",
    // 代码块后面才来定义、脚注的定义：整段排。
    "```\nx = a[1]:\n```\n\n看 [a] 和[^1]。\n\n下一段。\n\n[a]: http://x.example\n\n[^1]: 注😀",
];

/// `bench/realuse.py` 的 `answer` 照种子 1～8 造的回答、三篇接起来的一份（`split_answers.md`）。
const ANSWERS: &str = include_str!("split_answers.md");

pub(super) fn kit(config: &Config) -> Kit<'_> {
    Kit {
        languages: config.languages(),
        scripts: config.scripts(),
        labels: &config.text().markdown,
        tab: config.layout.tab,
        addresses: false,
    }
}

/// 两份行一模一样：引子、片段（字和样子）、链接、折行、复制、`<details>`。
pub(super) fn same(a: &[MdLine], b: &[MdLine]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.lead == y.lead
                && x.folded.spans == y.folded.spans
                && x.folded.links == y.folded.links
                && x.folded.joined == y.folded.joined
                && x.copy == y.copy
                && x.details == y.details
        })
}

/// 照 `ends`（每一帧收到第几个字节）一帧帧往下排，每一帧比一次；交回比了几帧、最后记着的前一截多长。
fn stream(
    sample: &str,
    ends: &[usize],
    width: u16,
    flipped: &[usize],
    kit: &Kit,
) -> (usize, usize) {
    let mut s = Stream::default();
    let mut kept: Vec<MdLine> = Vec::new();
    for &end in ends {
        // 界面交的是去掉前后换行的字（`rows.rs` 的 `reply_parts`）。
        let text = sample[..end].trim_matches('\n');
        let step = s.next(text, 0, width, kit, flipped);
        if step.reset {
            kept.clear();
        }
        kept.extend(step.head);
        let got: Vec<MdLine> = kept.iter().cloned().chain(step.tail).collect();
        let want = render(text, width, kit, flipped);
        assert!(
            same(&got, &want),
            "截到第 {end} 个字节（宽 {width}）不一样：\n{:?}\n整段排：\n{:?}\n原文：{:?}",
            got,
            want,
            &sample[..end]
        );
    }
    (ends.len(), s.settled())
}

/// 每一个字的位置。
fn every(sample: &str) -> Vec<usize> {
    (1..=sample.len())
        .filter(|&i| sample.is_char_boundary(i))
        .collect()
}

/// 随机的段长（1～`most` 个字节，落在字的边界上）。
pub(super) fn chunked(sample: &str, seed: u64, most: u64) -> Vec<usize> {
    let mut x = seed;
    let mut at = 0;
    let mut out = Vec::new();
    while at < sample.len() {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        at = (at + 1 + usize::try_from((x >> 33) % most).unwrap_or(0)).min(sample.len());
        while !sample.is_char_boundary(at) {
            at += 1;
        }
        out.push(at);
    }
    out
}

pub(super) fn samples() -> Vec<&'static str> {
    let mut all: Vec<&str> = TRICKY.to_vec();
    all.extend(ANSWERS.split("\n%%%%%%%% 样本 %%%%%%%%\n"));
    all
}

#[test]
fn streaming_each_frame_draws_what_rendering_the_whole_text_draws() {
    let config = Config::builtin().expect("出厂的配置");
    let kit = kit(&config);
    let mut frames = 0;
    for sample in samples() {
        frames += stream(sample, &every(sample), 60, &[], &kit).0;
    }
    // 窄的：折行、表格放不下的排法。
    for sample in TRICKY {
        frames += stream(sample, &every(sample), 14, &[], &kit).0;
    }
    // 点过的 `<details>`（编号接着前一截数）。
    frames += stream(TRICKY[7], &every(TRICKY[7]), 60, &[0, 1], &kit).0;
    for (k, sample) in samples().into_iter().enumerate() {
        for seed in [1u64, 2] {
            let ends = chunked(sample, seed * 1000 + k as u64, 40);
            frames += stream(sample, &ends, 60, &[], &kit).0;
        }
    }
    println!("比了 {frames} 帧");
}

/// 真实样子的回答大半都切得开：守着这一步省下来的，不让判切口的规则悄悄变成总是整段排。
/// 套过 [`crate::markdown::NESTING`] 层的列表（审计 L-5）：一行里的 `- - - … x` 和每层一行的，流的时候和整段排一字不差。
#[test]
fn a_deep_list_streams_the_same_as_the_whole_text() {
    let config = Config::builtin().expect("出厂的配置");
    let kit = kit(&config);
    let nesting = crate::markdown::NESTING;
    let sample = format!(
        "开头一段。\n\n{}最深处😀\n\n中间一段。\n\n{}\n\n结尾🙂",
        "- ".repeat(nesting + 30),
        (0..nesting + 6)
            .map(|i| format!("{}- 第 {i} 层", "  ".repeat(i)))
            .collect::<Vec<_>>()
            .join("\n")
    );
    stream(&sample, &every(&sample), 200, &[], &kit);
    stream(&sample, &chunked(&sample, 7, 40), 60, &[], &kit);
}

#[test]
fn most_of_a_realistic_answer_settles_while_it_streams() {
    let config = Config::builtin().expect("出厂的配置");
    let kit = kit(&config);
    for sample in ANSWERS.split("\n%%%%%%%% 样本 %%%%%%%%\n") {
        let (_, settled) = stream(sample, &chunked(sample, 7, 12), 60, &[], &kit);
        let text = sample.trim_matches('\n');
        let last_block = text.rfind("\n\n").map_or(0, |i| i + 2);
        assert!(
            settled * 10 >= last_block * 6,
            "定下来的只有 {settled} 字节，最后一块从第 {last_block} 个字节起"
        );
    }
}

/// 有引用式链接的定义、`\[`：整段排，记着的前一截放掉（`reset`）。
#[test]
fn a_late_definition_makes_the_whole_text_render_again() {
    let config = Config::builtin().expect("出厂的配置");
    let kit = kit(&config);
    let mut s = Stream::default();
    let first = "看 [a]。\n\n第二段。\n\n第三";
    s.next(first, 0, 60, &kit, &[]);
    assert!(s.settled() > 0, "段落后面切得开");
    let later = format!("{first}段。\n\n[a]: http://x.example\n");
    let step = s.next(&later, 0, 60, &kit, &[]);
    assert!(step.reset, "定义来了整段排");
    assert_eq!(s.settled(), 0);
    assert!(same(&step.tail, &render(&later, 60, &kit, &[])));
}

/// 照界面那样一段段流（每段 `step` 个字节，落在字的边界上），交回每一帧交给 pulldown-cmark 的字节数加起来（记着的前一截后面的那一截）。
fn work(sample: &str, step: usize, kit: &Kit) -> usize {
    let mut s = Stream::default();
    let mut sum = 0;
    let mut end = 0;
    while end < sample.len() {
        end = (end + step).min(sample.len());
        while !sample.is_char_boundary(end) {
            end += 1;
        }
        let text = sample[..end].trim_matches('\n');
        sum += text.len() - s.settled();
        s.next(text, 0, 60, kit, &[]);
    }
    sum
}

/// S3 的红测试：开头一段 Python 代码里有 `lines[1:]:`、`-> dict[str, int]:`，后面是很长的正文。原来代码块里的 `]:` 也当
/// 定义，此后每帧整段重排，交给解析的字随长度平方涨；现在照样切，加起来和长度成正比（每段 16 个字节时不超过长度的 40 倍，
/// 正文一段两百来个字节，最后没定下来的那一段每帧重排）。
#[test]
fn code_with_bracket_colons_does_not_make_streaming_quadratic() {
    let config = Config::builtin().expect("出厂的配置");
    let kit = kit(&config);
    let code = "看这段：\n\n```python\nfor line in lines[1:]:\n    print(line)\ndef f() -> dict[str, int]:\n    return {}\n```\n\n";
    let body: String = (0..100)
        .map(|k| format!("第 {k} 段：把第二个静态库挪到用它的那个后面再链接，就不会丢符号，然后再跑一遍构建看看😀。\n\n"))
        .collect();
    let sample = format!("{code}{body}");
    let sum = work(&sample, 16, &kit);
    assert!(
        sum <= sample.len() * 40,
        "交给解析的一共 {sum} 字节，回答 {} 字节",
        sample.len()
    );
    // 和整段排一样（每一帧都比）。
    let part = (6000..)
        .find(|&i| sample.is_char_boundary(i))
        .unwrap_or(sample.len());
    let part = &sample[..part];
    stream(part, &chunked(part, 3, 40), 60, &[], &kit);
}

/// S3 的红测试（审计 f2 的那一条）：一大段还没收尾的代码块流着的时候，已经换了行的代码行定下来，不每帧整块重排。
#[test]
fn a_long_unclosed_code_block_settles_while_it_streams() {
    let config = Config::builtin().expect("出厂的配置");
    let kit = kit(&config);
    let text = format!(
        "下面是改好的整个文件：\n\n```rust\n{}",
        "let 名字 = \"值😀\"; /* 跨行的\n注释 */ // 注释\n".repeat(1000)
    );
    let mut s = Stream::default();
    let mut at = 0;
    while at < text.len() {
        at = (at + 300).min(text.len());
        while !text.is_char_boundary(at) {
            at += 1;
        }
        s.next(text[..at].trim_matches('\n'), 0, 80, &kit, &[]);
    }
    assert!(
        s.settled() * 2 > text.len(),
        "代码块流了 {} 字节，定下来的只有 {} 字节：每帧整块重排",
        text.len(),
        s.settled()
    );
    // 交给解析的字加起来和长度成正比；每一帧和整段排一样。
    let sum = work(&text, 16, &kit);
    assert!(
        sum <= text.len() * 40,
        "交给解析的一共 {sum} 字节，回答 {} 字节",
        text.len()
    );
    let part = (8000..)
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(text.len());
    let part = &text[..part];
    stream(part, &every(part), 80, &[], &kit);
    stream(part, &chunked(part, 5, 40), 14, &[], &kit);
}

/// 一帧：照记着的排 `text`（改写过 `rewrites` 次），和整段排比；交回这一帧扔没扔记着的前一截。
fn drive(s: &mut Stream, kept: &mut Vec<MdLine>, text: &str, rewrites: u64, kit: &Kit) -> bool {
    let step = s.next(text, rewrites, 60, kit, &[]);
    if step.reset {
        kept.clear();
    }
    kept.extend(step.head);
    let got: Vec<MdLine> = kept.iter().cloned().chain(step.tail).collect();
    assert!(
        same(&got, &render(text, 60, kit, &[])),
        "和整段排的不一样：{text:?}"
    );
    step.reset
}

/// 字不是接着往后长的（帮手一百一十六：不再每帧把前一截和字从头比一遍）：从头换了、中间变了、变短了、切口落在一个多字节
/// 字的中间、切口前面改了一个字，都扔掉记着的前一截、照新的字排对，之后接着流也对。改字的一方把改写数加一；变短了、切口
/// 附近变了的，没加一也认得出来。只往后长的一次都不扔。
#[test]
fn text_that_does_not_just_grow_is_laid_again() {
    let config = Config::builtin().expect("出厂的配置");
    let kit = kit(&config);
    let body: String = (0..12)
        .map(|k| format!("第 {k} 段，说一说做了什么😀。\n\n"))
        .collect();
    let text = format!("{body}最后🎉");
    let start = |kept: &mut Vec<MdLine>| {
        let mut s = Stream::default();
        for end in chunked(&text, 4, 30) {
            assert!(!drive(&mut s, kept, &text[..end], 0, &kit), "只往后长");
        }
        assert!(s.settled() * 2 > text.len(), "定下来了大半");
        s
    };
    let n = start(&mut Vec::new()).settled();
    assert_eq!(&text[n - 2..n], "\n\n", "切在空行后面");
    let before = text[..n - 2].chars().last().expect("切口前面有字");
    let cases: Vec<(&str, String, u64)> = vec![
        ("从头换了", text.replacen("第 0 段", "开头整个换了😀", 1), 1),
        (
            "中间变了",
            text.replacen("第 5 段，说一说", "第 5 段，讲一讲", 1),
            1,
        ),
        (
            "变短了，加了一",
            text[..text.find("第 3 段").expect("有")].into(),
            1,
        ),
        (
            "变短了，没加一",
            text[..text.find("第 3 段").expect("有")].into(),
            0,
        ),
        (
            "切口落在字中间",
            format!("{}😀{}", &text[..n - 2], &text[n..]),
            0,
        ),
        (
            "切口前面改了一个字",
            format!("{}！{}", &text[..n - 2 - before.len_utf8()], &text[n - 2..]),
            0,
        ),
    ];
    for (name, changed, rewrites) in cases {
        let mut kept = Vec::new();
        let mut s = start(&mut kept);
        assert!(
            drive(&mut s, &mut kept, &changed, rewrites, &kit),
            "{name}：没认出来"
        );
        // 接着往后长：照新的字接着切、接着排。
        for more in ["\n\n再接一段😀", "\n\n再接一段😀\n\n又一段🎉"] {
            let grown = format!("{changed}{more}");
            assert!(
                !drive(&mut s, &mut kept, &grown, rewrites, &kit),
                "{name}：接着长不扔"
            );
        }
    }
}
