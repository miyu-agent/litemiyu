//! 对拍（2026-11-28 帮手六十六）：新的读法（手上拷一截读、一次看 8 个字节找停下来的字节）和改以前原样留着的读法
//! （[`super::oracle::Old`]）读同一批随机的 JSON，每一步交回的东西（记号、文字、位置、错的种类和位置）都要一样，读法放掉以后
//! 底下剩下的字节也要一样（不多吃、不少吃）。出了错（不合法、读到头、底下报错）的只比错本身：出错以后读到第几个字节、底下吃掉了
//! 多少，原来就随底下一块交多少字节而变，不是读法对外的样子。
//!
//! 随机的 JSON 里有各种转义（连代理对、落单的代理、写错的 `\u`）、多字节的字（中文、表情、组合字符，在开头、中间、结尾）、
//! 坏的 UTF-8、没转义的控制字符、超长的数、写错的数和字面量、随机的空白；一半的样本再随机截断、插一个字节、删一个字节，
//! 或者后面接上别的东西（一行一个 JSON 的下一行、垃圾）。底下的读法有四种：一整块内存、每次 1 个字节（带和不带被信号
//! 打断）、每次随机交几个到上万个字节的一块（比读法一截的大小大，也比它小）。怎么读也是随机的：逐个记号读、偷看、跳过、
//! 按类型读、交给回调读对象和数组（回调里再随机地读，读少了、读多了都有）。

use std::io::{BufRead, Read};

use super::OneByte;
use super::oracle::Old;
use crate::{Error, Reader, Token};

mod samples;

use samples::{Chunky, Rng, sample, value};

/// 两种读法共同的样子，好让同一个随机的读法照样读两边。
trait Api: Sized {
    fn next(&mut self) -> Result<Option<Token>, Error>;
    fn peek(&mut self) -> Result<Option<Token>, Error>;
    fn text(&self) -> &str;
    fn offset(&self) -> u64;
    fn skip(&mut self) -> Result<(), Error>;
    fn object(
        &mut self,
        each: &mut dyn FnMut(&str, &mut Self) -> Result<(), Error>,
    ) -> Result<(), Error>;
    fn array(&mut self, each: &mut dyn FnMut(&mut Self) -> Result<(), Error>) -> Result<(), Error>;
    fn string_into(&mut self, out: &mut String) -> Result<(), Error>;
    fn u64(&mut self) -> Result<u64, Error>;
    fn i64(&mut self) -> Result<i64, Error>;
    fn f64(&mut self) -> Result<f64, Error>;
    fn bool(&mut self) -> Result<bool, Error>;
    fn null(&mut self) -> Result<bool, Error>;
    fn finish(&mut self) -> Result<(), Error>;
}

macro_rules! api {
    ($t:ident) => {
        impl<'a> Api for $t<'a> {
            fn next(&mut self) -> Result<Option<Token>, Error> {
                $t::next(self)
            }
            fn peek(&mut self) -> Result<Option<Token>, Error> {
                $t::peek(self)
            }
            fn text(&self) -> &str {
                $t::text(self)
            }
            fn offset(&self) -> u64 {
                $t::offset(self)
            }
            fn skip(&mut self) -> Result<(), Error> {
                $t::skip(self)
            }
            fn object(
                &mut self,
                each: &mut dyn FnMut(&str, &mut Self) -> Result<(), Error>,
            ) -> Result<(), Error> {
                $t::object(self, each)
            }
            fn array(
                &mut self,
                each: &mut dyn FnMut(&mut Self) -> Result<(), Error>,
            ) -> Result<(), Error> {
                $t::array(self, each)
            }
            fn string_into(&mut self, out: &mut String) -> Result<(), Error> {
                $t::string_into(self, out)
            }
            fn u64(&mut self) -> Result<u64, Error> {
                $t::u64(self)
            }
            fn i64(&mut self) -> Result<i64, Error> {
                $t::i64(self)
            }
            fn f64(&mut self) -> Result<f64, Error> {
                $t::f64(self)
            }
            fn bool(&mut self) -> Result<bool, Error> {
                $t::bool(self)
            }
            fn null(&mut self) -> Result<bool, Error> {
                $t::null(self)
            }
            fn finish(&mut self) -> Result<(), Error> {
                $t::finish(self)
            }
        }
    };
}
api!(Reader);
api!(Old);

