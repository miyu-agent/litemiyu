//! 看伪终端里的屏幕、往里按键（从旧 `support.rs` 拆出来，一字未改）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::paths::Paths;
use super::{DONE, Session, WAIT};

impl Session {
    /// 程序的进程号（`/proc/<号>` 看它开着什么）。
    pub fn pid(&self) -> Option<u32> {
        self.child.lock().expect("锁得上").process_id()
    }

    /// 屏幕上从第 `col` 列起、`width` 列宽的那一竖条，一行一行。
    pub fn columns(&self, col: u16, width: u16) -> String {
        let parser = self.screen.lock().expect("锁得上");
        parser
            .screen()
            .rows(col, width)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 从第 `col` 列起往右，哪一行有 `text`（从 0 数）。
    pub fn row_of(&self, col: u16, text: &str) -> Option<u16> {
        let parser = self.screen.lock().expect("锁得上");
        let width = parser.screen().size().1.saturating_sub(col);
        let found = parser
            .screen()
            .rows(col, width)
            .position(|r| r.contains(text));
        found.and_then(|row| u16::try_from(row).ok())
    }

    /// 等到 `ready` 照现在的样子说好了；等不到时报 `what` 和那时的屏幕。
    pub fn wait_until(&self, what: &str, ready: impl Fn(&Session) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !ready(self) {
            assert!(
                Instant::now() < deadline,
                "{WAIT:?} 内没等到{what}：\n{}",
                self.screen()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 在第 `col` 列、第 `row` 行（都从 0 数）按一下左键再松开（SGR 鼠标）。
    pub fn click(&self, col: u16, row: u16) {
        let (x, y) = (col + 1, row + 1);
        self.send(format!("\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m").as_bytes());
    }

    /// 设了 `LITEMIYU_SHOTS` 指一个目录的，把现在的屏幕存成样张：带颜色转义的原样一份（`<name>.ansi`）、
    /// 去掉转义的一份（`<name>.txt`）。
    pub fn shot(&self, name: &str) {
        let Some(dir) = std::env::var_os("LITEMIYU_SHOTS") else {
            return;
        };
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("建得了目录");
        std::fs::write(dir.join(format!("{name}.ansi")), self.formatted()).expect("写得进");
        std::fs::write(dir.join(format!("{name}.txt")), self.screen()).expect("写得进");
    }

    /// 工作目录（放 `files` 的那一处）。
    pub fn work(&self) -> PathBuf {
        self.work.clone()
    }

    /// 输入框下面那一行写的工作目录一定看得到的那一截：最后两层（`litemiyu-pty-<号>-<号>/work`）。整个路径太长时界面
    /// 照宽度从头上截掉、写成 `…`（macOS 的临时目录在 `/var/folders/…/T/` 下面，七十多个字，LM-7 在 CI 上撞到），等整个
    /// 路径会等不到。
    pub fn work_shown(&self) -> String {
        let parent = self
            .work
            .parent()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("{parent}/work")
    }

    /// 现在的屏幕，带颜色、加粗这些转义（vt100 照屏幕重新写出来的）。
    pub fn formatted(&self) -> Vec<u8> {
        self.screen
            .lock()
            .expect("锁得上")
            .screen()
            .contents_formatted()
    }

    /// 程序到现在写出来的原样字节。
    pub fn raw(&self) -> Vec<u8> {
        self.raw.lock().expect("锁得上").clone()
    }

    /// 数据目录里的状态那一处（`LITEMIYU_HOME` 的 `state/`）。
    pub fn state(&self) -> PathBuf {
        Paths::under(&self.data).state
    }

    /// 等程序写出来的字节里出现 `bytes`；等不到时报 `what`。
    pub fn wait_for_raw(&self, bytes: &[u8], what: &str) {
        let deadline = Instant::now() + WAIT;
        while !contains(&self.raw(), bytes) {
            assert!(Instant::now() < deadline, "{WAIT:?} 内没等到{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 屏幕上第一个写着 `glyph` 的格子的字色；没有的是 `None`。
    pub fn fg_of(&self, glyph: &str) -> Option<vt100::Color> {
        let parser = self.screen.lock().expect("锁得上");
        let screen = parser.screen();
        let (rows, cols) = screen.size();
        (0..rows)
            .flat_map(|row| (0..cols).map(move |col| (row, col)))
            .find_map(|(row, col)| {
                screen
                    .cell(row, col)
                    .filter(|cell| cell.contents() == glyph)
                    .map(vt100::Cell::fgcolor)
            })
    }

    /// 第 `row` 行第 `col` 列那一格的字和底色；屏幕外的是 `None`。
    pub fn cell(&self, row: u16, col: u16) -> Option<(String, vt100::Color)> {
        let parser = self.screen.lock().expect("锁得上");
        parser
            .screen()
            .cell(row, col)
            .map(|cell| (cell.contents().to_string(), cell.bgcolor()))
    }

    /// 第 `row` 行第 `col` 列那一格加了下划线；屏幕外的是假。
    pub fn underlined(&self, row: u16, col: u16) -> bool {
        let parser = self.screen.lock().expect("锁得上");
        parser
            .screen()
            .cell(row, col)
            .is_some_and(vt100::Cell::underline)
    }

    /// 第 `row` 行第 `col` 列那一格反显（选中的样子）；屏幕外的是假。
    pub fn inverse(&self, row: u16, col: u16) -> bool {
        let parser = self.screen.lock().expect("锁得上");
        parser
            .screen()
            .cell(row, col)
            .is_some_and(vt100::Cell::inverse)
    }

    /// 程序到现在放进剪贴板的每一段字，照先后：伪终端就是假剪贴板，程序复制是写 OSC 52（`clipboard::copy`），这里从写出来的
    /// 原样字节里把它们解出来，不碰桌面的剪贴板。
    pub fn copied(&self) -> Vec<String> {
        let raw = self.raw();
        let mut out = Vec::new();
        let mut rest = &raw[..];
        let start = b"\x1b]52;c;";
        while let Some(at) = rest.windows(start.len()).position(|w| w == start) {
            rest = &rest[at + start.len()..];
            let Some(end) = rest.iter().position(|b| *b == 0x07) else {
                break;
            };
            out.push(String::from_utf8(unbase64(&rest[..end])).expect("复制的是 UTF-8"));
            rest = &rest[end..];
        }
        out
    }

    /// 在第 `from` 格按下左键、拖到第 `to` 格、松开（SGR 鼠标；格子是（列，行），都从 0 数）。
    pub fn drag(&self, from: (u16, u16), to: (u16, u16)) {
        let ((x0, y0), (x1, y1)) = ((from.0 + 1, from.1 + 1), (to.0 + 1, to.1 + 1));
        self.send(format!("\x1b[<0;{x0};{y0}M\x1b[<32;{x1};{y1}M\x1b[<0;{x1};{y1}m").as_bytes());
    }

    /// 第 `row` 行第 `col` 列那一格的字色；屏幕外的是 `None`。
    pub fn fg(&self, row: u16, col: u16) -> Option<vt100::Color> {
        let parser = self.screen.lock().expect("锁得上");
        parser.screen().cell(row, col).map(vt100::Cell::fgcolor)
    }

    /// 现在屏幕上的字。
    pub fn screen(&self) -> String {
        self.screen.lock().expect("锁得上").screen().contents()
    }

    /// 等屏幕上出现 `text`，交回那时的屏幕；`what` 是等的是什么，等不到时报。
    pub fn wait_for(&self, text: &str, what: &str) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            let screen = self.screen();
            if screen.contains(text) {
                return screen;
            }
            assert!(
                Instant::now() < deadline,
                "{WAIT:?} 内没等到{what}（{text}）：\n{screen}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 等一行回报（后台任务完成、后台命令完成、监视出了一批行这一类），交回它在第几行；`counted` 是收起那一行数着它的说法
    /// （中文、英文的都写上）。回报和一轮收尾谁先到不一定（AF-3，2026-12-07 帮手一百四十六）：没有一轮在进行时到的单独一行、
    /// 一直留着；一轮进行中到的记成时间线里的一步，这一轮收尾时收进收起的那一行，在屏幕上只露一下。两种都等，收起了的点开
    /// 那一段再找它（同 `peers.rs` 的「没开着」那条）。
    pub fn report_row(&self, text: &str, counted: &[&str]) -> u16 {
        let fold = |s: &Session| counted.iter().find_map(|word| s.row_of(0, word));
        self.wait_until(
            &format!("回报「{text}」：单独一行，或者收起那一行数着它"),
            |s| s.row_of(0, text).is_some() || fold(s).is_some(),
        );
        if self.row_of(0, text).is_none() {
            let row = fold(self).expect("收起那一行在");
            self.click(12, row);
            self.wait_for(text, "点开收起的那一段，看得到那一步");
        }
        self.row_of(0, text).expect("那一行在屏幕上")
    }

    /// 等屏幕上出现 `answer`，而且它后面有收尾行（[`DONE`] 打头的那一行）：这一轮收了尾，交回那时的屏幕。回答画出来以后到一轮
    /// 结束还有一小段（记收尾那一条），这一段里 `/undo`、`/edit`、`/redo`、`/delete`、换预设这些照发行版说「回答进行中」、不办；
    /// 等回答就去敲这些的，机器忙的时候会红（2026-11-27 帮手四十六）。
    pub fn wait_done(&self, answer: &str, what: &str) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            let screen = self.screen();
            if screen
                .rsplit_once(answer)
                .is_some_and(|(_, rest)| rest.contains(DONE))
            {
                return screen;
            }
            assert!(
                Instant::now() < deadline,
                "{WAIT:?} 内没等到{what}（{answer} 后面的收尾行）：\n{screen}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 敲一串字。
    pub fn type_text(&self, text: &str) {
        self.send(text.as_bytes());
    }

    /// 粘贴一段字（终端的括起来的粘贴）。
    pub fn paste(&self, text: &str) {
        self.send(format!("\x1b[200~{text}\x1b[201~").as_bytes());
    }

    /// 数据目录（`LITEMIYU_HOME`）。
    pub fn data(&self) -> &std::path::Path {
        &self.data
    }

    /// 按一个键：原样写进终端的字节（`\x1b` 是 Esc，`\x1b[B` 是下）。
    pub fn press(&self, bytes: &[u8]) {
        self.send(bytes);
    }

    /// 等程序自己退出，交回退出成没成功；`WAIT` 内没退的报。
    pub fn wait_exit(&self) -> bool {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self
                .child
                .lock()
                .expect("锁得上")
                .try_wait()
                .expect("看得了")
            {
                return status.success();
            }
            assert!(
                Instant::now() < deadline,
                "{WAIT:?} 内没退出：\n{}",
                self.screen()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 按回车。
    pub fn press_enter(&self) {
        self.send(b"\r");
    }

    fn send(&self, bytes: &[u8]) {
        let mut writer = self.writer.lock().expect("锁得上");
        writer.write_all(bytes).expect("写得进伪终端");
        writer.flush().expect("写得进伪终端");
        // 敲了回车：照人的样子停一下再敲下一个键。回车和紧跟着的字一口气到的，程序认成不括起来的粘贴（旧程序 2026.11.3 的
        // LM-71，`unbracketed.rs`），回车成了换行。
        if bytes.contains(&b'\r') {
            std::thread::sleep(AFTER_ENTER);
        }
    }
}

/// 标准 base64 解回字节（带补齐；OSC 52 用的就是这种）。
fn unbase64(text: &[u8]) -> Vec<u8> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut bits, mut have) = (0u32, 0u32);
    for c in text.iter().take_while(|c| **c != b'=') {
        let value = TABLE.iter().position(|t| t == c).expect("是 base64 的字");
        bits = bits << 6 | u32::try_from(value).expect("小于 64");
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push(u8::try_from(bits >> have & 0xff).expect("一个字节"));
        }
    }
    out
}

/// `hay` 里有没有 `needle` 这一截。
pub fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// 敲了回车以后停多久再敲下一个键（[`Session::press_enter`]）：比程序认粘贴的那一小会儿（`unbracketed.rs` 的 `GAP`）长得多，测试机
/// 忙的时候读按键的线程晚一点醒也不会把回车和后面的字收成一批（同旧程序 2026.11.3 的测试零件）。2026-11-28 帮手八十三把 `GAP`
/// 从 10 毫秒放宽到 40 毫秒（清单丁 5），这里跟着从 40 毫秒改成 120 毫秒：人按了回车再敲下一个键也要上百毫秒。
const AFTER_ENTER: std::time::Duration = std::time::Duration::from_millis(120);
