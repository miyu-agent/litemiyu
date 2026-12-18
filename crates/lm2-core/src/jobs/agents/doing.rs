//! 子代理这一步在调哪几件工具，照它的日志读（只在 Android 的程序和本机的测试里编；2026-12-09 帮手一百三十六变基到主线 1d58312 时
//! 从原来的 [`super::peek`] 搬出来）。主线 XM-1 起核心的 [`super::Peek`] 不再读这一样，改由内存里的 [`crate::jobs::Pulse`] 记，
//! 工具真跑起来（`Step`）才有；Android 的后台任务列表、取输出给应用的 `tools` 一直是「在跑的这一轮最后一条回答里还没有结果的调用」，
//! 回答一落盘就有，列表在那一刻发的通知里就带着（应用的约定），照原来的读法留一份。

use lm2_json::raw::fields;

use crate::store::Log;

/// 在跑的这一轮最后一条回答里还没有结果的调用的工具名（照调用的先后）；这一轮没在跑的是空的。读不懂的行跳过（同 [`super::peek`]）。
#[must_use]
pub fn doing(log: &Log) -> Vec<String> {
    use crate::record::read::{Kind, Record};
    let mut working = false;
    let mut calls: Vec<(String, String)> = Vec::new();
    let mut done: Vec<String> = Vec::new();
    let mut buf = Vec::new();
    for i in log.base()..log.len() {
        if log.read(i, &mut buf).is_err() {
            continue;
        }
        if crate::record::is_tool(&buf) {
            if let Some(id) = tool_id(&buf) {
                done.push(id);
            }
            continue;
        }
        if buf.starts_with(br#"{"k":"assistant""#) {
            if let Some((_, now)) = super::brief::assistant(&buf) {
                calls = now;
                done.clear();
            }
            continue;
        }
        let Ok(rec) = Record::parse(&buf, true) else {
            continue;
        };
        match rec.kind {
            // 开一轮的：人说的话、别处来的话（回报这些是 `job` 的不算）。
            Kind::User if !working && rec.job.is_none() => {
                working = true;
                calls.clear();
            }
            Kind::End => {
                working = false;
                calls.clear();
            }
            _ => {}
        }
    }
    if !working {
        return Vec::new();
    }
    calls
        .into_iter()
        .filter(|(id, _)| !done.contains(id))
        .map(|(_, name)| name)
        .collect()
}

/// 工具结果的调用编号（没有的是空的）；拆不开、编号不是字符串的是 `None`。
fn tool_id(line: &[u8]) -> Option<String> {
    let mut id = None;
    fields(line, &mut |key, v| {
        if key == "id" {
            id = Some(v);
        }
        Ok(())
    })
    .ok()?;
    let Some(v) = id else {
        return Some(String::new());
    };
    if v.first() != Some(&b'"') {
        return None;
    }
    let mut src = v;
    lm2_json::Reader::new(&mut src).string().ok()
}

#[cfg(test)]
mod tests {
    /// 一行一行写，每写一行看一次：回答带两个调用、一个有了结果；一轮结束清空；下一轮的回答、写坏的行、编号不是字符串的结果。
    #[test]
    fn the_tools_a_running_turn_is_calling_follow_the_log() {
        use crate::openai::{Call, Reply};
        use crate::record as write;
        let s = crate::store::create_memory("doing", std::path::Path::new("/"), "m");
        let reply = |text: &str, calls: &[(&str, &str)]| {
            let r = Reply {
                text: text.into(),
                calls: calls
                    .iter()
                    .map(|&(id, name)| Call {
                        id: id.into(),
                        name: name.into(),
                        arguments: "{}".into(),
                    })
                    .collect(),
                ..Reply::default()
            };
            write::assistant(&r, "m")
        };
        let steps: Vec<(Vec<u8>, &[&str])> = vec![
            (write::user("你好😀", None), &[]),
            (
                reply("", &[("c1", "read"), ("c2", "shell")]),
                &["read", "shell"],
            ),
            (write::tool("c1", "read", true, "读到了📄"), &["shell"]),
            (write::tool("c2", "shell", true, "跑完了"), &[]),
            (reply("先查一下", &[("c3", "grep")]), &["grep"]),
            (
                br#"{"k":"assistant","text":"x","calls":[{"id":1,"name":"bad"}]}"#.to_vec(),
                &["grep"],
            ),
            (br#"{"k":"tool","id":7,"output":""}"#.to_vec(), &["grep"]),
            (write::end("done", None), &[]),
            (reply("", &[("c4", "write")]), &[]),
        ];
        let log = s.log();
        assert!(super::doing(log).is_empty());
        for (line, want) in &steps {
            s.append(line).expect("写得进");
            assert_eq!(
                super::doing(log),
                *want,
                "写到 {}",
                String::from_utf8_lossy(line)
            );
        }
    }
}
