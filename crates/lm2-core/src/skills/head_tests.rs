//! 技能的开头：从 litemiyu `02f0b081` 的 `lm-kernel/src/policy/skill/tests.rs` 搬来，断言照旧（旧程序照收时另记的警告没有搬，
//! 查警告的那几句去掉了，读出来的字照旧比）。

use std::collections::BTreeMap;

use super::*;

fn skill(front: &str) -> String {
    format!("---\n{front}---\n\n# 正文\n")
}

#[test]
fn the_public_format_reads() {
    let text = skill(
        "name: pdf-processing\ndescription: Extract PDF text, fill forms. Use when handling PDFs.\nlicense: Apache-2.0\nmetadata:\n  author: example-org\n  version: \"1.0\"\n  display_name: PDF 处理\n  summary: 读 PDF、填表\n",
    );
    assert_eq!(
        read("pdf-processing", &text),
        Ok(Head {
            name: "pdf-processing".to_string(),
            description: "Extract PDF text, fill forms. Use when handling PDFs.".to_string(),
            display_name: BTreeMap::from([("en".to_string(), "PDF 处理".to_string())]),
            summary: BTreeMap::from([("en".to_string(), "读 PDF、填表".to_string())]),
            model_invocable: true,
            user_invocable: true,
        })
    );
}

#[test]
fn quoted_and_folded_descriptions_read_too() {
    let quoted = skill("name: a\ndescription: \"Say: hi, \\\"you\\\"\"\n");
    assert_eq!(
        read("a", &quoted).map(|head| head.description),
        Ok("Say: hi, \"you\"".to_string())
    );
    let folded = skill("name: a\ndescription: >\n  First line\n  goes on.\n");
    assert_eq!(
        read("a", &folded).map(|head| head.description),
        Ok("First line goes on.".to_string())
    );
    let literal = skill("name: a\ndescription: |\n  First line.\n  Second\tline.\n");
    assert_eq!(
        read("a", &literal).map(|head| head.description),
        Ok("First line. Second line.".to_string()),
        "并成一行"
    );
    let crlf = "\u{feff}---\r\nname: a\r\ndescription: Hi.\r\n---\r\nbody\r\n";
    assert_eq!(read("a", crlf).map(|head| head.name), Ok("a".to_string()));
}

#[test]
fn long_descriptions_are_cut_to_the_format_limit() {
    let long = "字".repeat(DESCRIPTION_CHARS + 10);
    let head = read("a", &skill(&format!("name: a\ndescription: {long}\n"))).expect("读得出");
    assert_eq!(head.description.chars().count(), DESCRIPTION_CHARS);
    assert_eq!(
        (head.display_name, head.summary),
        (BTreeMap::new(), BTreeMap::new())
    );
}

#[test]
fn wrong_ones_say_what_is_wrong() {
    let cases = [
        ("a", "# 没有开头\n".to_string(), Problem::NoFrontmatter),
        ("a", "---\nname: a\n".to_string(), Problem::NoFrontmatter),
        ("A B", skill("description: Hi.\n"), Problem::NoName),
        (
            "A B",
            skill("name: [a]\ndescription: Hi.\n"),
            Problem::NoName,
        ),
        (
            "PDF",
            skill("name: PDF\ndescription: Hi.\n"),
            Problem::BadName("PDF".to_string()),
        ),
        (
            "-a",
            skill("name: -a\ndescription: Hi.\n"),
            Problem::BadName("-a".to_string()),
        ),
        (
            "a--b",
            skill("name: a--b\ndescription: Hi.\n"),
            Problem::BadName("a--b".to_string()),
        ),
        ("a", skill("name: a\n"), Problem::NoDescription),
        (
            "a",
            skill("name: a\ndescription: \"  \"\n"),
            Problem::NoDescription,
        ),
    ];
    for (dir, text, wanted) in cases {
        assert_eq!(read(dir, &text), Err(wanted), "{text}");
    }
    assert!(matches!(
        read("a", &skill("name: a\ndescription: [unclosed\n")),
        Err(Problem::Yaml(_))
    ));
    let long = "a".repeat(65);
    assert_eq!(
        read(&long, &skill(&format!("name: {long}\ndescription: Hi.\n"))),
        Err(Problem::BadName(long.clone()))
    );
}

