//! Round x1579 of `pipe1518.c` (#1544, #1584), replayed line for line:
//! the OVERLAPPED_ENTRY GetQueuedCompletionStatusEx gives for a pipe's
//! operations and for PostQueuedCompletionStatus packets (`x-port-*`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `pipe1518.exe x1579`'s output on Windows Server 2025, 64-bit (the
/// lines replayed here were the same on 2022 and in 32-bit processes).
const X1579: &str = include_str!("../testdata/pipe1518-x1579-windows.txt");

const OV1: u64 = 0x3200;
const OV2: u64 = 0x3300;
const ENTRIES: u64 = 0x3400;
const OVERLAPPED_FLAG: u64 = 0x4000_0000;

/// C's `%#lx`: 0 has no prefix.
fn hex(value: u64) -> String {
    let value = value as u32;
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

impl Me {
    fn x_ov(&mut self, at: u64) {
        self.m.write_bytes(at as u32, &[0; 32]).unwrap();
    }

    fn x_fields(&mut self, at: u64) -> (u64, u64) {
        let ptr = self.ptr();
        (self.m.read_ptr(at as u32).unwrap(), self.m.read_ptr(at as u32 + ptr).unwrap())
    }

    fn x_rd(&mut self, label: &str, h: u64, len: u64, at: u64) {
        let (ret, gle) = self.checked("ReadFile", &[h, BUF, len, 0, at], false);
        let (internal, high) = self.x_fields(at);
        self.lines.push(Self::res(label, ret, gle) + &format!(" internal={} high={}", hex(internal), high as u32));
    }

    fn x_call(&mut self, label: &str, name: &str, args: &[u64]) {
        let (ret, gle) = self.checked(name, args, false);
        self.lines.push(Self::res(label, ret, gle));
    }

    /// The probe's x_entries: GetQueuedCompletionStatusEx of up to four.
    fn x_entries(&mut self, label: &str, port: u64, one: u64, two: u64, timeout: u64) {
        let ptr = u64::from(self.ptr());
        self.m.write_bytes(ENTRIES as u32, &[0xcc; 128]).unwrap();
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("GetQueuedCompletionStatusEx", &[port, ENTRIES, 4, N, timeout, 0], false);
        let n = if ret != 0 { self.u32_at(N) } else { 0 };
        let mut line = Self::res(label, ret, gle) + &format!(" count={n}");
        for i in 0..u64::from(n.min(4)) {
            let at = (ENTRIES + i * 4 * ptr) as u32;
            let key = self.m.read_ptr(at).unwrap();
            let ov = self.m.read_ptr(at + ptr as u32).unwrap();
            let internal = self.m.read_ptr(at + 2 * ptr as u32).unwrap();
            let bytes = self.m.read_u32(at + 3 * ptr as u32).unwrap();
            let which = if ov == one { "one" } else if two != 0 && ov == two { "two" } else if ov != 0 { "other" } else { "null" };
            line += &format!(" [key={} ov={which} internal={} bytes={bytes}", key as u32, hex(internal));
            if ov != 0 {
                let (internal, high) = self.x_fields(ov);
                line += &format!(" ov.internal={} ov.high={}", hex(internal), high as u32);
            }
            line += "]";
        }
        self.lines.push(line);
    }

    fn x_write(&mut self, h: u64, bytes: &[u8]) {
        self.m.write_bytes(BUF as u32 + 0x400, bytes).unwrap();
        self.call("WriteFile", &[h, BUF + 0x400, bytes.len() as u64, N, 0]);
    }

    /// The probe's x_ports, but the file's lines (`eof1191.c`'s, #1238).
    fn x_ports(&mut self) {
        self.name();
        let s = self.server(OVERLAPPED_FLAG, MSG, 4, 512);
        let port = self.call("CreateIoCompletionPort", &[s, 0, 5, 0]);
        self.x_ov(OV1);
        self.x_call("x-port-connect-call", "ConnectNamedPipe", &[s, OV1]);
        let c = self.open("x-port-open", 0);
        self.x_entries("x-port-connect", port, OV1, 0, 1000);
        self.x_write(c, b"0123456789");
        self.x_ov(OV1);
        self.x_rd("x-port-more-read", s, 4, OV1);
        self.x_entries("x-port-more", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-rest-read", s, 64, OV1);
        self.x_entries("x-port-rest", port, OV1, 0, 1000);
        self.x_write(c, b"abcdef");
        self.x_write(c, b"xy");
        self.x_ov(OV1);
        self.x_rd("x-port-two-a-read", s, 3, OV1);
        self.x_ov(OV2);
        self.x_rd("x-port-two-b-read", s, 64, OV2);
        self.x_entries("x-port-two", port, OV1, OV2, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-two-c-read", s, 64, OV1);
        self.x_entries("x-port-two-c", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-pend-read", s, 64, OV1);
        self.x_write(c, b"late");
        self.x_entries("x-port-pend", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.m.write_bytes(BUF as u32 + 0x400, b"back").unwrap();
        self.x_call("x-port-write-call", "WriteFile", &[s, BUF + 0x400, 4, 0, OV1]);
        self.x_entries("x-port-write", port, OV1, 0, 1000);
        self.call("ReadFile", &[c, BUF, 64, N, 0]);
        self.x_ov(OV1);
        self.x_rd("x-port-cancel-read", s, 64, OV1);
        self.call("CancelIoEx", &[s, OV1]);
        self.x_entries("x-port-cancel", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-broken-read", s, 64, OV1);
        self.close(&[c]);
        self.x_entries("x-port-broken", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-after-read", s, 64, OV1);
        // (A timeout of its own: nothing comes.)
        self.x_entries("x-port-after", port, OV1, 0, 50);
        self.call("DisconnectNamedPipe", &[s]);
        self.x_ov(OV1);
        self.x_call("x-port-reconnect-call", "ConnectNamedPipe", &[s, OV1]);
        let c = self.open("x-port-reopen", 0);
        self.x_entries("x-port-reconnect", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-disc-read", s, 64, OV1);
        self.x_call("x-port-disc", "DisconnectNamedPipe", &[s]);
        self.x_entries("x-port-disc", port, OV1, 0, 1000);
        self.close(&[c]);
        self.x_ov(OV1);
        let ptr = self.ptr();
        self.m.write_ptr(OV1 as u32, 0x1111).unwrap();
        self.m.write_ptr(OV1 as u32 + ptr, 0x2222).unwrap();
        self.x_call("x-port-post-call", "PostQueuedCompletionStatus", &[port, 7, 9, OV1]);
        self.x_entries("x-port-post", port, OV1, 0, 1000);
        self.call("PostQueuedCompletionStatus", &[port, 0, 0, 0]);
        self.x_entries("x-port-post-null", port, OV1, 0, 1000);
        self.close(&[s, port]);
    }
}

/// Windows' lines of `prefix`, but those of `but`.
fn windows(prefix: &str, but: &str) -> Vec<String> {
    X1579.lines().filter(|l| l.starts_with(prefix) && (but.is_empty() || !l.starts_with(but))).map(String::from).collect()
}

fn ports(wide: bool) {
    let mut me = Me::new(wide);
    me.x_ports();
    assert_eq!(me.lines, windows("x-port-", "x-port-file"), "{} bits", me.ptr() * 8);
}

/// A pipe's packets give the operation's NTSTATUS in the entry's Internal
/// (STATUS_BUFFER_OVERFLOW, STATUS_CANCELLED, STATUS_PIPE_BROKEN,
/// STATUS_PIPE_DISCONNECTED, 0), a posted packet 0 whatever its OVERLAPPED
/// holds (#1544).
#[test]
fn completion_entries_say_a_pipe_operations_status_32_bit() {
    ports(false);
}

#[test]
fn completion_entries_say_a_pipe_operations_status_64_bit() {
    ports(true);
}
