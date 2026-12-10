//! 你说的话里收成块的粘贴（帮手六十五，2026-11-30）：`user` 那一行另记 `pasted`，每一块在 `text` 里的起止（字节）和块上写的字
//! （`[{"from":3,"to":620,"label":"[已粘贴 14 行]"}]`）。看着发的时候正文里画成块；切走再切回来、往上翻读回的时候照它收成同样的块，
//! 不然整段原文平铺开（三百轮的混合长跑里一段 600 kB 的粘贴补发以后排成六千多行）。拼请求只读 `text`，这一格不进请求；旧日志
//! 没有这一格，照原样整段画；读日志的地方认不得的格一律跳过，旧程序读新日志不出错。

use super::write::{at, record};

/// 同 [`super::user_with`]，另记收成块的粘贴：`pasted` 是每一块在 `text` 里的起止和块上写的字，照先后；没有的不写这一格。
pub fn user_pasted(
    text: &str,
    context: Option<&str>,
    cause: Option<&str>,
    images: &[crate::drivers::media::Image],
    pasted: &[(usize, usize, &str)],
) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("user")?;
        if let Some(c) = context {
            w.key("context")?;
            w.string(c)?;
        }
        w.key("text")?;
        w.string(text)?;
        if !images.is_empty() {
            w.key("images")?;
            w.begin_array()?;
            for image in images {
                image.write(w)?;
            }
            w.end_array()?;
        }
        if !pasted.is_empty() {
            w.key("pasted")?;
            w.begin_array()?;
            for &(from, to, label) in pasted {
                w.begin_object()?;
                w.key("from")?;
                w.u64(from as u64)?;
                w.key("to")?;
                w.u64(to as u64)?;
                w.key("label")?;
                w.string(label)?;
                w.end_object()?;
            }
            w.end_array()?;
        }
        if let Some(cause) = cause {
            w.key("cause")?;
            w.string(cause)?;
        }
        at(w)?;
        w.end_object()
    })
}
