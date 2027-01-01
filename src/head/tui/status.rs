//! 输入框上方的流光进度字：`词... 用时`，一道亮光从左扫到右。词和状态无关，照这一轮跑了多久分档随机挑。
//! 属于 head 层。

use super::style::{BOLD, Role, Sty};
use super::{meter, opt, text, theme, tx, words};
use crate::base::opt::split;

#[derive(Default)]
pub struct Pulse {
    /// 这一轮从什么时候开始跑（单调钟毫秒）。
    start: u64,
    word: &'static str,
    /// 这个词什么时候换上的。
    since: u64,
    dwell: u64,
    idle: u64,
    /// 这一阵事件里最后一件的时刻；0 是没有。
    last_event: u64,
    rng: u64,
    text: String,
}

impl Pulse {
    /// `lo` 到 `hi` 里的一个数（`hi` 更小时就是 `lo`）。
    #[inline(never)]
    fn rand(&mut self, lo: u32, hi: u32) -> u64 {
        // xorshift
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        lo as u64 + self.rng % (hi.saturating_sub(lo) as u64 + 1)
    }

    /// 换一个词。配置变了也换：原来的词可能已经不在里面了。
    pub fn pick(&mut self, now: u64) {
        let secs = (now - self.start) / 1000;
        let since = |o: opt::Opt| secs >= o.get() as u64;
        let (pool, def) = if since(opt::LATEST_S) {
            (opt::PULSE_LATEST, tx::PULSE_LATEST.get())
        } else if since(opt::LATER_S) {
            (opt::PULSE_LATER, tx::PULSE_LATER.get())
        } else {
            (opt::PULSE_WORDS, tx::PULSE.get())
        };
        // 从和现在这个不一样的里面挑，每一个的机会一样（第 n 个有 1/n 的机会换下前面挑的）。只走一遍，所以一定停得下来：
        // 一个不一样的都没有，就还用现在这个；还没有回合开始过、随机数一直是 0，也一样。
        let (mut word, mut seen, mut rest) = (self.word, 0, pool.text(def));
        while !rest.is_empty() {
            let (w, more) = split(rest, '|').unwrap_or((rest, ""));
            rest = more;
            if w != self.word {
                if self.rand(0, seen) == 0 {
                    word = w;
                }
                seen += 1;
            }
        }
        self.word = word;
        self.since = now;
        self.dwell = self.rand(opt::DWELL_MIN_MS.get(), opt::DWELL_MAX_MS.get());
        self.idle = self.rand(opt::IDLE_MIN_MS.get(), opt::IDLE_MAX_MS.get());
        self.last_event = 0;
    }

    /// 这一轮从 `start` 开始跑（切回一个早就在跑的会话时比 `now` 早）。
    pub fn begin(&mut self, now: u64, start: u64) {
        *self = Pulse { start, rng: now | 1, ..Pulse::default() };
        self.pick(now);
    }

    pub fn start(&self) -> u64 {
        self.start
    }

    /// 新的一步、想完、工具结果、开始写回答。
    pub fn event(&mut self, now: u64) {
        self.last_event = now;
    }

