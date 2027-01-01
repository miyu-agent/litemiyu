use super::*;

/// 不是测试：别处的测试把这个测试程序当成 `mi tool …` 起来（参数在 `YUJIAN_TEST_TOOL` 里，每个后面一个 `\x1f`），说的都写进标准错误。
#[test]
fn as_a_command() {
    let Ok(all) = std::env::var("YUJIAN_TEST_TOOL") else { return };
    let mut args: Vec<String> = all.split('\u{1f}').map(String::from).collect();
    args.pop();
    let (code, said) = go(&args).map_or_else(|e| e, |said| (0, said));
    sys::write_all(sys::STDERR, said.as_bytes());
    std::process::exit(code);
}

const MADE_UP: &str = "do_it\nDo it.\nMore.\n\nParameters:\n  --what <string>, required\n      What to do.\n  --how_many <integer>\n  --note <string>\n";

#[test]
fn values_are_taken_by_name_or_in_order() {
    let read = |args: &[&str]| values(MADE_UP, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>()).map(|v| v.into_iter().map(|v| v.unwrap_or("没有写".into())).collect::<Vec<_>>());
    let ok = |a: &str, b: &str, c: &str| Ok(vec![a.to_owned(), b.to_owned(), c.to_owned()]);
    let none = "没有写";
    for (args, want) in [
        (&["--what", "看看😀"][..], ok("看看😀", none, none)),
        (&["看看😀"], ok("看看😀", none, none)),
        (&["一", "2", "三"], ok("一", "2", "三")),
        // 不写名字的，填的是还没有写过的几个，照先后。
        (&["2", "--what", "一", "三"], ok("一", "2", "三")),
        (&["--note", "三", "一", "2"], ok("一", "2", "三")),
        (&["--how_many", " 7 ", "--what", ""], ok("", " 7 ", none)),
        // `--` 后面的都是值，它自己跟在参数名后面的也是。
        (&["--", "--what", "3"], ok("--what", "3", none)),
        (&["--what", "--", "--how_many", "3"], ok("--", "3", none)),
        (&["--what", "-x"], ok("-x", none, none)),
    ] {
        assert_eq!(read(args), want, "{args:?}");
    }
    for (args, want) in [
        (&[][..], "--what is required for do_it"),
        (&["--note", "a"], "--what is required for do_it"),
        (&["--what"], "--what needs a value"),
        (&["--what", "--note", "a"], "--what needs a value"),
        (&["--what", "a", "--what", "b"], "--what was given twice"),
        (&["--甲", "a"], "unknown parameter --甲 for do_it. Parameters: --what --how_many --note"),
        (&["a", "三"], "--how_many expects <integer>, got \"三\""),
        (&["a", "--how_many", ""], "--how_many expects <integer>, got \"\""),
        (&["a", "--how_many", "--1"], "--how_many needs a value"),
        (&["a", "--", "--1"], "--how_many expects <integer>, got \"--1\""),
        (&["a", "-1"], "--how_many expects <integer>, got \"-1\""),
        (&["a", "1", "b", "多的😀"], "unexpected argument \"多的😀\" for do_it"),
    ] {
        assert_eq!(read(args), Err(want.to_owned()), "{args:?}");
    }
}

/// 没有类型的参数写了就是要：后面的字是别的参数的，写在哪里都行，也不占不写名字的几个的位置。
#[test]
fn a_switch_takes_no_value() {
    let tool = "do_it\nDo it.\n\nParameters:\n  <task>, required\n      What.\n  --bare\n      Yes.\n  --note <string>\n";
    let read = |args: &[&str]| values(tool, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>()).map(|v| v.into_iter().map(Option::unwrap_or_default).collect::<Vec<_>>());
    for (args, want) in [
        (&["--bare", "做这个😀"][..], ["做这个😀", "bare", ""]),
        (&["做这个😀", "--bare"], ["做这个😀", "bare", ""]),
        (&["做这个😀", "记一笔"], ["做这个😀", "", "记一笔"]),
        (&["--note", "记一笔", "--bare", "--", "--bare"], ["--bare", "bare", "记一笔"]),
    ] {
        assert_eq!(read(args), Ok(want.map(String::from).to_vec()), "{args:?}");
    }
    for (args, want) in [
        (&["--bare", "--bare", "做"][..], "--bare was given twice"),
        (&["--bare"], "<task> is required for do_it"),
        (&["做", "--bare", "记", "多"], "unexpected argument \"多\" for do_it"),
    ] {
        assert_eq!(read(args), Err(want.to_owned()), "{args:?}");
    }
    assert!(help(tool).contains("do_it <task> [--bare] [--note <string>]\n"), "{}", help(tool));
}

#[test]
fn the_help_says_how_to_call_each_command() {
    let bin = bin();
    assert_eq!(
        help(MADE_UP),
        format!("Usage: {bin} do_it --what <string> [--how_many <integer>] [--note <string>]\n\nDo it.\nMore.\n\nParameters:\n  --what <string>, required\n      What to do.\n  --how_many <integer>\n  --note <string>\n\n{NOTES}")
    );
    // 每一件都有说明的头一行，参数都认得出类型，名字在预设的名单里。
    let all: Vec<&str> = TOOLS.split('\0').collect();
    for tool in &all {
        assert!(tool.lines().nth(1).is_some_and(|l| l.ends_with('.')) && tool.ends_with('\n') && !tool.contains('%'), "{tool}");
        assert_eq!(params(tool).len(), tool.matches("\n  --").count() + tool.matches("\n  <").count(), "{tool}");
        assert!(params(tool).iter().all(|p| (p.name.starts_with('<') || p.name == "--fork" && !p.must) && p.kind.is_empty() || matches!(p.kind, "<string>" | "<integer>")), "{tool}");
    }
    assert_eq!(all.iter().map(|t| name(t)).collect::<Vec<_>>(), ["agent", "jobs", "send_message", "session_usage", "sessions"]);
    assert!(TAKEN.lines().take(OURS).eq(all.iter().map(|t| name(t))) && ["list", "search", "help", "shell", "view"].iter().all(|n| taken(n)) && !taken("web"));
}
