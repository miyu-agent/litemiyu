//! 改配置文件里的一项，别的字节一个不动：注释、空行、先后、不认识的项都照原样。哪里写着这一项由读配置的那一段说
//!（[`conf::raw`]），所以认的写法和读的时候一样。只算出改完的样子，存盘是 [`crate::base::fsx::rewrite`]。属于 core 层。

use crate::base::split::lean;
use super::conf;
use super::route::seg;
use super::tools::join;
use core::ops::Range;

/// `key` 在 `want` 下面的，去掉 `want` 剩下的那一截，就是它的是空的；名字写没写在引号里都一样。
#[lean]
fn below<'a>(mut key: &'a str, mut want: &str) -> Option<&'a str> {
    while !want.is_empty() {
        let ((a, rest), (b, left)) = (seg(key), seg(want));
        if key.is_empty() || a != b {
            return None;
        }
        (key, want) = (rest, left);
    }
    Some(key)
}

/// `key` 就是 `want` 这一项，或者（`under`）在它下面。
pub(super) fn same(key: &str, want: &str, under: bool) -> bool {
    below(key, want).is_some_and(|rest| under || rest.is_empty())
}

/// 第 `at` 个字节在哪一行，连上换行。
#[lean]
fn line(text: &str, at: usize) -> Range<usize> {
    text[..at].rfind('\n').map_or(0, |i| i + 1)..at + text[at..].find('\n').map_or(text.len() - at, |i| i + 1)
}

/// 第 `n` 行（从 1 起）。
#[lean]
fn nth_line(text: &str, n: u32) -> Range<usize> {
    line(text, text.split_inclusive('\n').take(n as usize - 1).map(str::len).sum())
}

/// `v` 在 `text` 里从哪到哪，引号也算。
fn span(text: &str, v: &str) -> Range<usize> {
    let from = v.as_ptr() as usize - text.as_ptr() as usize;
    let quote = matches!(text.as_bytes()[..from].last(), Some(b'"' | b'\'')) as usize;
    from - quote..from + v.len() + quote
}

/// `[分组]` 那一行里的名字；别的行是 `None`。
#[lean]
fn head(line: &str) -> Option<&str> {
    line.trim().strip_prefix('[').map(|name| name.split(']').next().unwrap_or("").trim())
}

/// 一段字写成 TOML 的样子，不用转义：键名也用它写，键名里的转义读的时候不解。两种引号都有的、有换行的写不出来，是 `None`。
#[lean]
pub fn quote(s: &str) -> Option<String> {
    let q = if s.bytes().any(|b| matches!(b, b'"' | b'\\')) { "'" } else { "\"" };
    (!s.contains(q) && !s.contains('\n')).then(|| join(&[q, s, q]))
}

/// 键名里的一截：用得着引号的才写。
#[lean]
pub fn word(s: &str) -> Option<String> {
    let bare = !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
    if bare { Some(s.into()) } else { quote(s) }
}

/// `key` 现在写着什么，去掉了引号；没有写的是 `None`。
#[lean]
pub fn get(text: &str, key: &str) -> Option<String> {
    let mut got = None;
    conf::each(text, &mut Vec::new(), &mut |_, k, v| {
        if same(k, key, false) {
            got = Some(v.into());
        }
        Ok(())
    });
    got
}

