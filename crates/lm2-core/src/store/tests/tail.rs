//! 断电以后日志末尾缺一截（2026-12-01 帮手一百一十七：会话日志不再刷盘，断电可能丢掉最近几十秒写的）：末尾停在半行、断在一个
//! 字的中间、最后一行整行没了、末尾是一串零字节（文件长度先落了盘、内容没落）。重开会话不崩，前面的行原样都在，接着写的从最后
//! 一个完整的行后面接。

use super::*;

fn lines(s: &Session) -> Vec<Vec<u8>> {
    let mut buf = Vec::new();
    (0..s.len())
        .map(|i| {
            s.read(i, &mut buf).expect("读得了");
            buf.clone()
        })
        .collect()
}

#[test]
fn a_log_cut_short_by_a_power_loss_reopens_with_what_came_before() {
    for case in ["half-line", "half-char", "line-gone", "zeros"] {
        let data = scratch(&format!("tail-{case}"));
        let s = create(&data, "t1", Path::new("/w"), "p/m").expect("建得了");
        for line in [
            crate::record::user("头一句：中文😀", None),
            crate::record::end("completed", None),
            crate::record::user("第二句，结尾是表情🙂", None),
        ] {
            s.append(&line).expect("写得进");
        }
        let kept = lines(&s);
        drop(s);
        let path = root(&data).join("t1").join("log.jsonl");
        let full = std::fs::read(&path).expect("读得了");
        let last = full[..full.len() - 1]
            .iter()
            .rposition(|&b| b == b'\n')
            .expect("有前面的行")
            + 1;
        let emoji = full
            .windows(4)
            .rposition(|w| w == "🙂".as_bytes())
            .expect("有表情");
        let torn = match case {
            "half-line" => full[..last + 20].to_vec(),
            "half-char" => full[..emoji + 2].to_vec(),
            "line-gone" => full[..last].to_vec(),
            _ => [&full[..last], &vec![0u8; full.len() - last][..]].concat(),
        };
        std::fs::write(&path, &torn).expect("写得进");
        let s = open(&data, "t1").expect(case);
        assert_eq!(lines(&s), kept[..2], "{case}：前面的行原样都在");
        s.append(&crate::record::user("重开以后又说一句🙂", None))
            .expect("写得进");
        drop(s);
        let s = open(&data, "t1").expect(case);
        assert_eq!(s.len(), 3, "{case}：接在完整的行后面");
        assert_eq!(lines(&s)[..2], kept[..2], "{case}");
        drop(s);
        let _ = std::fs::remove_dir_all(data);
    }
}