#[test]
fn names_for_people_come_in_each_language() {
    let text = skill(
        "name: a\ndescription: A.\nmetadata:\n  display_name: Write a skill\n  display_name_zh: 写技能\n  display_name_ja: \"\"\n  summary_zh: 照包的样子写\n",
    );
    let head = read("a", &text).expect("读得成");
    assert_eq!(
        head.display_name,
        BTreeMap::from([
            ("en".to_string(), "Write a skill".to_string()),
            ("zh".to_string(), "写技能".to_string())
        ])
    );
    assert_eq!(
        head.summary,
        BTreeMap::from([("zh".to_string(), "照包的样子写".to_string())])
    );
}

#[test]
fn small_slips_are_kept() {
    let mismatched = read("pdf-main", &skill("name: pdf\ndescription: Hi.\n")).expect("照收");
    assert_eq!(mismatched.name, "pdf", "照写的名字用");
    for front in [
        "description: Hi.\n",
        "name: PDF\ndescription: Hi.\n",
        "name: [a]\ndescription: Hi.\n",
    ] {
        let head = read("a", &skill(front)).expect("照收");
        assert_eq!(head.name, "a", "照文件夹的名字用：{front}");
    }
    let colon = read(
        "a",
        &skill("name: a\ndescription: Use this skill when: the user says \"PDF\" or a\\b\nlicense: MIT\n"),
    )
    .expect("宽松重读读得成");
    assert_eq!(
        colon.description, "Use this skill when: the user says \"PDF\" or a\\b",
        "整句原样"
    );
    let mixed = read(
        "a",
        &skill("name: a\ndescription: \"Say: hi\"\nlicense: MIT: or Apache\n"),
    )
    .expect("宽松重读读得成");
    assert_eq!(mixed.description, "Say: hi");
    // 往里缩的下一行接着写的、值里带冒号的：宽松重读只改顶格的那一行，接着写的那一行照样读不懂（同发行版：不收）。
    assert!(matches!(
        read(
            "a",
            &skill("name: a\ndescription: Use when: things\n  happen\n")
        ),
        Err(Problem::Yaml(_))
    ));
}

#[test]
fn who_may_invoke_a_skill_reads_from_two_flags() {
    let head =
        |front: &str| read("a", &skill(&format!("name: a\ndescription: A.\n{front}"))).unwrap();
    let plain = head("");
    assert!(plain.model_invocable && plain.user_invocable);
    let manual = head("disable-model-invocation: true\n");
    assert!(!manual.model_invocable && manual.user_invocable);
    let background = head("user-invocable: false\n");
    assert!(background.model_invocable && !background.user_invocable);
    let odd = head("disable-model-invocation: \"yes\"\nuser-invocable: 0\n");
    assert!(
        odd.model_invocable && odd.user_invocable,
        "不是是非的照默认"
    );
}

#[test]
fn front_matter_it_does_not_understand_names_the_line() {
    let read = read("a", &skill("name: a\ndescription: &anchor Hi.\n"));
    let Err(Problem::Yaml(why)) = read else {
        panic!("该读不了：{read:?}");
    };
    assert!(why.starts_with("line 3: "), "{why}");
}

/// 读法的几样写法（旧程序和 yaml-rust2 对照的样本里挑的）：表、列表、引号、`|`、`>`、注释。
#[test]
fn the_small_yaml_reads_what_skills_use() {
    let doc = front::parse(
        "name: a # 注释\nlist:\n  - one\n  - 'two'\nflow: [x, \"y\"]\nkeep: |+\n  a\n\nfold: >-\n  b\n  c\nnum: 1.5\nnone: ~\n",
    )
    .expect("读得成");
    assert_eq!(doc.get("name"), Some(&Value::Text("a".into())));
    assert_eq!(
        doc.get("list"),
        Some(&Value::List(vec![
            Value::Text("one".into()),
            Value::Text("two".into())
        ]))
    );
    assert_eq!(
        doc.get("flow"),
        Some(&Value::List(vec![
            Value::Text("x".into()),
            Value::Text("y".into())
        ]))
    );
    assert_eq!(doc.get("keep"), Some(&Value::Text("a\n\n".into())));
    assert_eq!(doc.get("fold"), Some(&Value::Text("b c".into())));
    assert_eq!(doc.get("num"), Some(&Value::Number));
    assert_eq!(doc.get("none"), Some(&Value::Null));
    for bad in ["a: {b: c}\n", "a: *x\n", "a:\n\t- b\n", "a: 1\na: 2\n"] {
        assert!(front::parse(bad).is_err(), "{bad}");
    }
}
