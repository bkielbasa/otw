//! WSAStringToAddressW and WSAAddressToStringW as a 32- or a 64-bit
//! program's WS2_32 import calls them (`SystemCalls::call`, the 64-bit
//! last error in the thread's TEB), against Windows' answers
//! (`api1906.c`, the same on x86 and x64, #1906). CPython 3.15's
//! `_overlapped.ConnectEx` reads asyncio's `('127.0.0.1', port)` with
//! WSAStringToAddressW into a SOCKADDR_IN of 16 bytes (#1913).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, ImportName};

const WINDOWS: &str = include_str!("testdata/api1906-windows.txt");

const TEXT: u32 = 0x100;
const LEN: u32 = 0x300;
const OUT: u32 = 0x400;
const ADDR: u32 = 0x600;
const BEEF: u32 = 0xBEEF;
const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;

fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!(" {key}=")).unwrap_or_else(|| panic!("{key} in {line}")) + key.len() + 2;
    line[at..].split(' ').next().unwrap()
}

fn measured(label: &str) -> &'static str {
    let prefix = format!("{label} ");
    WINDOWS.lines().find(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("{label} measured"))
}

struct Program {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Program {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    /// The call, SetLastError(0xBEEF) before it; its answer and
    /// WSAGetLastError's after it.
    fn call(&mut self, name: &str, args: &[u32]) -> (i32, u32) {
        self.ctx.shared.borrow_mut().last_error = BEEF;
        if self.x64 {
            let teb = self.m.current_tib();
            self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, BEEF).unwrap();
        }
        let value = self.ws2(name, args);
        (value as i32, self.ws2("WSAGetLastError", &[]))
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = Args::from_wide(&args.iter().map(|&a| u64::from(a)).collect::<Vec<_>>(), self.x64);
        SystemCalls::call(&self.ctx, &mut self.m, "WS2_32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    fn hex(&mut self, at: u32, length: u32) -> String {
        self.m.read_bytes(at, length as usize).unwrap().iter().map(|b| format!("{b:02x}")).collect()
    }
}

#[test]
fn text_becomes_an_address_in_32_and_64_bit_programs() {
    let cases = [
        ("s2a-v4", "1.2.3.4", AF_INET, 16),
        ("s2a-v4-port", "1.2.3.4:80", AF_INET, 16),
        ("s2a-v4-port0", "1.2.3.4:0", AF_INET, 16),
        ("s2a-v4-name", "localhost", AF_INET, 16),
        ("s2a-v4-room8", "1.2.3.4", AF_INET, 8),
        ("s2a-v6-port", "[::1]:443", AF_INET6, 28),
        ("s2a-v6-scope-port", "[fe80::1%5]:80", AF_INET6, 28),
    ];
    for x64 in [false, true] {
        for (label, text, family, room) in cases {
            let line = measured(label);
            let mut p = Program::new(x64);
            crate::win32::unicode::write_wide(&mut p.m, TEXT, &text.encode_utf16().collect::<Vec<_>>(), true);
            let _ = p.m.write_bytes(OUT, &[0xCC; 40]);
            let _ = p.m.write_u32(LEN, room);
            let (ret, wsa) = p.call("WSAStringToAddressW", &[TEXT, family, 0, OUT, LEN]);
            let shown = if room < 40 { room } else { 40 };
            let got = format!("ret={ret} wsa={wsa} len={} bytes={}", p.m.read_u32(LEN).unwrap(), p.hex(OUT, shown));
            assert_eq!(got, line.split_once(' ').unwrap().1, "{label} x64={x64}");
        }
    }
}

#[test]
fn an_address_becomes_text_in_32_and_64_bit_programs() {
    let mut v4 = vec![2u8, 0, 0, 80, 1, 2, 3, 4];
    v4.resize(16, 0);
    let mut v6 = vec![0u8; 28];
    v6[0] = 23;
    v6[2..4].copy_from_slice(&80u16.to_be_bytes());
    v6[8..10].copy_from_slice(&[0xFE, 0x80]);
    v6[23] = 1;
    v6[24] = 5;
    let cases = [("a2s-v4-port", &v4, 16, 64), ("a2s-v4-room10", &v4, 16, 10), ("a2s-v6-scope-port", &v6, 28, 64), ("a2s-v6-room5", &v6, 28, 5)];
    for x64 in [false, true] {
        for (label, address, length, room) in cases {
            let line = measured(label);
            let mut p = Program::new(x64);
            let _ = p.m.write_bytes(ADDR, address);
            let _ = p.m.write_bytes(OUT, &[b'#'; 128]);
            let _ = p.m.write_u32(LEN, room);
            let (ret, wsa) = p.call("WSAAddressToStringW", &[ADDR, length, 0, OUT, LEN]);
            assert_eq!(ret.to_string(), field(line, "ret"), "{label} x64={x64}");
            assert_eq!(wsa.to_string(), field(line, "wsa"), "{label} x64={x64}");
            assert_eq!(p.m.read_u32(LEN).unwrap().to_string(), field(line, "len"), "{label} x64={x64}");
            if ret == 0 {
                let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut p.m, OUT));
                assert_eq!(text, field(line, "text"), "{label} x64={x64}");
            } else {
                assert_eq!(p.m.read_bytes(OUT, 1), Some(vec![b'#']), "{label} x64={x64}: the buffer left alone");
            }
        }
    }
}
