//! A pipe's writes larger than the room in their reader's buffer (#1542),
//! as `pipe1518.c` round q1542 measured them; the whole round is replayed
//! in `ipc::message_tests`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A pipe whose reader (side 0) holds `size` bytes.
fn pipe(size: u32, message: bool) -> Pipe {
    Pipe { sizes: [size; 2], message, connected: true, ..Pipe::default() }
}

fn write(p: &mut Pipe, len: usize, pid: u32) -> Option<u64> {
    p.write_into(0, &vec![b'w'; len], Stalled { pid, blocking: true, ..Stalled::default() })
}

fn read(p: &mut Pipe, len: usize) -> usize {
    p.take_bytes(0, len, false).map_or(0, |t| t.bytes.len())
}

/// CreatePipe(0)'s 4096 bytes take a write of 4096 at once; one of 4097
/// is in the pipe whole and done once a byte of it was read
/// (`q-anon-write4096`, `q-anon10000-*`).
#[test]
fn a_write_is_done_once_what_is_unread_fits() {
    let mut p = pipe(4096, false);
    assert_eq!(write(&mut p, 4096, 1), None);
    assert_eq!(read(&mut p, 1 << 20), 4096);
    let id = write(&mut p, 10000, 1).expect("waits");
    assert_eq!(p.inbound[0].len(), 10000, "in the pipe whole");
    assert_eq!(read(&mut p, 5903), 5903);
    assert_eq!(p.outcome(0, id), None, "4097 unread");
    assert_eq!(read(&mut p, 1), 1);
    assert_eq!(p.outcome(0, id), Some(Outcome::Done));
    assert_eq!(read(&mut p, 1 << 20), 4096);
}

/// What was there before counts (`q-anon-more200-*`); a pipe of size 0
/// holds every write but an empty one until all of it was read
/// (`q-size0-*`).
#[test]
fn what_waits_before_a_write_counts_and_size_0_holds_every_byte() {
    let mut p = pipe(4096, false);
    assert_eq!(write(&mut p, 4000, 1), None);
    let id = write(&mut p, 200, 1).unwrap();
    read(&mut p, 103);
    assert_eq!(p.outcome(0, id), None);
    read(&mut p, 1);
    assert_eq!(p.outcome(0, id), Some(Outcome::Done));

    let mut p = pipe(0, false);
    assert_eq!(write(&mut p, 0, 1), None);
    let id = write(&mut p, 5, 1).unwrap();
    read(&mut p, 2);
    assert_eq!(p.outcome(0, id), None);
    read(&mut p, 3);
    assert_eq!(p.outcome(0, id), Some(Outcome::Done));
}

/// A write made while one waits goes into the pipe once that one is done
/// (`q-anon-two-*`: 5000 waiting, not 10000).
#[test]
fn a_write_behind_a_waiting_one_goes_in_after_it() {
    let mut p = pipe(4096, false);
    let first = write(&mut p, 5000, 1).unwrap();
    let second = write(&mut p, 5000, 1).unwrap();
    assert_eq!(p.inbound[0].len(), 5000);
    assert_eq!(read(&mut p, 5000), 5000);
    assert_eq!(p.outcome(0, first), Some(Outcome::Done));
    assert_eq!(p.inbound[0].len(), 5000, "the second went in");
    assert_eq!(p.outcome(0, second), None, "and waits: 5000 over 4096");
    read(&mut p, 1 << 20);
    assert_eq!(p.outcome(0, second), Some(Outcome::Done));
}

/// Cancelled after 3000 of 10000 were read: the 7000 unread go, the bytes
/// before it stay, those after it come nearer (`q-anon-cancel-*`); a
/// message pipe's message goes with them.
#[test]
fn a_cancelled_write_takes_its_unread_bytes_back() {
    let mut p = pipe(4096, false);
    p.push(0, b"abc");
    let id = write(&mut p, 10000, 1).unwrap();
    read(&mut p, 3003);
    assert!(p.cancel_writes(0, |s| s.id == id));
    assert_eq!(p.outcome(0, id), Some(Outcome::Cancelled));
    assert!(p.inbound[0].is_empty());

    let mut p = pipe(16, true);
    p.push(0, b"first");
    let id = write(&mut p, 100, 1).unwrap();
    let queued = write(&mut p, 20, 1).unwrap();
    assert!(p.cancel_writes(0, |s| s.id == id));
    assert_eq!(p.messages[0].iter().copied().collect::<Vec<_>>(), [5, 20], "the queued one went in");
    assert_eq!(p.outcome(0, queued), None, "25 over 16");
    assert_eq!(read(&mut p, 9), 9);
    assert_eq!(p.outcome(0, queued), Some(Outcome::Done), "16 unread");
}

