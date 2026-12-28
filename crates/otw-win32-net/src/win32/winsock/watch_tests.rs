//! A thread asleep since before its process selected its first socket
//! takes part in what socket activity tells (#2323): the thread that made
//! the selection runs the program's code, so the sleeper is the only one
//! there. No clock: what the other thread does is done from inside the
//! wait, right before its sleep, and the sleeps take no slow look.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::io::Write;
use ::std::net::{TcpListener, TcpStream};

use super::super::tests::outbound_sockets_permitted;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::kobj;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, Rc, RefCell};

const ADDRESS: u32 = 0x6400;
const FD_READ: u64 = 1;

/// A thread on a CPU of its own; what the others do in its sleeps, one
/// after another.
struct Sleeps {
    memory: Sparse,
    ctx: ApiContext,
    acts: std::collections::VecDeque<Box<dyn FnOnce(&ApiContext)>>,
}

impl GuestMemory for Sleeps {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        5
    }
    fn is_worker(&self) -> bool {
        true
    }
    fn others_running(&self) -> bool {
        true
    }
    fn sync_memory(&mut self) {
        if let Some(act) = self.acts.pop_front() {
            act(&self.ctx);
        }
    }
}

fn call(ctx: &ApiContext, m: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u64]) -> u32 {
    let outcome = crate::win32::x64::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.map_or(outcome.value, |wide| wide as u32)
}

/// The wait's result, its sleeps (ended by a wake, by time), and whether
/// it watched the sockets in each.
fn waits(port: u16, peer: impl FnOnce() -> TcpStream + 'static) -> (u32, (u32, u32), Vec<bool>) {
    crate::win32::sync::idle::no_slow_look_on_this_thread();
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let pid = crate::win32::tid::next_id();
    ctx.shared.borrow_mut().pid = pid;
    assert_eq!(call(&ctx, &mut m, "ws2_32.dll", "WSAStartup", &[0x0202, 0x500]), 0);
    let socket = u64::from(call(&ctx, &mut m, "ws2_32.dll", "socket", &[2, 1, 6]));
    let [high, low] = port.to_be_bytes();
    m.write_bytes(ADDRESS, &[2, 0, high, low, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&ctx, &mut m, "ws2_32.dll", "connect", &[socket, u64::from(ADDRESS), 16]), 0);
    let mut peer = peer();
    let event = u64::from(call(&ctx, &mut m, "kernel32.dll", "CreateEventW", &[0, 1, 0, 0]));
    let watched = Rc::new(RefCell::new(Vec::new()));
    let mut thread = Sleeps { memory: m, ctx: ctx.clone(), acts: Default::default() };
    let note = Rc::clone(&watched);
    thread.acts.push_back(Box::new(move |ctx| {
        note.borrow_mut().push(kobj::waited_for(pid, kobj::KEY_SOCKET));
        // (WSAEventSelect reads no memory.)
        assert_eq!(call(ctx, &mut Sparse::new(8), "ws2_32.dll", "WSAEventSelect", &[socket, event, FD_READ]), 0);
    }));
    let note = Rc::clone(&watched);
    thread.acts.push_back(Box::new(move |_| {
        note.borrow_mut().push(kobj::waited_for(pid, kobj::KEY_SOCKET));
        peer.write_all(b"x").unwrap();
        // (Open until the wait is over.)
        core::mem::forget(peer);
    }));
    let before = kobj::parks_of_this_thread();
    let result = call(&ctx, &mut thread, "kernel32.dll", "WaitForSingleObject", &[event, 0xFFFF_FFFF]);
    let after = kobj::parks_of_this_thread();
    let watched = watched.borrow().clone();
    (result, (after.0 - before.0, after.1 - before.1), watched)
}

#[test]
fn a_thread_asleep_before_the_first_selection_ends_its_wait_at_the_sockets_event() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = ::std::sync::mpsc::channel();
    ::std::thread::spawn(move || {
        let _ = tx.send(waits(port, move || listener.accept().unwrap().0));
    });
    let (result, (_, ran_out), watched) = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the wait slept on (no wake came)");
    assert_eq!(result, 0, "WAIT_OBJECT_0");
    assert_eq!(ran_out, 0, "no sleep ended by time");
    assert_eq!(watched, [false, true], "the selection had it watch the sockets");
}
