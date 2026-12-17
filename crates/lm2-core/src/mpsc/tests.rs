//! 通道的规矩和标准库的一样：同一串动作在这里和标准库的通道上各做一遍，结果逐项比。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::{RecvError, RecvTimeoutError, SendError, TryRecvError, channel};

/// 一串动作在两种通道上的结果（只比能比的：值、报错的种类）。
#[derive(Debug, PartialEq)]
enum Seen {
    Got(u32),
    Empty,
    Disconnected,
    Timeout,
    Refused(u32),
}

macro_rules! script {
    ($channel:path) => {{
        let mut seen = Vec::new();
        let (tx, rx) = $channel();
        let tx2 = tx.clone();
        tx.send(1).unwrap();
        tx2.send(2).unwrap();
        tx.send(3).unwrap();
        seen.push(rx.try_recv().map_or_else(
            |e| match e {
                TryRecvError::Empty => Seen::Empty,
                TryRecvError::Disconnected => Seen::Disconnected,
            },
            Seen::Got,
        ));
        drop(tx);
        seen.push(rx.recv().map_or(Seen::Disconnected, Seen::Got));
        drop(tx2);
        // 发的一头都放下了：剩下的照收，收完才报断开。
        seen.push(rx.recv_timeout(Duration::from_millis(1)).map_or_else(
            |e| match e {
                RecvTimeoutError::Timeout => Seen::Timeout,
                RecvTimeoutError::Disconnected => Seen::Disconnected,
            },
            Seen::Got,
        ));
        seen.push(rx.try_recv().map_or_else(
            |e| match e {
                TryRecvError::Empty => Seen::Empty,
                TryRecvError::Disconnected => Seen::Disconnected,
            },
            Seen::Got,
        ));
        seen.push(rx.recv().map_or(Seen::Disconnected, Seen::Got));
        seen.push(rx.recv_timeout(Duration::from_millis(1)).map_or_else(
            |e| match e {
                RecvTimeoutError::Timeout => Seen::Timeout,
                RecvTimeoutError::Disconnected => Seen::Disconnected,
            },
            Seen::Got,
        ));
        // 还开着、空着：try_recv 报空，recv_timeout 报到点。
        let (tx, rx) = $channel();
        seen.push(rx.try_recv().map_or_else(
            |e| match e {
                TryRecvError::Empty => Seen::Empty,
                TryRecvError::Disconnected => Seen::Disconnected,
            },
            Seen::Got,
        ));
        seen.push(rx.recv_timeout(Duration::from_millis(5)).map_or_else(
            |e| match e {
                RecvTimeoutError::Timeout => Seen::Timeout,
                RecvTimeoutError::Disconnected => Seen::Disconnected,
            },
            Seen::Got,
        ));
        // 收的一头放下了：发的报失败、原样交回。
        drop(rx);
        seen.push(match tx.send(7) {
            Ok(()) => Seen::Got(0),
            Err(SendError(v)) => Seen::Refused(v),
        });
        seen
    }};
}

#[test]
fn the_same_steps_give_the_same_results_as_the_standard_channel() {
    let ours = script!(channel);
    let std = script!(std::sync::mpsc::channel);
    assert_eq!(ours, std);
    assert_eq!(
        ours,
        [
            Seen::Got(1),
            Seen::Got(2),
            Seen::Got(3),
            Seen::Disconnected,
            Seen::Disconnected,
            Seen::Disconnected,
            Seen::Empty,
            Seen::Timeout,
            Seen::Refused(7),
        ]
    );
}

/// 放下时数一下：收的一头放下的那一刻，没收的消息当场放掉（同标准库的）。
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn unreceived_messages_are_dropped_when_the_receiver_goes() {
    for (name, ours) in [("ours", true), ("std", false)] {
        let dropped = Arc::new(AtomicUsize::new(0));
        if ours {
            let (tx, rx) = channel();
            tx.send(Counted(Arc::clone(&dropped))).unwrap();
            tx.send(Counted(Arc::clone(&dropped))).unwrap();
            drop(rx);
            assert_eq!(dropped.load(Ordering::SeqCst), 2, "{name}");
            drop(tx);
        } else {
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(Counted(Arc::clone(&dropped))).unwrap();
            tx.send(Counted(Arc::clone(&dropped))).unwrap();
            drop(rx);
            assert_eq!(dropped.load(Ordering::SeqCst), 2, "{name}");
            drop(tx);
        }
    }
}

