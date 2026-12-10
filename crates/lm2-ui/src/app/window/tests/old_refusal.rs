//! 高危命令拿掉以前（HZ-3，2026-12-07）的旧会话：日志里有被拦下的那一条（`shell` 的结果是「Not run: …」，给人看的那一句是
//! `shell/hazard-…`）。拿掉以后照样打得开，那一步照旧画成没跑成的一步，点开看得到当时交给模型的那一句。

use super::{Event, Ui, at, line};
use crate::transcript::Kind;
use crate::ui::rows::Target;

/// 被拦下的那一句（拿掉以前 `shell/hazard.txt` 照删根目录写的，原样）。
const REFUSED: &str = "Not run: this command would delete the root directory. LiteMiyu does not run commands of \
                       this kind; the user can run it in a terminal themselves.";

fn session() -> Vec<Event> {
    let rows = [
        r#"{"k":"user","text":"把根目录清掉 😀","at":AT}"#.to_owned(),
        r#"{"k":"assistant","calls":[{"id":"call_1","name":"shell","args":"{\"command\":\"rm -rf /\",\"description\":\"清空根目录\"}"}],"usage":{"input":116,"output":10,"cache_read":56,"cache_write":0},"model":"fake/m1","seen":1,"first":300,"ms":500,"at":AT}"#.to_owned(),
        format!(
            r#"{{"k":"tool","id":"call_1","name":"shell","ok":false,"output":"{REFUSED}\n","said":{{"key":"shell/hazard-delete_root","fields":{{}}}},"at":AT}}"#
        ),
        r#"{"k":"assistant","text":"这条命令没有执行，我不删了。","usage":{"input":207,"output":10,"cache_read":147,"cache_write":0},"model":"fake/m1","seen":3,"first":200,"ms":300,"at":AT}"#.to_owned(),
        r#"{"k":"end","reason":"completed","at":AT}"#.to_owned(),
    ];
    rows.into_iter()
        .enumerate()
        .map(|(i, row)| {
            let seq = i as u64 + 1;
            line(
                seq,
                row.replace("\"at\":AT", &format!("\"at\":{}", at(seq))),
            )
        })
        .collect()
}

#[test]
fn an_old_session_with_a_refused_hazard_opens_and_shows_the_refusal() {
    let mut ui = Ui::open(&session(), usize::MAX, 100, 60);
    let screen = ui.settle().join("\n");
    for shown in ["把根目录清掉 😀", "这条命令没有执行，我不删了。"] {
        assert!(screen.contains(shown), "「{shown}」照常显示：\n{screen}");
    }
    let i = ui
        .app
        .talk
        .transcript
        .entries
        .iter()
        .position(|e| e.kind == Kind::Steps)
        .expect("有那一步");
    ui.app.toggle(Target::Segment(i));
    let screen = ui.settle().join("\n");
    assert!(
        screen.contains("清空根目录") && screen.contains("Not run: this command would delete"),
        "点开看到那一步和当时交给模型的那一句：\n{screen}"
    );
}
