//! The debug registers SetThreadContext keeps and the breakpoints they
//! arm, replaying `ctx1108.c` round 1105 (otw-win32-core's
//! testdata/ctx1108-windows.txt for x64, ctx1108-x86-windows.txt for x86,
//! Windows Server 2025, #1106).

use super::*;

const KEPT64: &str = include_str!("../../otw-win32-core/src/win32/testdata/ctx1108-windows.txt");
const KEPT32: &str = include_str!("../../otw-win32-core/src/win32/testdata/ctx1108-x86-windows.txt");

fn word<'a>(line: &'a str, name: &str) -> &'a str {
    let words: Vec<&str> = line.split_whitespace().collect();
    let at = words.iter().position(|w| *w == name).unwrap_or_else(|| panic!("no {name} in {line}"));
    words[at + 1]
}

fn hex(text: &str) -> u64 {
    u64::from_str_radix(text.trim_start_matches("0x"), 16).unwrap()
}

#[test]
fn what_is_kept_of_the_debug_registers_set_is_as_on_windows() {
    // "dr set dr6 A dr7 B -> 1: dr0 C dr3 D dr6 E dr7 F", Dr0-Dr3 set to
    // 0x1000, 0x2000, 0x3000 and 0x4000.
    for (file, wide) in [(KEPT64, true), (KEPT32, false)] {
        let mut lines = 0;
        for line in file.lines().filter(|l| l.starts_with("dr set ")) {
            let given = DebugRegisters { dr: [0x1000, 0x2000, 0x3000, 0x4000], dr6: hex(word(line, "dr6")), dr7: hex(word(line, "dr7")) };
            let kept = given.kept(wide);
            let (_, read) = line.split_once(": ").unwrap();
            assert_eq!((kept.dr[0], kept.dr[3], kept.dr6, kept.dr7), (hex(word(read, "dr0")), hex(word(read, "dr3")), hex(word(read, "dr6")), hex(word(read, "dr7"))), "{line}");
            lines += 1;
        }
        assert_eq!(lines, if wide { 8 } else { 7 });
        // All ones, an address in the system's half for Dr2 ("dr
        // all-ones set 1: dr0 0x1001 dr1-same 1 dr2 ... dr3 0x7ffe0000 dr6
        // 0x0 dr7 ...").
        let line = file.lines().find(|l| l.starts_with("dr all-ones")).unwrap();
        let high = if wide { 0xFFFF_8000_0000_1000 } else { 0x8000_1000 };
        let all = if wide { u64::MAX } else { 0xFFFF_FFFF };
        let kept = DebugRegisters { dr: [0x1001, 0x40_2000, high, 0x7FFE_0000], dr6: all, dr7: all }.kept(wide);
        assert_eq!((kept.dr[0], kept.dr[1], kept.dr[2], kept.dr[3]), (hex(word(line, "dr0")), 0x40_2000, hex(word(line, "dr2")), hex(word(line, "dr3"))), "{line}");
        assert_eq!((kept.dr6, kept.dr7), (hex(word(line, "dr6")), hex(word(line, "dr7"))), "{line}");
    }
}

#[test]
fn a_thread_that_has_run_reads_dr6_and_x64_s_bit_10() {
    // "dr after running: dr0-same 1 dr6 0xffff0ff0 dr7 0x455" (x86 0x55);
    // read by itself after setting Dr7 1: "back dr7 0x401" (x86 0x1).
    for (file, wide) in [(KEPT64, true), (KEPT32, false)] {
        let line = file.lines().find(|l| l.starts_with("dr after running")).unwrap();
        let ran = DebugRegisters { dr: [0x1000, 0, 0, 0], dr6: 0, dr7: 0x55 }.kept(wide).as_loaded(wide);
        assert_eq!((ran.dr6, ran.dr7), (hex(word(line, "dr6")), hex(word(line, "dr7"))), "{line}");
        let line = file.lines().find(|l| l.starts_with("hw exec self clear")).unwrap();
        let own = DebugRegisters { dr: [0x1000, 0, 0, 0], dr6: 0, dr7: 1 }.kept(wide).as_loaded(wide);
        assert_eq!(own.dr7, hex(word(line, "dr7")), "{line}");
    }
    // Nothing kept: nothing loaded either.
    assert_eq!(DebugRegisters::default().as_loaded(true), DebugRegisters::default());
}