/// 消息里带着这条通道自己的发送端：收的一头放下时放掉它不会卡住（锁外面放）。
#[test]
fn a_message_holding_its_own_sender_does_not_deadlock_on_drop() {
    struct Holds(#[allow(dead_code)] super::Sender<Holds>);
    let (tx, rx) = channel();
    tx.send(Holds(tx.clone())).unwrap();
    drop(tx);
    drop(rx);
}

/// 等着的收的一头：最后一个发送端在别的线程放下时醒过来报断开；别的线程发来的照收。
#[test]
fn a_waiting_receiver_wakes_for_a_message_and_for_the_last_sender_going() {
    let (tx, rx) = channel::<u32>();
    let other = tx.clone();
    let thread = std::thread::Builder::new()
        .spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            other.send(5).unwrap();
            std::thread::sleep(Duration::from_millis(20));
            drop(other);
        })
        .unwrap();
    drop(tx);
    assert_eq!(rx.recv(), Ok(5));
    assert_eq!(rx.recv(), Err(RecvError));
    thread.join().unwrap();
}

/// 到点前收到的照收；没收到的等够时长才回（不早回）。
#[test]
fn recv_timeout_waits_the_whole_time_and_takes_what_arrives_before() {
    let (tx, rx) = channel::<u32>();
    let start = Instant::now();
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(30)),
        Err(RecvTimeoutError::Timeout)
    );
    assert!(start.elapsed() >= Duration::from_millis(30));
    let thread = std::thread::Builder::new()
        .spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            tx.send(9).unwrap();
            tx
        })
        .unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(9));
    let tx = thread.join().unwrap();
    // 时长大到算不出到点的时刻：照 recv 等。
    tx.send(10).unwrap();
    assert_eq!(rx.recv_timeout(Duration::MAX), Ok(10));
    drop(tx);
    assert_eq!(
        rx.recv_timeout(Duration::MAX),
        Err(RecvTimeoutError::Disconnected)
    );
}

/// 几个线程一起发：一条不丢、不重，每个线程自己发的先后不乱。
#[test]
fn many_senders_lose_nothing_and_keep_each_ones_order() {
    const THREADS: u32 = 6;
    const EACH: u32 = 5000;
    let (tx, rx) = channel::<(u32, u32)>();
    let threads: Vec<_> = (0..THREADS)
        .map(|t| {
            let tx = tx.clone();
            std::thread::Builder::new()
                .spawn(move || {
                    for i in 0..EACH {
                        tx.send((t, i)).unwrap();
                    }
                })
                .unwrap()
        })
        .collect();
    drop(tx);
    let mut next = [0u32; THREADS as usize];
    let mut count = 0;
    while let Ok((t, i)) = rx.recv() {
        assert_eq!(next[t as usize], i, "线程 {t} 的先后");
        next[t as usize] += 1;
        count += 1;
    }
    assert_eq!(count, THREADS * EACH);
    for thread in threads {
        thread.join().unwrap();
    }
}

/// `for x in receiver` 收到断开为止（同标准库的）。
#[test]
fn iterating_the_receiver_ends_when_the_senders_go() {
    let (tx, rx) = channel();
    let thread = std::thread::Builder::new()
        .spawn(move || {
            for i in 0..3 {
                tx.send(i).unwrap();
            }
        })
        .unwrap();
    assert_eq!(rx.into_iter().collect::<Vec<_>>(), [0, 1, 2]);
    thread.join().unwrap();
}

#[test]
fn try_iter_takes_what_is_there_without_waiting() {
    let (tx, rx) = channel();
    for i in 0..3 {
        tx.send(i).unwrap();
    }
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), [0, 1, 2]);
    assert_eq!(rx.try_iter().count(), 0);
}

/// 一阵子发得多、收空了以后，队列的地方放掉（同标准库的不限长通道收完一块放一块）；平常一两条的不来回要、放。
#[test]
fn a_drained_burst_gives_its_room_back() {
    let (tx, rx) = channel();
    for i in 0..5000u32 {
        tx.send(i).unwrap();
    }
    assert!(rx.shared.lock().queue.capacity() >= 5000);
    for i in 0..4999u32 {
        assert_eq!(rx.recv(), Ok(i));
    }
    assert!(
        rx.shared.lock().queue.capacity() >= 5000,
        "还有一条：地方留着"
    );
    assert_eq!(rx.try_recv(), Ok(4999));
    assert_eq!(rx.shared.lock().queue.capacity(), 0, "收空了：放掉");
    tx.send(1).unwrap();
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(1)), Ok(1));
    let small = rx.shared.lock().queue.capacity();
    assert!(small > 0 && small <= super::KEEP, "小的留着：{small}");
}

/// 不算数的发送端（CT-1）：算数的都还在时发得出去；算数的全放下了，收的一头照样报断开，它也发不出去。
#[test]
fn a_weak_sender_does_not_keep_the_channel_open() {
    let (tx, rx) = channel::<u32>();
    let weak = tx.downgrade();
    weak.send(1).expect("发得出去");
    assert_eq!(rx.recv(), Ok(1));
    drop(tx);
    assert!(rx.recv().is_err(), "算数的全放下了就断开");
    assert!(weak.send(2).is_err());
}
