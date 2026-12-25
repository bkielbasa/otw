//! MPR's calls of a 64-bit program whose NETRESOURCEs, names, buffers and
//! outs are above 4 GiB (#2028), through the real dispatch: names read
//! where the program has them (a name read at its low half would be
//! empty, another error), the user name, the last error's texts, the
//! enumeration's handle 8 bytes, its entries and their string pointers
//! whole; nothing written in the low 64 KiB. W and A alike.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::netfs::errors;
use crate::win32::nt6::testing::High;
use crate::win32::nt6::{read_text_at, write_text_at};
use crate::win32::smb::wnet_enum;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const H: u64 = 0x8_0000_0000;
const RESOURCE: u64 = H;
const LOCAL: u64 = H + 0x100;
const REMOTE: u64 = H + 0x200;
const BUFFER: u64 = H + 0x1000;
const LENGTH: u64 = H + 0x300;
const ERROR: u64 = H + 0x310;
const NAME_BUFFER: u64 = H + 0x400;
const HANDLE: u64 = H + 0x500;
const COUNT: u64 = H + 0x510;
const SIZE: u64 = H + 0x520;

fn mpr(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let outcome = crate::win32::x64::call(ctx, m, "mpr.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    outcome.unwrap_or_else(|| panic!("{name} not handled")).value
}

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().token.user.name = "runneradmin".into();
    (ctx, High::new())
}

#[test]
fn a_64_bit_programs_names_buffers_and_outs_above_4_gib_are_whole() {
    for (suffix, wide) in [("W", true), ("A", false)] {
        let (ctx, mut m) = x64();
        let f = |name: &str| format!("{name}{suffix}");
        // WNetAddConnection2: a local name that is no drive is refused
        // before any share is asked (read cut it would be empty, and the
        // empty remote name BAD_NET_NAME).
        m.write_bytes_at(RESOURCE, &[0; 48]).unwrap();
        write_text_at(&mut m, LOCAL, "Q", wide);
        write_text_at(&mut m, REMOTE, r"\\server\share", wide);
        m.write_u64_at(RESOURCE + 16, LOCAL).unwrap();
        m.write_u64_at(RESOURCE + 24, REMOTE).unwrap();
        assert_eq!(mpr(&ctx, &mut m, &f("WNetAddConnection2"), &[RESOURCE, 0, 0, 0]), errors::BAD_DEVICE, "{suffix}");
        assert_eq!(mpr(&ctx, &mut m, &f("WNetAddConnection3"), &[0x100, RESOURCE, 0, 0, 0]), errors::BAD_DEVICE);
        assert_eq!(mpr(&ctx, &mut m, &f("WNetAddConnection"), &[REMOTE, 0, LOCAL]), errors::BAD_DEVICE);
        // WNetGetConnection of a drive: not mapped (an empty name read
        // cut: BAD_DEVICE).
        write_text_at(&mut m, LOCAL, "Q:", wide);
        m.write_u32_at(LENGTH, 64).unwrap();
        assert_eq!(mpr(&ctx, &mut m, &f("WNetGetConnection"), &[LOCAL, NAME_BUFFER, LENGTH]), errors::NOT_CONNECTED);
        // WNetGetUser: the user's name in the buffer, its length asked
        // for first.
        m.write_u32_at(LENGTH, 4).unwrap();
        assert_eq!(mpr(&ctx, &mut m, &f("WNetGetUser"), &[0, NAME_BUFFER, LENGTH]), errors::MORE_DATA);
        assert_eq!(m.read_u32_at(LENGTH), Some(12));
        assert_eq!(mpr(&ctx, &mut m, &f("WNetGetUser"), &[0, NAME_BUFFER, LENGTH]), 0);
        assert_eq!(read_text_at(&mut m, NAME_BUFFER, wide), "runneradmin");
        // WNetGetUser of a name: not connected (read cut: empty, the user).
        assert_eq!(mpr(&ctx, &mut m, &f("WNetGetUser"), &[LOCAL, NAME_BUFFER, LENGTH]), errors::NOT_CONNECTED);
        // WNetGetLastError: no error, empty texts.
        m.write_u32_at(ERROR, 0xEEEE).unwrap();
        write_text_at(&mut m, NAME_BUFFER, "old", wide);
        write_text_at(&mut m, BUFFER, "old", wide);
        assert_eq!(mpr(&ctx, &mut m, &f("WNetGetLastError"), &[ERROR, NAME_BUFFER, 16, BUFFER, 16]), 0);
        assert_eq!(m.read_u32_at(ERROR), Some(0));
        assert_eq!((read_text_at(&mut m, NAME_BUFFER, wide), read_text_at(&mut m, BUFFER, wide)), (String::new(), String::new()));
        // WNetOpenEnum from a NETRESOURCE naming another server below the
        // global network: BAD_NETPATH (read cut: no start, a handle).
        m.write_bytes_at(RESOURCE, &[0; 48]).unwrap();
        write_text_at(&mut m, REMOTE, r"\\elsewhere", wide);
        m.write_u64_at(RESOURCE + 24, REMOTE).unwrap();
        assert_eq!(mpr(&ctx, &mut m, &f("WNetOpenEnum"), &[2, 0, 0, RESOURCE, HANDLE]), errors::BAD_NETPATH);
        // The global network's provider: the handle 8 bytes, the entry
        // and its strings' pointers into the buffer whole.
        m.write_u64_at(HANDLE, u64::MAX).unwrap();
        assert_eq!(mpr(&ctx, &mut m, &f("WNetOpenEnum"), &[2, 0, 0, 0, HANDLE]), 0);
        let handle = m.read_u64_at(HANDLE).unwrap();
        assert!(handle != 0 && handle <= u64::from(u32::MAX), "the handle 8 bytes: {handle:x}");
        m.write_u32_at(COUNT, u32::MAX).unwrap();
        m.write_u32_at(SIZE, 0x400).unwrap();
        assert_eq!(mpr(&ctx, &mut m, &f("WNetEnumResource"), &[handle, COUNT, BUFFER, SIZE]), 0);
        assert_eq!(m.read_u32_at(COUNT), Some(1));
        let remote = m.read_u64_at(BUFFER + 24).unwrap();
        let provider = m.read_u64_at(BUFFER + 40).unwrap();
        assert!((BUFFER..BUFFER + 0x400).contains(&remote), "lpRemoteName in the buffer: {remote:x}");
        assert_eq!(read_text_at(&mut m, remote, wide), wnet_enum::PROVIDER);
        assert_eq!(read_text_at(&mut m, provider, wide), wnet_enum::PROVIDER);
        assert_eq!(mpr(&ctx, &mut m, "WNetCloseEnum", &[handle]), 0);
        let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
        assert!(written.is_empty(), "written at the low halves: {written:x?}");
    }
}
