//! 对不上时找最接近的几行（[`closest`]），两行有多像，新的一段照原文的缩进对齐（[`reindent`]）。CT-3b 删了 `edit` 的 `find`，
//! 只测它们的那几条留着（`closest` 原来经 `find` 测）。

use super::*;

#[test]
fn a_miss_points_at_the_closest_lines() {
    let text = "fn main() {\n    let total = count(items);\n    println!(\"{total}\");\n}\n";
    let old = "    let totals = count(item);\n    println!(\"{totals}\");\n";
    let closest = closest(text, old).expect("有像的");
    assert_eq!((closest.from, closest.to), (2, 3));
    assert_eq!(
        closest.text,
        "2\t    let total = count(items);\n3\t    println!(\"{total}\");\n"
    );
    // 第一行是空的：从第一行不空的那一行比，往回算上空的那几行。
    let closest = super::closest(text, "\n    let totals = count(item);\n").expect("有像的");
    assert_eq!((closest.from, closest.to), (1, 2));
    // 没有像的：只说没找到。
    assert_eq!(super::closest(text, "zzzz qqqq"), None);
    assert_eq!(super::closest(text, "   \n  "), None, "全是空白的，没得比");
}

#[test]
fn how_alike_two_lines_are() {
    assert!((alike("abc", "abc") - 1.0).abs() < f64::EPSILON);
    assert!((alike("abcd", "abce") - 2.0 / 3.0).abs() < 1e-9);
    assert!(alike("ab", "") < f64::EPSILON);
    assert!(alike("a", "b") < f64::EPSILON);
}

#[test]
fn the_new_text_takes_the_files_indentation() {
    // 她每级两格、最外一层两格；原文每级四格、最外一层四格：几级照她的数，每级换成原文的写法。
    let matched = "if x {\n        go();\n    }";
    assert_eq!(
        reindent(
            "  if y {\n    stop();\n      deeper();\n  }",
            "  if x {\n    go();\n  }",
            matched,
            "    "
        ),
        "if y {\n        stop();\n            deeper();\n    }"
    );
    // 原文用制表符。
    assert_eq!(
        reindent(
            "a {\n  b();\n}",
            "a {\n  c();\n}",
            "a {\n\t\tc();\n\t}",
            "\t"
        ),
        "a {\n\t\tb();\n\t}"
    );
    // 空行照旧；看不出一级多宽的（只有一行）照原样接在原文那份后面。
    assert_eq!(
        reindent("a();\n\n  b();\n", "a();", "a();", "\t"),
        "a();\n\n\t  b();\n"
    );
    assert_eq!(
        reindent(" c();", "  a();", "a();", "\t"),
        "c();",
        "第一行去掉开头的空白"
    );
}
