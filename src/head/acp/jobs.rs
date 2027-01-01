//! 改配置的那些请求（[`More`]；电脑上由 [`super::clerk`] 转给配置程序），和其中要上网的几种：另起一份自己去取，对话照常走，叫停就是结束那个进程。没有网络超时，等多久由人定。
//! 属于 head 层。

use super::*;
use std::ffi::{CStr, CString};

/// 一句请求。
#[allow(dead_code)] // 电脑上的 `mi` 不自己办
pub struct Call<'a> {
    pub id: &'a str,
    pub method: &'a str,
    pub params: Raw<'a>,
    /// 上一次说要另起的（[`Next::Run`]）跑完了。
    pub ran: Option<Ran<'a>>,
}

/// 另起的一份：给它的参数、退出码（没有起来、被强行结束的没有）、它说的话。
#[derive(Clone, Copy)]
pub struct Ran<'a> {
    pub args: &'a [CString],
    pub code: Option<i32>,
    pub said: &'a str,
}

/// 办得怎么样。
#[allow(dead_code)] // 同上
pub enum Next {
    /// 不是它管的。
    No,
    /// 答完了。
    Done,
    /// 照这几个参数另起一份自己，跑完了再来问一次；那时的参数换成后面这一份。
    Run(Vec<CString>, String),
}

/// 这些请求交给谁办，回答写在哪。规则在配置程序里，头不认识它。手机上没有配置程序，规则编进了主程序，由 `main.rs` 交进来。
pub type More = fn(Call, &mut Vec<u8>) -> Next;

/// 正在跑的一份，丢掉时连它起的一起结束。
pub struct Job {
    id: String,
    method: String,
    params: String,
    args: Vec<CString>,
    child: sys::Child,
    pipe: sys::Pipe,
    said: Vec<u8>,
}

/// 请求被叫停了：<https://agentclientprotocol.com/protocol/v1/cancellation>。
const CANCELLED: i32 = -32800;
/// 它说的话至多留多少字节。
const MOST: usize = 256 << 10;

/// 另起的那一份的头一个参数，`main.rs` 认它。
pub const HELD: &CStr = c"--held";

/// 起哪一份：现在跑着的这一个程序。测试里是一段脚本，不真的上网。
fn own() -> CString {
    #[cfg(test)]
    if let Some(own) = std::env::var_os("YUJIAN_TEST_SELF") {
        return CString::new(own.into_encoded_bytes()).unwrap();
    }
    sys::own_exe().into()
}

impl Server {
    /// 交给 [`More`] 办；不是它管的交回假。改了的当场用上，同终端里改完配置回来；先回答，再报新的配置项。
    #[lean]
    pub fn more(&mut self, id: &str, method: &str, params: Raw, ran: Option<Ran>) -> bool {
        let Some(more) = self.more else { return self.hand(id, method, params, ran) };
        match more(Call { id, method, params, ran }, &mut self.desk.out) {
            Next::No => return false,
            Next::Done => {}
            Next::Run(args, params) => self.launch(id, method, args, params),
        }
        self.reread();
        true
    }

    #[lean]
    pub fn launch(&mut self, id: &str, method: &str, args: Vec<CString>, params: String) {
        let mut list = vec![HELD];
        list.extend(args.iter().map(|a| &**a));
        match sys::spawn_piped(&own(), &list, &|_| true, &[&self.core.pin()], c".") {
            Ok((child, pipe)) => {
                let fd = sys::raw(&pipe);
                self.lp.set(fd, JOB | fd as u32, ev::READ);
                self.jobs.push(Job { id: id.into(), method: method.into(), params, args, child, pipe, said: Vec::new() });
            }
            Err(e) => {
                let why = crate::base::fsx::strerror(e);
                self.more(id, method, Raw(&params), Some(Ran { args: &args, code: None, said: words::os(&why) }));
            }
        }
    }

    /// 读到了一份说的话（从 `fd` 里），或者它完了。
    #[lean]
    pub fn job(&mut self, fd: sys::Fd) {
        let Some(k) = self.jobs.iter().position(|j| sys::raw(&j.pipe) == fd) else { return };
        let mut buf = [0; 4096];
        let n = sys::read(fd, &mut buf);
        if n > 0 {
            return fmt::keep(&mut self.jobs[k].said, &buf[..n as usize], MOST);
        }
        // 另一头断了的才是完了。
        if n < 0 && crate::base::fsx::errno() != sys::EIO {
            return;
        }
        self.lp.del(fd);
        let mut j = self.jobs.swap_remove(k);
        // 另一头只有它拿着，断了就是它正在退出，不用等网络。
        let code = j.child.wait(0).and_then(|s| s.code());
        let said = String::from_utf8_lossy(&j.said);
        // 模型的资料换了新的：配置没有变，会话也要照它再找一遍。
        self.stamp = !self.core.stamp();
        self.more(&j.id, &j.method, Raw(&j.params), Some(Ran { args: &j.args, code, said: &said }));
    }

    /// 叫停编号是 `id` 的那一句；没有的交回假。已经写进配置的不撤回。
    #[lean]
    pub fn halt(&mut self, id: &str) -> bool {
        let Some(k) = self.jobs.iter().position(|j| j.id == id) else { return false };
        self.lp.del(sys::raw(&self.jobs[k].pipe));
        drop(self.jobs.swap_remove(k));
        self.desk.fault(id, CANCELLED, "Request cancelled");
        true
    }

    /// 没有人等了：都结束掉。
    #[lean]
    pub fn drop_jobs(&mut self) {
        for j in core::mem::take(&mut self.jobs) {
            self.lp.del(sys::raw(&j.pipe));
        }
    }
}
