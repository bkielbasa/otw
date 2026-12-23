//! A socket's information calls (#1596): `ntfile1599.c sock1596` replayed
//! in a 64-bit and a 32-bit process on the same six sockets (TCP made
//! with overlapped I/O and without, a listener, a connection's two ends,
//! UDP), its lines printed as the probe prints them and compared, every
//! one, with what Windows printed (Server 2025; 2022 and the 32-bit run
//! print the same).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::tests::outbound_sockets_permitted;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, ImportName};

const WINDOWS64: &str = include_str!("testdata/ntfile1599-sock1596-windows.txt");
const WINDOWS32: &str = include_str!("testdata/ntfile1599-sock1596-x86-windows.txt");

const IO: u32 = 0x2800;
const INFO: u32 = 0x3000;
const OUT: u32 = 0x3800;
const ADDRESS: u32 = 0x3900;
const TEXT: u32 = 0x3A00;
const BUF: u32 = 0x8000;
const BEEF: u32 = 0xbeef;

/// C's `%#lx`: 0 without a prefix.
fn hex(value: u64) -> String {
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

/// Memory whose first page is not there (the probe's bad buffer, 0x10).
struct Guarded(Sparse);

impl GuestMemory for Guarded {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        (va >= 0x1000).then_some(())?;
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        (va >= 0x1000).then_some(())?;
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        self.0.ptr_size()
    }
    fn current_tib(&self) -> u32 {
        self.0.current_tib()
    }
}