/// The reader closing ends it with ERROR_BROKEN_PIPE (`q-anon-close-write`),
/// unless it was done before; its process ending takes its bytes back
/// (`q-anon-terminated-*`).
#[test]
fn the_reader_closing_breaks_it_and_its_process_ending_takes_it_back() {
    let mut p = pipe(16, false);
    let id = write(&mut p, 100, 1).unwrap();
    p.closed[0] = true;
    assert_eq!(p.outcome(0, id), Some(Outcome::Broken));

    let mut p = pipe(16, false);
    let mine = write(&mut p, 100, 7).unwrap();
    let theirs = write(&mut p, 30, 8).unwrap();
    p.process_gone(7);
    assert_eq!(p.inbound[0].len(), 30, "theirs went in");
    assert_eq!(p.outcome(0, mine), Some(Outcome::Broken), "forgotten");
    assert_eq!(p.outcome(0, theirs), None);
}

/// The read that ends a waiting write names its writer to wake, once; a
/// read that leaves it waiting does not.
#[test]
fn the_read_that_makes_room_wakes_the_writer() {
    let mut p = pipe(16, false);
    write(&mut p, 100, 7).unwrap();
    read(&mut p, 83);
    assert!(p.wake.is_empty(), "17 unread: it waits");
    read(&mut p, 1);
    assert_eq!(std::mem::take(&mut p.wake), [7]);
    read(&mut p, 1);
    assert!(p.wake.is_empty(), "woken once");
}

/// A blocking write of a thread that cannot come off the CPU returns with
/// the read that makes room: the test's fallback look is 10 s away, and
/// nothing here sleeps.
#[test]
fn a_blocked_write_returns_with_the_read() {
    let wide = |o: Option<ApiOutcome>| o.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let pid = crate::win32::tid::next_id();
    let (r, w) = {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        ctx.shared.borrow_mut().pid = pid;
        assert_eq!(wide(call(&ctx, &mut m, "CreatePipe", &[0x100, 0x108, 0, 16])), 1);
        (m.read_u64(0x100).unwrap(), m.read_u64(0x108).unwrap())
    };
    let (tx, rx) = ::std::sync::mpsc::channel();
    let writer = ::std::thread::spawn(move || {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        ctx.shared.borrow_mut().pid = pid;
        m.write_bytes(0x1000, &[b'w'; 100]).unwrap();
        let ret = wide(call(&ctx, &mut m, "WriteFile", &[w, 0x1000, 100, 0x200, 0]));
        tx.send((ret, m.read_u32(0x200).unwrap())).unwrap();
    });
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    ctx.shared.borrow_mut().pid = pid;
    // Until the write is in the pipe (its push moves the change count).
    let (pipe, _) = pipe_end(&ctx, r as u32).unwrap();
    loop {
        let generation = kobj::generation();
        if kobj::with(|k| !k.pipes[&pipe].stalled[0].is_empty()) {
            break;
        }
        kobj::wait_change(generation, std::time::Duration::from_secs(10));
    }
    assert_eq!(wide(call(&ctx, &mut m, "ReadFile", &[r, 0x1000, 84, 0x200, 0])), 1);
    let (ret, n) = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("woken by the read");
    assert_eq!((ret, n), (1, 100));
    writer.join().unwrap();
    assert_eq!(wide(call(&ctx, &mut m, "ReadFile", &[r, 0x1000, 64, 0x200, 0])), 1);
    assert_eq!(m.read_u32(0x200), Some(16));
    call(&ctx, &mut m, "CloseHandle", &[r]);
    call(&ctx, &mut m, "CloseHandle", &[w]);
}

/// A process's handles closing at its end take its waiting writes back
/// first (`kobj::close_all`).
#[test]
fn a_process_ending_takes_its_waiting_writes_back() {
    let (pid, reader) = (crate::win32::tid::next_id(), crate::win32::tid::next_id());
    let pipe = kobj::with(|k| {
        let pipe = k.new_pipe("");
        let p = k.pipes.get_mut(&pipe).unwrap();
        p.sizes = [16; 2];
        p.connected = true;
        k.create(reader, Object::PipeEnd { pipe, side: 0 }).unwrap();
        k.create(pid, Object::PipeEnd { pipe, side: 1 }).unwrap();
        let p = k.pipes.get_mut(&pipe).unwrap();
        write(p, 100, pid).unwrap();
        k.close_all(pid);
        pipe
    });
    kobj::with(|k| {
        let p = &k.pipes[&pipe];
        assert!(p.inbound[0].is_empty() && p.stalled[0].is_empty());
        assert!(p.closed[1]);
    });
    kobj::with(|k| k.close_all(reader));
}
