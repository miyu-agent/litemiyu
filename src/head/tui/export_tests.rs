//! `/export` 写成的 Markdown：一份日志该是什么样，写不进去、读不回来的怎么说，多长的都一块一块写。
use super::*;
use crate::base::{fsx, sys};
use crate::testkit::Enc;

/// 把几行写成一份日志，导出来的字。
fn told(name: &str, title: &str, lines: &[String]) -> String {
    let path = fsx::test_dir(name).join("log.jsonl");
    std::fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    let mut out = Vec::new();
    let log = Log::open(&path, &mut Enc::meter(false)).unwrap();
    let n = export(&log.copy(), title, 0, &mut |b| (out.extend_from_slice(b), 0).1).unwrap();
    assert_eq!(n, out.len() as u64);
    String::from_utf8(out).unwrap()
}

fn user(rest: &str) -> String {
    format!(r#"{{"k":"user",{rest}}}"#)
}

fn answer(text: &str, calls: &[(&str, &str)]) -> String {
    let calls: Vec<String> = calls.iter().enumerate().map(|(i, (name, args))| format!(r#"{{"id":"c{i}","name":"{name}","args":{args:?}}}"#)).collect();
    format!(r#"{{"k":"assistant","text":{text:?},"calls":[{}]}}"#, calls.join(","))
}

const END: &str = r#"{"k":"end","reason":"completed"}"#;

/// 一轮一轮：你、回答，断了以后接着说的连在一起；做过的一步一行，照先后，写着没成功的退出码；贴的字、图、循环的命令照人当初说的。告诉模型的话、撤掉的、压缩、清空、环境的事实、
/// 思考、命令的输出都不写；别处来的话是一步。界面上设成不预览命令的，这里照样写它的头一行。
#[test]
fn a_session_reads_from_top_to_bottom() {
    let _back = opt::Back;
    opt::PREVIEW_ROWS.set(0);
    let ls = r#"{"description":"看看","command":"ls -la\necho 第二行"}"#;
    let lines = vec![
        user(r#""context":"<env time=\"甲\"/>\n","text":"\n\n第一句，结尾是中文😀\n\n- 列表\n  \n""#),
        answer("好，先看看。\n\n", &[("shell", ls), ("view", r#"{"path":"/甲/乙.rs"}"#)]).replacen(r#""text""#, r#""reasoning":"想了想","text""#, 1),
        r#"{"k":"tool","id":"c0","name":"shell","ok":false,"output":"很多输出\nExit status 3"}"#.into(),
        r#"{"k":"tool","id":"c1","name":"view","ok":true,"output":"读到的"}"#.into(),
        answer("", &[("shell", r#"{"command":"true"}"#)]),
        r#"{"k":"tool","id":"c0","name":"shell","ok":true,"output":"没有输出"}"#.into(),
        answer("看完了：\n\n```rust\nfn 甲() {}\n```\n", &[]),
        END.into(),
        user(r#""text":"整块交给模型的","typed":"/loop 5m 看看😀","woke":"t1","pace":"fixed""#),
        answer("开了。", &[]),
        END.into(),
        user(r#""text":"<scheduled-task id=\"t1\">\n到点看看\n</scheduled-task>\n","woke":"t1","pace":"fixed""#),
        answer("还没好", &[]),
        user(r#""text":"接着说","cut":true"#),
        answer("，再等等。", &[]),
        END.into(),
        r#"{"k":"compact","upto":16,"trigger":"clear","summary":"","before":0,"after":0,"at":1}"#.into(),
        user(r#""text":"看[图片 1]\u0007和\u001b贴的\n两行","images":[{"name":"图片 1","path":"/没有/图.png"}]"#),
        user(r#""text":"又补一句""#),
        answer("撤掉的回答", &[]),
        END.into(),
        r#"{"k":"withdraw","skip":[[19,21]]}"#.into(),
    ];
    let got = told("export-look", "标题\u{1b}[31m😀", &lines);
    let want = "\
# 标题😀

## 你

第一句，结尾是中文😀

- 列表

## 回答

好，先看看。

- 看看 · ls -la… · 退出码 3
- 查看 · /甲/乙.rs
- 执行命令 · true

看完了：

```rust
fn 甲() {}
```

## 你

/loop 5m 看看😀

## 回答

开了。

## 回答

- 循环 · 到点看看

还没好，再等等。

## 你

看[图片 1]和贴的
两行

又补一句
";
    assert_eq!(got, want, "\n{got}");
}

/// 结果里坏了的一行也占一个：后面那一步怎么结束的，不写到前面一步上。
#[test]
fn a_broken_result_still_belongs_to_its_step() {
    let calls = [("shell", r#"{"command":"echo 甲"}"#), ("shell", r#"{"command":"echo 乙😀"}"#)];
    let lines = [user(r#""text":"跑""#), answer("", &calls), r#"{"k":"tool","id":"c0","na"#.into(), r#"{"k":"tool","id":"c1","name":"shell","ok":false,"output":"Exit status 3"}"#.into(), END.into()];
    let got = told("export-broken", "坏", &lines);
    assert!(got.ends_with("- 执行命令 · echo 甲\n- 执行命令 · echo 乙😀 · 退出码 3\n"), "{got}");
}

/// 至多写 `room` 个字节的文件；记着一次最多写了多少。
struct Disk {
    room: usize,
    most: usize,
}

impl Disk {
    fn write(&mut self, b: &[u8]) -> i32 {
        self.most = self.most.max(b.len());
        let left = self.room.checked_sub(b.len());
        self.room = left.unwrap_or(self.room);
        if left.is_some() { 0 } else { sys::EIO }
    }
}

/// 很长的一句、很多行，都是一块一块写的；写不进去了就停，原因照系统说的。
#[test]
fn a_long_session_goes_out_in_blocks() {
    let long = "很长的一段😀，".repeat(200_000);
    let mut lines = vec![user(&format!(r#""text":"{long}""#)), answer(&long, &[("shell", &format!(r#"{{"command":"echo {long}"}}"#))]), r#"{"k":"tool","id":"c0","name":"shell","ok":true,"output":"好"}"#.into(), END.into()];
    for i in 0..20_000 {
        lines.extend([user(&format!(r#""text":"第 {i} 句""#)), answer("好😀", &[]), END.into()]);
    }
    let path = fsx::test_dir("export-long").join("log.jsonl");
    std::fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    let log = Log::open(&path, &mut Enc::meter(false)).unwrap();
    let mut to = Disk { room: usize::MAX, most: 0 };
    let n = export(&log, "长", 0, &mut |b| to.write(b)).unwrap();
    assert!(n > 2 * long.len() as u64 && usize::MAX - to.room == n as usize && to.most <= BLOCK + CHUNK, "{n}、{}", to.most);
    let mut full = Disk { room: 100_000, most: 0 };
    assert_eq!(export(&log, "长", 0, &mut |b| full.write(b)), Err(fsx::strerror(sys::EIO)));
    assert!(full.room < 100_000);
    // 导出到一半，日志在外面被截短了：不当成写完了。
    std::fs::File::options().write(true).open(&path).unwrap().set_len(1 << 20).unwrap();
    assert!(export(&log, "长", 0, &mut |_| 0).is_err());
}