struct Probe {
    ctx: ApiContext,
    m: Guarded,
    x64: bool,
    lines: Vec<String>,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut p = Self { ctx, m: Guarded(Sparse::new(if x64 { 8 } else { 4 })), x64, lines: Vec::new() };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p
    }

    fn ptr(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap().value
    }

    /// KERNEL32's `name`, the last error 0xbeef before: its value and the
    /// last error after.
    fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = BEEF;
        let teb = self.m.current_tib();
        self.m.0.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, BEEF).unwrap();
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        let error = if self.x64 { self.m.0.read_u32(teb + crate::win32::native::TEB_LAST_ERROR).unwrap() } else { self.ctx.shared.borrow().last_error };
        (value, error)
    }

    /// NTDLL's `name`: its NTSTATUS.
    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        let outcome = crate::win32::nt::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value)) as u32
    }

    fn io_reset(&mut self) {
        let ptr = self.ptr();
        self.m.write_ptr(IO, 0x1111).unwrap();
        self.m.write_ptr(IO + ptr, 0x2222).unwrap();
    }

    fn io(&mut self) -> (u64, u64) {
        let ptr = self.ptr();
        (self.m.read_ptr(IO).unwrap() & 0xFFFF_FFFF, self.m.read_ptr(IO + ptr).unwrap())
    }

    fn u32_at(&mut self, at: u32) -> u32 {
        self.m.read_u32(BUF + at).unwrap()
    }

    /// The probe's `decode` of the classes a socket answers.
    fn decode(&mut self, class: u32, have: u32) -> String {
        match class {
            8 | 16 | 17 | 43 if have >= 4 => format!(" value {}", hex(self.u32_at(0).into())),
            14 if have >= 8 => format!(" offset {}", self.m.read_u64(BUF).unwrap()),
            47 if have >= 4 => {
                let count = self.u32_at(0);
                let pid = self.ctx.shared.borrow().pid;
                let step = self.ptr();
                let mine = (0..count).filter(|i| step + (i + 1) * step <= have && self.u32_at(step + i * step) == pid).count();
                format!(" count {count} mine {mine}")
            }
            51 if have >= 1 => format!(" remote {}", self.m.read_bytes(BUF, 1).unwrap()[0]),
            1004 if have >= 8 => format!(" type {} characteristics {}", hex(self.u32_at(0).into()), hex(self.u32_at(4).into())),
            _ => String::new(),
        }
    }

    fn query(&mut self, obj: &str, handle: u64, class: u32, length: u32) {
        self.m.write_bytes(BUF, &[0xCC; 4096]).unwrap();
        self.io_reset();
        let status = self.nt("NtQueryInformationFile", &[handle, u64::from(IO), u64::from(BUF), u64::from(length), u64::from(class)]);
        let (io, info) = self.io();
        let mut line = format!("q {obj} {class} {length}: status {} io {} info {}", hex(status.into()), hex(io), hex(info));
        if status < 0x8000_0000 || status == 0x8000_0005 {
            line += &self.decode(class, (info as u32).min(length));
        }
        self.lines.push(line);
    }

    fn volume(&mut self, obj: &str, handle: u64, class: u32, length: u32) {
        self.m.write_bytes(BUF, &[0xCC; 4096]).unwrap();
        self.io_reset();
        let status = self.nt("NtQueryVolumeInformationFile", &[handle, u64::from(IO), u64::from(BUF), u64::from(length), u64::from(class)]);
        let (io, info) = self.io();
        let mut line = format!("v {obj} {class} {length}: status {} io {} info {}", hex(status.into()), hex(io), hex(info));
        if status < 0x8000_0000 {
            line += &self.decode(1000 + class, (info as u32).min(length));
        }
        self.lines.push(line);
    }

    fn flush(&mut self, obj: &str, handle: u64) {
        self.io_reset();
        let status = self.nt("NtFlushBuffersFile", &[handle, u64::from(IO)]);
        let (io, info) = self.io();
        self.lines.push(format!("f {obj}: status {} io {} info {}", hex(status.into()), hex(io), hex(info)));
    }

    /// The probe's `set`: the start of its line.
    fn set(&mut self, what: &str, handle: u64, info: &[u8], length: u32, class: u32) -> String {
        self.m.write_bytes(INFO, info).unwrap();
        self.io_reset();
        let status = self.nt("NtSetInformationFile", &[handle, u64::from(IO), u64::from(INFO), u64::from(length), u64::from(class)]);
        let (io, information) = self.io();
        format!("s {what}: status {} io {} info {}", hex(status.into()), hex(io), hex(information))
    }

    /// The probe's `after`.
    fn after(&mut self, handle: u64, class: u32) -> String {
        self.m.write_bytes(BUF, &[0xCC; 4096]).unwrap();
        let status = self.nt("NtQueryInformationFile", &[handle, u64::from(IO), u64::from(BUF), 4096, u64::from(class)]);
        let mut line = format!(" | {class}: {}", hex(status.into()));
        if status < 0x8000_0000 {
            let (_, info) = self.io();
            line += &self.decode(class, info as u32);
        }
        line
    }

    /// The probe's `after41`.
    fn after41(&mut self, handle: u64) -> String {
        self.m.write_u32(BUF, 0xCCCC).unwrap();
        let status = self.nt("NtQueryInformationFile", &[handle, u64::from(IO), u64::from(BUF), 4, 41]);
        let mut line = format!(" | 41: {}", hex(status.into()));
        if status < 0x8000_0000 {
            line += &format!(" value {}", hex(self.u32_at(0).into()));
        }
        line
    }

    /// The probe's `k_result`.
    fn k(&self, obj: &str, what: &str, done: u64, error: u32) -> String {
        let mut line = format!("k {obj} {what}: {}", done as u32);
        if done as u32 == 0 {
            line += &format!(" gle {error}");
        }
        line
    }

    /// A FILE_RENAME_INFORMATION (or Ex) naming a file.
    fn rename_info(&self, name: &str, ex: bool) -> Vec<u8> {
        let path: Vec<u8> = format!("\\??\\C:\\Temp\\ntf1599\\{name}").encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let at = 2 * self.ptr() as usize;
        let mut bytes = vec![0u8; at + 4];
        let _ = ex;
        bytes[at..at + 4].copy_from_slice(&(path.len() as u32).to_le_bytes());
        bytes.extend(path);
        bytes
    }

    fn address(&mut self, port: u16) {
        let mut address = vec![2, 0];
        address.extend(port.to_be_bytes());
        address.extend([127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        self.m.write_bytes(ADDRESS, &address).unwrap();
    }

    fn bound_port(&mut self, s: u32) -> u16 {
        self.m.write_u32(OUT, 16).unwrap();
        assert_eq!(self.ws2("getsockname", &[s, ADDRESS, OUT]), 0);
        u16::from_be_bytes(self.m.read_bytes(ADDRESS + 2, 2).unwrap().try_into().unwrap())
    }

    /// The probe's `sock_round`.
    fn round(&mut self, obj: &str, s: u32) {
        let h = u64::from(s);
        let ptr = self.ptr();
        for class in [4, 5, 6, 7, 8, 9, 14, 16, 17, 18, 22, 23, 24, 34, 35, 43, 47, 48, 51, 54, 59, 68, 71, 41] {
            self.query(obj, h, class, 4096);
        }
        let line = format!("k {obj} iocn before:{}", self.after41(h));
        self.lines.push(line);
        for class in 1..=11 {
            self.volume(obj, h, class, 4096);
        }
        self.flush(obj, h);
        let (t, e) = self.k32("GetFileType", &[h]);
        self.lines.push(format!("k {obj} type: {t} gle {}", hex(e.into())));
        let (b, e) = self.k32("GetFileInformationByHandle", &[h, u64::from(BUF)]);
        let line = self.k(obj, "byhandle", b, e);
        self.lines.push(line);
        for class in (0..=24).chain([99]) {
            self.m.write_bytes(BUF, &[0xCC; 1024]).unwrap();
            let (b, e) = self.k32("GetFileInformationByHandleEx", &[h, class, u64::from(BUF), 1024]);
            let mut line = self.k(obj, &format!("ex {class}"), b, e);
            if b != 0 && class == 17 {
                line += &self.decode(17, 4);
            }
            self.lines.push(line);
        }
        self.m.write_bytes(INFO + 0x200, &[0; 64]).unwrap();
        for (what, class, size) in [("setbasic", 0, 40), ("setdisposition 0", 4, 1), ("seteof 0", 6, 8)] {
            let (b, e) = self.k32("SetFileInformationByHandle", &[h, class, u64::from(INFO + 0x200), size]);
            let line = self.k(obj, what, b, e);
            self.lines.push(line);
        }
        self.m.write_u32(INFO + 0x200, 2).unwrap();
        let (b, e) = self.k32("SetFileInformationByHandle", &[h, 12, u64::from(INFO + 0x200), 4]);
        let line = self.k(obj, "setpriority 2", b, e);
        self.lines.push(line);
        // NtSetInformationFile.
        let v = |value: u64| value.to_le_bytes().to_vec();
        let u = |value: u32| value.to_le_bytes().to_vec();
        let zeros = vec![0u8; 64];
        let sets: [(&str, Vec<u8>, u32, u32, &[u32]); 10] = [
            ("basic", zeros.clone(), 40, 4, &[]),
            ("disposition 0", zeros.clone(), 1, 13, &[]),
            ("position 0", v(0), 8, 14, &[14]),
            ("position 5", v(5), 8, 14, &[14]),
            ("mode 0", u(0), 4, 16, &[16]),
            ("mode 0x20", u(0x20), 4, 16, &[16]),
            ("mode 0x2", u(0x2), 4, 16, &[16]),
            ("alloc 0", v(0), 8, 19, &[]),
            ("eof 0", v(0), 8, 20, &[]),
            ("pipe", v(0), 8, 23, &[]),
        ];
        for (what, info, length, class, after) in sets {
            let mut line = self.set(&format!("{obj} {what}"), h, &info, length, class);
            for &class in after {
                line += &self.after(h, class);
            }
            self.lines.push(line);
        }
        let line = self.set(&format!("{obj} vdl 0"), h, &v(0), 8, 39);
        self.lines.push(line);
        let link = self.rename_info("sock-link.txt", false);
        let line = self.set(&format!("{obj} link"), h, &link, link.len() as u32, 11);
        self.lines.push(line);
        let rename = self.rename_info("sock-ren.txt", false);
        let line = self.set(&format!("{obj} rename"), h, &rename, rename.len() as u32, 10);
        self.lines.push(line);
        // Completion notification modes, then a port.
        for modes in [1, 3, 0, 8] {
            let (b, e) = self.k32("SetFileCompletionNotificationModes", &[h, modes]);
            let line = self.k(obj, &format!("iocn {modes}"), b, e) + &self.after41(h);
            self.lines.push(line);
        }
        let line = self.set(&format!("{obj} iocn 2"), h, &u(2), 4, 41) + &self.after41(h);
        self.lines.push(line);
        let invalid = if self.x64 { u64::MAX } else { 0xFFFF_FFFF };
        let (port, _) = self.k32("CreateIoCompletionPort", &[invalid, 0, 0, 0]);
        let mut completion = vec![0u8; 2 * ptr as usize];
        completion[..ptr as usize].copy_from_slice(&port.to_le_bytes()[..ptr as usize]);
        completion[ptr as usize] = 0x99;
        for what in ["completion", "completion again"] {
            let line = self.set(&format!("{obj} {what}"), h, &completion, 2 * ptr, 30);
            self.lines.push(line);
        }
        let (bound, e) = self.k32("CreateIoCompletionPort", &[h, port, 1, 0]);
        self.lines.push(format!("k {obj} port again: {} gle {e}", u8::from(bound != 0)));
        self.k32("CloseHandle", &[port]);
        // Lengths, a bad buffer, classes 12 and 13 of the volume.
        for (class, length) in [(8, 3), (5, 23), (14, 7), (9, 4)] {
            self.query(obj, h, class, length);
        }
        for (class, length) in [(5, 24), (8, 4)] {
            let status = self.nt("NtQueryInformationFile", &[h, u64::from(IO), 0x10, length, class]);
            self.lines.push(format!("q {obj} badbuffer {class}: status {}", hex(status.into())));
        }
        for (class, length) in [(12, 4096), (13, 4096), (4, 7)] {
            self.volume(obj, h, class, length);
        }
        // More sets.
        let line = self.set(&format!("{obj} dispositionex 0"), h, &u(0), 4, 64);
        self.lines.push(line);
        let rename = self.rename_info("sock-ren.txt", true);
        let line = self.set(&format!("{obj} renameex"), h, &rename, rename.len() as u32, 65);
        self.lines.push(line);
        for priority in [2, 0] {
            let line = self.set(&format!("{obj} priority {priority}"), h, &u(priority), 4, 43) + &self.after(h, 43);
            self.lines.push(line);
        }
        let line = self.set(&format!("{obj} iocn 8"), h, &u(8), 4, 41) + &self.after41(h);
        self.lines.push(line);
        let line = self.set(&format!("{obj} basic len 39"), h, &zeros, 39, 4);
        self.lines.push(line);
        let line = self.set(&format!("{obj} standard"), h, &zeros, 24, 5);
        self.lines.push(line);
        // KERNEL32's sets of other classes.
        let rename = self.rename_info("sock-ren2.txt", false);
        self.m.write_bytes(INFO + 0x200, &rename).unwrap();
        let (b, e) = self.k32("SetFileInformationByHandle", &[h, 3, u64::from(INFO + 0x200), rename.len() as u64]);
        let line = self.k(obj, "setrename", b, e);
        self.lines.push(line);
        self.m.write_bytes(INFO + 0x200, &[0; 64]).unwrap();
        for (what, class, size) in [("setalloc 0", 5, 8), ("setdispositionex 0", 21, 4)] {
            let (b, e) = self.k32("SetFileInformationByHandle", &[h, class, u64::from(INFO + 0x200), size]);
            let line = self.k(obj, what, b, e);
            self.lines.push(line);
        }
        self.m.write_u32(INFO + 0x200, 5).unwrap();
        for (what, class, size) in [("setpriority 5", 12, 4), ("setbasic len 39", 0, 39)] {
            let (b, e) = self.k32("SetFileInformationByHandle", &[h, class, u64::from(INFO + 0x200), size]);
            let line = self.k(obj, what, b, e);
            self.lines.push(line);
        }
        // A copy of the socket.
        let me = if self.x64 { u64::MAX } else { 0xFFFF_FFFF };
        let (copied, _) = self.k32("DuplicateHandle", &[me, h, me, u64::from(OUT), 0, 0, 2]);
        assert_ne!(copied, 0, "{obj}");
        let copy = self.m.read_ptr(OUT).unwrap();
        let what = format!("{obj}-copy");
        for class in [8, 16, 14] {
            self.query(&what, copy, class, 4096);
        }
        let line = format!("k {what} iocn:{}", self.after41(copy));
        self.lines.push(line);
        self.k32("CloseHandle", &[copy]);
    }
}

#[test]
fn a_sockets_information_calls_answer_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [true, false] {
        let mut p = Probe::new(x64);
        let tcp = p.ws2("socket", &[2, 1, 6]);
        let sync = p.ws2("WSASocketW", &[2, 1, 6, 0, 0, 0]);
        let listener = p.ws2("socket", &[2, 1, 6]);
        p.address(0);
        assert_eq!(p.ws2("bind", &[listener, ADDRESS, 16]), 0);
        assert_eq!(p.ws2("listen", &[listener, 4]), 0);
        let port = p.bound_port(listener);
        let client = p.ws2("socket", &[2, 1, 6]);
        p.address(port);
        assert_eq!(p.ws2("connect", &[client, ADDRESS, 16]), 0);
        let accepted = p.ws2("accept", &[listener, 0, 0]);
        p.m.write_bytes(TEXT, b"hello").unwrap();
        assert_eq!(p.ws2("send", &[client, TEXT, 5, 0]), 5);
        let udp = p.ws2("socket", &[2, 2, 17]);
        p.address(0);
        assert_eq!(p.ws2("bind", &[udp, ADDRESS, 16]), 0);
        let port = p.bound_port(udp);
        p.address(port);
        assert_eq!(p.ws2("sendto", &[udp, TEXT, 3, 0, ADDRESS, 16]), 3);
        let sockets = [tcp, sync, listener, client, accepted, udp];
        let made: Vec<String> = sockets.iter().map(|&s| u8::from(s != u32::MAX).to_string()).collect();
        p.lines.push(format!("sockets {}", made.join(" ")));
        for (obj, s) in ["tcp", "tcpsync", "listen", "conn", "accepted", "udp"].into_iter().zip(sockets) {
            p.round(obj, s);
        }
        for s in sockets {
            p.ws2("closesocket", &[s]);
        }
        let windows = if x64 { WINDOWS64 } else { WINDOWS32 };
        let expected: Vec<&str> = windows.lines().filter(|line| !line.starts_with("pointer ")).collect();
        let wrong: Vec<String> = expected.iter().zip(&p.lines).filter(|(w, o)| **w != o.as_str()).map(|(w, o)| format!("windows {w}\n    otw {o}")).collect();
        assert!(wrong.is_empty(), "{} bits:\n{}", if x64 { 64 } else { 32 }, wrong.join("\n"));
        assert_eq!(p.lines.len(), expected.len(), "{} bits", if x64 { 64 } else { 32 });
    }
}
