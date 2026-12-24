//! `pipe1518.c` round n1838 (#1838) replayed in a 32-bit and a 64-bit
//! process, line for line against what Windows printed
//! (`testdata/pipe1518-n1838-windows.txt`, the same on Server 2025 and
//! 2022, x64 and x86): SetNamedPipeHandleState, GetNamedPipeHandleState
//! and GetNamedPipeInfo of handles that are no pipe and of anonymous,
//! byte and message pipes' ends, every mode, NULL modes and the
//! collection arguments, and PIPE_NOWAIT reads.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/pipe1518-n1838-windows.txt");

const NAME: u32 = 0x1_0000;
const MODE: u32 = 0x2000;
const COUNT: u32 = 0x2004;
const TIMEOUT: u32 = 0x2008;
const OUT: [u32; 4] = [0x2100, 0x2104, 0x2108, 0x210c];
const ENDS: u32 = 0x2200;
const N: u32 = 0x2300;
const BUF: u32 = 0x3000;
const DEAD: u32 = 0xdead;
const INVALID: u32 = u32::MAX;

struct Round {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    out: String,
}

impl Round {
    fn call(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 {
            Args::new(args.iter().map(|&a| if a == INVALID { u64::MAX } else { u64::from(a) }).collect(), true)
        } else {
            Args::narrow(args)
        };
        self.ctx.shared.borrow_mut().last_error = DEAD;
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        let value = outcome.wide.map_or(outcome.value, |w| w as u32);
        (value, self.ctx.shared.borrow().last_error)
    }

    fn res(&mut self, label: &str, (ret, gle): (u32, u32)) {
        let ok = ret != 0;
        write!(self.out, "{label} ret={} gle={}", u32::from(ok), if ok { 0 } else { gle }).unwrap();
    }

    fn set(&mut self, label: &str, h: u32, mode: Option<u32>, collect: bool) {
        self.m.write_u32(COUNT, 7).unwrap();
        self.m.write_u32(TIMEOUT, 9).unwrap();
        if let Some(mode) = mode {
            self.m.write_u32(MODE, mode).unwrap();
        }
        let (c, t) = if collect { (COUNT, TIMEOUT) } else { (0, 0) };
        let r = self.call("SetNamedPipeHandleState", &[h, if mode.is_some() { MODE } else { 0 }, c, t]);
        self.res(label, r);
        let (count, timeout) = (self.m.read_u32(COUNT).unwrap(), self.m.read_u32(TIMEOUT).unwrap());
        writeln!(self.out, " count={count} timeout={timeout}").unwrap();
    }

    fn state(&mut self, label: &str, h: u32, collect: bool) {
        for at in OUT {
            self.m.write_u32(at, DEAD).unwrap();
        }
        let (c, t) = if collect { (OUT[2], OUT[3]) } else { (0, 0) };
        let r = self.call("GetNamedPipeHandleStateA", &[h, OUT[0], OUT[1], c, t, 0, 0]);
        self.res(label, r);
        let v: Vec<u32> = OUT.iter().map(|&at| self.m.read_u32(at).unwrap()).collect();
        writeln!(self.out, " state={:#x} instances={} count={:#x} timeout={:#x}", v[0], v[1], v[2], v[3]).unwrap();
    }

    fn info(&mut self, label: &str, h: u32) {
        for at in OUT {
            self.m.write_u32(at, DEAD).unwrap();
        }
        let r = self.call("GetNamedPipeInfo", &[h, OUT[0], OUT[1], OUT[2], OUT[3]]);
        self.res(label, r);
        let v: Vec<u32> = OUT.iter().map(|&at| self.m.read_u32(at).unwrap()).collect();
        writeln!(self.out, " flags={:#x} out={} in={} max={}", v[0], v[1], v[2], v[3]).unwrap();
    }

    fn rd(&mut self, label: &str, h: u32) {
        self.m.write_u32(N, DEAD).unwrap();
        let r = self.call("ReadFile", &[h, BUF, 16, N, 0]);
        self.res(label, r);
        let n = self.m.read_u32(N).unwrap();
        write!(self.out, " n={n}").unwrap();
        if n != DEAD {
            let data = self.m.read_bytes(BUF, n as usize).unwrap();
            write!(self.out, " data=\"{}\"", String::from_utf8_lossy(&data)).unwrap();
        }
        self.out.push('\n');
    }

    fn wr(&mut self, label: &str, h: u32, text: &str) {
        self.m.write_bytes(BUF, text.as_bytes()).unwrap();
        self.m.write_u32(N, DEAD).unwrap();
        let r = self.call("WriteFile", &[h, BUF, text.len() as u32, N, 0]);
        self.res(label, r);
        let n = self.m.read_u32(N).unwrap();
        writeln!(self.out, " n={n}").unwrap();
    }

    fn handle(&mut self, p: &str, h: u32) {
        for mode in 0..4 {
            self.set(&format!("{p}-set{mode}"), h, Some(mode), false);
        }
        self.set(&format!("{p}-setnull"), h, None, false);
        self.set(&format!("{p}-setcollect"), h, None, true);
        self.state(&format!("{p}-state"), h, false);
        self.info(&format!("{p}-info"), h);
    }

