//! `litemiyu-migrate`：把旧版 LiteMiyu（2026.11.2、2026.11.3，事件溯源的日志）的会话转成新主干的日志。
//! 单独的一个程序，主程序不依赖它；只随替换旧版的那一次发版发。
//!
//! - 默认转全部旧会话，写了编号（完整的，或者认得出唯一一个的开头）的只转那几个；`--dry-run` 只列不写。
//! - 新日志写进原来的会话目录（`place.rs`），旧文件一个字节不动；转过的跳过，重跑是空操作；中途被杀不留半个会话。
//! - 一个会话转不了就列出来（编号、原因），接着转别的，最后照有没有转不了的定退出码：0 都成了，1 有转不了的，2 命令写错了。
//! - 不联网，不读密钥；只读配置里的界面语言。

mod convert;
mod json;
mod old;
mod place;
mod skeleton;
mod undo;
mod words;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use place::{Fail, State};
use words::Words;

struct Args {
    dry: bool,
    ids: Vec<String>,
}

enum Parsed {
    Run(Args),
    Help,
    Version,
    Bad(String),
}

fn parse(args: impl Iterator<Item = String>) -> Parsed {
    let mut out = Args {
        dry: false,
        ids: Vec::new(),
    };
    for a in args {
        match a.as_str() {
            "--dry-run" | "-n" => out.dry = true,
            "-h" | "--help" => return Parsed::Help,
            "-V" | "--version" => return Parsed::Version,
            s if s.starts_with('-') => return Parsed::Bad(a),
            _ => out.ids.push(a),
        }
    }
    Parsed::Run(out)
}

/// 会话目录里的全部会话编号，照名字排。
fn all_sessions(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(root)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    ids
}

/// 人写的编号认成会话目录的名字：完整的，或者只认得出一个的开头。
fn resolve(all: &[String], want: &str) -> Option<String> {
    if all.iter().any(|id| id == want) {
        return Some(want.to_owned());
    }
    let mut hits = all.iter().filter(|id| id.starts_with(want));
    match (hits.next(), hits.next()) {
        (Some(one), None) if !want.is_empty() => Some(one.clone()),
        _ => None,
    }
}

/// 会话的名字写在一行的末尾（空格隔开）；没有的不写。
fn tail_name(name: String) -> String {
    match name.is_empty() {
        true => String::new(),
        false => format!(" {name}"),
    }
}

fn reason(w: &Words, id: &str, fail: &Fail) -> String {
    match fail {
        Fail::Busy => w.say("busy", &[("id", id)]),
        Fail::Broken(line) => w.say("broken", &[("id", id), ("line", &line.to_string())]),
        Fail::Headless => w.say("headless", &[("id", id)]),
        Fail::Io(e) => w.say("io", &[("id", id), ("error", &e.to_string())]),
    }
}

fn main() -> ExitCode {
    let paths = lm2_core::setup::Paths::from_env();
    let w = Words::load(words::language(paths.as_ref().ok()));
    let args = match parse(std::env::args().skip(1)) {
        Parsed::Run(a) => a,
        Parsed::Help => {
            print!("{}", w.say("help", &[]));
            return ExitCode::SUCCESS;
        }
        Parsed::Version => {
            println!("litemiyu-migrate {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Parsed::Bad(option) => {
            eprintln!(
                "litemiyu-migrate: {}",
                w.say("bad_option", &[("option", &option)])
            );
            return ExitCode::from(2);
        }
    };
    let paths = match paths {
        Ok(p) => p,
        Err(e) => {
            eprintln!("litemiyu-migrate: {}", w.say("no_home", &[("error", &e)]));
            return ExitCode::from(2);
        }
    };
    let data: PathBuf = paths.data.clone();
    let root = lm2_core::store::root(&data);
    println!(
        "{}",
        w.say("data", &[("path", &data.display().to_string())])
    );
    let all = all_sessions(&root);
    let mut failed = 0usize;
    let mut skipped = 0usize;
    let mut chosen: Vec<String> = Vec::new();
    if args.ids.is_empty() {
        chosen.clone_from(&all);
    } else {
        for want in &args.ids {
            match resolve(&all, want) {
                Some(id) => chosen.push(id),
                None => {
                    eprintln!("litemiyu-migrate: {}", w.say("missing", &[("id", want)]));
                    failed += 1;
                }
            }
        }
    }
    let explicit = !args.ids.is_empty();
    let mut done = 0usize;
    for id in &chosen {
        let dir = root.join(id);
        match place::state(&dir) {
            Ok(State::NotOld) => {
                if explicit {
                    println!("{}", w.say("not_old", &[("id", id)]));
                }
                continue;
            }
            Ok(State::Done) => {
                println!("{}", w.say("skip", &[("id", id)]));
                skipped += 1;
                continue;
            }
            Ok(State::Pending) => {}
            Err(e) => {
                eprintln!("litemiyu-migrate: {}", reason(&w, id, &Fail::Io(e)));
                failed += 1;
                continue;
            }
        }
        let result = match args.dry {
            true => place::check(&dir).map(|sk| {
                let events = sk.tail.events.to_string();
                println!(
                    "{}",
                    w.say(
                        "will",
                        &[
                            ("id", id),
                            ("events", &events),
                            ("name", &tail_name(place::name_of(&sk)))
                        ]
                    )
                );
                sk.tail.cut
            }),
            false => place::migrate(&data, &dir, id).map(|d| {
                let (events, lines) = (d.events.to_string(), d.lines.to_string());
                let name = tail_name(d.name);
                println!(
                    "{}",
                    w.say(
                        "done",
                        &[
                            ("id", id),
                            ("events", &events),
                            ("lines", &lines),
                            ("name", &name)
                        ]
                    )
                );
                d.cut
            }),
        };
        match result {
            Ok(cut) => {
                done += 1;
                if cut {
                    println!("{}", w.say("cut", &[("id", id)]));
                }
            }
            Err(fail) => {
                eprintln!("litemiyu-migrate: {}", reason(&w, id, &fail));
                failed += 1;
            }
        }
    }
    let (done_s, skipped_s, failed_s) = (done.to_string(), skipped.to_string(), failed.to_string());
    if done == 0 && failed == 0 && skipped == 0 {
        println!("{}", w.say("none", &[]));
    } else if args.dry {
        println!(
            "{}",
            w.say(
                "planned",
                &[
                    ("count", &done_s),
                    ("skipped", &skipped_s),
                    ("failed", &failed_s)
                ]
            )
        );
    } else {
        println!(
            "{}",
            w.say(
                "summary",
                &[
                    ("done", &done_s),
                    ("skipped", &skipped_s),
                    ("failed", &failed_s)
                ]
            )
        );
    }
    if failed > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
