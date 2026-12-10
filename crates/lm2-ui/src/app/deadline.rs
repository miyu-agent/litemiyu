//! 主循环下一次要自己醒来的时刻（`main.rs` 照它等）。

use std::time::{Duration, Instant};

use super::App;

/// 用时跳秒最多晚这么久，等转圈的下一格一起重画（帮手一百二十三）。
const CLOCK_LATE: Duration = Duration::from_millis(200);

impl App {
    /// 下一次要自己醒来的时刻：提示到点消失（留到按键的不算）；在跑时每秒走一下用时。没有就是 `None`，一直等事件。
    pub fn deadline(&self) -> Option<Instant> {
        let (ticks, others) = self.deadlines();
        ticks.into_iter().chain(others).min()
    }

    /// 下一次要自己醒来的时刻分两份：转圈、用时跳秒这两种节拍（`ui/live.rs` 登记过的，到点的只有它们时主循环试快路径），
    /// 和别的（到点照旧整帧画）。
    pub fn deadlines(&self) -> (Option<Instant>, Option<Instant>) {
        // 用时跳到下一秒的时刻；等人确认、答题时用时停着，不用醒（`transcript/waited.rs`）。
        let now = Instant::now();
        let transcript = &self.talk.transcript;
        let clock = transcript
            .ran(now)
            .filter(|_| !transcript.waiting_on_person())
            .map(|ran| now + (Duration::from_secs(ran.as_secs() + 1) - ran));
        // 有步骤在转圈、运行状态行在走，照转圈的节拍重画：醒在转圈的下一格（照界面起来的时刻对齐，同 `ui/live.rs` 的
        // `Clock::index`），醒来的那一帧字形正好走一格（原来照画完的时刻往后数一格，一秒多醒一两次）。上一帧别处画了转圈的
        // （会话列表、侧边栏「最近会话」里有事在运行的会话，SA-1b）也照节拍醒；什么都没在转的不醒。
        let moving = self.talk.transcript.busy()
            || self.talk.transcript.running.is_some()
            || self.screen.live.spun();
        let ms = self.config.timeline.spinner_ms.max(1);
        let spin = moving.then(|| {
            let into = now
                .saturating_duration_since(self.screen.started)
                .as_millis()
                % u128::from(ms);
            now + Duration::from_millis(ms - u64::try_from(into).unwrap_or(0))
        });
        // 转圈走一格的那一帧顺带重画运行状态行（流光挪一步、用时该跳就跳）：跳秒以后不出 `CLOCK_LATE` 就有转圈的一格的，
        // 跳秒不单独多醒一次（帮手一百二十三：原来一秒 5 格加 1 次跳秒，跳秒那一帧只为用时多画）。转圈调慢了、离得远的照旧准点醒。
        let late = |at: Instant| {
            let grid = u128::from(ms) * 1_000_000;
            let into = at.saturating_duration_since(self.screen.started).as_nanos() % grid;
            Duration::from_nanos(u64::try_from((grid - into) % grid).unwrap_or(0))
        };
        let clock = clock.filter(|at| spin.is_none() || late(*at) > CLOCK_LATE);
        let ticks = clock.into_iter().chain(spin).min();
        // 留到下一次按键的提示不用醒（按键本身会叫醒）。
        let notice = self.typing.notice.as_ref().and_then(|n| n.until);
        let others = notice
            .into_iter()
            .chain(self.drawer_deadline())
            .chain(self.jobs_deadline())
            .chain(self.agents_deadline())
            // 会话一时读不了：到点再试（`unread.rs`）。
            .chain(self.reread_deadline())
            // 等的时候攒着按键：扣满了不等（`jump.rs`）。
            .chain(self.talk.held.since.map(|since| since + super::jump::HOLD))
            .chain(self.held_due())
            // `/jump` 跳到的那一条亮着：到点醒来，画回原来的颜色（「跳到说过的话」第 3 条）。
            .chain(self.screen.view.flash.map(|(_, until)| until))
            // 整份重排没排完的：下一帧接着排（蓝图「正文」第 8 条）。在收补发的不算（2026-11-28 帮手八十三，清单乙 6）：这时
            // 不画（`run.rs`），没排完的只在画的时候减少，原来一直交回「现在」，补发收完以前主循环空转占满一个核。
            .chain((self.media.row_cache.borrow().stale > 0 && !self.holding()).then(Instant::now))
            // 配置界面在试一家供应商、在后台拉模型列表、取模型目录：照转圈的节拍醒来收结果（`settings/probe.rs`、`settings/lists.rs`、
            // `settings/catalog_fetch.rs`）。
            .chain(
                self.settings
                    .as_ref()
                    .filter(|open| {
                        open.probing.is_some()
                            || open.fetching_lists()
                            || open.fetching_catalog()
                            || open.writer.busy()
                    })
                    .map(|_| Instant::now() + Duration::from_millis(ms)),
            )
            // `Ctrl+V` 在等剪贴板读回来：照 `clip_wait::POLL` 醒来收（只在等的时候）。
            .chain(
                self.clip_waiting()
                    .then(|| Instant::now() + super::clip_wait::POLL),
            )
            // `/model` 开框时在后台拉模型列表：照节拍醒来收，拉到了叫引擎重读（`models.rs`）。
            .chain(
                self.lists
                    .running()
                    .then(|| Instant::now() + Duration::from_millis(ms)),
            )
            // 关了配置界面、还在写盘：照节拍醒来收，写完叫引擎换上新配置。
            .chain(
                self.writes
                    .as_ref()
                    .map(|_| Instant::now() + Duration::from_millis(ms)),
            )
            .min();
        (ticks, others)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::super::{App, Opening};
    use crate::config::Config;
    use crate::core::{Core, Push, Update};

    /// 等模型出字，照主循环的样子走 `secs` 秒：每次醒在 `deadlines` 交回的节拍上，交回每次醒来离开始多久。界面起来、这一轮
    /// 开始的时刻往前挪，等于时间往后走（`deadlines` 自己读钟，不用真等）。`phase` 是这一轮比转圈的格子晚开始多久。
    fn wakes(app: &mut App, phase: Duration, secs: u64) -> Vec<Duration> {
        let (shown, ran) = (Duration::from_secs(10), Duration::from_secs(5) + phase);
        let mut went = Duration::ZERO;
        let mut out = Vec::new();
        while went < Duration::from_secs(secs) {
            let now = Instant::now();
            app.screen.started = now - shown - went;
            app.talk.transcript.running = Some(now - ran - went);
            let (ticks, _) = app.deadlines();
            went += ticks.expect("在跑：要醒").saturating_duration_since(now);
            out.push(went);
        }
        out
    }

    /// 帮手一百二十三：等模型出字时随时间变的（转圈、运行状态行的流光和用时）落在同一个节拍上：一秒醒 5 次，都在转圈走一格的
    /// 时刻，跳秒不单独多醒一次（原来一秒 6 次）；用时晚跳最多 200 毫秒。转圈改慢到一秒一格的，跳秒照旧准点醒。
    #[test]
    fn waiting_wakes_only_on_the_spinner_beat_等的时候只照转圈的节拍醒() {
        for phase in [37, 90, 150, 199, 650] {
            let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
            app.talk
                .transcript
                .user("等一等再回答 😀".to_owned(), Vec::new());
            app.core(Update::Push(Push::TurnStarted(1, None)));
            let phase = Duration::from_millis(phase);
            // 出厂 120（2026-12-01 帮手一百二十六）、上午的 200、调慢到一秒一格的。
            for (spin_ms, most) in [(120, 26), (200, 15), (1000, 6)] {
                app.config.timeline.spinner_ms = spin_ms;
                let spin = Duration::from_millis(spin_ms);
                let got = wakes(&mut app, phase, 3);
                let within: Vec<_> = got
                    .iter()
                    .filter(|w| **w <= Duration::from_secs(3))
                    .collect();
                assert!(
                    within.len() <= most,
                    "转圈 {spin_ms} ms 一格、错开 {phase:?}：三秒醒了 {} 次 {got:?}",
                    within.len()
                );
                // 用时跳到下一秒（这一轮开始的整秒）以后，最多 200 毫秒就有一次醒来重画。
                let ran = Duration::from_secs(5) + phase;
                for second in 6..=7 {
                    let due = Duration::from_secs(second).saturating_sub(ran);
                    let next = got.iter().find(|w| **w >= due).copied();
                    assert!(
                        next.is_some_and(|w| w - due <= Duration::from_millis(200)),
                        "转圈 {spin_ms} ms、错开 {phase:?}：第 {second} 秒 {due:?} 以后 {next:?} 才醒"
                    );
                }
                // 转圈 200 毫秒以内一格的，每次醒都正好在转圈走一格的时刻（格子照界面起来的时刻对齐：`wakes` 里界面早起来 10 秒，
                // 10 秒不是 120 毫秒的整倍数，所以照「界面起来以后多久」算，不照「这一段走了多久」算）。
                if spin_ms <= 200 {
                    assert!(
                        got.iter()
                            .all(|w| (w.as_millis() + 10_000) % spin.as_millis() <= 20),
                        "错开 {phase:?}：有不在转圈格子上的醒 {got:?}"
                    );
                }
            }
        }
    }

    /// 清单乙 6：在收补发（不画）时，行缓存里没排完的不让主循环当场醒（原来一直交回「现在」，空转到补发收完）；补完了照常醒。
    #[test]
    fn rows_left_to_lay_out_do_not_spin_the_loop_while_a_replay_is_held_收补发不空转() {
        let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
        app.media.row_cache.borrow_mut().stale = 3;
        let now = Instant::now();
        assert!(
            app.deadline()
                .is_some_and(|d| d <= now + Duration::from_millis(1)),
            "不在收补发：没排完的下一帧接着排"
        );
        app.talk.opening = Opening::Filling("旧会话-😀".to_owned());
        assert!(app.holding(), "在收补发");
        let soon = Instant::now() + Duration::from_millis(5);
        assert!(
            app.deadline().is_none_or(|d| d > soon),
            "在收补发：不当场醒 {:?}",
            app.deadline()
                .map(|d| d.saturating_duration_since(Instant::now()))
        );
        app.talk.opening = Opening::None;
        assert!(app.deadline().is_some(), "补完了照常醒来接着排");
    }

    /// SA-1b：上一帧画了转圈（会话列表里别的窗口忙的、这个窗口后台在运行的会话）就照转圈的节拍醒，转圈真的转；什么都没在转的
    /// 空闲窗口不醒。
    #[test]
    fn a_spinner_drawn_anywhere_wakes_on_the_beat_and_idle_does_not_有转圈才照节拍醒() {
        use crate::compat::session::{Listed, SessionId};
        let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
        let draw = |app: &mut App| {
            let area = ratatui::layout::Rect::new(0, 0, 100, 30);
            let mut buf = ratatui::buffer::Buffer::empty(area);
            crate::ui::live::frame(&mut buf, app, Instant::now());
        };
        draw(&mut app);
        assert!(!app.screen.live.spun());
        assert_eq!(app.deadlines().0, None, "空闲：不照节拍醒");
        assert_eq!(app.deadline(), None, "空闲：一直等事件");
        // 会话列表开着，有一个别的窗口在忙的会话。
        let id = "0192f3a0-1111-7abc-8def-0000dddddddd";
        let busy = Listed {
            id: SessionId::parse(id).expect("编号的写法"),
            title: "别处在忙".into(),
            cwd: "/w".into(),
            last_active: crate::time::Timestamp::from_unix_millis(0).expect("在范围里"),
            turns: 1,
            open: true,
            busy: true,
            preview: String::new(),
        };
        let mut list = crate::session_list::SessionList::default();
        list.replace(vec![busy]);
        app.boxes.sessions = Some(list);
        app.boxes.panel = Some(super::super::Panel::Sessions);
        draw(&mut app);
        assert!(app.screen.live.spun(), "画了转圈");
        let ms = app.config.timeline.spinner_ms;
        let tick = app.deadlines().0.expect("有转圈：照节拍醒");
        assert!(tick <= Instant::now() + Duration::from_millis(ms + 5));
        // 关了框：不再转，不再醒。
        app.boxes.panel = None;
        app.boxes.sessions = None;
        draw(&mut app);
        assert_eq!(app.deadlines().0, None, "关了列表：不再照节拍醒");
    }
}
