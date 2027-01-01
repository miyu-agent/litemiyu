//! 人自己运行的命令（`!`，见 `timeline/bang.rs`）在正文里画成什么样：跑着的、跑完的，固定在顶上的，一轮用了多久。
use super::*;

/// 日志里的一条命令：`tail` 是怎么结束的那几格。
fn ran(cmd: &str, output: &str, tail: &str) -> String {
    let text = format!("<user-shell reason=\"exited\">\n$ {cmd}\n{output}Exit status 0.\n</user-shell>\n");
    format!(r#"{{"k":"user","context":"事实\n","text":"{}","shell":"{}",{tail},"output":"{}","at":61000}}"#, esc(&text), esc(cmd), esc(output))
}

fn doc(lines: &[&str]) -> Vec<String> {
    whole_doc(&Log(lines.iter().map(|l| l.to_string()).collect(), false, 0), &|_| {})
}

/// 一屏里正在跑 `cmd` 的样子。
fn running(v: &mut View, log: &Log, cmd: &'static str, h: u16) -> Vec<String> {
    log.with(|s| {
        s.bang = Some(cmd);
        s.busy = true;
        painted(v, s, &Geo::flush(60, h + 5), h)
    })
}

/// 命令一行，下面是洗过的输出，末行是退出码和用时；几行的命令、折下来的行缩两格。没有输出的不说。
#[test]
fn a_finished_command_shows_what_it_printed_and_how_it_ended() {
    let one = ran("ls -la\necho 完😀", "a.txt\n\x1b[31m红\x1b[0m\n进度 1\r进度 2\n\n\n", r#""exit":0,"ms":1234"#);
    assert_eq!(doc(&[&one]), ["┃", "┃ ! ls -la", "┃   echo 完😀", "┃ a.txt", "┃ 红", "┃ 进度 2", "┃ 退出码 0 · 1.2s", "┃"]);
    let long = ran(&"长".repeat(30), "", r#""exit":3,"ms":40"#);
    let rows = doc(&[&long]);
    assert_eq!(rows.len(), 5);
    assert!(rows[1].starts_with("┃ ! 长") && rows[2].starts_with("┃   长") && rows[3] == "┃ 退出码 3 · 0.0s", "{rows:?}");
}

/// 被信号结束的、被打断的（没有输出时说一声）、旧版里到了时限的和它退出时没跑完的。
#[test]
fn how_a_command_ended_is_said_in_words() {
    let end = |tail: &str, output: &str| {
        let rows = doc(&[&ran("make", output, tail)]);
        assert_eq!((&*rows[0], &*rows[1], rows.last().unwrap().as_str()), ("┃", "┃ ! make", "┃"));
        rows[2..rows.len() - 1].to_vec()
    };
    assert_eq!(end(r#""signal":9,"ms":65000"#, "到一半😀\n"), ["┃ 到一半😀", "┃ 信号 9 · 1m 05s"]);
    assert_eq!(end(r#""signal":9,"ms":10,"reason":"interrupted""#, "  \n"), ["┃ 没有输出", "┃ 已中断"]);
    assert_eq!(end(r#""signal":9,"ms":10,"reason":"interrupted""#, "有的\n"), ["┃ 有的", "┃ 已中断"]);
    assert_eq!(end(r#""ms":10,"reason":"timed_out""#, ""), ["┃ 运行超时，已中断"]);
    assert_eq!(end(r#""reason":"aborted""#, ""), ["┃ mi 已退出"]);
}

/// 很长的输出留头尾各十行，中间写省略了几行；行数照折好的算。一条里有几万行的也只留这么多。
#[test]
fn a_long_output_keeps_both_ends() {
    let _back = opt::Back;
    let rows = |n: usize| {
        let out: String = (1..=n).map(|i| format!("第{i}行😀\n")).collect();
        doc(&[&ran("seq", &out, r#""exit":0,"ms":10"#)])
    };
    assert_eq!(rows(20).len(), 24);
    let got = rows(21);
    assert_eq!((got.len(), &*got[11], &*got[12], &*got[13], &*got[22]), (25, "┃ 第10行😀", "┃ 已省略 1 行", "┃ 第12行😀", "┃ 第21行😀"));
    assert_eq!(rows(70_000).len(), 25);
    opt::SHELL_ROWS.set(1);
    assert_eq!(rows(4)[2..5], ["┃ 第1行😀", "┃ 已省略 2 行", "┃ 第4行😀"]);
}

/// 正在跑的画在末尾：最后十行输出，下面转圈，再下面没有单独转圈的一行。来了输出才重排，跑完换成日志里的那一条，下面才是等第一个字的那一行。
/// 往上翻过的停在原处，提示下面有新的。
#[test]
fn a_running_command_shows_its_latest_output_at_the_bottom() {
    let mut log = Log(vec![], true, 0);
    let mut v = View::new(SessionId(0));
    let up = |v: &mut View, title, text| tool_up(v, "", ToolStatus::InProgress, title, None, text);
    up(&mut v, Some("make 全部😀"), None);
    let spin = opt::ICON_SPINNER.text(tx::SPINNER).chars().next().unwrap();
    let foot = [format!("┃ {spin} 运行中"), "┃".into()];
    let rows = running(&mut v, &log, "make 全部😀", 30);
    assert_eq!(rows[..5], [&["┃".to_string(), "┃ ! make 全部😀".into()], &foot[..], &[String::new()]].concat());
    // 没有新输出的几帧不向核心读。
    let reads = RUN_READS.get();
    running(&mut v, &log, "make 全部😀", 30);
    assert_eq!(RUN_READS.get(), reads);
    let out: String = (1..=12).map(|i| format!("第{i}行😀\n")).collect();
    assert!(up(&mut v, None, Some(&out)));
    let rows = running(&mut v, &log, "make 全部😀", 30);
    assert_eq!((&*rows[2], &*rows[11], &rows[12..14]), ("┃ 第3行😀", "┃ 第12行😀", &foot[..]));
    assert!(rows[14..].iter().all(String::is_empty), "窗口还空着的，下面不再画一遍：{rows:?}");
    // 窄了照新的宽度折；窗口矮的跟着底部，翻上去的停住。
    let rows = log.with(|s| {
        s.bang = Some("make 全部😀");
        painted(&mut v, s, &Geo::flush(14, 35), 30)
    });
    assert!(rows[1].starts_with("┃ ! make") && rows[2].starts_with("┃   ") && rows[2].ends_with("😀"), "{rows:?}");
    let rows = running(&mut v, &log, "make 全部😀", 6);
    assert_eq!(rows, [&[9, 10, 11, 12].map(|n| format!("┃ 第{n}行😀")), &foot[..]].concat());
    log.with(|s| {
        s.bang = Some("make 全部😀");
        v.scroll_src(s, -100);
    });
    v.fresh = false;
    let rows = running(&mut v, &log, "make 全部😀", 6);
    assert_eq!((&*rows[1], &*rows[2]), ("┃ ! make 全部😀", "┃ 第3行😀"));
    up(&mut v, None, Some("又一行\n"));
    assert_eq!(running(&mut v, &log, "make 全部😀", 6)[1..3], ["┃ ! make 全部😀", "┃ 第4行😀"]);
    assert!(v.fresh);
    log.with(|s| {
        s.bang = Some("make 全部😀");
        v.scroll_src(s, 100);
    });
    // 跑完了：那一条进了日志，接着等第一个字。
    tool_up(&mut v, "", ToolStatus::Completed, None, None, Some("好了\n"));
    log.0.push(ran("make 全部😀", "好了\n", r#""exit":0,"ms":60000"#));
    let rows = screen(&mut v, &log, 60, 30);
    assert_eq!((v.own.is_some(), v.items.len()), (false, 1));
    assert_eq!(rows[..7], ["┃".to_string(), "┃ ! make 全部😀".into(), "┃ 好了".into(), "┃ 退出码 0 · 1m 00s".into(), "┃".into(), String::new(), spin.to_string()]);
    // 这一轮从命令开始跑算起：61 秒时写下来，跑了 60 秒，64 秒时说完。
    log.0.extend([asst("看到了。"), r#"{"k":"end","reason":"completed","at":64000}"#.into()]);
    log.1 = false;
    let rows = screen(&mut v, &log, 60, 30);
    assert!(rows.iter().any(|r| r.starts_with("  ▣ ") && r.contains(" · 1m 03s")), "{rows:?}");
}

/// 转圈字的快路径画出来的和重画整帧一样：只换「运行中」那一行。
#[test]
fn the_spinner_of_a_running_command_turns_without_a_whole_frame() {
    let log = Log(vec![USER.into(), ANSWER.into(), END.into()], true, 0);
    let mut v = View::new(SessionId(0));
    let (g, mut line) = (Geo::flush(60, 25), Line::new());
    let (mut whole, mut fast) = (Screen::default(), Screen::default());
    whole.reset(60, 20);
    fast.reset(60, 20);
    log.with(|s| {
        s.bang = Some("sleep 9");
        v.sync(s);
        v.draw_src(s, &mut whole, &g, (0, 20), 1, &mut line);
    });
    v.draw_spin(&mut fast, &g, 60, 1, &mut line);
    let (whole, fast) = (rows_of(&whole, 20), rows_of(&fast, 20));
    let turned: Vec<_> = (0..20).filter(|&y| !fast[y].is_empty()).collect();
    assert!(turned.len() == 1 && turned.iter().all(|&y| fast[y] == whole[y] && fast[y].contains(words::nth_char(opt::ICON_SPINNER.text(tx::SPINNER), 1))), "{fast:#?}\n{whole:#?}");
}

/// 固定在顶上的那句话写成 `! 命令`；输出很长、命令在读得到的那一块以外的也是。
#[test]
fn the_pinned_line_shows_the_command() {
    for n in [2, 3000] {
        let log = Log(vec![ran("ls 目录😀\necho 第二行", &"很长的输出\n".repeat(n), r#""exit":0,"ms":5"#), asst(&"一段😀\n\n".repeat(30)), END.into()], false, 0);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 10);
        log.with(|s| v.scroll_src(s, -3));
        assert_eq!(screen(&mut v, &log, 60, 10)[0], "┃ ! ls 目录😀", "{n}");
    }
}

/// 前一条刚跑完、还没有再画，等着的下一条就开始了：画的是下一条，不是前一条的命令和输出。
#[test]
fn the_next_command_does_not_wear_the_one_before_it() {
    let mut v = View::new(SessionId(0));
    let log = Log(Vec::new(), false, 0);
    let rows = running(&mut v, &log, "seq 40", 12);
    assert!(rows.iter().any(|r| r.contains("! seq 40")), "{rows:?}");
    v.update(&Update::ToolCallUpdate { id: "", status: ToolStatus::Completed, title: None, raw_input: None, delta: None, text: Some("40\n") });
    let rows = running(&mut v, &log, "make 测试😀", 12);
    assert!(rows.iter().any(|r| r.contains("! make 测试😀")) && !rows.iter().any(|r| r.contains("seq")), "{rows:?}");
}
