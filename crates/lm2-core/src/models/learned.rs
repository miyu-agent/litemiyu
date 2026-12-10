//! 用出来的窗口（2026-11-27 帮手四十三，照 litemiyu `lm-kernel/src/models/observed.rs` 的 `Learned`、`lm-engine/src/session/route/
//! exchange.rs` 的 `Learn`、`route/shared.rs` 的 `learn`）：请求报上下文太长、原话里报了上限的，记下真窗口，存在状态目录的
//! `models/learned.json`（旧版留下的那一份照样读）：
//!
//! `{"<供应商>/<模型>":{"window":{"value":…,"at":"2026-10-01T03:25:54.000Z"}}}`
//!
//! 只学窗口，一直留着；比已经学到的小才记。配置里写了窗口的照配置（学到的照样记下），没写的学到的比模型目录的先算
//! （[`crate::setup::resolve`] 读）。坏了的文件当没有；写的时候先写临时文件再改名，别的模型学到的原样留着。

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use lm2_json::raw::fields;

/// 文件在状态目录下的哪里。
pub fn file(state: &Path) -> PathBuf {
    state.join("models").join("learned.json")
}

fn key(provider: &str, model: &str) -> String {
    format!("{provider}/{model}")
}

/// 这一家这个模型学到的窗口。文件没有、读不懂的没有。
pub fn window(state: &Path, provider: &str, model: &str) -> Option<u64> {
    let text = std::fs::read(file(state)).ok()?;
    window_in(&text, &key(provider, model))
}

fn window_in(text: &[u8], want: &str) -> Option<u64> {
    let mut found = None;
    fields(text, &mut |k, v| {
        if k == want {
            fields(v, &mut |k, v| {
                if k == "window" {
                    fields(v, &mut |k, v| {
                        if k == "value" {
                            found = std::str::from_utf8(v).ok().and_then(|n| n.parse().ok());
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
        }
        Ok(())
    })
    .ok()?;
    found.filter(|n| *n > 0)
}

/// 记下 `provider/model` 用出来的窗口 `window`：比已经学到的小、或者还没学到才记，交回记没记。已经学到的比 `floor` 还小的（错报
/// 记下的，清单乙 8）当没学到，照新的盖掉。写不进去的交回错（调的一方不管：丢了重新学）。
///
/// # Errors
///
/// 建不了目录、写不进临时文件、改不了名。
pub fn learn(
    state: &Path,
    provider: &str,
    model: &str,
    window: u64,
    floor: u64,
) -> io::Result<bool> {
    let path = file(state);
    let text = std::fs::read(&path).unwrap_or_default();
    let want = key(provider, model);
    if window_in(&text, &want).is_some_and(|known| known >= floor && known <= window) {
        return Ok(false);
    }
    // 别的模型的原样留着（读不懂的整份当没有，同旧程序）；照键排（旧程序是 `BTreeMap`）。
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let _ = fields(&text, &mut |k, v| {
        if k != want {
            entries.push((k.to_owned(), v.to_vec()));
        }
        Ok(())
    });
    let mut mine = Vec::new();
    {
        let mut w = lm2_json::Writer::new(&mut mine);
        w.begin_object()?;
        w.key("window")?;
        w.begin_object()?;
        w.key("value")?;
        w.u64(window)?;
        w.key("at")?;
        w.string(&now_text())?;
        w.end_object()?;
        w.end_object()?;
    }
    entries.push((want, mine));
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    {
        let mut w = lm2_json::Writer::new(&mut out);
        w.begin_object()?;
        for (k, v) in &entries {
            w.key(k)?;
            w.raw(std::str::from_utf8(v).map_err(io::Error::other)?)?;
        }
        w.end_object()?;
    }
    let dir = path.parent().unwrap_or(state);
    crate::private::dirs(dir)?;
    let tmp = dir.join(format!(".learned.json.{}.tmp", std::process::id()));
    let wrote = (|| {
        let mut f = crate::private::create(&tmp)?;
        f.write_all(&out)?;
        drop(f);
        std::fs::rename(&tmp, &path)
    })();
    if wrote.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    wrote.map(|()| true)
}

/// 此刻写成 `2026-10-01T03:25:54.000Z`（同旧程序 `Timestamp` 的写法）。
fn now_text() -> String {
    let ms = crate::clock::now_ms();
    let secs = ms.div_euclid(1000);
    let (y, m, d) = crate::clock::date(secs.div_euclid(86400));
    let day = secs.rem_euclid(86400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        day / 3600,
        day % 3600 / 60,
        day % 60,
        ms.rem_euclid(1000)
    )
}

#[cfg(test)]
mod tests {
    use super::{file, learn, now_text, window};

    #[test]
    fn a_learned_window_is_kept_only_when_smaller_and_others_stay() {
        let root = std::env::temp_dir().join(format!("lm2-learned-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(window(&root, "fake", "m1"), None, "没有文件");
        std::fs::create_dir_all(root.join("models")).expect("建得了");
        // 旧版写下的那一份（另一个模型）照读、照留。
        std::fs::write(
            file(&root),
            r#"{"old/m":{"window":{"value":8192,"at":"2026-10-01T03:25:54.000Z"}}}"#,
        )
        .expect("写得进");
        assert_eq!(window(&root, "old", "m"), Some(8192));
        assert!(learn(&root, "fake", "m1", 2000, 0).expect("写得进"));
        assert!(
            !learn(&root, "fake", "m1", 3000, 0).expect("写得进"),
            "大的不记"
        );
        assert!(
            learn(&root, "fake", "m1", 1000, 0).expect("写得进"),
            "小的记"
        );
        assert_eq!(window(&root, "fake", "m1"), Some(1000));
        assert_eq!(window(&root, "old", "m"), Some(8192));
        let text = std::fs::read_to_string(file(&root)).expect("读得出");
        assert!(
            text.starts_with(r#"{"fake/m1":{"window":{"value":1000,"at":""#),
            "{text}"
        );
        assert!(
            text.ends_with(r#""old/m":{"window":{"value":8192,"at":"2026-10-01T03:25:54.000Z"}}}"#)
        );
        // 记着的比下限还小（错报记下的）：大的照样盖掉它（清单乙 8）；不比下限小的照旧只记小的。
        assert!(learn(&root, "old", "m", 100_000, 10_000).expect("写得进"));
        assert_eq!(window(&root, "old", "m"), Some(100_000));
        assert!(!learn(&root, "old", "m", 200_000, 10_000).expect("写得进"));
        std::fs::write(file(&root), "not json").expect("写得进");
        assert_eq!(window(&root, "old", "m"), None, "坏了的当没有");
        let _ = std::fs::remove_dir_all(&root);
        let now = now_text();
        assert_eq!(now.len(), 24, "{now}");
        assert!(now.ends_with('Z') && now.as_bytes()[10] == b'T');
    }
}