/// 交回的东西写成一行字（错照种类、位置、说明；f64 照位）。
fn shown<T: std::fmt::Debug>(r: &Result<T, Error>) -> String {
    match r {
        Ok(v) => format!("ok {v:?}"),
        Err(Error::Io(e)) => format!("io {e}"),
        Err(Error::Syntax { at, what }) => format!("syntax {at} {what}"),
        Err(Error::Type { at, wanted }) => format!("type {at} {wanted}"),
        Err(Error::Eof) => "eof".to_owned(),
    }
}

/// 随机地读 `steps` 步，每一步交回的、读完以后的文字和位置都记进 `log`；出了错就停（交回 `false`）。
fn drive<R: Api>(r: &mut R, rng: &mut Rng, log: &mut Vec<String>, steps: u32, depth: u32) -> bool {
    for _ in 0..steps {
        let op = rng.below(if depth > 3 { 12 } else { 14 });
        let line = match op {
            0..=3 => shown(&r.next()),
            4 => shown(&r.peek()),
            5 => shown(&r.skip()),
            6 => shown(&r.u64()),
            7 => shown(&r.i64()),
            8 => shown(&r.f64().map(f64::to_bits)),
            9 => shown(&r.bool()),
            10 => shown(&r.null()),
            11 => {
                let mut s = if rng.below(2) == 0 {
                    String::new()
                } else {
                    "前".to_owned()
                };
                let got = r.string_into(&mut s);
                format!("{} {s:?}", shown(&got))
            }
            12 => {
                let mut inner = Rng(rng.next() | 1);
                let mut sub = Vec::new();
                let got = r.object(&mut |k, r| {
                    sub.push(format!("key {k:?}"));
                    let n = inner.below(4) as u32;
                    if drive(r, &mut inner, &mut sub, n.max(1), depth + 1) {
                        Ok(())
                    } else {
                        Err(STOP)
                    }
                });
                format!("{} {sub:?}", shown(&got))
            }
            _ => {
                let mut inner = Rng(rng.next() | 1);
                let mut sub = Vec::new();
                let got = r.array(&mut |r| {
                    let n = inner.below(4) as u32;
                    if drive(r, &mut inner, &mut sub, n.max(1), depth + 1) {
                        Ok(())
                    } else {
                        Err(STOP)
                    }
                });
                format!("{} {sub:?}", shown(&got))
            }
        };
        // 出了错（不是种类不对）的就停：出错以后读到第几个字节、底下吃掉了多少，原来就随底下一块交多少字节而变（同一份
        // 原文，整块读和每次 1 字节读停在不同的地方），不比；错本身（种类、位置、说明）照比。
        let failed =
            ["io", "syntax", "eof"].iter().any(|p| line.starts_with(p)) || line.contains(STOP_TEXT);
        let done = line.starts_with("ok None");
        if failed {
            log.push(line);
            return false;
        }
        log.push(format!("{line} | {:?} @{}", r.text(), r.offset()));
        if done && depth == 0 {
            break;
        }
    }
    if depth == 0 {
        log.push(shown(&r.finish()));
    }
    true
}

/// 回调里读出了错：回调交回它，两边一样地停下。
const STOP_TEXT: &str = "对拍：回调里读出了错，停下";
const STOP: Error = Error::Type {
    at: 0,
    wanted: STOP_TEXT,
};

/// 读一份：`how` 是读的办法的种子。交回每一步的记录、有没有出错。
fn run<R: Api>(make: impl FnOnce() -> R, how: u64, steps: u32) -> (Vec<String>, bool) {
    let mut log = Vec::new();
    let mut r = make();
    let mut rng = Rng(how);
    let ok = drive(&mut r, &mut rng, &mut log, steps, 0);
    (log, ok)
}

