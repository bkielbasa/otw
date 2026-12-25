//! The state LVM_INSERTITEM gives an item, replayed from Windows Server
//! 2022 and 2025, comctl32 version 6, 64-bit (`scripts/windows-oracle/
//! lvins2004.c`, run 51740175759, kept as `testdata/lvins2004-windows.txt`;
//! the two the same). 7-Zip File Manager inserts its selected files with
//! LVIF_STATE and state LVIS_SELECTED from an LVITEMW whose stateMask is
//! whatever its stack held (#2004): Windows reads no stateMask on an
//! insert.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ORACLE: &str = include_str!("../../testdata/lvins2004-windows.txt");

/// One insert run of the probe: the state of items 0 and 2 (item 1's is
/// 0), the stateMask, the notifications ("ING item new/old", "ED ...",
/// "INS item") and its `after insert:` line.
struct Run {
    state: u32,
    mask: u32,
    told: Vec<String>,
    after: String,
}

fn windows_runs() -> Vec<Run> {
    let mut runs = Vec::new();
    let mut state = 0;
    let mut current: Option<Run> = None;
    for line in ORACLE.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        if let Some(s) = line.strip_prefix("round ").and_then(|l| l.split("state ").nth(1)) {
            state = u32::from_str_radix(s, 16).unwrap();
        } else if line.starts_with(" stateMask ") && line.ends_with(" insert:") {
            current = Some(Run { state, mask: u32::from_str_radix(w[1], 16).unwrap(), told: Vec::new(), after: String::new() });
        } else if let Some(after) = line.strip_prefix("  after insert: ") {
            let mut run = current.take().unwrap();
            run.after = after.to_string();
            runs.push(run);
        } else if let Some(run) = current.as_mut() {
            let hex = |s: &str| u32::from_str_radix(s, 16).unwrap();
            match w.first().copied() {
                Some("ITEMCHANGING") => run.told.push(format!("ING {} {:x}/{:x}", w[2], hex(w[4]), hex(w[6]))),
                Some("ITEMCHANGED") => run.told.push(format!("ED {} {:x}/{:x}", w[2], hex(w[4]), hex(w[6]))),
                Some("INSERTITEM") => run.told.push(format!("INS {}", w[2])),
                _ => {}
            }
        }
    }
    runs
}

/// LVM_INSERTITEMW of item `index` with LVIF_TEXT | LVIF_PARAM |
/// LVIF_STATE, `state` and `mask` as stateMask.
fn insert(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, state: u32, mask: u32) -> u32 {
    use crate::win32::nt6::testing::wide;
    let text = 0x6_C000;
    program.write_bytes(text, &wide("item")).unwrap();
    let item = 0x5_2000;
    let _ = program.write_bytes(item, &[0; 0x60]);
    let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
    for (field, value) in [(0, LVIF_TEXT | LVIF_PARAM | LVIF_STATE), (1, index), (3, state), (4, mask), (5, text), (8, index)] {
        view.set(program, field, value);
    }
    listview_proc(ctx, program, list, 0x104D, 0, item)
}

#[test]
fn an_insert_takes_the_whole_state_and_tells_of_the_selection_and_focus() {
    let runs = windows_runs();
    assert_eq!(runs.len(), 16, "two rounds of eight masks");
    for ptr in [4u32, 8] {
        for run in &runs {
            let (ctx, mut program, list) = program_list(ptr, LVS_REPORT | 0x8);
            fill(&ctx, &mut program, list, &[("Name", 200)], &[]);
            program.seen.clear();
            for index in 0..3 {
                assert_eq!(insert(&ctx, &mut program, list, index, if index == 1 { 0 } else { run.state }, run.mask), index);
            }
            let told: Vec<String> = core::mem::take(&mut program.seen)
                .into_iter()
                .filter_map(|s| {
                    let states = || s.3.clone().unwrap_or_default().replace(' ', "/");
                    match s.0 {
                        -100 => Some(format!("ING {} {}", s.1, states())),
                        -101 => Some(format!("ED {} {}", s.1, states())),
                        -102 => Some(format!("INS {}", s.1)),
                        _ => None,
                    }
                })
                .collect();
            let why = format!("{ptr}: state {:x} stateMask {:08x}", run.state, run.mask);
            assert_eq!(told, run.told, "{why}");
            let selected = listview_proc(&ctx, &mut program, list, 0x1032, 0, 0);
            let focused = listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1) as i32;
            let states: Vec<String> = (0..3).map(|i| format!("{:04x}", listview_proc(&ctx, &mut program, list, 0x102C, i, 0xFFFF))).collect();
            assert_eq!(format!("selected {selected} focused {focused} states {}", states.join(" ")), run.after, "{why}");
        }
    }
}
