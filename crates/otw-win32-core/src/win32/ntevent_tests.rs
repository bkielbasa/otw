//! NtQueryEvent (#2210) replayed against what `ntevent2210.c` printed on
//! Windows (`testdata/ntevent2210-windows.txt`, Server 2025 x64; Server
//! 2022 and the x86 builds printed the same): the same steps, printed
//! the same way, for 64- and 32-bit processes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/ntevent2210-windows.txt");
const BUF: u32 = 0x1000;
const RET: u32 = 0x1100;
const NAME: u32 = 0x1200;

struct Process {
    ctx: ApiContext,
    memory: Sparse,
}

impl Process {
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        ctx.shared.borrow_mut().needs_nt = true;
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        Self { ctx, memory: Sparse::new(ptr) }
    }

    fn kernel32(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    }

    /// The probe's line for `label`.
    fn ask(&mut self, label: &str, handle: u32, class: u32, length: u32, with_ret: bool) -> String {
        self.memory.write_bytes(BUF, &[0xAA; 32]).unwrap();
        self.memory.write_u32(RET, 0xDEAD_BEEF).unwrap();
        let ret = if with_ret { u64::from(RET) } else { 0 };
        let outcome = crate::win32::nt::call(&self.ctx, &mut self.memory, "NtQueryEvent", &[u64::from(handle), u64::from(class), u64::from(BUF), u64::from(length), ret]).expect("NtQueryEvent");
        let status = outcome.wide.unwrap() as u32;
        let word = |m: &mut Sparse, at: u32| m.read_u32(at).unwrap();
        format!(
            "{label} class={class} len={length} status=0x{status:08x} ret=0x{:x} type=0x{:08x} state=0x{:08x} after=0x{:08x}",
            word(&mut self.memory, RET),
            word(&mut self.memory, BUF),
            word(&mut self.memory, BUF + 4),
            word(&mut self.memory, BUF + 8)
        )
    }

    fn named(&mut self, text: &str) -> u32 {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.memory.write_bytes(NAME, &units).unwrap();
        NAME
    }
}

#[test]
fn nt_query_event_answers_as_windows() {
    let windows: Vec<&str> = WINDOWS.lines().filter(|l| !l.starts_with("arch") && *l != "done").collect();
    for ptr in [4, 8] {
        let mut p = Process::new(ptr);
        let manual_off = p.kernel32("CreateEventW", &[0, 1, 0, 0]);
        let manual_on = p.kernel32("CreateEventW", &[0, 1, 1, 0]);
        let auto_off = p.kernel32("CreateEventW", &[0, 0, 0, 0]);
        let auto_on = p.kernel32("CreateEventW", &[0, 0, 1, 0]);
        let mut got = vec![
            p.ask("manual-off", manual_off, 0, 8, true),
            p.ask("manual-on", manual_on, 0, 8, true),
            p.ask("auto-off", auto_off, 0, 8, true),
            p.ask("auto-on", auto_on, 0, 8, true),
            p.ask("auto-on-again", auto_on, 0, 8, true),
            p.ask("len4", manual_on, 0, 4, true),
            p.ask("len7", manual_on, 0, 7, true),
            p.ask("len9", manual_on, 0, 9, true),
            p.ask("len16", manual_on, 0, 16, true),
            p.ask("len0", manual_on, 0, 0, true),
            p.ask("class1", manual_on, 1, 8, true),
            p.ask("noret", manual_on, 0, 8, false),
        ];
        let mutex = p.kernel32("CreateMutexW", &[0, 0, 0]);
        got.push(p.ask("mutex", mutex, 0, 8, true));
        got.push(p.ask("bad", 0x7FF8, 0, 8, true));
        got.push(p.ask("null", 0, 0, 8, true));
        let name = p.named("otw-ntevent2210");
        let named = p.kernel32("CreateEventW", &[0, 1, 1, name]);
        assert_ne!(named, 0);
        let sync_only = p.kernel32("OpenEventW", &[0x0010_0000, 0, name]);
        // (OpenEvent does not keep the access it was asked for yet: set
        // here as DuplicateHandle keeps it.)
        crate::win32::sync::access::set(&p.ctx, sync_only, 0x0010_0000);
        got.push(p.ask("synchronize-only", sync_only, 0, 8, true));
        let query_only = p.kernel32("OpenEventW", &[0x0001, 0, name]);
        got.push(p.ask("query-only", query_only, 0, 8, true));
        p.kernel32("ResetEvent", &[manual_on]);
        got.push(p.ask("manual-reset", manual_on, 0, 8, true));
        p.kernel32("SetEvent", &[auto_off]);
        got.push(p.ask("auto-set", auto_off, 0, 8, true));
        let mismatches: Vec<String> = windows.iter().zip(&got).filter(|(w, g)| w != g).map(|(w, g)| format!("Windows {w}\nOTW     {g}")).collect();
        assert!(mismatches.is_empty(), "ptr {ptr}:\n{}", mismatches.join("\n"));
        assert_eq!(windows.len(), got.len());
    }
}

/// A 64-bit program's buffer and return length above 4 GiB with no low
/// mirror (the 64-bit MSYS2 runtime's heap at 0x8_0000_0000): written at
/// their whole addresses, nothing at the low halves.
#[test]
fn nt_query_event_writes_above_4_gib() {
    use crate::win32::{nt6::testing::High, GuestMemoryAt};
    const HEAP: u64 = 0x8_0000_0000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().needs_nt = true;
    ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
    let mut m = High::new();
    let event = crate::win32::dispatch_with_memory(&ctx, &mut m, "KERNEL32.dll", &ImportName::ByName("CreateEventW".into()), &[0, 0, 1, 0], 0).unwrap().value;
    let status = crate::win32::nt::call(&ctx, &mut m, "NtQueryEvent", &[u64::from(event), 0, HEAP, 8, HEAP + 0x10]).unwrap().wide.unwrap();
    assert_eq!(status, 0);
    assert_eq!((m.read_u32_at(HEAP), m.read_u32_at(HEAP + 4), m.read_u32_at(HEAP + 0x10)), (Some(1), Some(1), Some(8)));
    assert_eq!(m.read_bytes_at(0, 0x20), Some(vec![0; 0x20]));
}
