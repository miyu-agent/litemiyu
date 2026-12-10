//! 一遍拼完的和原来一处一处 `replace_range` 换的逐字节一样（LM-39）：三种走法（都变短、都变长、两种都有）各碰到很多次，内容有中文、
//! 表情、组合字符，放在开头、中间、结尾。

use super::super::Place;
use super::splice;

/// 原来的写法：倒着一处一处换。
fn one_by_one(text: &str, places: &[Place]) -> String {
    let mut changed = text.to_owned();
    for place in places.iter().rev() {
        changed.replace_range(place.range.clone(), &place.new);
    }
    changed
}

/// 固定种子的伪随机数（xorshift）。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const PIECES: [&str; 9] = [
    "甲",
    "🙂",
    "ab",
    "\n",
    "users",
    "e\u{301}",
    "表情😀",
    " ",
    "\r\n",
];

fn place(range: std::ops::Range<usize>, new: &str) -> Place {
    Place {
        range,
        index: 1,
        new: new.to_owned(),
        indented: false,
    }
}

#[test]
fn splicing_in_one_pass_matches_replacing_one_by_one() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut ways = [0usize; 3];
    for round in 0..4000 {
        let mut text = String::new();
        for _ in 0..rng.below(60) {
            text.push_str(PIECES[rng.below(PIECES.len())]);
        }
        // 字的边界，挑几段不重叠的。
        let mut cuts: Vec<usize> = (0..=text.len())
            .filter(|&i| text.is_char_boundary(i))
            .collect();
        cuts.retain(|_| rng.below(3) == 0);
        // 多数组只换一两处（三种走法才都常碰到），少数组换很多处。
        if rng.below(4) != 0 {
            cuts.truncate(2 * (1 + rng.below(3)));
        }
        let mut places = Vec::new();
        for pair in cuts.as_chunks::<2>().0 {
            let mut new = String::new();
            for _ in 0..rng.below(4) {
                new.push_str(PIECES[rng.below(PIECES.len())]);
            }
            places.push(place(pair[0]..pair[1], &new));
        }
        let want = one_by_one(&text, &places);
        let deltas: Vec<isize> = places
            .iter()
            .map(|p| p.new.len() as isize - p.range.len() as isize)
            .collect();
        // 从前往后累计的差：一直不大于 0、一直不小于 0、两种都有（三种走法）。
        let sums: Vec<isize> = deltas
            .iter()
            .scan(0, |s, d| {
                *s += d;
                Some(*s)
            })
            .collect();
        let way = if sums.iter().all(|d| *d <= 0) {
            0
        } else if sums.iter().all(|d| *d >= 0) {
            1
        } else {
            2
        };
        ways[way] += 1;
        assert_eq!(
            splice(text.clone(), &places),
            want,
            "第 {round} 组：{text:?} {:?}",
            deltas
        );
    }
    assert!(ways.iter().all(|n| *n > 300), "三种走法都碰到了：{ways:?}");
}

#[test]
fn the_ends_and_empty_pieces_are_handled() {
    let text = "🙂中间的字😀";
    let end = text.len();
    for (places, want) in [
        (vec![place(0..4, "")], "中间的字😀"),
        (vec![place(end - 4..end, "尾巴🎉🎉")], "🙂中间的字尾巴🎉🎉"),
        (
            vec![place(0..4, "头"), place(end - 4..end, "")],
            "头中间的字",
        ),
        (vec![place(0..end, "")], ""),
        (vec![place(4..4, "插进来")], "🙂插进来中间的字😀"),
        (Vec::new(), text),
    ] {
        assert_eq!(splice(text.to_owned(), &places), want);
        assert_eq!(one_by_one(text, &places), want);
    }
}
