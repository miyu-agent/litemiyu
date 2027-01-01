use super::*;
use crate::base::json;

fn cell(m: &str) -> String {
    let mut out = String::new();
    write(json::root(m).unwrap(), &mut out);
    out
}

fn tiers(cell: &str) -> Box<[Tier]> {
    let mut all = Default::default();
    settle(&mut all, cell);
    all
}

fn used(input: u64, output: u64, cache_read: u64, cache_write: u64) -> Usage {
    Usage { input, output, cache_read, cache_write, ..Usage::default() }
}

/// 2026-12-22 的零点，世界时，毫秒。
const TUESDAY: u64 = 1_797_897_600_000;

/// 花了多少，美元的；不知道的是 0。
fn cost(cell: &str, u: Usage) -> u64 {
    let c = charge(&tiers(cell), &u, TUESDAY);
    assert_eq!(c.unit, [0; 3]);
    c.n
}

/// 目录里一家一份的写法、整份里的写法，资料里的一格。
#[test]
fn both_ways_a_price_is_written_give_the_same_cell() {
    for (one, whole, want) in [
        (
            r#"{"text":{"input":{"price":0.15,"cache":{"read":0.003}},"output":{"price":0.6,"reasoning":0.6}}}"#,
            r#"{"input":0.15,"output":0.6,"reasoning":0.6,"cache_read":0.003}"#,
            "\t0 0 150000 600000 3000 ",
        ),
        // 写缓存照留多久分几种价的用头一种。几档不照先后写，没有写的一项照底价；那一格抄来的不算一档。按地区、批量的倍率、别的收费不算。
        (
            r#"{"text":{"output":{"overrides":[{"when":{"context":{"gt":200000}},"price":9},{"when":{"context":{"gt":32000}},"price":6}],"price":5},
                "input":{"price":1,"cache":{"read":0.1,"write":{"5m":1.25,"1h":2}},"overrides":[{"when":{"context":{"gt":32000}},"price":2,"cache":{"write":{"5m":2.5,"1h":4}}},{"when":{"region":{"equals":"us"}},"price":77}]}},
                "web_search":{"price":10},"multipliers":[{"when":{"region":{"equals":"us"}},"factor":{"text":1.1}},{"when":{"batch":{"equals":true}},"factor":{"text":0.5}}]}"#,
            r#"{"tiers":[{"output":9,"tier":{"type":"context","size":200000}},{"input":2,"output":6,"cache_write":2.5,"tier":{"type":"context","size":32000}}],
                "context_over_200k":{"input":2,"output":6},"input":1,"output":5,"cache_read":0.1,"cache_write":1.25}"#,
            "\t0 0 1000000 5000000 100000 1250000;32001 0 2000000 6000000 100000 2500000;200001 0 1000000 9000000 100000 1250000",
        ),
        // 只有一项的；最长的小数。
        (r#"{"text":{"output":{"price":0.6305495}}}"#, r#"{"output":0.6305495}"#, "\t0 0  630550  "),
        // 思考另外算价的，用量里分不出来：底价里的、一档里的都是。都是 0 的、没有价格的。
        (r#"{"text":{"input":{"price":1},"output":{"price":2,"reasoning":3}}}"#, r#"{"input":1,"output":2,"reasoning":3}"#, ""),
        (
            r#"{"text":{"input":{"price":1},"output":{"price":2,"reasoning":2,"overrides":[{"when":{"context":{"gt":9}},"price":4,"reasoning":5}]}}}"#,
            r#"{"input":1,"output":2,"reasoning":2,"tiers":[{"output":4,"reasoning":5,"tier":{"size":9}}]}"#,
            "",
        ),
        (r#"{"text":{"input":{"price":0,"cache":{"read":0}},"output":{"price":0}}}"#, r#"{"input":0,"output":0,"cache_read":0,"cache_write":0}"#, ""),
        (r#"{"text":{"input":{"price":"免费😀"}}}"#, r#"{"input":null,"output":-1,"cache_read":1e3}"#, ""),
        ("{}", "3", ""),
    ] {
        for c in [one, whole] {
            assert_eq!(cell(&format!(r#"{{"id":"模型😀","cost":{c},"别的":1}}"#)), want, "{c}");
        }
    }
    assert_eq!(cell("{}"), "");
}

/// DeepSeek 高峰收两倍的写法，和它写成的那一格：星期一到五，1～4 点、6～10 点。
const PEAK: &str = r#"{"cost":{"text":{"input":{"price":0.15,"cache":{"read":0.003}},"output":{"price":0.6,"reasoning":0.6}},"multipliers":[{"when":{"utc_days":{"in":["mon","tue","wed","thu","fri"]},
    "any":[{"all":[{"utc_hours":{"gte":"01:00"}},{"utc_hours":{"lt":"04:00"}}]},{"all":[{"utc_hours":{"gte":"06:00"}},{"utc_hours":{"lt":"10:00"}}]}],"not":{"holiday":{"equals":"CN"}}},"factor":2}]}}"#;

