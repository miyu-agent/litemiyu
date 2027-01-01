use super::*;
use crate::base::fsx::test_dir;
use crate::base::opt::Back;
use crate::core::api::Enc;
use crate::core::opt;

/// 清单写出来（解了转义）。`block` 是每次读多少，`room` 是每次拿走多少：都不许改变写出来的字。
fn wrote(log: &Log, fold: Fold, block: usize, room: usize) -> String {
    let (mut list, mut out) = (List::new(fold), Vec::new());
    loop {
        while !list.give(room, &mut out) {}
        let Some((row, off)) = list.want(log) else { break };
        let mut b = vec![0; block.min(log.line_len(row) - off as usize)];
        let n = log.read_part(row, off as usize, &mut b);
        list.feed(log, &b[..n]);
    }
    while !list.give(room, &mut out) {}
    let raw = format!("\"{}\"", String::from_utf8(out).unwrap());
    // `valid` 不管字符串里的控制字符，供应商那边是要拒的。
    assert!(json::valid(&raw) && raw.bytes().all(|b| b >= b' '), "{raw}");
    let mut s = String::new();
    json::root(&raw).unwrap().unescape_into(&mut s);
    s
}

fn write(log: &Log, fold: Fold) -> String {
    let one = wrote(log, fold, FEED, usize::MAX);
    for (block, room) in [(1, 1), (2, 7), (3, 100), (13, 4096), (61, 3)] {
        assert_eq!(wrote(log, fold, block, room), one, "block={block} room={room}");
    }
    one
}

fn log(name: &str, lines: &[&str]) -> Log {
    let path = test_dir(name).join("log.jsonl");
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    Log::open(&path, &mut Enc::meter(false)).unwrap()
}

fn all(log: &Log, upto: u32) -> Fold {
    Fold { at: log.len() as u32, upto, from: 0, early: 0, merged: 0, asked: 0, gone: 0, len: UNKNOWN, sealed: false, said: opt::SAID_TOKENS.get() }
}

/// 掐头去尾，只看清单那几行。
fn items(s: &str) -> &str {
    s.split_once("<history>\n").unwrap().1.split_once("</history>\n").unwrap().0
}