#[test]
fn breakpoints_are_hit_by_their_kind_and_length() {
    // "hw exec ...": Dr0 at the code, Dr7 1; the hit's Dr6 0xffff0ff1.
    let exec = DebugRegisters { dr: [0x40_1000, 0, 0, 0], dr6: 0, dr7: 1 };
    let hit = KEPT64.lines().find(|l| l.starts_with("hw exec other")).unwrap().split_once(": hits").unwrap().1;
    assert_eq!(exec.execute_hits(0x40_1000) | DR6_BASE, hex(word(hit, "dr6")));
    assert_eq!(exec.execute_hits(0x40_1001), 0);
    assert_eq!(exec.data_hits(0x40_1000, 4, Access::Write), 0, "an execute breakpoint watches no data");
    // "hw write": Dr1, R/W 01, LEN 11 (4 bytes): Dr6 0xffff0ff2; a read
    // does not hit it ("hw read on write-only: ... hits 0").
    let write = DebugRegisters { dr: [0, 0x50_0004, 0, 0], dr6: 0, dr7: 0x4 | (1 << 20) | (3 << 22) };
    for file in [KEPT64, KEPT32] {
        let line = file.lines().find(|l| l.starts_with("hw write:")).unwrap();
        assert_eq!(write.data_hits(0x50_0004, 4, Access::Write) | DR6_BASE, hex(word(line, "dr6")), "{line}");
        assert!(file.lines().any(|l| l.starts_with("hw read on write-only") && l.ends_with("hits 0")));
    }
    assert_eq!(write.data_hits(0x50_0004, 4, Access::Read), 0);
    // Its four bytes: a byte written in them, or a wider write over them.
    assert_eq!(write.data_hits(0x50_0007, 1, Access::Write), 2);
    assert_eq!(write.data_hits(0x50_0000, 8, Access::Write), 2);
    assert_eq!(write.data_hits(0x50_0008, 4, Access::Write), 0);
    assert_eq!(write.data_hits(0x50_0000, 4, Access::Write), 0);
    // "hw read" / "hw write on rw": Dr2, R/W 11: Dr6 0xffff0ff4 for both.
    let rw = DebugRegisters { dr: [0, 0, 0x50_0004, 0], dr6: 0, dr7: 0x10 | (3 << 24) | (3 << 26) };
    assert_eq!(rw.data_hits(0x50_0004, 4, Access::Read) | DR6_BASE, 0xFFFF_0FF4);
    assert_eq!(rw.data_hits(0x50_0004, 4, Access::Write) | DR6_BASE, 0xFFFF_0FF4);
    assert_eq!(rw.watched(), [(0x50_0004, 4)]);
    // A G-only Dr7 arms nothing ("hw exec self global: ... hits 0").
    let global = DebugRegisters { dr: [0, 0, 0, 0x40_1000], dr6: 0, dr7: 0x80 }.kept(true);
    assert!(!global.armed() && global.execute_hits(0x40_1000) == 0);
}

#[test]
fn a_thread_s_registers_are_kept_by_its_id_and_rf_lets_one_instruction_through() {
    // (Ids far from other tests': the list is the whole system's.)
    let t = 0x6510_0001;
    assert_eq!(get(t), (DebugRegisters::default(), false));
    let regs = DebugRegisters { dr: [0x40_1000, 0, 0, 0], dr6: 0, dr7: 1 };
    set(t, regs, false);
    assert!(any());
    assert_eq!(get(t), (regs, false));
    // (Its address among those the runners hook.)
    assert!(execute_addresses().contains(&0x40_1000));
    resumed(t);
    assert_eq!(get(t), (regs, true));
    // Hit at its address, each time it gets there...
    assert_eq!(execute_hit(t, 0x40_1000), Some((1, regs)));
    assert_eq!(execute_hit(t, 0x40_1000), Some((1, regs)));
    assert_eq!(execute_hit(t, 0x40_1004), None);
    // ...but once where it goes on with RF set ("hw exec self rf: hits 2":
    // the first call let through, the second hit).
    resume_with_rf(t, 0x40_1000);
    assert_eq!(execute_hit(t, 0x40_1000), None);
    assert_eq!(execute_hit(t, 0x40_1000), Some((1, regs)));
    // RF where the thread goes on elsewhere is spent by the next look.
    resume_with_rf(t, 0x40_2000);
    assert_eq!(execute_hit(t, 0x40_1000), Some((1, regs)));
    // Another thread has none; the thread's go when it ends.
    assert_eq!(execute_hit(t + 1, 0x40_1000), None);
    forget(t);
    assert_eq!(get(t), (DebugRegisters::default(), false));
    // Set to nothing: not kept.
    set(t, DebugRegisters::default(), true);
    assert_eq!(get(t), (DebugRegisters::default(), false));
}