/// 去掉 `key` 和它下面的每一项，连上它的几个 `[分组]`；两处中间只有注释、空行的一起去掉。上面的注释留着：分不出是说谁的。
#[lean]
#[allow(dead_code)] // 只有配置程序用
pub fn remove(text: &str, key: &str) -> String {
    let (mut cuts, mut bad) = (Vec::<Range<usize>>::new(), Vec::new());
    // 照文件里的先后。
    let mut cut = #[cold] |c: Range<usize>| cuts.insert(cuts.partition_point(|x| x.start < c.start), c);
    conf::raw(text, &mut bad, &mut |_, k, v| {
        if same(k, key, true) {
            let val = span(text, v);
            cut(line(text, val.start).start..line(text, val.end).end);
        }
        Ok(())
    });
    bad.iter().filter(|b| b.line > 0 && same(&b.key, key, true)).for_each(|b| cut(nth_line(text, b.line)));
    let mut at = text.len() - text.trim_start_matches('\u{feff}').len();
    for l in text[at..].split_inclusive('\n') {
        if head(l).is_some_and(|name| same(name, key, true)) {
            cut(at..at + l.len());
        }
        at += l.len();
    }
    if cuts.is_empty() {
        return text.into();
    }
    let (mut out, mut at) = (String::new(), 0);
    for c in cuts {
        let kept = text.get(at..c.start).unwrap_or("");
        if at == 0 || kept.lines().any(|l| !l.trim().is_empty() && !l.trim().starts_with('#')) {
            out.push_str(kept);
        }
        at = at.max(c.end);
    }
    // 前后都空着一行的，只留一行；后面没有了的，不留空行。
    let mut rest = &text[at..];
    if rest.is_empty() {
        out.truncate(line(&out, out.trim_end().len()).end);
    }
    if out.is_empty() || out.ends_with("\n\n") || out.ends_with("\r\n\r\n") {
        rest = rest.strip_prefix("\r\n").or(rest.strip_prefix('\n')).unwrap_or(rest);
    }
    out + rest
}

/// `old` 下面的每一项挪到 `new` 下面，先后、写着的值都照原样；不认识的也带上。
#[lean]
#[allow(dead_code)] // 只有配置程序用
pub fn moved(text: &str, old: &str, new: &str) -> String {
    let mut out = remove(text, old);
    conf::raw(text, &mut Vec::new(), &mut #[cold] |_, k, v| {
        if let Some(rest) = below(k, old).filter(#[cold] |rest| !rest.is_empty()) {
            out = set(&out, &join(&[new, ".", rest]), &text[span(text, v)]);
        }
        Ok(())
    });
    out
}

/// 名叫 `group` 的那个 `[分组]` 里面，从哪到哪；没有的是 `None`。空的名字是文件开头、不属于哪个分组的那几项。
fn room(text: &str, group: &str) -> Option<Range<usize>> {
    let mut at = text.len() - text.trim_start_matches('\u{feff}').len();
    let mut from = group.is_empty().then_some(at);
    for line in text[at..].split_inclusive('\n') {
        if let Some(name) = head(line) {
            if let Some(from) = from {
                return Some(from..at);
            }
            from = same(name, group, false).then_some(at + line.len());
        }
        at += line.len();
    }
    from.map(|from| from..at)
}

