//! 运行状态行那一行（帮手一百二十一，2026-12-01 项目主人：「流光没有覆盖到时间文字；时间文字没有随着前面的文字长度变换
//! 位置，而是一直留着最大字符串的宽度，导致时不时会留下大段空白」）：词、点、用时是同一道亮光扫过的一截，用时紧跟在点那三格
//! 后面隔一个空格，换了长短不一的词跟着走。

use std::time::{Duration, Instant};

use ratatui::style::Style;

use super::pulse_line;
use crate::config::{Config, Soon};
use crate::language::Language;
use crate::pulse::{Pulse, Tier, Words};

/// 词库：头 2 秒一个短词，2 到 4 秒一个长词，4 秒以后另一个短词；停多久都是定的，到了档立刻换、没到档不换。
fn words((short, long, again): (&str, &str, &str)) -> Words {
    let tier = |after, word: &str| Tier {
        after,
        words: vec![word.to_owned()],
    };
    Words {
        dwell_ms: [0, 0],
        quiet_ms: 0,
        idle_ms: [1_000_000_000, 1_000_000_000],
        tiers: vec![tier(0, short), tier(2, long), tier(4, again)],
    }
}

/// 中文的三个词：短的一个字、长的十个字（宽字算两格）。
pub(crate) const ZH: (&str, &str, &str) = ("想", "深思熟虑再三斟酌一下", "嗯");
/// 英文的三个词。
pub(crate) const EN: (&str, &str, &str) = ("Hm", "Considering it carefully", "Ok");

/// 出厂的配置换上 [`ZH`] 的词库。
pub(crate) fn zh_config() -> Config {
    let mut config = Config::builtin().expect("出厂的配置读得懂");
    config.pulse = Soon::new(&config.language, |_: &Language| Ok(words(ZH)));
    config
}

/// 出厂的配置换上 [`EN`] 的词库。
fn en_config() -> Config {
    let mut config = Config::builtin().expect("出厂的配置读得懂");
    config.pulse = Soon::new(&config.language, |_: &Language| Ok(words(EN)));
    config
}

/// 这一轮从 `t0` 起跑，`now` 时用了 `ran`：画出来的每一段（字、样子）。
fn line(
    t0: Instant,
    (ran, now): (u64, Instant),
    retry: Option<&str>,
    pulse: &mut Pulse,
    config: &Config,
) -> Vec<(String, Style)> {
    pulse_line((t0, Duration::from_secs(ran), now), 0, retry, pulse, config)
        .spans
        .into_iter()
        .map(|s| (s.content.into_owned(), s.style))
        .collect()
}

fn text(spans: &[(String, Style)]) -> String {
    spans.iter().map(|(t, _)| t.as_str()).collect()
}

#[test]
fn the_clock_sits_right_after_the_dots_and_follows_the_word_用时紧跟着词() {
    for (config, (short, long, again)) in [(zh_config(), ZH), (en_config(), EN)] {
        let t0 = Instant::now();
        let mut pulse = Pulse::new(7);
        let at = |ms| t0 + Duration::from_millis(ms);
        // 刚换上的词亮光从头扫：一个点，后面空两格凑满三格，隔一个空格是用时。
        let first = text(&line(t0, (1, at(1000)), None, &mut pulse, &config));
        assert_eq!(first, format!("{short}.   1s"), "短词后面不留大段空白");
        let longer = text(&line(t0, (3, at(3000)), None, &mut pulse, &config));
        assert_eq!(longer, format!("{long}.   3s"), "长词：用时跟着往右");
        let back = text(&line(t0, (75, at(75_000)), None, &mut pulse, &config));
        assert_eq!(back, format!("{again}.   1m 15s"), "又换短词：用时跟着往左");
        // 点轮到三个时用时不挪：点那一段一直占三格。
        let sweep = config.layout.shimmer.sweep_seconds;
        let late = 75_000 + (sweep * 1000.0 * 0.9) as u64;
        let three = text(&line(t0, (75, at(late)), None, &mut pulse, &config));
        assert_eq!(three, format!("{again}... 1m 15s"));
    }
}

#[test]
fn the_clock_is_swept_with_the_word_but_the_retry_is_not_用时也被流光扫() {
    let config = zh_config();
    let t0 = Instant::now();
    let mut pulse = Pulse::new(7);
    let sweep = config.layout.shimmer.sweep_seconds;
    let retry = "第 2 次重试 · 连不上 🙂";
    let (mut clock, mut tail, mut head) = (Vec::new(), Vec::new(), Vec::new());
    for step in 0..60 {
        let now = t0 + Duration::from_secs_f64(sweep * f64::from(step) / 60.0);
        let spans = line(t0, (1, now), Some(retry), &mut pulse, &config);
        assert!(text(&spans).starts_with("想"), "{spans:?}");
        assert!(text(&spans).ends_with(retry), "重试的那一句照旧接在后面");
        // 用时「1s」的两个字：词一格、点三格、空一格以后。
        let at = |i: usize| -> Style {
            let mut seen = 0;
            for (t, style) in &spans {
                let n = t.chars().count();
                if i < seen + n {
                    return *style;
                }
                seen += n;
            }
            panic!("没有第 {i} 个字：{spans:?}")
        };
        head.push(at(0));
        clock.push((at(5), at(6)));
        tail.push(spans.last().expect("有重试的一段").1);
    }
    let kinds = |v: &[Style]| {
        let mut v = v.to_vec();
        v.dedup();
        v.len()
    };
    let digits: Vec<Style> = clock.iter().map(|c| c.0).collect();
    let unit: Vec<Style> = clock.iter().map(|c| c.1).collect();
    assert!(kinds(&head) > 1, "词被扫");
    assert!(kinds(&digits) > 1, "用时的数字跟着流光变：{digits:?}");
    assert!(kinds(&unit) > 1, "用时的最后一个字也扫到：{unit:?}");
    assert_eq!(kinds(&tail), 1, "重试的那一句不扫");
    // 同一道亮光从词头一路扫到用时末尾：扫到用时比扫到词头晚。
    let lit = |v: &[Style]| v.iter().position(|s| *s != v[0]).expect("变过");
    assert!(lit(&unit) > lit(&head), "先扫词、后扫用时");
}
