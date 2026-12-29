//! `rev2806.c threaddesc` (#2122): SetThreadDescription and
//! GetThreadDescription of each kind of handle, right and length, replayed
//! for a 32-bit and a 64-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::sync::{self, access};
use crate::win32::{ApiContext, GuestMemory};

const MEASURED: &str = include_str!("../../testdata/rev2806-windows.txt");
const MARK: u64 = 0x1234;
const TEXT: u32 = 0x10_0000;
const OUT: u32 = 0x200;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
}

impl Probe {
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let args = if self.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn set(&mut self, what: &str, handle: u64, units: Option<usize>) -> String {
        if let Some(units) = units {
            let text: Vec<u8> = [b'x', 0].repeat(units).into_iter().chain([0, 0]).collect();
            self.m.write_bytes(TEXT, &text).unwrap();
        }
        self.call("SetLastError", &[MARK]);
        let hr = self.call("SetThreadDescription", &[handle, units.map_or(0, |_| u64::from(TEXT))]);
        format!("threaddesc set {what}: {hr:08x} err {}", self.call("GetLastError", &[]))
    }

    fn get(&mut self, what: &str, handle: u64) -> String {
        self.m.write_bytes(OUT, &[0xCC; 8]).unwrap();
        self.call("SetLastError", &[MARK]);
        let hr = self.call("GetThreadDescription", &[handle, u64::from(OUT)]);
        let error = self.call("GetLastError", &[]);
        let out = match self.m.read_ptr(OUT).unwrap() {
            0 => "null".to_string(),
            at => format!("{} units", crate::win32::unicode::read_wstr(&mut self.m, at as u32).len()),
        };
        format!("threaddesc get {what}: {hr:08x} err {error} out {out}")
    }
}

#[test]
fn thread_descriptions_answer_as_on_windows() {
    for ((ctx, m), id) in [(x86(), 0x7_2801u32), (x64(), 0x7_2802)] {
        let wide = m.ptr_size() == 8;
        let mut p = Probe { ctx, m, wide };
        let thread = u64::from(sync::new_thread_handle(&p.ctx, id));
        let event = p.call("CreateEventW", &[0, 1, 0, 0]);
        let closed = p.call("CreateEventW", &[0, 1, 0, 0]);
        assert_eq!(p.call("CloseHandle", &[closed]), 1);
        let process = if wide { u64::MAX } else { u64::from(u32::MAX) };
        let mut ours = vec![
            p.get("before any", thread),
            p.set("a text", thread, Some(3)),
            p.get("a text", thread),
            p.set("NULL", thread, None),
            p.get("after NULL", thread),
        ];
        for (units, kept) in [(32766, "32766 units"), (32767, "after 32767 units"), (70000, "after 70000 units")] {
            ours.push(p.set(&format!("{units} units"), thread, Some(units)));
            ours.push(p.get(kept, thread));
        }
        for (what, handle) in [("a NULL handle", 0), ("a value never given", 0x12340), ("a closed handle", closed), ("an event", event), ("the process", process)] {
            ours.push(p.set(what, handle, Some(3)));
            ours.push(p.get(what, handle));
        }
        for right in [0x400, 0x20, 0x800, 0x40] {
            let handle = sync::new_thread_handle(&p.ctx, id);
            access::set_of(&p.ctx, access::Kind::Thread, handle, access::on_open(access::Kind::Thread, right).unwrap());
            let what = format!("with right {right:x}");
            ours.push(p.set(&what, u64::from(handle), Some(5)));
            ours.push(p.get(&what, u64::from(handle)));
        }
        let missing: Vec<&String> = ours.iter().filter(|line| !MEASURED.lines().any(|measured| measured == **line)).collect();
        assert!(missing.is_empty(), "64-bit {wide}: not as on Windows: {missing:#?}");
    }
}
