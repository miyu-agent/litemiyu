//! 界面和配置程序用到的名字，全在这里：别的在库的外面看不到，用了编不过。这一层没有承诺稳定，会跟着它们变；别的程序请不要用。
//! 加一样以前先想一想：上层要的，能不能从会话发出的更新（`core::acp`）里得到。

pub mod base {
    pub mod disk {
        pub use crate::base::disk::{full, Out, replace, wait, waiter};
        #[cfg(any(test, feature = "testing"))]
        pub use crate::base::disk::task;
        #[cfg(any(test, feature = "testing"))]
        pub mod tests {
            pub use crate::base::disk::tests::{only_read, stall};
        }
    }
    pub mod door {
        #[cfg(target_os = "android")]
        pub use crate::base::door::born;
        pub use crate::base::door::{answer, attend, dial, Env, face_tty, farewell, hand_over, HEAD, listen, pair, part, receive, ring, step_aside, take_over};
        #[cfg(target_os = "macos")]
        pub use crate::base::door::own_tty;
        #[cfg(any(test, feature = "testing"))]
        pub use crate::base::door::pass;
    }
    pub mod ev {
        pub use crate::base::ev::{Event, forget_stop, GONE, LANDED, Loop, nonblock, poke, READ, SIGNAL, stopping, WRITE};
    }
    pub mod fmt {
        pub use crate::base::fmt::{Arg, barred, base64, chip, civil, fill, find, fnv, half_even, keep, local_minute, micro, minute, mono_ms, near, now_ms, num, pack, parse_u64, part, put, secs, span_text, torn, two, u64, unbase64, unix, unpack, unquoted, utc_offset, utf8, uuid_v7, whole};
    }
    pub mod fsx {
        pub use crate::base::fsx::{create_new, enter, errno, exposed, fstat, link, mkdir_p, named, nameless, names, nothing, ODD, open_append, private, program, read_at, read_some, replace, resolve, rewrite, shared_dirs, Stamp, stat, strerror, to_open, whole_input};
        #[cfg(any(test, feature = "testing"))]
        pub use crate::base::fsx::{let_go, lock, test_dir};
    }
    pub mod guard {
        pub use crate::base::guard::{attend, Line, on, start};
    }
    #[cfg(any(target_os = "macos", target_os = "android"))]
    pub mod heap {
        pub use crate::base::heap::Heap;
    }
    pub mod json {
        pub use crate::base::json::{esc, esc_inner, Ev, get, into_string, Raw, root, unescape, valid, Walk, whole};
    }
    pub mod keys {
        pub use crate::base::keys::{all, ALT, BARE, CTRL, MUST, name, next, one, PGDN, put, SHIFT};
        #[cfg(any(test, feature = "testing"))]
        pub use crate::base::keys::each;
    }
    pub mod opt {
        pub use crate::base::opt::{Bad, index, Kind, load, NO_COLOR, nth, opts, reset, set, split, store, Table, value, Why};
        #[cfg(any(test, feature = "testing"))]
        pub use crate::base::opt::{against_docs, Back};
    }
    pub mod rpc {
        pub use crate::base::rpc::{Call, fault, INTERNAL, INVALID, item, kn, kv, Lines, NO_METHOD, NOT_FOUND, note, PARAMS, PARSE, read, reply};
    }
    pub mod split {
        pub use crate::base::split::{apart, boot, doze, lean, offset, rest, section, seldom, settled, thin};
    }
    pub mod sys {
        pub use crate::base::sys::{above, alarm, aside, become_program, Child, close, dial, CRASHES, EAGAIN, EIO, EPIPE, exit_signal, Fd, hang_up_with_parent, ignored, launch, leads, lend, no_dump, nudge, OWN, own_exe, Pipe, pour, random, raw, read, readable, ready, reap, recv, send, SH, SIGALRM, SIGCHLD, SIGHUP, SIGINT, SIGTERM, spare, SPARE, spawn, spawn_piped, spawn_told, stand_in, STDERR, STDIN, STDOUT, thread, tty, write_all};
        #[cfg(target_os = "macos")]
        pub use crate::base::sys::heard;
        #[cfg(any(test, feature = "testing"))]
        pub use crate::base::sys::{accept, listen, own};
    }
}
pub mod net {
    pub use crate::net::digest;
    pub mod http {
        pub use crate::net::http::{BodySource, Conn, parse_url, room, Step};
    }
    pub mod trust {
        pub use crate::net::trust::Trust;
    }
}
pub mod core {
    pub use crate::core::edit::get as written;
    pub use crate::core::prompt::{name, words};
    pub use crate::core::tools::shell::passes;
    #[cfg(any(target_os = "macos", feature = "testing"))]
    pub use crate::net::trust::LATE as CERTS_LATE;
    pub use crate::core::tools::view::image_type;
    pub use crate::core::{Ask, ASKED, Asked, Conf, Core, Doing, Extra, Fits, JobAt, Keeper, Listing, Live, Mate, Meta, NO_LAST, NO_SUCH, SessionId, script, Uid, UNDONE};
    pub mod acp {
        pub use crate::core::acp::{class, ELSEWHERE, FILE, FOLDER, NO_LOG, NOT_READ, Picture, Said, StopReason, ToolKind, ToolStatus, Update, WORDS};
        pub use crate::core::acp::{NO_CONTEXT, NO_FOLD, POOR_FOLD, UNSENT, status};
    }
    pub mod common {
        pub use crate::core::common::{bare, ENV, lent, MORE, parted};
    }
    pub mod conf {
        pub use crate::core::conf::{Conf, DEFAULT, Shelf, each, list, read, table, tables, TABLE_MARK, who};
    }
    pub mod edit {
        pub use crate::core::edit::{get, moved, quote, remove, set, word};
    }
    pub mod log {
        pub use crate::core::log::{AGENT, ASSISTANT, BAD, CANCELLED, COMMAND, COMPACT, Cost, CUT, DESCRIBED, EARLY, END, FAILED, GONE, INKED, JOB, JOB_AT, KEPT, Log, More, Near, NO_OUTPUT, NOTE, OTHER, PASTED, pasted, PEER, PICTURE, PICTURED, PRESET, RESUME, said_in, SHELL, SUMMED, THOUGHT, THOUGHT_AT, TOOL, Usage, USER, WOKE};
        pub use crate::core::log::{LOOP, TYPED};
        #[cfg(any(test, feature = "testing"))]
        pub use crate::core::log::{kind_of, Measure, Meta, Pen, SENT};
        #[cfg(any(test, feature = "testing"))]
        pub mod tests {
            pub use crate::core::log::tests::{any_log, dice};
        }
    }
    pub mod models {
        pub use crate::core::models::{AWAY, NO_OWN_LIST, OFF, offers, own, UNFIT, unlisted};
    }
    pub mod opt {
        pub use crate::core::opt::{AGENTS_DIR, TABLE};
        #[cfg(any(test, feature = "testing"))]
        pub use crate::core::opt::MAX_RUNNING;
    }
    pub mod peers {
        pub use crate::core::peers::{FORK, FORK_END, Me, Wait, reach, VENUE, task};
    }
    pub mod preset {
        pub use crate::core::preset::{BARE, denied, dropped, find, FULL, KEYS, name, names, off, OLD_MEMORY, skill, TOOL};
    }
    pub mod prompt {
        pub use crate::core::prompt::{ABOUT, most};
        #[cfg(any(test, feature = "testing"))]
        pub use crate::core::prompt::PROFILE;
    }
    pub mod route {
        pub use crate::core::route::{DRIVERS, HOTTEST, pick, Route, seg, twin};
    }
    pub mod skills {
        pub use crate::core::skills::{Bad, shown, Shown};
    }
    pub mod tier {
        pub use crate::core::tier::{of, takes};
    }
}
