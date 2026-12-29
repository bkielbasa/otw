//! A process another ends while its thread waits in a socket call ends at
//! once (#2745). The calls' loops ask only whether to stop, and the end is
//! first seen in their sleep: before, the call went round for good, the
//! process's lock held. No clock: the thread takes no slow look, and a
//! call that does not return fails the test's bounded wait for it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::net::TcpListener;
use ::std::sync::mpsc::channel;

use super::super::tests::outbound_sockets_permitted;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::kobj;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const BUF: u32 = 0x10_0000;
const ADDRESS: u32 = 0x6400;
const FDS: u32 = 0x6D00;
const LOST: ::std::time::Duration = ::std::time::Duration::from_secs(20);

/// Memory whose process stops once it is told to end, as a runner's.
struct Program(Sparse, Option<u32>);

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn end_process(&mut self, code: u32) -> bool {
        self.1.get_or_insert(code);
        true
    }
    fn stopping(&self) -> bool {
        self.1.is_some()
    }
}

fn ws2(ctx: &ApiContext, m: &mut Program, name: &str, args: &[u64]) -> u32 {
    let outcome = crate::win32::x64::call(ctx, m, "ws2_32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.map_or(outcome.value, |wide| wide as u32)
}

#[test]
fn a_socket_call_that_waits_ends_with_its_process() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    for name in ["recv", "select"] {
        let pid = kobj::with(|k| k.new_pid(0, false));
        let (say, said) = channel();
        ::std::thread::spawn(move || {
            crate::win32::sync::idle::no_slow_look_on_this_thread();
            let (ctx, m) = crate::win32::nt6::testing::x64();
            ctx.shared.borrow_mut().pid = pid;
            let mut m = Program(m, None);
            assert_eq!(ws2(&ctx, &mut m, "WSAStartup", &[0x0202, 0x500]), 0);
            let s = u64::from(ws2(&ctx, &mut m, "socket", &[2, 1, 6]));
            let [high, low] = port.to_be_bytes();
            m.write_bytes(ADDRESS, &[2, 0, high, low, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(ws2(&ctx, &mut m, "connect", &[s, u64::from(ADDRESS), 16]), 0);
            match name {
                "recv" => ws2(&ctx, &mut m, "recv", &[s, u64::from(BUF), 8, 0]),
                _ => {
                    m.write_u32(FDS, 1).unwrap();
                    m.write_bytes(FDS + 8, &s.to_le_bytes()).unwrap();
                    ws2(&ctx, &mut m, "select", &[0, u64::from(FDS), 0, 0, 0])
                }
            };
            let _ = say.send(m.1);
        });
        // (Its peer, which says nothing.)
        let _peer = listener.accept().unwrap();
        let deadline = ::std::time::Instant::now() + LOST;
        while !kobj::waited_for(pid, kobj::KEY_SOCKET_WAIT) {
            assert!(::std::time::Instant::now() < deadline, "{name} waits");
            ::std::thread::yield_now();
        }
        assert!(crate::win32::procs::terminate(pid, 0x2745));
        assert_eq!(said.recv_timeout(LOST).unwrap_or_else(|_| panic!("{name} goes on")), Some(0x2745), "{name}");
    }
}
