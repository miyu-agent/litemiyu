use super::dollars;

#[test]
fn brackets_and_parens_become_dollars() {
    assert_eq!(dollars("面积 \\( \\pi r^2 \\) 是"), "面积 $\\pi r^2$ 是");
    assert_eq!(dollars("\\[\nE = mc^2\n\\]"), "$$\nE = mc^2\n$$");
    assert_eq!(dollars("前面 \\[a+b\\] 后面"), "前面 $$a+b$$ 后面");
}

#[test]
fn code_escapes_and_unfinished_ones_are_left_alone() {
    let fenced = "```latex\n\\[x\\]\n```\n";
    assert_eq!(dollars(fenced), fenced, "代码块里的不动");
    let tilde = "~~~\n\\(x\\)\n~~~\n";
    assert_eq!(dollars(tilde), tilde, "波浪线围的代码块也不动");
    assert_eq!(
        dollars("写 `\\(x\\)` 这样"),
        "写 `\\(x\\)` 这样",
        "行内代码不动"
    );
    assert_eq!(dollars("还在流 \\[ a +"), "还在流 \\[ a +", "没收尾的不换");
    assert_eq!(dollars("\\\\(x\\\\)"), "\\\\(x\\\\)", "转义的反斜杠不算");
    assert_eq!(dollars("没有公式"), "没有公式");
    let after = "```\ncode\n```\n然后 \\(x\\)";
    assert_eq!(
        dollars(after),
        "```\ncode\n```\n然后 $x$",
        "代码块后面的照换"
    );
}

#[test]
fn dollars_in_a_link_address_are_escaped() {
    assert_eq!(
        dollars("[a-$1.html](/x/a-$1.html) 后面"),
        "[a-$1.html](/x/a-\\$1.html) 后面",
        "地址里的转义，链接文字不动"
    );
    assert_eq!(
        dollars("价格 $0.11 和 $0.25"),
        "价格 $0.11 和 $0.25",
        "没有链接的不动"
    );
    assert_eq!(dollars("`[a](/$x)`"), "`[a](/$x)`", "行内代码不动");
}

/// 原来的 `swap`（每个 `\(`、`\[` 都往后找收尾）。对照用。
fn old_swap(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '`' {
            let run = rest.chars().take_while(|x| *x == '`').count();
            let ticks = &rest[..run];
            let end = rest[run..].find(ticks).map(|i| run + i + run);
            let take = end.unwrap_or(run);
            out.push_str(&rest[..take]);
            rest = &rest[take..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("](") {
            let end = after
                .find(|c: char| c == ')' || c.is_whitespace())
                .unwrap_or(after.len());
            out.push_str("](");
            out.push_str(&after[..end].replace('$', "\\$"));
            rest = &after[end..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("\\\\") {
            out.push_str("\\\\");
            rest = after;
            continue;
        }
        let pair = [("\\[", "\\]", "$$"), ("\\(", "\\)", "$")]
            .into_iter()
            .find(|(open, _, _)| rest.starts_with(open));
        if let Some((open, close, dollar)) = pair
            && let Some(at) = rest[open.len()..].find(close)
        {
            let inner = &rest[open.len()..open.len() + at];
            let inner = if dollar == "$" { inner.trim() } else { inner };
            out.push_str(dollar);
            out.push_str(inner);
            out.push_str(dollar);
            rest = &rest[open.len() + at + close.len()..];
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[test]
fn unclosed_openers_are_searched_once_and_the_result_is_the_same() {
    let cases = [
        "a \\( b \\( c \\) d \\( e 😀",
        "\\[ 没收尾 \\( 也没 \\) 中文😀 \\[ x \\] 尾",
        "`\\(` \\(y\\) [链](u$) \\\\( \\( 末尾😀",
        "\\(\\(\\(\\)\\)",
        "\\[ \\[ \\] \\]\\( 😀",
    ];
    for case in cases {
        assert_eq!(super::swap(case), old_swap(case), "{case}");
    }
    // 红测试：上千个不收尾的 `\(`。原来每个都往后找到末尾（调试版几秒），现在只找一次。
    let many = format!("公式 {}后面😀", "\\(x ".repeat(60_000));
    let started = std::time::Instant::now();
    let swapped = super::swap(&many);
    assert!(
        started.elapsed() < std::time::Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(swapped, many, "没收尾的照字写");
}