/// 供应商自己的列表里写的是一个 token 几美元。
#[test]
fn a_price_for_one_token_gives_the_same_cell() {
    for (pricing, want) in [
        (r#""prompt":"0.000002","completion":"0.00001","input_cache_read":"0.0000002","input_cache_write":"0.0000025""#, "0 0 2000000 10000000 200000 2500000"),
        // 没有写的不知道，不是不要钱；写成数字的也认。
        (r#""prompt":0.000002,"completion":0.00001,"request":"0","image":"0""#, "0 0 2000000 10000000  "),
        (r#""prompt":"0","completion":"0.00000000125""#, "0 0 0 1250  "),
        (r#""prompt":"0","completion":"0","input_cache_read":"0""#, "-"),
        // 思考照输出算的、没有别的条件的，和没有写一样。
        (r#""prompt":"0.000002","completion":"0.00001","internal_reasoning":"0.00001","overrides":[]"#, "0 0 2000000 10000000  "),
        (r#""prompt":"0.000002","completion":"0.00001","internal_reasoning":"0""#, "0 0 2000000 10000000  "),
        // 还有别的算法的、没有写全的、写坏的：不知道，不猜。
        (r#""prompt":"0.000002","completion":"0.00001","internal_reasoning":"0.00003""#, ""),
        (r#""prompt":"0.000002","completion":"0.00001","overrides":[{"min_prompt_tokens":200000,"prompt":"0.000004"}]"#, ""),
        (r#""prompt":"0.000002""#, ""),
        (r#""prompt":"-1","completion":"-1""#, ""),
        (r#""prompt":"免费😀","completion":"0.00001""#, ""),
        (r#""prompt":2e-6,"completion":1e-5"#, ""),
        (r#""prompt":"","completion":null"#, ""),
    ] {
        let mut out = String::new();
        quote(json::root(&["{\"pricing\":{", pricing, "}}"].concat()).unwrap(), &mut out);
        assert_eq!(out, want, "{pricing}");
    }
    // 两百万进（一半是从缓存里读的）、一百万出，一共 $12.20。
    assert_eq!(cost("0 0 2000000 10000000 200000 2500000", used(2_000_000, 1_000_000, 1_000_000, 0)), 12_200_000_000_000);
}

/// 一家服务报的标价：几点答的，输入、输出、命中，和它报的钱数，只报到美元的 8 位小数。高峰的和平常的都有。
#[test]
fn replies_cost_what_the_provider_says() {
    let prices = tiers(cell(PEAK).trim());
    for (at, input, output, read, list) in [
        (1_795_515_542, 800_254, 19_824, 256, 13_189_487),
        (1_795_518_537, 197_849, 1680, 512, 3_061_009),
        (1_795_518_994, 133_998, 8982, 512, 2_541_364),
        (1_795_519_686, 47_690, 8889, 20_992, 940_108),
        (1_795_525_432, 13_973, 6774, 512, 608_509),
        (1_795_513_172, 399_542, 15_131, 0, 13_801_980),
        (1_795_513_202, 399_171, 1838, 256, 12_188_164),
        (1_795_513_324, 399_542, 15_471, 399_360, 2_101_596),
        (1_795_513_411, 399_171, 1301, 398_848, 405_119),
        (1_795_595_397, 44, 43, 0, 6480),
    ] {
        assert_eq!((charge(&prices, &used(input, output, read, 0), at * 1000).n + 5000) / 10_000, list, "{at}");
    }
}

/// 只在有的时候算的倍率：右边的一头不算在内，周末不算；放假不放假不知道，照算。看别的条件的、这里写不下的不算。
#[test]
fn a_peak_price_is_used_only_in_its_hours() {
    const HOUR: u64 = 3_600_000;
    let prices = tiers(cell(PEAK).trim());
    let twice = |at: u64| match charge(&prices, &used(1000, 0, 0, 0), at).n {
        150_000_000 => false,
        300_000_000 => true,
        n => panic!("{n}"),
    };
    for (hour, yes) in [(1, true), (4, false), (6, true), (10, false), (24, false), (25, true)] {
        assert_eq!([twice(TUESDAY + hour * HOUR - 1), twice(TUESDAY + hour * HOUR)], [!yes && hour < 24, yes], "{hour}");
    }
    assert_eq!([3, 4, 5, 6].map(|day| twice(TUESDAY + (day * 24 + 7) * HOUR)), [true, false, false, true]);

    const WEEK: &str = r#""utc_days":{"in":["mon","tue","wed","thu","fri"]}"#;
    const SPAN: &str = r#""any":[{"all":[{"utc_hours":{"gte":"01:00"}},{"utc_hours":{"lt":"04:00"}}]}]"#;
    let of = |when: &str, factor: &str| cell(&format!(r#"{{"cost":{{"input":1,"tiers":[{{"input":3,"tier":{{"size":9}}}}],"multipliers":[{{"when":{{{when}}},"factor":{factor}}}]}}}}"#));
    // 每一档平常的价后面跟着它的高峰价：输入够得着的那一档先挑，再看时候。
    assert_eq!(of(SPAN, "1.5"), "\t0 0 1000000   ;0 2130706446 1500000   ;10 0 3000000   ;10 2130706446 4500000   ");
    assert_eq!(of(r#""utc_days":{"in":["sun"]}"#, "0.5"), "\t0 0 1000000   ;0 1090519039 500000   ;10 0 3000000   ;10 1090519039 1500000   ");
    let t = tiers(of(SPAN, "1.5").trim());
    for (input, at, want) in [(9, HOUR, 13_500_000), (9, 0, 9_000_000), (10, HOUR, 45_000_000), (10, 0, 30_000_000)] {
        assert_eq!(charge(&t, &used(input, 0, 0, 0), TUESDAY + at).n, want, "{input} {at}");
    }
    for (when, factor) in [
        (SPAN, r#"{"text":1.1}"#),
        (r#""region":{"equals":"us"}"#, "2"),
        (&*format!(r#"{SPAN},"service_tier":{{"equals":"fast"}}"#), "2"),
        (&*format!(r#"{SPAN},"not":{{"region":{{"equals":"us"}}}}"#), "2"),
        (&*SPAN.replace("01:00", "01:30"), "2"),
        (&*SPAN.replace("04:00", "99:00"), "2"),
        (&*SPAN.replace("gte", "gt"), "2"),
        (&*format!(r#"{WEEK},{}"#, SPAN.replace("01:00", "22:00")), "2"),
        (&*format!(r#"{WEEK},{}"#, SPAN.replace("01:00", "04:00")), "2"),
        (&*format!(r#"{SPAN},"utc_days":{{"in":["周一😀"]}}"#), "2"),
        ("", "2"),
        // 时段是空的，或者换了写法：不能变成工作日整天都算。
        (&*format!(r#"{WEEK},"any":[]"#), "2"),
        (&*format!(r#"{WEEK},"any":{{"utc_hours":{{"gte":"01:00","lt":"04:00"}}}}"#), "2"),
        (&*format!(r#"{WEEK},{}"#, SPAN.replace("all", "each")), "2"),
        // 星期几也一样：不能变成周末也算。
        (&*format!(r#"{SPAN},"utc_days":{{"not_in":["sat","sun"]}}"#), "2"),
        (&*format!(r#"{SPAN},"utc_days":{{"in":[]}}"#), "2"),
        (&*format!(r#"{SPAN},"utc_days":["mon"]"#), "2"),
        (&*format!(r#"{SPAN},"utc_days":{{"in":["mon"],"not_in":["mon"]}}"#), "2"),
        // 另外限定了地区的，写在哪一层都不算。
        (&*SPAN.replace("]}]", r#",{"region":{"equals":"us"}}]}]"#), "2"),
        (&*SPAN.replace(r#"{"utc_hours":{"lt"#, r#"{"region":{"equals":"us"},"utc_hours":{"lt"#), "2"),
        (&*SPAN.replace(r#""04:00"}"#, r#""04:00"},"region":{"equals":"us"}"#), "2"),
        (&*SPAN.replace("]}]", r#"],"region":{"equals":"us"}}]"#), "2"),
        (&*format!(r#"{SPAN},"not":{{"holiday":{{"equals":"CN"}},"region":{{"equals":"us"}}}}"#), "2"),
        // 一段好的，一段跨过半夜的。
        (&*SPAN.replace("]}]", r#"]},{"all":[{"utc_hours":{"gte":"22:00"}},{"utc_hours":{"lt":"04:00"}}]}]"#), "2"),
        // 同一头写了两遍，两个都要够得着的。
        (&*SPAN.replace("]}]", r#",{"utc_hours":{"gte":"03:00"}}]}]"#), "2"),
    ] {
        assert_eq!(of(when, factor), "\t0 0 1000000   ;10 0 3000000   ", "{when} {factor}");
    }
    // 跨过半夜的一段（22 点到 4 点），星期几也写了：不能变成整天都算。看它两头、半夜的前后一分钟。
    let t = tiers(of(&format!(r#"{WEEK},{}"#, SPAN.replace("01:00", "22:00")), "2").trim());
    for (hour, minute) in [(4, 0), (12, 0), (21, 59), (22, 0), (23, 59), (24, 0), (27, 59), (28, 0)] {
        assert_eq!(charge(&t, &used(1, 0, 0, 0), TUESDAY + hour * HOUR + minute * 60_000).n, 1_000_000, "{hour}:{minute}");
    }
}

#[test]
fn the_tier_is_picked_by_the_whole_input() {
    const CELL: &str = "0 0 1 10 2 3;32001 0 4 40 5 6;200001 0 7 70 8 9";
    for (u, want) in [
        (used(32_000, 1, 0, 0), 32_010),
        (used(32_001, 1, 0, 0), 128_044),
        // 命中的、写进缓存的也算在输入里，各照各的价。
        (used(32_001, 0, 32_000, 1), 160_006),
        (used(200_000, 0, 0, 0), 800_000),
        (used(200_001, 1, 200_000, 0), 1_600_077),
        // 只报了输出的；一样都没有报的。
        (used(0, 3, 0, 0), 30),
        (used(0, 0, 0, 0), 0),
    ] {
        assert_eq!(cost(CELL, u), want, "{} {}", u.input, u.cache_read);
    }
    // 用到的一项没有价，就不知道花了多少；没有用到的不要紧。
    for (cell, u, want) in [
        ("0 0 1 10  ", used(5, 5, 0, 0), 55),
        ("0 0 1 10  ", used(5, 5, 1, 0), 0),
        ("0 0 1 10  ", used(5, 5, 0, 1), 0),
        ("0 0  10  ", used(5, 5, 0, 0), 0),
        ("0 0  10  ", used(5, 5, 5, 0), 0),
        ("0 0 1   ", used(5, 0, 0, 0), 5),
        ("", used(5, 5, 0, 0), 0),
        // 写坏了的一格。
        ("乱写😀", used(5, 5, 0, 0), 0),
        (";;", used(5, 5, 0, 0), 0),
        ("0 0 99999999999 1", used(5, 5, 0, 0), 500_000_000_000),
    ] {
        assert_eq!(cost(cell, u), want, "{cell}");
    }
    // 报的缓存比输入还多。
    assert_eq!(cost(CELL, used(1, 0, 1000, 0)), cost(CELL, used(1000, 0, 1000, 0)));
}

/// 配置里写的：写了一项价格的整份照它，只写了倍率的照资料里的。
#[test]
fn a_price_written_by_hand_replaces_the_whole_one() {
    const CELL: &str = "0 0 150000 600000 3000 ;1001 0 300000 1200000 6000 ";
    let of = |items: &[(usize, &str)], cell: &str, u: Usage| {
        let mut own = Default::default();
        items.iter().for_each(|&(i, v)| assert_eq!(take(&mut own, i, v), Ok(()), "{i} {v}"));
        settle(&mut own, cell);
        let c = charge(&own, &u, TUESDAY);
        assert!(c.n == 0 || unit(&own) == c.unit, "报出去的币种就是算钱用的：{items:?}");
        (c.n, String::from_utf8_lossy(&c.unit).trim_matches('\0').to_owned())
    };
    let (some, more) = (used(1000, 100, 400, 0), used(2000, 100, 0, 0));
    let all: &[(&[(usize, &str)], Usage, (u64, &str))] = &[
        (&[], some, (151_200_000, "")),
        (&[(5, "1")], more, (720_000_000, "")),
        (&[(5, "0.5")], some, (75_600_000, "")),
        (&[(5, "0.5")], more, (360_000_000, "")),
        (&[(5, "0")], more, (0, "")),
        (&[(0, "2"), (1, "8.0"), (2, "0.2")], some, (2_080_000_000, "")),
        // 倍率写在前面、后面一样；目录里的几档不再用。
        (&[(0, "2"), (1, "8.0"), (5, "0.5")], more, (2_400_000_000, "")),
        (&[(5, "0.5"), (4, "CNY"), (1, "8.0"), (0, "2")], more, (2_400_000_000, "CNY")),
        // 没有写的一项不从目录里拿。
        (&[(0, "2"), (1, "8.0")], some, (0, "")),
        // 只写了币种的，价格一项都没有；写美元和没有写一样。
        (&[(4, "EUR")], some, (0, "")),
        (&[(4, "USD")], some, (151_200_000, "")),
        (&[(4, "CNY"), (4, "USD"), (0, "1"), (1, "0")], more, (2_000_000_000, "")),
        // 一百万 token 几万韩元的。
        (&[(0, "7000"), (1, "105000"), (2, "3.5"), (4, "KRW")], some, (14_701_400_000_000, "KRW")),
        (&[(0, "7"), (1, "105"), (2, "0.0035"), (4, "KRW"), (5, "1000")], some, (14_701_400_000_000, "KRW")),
    ];
    for &(items, u, want) in all {
        let (n, unit) = of(items, CELL, u);
        assert_eq!((n, unit.as_str()), want, "{items:?}");
    }
    for (i, v, why) in [(0, "-1", SAY_RATE), (1, "", SAY_RATE), (2, "1e3", SAY_RATE), (3, "1.", SAY_RATE), (3, "三😀", SAY_RATE), (4, "cny", SAY_UNIT), (4, "元", SAY_UNIT), (4, "CNYX", SAY_UNIT), (5, "1000.000001", SAY_TIMES), (5, "-1", SAY_TIMES)] {
        // 写错的一项不算，别的照用。
        let mut own = Default::default();
        assert_eq!((take(&mut own, 5, "0.5"), take(&mut own, i, v)), (Ok(()), Err(Why::Say(why))), "{i} {v}");
        settle(&mut own, CELL);
        assert_eq!(charge(&own, &some, TUESDAY).n, 75_600_000, "{i} {v}");
    }
}