/// `key`（带分组）改成 `val`（已经写成 TOML 的样子），交回改完的全文；`val` 是空的就是删掉它，写了几遍的都删。写了几遍的改最后
/// 一遍：读的时候算数的是它。没有的加在它那个分组最后一项的后面；没有这个分组的，在文件末尾新开。没有这个分组、同组的却点着写在别处
/// （`models."x".window = 9`）的，跟在它后面也点着写：另开一组的话，这一组就写了两遍，照 TOML 的规矩整份文件都读不了。
#[lean]
pub fn set(text: &str, key: &str, val: &str) -> String {
    let mut name = key;
    // 名字里有 `]` 的进不了表头：读的时候，表头到头一个 `]` 为止。
    while let (first, rest) = seg(name)
        && !rest.is_empty()
        && !first.contains(']')
    {
        name = rest;
    }
    let group = key[..key.len() - name.len()].trim_end_matches('.');
    let room = room(text, group);
    // 新的一项放在哪：顶层还没有项的放在第一个分组前面，别的分组放在它的名字下面。
    let mut new = room.as_ref().map(|r| if group.is_empty() { r.end } else { r.start });
    let (mut hit, mut near, mut bad) = (None, None, Vec::new());
    conf::raw(text, &mut bad, &mut #[cold] |_, k, v| {
        let val = span(text, v);
        let lines = line(text, val.start).start..line(text, val.end).end;
        if room.as_ref().is_some_and(|r| r.contains(&val.start)) {
            new = Some(lines.end);
        }
        if same(k, key, false) {
            hit = Some((lines, Some(val)));
        } else if room.is_none()
            && let Some(rest) = below(k, group).filter(|rest| !rest.is_empty())
        {
            // 这一组的名字写在这一行上的才算，写在上面的 `[…]` 里的不算。
            let own = text[lines.start..].trim_start_matches('\u{feff}').split('=').next().unwrap_or("");
            near = own.trim_end().strip_suffix(rest).filter(|x| !x.is_empty()).map(|x| (lines.end, x)).or(near);
        }
        Ok(())
    });
    // 引号没有收尾的、一行里写了几项的读不出值：没有别的写对的，就把这一行变成注释，当没有写过。人写的都还在。
    let wrong = || bad.iter().find(|b| b.line > 0 && same(&b.key, key, false)).map(|b| (nth_line(text, b.line), None));
    let put = #[cold] |at: Range<usize>, new: &str| join(&[&text[..at.start], new, &text[at.end..]]);
    match hit.or_else(wrong) {
        Some((_, Some(old))) if !val.is_empty() => put(old, val),
        Some((lines, Some(_))) => set(&put(lines, ""), key, val),
        Some((lines, None)) => {
            let at = lines.start.max(text.len() - text.trim_start_matches('\u{feff}').len());
            set(&put(at..at, "# "), key, val)
        }
        None if val.is_empty() => text.into(),
        None => {
            let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
            let with = near.map_or("", |x| x.1);
            let at = near.map(|x| x.0).or(new).unwrap_or(text.len());
            let above = text[..at].trim_start_matches('\u{feff}');
            // 前面那一行没有换行的先补上。
            let lead = if above.is_empty() || above.ends_with('\n') { "" } else { nl };
            let gap = if above.is_empty() { "" } else { nl };
            let head = if new.is_some() || near.is_some() { String::new() } else { join(&[gap, "[", group, "]", nl]) };
            put(at..at, &join(&[lead, &head, with, name, " = ", val, nl]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每一条：原文、哪一项、值、改完。
    #[test]
    fn one_item_changes_and_every_other_byte_stays() {
        for (text, key, val, want) in [
            // 原地换值，行尾注释留着；注释、空行、先后、不认识的项都在。
            ("# 头😀\n[tui] # 组\nicons = \"plain\"   # 字体\n\nmodle = 1\n[jobs]\n", "tui.icons", "\"nerd\"", "# 头😀\n[tui] # 组\nicons = \"nerd\"   # 字体\n\nmodle = 1\n[jobs]\n"),
            ("  tab=4# 尾\n", "tab", "\"中文😀\"", "  tab=\"中文😀\"# 尾\n"),
            ("tab =\n", "tab", "2", "tab =2\n"),
            // 点着写的、写在花括号里的也认得。
            ("tui.icons = 'plain'\n", "tui.icons", "\"nerd\"", "tui.icons = \"nerd\"\n"),
            ("[a]\nb.c = 1\n", "a.b.c", "2", "[a]\nb.c = 2\n"),
            ("models = { chat =  \"a/b😀\" } # 尾\n", "models.chat", "\"c/d\"", "models = { chat =  \"c/d\" } # 尾\n"),
            // 没有的接在这一组最后一项后面；这一组还没有项的接在表头后面。
            ("[tui]\ntab = 4\n\n# 下一组\n[jobs]\nx = 1\n", "tui.icons", "\"nerd\"", "[tui]\ntab = 4\nicons = \"nerd\"\n\n# 下一组\n[jobs]\nx = 1\n"),
            ("[tui]\n[jobs]\n", "tui.tab", "2", "[tui]\ntab = 2\n[jobs]\n"),
            // 没有这一组的在末尾新开。
            ("a = 1", "tui.tab", "2", "a = 1\n\n[tui]\ntab = 2\n"),
            ("", "tui.tab", "2", "[tui]\ntab = 2\n"),
            ("\u{feff}", "tui.tab", "2", "\u{feff}[tui]\ntab = 2\n"),
            // 没有这一组、同组的点着写在别处的，跟着它点着写。
            ("p.a.\"m\".'x:y'.in = 1\n", "p.a.\"name\"", "\"名字😀\"", "p.a.\"m\".'x:y'.in = 1\np.a.\"name\" = \"名字😀\"\n"),
            // 引号后面多了字的不是这一项。
            ("[tui]\n\"icons\"x = \"plain\"\n", "tui.icons", "\"nerd\"", "[tui]\n\"icons\"x = \"plain\"\nicons = \"nerd\"\n"),
            ("m.hours = 9 # 尾\n[a]\n", "m.chat", "\"b😀\"", "m.hours = 9 # 尾\nm.chat = \"b😀\"\n[a]\n"),
            ("[p.x]\n  models.\"q:1\".in = [\n\"图\",\n]\nname = 1", "p.x.models.\"q:1\".effort", "\"high\"", "[p.x]\n  models.\"q:1\".in = [\n\"图\",\n]\n  models.\"q:1\".effort = \"high\"\nname = 1"),
            ("p.a.models.'x.y'.in = 1\n", "p.\"a\".models.\"x.y\".effort", "\"高😀\"", "p.a.models.'x.y'.in = 1\np.a.models.'x.y'.effort = \"高😀\"\n"),
            ("[p.a]\nm.'x[1m]'.w = 1\n", "p.a.m.\"x[1m]\".e", "2", "[p.a]\nm.'x[1m]'.w = 1\nm.\"x[1m]\".e = 2\n"),
            ("\u{feff}m.a.b = 9", "m.chat", "\"b\"", "\u{feff}m.a.b = 9\nm.chat = \"b\"\n"),
            ("[m.a]\nb = 9\n", "m.chat", "1", "[m.a]\nb = 9\n\n[m]\nchat = 1\n"),
            // 文件开头的几项放在第一个分组前面。
            ("[tui]\ntab = 2\n", "effort", "\"high\"", "effort = \"high\"\n[tui]\ntab = 2\n"),
            ("effort = \"low\"\n\n[tui]\n", "context", "9", "effort = \"low\"\ncontext = 9\n\n[tui]\n"),
            ("# 只有注释😀", "context", "9", "# 只有注释😀\ncontext = 9\n"),
            // 写了几遍的改最后一遍。
            ("a = 1\na = 2\n", "a", "3", "a = 1\na = 3\n"),
            // 几行的列表整个换掉。
            ("[p.x]\nheaders = [\n  \"A: ]\", # 一]\n  \"B: 2\",\n] # 尾\nname = \"x\"\n", "p.x.headers", "[\"C: 3\"]", "[p.x]\nheaders = [\"C: 3\"] # 尾\nname = \"x\"\n"),
            // 删掉一项：那一行没了，写了几遍的都没了。
            ("[tui]\ntab = 4 # 尾\nicons = \"plain\"\ntab = 5", "tui.tab", "", "[tui]\nicons = \"plain\"\n"),
            ("tui = { tab = \"4\" }\na = 1\n", "tui.tab", "", "a = 1\n"),
            ("h = [\n\"一\",\n]\na = 1\n", "h", "", "a = 1\n"),
            ("a = 1\n", "b", "", "a = 1\n"),
            // 名字里有 `]` 的不能写成一个分组：读的时候分组名到头一个 `]` 为止。
            ("[p.a]\nx = 1\n", "p.a.m.\"[官转]b.c[1m]😀\".w", "2", "[p.a]\nx = 1\n\n[p.a.m]\n\"[官转]b.c[1m]😀\".w = 2\n"),
            ("[p.a.m]\n\"x[1m]\".w = 2\n", "p.a.m.\"x[1m]\".e", "\"high\"", "[p.a.m]\n\"x[1m]\".w = 2\n\"x[1m]\".e = \"high\"\n"),
            // 换行照原来的；BOM 留着；值里的 `#` 不是注释。
            ("\u{feff}[tui]\r\ntab = 4\r\n", "tui.icons", "\"nerd\"", "\u{feff}[tui]\r\ntab = 4\r\nicons = \"nerd\"\r\n"),
            ("k = \"a # b\" # c\r\nx = 1\r\n", "k", "\"d\"", "k = \"d\" # c\r\nx = 1\r\n"),
            // 写坏的那一行：改它自己就把它变成注释，改别的不碰它，后面的几行也不吞掉。
            ("h = \"没有收尾😀 # 不是注释\r\nb = 1\r\n", "h", "\"好\"", "# h = \"没有收尾😀 # 不是注释\r\nb = 1\r\nh = \"好\"\r\n"),
            ("h = \"没有收尾😀\nb = 1\n", "h", "", "# h = \"没有收尾😀\nb = 1\n"),
            ("\u{feff}h = \"没有收尾😀\n", "h", "1", "\u{feff}# h = \"没有收尾😀\nh = 1\n"),
            ("t = { a = \"一\", b = \"二😀\" } # 尾\n", "t.a", "\"三\"", "# t = { a = \"一\", b = \"二😀\" } # 尾\n\n[t]\na = \"三\"\n"),
            ("h = [\"a\"\nb = 1\n", "b", "2", "h = [\"a\"\nb = 2\n"),
            ("h = \"坏的\nh = 1\n", "h", "2", "h = \"坏的\nh = 2\n"),
            // 值里有转义的，不认的也一样：照原文找到它，原地换掉；别的行一个字节都不变。
            ("a = \"旧\\\"😀\\n\" # 尾\nb = \"x\\U0001F600\"\n", "a", "\"新\"", "a = \"新\" # 尾\nb = \"x\\U0001F600\"\n"),
            ("a = \"旧\\\"😀\\n\" # 尾\nb = \"x\\U0001F600\" # 尾\n", "b", "\"新\"", "a = \"旧\\\"😀\\n\" # 尾\nb = \"新\" # 尾\n"),
            ("h = [\n  \"一\\\"]\", \"\\q\",\n] # 尾\nb = 1\n", "h", "[\"二\"]", "h = [\"二\"] # 尾\nb = 1\n"),
            // 名字写在引号里的：里面的点不分组，写没写引号是同一项。
            ("[p.\"a\".m.'x.y:1😀']\nw = 1 # 尾\n", "p.a.m.\"x.y:1😀\".w", "2", "[p.\"a\".m.'x.y:1😀']\nw = 2 # 尾\n"),
            ("[p.a.m.\"x.y\"]\nw = 1\n[q]\n", "p.a.m.\"x.y\".e", "\"高\"", "[p.a.m.\"x.y\"]\nw = 1\ne = \"高\"\n[q]\n"),
            ("[p.a]\nm.\"x.y\".w = 1\n", "p.a.m.\"x.y\".w", "3", "[p.a]\nm.\"x.y\".w = 3\n"),
            ("a = 1\n", "p.a.m.\"x.y\".w", "3", "a = 1\n\n[p.a.m.\"x.y\"]\nw = 3\n"),
            ("\"a.b\" = \"旧\"\nc = 1\n", "\"a.b\"", "\"新\"", "\"a.b\" = \"新\"\nc = 1\n"),
            ("c = 1\n", "\"a.b\"", "\"新\"", "c = 1\n\"a.b\" = \"新\"\n"),
        ] {
            assert_eq!(set(text, key, val), want, "{text:?} {key} = {val}");
        }
    }

    /// 每一条：原文、去掉谁、剩下的。
    #[test]
    fn a_whole_group_goes_and_the_rest_stays() {
        for (text, key, want) in [
            ("# 头😀\n[p.a]\nx = 1\n# 中间\n\ny = [\n  \"一\", # 尾\n]\n\n[p.b]\nx = 2\n", "p.a", "# 头😀\n\n[p.b]\nx = 2\n"),
            // 它下面的分组也去掉；名字只是开头一样的留着；后面一组上头的注释留着。
            ("[p.a]\nx = 1\n\n[p.a.m.\"x.y\"]\nw = 1\n\n# 下一组\n[p.ab]\nx = 2\n", "p.a", "# 下一组\n[p.ab]\nx = 2\n"),
            ("[k]\nx = 1\n\n[p.\"a\"]\nx = 1\n\n[q]\ny = 2\n", "p.a", "[k]\nx = 1\n\n[q]\ny = 2\n"),
            // 分开写的几处，中间有别的项。
            ("p.a.x = 1\nz = 1\np.a.y = 2\n[p.a]\n[q]\nz = 1\n[p.a.k]\nx = 3", "p.a", "z = 1\n[q]\nz = 1\n"),
            ("[p]\na.x = 1\nb.x = 2\na = { y = \"😀\" }\n", "p.a", "[p]\nb.x = 2\n"),
            // 一个模型。
            ("[p.a]\nx = 1\n[p.a.m.'x.y']\nw = 1\n[p.a.m.\"x.z\"]\nw = 2\n", "p.a.m.\"x.y\"", "[p.a]\nx = 1\n[p.a.m.\"x.z\"]\nw = 2\n"),
            // 值里有转义的。
            ("[p.a]\ny = [\n  \"一\\\"😀\", # 尾\n  \"\\\\\",\n]\nx = \"\\\"\"\n[q]\nz = \"\\\"\"\n", "p.a", "[q]\nz = \"\\\"\"\n"),
            // 写坏的那几行跟着去掉。
            ("[p.a]\r\nx = \"没有收尾\r\ny = 1\r\n\r\n[q]\r\nz = \"也没有\r\n", "p.a", "[q]\r\nz = \"也没有\r\n"),
            ("\u{feff}[p.a]\nx = 1\n[q]\n", "p.a", "\u{feff}[q]\n"),
            ("[p.a]\nx = 1\n", "p.a", ""),
            ("[q]\nx = 1\n\n[p.a]\nx = 1\n", "p.a", "[q]\nx = 1\n"),
            ("\n[q]\n", "p.a", "\n[q]\n"),
            ("[q]\nx = 1", "p.a", "[q]\nx = 1"),
            ("", "p.a", ""),
        ] {
            assert_eq!(remove(text, key), want, "{text:?} - {key}");
        }
    }

    #[test]
    fn what_cannot_be_written_is_not_quoted() {
        assert_eq!([quote("中\"文😀"), quote("it's"), quote("'\""), quote("a\nb")], [Some("'中\"文😀'".into()), Some("\"it's\"".into()), None, None]);
        // 双引号里的反斜杠照 TOML 是转义，末尾的那个还会吃掉收尾的引号。
        assert_eq!([quote("C:\\中文\\"), quote("it's\\")], [Some("'C:\\中文\\'".into()), None]);
        assert_eq!([word("a-b_1"), word("a.b"), word("")], [Some("a-b_1".into()), Some("\"a.b\"".into()), Some("\"\"".into())]);
        let text = "[p.a]\nkey = { secret = 'x' }\nh = [\"1\", \"2\"]\n[p.a]\nkey.secret = \"后面的😀\"\n";
        assert_eq!(get("a = \"引号\\\"、反斜杠\\\\、换行\\n尾😀\"", "a").as_deref(), Some("引号\"、反斜杠\\、换行\n尾😀"));
        assert_eq!([get(text, "p.'a'.key.secret"), get(text, "p.a.h"), get(text, "p.a.key")], [Some("后面的😀".into()), Some("[\"1\", \"2\"]".into()), None]);
    }

    /// 读到的每一项：键和值，写了几遍的只剩最后一遍；读不懂的有几行。
    fn items(text: &str) -> (Vec<(String, String)>, usize) {
        let (mut all, mut bad) = (Vec::<(String, String)>::new(), Vec::new());
        conf::each(text, &mut bad, &mut |_, k, v| {
            all.retain(|x| x.0 != k);
            all.push((k.into(), v.into()));
            Ok(())
        });
        all.sort();
        (all, bad.len())
    }

    /// 没有写着 `key` 的那些行，在 `new` 里照原来的先后一字不差；写坏的那一行可以变成注释。
    fn other_lines_stay(text: &str, key: &str, new: &str) -> bool {
        let [text, new] = [text, new].map(|s| s.trim_start_matches('\u{feff}'));
        let mut mine = Vec::new();
        conf::raw(text, &mut Vec::new(), &mut |_, k, v| {
            let at = v.as_ptr() as usize - text.as_ptr() as usize;
            mine.extend((k == key).then_some(at..=at + v.len()));
            Ok(())
        });
        let (mut left, mut at) = (new.lines(), 0);
        text.split_inclusive('\n').all(|l| {
            let here = at..at + l.len();
            at = here.end;
            let bare = l.trim_end_matches(['\r', '\n']);
            mine.iter().any(|m| *m.start() <= here.end && *m.end() >= here.start) || left.any(|n| n == bare || n.strip_prefix("# ") == Some(bare))
        })
    }

    /// 随手拼的几千份原文，改一项、删一项：读回来正好是那一项变了，别的都和原来一样，别的行也一字不差。
    #[test]
    fn what_is_changed_is_what_is_read_back() {
        const LINES: [&str; 28] = [
            "[a]", "[b] # 组😀", " [ a ] ", "[c.d]", "[坏了", "[]", "x = 1", "y=\"二 # 😀\" # 尾", "x = '三'  ", "  z.w = 4 # 尾", "a.x = 5", "b.y = \"中文\"", "c.d.x = 7", "x =", "x = # 空的",
            "", "  ", "# x = 8", "#[a]", "只有一句话", "= 9", "y = \"没有收尾😀", "x = 'a' b", "y = [\"列表\"]", "x = [\n\"几行]\", # ]😀\n '二',\n]", "z = { w = \"括号😀\" } # 尾", "a = { x = 1 }", "x = [\"没有收尾\"",
        ];
        let mut n = 1u32;
        let mut pick = |of: usize| {
            n = n.wrapping_mul(1664525).wrapping_add(1013904223);
            (n >> 8) as usize % of
        };
        for round in 0..4000 {
            let nl = ["\n", "\r\n"][pick(2)];
            let mut text = String::from(["", "\u{feff}"][pick(2)]);
            for _ in 0..pick(9) {
                text.push_str(LINES[pick(LINES.len())]);
                text.push_str(nl);
            }
            if pick(3) == 0 {
                text.truncate(text.trim_end().len());
            }
            let key = ["x", "y", "a.x", "a.y", "a.z.w", "b.x", "b.y", "c.d.x", "新的.x", "a.\"[官转]😀.z\".w"][pick(10)];
            let (mut want, wrong) = items(&text);
            want.retain(|x| x.0 != key);
            let gone = set(&text, key, "");
            assert_eq!(items(&gone).0, want, "第 {round} 份，删掉 {key}：{text:?}\n改完：{gone:?}");
            let (mut left, group) = (items(&text), ["a", "b", "c.d", "x", "a.z"][pick(5)]);
            left.0.retain(|x| !same(&x.0, group, true));
            let rest = remove(&text, group);
            assert_eq!(items(&rest).0, left.0, "第 {round} 份，去掉 {group}：{text:?}\n剩下：{rest:?}");
            let new = set(&text, key, "\"新值 # 😀\"");
            want.push((key.into(), "新值 # 😀".into()));
            want.sort();
            let got = items(&new);
            assert_eq!(got.0, want, "第 {round} 份，改 {key}：{text:?}\n改完：{new:?}");
            assert!(got.1 <= wrong, "第 {round} 份，改 {key}，多了写坏的：{text:?}\n改完：{new:?}");
            assert!(other_lines_stay(&text, key, &new) && other_lines_stay(&text, key, &gone), "第 {round} 份，{key} 以外的行变了：{text:?}\n改完：{new:?}\n删掉：{gone:?}");
        }
    }
}
