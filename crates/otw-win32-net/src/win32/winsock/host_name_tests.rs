//! gethostname and GetHostNameW, replayed against what Windows printed
//! for `host2046.c` (`testdata/host2046-windows.txt`, the same on Server
//! 2025 and 2022, 64-bit and 32-bit): the name in a buffer of its length
//! and a character more, of 256 and of 0, and with no buffer. Too small or
//! none: -1 and WSAEFAULT, the buffer untouched; GetHostNameW's size in
//! characters. libuv's uv_os_gethostname looks GetHostNameW up with
//! GetProcAddress and fails with ENOSYS without it; VS Code's start ended
//! there (#2046).
//!
//! The name is OTW's (the probe's is the runner's): its length stands in
//! the lines for the runner's. Not replayed: the two calls before
//! WSAStartup (WSANOTINITIALISED on Windows).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, ImportName};

const WINDOWS: &str = include_str!("testdata/host2046-windows.txt");
const BUF: u32 = 0x4000;

fn ws2(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> (i32, u32) {
    let r = crate::win32::winsock::dispatch(ctx, m, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value as i32;
    (r, if r < 0 { ctx.shared.borrow().ext.get::<super::WinSockState>().last_error } else { 0 })
}

#[test]
fn the_host_name_comes_in_ansi_and_utf16_as_on_windows() {
    let host = crate::win32::netcfg::host_name();
    let windows: Vec<String> = WINDOWS.lines().filter(|l| !l.starts_with("before startup")).map(|l| l.replace("len=13", &format!("len={}", host.len()))).collect();
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        assert_eq!(ws2(&ctx, &mut m, "WSAStartup", &[0x0202, 0x500]).0, 0);
        let mut out = vec![format!("found={}", u8::from(crate::win32::winsock::arg_count("GetHostNameW").is_some()))];
        let length = host.len() as u32;
        let cases = [("length", length, true), ("length+1", length + 1, true), ("256", 256, true), ("0", 0, true)];
        for (what, size, buffer) in cases.into_iter().chain([("null", 256, false)]) {
            for wide in [false, true] {
                m.write_bytes(BUF, &[b'#'; 1024]).unwrap();
                let name = if wide { "GetHostNameW" } else { "gethostname" };
                let (r, e) = ws2(&ctx, &mut m, name, &[if buffer { BUF } else { 0 }, size]);
                let untouched = buffer && m.read_bytes(BUF, 1).unwrap()[0] == b'#';
                let first = if untouched { "untouched" } else { "written" };
                if wide {
                    let units: Vec<u16> = m.read_bytes(BUF, 1024).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
                    let text = String::from_utf16_lossy(&units);
                    let (same, len) = if r == 0 { (u8::from(text == host), units.len()) } else { (0, 0) };
                    out.push(format!("GetHostNameW {what}: ret={r} err={e} same={same} len={len} first={first}"));
                } else {
                    out.push(format!("gethostname {what}: ret={r} err={e} first={first}"));
                }
            }
        }
        assert_eq!(out, windows, "{}", if x64 { "x64" } else { "x86" });
    }
}
