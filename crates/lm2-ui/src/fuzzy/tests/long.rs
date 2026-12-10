//! 粘进一段很长、不带空格的字（帮手七十四，2026-11-28，审计第一批第 6 条）：照先后对不上的一段原来切开找，切法要试的是词长的
//! 平方，`Ctrl+R` 的历史列表、`/jump`、命令列表、模型列表、会话列表里粘一段几千字的中文，每帧每键几秒到几分钟。

use std::time::{Duration, Instant};

use super::super::{marks, rank, score};

/// 一个确定的伪随机数（不用依赖）。
fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

/// `n` 个约 100 个字的字段：中文、字母、数字、表情、组合字符混着。
fn fields(n: usize) -> Vec<String> {
    let parts = [
        "改",
        "好",
        "链接",
        "src/main.rs",
        "错误",
        "👍🏽",
        "e\u{301}",
        "deepseek",
        "v4.1",
        "日志",
        " ",
        "-",
    ];
    let mut seed = 0x2545_f491_4f6c_dd1d;
    (0..n)
        .map(|_| {
            let mut s = String::new();
            while s.chars().count() < 100 {
                s.push_str(parts[(next(&mut seed) % parts.len() as u64) as usize]);
            }
            s
        })
        .collect()
}

fn letters(n: usize) -> String {
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    (0..n)
        .map(|_| char::from(b'a' + (next(&mut seed) % 26) as u8))
        .collect()
}

/// 一次要在这么久以内做完（调试构建；原来同样的量要几秒到几分钟）。
const QUICK: Duration = Duration::from_secs(1);

#[test]
fn a_long_pasted_term_ranks_in_time() {
    let all = fields(50);
    let queries = [
        letters(4000),
        "测试中文没有空格的一整段".repeat(300),
        format!("开头👍🏽{}e\u{301}结尾", "字".repeat(3000)),
    ];
    for query in &queries {
        let t = Instant::now();
        let found = rank(query, all.iter().collect(), |s| vec![s.as_str()]);
        let took = t.elapsed();
        assert!(
            took < QUICK,
            "排一次要 {took:?}（{} 个字）",
            query.chars().count()
        );
        assert!(found.is_empty(), "照先后对不上的长段对不上");
        // 列表里每一行要标对上的字：同样不许慢。
        let t = Instant::now();
        for field in &all {
            assert!(marks(query, field).is_empty());
        }
        assert!(t.elapsed() < QUICK, "标字要 {:?}", t.elapsed());
        // 模型列表那样两个字段的、带空格分成几段的也一样。
        let t = Instant::now();
        let spaced = format!("deep {query} seek");
        assert_eq!(
            score(&spaced, ["deepseek-v4.1-flash", "DeepSeek V4.1 Flash"]),
            None
        );
        assert!(t.elapsed() < QUICK, "两个字段要 {:?}", t.elapsed());
    }
}

#[test]
fn a_long_term_written_in_order_still_matches() {
    // 历史里本来就有的一整段，粘进来照先后对得上：照旧找得到，排在前面。
    let long = format!("开头👍🏽{}e\u{301}结尾", "中文的一句话".repeat(200));
    let all = ["别的".to_string(), long.clone(), "也不是".to_string()];
    let t = Instant::now();
    let found = rank(&long, all.iter().collect(), |s| vec![s.as_str()]);
    assert!(t.elapsed() < QUICK, "{:?}", t.elapsed());
    assert_eq!(found, [&long]);
    // 表情、组合用的附加符号不算要找的字（`terms`）：字母、数字（汉字算）都标上。
    let wanted = long.chars().filter(|c| c.is_alphanumeric()).count();
    assert_eq!(marks(&long, &long).len(), wanted, "照先后对上的字都标上");
}

#[test]
fn split_matching_is_unchanged_up_to_the_limit() {
    // 64 个字以内照旧切开找：字段里两个字一截，打的时候倒着排（照先后对不上，只能切开）。
    let chunks: Vec<String> = (0..32)
        .map(|i| format!("{}{}", char::from(b'a' + (i % 26) as u8), i % 10))
        .collect();
    let field = chunks.join("-");
    let reversed: String = chunks.iter().rev().cloned().collect();
    assert_eq!(reversed.chars().count(), 64);
    assert!(
        score(&reversed, [field.as_str()]).is_some(),
        "64 个字切开对得上"
    );
    assert!(!marks(&reversed, &field).is_empty(), "切开对上的标出来");
    // `clinedeepseek` 这种照旧（2026-10-19 项目主人）。
    assert!(score("clinedeepseek", ["clinepass/deepseek-v4.1-flash"]).is_some());
}

/// 审计 LM-08 的两条（照它的例子改写）：历史 200 条，搜索字 250、500、1000 个字；切截的内层原来每条走 T(T−1)/2 步
/// （1000 个字一共 9990 万步），现在超过 64 个字的不切。数步数，不看毫秒。
#[test]
fn a_long_pasted_chinese_query_costs_at_most_linear_steps_per_item() {
    let seed = "今天下午把构建日志重新看了一遍，链接器报的错误是因为静态库的顺序不对，改完以后再跑一次测试";
    let fields: Vec<String> = (0..200)
        .map(|i| format!("第 {i} 条：帮我看看这个报错，{seed}"))
        .collect();
    let paragraph =
        "我们在发布之前需要确认所有平台的安装包都已经上传完成并且校验和一致否则用户下载以后会报错";
    for t in [250usize, 500, 1000] {
        let query: String = paragraph.chars().cycle().take(t).collect();
        super::super::PIECE_STEPS.with(|n| n.set(0));
        let _ = rank(&query, fields.iter().map(String::as_str).collect(), |s| {
            vec![*s]
        });
        let steps = super::super::PIECE_STEPS.with(std::cell::Cell::get);
        assert!(
            steps <= 200 * t as u64 * 64,
            "搜索字 {t} 个字：切截的内层走了 {steps} 步"
        );
    }
}