fn compare(data: &[u8], how: u64, steps: u32, source: u64) {
    let mut a: Box<dyn BufRead> = source_of(data, source);
    let mut b: Box<dyn BufRead> = source_of(data, source);
    let new = run(|| Reader::new(&mut *a), how, steps);
    let old = run(|| Old::new(&mut *b), how, steps);
    assert_eq!(
        new,
        old,
        "读的结果不一样（底下第 {source} 种）：{:?}",
        String::from_utf8_lossy(data)
    );
    if !new.1 {
        return;
    }
    let mut rest_a = Vec::new();
    let mut rest_b = Vec::new();
    let ra = a.read_to_end(&mut rest_a).map_err(|e| e.to_string());
    let rb = b.read_to_end(&mut rest_b).map_err(|e| e.to_string());
    assert_eq!(
        (ra, rest_a),
        (rb, rest_b),
        "读完以后底下剩的不一样（底下第 {source} 种）：{:?}",
        String::from_utf8_lossy(data)
    );
}

fn source_of(data: &[u8], kind: u64) -> Box<dyn BufRead + '_> {
    match kind {
        0 => Box::new(data),
        1 => Box::new(OneByte::new(data, false)),
        2 => Box::new(OneByte::new(data, true)),
        3 => Box::new(Chunky {
            data,
            pos: 0,
            end: 0,
            rng: Rng(data.len() as u64 * 7 + 1),
            max: 20,
        }),
        _ => Box::new(Chunky {
            data,
            pos: 0,
            end: 0,
            rng: Rng(data.len() as u64 * 7 + 3),
            max: 20_000,
        }),
    }
}

#[test]
fn the_new_reader_does_exactly_what_the_old_one_did() {
    let mut rng = Rng(0x6666_2026_1128);
    for case in 0..40_000u64 {
        let data = sample(&mut rng);
        let how = rng.next() | 1;
        // 一份照逐个记号读到底（步数够多），别的随机读几步。
        let steps = if case % 3 == 0 {
            100_000
        } else {
            1 + rng.below(30) as u32
        };
        let source = case % 5;
        compare(&data, how, steps, source);
    }
}

/// 长的文档（比读法一截的 4 kB 大得多：几百 kB 的字、几千个键），换几种底下的读法整份逐个记号读、照随机的读法读。
#[test]
fn long_documents_read_the_same() {
    let mut rng = Rng(0x0bad_cafe);
    for case in 0..60u64 {
        let mut data = Vec::new();
        data.push(b'[');
        for i in 0..(200 + rng.below(3000)) {
            if i > 0 {
                data.push(b',');
            }
            value(&mut rng, &mut data, 3);
        }
        data.push(b']');
        if case % 2 == 1 {
            // 一个很长的字，多字节的字正好跨过截和截的边界。
            data.truncate(data.len() - 1);
            data.extend_from_slice(b",\"");
            for k in 0..20_000 {
                data.extend_from_slice(if k % 3 == 0 {
                    "中".as_bytes()
                } else {
                    b"ab\\n"
                });
            }
            data.extend_from_slice(b"\"]");
        }
        for source in 0..5 {
            compare(&data, 1, 10_000_000, source);
            compare(&data, rng.next() | 1, 1 + rng.below(200) as u32, source);
        }
    }
}

/// 一行一个 JSON：一份读法读完一个值放掉，下一份接着读下一行，和原来每一行吃掉的字节一样。
#[test]
fn one_value_per_line_leaves_the_rest_for_the_next_reader() {
    let mut rng = Rng(42);
    for source in 0..5 {
        let mut data = Vec::new();
        for _ in 0..300 {
            value(&mut rng, &mut data, 2);
            data.extend_from_slice("\n".as_bytes());
        }
        let mut a = source_of(&data, source);
        let mut b = source_of(&data, source);
        for line in 0..300 {
            let how = rng.next() | 1;
            let new = run(|| Reader::new(&mut *a), how, 1000);
            let old = run(|| Old::new(&mut *b), how, 1000);
            assert_eq!(new, old, "第 {line} 行（底下第 {source} 种）");
            if !new.1 {
                break;
            }
        }
    }
}
