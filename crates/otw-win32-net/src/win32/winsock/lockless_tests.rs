//! WinSock's calls answered without the process's lock (#2372,
//! `lockless::pure`): `__WSAFDIsSet` and the byte swaps give what
//! WinSock gives with the lock, for a 32-bit program and a 64-bit one
//! whose fd_set is above 4 GiB, and pop the arguments WinSock says.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{widen, Args}};
use crate::win32::lockless::{self, pure, Memory};
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{ApiContext, GuestMemory};

/// A subsystem's memory as a call without the lock uses it.
struct Whole<'a>(&'a mut dyn GuestMemory);

impl Memory for Whole<'_> {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes_at(va, len)
    }
    fn write(&mut self, _va: u64, _bytes: &[u8]) -> Option<()> {
        panic!("these calls write nothing")
    }
    fn read_present(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes_at(va, len)
    }
}

/// The call with the lock: what it leaves in RAX (EAX).
fn with_lock(x64: bool, m64: &mut High, m32: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    let import = ImportName::ByName(name.into());
    if x64 {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let outcome = crate::win32::x64::call(&ctx, m64, "ws2_32.dll", &import, &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or_else(|| widen(outcome.value))
    } else {
        let ctx = ApiContext::default();
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let outcome = super::dispatch(&ctx, m32, &import, &narrow).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(pure::args32(name), Some(outcome.arg_count), "{name}: the arguments the call pops");
        u64::from(outcome.value)
    }
}

/// The call without it.
fn without_lock(x64: bool, m64: &mut High, m32: &mut Sparse, name: &str, args: &[u64]) -> Option<u64> {
    let memory: &mut dyn GuestMemory = if x64 { m64 } else { m32 };
    pure::answer(name, x64, args, &mut Whole(memory)).map(|answer| answer.value)
}

#[test]
fn fd_is_set_answers_without_the_lock_as_winsock_does_with_it() {
    for x64 in [false, true] {
        // (The 64-bit MSYS2 runtime's heap: a low half of 0.)
        let at: u64 = if x64 { 0x8_0000_0000 } else { 0x0012_F000 };
        let size = if x64 { 8 } else { 4 };
        let (mut m64, mut m32) = (High::new(), Sparse::new(4));
        let mut put = |at: u64, bytes: &[u8]| {
            let memory: &mut dyn GuestMemory = if x64 { &mut m64 } else { &mut m32 };
            memory.write_bytes_at(at, bytes).unwrap();
        };
        // Three sockets; a full set of 64; a count past FD_SETSIZE; an
        // empty set.
        let sets: [(u64, Vec<u64>); 4] = [(at, vec![0x1F4, 0x2C8, 0x33C]), (at + 0x1000, (0..64).map(|i| 0x400 + i * 4).collect()), (at + 0x2000, (0..65).map(|i| 0x800 + i * 4).collect()), (at + 0x3000, vec![])];
        for (set, sockets) in &sets {
            put(*set, &(sockets.len() as u32).to_le_bytes());
            for (index, socket) in sockets.iter().enumerate() {
                put(set + (size + index * size) as u64, &socket.to_le_bytes()[..size]);
            }
        }
        let mut asked = 0;
        for (set, sockets) in &sets {
            for socket in sockets.iter().copied().chain([0, 3, 0x200, 0x4FC, 0x500, 0x900, u64::from(u32::MAX)]) {
                for set in [*set, 0] {
                    let with = with_lock(x64, &mut m64, &mut m32, "__WSAFDIsSet", &[socket, set]);
                    assert_eq!(without_lock(x64, &mut m64, &mut m32, "__WSAFDIsSet", &[socket, set]), Some(with), "x64 {x64}: socket {socket:#x} in the set at {set:#x}");
                    asked += 1;
                }
            }
        }
        assert!(asked > 300);
        // (What the comparison compared: in the first set, not the third.)
        assert_eq!(without_lock(x64, &mut m64, &mut m32, "__WSAFDIsSet", &[0x2C8, at]), Some(1), "x64 {x64}");
        assert_eq!(without_lock(x64, &mut m64, &mut m32, "__WSAFDIsSet", &[0x800, at + 0x2000]), Some(0), "x64 {x64}: 65 sockets are no set");
    }
}

#[test]
fn the_byte_swaps_answer_without_the_lock_as_winsock_does_with_it() {
    for x64 in [false, true] {
        let (mut m64, mut m32) = (High::new(), Sparse::new(4));
        for name in ["htonl", "ntohl", "htons", "ntohs"] {
            for value in [0u64, 1, 0x0102_0304, 0x0000_FFFF, 0xFFFF_0000, 0xFFFF_FFFF, 0x8000_0001, 0x1234] {
                let with = with_lock(x64, &mut m64, &mut m32, name, &[value]);
                assert_eq!(without_lock(x64, &mut m64, &mut m32, name, &[value]), Some(with), "x64 {x64}: {name}({value:#x})");
            }
        }
    }
}

#[test]
fn winsocks_imports_are_these_calls_by_name_and_by_ordinal() {
    // The ordinals `pure::winsock_ordinal` names are WinSock's own
    // (`ordinal_name`): Firefox imports them so.
    for (ordinal, name) in [(8, "htonl"), (9, "htons"), (14, "ntohl"), (15, "ntohs"), (151, "__WSAFDIsSet")] {
        for dll in ["WSOCK32.dll", "ws2_32.dll"] {
            assert_eq!(super::ordinal_name(dll, ordinal), Some(name), "{dll}");
            assert_eq!(pure::winsock_ordinal(dll, &format!("#{ordinal}")), Some(name), "{dll}");
        }
        assert_eq!(lockless::name_of(lockless::code(&format!("ws2_32.dll!{name}"))), Some(name));
        assert_eq!(pure::args32(name), super::arg_count(name), "{name}");
    }
    assert_eq!(pure::winsock_ordinal("WSOCK32.dll", "#3"), None, "closesocket takes the lock");
}
