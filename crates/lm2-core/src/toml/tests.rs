//! TOML 读法的测试（从 `toml.rs` 挪出来，阶段 2 块五）。

use super::*;

#[test]
fn litemiyu_config() {
    let doc = parse(
        "# 注释\n[providers.deepseek]\nbase_url = \"https://127.0.0.2:9/v1\"\nkey = { env = \"LITEMIYU_BENCH_KEY\" }\n\n\
         [providers.deepseek.models.\"deepseek-flash\"]\n\n[models]\nchat = \"deepseek/deepseek-flash\"\n\n\
         [models.catalog]\nurl = 'http://127.0.0.1:9/api.json'\n",
    )
    .unwrap();
    assert_eq!(
        doc.str(&["providers", "deepseek", "base_url"]),
        Some("https://127.0.0.2:9/v1")
    );
    assert_eq!(
        doc.str(&["providers", "deepseek", "key", "env"]),
        Some("LITEMIYU_BENCH_KEY")
    );
    assert_eq!(
        doc.str(&["models", "chat"]),
        Some("deepseek/deepseek-flash")
    );
}

#[test]
fn values() {
    let doc = parse(
        "a = 1_000\nb = 0x10\nc = 1.5e3\nd = [1, \"x\", [true],\n  # c\n  { k = 'v' },\n]\ne = \"\"\"\nline\\\n   joined\"\"\"\nf = '''\nraw\\n'''\n\"g.h\" = false\n",
    )
    .unwrap();
    assert_eq!(doc.get(&["a"]), Some(&Value::Int(1000)));
    assert_eq!(doc.get(&["b"]), Some(&Value::Int(16)));
    assert_eq!(doc.get(&["c"]), Some(&Value::Float(1500.0)));
    assert_eq!(doc.str(&["e"]), Some("linejoined"));
    assert_eq!(doc.str(&["f"]), Some("raw\\n"));
    assert_eq!(doc.get(&["g.h"]), Some(&Value::Bool(false)));
    match doc.get(&["d"]) {
        Some(Value::Array(items)) => assert_eq!(items.len(), 4),
        other => panic!("{other:?}"),
    }
}

#[test]
fn errors() {
    assert_eq!(parse("a = 1\na = 2\n").unwrap_err().line, 2);
    assert!(parse("a = \"x\n").is_err());
    assert!(parse("[a\n").is_err());
    assert!(parse("a = 1979-05-27\n").is_err());
    // TOML 的十六进制不许带符号。
    assert!(parse("a = -0x10\n").is_err());
}

/// 报错指的行列同旧程序用的 `toml_edit`（D-9）：同一张表写两次指到后一次的表名，没收尾的字符串指到行尾，键后面多一个词指到它。
#[test]
fn errors_point_where_the_old_program_pointed() {
    let at = |text: &str| {
        let e = parse(text).unwrap_err();
        (e.line, e.column)
    };
    assert_eq!(
        at("# 模型😀\n[models]\nchat = \"a/b\"\n\n[models]\nchat = \"a/c\"\n"),
        (5, 2)
    );
    assert_eq!(at("[\"表\"]\n[\"表\"]\n"), (2, 2));
    assert_eq!(at("a = \"x\n"), (1, 7));
    assert_eq!(at("Bad Name = \"x\"\n"), (1, 5));
    // 数组表写几节都是对的。
    assert!(parse("[[a]]\nx = 1\n[[a]]\nx = 2\n").is_ok());
}

#[test]
fn array_of_tables() {
    let doc = parse("[[x]]\nn = 1\n[[x]]\nn = 2\n").unwrap();
    assert_eq!(doc.get(&["x", "0", "n"]), Some(&Value::Int(1)));
    assert_eq!(doc.get(&["x", "1", "n"]), Some(&Value::Int(2)));
}

/// 数组、行内表套得太深的坏文件（2026-11-28 帮手八十八）：照读不懂报，不把小栈的线程撑爆（读法一层递归一次）。64 层照读。
#[test]
fn nesting_too_deep_is_unreadable_not_a_stack_overflow() {
    let arrays = |n: usize| {
        format!(
            "# 坏了的配置🙂\n\"值\" = {}\"中\"{}\n",
            "[".repeat(n),
            "]".repeat(n)
        )
    };
    let tables = |n: usize| {
        format!(
            "# 坏了的配置🙂\n\"表\" = {}1{}\n",
            "{ \"甲\" = ".repeat(n),
            " }".repeat(n)
        )
    };
    assert!(parse(&arrays(64)).is_ok());
    assert!(parse(&tables(64)).is_ok());
    let deep = std::thread::Builder::new()
        .name("toml-deep".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            [
                arrays(65),
                tables(65),
                arrays(1000),
                tables(1000),
                arrays(100_000),
            ]
            .map(|text| parse(&text).map(drop).map_err(|e| (e.line, e.what)))
        })
        .expect("起得了线程")
        .join()
        .expect("没有撑爆栈");
    for got in deep {
        assert_eq!(got, Err((2, "数组、行内表套得太深")));
    }
}
