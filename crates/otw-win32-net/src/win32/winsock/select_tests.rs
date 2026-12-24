//! A select or WSAPoll that waited off the CPU and was ended meanwhile
//! (CancelIoEx, closesocket) is answered when its thread runs again,
//! without borrowing the shared state twice: qBittorrent 5.3.1 closing
//! its sockets on quit panicked the runner there (#1906).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::winsock::tests::{last_error, TestMemory};

const SOCKET: u32 = 0x44;
const SET: u32 = 0x1000;
const FDS: u32 = 0x2000;

fn ended_meanwhile(ctx: &ApiContext, memory: &TestMemory, end: End, poll: bool) {
    let mut pending = if poll {
        PendingSelect::poll(None, vec![(SOCKET, 0x100)])
    } else {
        PendingSelect { deadline: None, read: vec![SOCKET], write: Vec::new(), poll: Vec::new(), ended: None }
    };
    pending.ended = Some(end);
    ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().selects.insert(memory.current_thread(), pending);
}

/// select(0, {s}, NULL, NULL, NULL) made again after the wait was ended.
fn select_again(end: End) -> (u32, u32, Option<u32>) {
    let ctx = ApiContext::default();
    let mut memory = TestMemory::default();
    memory.write_u32(SET, 1).unwrap();
    memory.write_u32(SET + 4, SOCKET).unwrap();
    ended_meanwhile(&ctx, &memory, end, false);
    let outcome = select_waiting(&ctx, &mut memory, &[0, SET, 0, 0, 0], 5);
    (outcome.value, last_error(&ctx), memory.read_u32(SET))
}

/// WSAPoll({s, POLLRDNORM}, 1, -1) made again after the wait was ended.
fn poll_again(end: End) -> (u32, u32, Option<u32>) {
    let ctx = ApiContext::default();
    let mut memory = TestMemory::default();
    memory.write_u32(FDS, SOCKET).unwrap();
    memory.write_u32(FDS + 4, 0x100).unwrap();
    ended_meanwhile(&ctx, &memory, end, true);
    let outcome = super::super::poll::poll(&ctx, &mut memory, &[FDS, 1, u32::MAX], 3);
    (outcome.value, last_error(&ctx), memory.read_u32(FDS + 4).map(|v| v >> 16))
}

#[test]
fn a_select_cancelled_while_off_the_cpu_ends_with_wsaeintr() {
    let (value, error, _) = select_again(End::Cancelled);
    assert_eq!((value, error), (SOCKET_ERROR, WSAEINTR));
}

#[test]
fn a_select_whose_socket_was_closed_while_off_the_cpu_counts_it() {
    let (value, _, count) = select_again(End::Closed { socket: SOCKET, stream: true, handle: false });
    assert_eq!((value, count), (1, Some(1)));
}

#[test]
fn a_wsapoll_ended_while_off_the_cpu_answers_without_a_second_borrow() {
    let (value, error, _) = poll_again(End::Cancelled);
    assert_eq!((value, error), (SOCKET_ERROR, WSAEINTR));
    // closesocket: 1, revents POLLNVAL (4).
    let (value, _, revents) = poll_again(End::Closed { socket: SOCKET, stream: true, handle: false });
    assert_eq!((value, revents), (1, Some(4)));
}