    fn end(&mut self, p: &str, h: u32) {
        for mode in [0, 1, 2, 3, 4, 8] {
            self.set(&format!("{p}-set{mode}"), h, Some(mode), false);
            self.state(&format!("{p}-set{mode}-state"), h, false);
        }
        self.set(&format!("{p}-setnull"), h, None, false);
        self.set(&format!("{p}-setcollect"), h, None, true);
        self.set(&format!("{p}-set1-collect"), h, Some(1), true);
        self.state(&format!("{p}-state-collect"), h, true);
        self.set(&format!("{p}-set0"), h, Some(0), false);
    }

    fn put(&mut self, text: &str) {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        self.m.write_bytes(NAME, &bytes).unwrap();
    }

    /// CreateNamedPipeA of `name` (instances 4, sizes 16) and a client end.
    fn pair(&mut self, name: &str, mode: u32, label: &str) -> (u32, u32) {
        self.put(name);
        let s = self.call("CreateNamedPipeA", &[NAME, 3, mode, 4, 16, 16, 0, 0]).0;
        assert_ne!(s, INVALID);
        let c = self.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, 0, 0]);
        self.res(label, (u32::from(c.0 != INVALID), c.1));
        self.out.push('\n');
        (s, c.0)
    }
}

fn round(x64: bool) {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "n1838w" } else { "n1838n" });
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(0, false));
    let mut r = Round { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, out: String::new() };
    let tag = if x64 { "w" } else { "n" };

    r.put(&format!("\\\\.\\pipe\\LOCAL\\n1838-{tag}-no-one"));
    let f = r.call("CreateFileA", &[NAME, 0x4000_0000, 0, 0, 3, 0, 0]);
    r.res("n-open-unserved", (u32::from(f.0 != INVALID), f.1));
    writeln!(r.out, " invalid={}", u32::from(f.0 == INVALID)).unwrap();
    r.handle("n-invalid", INVALID);
    r.handle("n-null", 0);
    r.put("C:\\n1838.tmp");
    let file = r.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 2, 0x0400_0000, 0]).0;
    assert_ne!(file, INVALID);
    r.handle("n-file", file);
    r.call("CloseHandle", &[file]);
    let event = r.call("CreateEventA", &[0, 1, 0, 0]).0;
    r.handle("n-event", event);
    r.call("CloseHandle", &[event]);

    assert_eq!(r.call("CreatePipe", &[ENDS, ENDS + 8, 0, 0]).0, 1);
    let (read, write) = if x64 {
        (r.m.read_u64(ENDS).unwrap() as u32, r.m.read_u64(ENDS + 8).unwrap() as u32)
    } else {
        (r.m.read_u32(ENDS).unwrap(), r.m.read_u32(ENDS + 8).unwrap())
    };
    r.end("n-anon-read", read);
    r.end("n-anon-write", write);
    r.set("n-anon-read-nowait", read, Some(1), false);
    r.rd("n-anon-read-nowait-empty", read);
    r.wr("n-anon-write-ab", write, "ab");
    r.rd("n-anon-read-nowait-ab", read);
    r.set("n-anon-write-nowait", write, Some(1), false);
    r.wr("n-anon-write-nowait-cd", write, "cd");
    r.rd("n-anon-read-nowait-cd", read);
    r.set("n-anon-read-wait", read, Some(0), false);
    r.state("n-anon-read-wait-state", read, false);
    r.call("CloseHandle", &[write]);
    r.rd("n-anon-read-broken", read);
    r.call("CloseHandle", &[read]);

    let byte = format!("\\\\.\\pipe\\n1838-{tag}-byte");
    r.put(&byte);
    let s = r.call("CreateNamedPipeA", &[NAME, 3, 0, 4, 16, 16, 0, 0]).0;
    r.set("n-byte-server-unconnected-nowait", s, Some(1), false);
    r.rd("n-byte-server-unconnected-read", s);
    r.set("n-byte-server-unconnected-wait", s, Some(0), false);
    let c = r.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, 0, 0]);
    r.res("n-byte-client-open", (u32::from(c.0 != INVALID), c.1));
    r.out.push('\n');
    let c = c.0;
    r.end("n-byte-server", s);
    r.end("n-byte-client", c);
    r.set("n-byte-client-nowait", c, Some(1), false);
    r.rd("n-byte-client-nowait-empty", c);
    r.call("CloseHandle", &[c]);
    r.call("CloseHandle", &[s]);

    let (s, c) = r.pair(&format!("\\\\.\\pipe\\n1838-{tag}-msg"), 4, "n-msg-client-open");
    r.end("n-msg-server", s);
    r.end("n-msg-client", c);
    r.set("n-msg-client-msgnowait", c, Some(3), false);
    r.state("n-msg-client-msgnowait-state", c, false);
    r.info("n-msg-client-info", c);
    r.rd("n-msg-client-msgnowait-empty", c);
    r.call("CloseHandle", &[c]);
    r.call("CloseHandle", &[s]);
    r.out.push_str("n-done\n");

    let windows: Vec<&str> = WINDOWS.lines().collect();
    let ours: Vec<&str> = r.out.lines().collect();
    for (i, (w, o)) in windows.iter().zip(&ours).enumerate() {
        assert_eq!(o, w, "line {} ({})", i + 1, if x64 { "x64" } else { "x86" });
    }
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn pipe_handle_states_of_no_pipe_and_of_every_end_are_as_windows_says_32() {
    round(false);
}

#[test]
fn pipe_handle_states_of_no_pipe_and_of_every_end_are_as_windows_says_64() {
    round(true);
}
