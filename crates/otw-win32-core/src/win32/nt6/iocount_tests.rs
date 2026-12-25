//! `iocount` against what Windows answered `vsc2197.c ioc`
//! (`testdata/vsc2197-windows.txt`; Server 2025 and 2022, x86 and x64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call, last_error, x64, x86, Sparse};
use crate::win32::{ApiOutcome, GuestMemory};

const WINDOWS: &str = include_str!("testdata/vsc2197-windows.txt");

fn windows(version: &str, bits: &str, case: &str) -> String {
    let prefix = format!("{version} {bits} ioc {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

const OUT: u64 = 0x3000;
const DONE: u64 = 0x2000;

fn counters(ctx: &ApiContext, m: &mut Sparse, process: u64) -> (String, Tally) {
    ctx.shared.borrow_mut().last_error = 0;
    let r = call(ctx, m, "GetProcessIoCounters", &[process, OUT]);
    let bytes = m.read_bytes(OUT as u32, 48).unwrap();
    let field = |i: usize| u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap());
    let tally = Tally { reads: field(0), writes: field(1), others: field(2), read_bytes: field(3), write_bytes: field(4), other_bytes: field(5) };
    (format!("ret {r} err {}", last_error(ctx)), tally)
}

fn note_call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64], value: u64) {
    let outcome = ApiOutcome::wide(value, args.len());
    note(ctx, m, &ImportName::ByName(name.into()), args, &outcome);
}

#[test]
fn the_process_s_reads_writes_and_others_are_counted_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        let own = if bits == "x64" { u64::MAX } else { u64::from(u32::MAX) };
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, case);
            let (text, before) = counters(&ctx, &mut m, own);
            assert_eq!(text, w("self"));
            assert_eq!(format!("{}", core::mem::size_of::<[u64; 6]>()), w("size"));
            // The probe's file: opened, 105 writes (4301 bytes), 2 reads
            // (4196 bytes).
            note_call(&ctx, &mut m, "CreateFileW", &[0x100, 0x4000_0000, 0, 0, 2, 0x80, 0], 0x44);
            for i in 0..105u32 {
                let size = if i < 104 { 41 } else { 4301 - 41 * 104 };
                m.write_u32(DONE as u32, size).unwrap();
                note_call(&ctx, &mut m, "WriteFile", &[0x44, 0x5000, u64::from(size), DONE, 0], 1);
            }
            for size in [4096u32, 100] {
                m.write_u32(DONE as u32, size).unwrap();
                note_call(&ctx, &mut m, "ReadFile", &[0x44, 0x5000, 8192, DONE, 0], 1);
            }
            // A call that failed counts nothing.
            note_call(&ctx, &mut m, "ReadFile", &[0x44, 0x5000, 8192, DONE, 0], 0);
            let (_, after) = counters(&ctx, &mut m, own);
            assert_eq!(
                format!(
                    "reads +{} writes +{} readbytes +{} writebytes +{} others-grew {}",
                    after.reads - before.reads,
                    after.writes - before.writes,
                    after.read_bytes - before.read_bytes,
                    after.write_bytes - before.write_bytes,
                    u32::from(after.others > before.others)
                ),
                w("after-file")
            );
            let (_, again) = counters(&ctx, &mut m, own);
            assert_eq!(
                format!("reads +{} writes +{} others +{}", again.reads - after.reads, again.writes - after.writes, again.others - after.others),
                w("twice")
            );
            assert_eq!(counters(&ctx, &mut m, 0).0, w("null-handle"));
        }
    }
}

#[test]
fn nt_calls_and_device_controls_count_their_bytes() {
    let (ctx, mut m) = x64();
    let iosb = 0x2100u64;
    m.write_ptr((iosb + 8) as u32, 300).unwrap();
    note_call(&ctx, &mut m, "NtReadFile", &[0x44, 0, 0, 0, iosb, 0x5000, 512, 0, 0], 0);
    note_call(&ctx, &mut m, "NtWriteFile", &[0x44, 0, 0, 0, iosb, 0x5000, 512, 0, 0], 0);
    // A status that is no success counts nothing.
    note_call(&ctx, &mut m, "NtWriteFile", &[0x44, 0, 0, 0, iosb, 0x5000, 512, 0, 0], 0xC000_0011);
    note_call(&ctx, &mut m, "DeviceIoControl", &[0x44, 0x9_0000, 0x5000, 10, 0x6000, 20, DONE, 0], 1);
    let tally = *ctx.shared.borrow().ext.get::<Tally>();
    assert_eq!(tally, Tally { reads: 1, writes: 1, others: 1, read_bytes: 300, write_bytes: 300, other_bytes: 30 });
}
