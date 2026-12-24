//! SetProcessWorkingSetSizeEx against Windows' answers (`api1906.c`
//! `ws-*`, round 2 `ws-r2-*`, #1906).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/api1906-windows.txt");
const ROUND2: &str = include_str!("../testdata/api1906-r2-windows.txt");

const MINUS1: u64 = u64::MAX;
const MB: u64 = 1 << 20;
const P: u64 = 4096;

/// The value of `key=` in a measured line.
fn field(line: &str, key: &str) -> u64 {
    let at = line.find(&format!(" {key}=")).unwrap_or_else(|| panic!("{key} in {line}")) + key.len() + 2;
    line[at..].split(' ').next().unwrap().parse().unwrap()
}

fn measured(text: &'static str, label: &str) -> &'static str {
    let prefix = format!("ws-{label} ");
    text.lines().find(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("{label} measured"))
}

/// Each call the probe made, in its order, through `set_limits` from
/// the limits the one before left: its answer and the limits after it.
#[test]
fn the_limits_follow_windows_call_by_call() {
    let rounds: [(&'static str, &[(&str, u64, u64, u32)]); 2] = [
        (
            WINDOWS,
            &[
                ("minus1", MINUS1, MINUS1, 0),
                ("sizes", 4 * MB, 64 * MB, 0),
                ("disable", 4 * MB, 64 * MB, MIN_DISABLE | MAX_DISABLE),
                ("enable-max", 4 * MB, 64 * MB, MAX_ENABLE),
                ("min-both", 4 * MB, 64 * MB, MIN_ENABLE | MIN_DISABLE),
                ("badflag", 4 * MB, 64 * MB, 0x100),
                ("min-over-max", 64 * MB, 4 * MB, 0),
                ("zero-zero", 0, 0, 0),
                ("tiny", 4096, 8192, 0),
            ],
        ),
        (
            ROUND2,
            &[
                ("r2-min19", 19 * P, 64 * MB, 0),
                ("r2-min20", 20 * P, 64 * MB, 0),
                ("r2-min21", 21 * P, 64 * MB, 0),
                ("r2-max12", 20 * P, 12 * P, 0),
                ("r2-max-eq-min", 20 * P, 20 * P, 0),
                ("r2-max-min1", 20 * P, 21 * P, 0),
                ("r2-max-min12", 20 * P, 32 * P, 0),
                ("r2-max-min13", 20 * P, 33 * P, 0),
                ("r2-max-min-big", 20 * P, 1 << 30, 0),
                ("r2-min-minus1", MINUS1, 64 * MB, 0),
                ("r2-max-minus1", 4 * MB, MINUS1, 0),
                ("r2-min-0", 0, 64 * MB, 0),
                ("r2-max-0", 4 * MB, 0, 0),
                ("r2-max-enable-min-enable", 4 * MB, 64 * MB, MIN_ENABLE | MAX_ENABLE),
                ("r2-minus1-flags", MINUS1, MINUS1, MAX_DISABLE),
                ("r2-max-both", 4 * MB, 64 * MB, MAX_ENABLE | MAX_DISABLE),
            ],
        ),
    ];
    // The probe's process went on from round 1 in its own run; round 2
    // starts again from a new process's limits.
    for (text, calls) in rounds {
        let mut now = Limits::default();
        for &(label, min, max, flags) in calls {
            let line = measured(text, label);
            let result = set_limits(now, min, max, flags, true);
            assert_eq!(result.is_ok(), line.contains(" ret=1 "), "{line}");
            if let Err(code) = result {
                assert_eq!(u64::from(code), field(line, "gle"), "{line}");
            }
            now = result.unwrap_or(now);
            assert_eq!((now.min, now.max, u64::from(now.flags)), (field(line, "min"), field(line, "max"), field(line, "flags")), "{line}");
        }
    }
    // A 32-bit process's -1 maximum is its own -1.
    let x86 = ROUND2.lines().find(|l| l.starts_with("x86 ws-r2-max-minus1 ")).unwrap();
    let limits = set_limits(Limits { min: 81920, max: 1 << 30, flags: 10 }, 4 * MB, u64::from(u32::MAX), 0, false).unwrap();
    assert_eq!(limits.max, field(x86, "max"));
    // A new process's limits, as a child's are.
    let child = ROUND2.lines().find(|l| l.starts_with("r2-get-child ")).unwrap();
    let start = Limits::default();
    assert_eq!((start.min, start.max, u64::from(start.flags)), (field(child, "min"), field(child, "max"), field(child, "flags")));
}

#[test]
fn the_calls_keep_the_process_limits_and_check_the_handle() {
    for ptr in [4, 8] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(ptr);
        let me = if ptr == 8 { u64::MAX } else { u64::from(u32::MAX) };
        let get = |memory: &mut Sparse| {
            ctx.shared.borrow_mut().last_error = 0xBEEF;
            assert_eq!(call(&ctx, memory, "GetProcessWorkingSetSizeEx", &[me, 0x100, 0x108, 0x110]), Some(1));
            assert_eq!(ctx.shared.borrow().last_error, 0xBEEF, "a success leaves the last error");
            let read = |memory: &mut Sparse, at: u32| {
                let bytes = memory.read_bytes(at, ptr as usize).unwrap();
                let mut wide = [0u8; 8];
                wide[..bytes.len()].copy_from_slice(&bytes);
                u64::from_le_bytes(wide)
            };
            (read(memory, 0x100), read(memory, 0x108), memory.read_u32(0x110).unwrap())
        };
        assert_eq!(get(&mut memory), (204_800, 1_413_120, 10));
        ctx.shared.borrow_mut().last_error = 0xBEEF;
        assert_eq!(call(&ctx, &mut memory, "SetProcessWorkingSetSizeEx", &[me, 4 * MB, 64 * MB, u64::from(MAX_ENABLE)]), Some(1));
        assert_eq!(ctx.shared.borrow().last_error, 0xBEEF);
        assert_eq!(get(&mut memory), (4 * MB, 64 * MB, 6));
        assert_eq!(call(&ctx, &mut memory, "SetProcessWorkingSetSizeEx", &[me, 0, 0, 0]), Some(0));
        assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_PARAMETER);
        assert_eq!(get(&mut memory), (4 * MB, 64 * MB, 6), "a failure changes nothing");
        assert_eq!(call(&ctx, &mut memory, "GetProcessWorkingSetSize", &[me, 0x200, 0x208]), Some(1));
        assert_eq!(memory.read_u32(0x200), Some(4 * MB as u32));
        // NULL and a handle that is none (`ws-null-handle`, `ws-bad-handle`,
        // `r2-get-null`).
        for handle in [0, 0x1234] {
            assert_eq!(call(&ctx, &mut memory, "SetProcessWorkingSetSizeEx", &[handle, me, me, 0]), Some(0));
            assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_HANDLE);
        }
        assert_eq!(call(&ctx, &mut memory, "GetProcessWorkingSetSizeEx", &[0, 0x100, 0x108, 0x110]), Some(0));
        assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_HANDLE);
    }
    for label in ["null-handle", "bad-handle"] {
        assert_eq!(field(measured(WINDOWS, label), "gle"), u64::from(ERROR_INVALID_HANDLE));
    }
}
