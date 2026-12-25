//! WSADuplicateSocket and WSASocket of a WSAPROTOCOL_INFO with the
//! structure above 4 GiB (#2028): written and read at its whole address,
//! a socket handed to its own process taken back from it, and
//! FROM_PROTOCOL_INFO's family, type and protocol the structure's; nothing
//! written in the low 64 KiB. No connection is made.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const H: u64 = 0x8_0000_0000;
/// WSADATA, not the calls' subject, low above the first 64 KiB.
const WSADATA: u64 = 0x2_0000;
const SOCKET_ERROR: u64 = 0xFFFF_FFFF;
const FROM_PROTOCOL_INFO: u64 = 0xFFFF_FFFF;

fn ws2(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = crate::win32::x64::call(ctx, m, "ws2_32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    u64::from(outcome.unwrap_or_else(|| panic!("{name}")).value)
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn a_protocol_info_above_4_gib_is_written_and_read_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    assert_eq!(ws2(&ctx, &mut m, "WSAStartup", &[0x0202, WSADATA]), 0);
    // FROM_PROTOCOL_INFO: AF_INET, SOCK_DGRAM, IPPROTO_UDP from the
    // structure (no socket named in it).
    let info = H;
    m.write_bytes_at(info, &[0; 0x274]).unwrap();
    m.write_u32_at(info + 76, 2).unwrap();
    m.write_u32_at(info + 88, 2).unwrap();
    m.write_u32_at(info + 92, 17).unwrap();
    let made = ws2(&ctx, &mut m, "WSASocketW", &[FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, info, 0, 0]);
    assert_ne!(made, SOCKET_ERROR, "the structure's family, type and protocol");
    // The socket handed to this very process: its WSAPROTOCOL_INFOW
    // written whole, and the same socket taken back from it.
    let pid = u64::from(ctx.shared.borrow().pid);
    let copy = H + 0x1000;
    for (duplicate, socket) in [("WSADuplicateSocketW", "WSASocketW"), ("WSADuplicateSocketA", "WSASocketA")] {
        assert_eq!(ws2(&ctx, &mut m, duplicate, &[made, pid, copy]), 0, "{duplicate}");
        let reserved = m.read_u32_at(copy + 112).unwrap();
        assert_ne!(reserved, 0, "{duplicate}: dwProviderReserved");
        assert_eq!(m.read_u32_at(copy + 76), Some(2));
        let taken = ws2(&ctx, &mut m, socket, &[FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, copy, 0, 0]);
        assert_eq!(taken, u64::from(reserved), "{socket}: the socket it names");
    }
    low_half_untouched(&m);
}