    /// 这一行现在的样子（带转义序列），从第 `x` 列起，最多 `room` 列（放不下的字不画）。`note` 不空的接在后面，亮光不扫它。
    pub fn render(&mut self, now: u64, x: u16, room: u16, note: &str, out: &mut Vec<u8>) {
        let burst_over = self.last_event != 0 && now - self.last_event >= opt::QUIET_MS.get() as u64;
        if (burst_over && now - self.since >= self.dwell) || now - self.since >= self.idle {
            self.pick(now);
        }
        let sweep = opt::SWEEP_MS.get() as u64;
        let phase = (now - self.since) % sweep;
        let mut text = core::mem::take(&mut self.text);
        text.clear();
        text.push_str(self.word);
        let dots = opt::DOTS.get() as u64;
        let shown = 1 + phase * dots / sweep;
        for i in 0..dots {
            text.push(if i < shown { '.' } else { ' ' });
        }
        text.push(' ');
        meter::clock((now - self.start) / 1000, &mut text);
        out.clear();
        out.resize(x as usize, b' ');
        // 亮光的位置、离它多近都用千分之一个字作单位：近处提亮、远处压暗。
        let (band, dim, lift) = (opt::BAND.get() as i64 * 10, opt::PULSE_DIM.get() as i64 * 10, opt::LIFT.get() as i64 * 10);
        // 一个字一个字地画：词是配置里来的，表情后面跟着的变体选择符、零宽连接符不能和它拆开。
        let len = text::clusters(&text).count() as i64;
        let head = phase as i64 * (len * 1000 + 2 * band) / sweep as i64 - band;
        let accent = theme::accent();
        let mut used = 0;
        for (i, (c, w)) in text::clusters(&text).enumerate() {
            used += w as u16;
            if used > room {
                break;
            }
            let near = 1000 - ((i as i64 * 1000 - head).abs() * 1000 / band).min(1000);
            if let Some(c) = accent {
                let (scale, lift) = (dim + (1000 - dim) * near / 1000, lift * near / 1000);
                let mix = |k: u32| {
                    let v = (c >> k & 255) as i64 * scale;
                    (((v + (255_000 - v) * lift / 1000 + 500) / 1000) as u32) << k
                };
                out.extend_from_slice(b"\x1b[0;1");
                theme::put(38, mix(16) | mix(8) | mix(0), out);
                theme::under(out);
                out.push(b'm');
            } else {
                // 深浅算不出来：亮光照着的几个字加粗，别的用次要的颜色。
                theme::sgr(if near > 500 { Sty::of(Role::Accent).with(BOLD) } else { theme::DIM }, out);
            }
            out.extend_from_slice(c.as_bytes());
        }
        let left = (room as usize).saturating_sub(used as usize + text::width(words::sep()));
        if !note.is_empty() && left > 0 {
            theme::sgr(theme::DIM, out);
            out.extend_from_slice(words::sep().as_bytes());
            theme::sgr(Sty::of(Role::Warn), out);
            text.clear();
            text::truncate(note, left, &mut text);
            out.extend_from_slice(text.as_bytes());
        }
        self.text = text;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(bytes: &[u8]) -> String {
        let s = String::from_utf8(bytes.to_vec()).unwrap();
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\x1b' {
                it.by_ref().find(|c| *c == 'm');
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn dots_sweep_and_words_change_after_a_burst() {
        let mut p = Pulse::default();
        p.begin(1000, 1000);
        let first = p.word;
        let has = |pool: &str, word: &str| pool.split('|').any(|w| w == word);
        assert!(has(tx::PULSE.get(), first));
        let mut out = Vec::new();
        let at = |p: &mut Pulse, t, out: &mut Vec<u8>| {
            p.render(t, 2, 80, "", out);
            plain(out)
        };
        assert_eq!(at(&mut p, 1000, &mut out), format!("  {first}.   0s"));
        assert_eq!(at(&mut p, 2500, &mut out), format!("  {first}..  1s"));
        assert_eq!(at(&mut p, 3900, &mut out), format!("  {first}... 2s"));
        // 亮光正中的那个字比远处的亮
        p.render(1000 + 1500, 0, 80, "", &mut out);
        assert!(String::from_utf8_lossy(&out).contains("\x1b[0;1;38;2;"));
        // 一阵事件完了、又停够了才换词；不连着重复
        p.event(5000);
        assert_eq!(p.word, first);
        at(&mut p, 5000 + 1999, &mut out);
        assert_eq!(p.word, first);
        at(&mut p, 1000 + 20_000, &mut out);
        assert_ne!(p.word, first);
        // 一分半以后用最后一档
        let mut q = Pulse::default();
        q.begin(0, 0);
        at(&mut q, 100_000, &mut out);
        assert!(has(tx::PULSE_LATEST.get(), q.word), "{}", q.word);
    }

    #[test]
    fn what_is_being_retried_follows_the_moving_light() {
        let mut p = Pulse::default();
        p.begin(0, 0);
        let mut out = Vec::new();
        let note = "重试 3/8：HTTP 503: 忙不过来，请稍后再来😀";
        let w = text::width(p.word) as u16 + 6;
        let mut shown = |room: u16, note: &str| {
            p.render(0, 2, room, note, &mut out);
            (plain(&out), String::from_utf8_lossy(&out).into_owned())
        };
        let (plain_all, all) = shown(80, note);
        assert!(plain_all.ends_with(&format!(".   0s · {note}")), "{plain_all}");
        // 说明用提醒的颜色，亮光不扫它。
        assert!(all.ends_with(&format!("\x1b[0;38;2;130;139;184m · \x1b[0;38;2;224;175;104m{note}")), "{all:?}");
        // 放不下的截短，一共不超过给的宽度；只剩分隔的地方就不写。
        for room in 0..80 {
            let (s, _) = shown(room, note);
            assert!(text::width(&s) <= 2 + room as usize, "{room}：{s}");
            assert_eq!(s.contains(" · "), room > w + 3, "{room}：{s}");
        }
        assert!(shown(w + 3 + 9, note).0.ends_with(" · 重试 3/8…"));
        assert!(!shown(80, "").0.contains('·'));
    }

    /// 流光的每一项改了都看得见。
    #[test]
    fn every_setting_of_the_pulse_takes_effect() {
        let _back = opt::Back;
        let mut out = Vec::new();
        let mut p = Pulse::default();
        // 每个字的颜色
        let look = |p: &mut Pulse, t, out: &mut Vec<u8>| -> Vec<(i64, i64, i64)> {
            p.render(t, 0, 80, "", out);
            String::from_utf8_lossy(out).split("38;2;").skip(1).map(|s| {
                let mut n = s.split_once('m').unwrap().0.split(';').map(|n| n.parse().unwrap());
                (n.next().unwrap(), n.next().unwrap(), n.next().unwrap())
            }).collect()
        };
        // 一秒扫一遍，点五个；亮光至多照着一个字，别处压到全黑
        for (o, v) in [(opt::SWEEP_MS, 1000), (opt::DOTS, 5), (opt::BAND, 50), (opt::PULSE_DIM, 0), (opt::LIFT, 0)] {
            o.set(v);
        }
        p.begin(0, 0);
        // 亮光在正中时要正好照着一个字，不是照在两个字中间：连点和用时一共要有偶数个字，词用四个字的。
        p.word = "深度求索";
        let lit = look(&mut p, 500, &mut out);
        assert_eq!(plain(&out), format!("{}...   0s", p.word));
        assert!((1..=2).contains(&lit.iter().filter(|c| **c != (0, 0, 0)).count()), "{lit:?}");
        look(&mut p, 999, &mut out);
        assert_eq!(plain(&out), format!("{}..... 0s", p.word));
        look(&mut p, 1000, &mut out);
        assert_eq!(plain(&out), format!("{}.     1s", p.word));
        // 不压暗也不提亮：全是一个颜色；提到头，亮光正中的字接近白
        opt::PULSE_DIM.set(100);
        let flat = look(&mut p, 1500, &mut out);
        assert!(flat.iter().all(|c| *c == (0x7a, 0xa2, 0xf7)), "{flat:?}");
        opt::LIFT.set(100);
        opt::BAND.set(1000);
        assert!(look(&mut p, 1500, &mut out).iter().any(|c| c.0 > 240));
        // 底色是强调色
        opt::LIFT.set(0);
        for (c, want) in [("#010203", (1, 2, 3)), ("#000000", (0, 0, 0))] {
            opt::item("color.accent", c).unwrap();
            assert!(look(&mut p, 1500, &mut out).iter().all(|c| *c == want), "{c}");
        }
        // 它写成用终端自己的颜色时没有数可以算：亮光正中的那个字加粗，别的字是次要的颜色
        opt::BAND.set(50);
        opt::item("color.accent", "none").unwrap();
        look(&mut p, 1500, &mut out);
        let want: String = "深度求索...   1s".chars().enumerate().map(|(i, c)| format!("{}{c}", if i == 6 { "\x1b[0;1m" } else { "\x1b[0;38;2;130;139;184m" })).collect();
        assert!(String::from_utf8_lossy(&out).starts_with(&want), "{:?}", String::from_utf8_lossy(&out));
        // 停够半秒、这个词也显示了一秒：换词。最短写得比最长还大时照最短的
        for (o, v) in [(opt::QUIET_MS, 500), (opt::DWELL_MIN_MS, 1000), (opt::DWELL_MAX_MS, 1000), (opt::IDLE_MIN_MS, 5000), (opt::IDLE_MAX_MS, 1000)] {
            o.set(v);
        }
        let mut words = |p: &mut Pulse, t| {
            look(p, t, &mut out);
            p.word
        };
        p.begin(0, 0);
        let first = p.word;
        p.event(600);
        assert_eq!(words(&mut p, 1099), first);
        let second = words(&mut p, 1100);
        assert_ne!(second, first);
        // 没有事件：五秒换一次
        assert_eq!(words(&mut p, 6099), second);
        // 第 6 秒起用第二档，第 11 秒起用第三档
        opt::LATER_S.set(6);
        opt::LATEST_S.set(11);
        let third = words(&mut p, 6100);
        assert!(tx::PULSE_LATER.get().split('|').any(|w| w == third), "{third}");
        let last = words(&mut p, 11_100);
        assert!(tx::PULSE_LATEST.get().split('|').any(|w| w == last), "{last}");
    }

    /// 换词一定停得下来：还没有回合开始过（随机数的种子是 0）、只有一个词、几个词全一样；别的词的机会都差不多。
    #[test]
    fn picking_a_word_always_ends_and_every_word_gets_its_turn() {
        let _back = opt::Back;
        let mut p = Pulse::default();
        for _ in 0..3 {
            let was = p.word;
            p.pick(4_000_000);
            assert!(p.word != was && tx::PULSE_LATEST.get().split('|').any(|w| w == p.word), "{}", p.word);
        }
        // 这样的词表配置里写不进来，直接放进去试：换词不能靠读配置时查过。
        for pool in ["一个", "一个|一个|一个"] {
            let mut kept = String::new();
            opt::PULSE_WORDS.set(words::read(words::LINE, pool, &mut kept).unwrap());
            words::settle(kept, &[0; opt::COUNT]);
            let mut p = Pulse::default();
            p.pick(1);
            assert_eq!(p.word, "一个");
            p.pick(2);
            assert_eq!(p.word, "一个");
            p.begin(3, 3);
            p.pick(4);
            assert_eq!(p.word, "一个");
        }
        assert_eq!(opt::config(&[]), []);
        let (mut p, mut count) = (Pulse::default(), std::collections::BTreeMap::new());
        p.begin(1_234_567, 1_234_567);
        for _ in 0..7000 {
            let was = p.word;
            p.pick(1_234_567);
            assert_ne!(p.word, was);
            *count.entry(p.word).or_insert(0) += 1;
        }
        assert!(count.len() == 7 && count.values().all(|n| (850..1150).contains(n)), "{count:?}");
    }

    /// 三档的词各换各的；词里有表情、组合字时照它占的列数算，不从中间拆开。
    #[test]
    fn the_words_follow_the_config() {
        let _back = opt::Back;
        assert_eq!(opt::config(&[("pulse.words", "早一|早二"), ("pulse.words_later", "午一|午二"), ("pulse.words_latest", "❤\u{fe0f}晚|e\u{301}晚|👨\u{200d}👩\u{200d}👧晚")]), []);
        let (mut p, mut out) = (Pulse::default(), Vec::new());
        p.begin(0, 0);
        assert!(["早一", "早二"].contains(&p.word), "{}", p.word);
        p.render(50_000, 0, 80, "", &mut out);
        assert!(["午一", "午二"].contains(&p.word), "{}", p.word);
        let mut seen = std::collections::BTreeSet::new();
        for t in (100_000..4_000_000).step_by(45_000) {
            p.render(t, 0, 80, "", &mut out);
            seen.insert(p.word);
            // 只放得下词的那几列：整个词都在，后面的点一个也没有
            p.render(t, 0, text::width(p.word) as u16, "", &mut out);
            assert_eq!(plain(&out), p.word);
            p.render(t, 0, text::width(p.word) as u16 - 1, "", &mut out);
            assert_eq!(plain(&out), p.word.strip_suffix('晚').unwrap());
            assert!(!String::from_utf8_lossy(&out).contains("m\u{fe0f}") && !String::from_utf8_lossy(&out).contains("m\u{200d}"));
        }
        assert_eq!(seen.len(), 3);
        // 配置变了：正显示着的词当场换成新的
        assert_eq!(opt::config(&[("pulse.words_latest", "新一|新二")]), []);
        p.pick(4_000_000);
        assert!(["新一", "新二"].contains(&p.word), "{}", p.word);
        assert_eq!(opt::config(&[]), []);
        p.pick(4_000_000);
        assert!(tx::PULSE_LATEST.get().split('|').any(|w| w == p.word), "{}", p.word);
    }
}
