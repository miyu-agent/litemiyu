//! 盘上那几样不刷盘（协调人 2026-12-01 要求 B）：断电留下空的、半截的文件，读的一方照头一行的代、最后的换行认出来当没有（下次用到
//! 再取），不会把半截的当成资料。另有顶层同一个编号写了两遍的：清单、认一家、认模型、列模型四处都只认第一段（协调人定的有意的
//! 不同，见 `oracle.rs`）。

use super::tests::{TRIMMED, seed, want};
use super::*;

fn q<'a>(provider: &'a str, model: &'a str) -> Query<'a> {
    Query {
        provider,
        model,
        ..Query::default()
    }
}

/// 备好的一份：DeepSeek 的资料落盘，另有一个第 3 层的答案。交回缓存和那两个查询答出来的。
fn ready(name: &str) -> (std::path::PathBuf, [Query<'static>; 2], [Option<Info>; 2]) {
    let asked = [
        q("deepseek", "deepseek-flash"),
        Query {
            base_url: Some("https://relay.example.invalid/v1"),
            ..q("newapi", "deepseek-v4.1-flash")
        },
    ];
    let cache = seed(name, TRIMMED, &want(&asked, &[]));
    let found = asked.map(|a| match status(&cache, &a) {
        Status::Known(info) => info,
        Status::Missing => panic!("备好了：{a:?}"),
    });
    assert!(found.iter().all(Option::is_some));
    (cache, asked, found)
}

/// 把 `file` 改成 `damage` 以后，那两个查询都是「本地没有」（不是错的资料）；改回去又答得出。
fn spoiled(file: &str, damage: &dyn Fn(&str) -> String) {
    let (cache, asked, found) = ready(&format!("spoiled-{}", file.len()));
    let path = dir(&cache).join(file);
    let whole = std::fs::read_to_string(&path).expect("有");
    std::fs::write(&path, damage(&whole)).expect("写得进");
    let hit_by = |a: &Query<'_>| status(&cache, a);
    let depends = |at: usize| match file {
        f if f == ANSWERS_FILE => at == 1,
        f if f.starts_with("catalog-p-") => at == 0,
        _ => true,
    };
    for (at, a) in asked.iter().enumerate() {
        if depends(at) {
            assert_eq!(hit_by(a), Status::Missing, "{file} 坏了：{a:?}");
        }
    }
    std::fs::write(&path, &whole).expect("写得进");
    for (a, f) in asked.iter().zip(&found) {
        assert_eq!(hit_by(a), Status::Known(f.clone()), "{file} 改回来：{a:?}");
    }
}

#[test]
fn an_empty_file_is_as_good_as_none() {
    for file in [
        META,
        PROVIDERS,
        ANSWERS_FILE,
        &local::block_file("deepseek"),
    ] {
        spoiled(file, &|_| String::new());
    }
}

#[test]
fn a_cut_first_line_is_as_good_as_none() {
    for file in [
        META,
        PROVIDERS,
        ANSWERS_FILE,
        &local::block_file("deepseek"),
    ] {
        spoiled(file, &|whole| {
            whole[..whole.find(' ').map_or(3, |at| at + 3)].to_owned()
        });
    }
}

#[test]
fn a_cut_last_line_is_as_good_as_none() {
    for file in [
        META,
        PROVIDERS,
        ANSWERS_FILE,
        &local::block_file("deepseek"),
    ] {
        spoiled(file, &|whole| {
            let mut cut = whole.trim_end_matches('\n').to_owned();
            // 去掉最后一行的后一半（一个字也照字的边界切）。
            let keep = cut.len() - (cut.len() - cut.rfind('\n').map_or(0, |at| at + 1)) / 2;
            let keep = (0..=keep)
                .rev()
                .find(|&at| cut.is_char_boundary(at))
                .unwrap_or(0);
            cut.truncate(keep);
            cut
        });
    }
}

/// 别的进程的另一代：文件头一行的代和 `meta` 的对不上的当没有。
#[test]
fn a_file_of_another_generation_is_as_good_as_none() {
    let (cache, asked, _) = ready("generation");
    let meta_path = dir(&cache);
    let mut meta = Meta::read(&meta_path).expect("有");
    meta.generation += 1;
    meta.write(&meta_path).expect("写得进");
    for a in &asked {
        assert_eq!(status(&cache, a), Status::Missing, "{a:?}");
    }
    assert!(vendors(&cache).is_none(), "清单也是另一代的");
}

/// 顶层同一个编号写了两遍：清单、认一家、认模型、列模型都只认第一段；第一段坏了的才认第二段（同旧的：坏了的一段不算）。
#[test]
fn a_provider_written_twice_counts_only_once() {
    let text = r#"{
        "p": {"name": "First", "api": "https://first.example/v1", "models": {"a-1": {"limit": {"context": 1}}}},
        "z": {"models": {}},
        "p": {"name": "Second", "api": "https://second.example/v1", "models": {"b-2": {"limit": {"context": 2}}}},
        "w": {"env": null, "models": {"c-3": {}}},
        "w": {"name": "Good", "models": {"c-3": {"limit": {"context": 3}}}}
    }"#;
    let asked = [
        q("p", "a-1"),
        q("nobody", "b-2"),
        q("relay", "x-1"),
        q("w", "c-3"),
    ];
    let mut asked_url = asked.to_vec();
    asked_url.push(Query {
        base_url: Some("https://second.example"),
        ..q("relay", "a-1")
    });
    let cache = seed("twice", text, &want(&asked_url, &["p", "w"]));
    let all = vendors(&cache).expect("有");
    let ids: Vec<(&str, Option<&str>, usize)> = all
        .iter()
        .map(|v| (v.id.as_str(), v.name.as_deref(), v.models))
        .collect();
    assert_eq!(
        ids,
        [
            ("p", Some("First"), 1),
            ("w", Some("Good"), 1),
            ("z", None, 0)
        ]
    );
    assert_eq!(
        recognize(&cache, "p", None, None)
            .and_then(|r| r.api)
            .as_deref(),
        Some("https://first.example/v1")
    );
    assert_eq!(
        recognize(&cache, "relay", Some("https://second.example"), None),
        None,
        "第二段的地址认不出"
    );
    assert_eq!(
        lookup(&cache, &q("p", "a-1")).and_then(|i| i.window),
        Some(1)
    );
    assert_eq!(
        lookup(&cache, &q("nobody", "b-2")),
        None,
        "第二段的模型不算"
    );
    assert_eq!(status(&cache, &q("nobody", "b-2")), Status::Known(None));
    assert_eq!(provider_models(&cache, &q("p", "")), ["a-1"]);
    assert_eq!(models_of(&cache, "p").len(), 1);
    assert_eq!(
        lookup(&cache, &q("w", "c-3")).and_then(|i| i.window),
        Some(3),
        "坏了的第一段不算"
    );
}