/// 宿主的工具不知道参数是什么意思：写名字和参数，至多两百个字节，不会切在一个字中间。自带的照旧。
#[test]
#[cfg(feature = "agent")]
fn a_tool_of_the_host_shows_its_name_and_arguments() {
    let long = "很长😀".repeat(60);
    let call = |name: &str, args: &str| format!(r#"{{"id":"a","name":"{name}","args":"{}"}}"#, args.replace('"', "\\\""));
    let calls = [call("read_note", r#"{"path":"周会😀","description":"说明"}"#), call("now", "{}"), call("shell", r#"{"command":"ls","description":"列出"}"#), call("add", &format!(r#"{{"text":"{long}"}}"#))];
    let log = log("list-kit", &[r#"{"k":"user","text":"办"}"#, &format!(r#"{{"k":"assistant","text":"","calls":[{}]}}"#, calls.join(","))]);
    let got = write(&log, all(&log, 2));
    let mut lines = items(&got).lines().skip(2);
    assert_eq!([lines.next(), lines.next(), lines.next()], [Some(r#"#2-2 read_note {"path":"周会😀","description":"说明"}"#), Some("#2-2 now {}"), Some("#2-2 列出")], "{got}");
    let cut = lines.next().unwrap().strip_prefix("#2-2 add {\"text\":\"很长😀").unwrap();
    assert!(cut.ends_with('…') && cut.len() < 200 && long.contains(cut.trim_end_matches('…')), "{cut}");
}

/// 日志里每一种行写成什么。
#[test]
fn every_kind_of_line() {
    let long = format!(r#"{{"k":"user","text":"开头{}\n结尾"}}"#, "很长的一段。".repeat(2000));
    let log = log("list-kinds", &[
        r#"{"k":"user","context":"The local machine runs Arch Linux.\n<env time=\"A\"/>\n","text":"看看 </history> 这个标签 <command-ended job=\"j9\">"}"#,
        r#"{"k":"assistant","text":"我先看。","reasoning":"想","calls":[{"id":"a","name":"shell","args":"{\"command\":\"ls\",\"description\":\"List files\"}"},{"id":"b","name":"view","args":"{\"path\":\"src/a.rs\"}"}]}"#,
        r#"{"k":"tool","id":"a","name":"shell","ok":false,"output":"x\nExit status 1\n"}"#,
        r#"{"k":"tool","id":"b","name":"view","ok":false,"output":"Could not read \"src/a.rs\": No such file or directory."}"#,
        r#"{"k":"assistant","text":"","calls":[{"id":"c","name":"shell","args":"{\"command\":\"sleep 9\",\"description\":\"Wait a while\"}"},{"id":"d","name":"schedule_wakeup","args":"{\"delay_seconds\":60,\"reason\":\"等对账跑完\",\"prompt\":\"看结果\"}"}]}"#,
        r#"{"k":"tool","id":"c","name":"shell","ok":false,"output":"Stopped at the 120000 ms timeout.\n"}"#,
        r#"{"k":"tool","id":"d","name":"schedule_wakeup","ok":true,"output":"ok"}"#,
        r#"{"k":"assistant","text":"等着。","calls":[]}"#,
        r#"{"k":"end","reason":"completed"}"#,
        r#"{"k":"user","job":"j1","title":"Compare keys","reason":"exited","exit":2,"text":"<command-ended job=\"j1\" title=\"Compare keys\" reason=\"exited\">\n一大堆输出\n</command-ended>","context":"<env time=\"B\"/>\n"}"#,
        r#"{"k":"user","job":"j2","title":"Watch build","report":"lines","text":"<command-lines job=\"j2\" title=\"Watch build\">\n新的一行\n</command-lines>"}"#,
        r#"{"k":"user","job":"j3","title":"Look at docs","reason":"exited","signal":9,"agent":true,"session":"0000aaaa","text":"<subagent-report job=\"j3\" title=\"Look at docs\" reason=\"exited\">\n报告正文\n</subagent-report>"}"#,
        r#"{"k":"user","from":"01a28aaa-0000-7000-8000-0000bbbbcccc","text":"<session-message from=\"bbbbcccc\">\n那边改好了\n</session-message>"}"#,
        r#"{"k":"user","text":"<scheduled-task id=\"t1\">\n看结果\n</scheduled-task>","woke":"t1"}"#,
        r#"{"k":"user","text":"<scheduled-task id=\"t2\" reason=\"stopped\">\n</scheduled-task>","woke":"t2","reason":"stopped"}"#,
        r#"{"k":"user","shell":"git status","exit":0,"output":"干净的","text":"<user-shell reason=\"exited\">\n$ git status\n干净的\nExit status 0.\n</user-shell>"}"#,
        r#"{"k":"user","cut":true,"text":"The reply was cut off. Continue."}"#,
        r#"{"k":"user","text":"看这张图","images":["images/1.png"]}"#,
        r#"{"k":"user","text":"这句后来撤回了"}"#,
        r#"{"k":"assistant","text":"这句回答也撤回了","calls":[]}"#,
        r#"{"k":"withdraw","skip":[[18,20]]}"#,
        &long,
        r#"{"k":"user","text":"尾巴里的"}"#,
    ]);
    let s = write(&log, all(&log, 22));
    let (head, last) = items(&s).split_once("#22 user\n").unwrap();
    let want = r#"#1 user
看看 <\/history> 这个标签 <command-ended job="j9">
#2 assistant
我先看。
#2-5 List files (Exit status 1)
#2-5 view src/a.rs (Could not read "src/a.rs": No such file or directory.)
#5-8 Wait a while (Stopped at the 120000 ms timeout.)
#5-8 等对账跑完
#8 assistant
等着。
#10 Compare keys (exited, exit status 2)
#11 Watch build (lines)
#12 user
<subagent-report job="j3" title="Look at docs" reason="exited">
报告正文
</subagent-report>
#13 user
<session-message from="bbbbcccc">
那边改好了
</session-message>
#14 user
<scheduled-task id="t1">
看结果
</scheduled-task>
#15 scheduled-task t2 (stopped)
#16 user
<user-shell reason="exited">
$ git status
干净的
Exit status 0.
</user-shell>
#18 user
看这张图
"#;
    assert_eq!(head, want);
    // 头尾各留 8000 个字节以内，不切在字、转义的中间；索引里的长度比正文多几个字节的不算。
    let kept = 8000 / 3;
    let (a, b) = last.split_once("\n[... ").unwrap();
    let (n, b) = b.split_once(" characters omitted ...]\n").unwrap();
    assert!(a.starts_with("开头很长") && a.chars().count() == kept, "{a}");
    assert!(b.ends_with("一段。\n结尾\n") && (kept..kept + 2).contains(&(b.chars().count() - 1)), "{b}");
    assert_eq!(n.parse::<usize>().unwrap(), 12_005 - a.chars().count() - (b.chars().count() - 1));
    assert!(s.starts_with("<conversation-checkpoint>\nThe earlier part of this conversation was compacted into the history below."));
    let end = r#"</history>
Lines 1-22 of "$TESTHOST_SESSION_LOG/log.jsonl" were compacted. The numbers above are its lines. What each command printed is only there. Read them back when a detail you need is not above, for example with sed -n 5,8p.
Carry on from where the history leaves off, without redoing work it records as done.
</conversation-checkpoint>
"#;
    assert!(s.ends_with(end), "{s}");
}

/// 没说完的那一轮里到了点的：同一个的只留最后一次的原文，要换掉的几行以后又来的不算；说完了的都只留一行。
#[test]
fn only_the_last_round_of_each_keeps_its_words() {
    let came = |n: usize, say: &str| format!(r#"{{"k":"user","text":"<scheduled-task id=\"t{n}\">\n{say}\n</scheduled-task>","woke":"t{n}"}}"#);
    let rows = [came(1, "早先"), r#"{"k":"end","reason":"completed"}"#.into(), came(1, "头一次"), came(2, "另一个😀"), came(1, "第二次"), came(1, "以后的")];
    let log = log("list-rounds", &rows.each_ref().map(|r| &**r));
    let kept = |n: usize, id: usize, say: &str| format!("#{n} user\n<scheduled-task id=\"t{id}\">\n{say}\n</scheduled-task>\n");
    let line = |n: usize| format!("#{n} scheduled-task t1\n");
    let s = write(&log, all(&log, 5));
    assert_eq!(items(&s), [line(1), line(3), kept(4, 2, "另一个😀"), kept(5, 1, "第二次")].concat());
    assert_eq!(items(&write(&log, all(&log, 4))), [line(1), kept(3, 1, "头一次"), kept(4, 2, "另一个😀")].concat());
}

#[test]
fn a_line_written_after_the_compaction_changes_nothing() {
    let mut lines = vec![
        r#"{"k":"user","text":"开工"}"#,
        r#"{"k":"assistant","calls":[{"id":"a","name":"shell","args":"{\"description\":\"看😀\"}"}]}"#,
        r#"{"k":"tool","id":"a","name":"shell","ok":true,"output":"x"}"#,
    ];
    let before = log("list-later-1", &lines);
    let fold = all(&before, 3);
    let one = write(&before, fold);
    assert_eq!(items(&one), "#1 user\n开工\n#2-3 看😀\n");
    lines.push(r#"{"k":"assistant","text":"后来的😀"}"#);
    let after = log("list-later-2", &lines);
    assert_eq!(write(&after, fold), one);
    // 压的那一刻就在尾巴里的下一条回答算数。
    assert_eq!(items(&write(&after, all(&after, 3))), "#1 user\n开工\n#2-4 看😀\n");
}

/// 提前写出的收尾标签藏在哪都要拆开；像标签又不是的不动；全是空白的回答不写。
#[test]
fn closing_tags_are_defused_wherever_they_are() {
    let gap = " ".repeat(3000);
    let user = format!(r#"{{"k":"user","text":"\n<</HISTORY></summary ></his tory>{gap}中</conversation-checkpoint\n<"}}"#);
    let log = log("list-tags", &[
        &user,
        r#"{"k":"assistant","text":" \n","calls":[{"id":"a","name":"没有参数😀","args":""},{"id":"b","name":"shell","args":"{\"command\":\"</history>\",\"description\":\"\\ud83d\\ude00</history>\\n\"}"}]}"#,
        r#"{"k":"assistant","reasoning":"想</history>","text":"\n\n说\\n完\\"}"#,
        r#"{"k":"user","text":""}"#,
        r#"{"k":"user","text":"</histor"}"#,
    ]);
    let want = format!("#1 user\n\n<<\\/HISTORY><\\/summary ></his tory>{gap}中<\\/conversation-checkpoint\n<\n#2-3 没有参数😀\n#2-3 😀<\\/history>\n#3 assistant\n\n\n说\\n完\\\n#4 user\n\n#5 user\n</histor\n");
    let s = write(&log, all(&log, 5));
    assert_eq!(items(&s), want);
}

/// 结果照先后对上调用，坏了的一行也占一个。没成功的说法是输出的最后一行；输出再长也只读那一行的末尾。
#[test]
fn a_failure_goes_to_its_own_call() {
    let long = format!(r#"{{"k":"tool","id":"c","ok":false,"output":"{}\n说\\n到\"这\\\\\nExit status 3\n\n{}","at":1797931695031}}"#, "错😀\\n".repeat(400), shell::LEFT.trim_end());
    let endless = format!(r#"{{"k":"tool","id":"e","ok":false,"output":"{} 末尾😀","at":1}}"#, "长".repeat(300));
    let log = log("list-faults", &[
        r#"{"k":"assistant","calls":[{"id":"a","name":"一"},{"id":"b","name":"二"},{"id":"c","name":"三"},{"id":"d","name":"四"},{"id":"e","name":"五"},{"id":"f","name":"六"},{"id":"g","name":"七"}]}"#,
        r#"{"k":"tool","id":"a","ok":true,"output":"Exit status 1\n"}"#,
        "坏行",
        &long,
        r#"{"k":"tool","id":"d","ok":false,"output":"","at":1}"#,
        &endless,
        r#"{"k":"tool","id":"f","ok":false,"output":"最后\\n是\"引号\"\\","images":[{"path":"\"output\""}],"at":1}"#,
        r#"{"k":"end","reason":"completed"}"#,
        r#"{"k":"assistant","calls":[{"id":"a","name":"八"}]}"#,
    ]);
    let want = "#1-9 一\n#1-9 二\n#1-9 三 (Exit status 3)\n#1-9 四\n#1-9 五 (@ 末尾😀)\n#1-9 六 (最后\\n是\"引号\"\\)\n#1-9 七\n#9-9 八\n";
    let s = write(&log, all(&log, 9));
    let (a, b) = items(&s).split_once("五 (").unwrap();
    let rest = b.trim_start_matches('长');
    assert!((70..90).contains(&((b.len() - rest.len()) / 3)), "{s}");
    assert_eq!(format!("{a}五 (@{rest}"), want);
}

/// 思考很长的，从它的末尾读起：写出来的和从行首读的一样。
#[test]
fn a_long_thought_is_skipped() {
    let think = "想很久，结尾是表情😀".repeat(400);
    let log = log("list-thought", &[
        &format!(r#"{{"k":"assistant","reasoning":"{think}","text":"说😀","calls":[{{"id":"a","name":"一"}}]}}"#),
        &format!(r#"{{"k":"assistant","reasoning":"{think}","calls":[{{"id":"a","name":"view","args":"{{\"path\":\"文件😀\"}}"}},{{"id":"b","name":"二"}}]}}"#),
    ]);
    assert_eq!(items(&write(&log, all(&log, 2))), "#1 assistant\n说😀\n#1-2 一\n#2-2 view 文件😀\n#2-2 二\n");
    let mut list = List::new(all(&log, 2));
    let mut read = 0;
    while let Some((row, off)) = list.want(&log) {
        let mut b = vec![0; FEED];
        let n = log.read_part(row, off as usize, &mut b);
        read += n;
        list.feed(&log, &b[..n]);
    }
    assert!(read < 400, "{read}");
}

#[test]
fn how_much_of_a_long_message_stays_is_an_option() {
    let _back = Back;
    assert!(crate::base::opt::set(&opt::TABLE, "compaction.said_tokens", "100").is_ok());
    let long = "a".repeat(1000);
    // 掐的只有它：后面的回答、不长的话都照写。带着环境事实的，头照样留满，尾少留那几个字节。
    let log = log("list-said", &[
        &format!(r#"{{"k":"user","text":"{long}\n<end>"}}"#),
        &format!(r#"{{"k":"assistant","text":"{long}😀"}}"#),
        r#"{"k":"user","text":"短的😀"}"#,
        &format!(r#"{{"k":"user","context":"{}\n","text":"{}"}}"#, "事".repeat(99), "b".repeat(300)),
    ]);
    let s = write(&log, all(&log, 4));
    let mut rest = items(&s);
    let mut take = |head: &str| {
        let (a, b) = rest.split_once(head).unwrap();
        rest = b;
        a.to_string()
    };
    assert_eq!(take("#1 user\n"), "");
    let (a, n) = (take("\n[... "), take(" characters omitted ...]\n"));
    let b = take("\n#2 assistant\n");
    assert_eq!((a.len(), n.parse::<usize>().unwrap() + a.len() + b.len()), (200, 1006));
    assert!((190..=200).contains(&b.len()) && b.ends_with("a\n<end>"), "{b}");
    assert_eq!(take("\n#4 user\n"), format!("{long}😀\n#3 user\n短的😀"));
    assert_eq!(rest, format!("{}\n[... 100 characters omitted ...]\n\n", "b".repeat(200)));
    // 压过以后再改，已经压过的不变：长度已经数好了，前缀缓存也还在。
    let fold = all(&log, 3);
    let want = write(&log, fold);
    assert!(crate::base::opt::set(&opt::TABLE, "compaction.said_tokens", "4000").is_ok());
    assert_eq!(write(&log, fold), want);
    assert_ne!(write(&log, all(&log, 3)), want);
}

/// 换到哪：末尾留下的不超过预算，回答和它的结果不拆开，没说完的一轮（打断、出错的也算）一行都不换。
#[test]
fn where_to_cut() {
    let word = "字😀".repeat(20);
    let user = format!(r#"{{"k":"user","text":"{word}"}}"#);
    let call = format!(r#"{{"k":"assistant","text":"{word}","calls":[{{"id":"a","name":"一"}}]}}"#);
    let tool = format!(r#"{{"k":"tool","id":"a","ok":true,"output":"{}"}}"#, word.repeat(20));
    let say = format!(r#"{{"k":"assistant","text":"{word}"}}"#);
    let (end, stop) = (r#"{"k":"end","reason":"completed"}"#, r#"{"k":"end","reason":"interrupted"}"#);
    let turn = [&user[..], &call, &tool, &say];
    let log = log("list-cut", &[&turn[..], &[end], &turn, &[end], &turn, &[stop, &user, &call]].concat());
    let e = log.entries();
    assert_eq!(done(e), 10);
    let cut = |old, most, tail| Fold::next(e, old, most, tail, &[]).map(|f| (f.from, f.merged, f.upto, f.at));
    // 留下的装不下没说完的一轮：换到它的开头。
    for tail in [0, 1, 600] {
        assert_eq!(cut(None, 10, tail), Some((0, 0, 10, 17)), "{tail}");
    }
    // 每一种预算：留下的不超过它，再往前一处就超过了，头一行是一句话或者一条回答。
    let mut seen = Vec::new();
    for tail in 0..6000 {
        let Some((0, 0, upto, 17)) = cut(None, 10, tail) else {
            assert!(e.iter().map(|e| e.enc as u64).sum::<u64>() <= tail as u64 * 4, "{tail}");
            continue;
        };
        let size = |from: u32| e[from as usize..].iter().map(|e| e.enc as u64).sum::<u64>();
        assert!(upto == 10 || size(upto) <= tail as u64 * 4, "{tail}");
        let before = (0..upto).rev().find(|&i| matches!(e[i as usize].kind, log::USER | log::ASSISTANT)).unwrap();
        assert!(size(before) > tail as u64 * 4, "{tail} {upto}");
        if seen.last() != Some(&upto) {
            seen.push(upto);
        }
    }
    assert_eq!(seen, [10, 8, 6, 5, 3, 1]);
    // 上一次换过的不再看，清单的开头照旧；没有新的就不压。
    let old = |upto| Some(Fold { at: 5, upto, from: 2, early: 0, merged: 4, asked: 0, gone: 1, len: 0, sealed: false, said: 0 });
    assert_eq!(cut(old(5), 10, 0), Some((2, 4, 10, 17)));
    assert_eq!((cut(old(10), 10, 0), cut(old(5), 10, 6000), cut(None, 0, 0)), (None, None, None));
    // 只剩一个没有字的结尾。
    assert_eq!(cut(old(9), 10, 0), None);
    assert_eq!((done(&[]), Fold::next(&[], None, 0, 0, &[])), (0, None));
}

/// 没有写标题的（空的、全是空白的一样）写命令的第一行，跳过空行；标题里的换行写成空格；太长的截断，末尾写 `…`，不切在一个字中间。
#[test]
fn a_call_without_a_title_shows_its_command() {
    let title = |args: String| {
        let mut raw = Vec::new();
        json::esc(&args, &mut raw);
        let call = format!(r#"{{"k":"assistant","calls":[{{"id":"a","name":"shell","args":{}}}]}}"#, String::from_utf8(raw).unwrap());
        let log = log("list-untitled", &[r#"{"k":"user","text":"开工"}"#, &call, r#"{"k":"tool","id":"a","name":"shell","ok":true,"output":"x"}"#]);
        let s = write(&log, all(&log, 3));
        items(&s).strip_prefix("#1 user\n开工\n#2-3 ").unwrap().strip_suffix('\n').unwrap().to_owned()
    };
    let of = |command: &str, more: &str| title(format!(r#"{{"command":"{command}"{more}}}"#));
    let first = r"\n  \t\n  cargo test --all \\\n  | tail \ud83d\ude00\n";
    for more in ["", r#","description":"""#, r#","description":" \n\t \u3000""#, r#","run_in_background":true"#] {
        assert_eq!(of(first, more), r"cargo test --all \", "{more}");
    }
    assert_eq!(title(format!(r#"{{"description":" ","command":"{first}"}}"#)), r"cargo test --all \");
    // 一条命令都没有的还是工具的名字。
    assert_eq!((of(r" \n ", ""), title("{}".into())), ("shell".into(), "shell".into()));
    // 写了标题的照写，换行写成空格；命令再长、在前在后都压不过它。
    let long = "echo 很长的命令😀; ".repeat(400);
    assert_eq!(of(&long, r#","description":"\n 跑\n测试\r\n😀 \n""#), "跑 测试  😀");
    assert_eq!(title(format!(r#"{{"description":"跑\u0020测试","command":"{long}"}}"#)), "跑 测试");
    // 命令的第一行至多 200 个字节，标题至多 1024 个；正好这么长的不写 `…`。
    let cut = |s: String, most: usize| {
        let kept = s.strip_suffix('…').unwrap_or_else(|| panic!("{s}"));
        assert!((most - 3..=most).contains(&kept.len()) && long.starts_with(kept), "{} {kept}", kept.len());
    };
    cut(of(&long, ""), 200);
    cut(of(&(long.clone() + r"\n第二行"), ""), 200);
    cut(title(format!(r#"{{"command":"ls","description":"{long}"}}"#)), 1024);
    for (n, more) in [(200, ""), (201, "…")] {
        assert_eq!(of(&("a".repeat(n) + r"\nb"), ""), "a".repeat(200) + more);
    }
    for (n, more) in [(1024, ""), (1025, "…")] {
        assert_eq!(of("ls", &format!(r#","description":"{}""#, "a".repeat(n))), "a".repeat(1024) + more);
    }
}

/// 命令运行时插的话落在调用和结果中间（旧版写的）：没成功的还记在那次调用后面，留下的一段也不从这样的一句话开头。
#[test]
fn a_message_between_a_call_and_its_results() {
    let log = log("list-between", &[
        r#"{"k":"user","text":"开工"}"#,
        r#"{"k":"assistant","calls":[{"id":"a","name":"shell","args":"{\"description\":\"编译😀\"}"},{"id":"b","name":"shell","args":"{\"description\":\"跑测试\"}"}]}"#,
        r#"{"k":"tool","id":"a","name":"shell","ok":true,"output":"x"}"#,
        r#"{"k":"user","text":"先停一下😀"}"#,
        r#"{"k":"tool","id":"b","name":"shell","ok":false,"output":"y\nExit status 1\n"}"#,
        r#"{"k":"user","text":"还有"}"#,
        r#"{"k":"assistant","text":"好。"}"#,
        r#"{"k":"end","reason":"completed"}"#,
    ]);
    let want = "#1 user\n开工\n#2-7 编译😀\n#2-7 跑测试 (Exit status 1)\n#4 user\n先停一下😀\n#6 user\n还有\n#7 assistant\n好。\n";
    assert_eq!(items(&write(&log, all(&log, 8))), want);
    let mut seen: Vec<u32> = (0..200).filter_map(|tail| Fold::next(log.entries(), None, 8, tail, &[])).map(|f| f.upto).collect();
    seen.dedup();
    assert_eq!(seen, [8, 6, 5, 1]);
}

/// 只留头尾的一句话，数省了几个字用过的草稿不混进后面那条命令的标题：头尾比一块短的时候才碰得到，长短都试。
#[test]
fn a_shortened_message_leaves_nothing_for_the_next_call() {
    for n in 30..90 {
        let log = log(&format!("list-short-{n}"), &[
            &format!(r#"{{"k":"user","text":"{}"}}"#, "省掉的字\\n".repeat(n)),
            r#"{"k":"assistant","calls":[{"id":"a","name":"shell","args":"{\"command\":\"ls\",\"description\":\"看看😀\"}"}]}"#,
            r#"{"k":"tool","id":"a","ok":true,"output":""}"#,
            r#"{"k":"end","reason":"completed"}"#,
        ]);
        let s = write(&log, Fold { said: 100, ..all(&log, 4) });
        assert!(items(&s).ends_with("\n#2-3 看看😀\n"), "{n} {s}");
    }
}

/// 一条没成功的结果末尾读到的那一截里，哪一段是最后一行。
#[test]
fn the_last_line_of_a_failure() {
    let of = |s: &str| String::from_utf8(fault(s.as_bytes()).to_vec()).unwrap();
    for (tail, want) in [
        (r#"","ok":false,"output":"甲\n乙\nExit status 1\n","at":17}"#, "Exit status 1"),
        (r#","output":"只有一行😀","at":1}"#, "只有一行😀"),
        (r#","output":"","at":1}"#, ""),
        (r#","output":"\n\n","at":1}"#, ""),
        (r#","output":"中间空着\n\n\n最后，结尾是中文","at":1}"#, "最后，结尾是中文"),
        // 反斜杠自己转义了的不是换行；引号也不是结尾。
        (r#","output":"C:\\new\\n \"引号\"","at":1}"#, r#"C:\\new\\n \"引号\""#),
        // 输出长的，这一截从中间切：切在转义、一个字中间都行。
        (r#"n前一行的末尾\nExit status 3\n","at":1}"#, "Exit status 3"),
        (r#"\nExit status 4\n","at":1}"#, "Exit status 4"),
        (r#"\"还是同一行\n( status 5)\n","at":1}"#, "( status 5)"),
    ] {
        assert_eq!(of(tail), want, "{tail}");
    }
    // 切在键的中间：剩下的半个键不算输出。
    for k in 1..10 {
        assert_eq!(of(&format!("{}Exit status 1\\n\",\"at\":1}}", &"\"output\":\""[k..])), "Exit status 1", "{k}");
    }
    let cut = "一😀".as_bytes();
    for k in 1..cut.len() {
        assert_eq!(fault(&[&cut[k..], br#"\nStopped by signal 9\n"}"#].concat()), b"Stopped by signal 9", "{k}");
    }
    // 状态后面另加的那几句不要。
    let more = [shell::LEFT, shell::LOST].map(|said| said.replace('\n', r"\n").replace('"', "\\\""));
    for more in [more[0].clone(), more[1].clone(), more.concat()] {
        assert_eq!(of(&format!(r#","output":"字\nExit status 1\n{more}","at":1}}"#)), "Exit status 1", "{more}");
    }
}

/// 和实验的 `slog.py` 比：`YUJIAN_LIST_LOG` 是一份日志，`YUJIAN_LIST_FOLD` 是「压掉前几行 只看前几行」，写出来的放进 `YUJIAN_LIST_OUT`。
#[test]
#[ignore = "要一份不进仓库的真会话"]
fn print_the_list_of_a_real_log() {
    let var = |k: &str| std::env::var(k).unwrap();
    let log = Log::open(var("YUJIAN_LIST_LOG").as_ref(), &mut Enc::meter(false)).unwrap();
    let fold: Vec<u32> = var("YUJIAN_LIST_FOLD").split(' ').map(|n| n.parse().unwrap()).collect();
    std::fs::write(var("YUJIAN_LIST_OUT"), write(&log, Fold { upto: fold[0], at: fold[1], from: 0, early: 0, merged: 0, asked: 0, gone: 0, len: UNKNOWN, sealed: false, said: opt::SAID_TOKENS.get() })).unwrap();
}

/// 没说完的一轮自己的摘要还带着时又压一次（只换标题）：重开以后读回来的，和压的那一刻记着的一样。
#[test]
fn a_summary_carried_over_is_read_back_the_same() {
    let lines = [
        r#"{"k":"user","text":"第一句"}"#,
        r#"{"k":"assistant","text":"答一"}"#,
        r#"{"k":"end","reason":"completed"}"#,
        r#"{"k":"user","text":"第二句"}"#,
        r#"{"k":"assistant","text":"","calls":[{"id":"a","name":"shell","args":"{\"command\":\"ls\"}"}]}"#,
        r#"{"k":"tool","id":"a","name":"shell","ok":true,"output":"甲"}"#,
        r#"{"k":"compact","upto":3,"trigger":"auto","list":1,"early":0,"merged":0,"gone":0,"context":"","summary":""}"#,
        r#"{"k":"early","upto":3,"summary":"最早几轮😀"}"#,
        r#"{"k":"compact","upto":6,"trigger":"auto","list":4,"early":9,"merged":8,"gone":0,"context":"","summary":"没说完的一轮😀"}"#,
        r#"{"k":"assistant","text":"","calls":[{"id":"b","name":"shell","args":"{\"command\":\"pwd\"}"}]}"#,
        r#"{"k":"tool","id":"b","name":"shell","ok":true,"output":"乙"}"#,
    ];
    let old = Fold::at(&log("list-carry", &lines), 8).unwrap();
    assert_eq!((old.from, old.early, old.merged), (3, 9, 8));
    let one = log("list-carry", &lines);
    let now = Fold::next(one.entries(), Some(old), 11, 0, &[]).unwrap();
    // 压缩那一行照 `Core::fold` 写的。
    let head = format!(r#"{{"k":"compact","upto":{},"trigger":"auto","list":{},"early":{},"merged":{},"gone":{},"context":"","summary":""}}"#, now.upto, now.from + 1, now.early, now.merged, now.gone);
    let mut lines = lines.to_vec();
    lines.push(&head);
    let two = log("list-carry", &lines);
    let back = Fold::at(&two, 11).unwrap();
    let (a, b) = (write(&two, now), write(&two, back));
    assert!(a.contains("最早几轮") && a.contains("没说完的一轮"), "{a}");
    assert_eq!(a, b, "{head}");
}
