//! Unit tests for `KUSER_SHARED_DATA`'s clock fields (#2922).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

fn u32_at(page: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(page[offset..offset + 4].try_into().unwrap())
}

fn u64_at(page: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(page[offset..offset + 8].try_into().unwrap())
}

#[test]
fn clock_fields_sit_at_windows_offsets_with_matching_high_parts() {
    let mut page = vec![0u8; 0x1000];
    // Sentinel bytes right around the clock fields must stay untouched.
    page[0x000..0x004].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
    page[0x02C..0x030].copy_from_slice(&0x8664_8664u32.to_le_bytes());
    page[0x32C..0x330].copy_from_slice(&0xCAFE_BABEu32.to_le_bytes());

    // Uptime > 49.7 days (`2^32` ms) so `TickCount`, `InterruptTime` and
    // `SystemTime` all carry distinct non-zero low and high halves.
    let tick_count = 0x0000_0003_1234_5678u64;
    let interrupt_time = tick_count * 10_000 + 7;
    let system_time = 0x01DC_89AB_CDEF_0123u64;
    // Pacific Standard Time (UTC-8): +480 min in 100 ns.
    let pst_bias = 480i64 * 60 * 10_000_000;
    write_to_slice(
        &mut page,
        SharedClockValues {
            interrupt_time,
            system_time,
            time_zone_bias: pst_bias,
            tick_count,
            pinned: false,
        },
    );

    assert_eq!(u32_at(&page, 0x004), TICK_COUNT_MULTIPLIER);
    assert_eq!(TICK_COUNT_MULTIPLIER, 0x0100_0000);

    let (intr, intr_h1, intr_h2) = read_ksystem_time(&page, 0x008).unwrap();
    assert_eq!(intr_h1, intr_h2);
    assert_eq!(intr, interrupt_time);

    let (sys, sys_h1, sys_h2) = read_ksystem_time(&page, 0x014).unwrap();
    assert_eq!(sys_h1, sys_h2);
    assert_eq!(sys, system_time);

    let (bias, bias_h1, bias_h2) = read_ksystem_time(&page, 0x020).unwrap();
    assert_eq!(bias_h1, bias_h2);
    assert_eq!(bias as i64, pst_bias);

    let (ticks, tick_h1, tick_h2) = read_ksystem_time(&page, 0x320).unwrap();
    assert_eq!(tick_h1, tick_h2);
    assert_eq!(ticks, tick_count);
    // `TickCountQuad` overlays `LowPart` and `High1Time` at 0x320..0x328.
    let quad = u64_at(&page, 0x320);
    assert_eq!(quad, tick_count);

    // 32-bit `NtGetTickCount` / System Informer formula and 64-bit `GetTickCount64` formula.
    let mult = u32_at(&page, 0x004);
    let low = u32_at(&page, 0x320);
    assert_eq!(((u64::from(low) * u64::from(mult)) >> 24) as u32, tick_count as u32);
    assert_eq!(((u128::from(quad) * u128::from(mult)) >> 24) as u64, tick_count);

    // East of Greenwich (India Standard Time, UTC+5:30): negative bias, negative High1Time == High2Time.
    let ist_bias = -330i64 * 60 * 10_000_000;
    write_to_slice(
        &mut page,
        SharedClockValues {
            interrupt_time,
            system_time,
            time_zone_bias: ist_bias,
            tick_count,
            pinned: false,
        },
    );
    let (bias_ist, ist_h1, ist_h2) = read_ksystem_time(&page, 0x020).unwrap();
    assert_eq!(ist_h1, ist_h2);
    assert!(ist_h1 < 0);
    assert_eq!(bias_ist as i64, ist_bias);
    assert_eq!(system_time.wrapping_sub(bias_ist), system_time + (-ist_bias) as u64);

    // Neighbours untouched.
    assert_eq!(u32_at(&page, 0x000), 0xDEAD_BEEF);
    assert_eq!(u32_at(&page, 0x02C), 0x8664_8664);
    assert_eq!(u32_at(&page, 0x32C), 0xCAFE_BABE);
}

#[test]
fn shared_user_data_starts_with_valid_multiplier_and_current_system_time() {
    let page = crate::memory::shared_user_data(10, 0, 19045);
    assert_eq!(u32_at(&page, TICK_COUNT_MULTIPLIER_OFFSET), TICK_COUNT_MULTIPLIER);
    let (sys, h1, h2) = read_ksystem_time(&page, SYSTEM_TIME_OFFSET).unwrap();
    assert_eq!(h1, h2);
    assert!(sys >= crate::platform::filetime::UNIX_EPOCH, "SystemTime {sys:#x} stayed before 1970");
}

#[test]
fn two_updates_in_shared_memory_move_every_clock_across_a_high_word_wrap() {
    let mem = SharedMemory::new(0x1000).unwrap();
    let first = SharedClockValues {
        interrupt_time: 0x0000_0000_FFFF_FFF0,
        system_time: 0x01DC_0000_FFFF_FFF8,
        time_zone_bias: 60 * 60 * 10_000_000,
        tick_count: 0x0000_0000_FFFF_FFFF,
        pinned: true,
    };
    let second = SharedClockValues {
        interrupt_time: 0x0000_0001_0000_0020,
        system_time: 0x01DC_0001_0000_0040,
        time_zone_bias: -120 * 60 * 10_000_000,
        tick_count: 0x0000_0001_0000_0005,
        pinned: true,
    };
    let clock = SharedClock::of_page(mem.clone(), 0, first);
    let snap1 = mem.read(0, 0x1000);
    assert_eq!(u32_at(&snap1, TICK_COUNT_MULTIPLIER_OFFSET), TICK_COUNT_MULTIPLIER);
    assert_eq!(read_ksystem_time(&snap1, INTERRUPT_TIME_OFFSET), Some((first.interrupt_time, 0, 0)));
    assert_eq!(read_ksystem_time(&snap1, SYSTEM_TIME_OFFSET), Some((first.system_time, 0x01DC_0000, 0x01DC_0000)));
    assert_eq!(read_ksystem_time(&snap1, TICK_COUNT_OFFSET), Some((first.tick_count, 0, 0)));

    // An IRQ-style `try_update` while another update holds the lock skips without blocking or corrupting.
    clock.hold_updating();
    clock.try_update(second);
    let held_snap = mem.read(0, 0x1000);
    assert_eq!(read_ksystem_time(&held_snap, TICK_COUNT_OFFSET), Some((first.tick_count, 0, 0)));
    clock.release_updating();

    clock.try_update(second);
    let snap2 = mem.read(0, 0x1000);
    for offset in [INTERRUPT_TIME_OFFSET, SYSTEM_TIME_OFFSET, TIME_ZONE_BIAS_OFFSET, TICK_COUNT_OFFSET] {
        let (v1, h1_a, h2_a) = read_ksystem_time(&snap1, offset).unwrap();
        let (v2, h1_b, h2_b) = read_ksystem_time(&snap2, offset).unwrap();
        assert_eq!(h1_a, h2_a, "offset {offset:#x} first read");
        assert_eq!(h1_b, h2_b, "offset {offset:#x} second read");
        assert_ne!(v1, v2, "offset {offset:#x} did not move");
    }
    assert_eq!(read_ksystem_time(&snap2, INTERRUPT_TIME_OFFSET), Some((second.interrupt_time, 1, 1)));
    assert_eq!(read_ksystem_time(&snap2, SYSTEM_TIME_OFFSET), Some((second.system_time, 0x01DC_0001, 0x01DC_0001)));
    assert_eq!(read_ksystem_time(&snap2, TICK_COUNT_OFFSET), Some((second.tick_count, 1, 1)));
    assert_eq!(read_ksystem_time(&snap2, TIME_ZONE_BIAS_OFFSET).unwrap().0 as i64, second.time_zone_bias);

    // Pinned clocks stay where the test placed them when the host ticker looks;
    // unpinned clocks keep the process's clock shift and time zone bias.
    #[cfg(feature = "std")]
    {
        clock.tick_from_host();
        assert_eq!(read_ksystem_time(&mem.read(0, 0x1000), TICK_COUNT_OFFSET), Some((second.tick_count, 1, 1)));
        let shifted = SharedClockValues::of(5_000_000, crate::platform::filetime::UNIX_EPOCH + 2_000_000_000 * 10_000_000, -180 * 60 * 10_000_000);
        clock.update(shifted);
        clock.tick_from_host();
        let ticked = mem.read(0, 0x1000);
        assert!(read_ksystem_time(&ticked, TICK_COUNT_OFFSET).unwrap().0 >= 5_000);
        assert!(read_ksystem_time(&ticked, SYSTEM_TIME_OFFSET).unwrap().0 >= shifted.system_time);
        assert_eq!(read_ksystem_time(&ticked, TIME_ZONE_BIAS_OFFSET).unwrap().0 as i64, shifted.time_zone_bias);
    }
}

#[test]
fn baremetal_clock_readings_agree_with_unix_clock_and_advance_with_uptime() {
    let base_us = 1_767_225_600_000_000u64; // 2026-01-01 00:00:00 UTC
    let bias = 300i64 * 60 * 10_000_000;
    let mem = SharedMemory::new(0x1000).unwrap();
    let first = SharedClockValues::baremetal_now(15_250, base_us, bias);
    let clock = SharedClock::of_page(mem.clone(), 0, first);
    let p1 = mem.read(0, 0x1000);

    let second = SharedClockValues::baremetal_now(415_750, base_us, bias);
    clock.try_update(second);
    let p2 = mem.read(0, 0x1000);

    let (intr1, _, _) = read_ksystem_time(&p1, INTERRUPT_TIME_OFFSET).unwrap();
    let (intr2, _, _) = read_ksystem_time(&p2, INTERRUPT_TIME_OFFSET).unwrap();
    let (sys1, _, _) = read_ksystem_time(&p1, SYSTEM_TIME_OFFSET).unwrap();
    let (sys2, _, _) = read_ksystem_time(&p2, SYSTEM_TIME_OFFSET).unwrap();
    let (tick1, _, _) = read_ksystem_time(&p1, TICK_COUNT_OFFSET).unwrap();
    let (tick2, _, _) = read_ksystem_time(&p2, TICK_COUNT_OFFSET).unwrap();

    assert_eq!((intr1, intr2), (152_500, 4_157_500));
    assert_eq!((tick1, tick2), (15, 415));
    assert_eq!(sys1, crate::platform::filetime::from_unix_us(base_us + 15_250));
    assert_eq!(sys2 - sys1, (415_750 - 15_250) * 10);
    assert_eq!(read_ksystem_time(&p2, TIME_ZONE_BIAS_OFFSET).unwrap().0 as i64, bias);
}

#[cfg(feature = "emulator")]
mod runner_tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    use super::*;
    use crate::iat::{Iat, IatEntry, THUNK_BASE, THUNK_STRIDE};
    use crate::image::{Image, KERNEL_DLL, THREAD_RETURN};
    use crate::loader::MappedModule;
    use crate::memory::{ApiOutcome, GuestMemory, SHARED_USER_DATA};
    use crate::pe::{ImportName, PeImage, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_I386};
    use crate::syscall::{Args, SystemCalls};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    const BASE: u32 = 0x0040_0000;
    const ENTRY_RVA: u32 = 0x1000;
    const OUT: u32 = BASE + 0x2000;
    const STEP_THUNK: u32 = THUNK_BASE;
    const DONE_THUNK: u32 = THUNK_BASE + THUNK_STRIDE;
    const RETURN_THUNK: u32 = THUNK_BASE + 2 * THUNK_STRIDE;

    /// A deterministic clock subsystem with no sleeps: `Step` advances the
    /// clock by 250 ms and shifts the time zone; each slice look (`slice_ended`)
    /// advances by 10 ms so a guest spin loop with no syscalls sees time move;
    /// `Done` records `OUT..OUT+0x90` and exits the process cleanly.
    struct SteppingClock {
        uptime_us: Cell<u64>,
        system_time: Cell<u64>,
        bias_100ns: Cell<i64>,
        out: RefCell<Vec<u8>>,
    }

    impl SteppingClock {
        fn new() -> Rc<Self> {
            Rc::new(Self {
                uptime_us: Cell::new(12_345_000),
                system_time: Cell::new(crate::platform::filetime::UNIX_EPOCH + 1_700_000_000 * 10_000_000),
                bias_100ns: Cell::new(300 * 60 * 10_000_000),
                out: RefCell::new(Vec::new()),
            })
        }

        fn advance(&self, ms: u64, bias_minutes: i64) {
            self.uptime_us.set(self.uptime_us.get() + ms * 1000);
            self.system_time.set(self.system_time.get() + ms * 10_000);
            self.bias_100ns.set(bias_minutes * 60 * 10_000_000);
        }
    }

    impl SystemCalls for SteppingClock {
        fn arg_count(&self, _dll: &str, name: &ImportName) -> Option<usize> {
            match name.as_str() {
                Some("Step" | "Done") => Some(0),
                _ => None,
            }
        }

        fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, _args: &Args, _caller: u32) -> Option<ApiOutcome> {
            match name.as_str() {
                Some("Step") => {
                    self.advance(250, -60);
                    Some(ApiOutcome::new(1, 0))
                }
                Some("Done") => {
                    *self.out.borrow_mut() = memory.read_bytes(OUT, 0x90).unwrap_or_default();
                    let mut outcome = ApiOutcome::new(0, 0);
                    outcome.exit_code = Some(0);
                    Some(outcome)
                }
                _ => None,
            }
        }

        fn slice_ended(&self, _memory: &mut dyn GuestMemory) {
            self.advance(10, -60);
        }

        fn windows_version(&self) -> (u32, u32, u32) {
            (10, 0, 19045)
        }

        fn shared_clock(&self) -> SharedClockValues {
            SharedClockValues::of(self.uptime_us.get(), self.system_time.get(), self.bias_100ns.get()).with_pinned(true)
        }
    }

    fn make_image(machine: u16, code: &[u8]) -> Image {
        let is64 = machine != IMAGE_FILE_MACHINE_I386;
        let mut mem = vec![0u8; 0x3000];
        mem[ENTRY_RVA as usize..ENTRY_RVA as usize + code.len()].copy_from_slice(code);
        let pe = PeImage {
            bytes: Vec::<u8>::new().into(),
            machine,
            image_base: BASE,
            entry_rva: ENTRY_RVA,
            size_of_image: 0x3000,
            size_of_headers: 0x200,
            sections: Vec::new(),
            imports: Vec::new(),
            export_directory: None,
            relocations: Some((0, 0)),
            is64,
            preferred_base: u64::from(BASE),
            parts: None,
        };
        let iat = Iat::from_entries(vec![
            IatEntry { dll: "TEST.dll".into(), name: ImportName::ByName("Step".into()), slot_va: 0, thunk_va: STEP_THUNK },
            IatEntry { dll: "TEST.dll".into(), name: ImportName::ByName("Done".into()), slot_va: 0, thunk_va: DONE_THUNK },
            IatEntry { dll: KERNEL_DLL.into(), name: ImportName::ByName(THREAD_RETURN.into()), slot_va: 0, thunk_va: RETURN_THUNK },
        ]);
        Image {
            modules: vec![MappedModule { name: "test.exe".into(), image: pe, memory: mem.into() }],
            iat,
            command_line_va: BASE + 0x2F00,
            command_line: "test.exe".into(),
        }
    }

    #[test]
    fn x86_guest_sees_shared_clocks_advance_across_calls_and_slices() {
        // 32-bit x86: copy 0x7FFE0000..0x7FFE002C and 0x7FFE0320..0x7FFE032C to OUT,
        // call Step(), copy again to OUT+0x40, then spin with no syscalls until
        // [0x7FFE0320] changes (max 500,000 iterations so a bug fails instead of hanging!),
        // store the new TickCount.LowPart at OUT+0x80, and call Done().
        let mut code = Vec::new();
        code.extend([0xBE]); code.extend(SHARED_USER_DATA.to_le_bytes());
        code.extend([0xBF]); code.extend(OUT.to_le_bytes());
        code.extend([0xB9, 11, 0, 0, 0, 0xF3, 0xA5]);
        code.extend([0xBE]); code.extend((SHARED_USER_DATA + 0x320).to_le_bytes());
        code.extend([0xB9, 3, 0, 0, 0, 0xF3, 0xA5]);
        code.extend([0xB8]); code.extend(STEP_THUNK.to_le_bytes());
        code.extend([0xFF, 0xD0]);
        code.extend([0xBE]); code.extend(SHARED_USER_DATA.to_le_bytes());
        code.extend([0xBF]); code.extend((OUT + 0x40).to_le_bytes());
        code.extend([0xB9, 11, 0, 0, 0, 0xF3, 0xA5]);
        code.extend([0xBE]); code.extend((SHARED_USER_DATA + 0x320).to_le_bytes());
        code.extend([0xB9, 3, 0, 0, 0, 0xF3, 0xA5]);
        code.extend([0x8B, 0x15]); code.extend((SHARED_USER_DATA + 0x320).to_le_bytes());
        code.extend([0xB9]); code.extend(1_000_000u32.to_le_bytes());
        code.extend([0xA1]); code.extend((SHARED_USER_DATA + 0x320).to_le_bytes());
        code.extend([0x39, 0xD0, 0x75, 0x05, 0x83, 0xE9, 0x01, 0x75, 0xF2]);
        code.extend([0xA3]); code.extend((OUT + 0x80).to_le_bytes());
        code.extend([0xB8]); code.extend(DONE_THUNK.to_le_bytes());
        code.extend([0xFF, 0xD0]);

        let clock = SteppingClock::new();
        let image = make_image(IMAGE_FILE_MACHINE_I386, &code);
        let res = crate::cpu::run(&image, clock.clone(), None).unwrap();
        assert_eq!(res.exit_code, 0);
        let out = clock.out.borrow();
        assert_eq!(u32_at(&out, 0x04), TICK_COUNT_MULTIPLIER);
        assert_eq!(read_ksystem_time(&out, 0x08).unwrap().0, 12_345_000 * 10);
        assert_eq!(read_ksystem_time(&out, 0x2C).unwrap().0, 12_345);
        // After Step(): +250 ms, bias -60 min.
        assert_eq!(read_ksystem_time(&out, 0x40 + 0x08).unwrap().0, 12_595_000 * 10);
        assert_eq!(read_ksystem_time(&out, 0x40 + 0x14).unwrap().0 - read_ksystem_time(&out, 0x14).unwrap().0, 250 * 10_000);
        assert_eq!(read_ksystem_time(&out, 0x40 + 0x20).unwrap().0 as i64, -60 * 60 * 10_000_000);
        assert_eq!(read_ksystem_time(&out, 0x40 + 0x2C).unwrap().0, 12_595);
        // After pure user-mode spin across a slice: > 12_595!
        let spun_ticks = u32_at(&out, 0x80);
        assert!(spun_ticks > 12_595, "TickCount stayed {spun_ticks} across user-mode slices");
    }

    #[test]
    fn x64_and_arm64_guests_read_advancing_shared_clocks() {
        let mut x64 = Vec::new();
        x64.extend([0x48, 0x83, 0xEC, 0x28]);
        x64.extend([0x8B, 0x04, 0x25]); x64.extend((SHARED_USER_DATA + 0x04).to_le_bytes());
        x64.extend([0x89, 0x04, 0x25]); x64.extend(OUT.to_le_bytes());
        x64.extend([0x48, 0x8B, 0x04, 0x25]); x64.extend((SHARED_USER_DATA + 0x14).to_le_bytes());
        x64.extend([0x48, 0x89, 0x04, 0x25]); x64.extend((OUT + 8).to_le_bytes());
        x64.extend([0x48, 0x8B, 0x04, 0x25]); x64.extend((SHARED_USER_DATA + 0x320).to_le_bytes());
        x64.extend([0x48, 0x89, 0x04, 0x25]); x64.extend((OUT + 16).to_le_bytes());
        x64.extend([0xB8]); x64.extend(STEP_THUNK.to_le_bytes());
        x64.extend([0xFF, 0xD0]);
        x64.extend([0x48, 0x8B, 0x04, 0x25]); x64.extend((SHARED_USER_DATA + 0x14).to_le_bytes());
        x64.extend([0x48, 0x89, 0x04, 0x25]); x64.extend((OUT + 24).to_le_bytes());
        x64.extend([0x48, 0x8B, 0x04, 0x25]); x64.extend((SHARED_USER_DATA + 0x320).to_le_bytes());
        x64.extend([0x48, 0x89, 0x04, 0x25]); x64.extend((OUT + 32).to_le_bytes());
        x64.extend([0xB8]); x64.extend(DONE_THUNK.to_le_bytes());
        x64.extend([0xFF, 0xD0]);

        let clock = SteppingClock::new();
        let image64 = make_image(IMAGE_FILE_MACHINE_AMD64, &x64);
        assert_eq!(crate::cpu::run(&image64, clock.clone(), None).unwrap().exit_code, 0);
        let out64 = clock.out.borrow();
        assert_eq!(u32_at(&out64, 0), TICK_COUNT_MULTIPLIER);
        assert_eq!(u64_at(&out64, 16), 12_345);
        assert_eq!(u64_at(&out64, 32), 12_595);
        assert_eq!(u64_at(&out64, 24) - u64_at(&out64, 8), 250 * 10_000);

        // ARM64: also verify pure user-mode slice advancement on ARM64!
        let arm64_words: [u32; 22] = [
            0xD2AF_FFC0 | 19, // movz x19, #0x7ffe, lsl #16
            0xD284_0000 | 20, // movz x20, #0x2000
            0xF2A0_0800 | 20, // movk x20, #0x40, lsl #16 (OUT = 0x0040_2000)
            0xB940_0660, // ldr w0, [x19, #4] (TickCountMultiplier)
            0xB900_0280, // str w0, [x20]
            0xF941_9261, // ldr x1, [x19, #0x320] (TickCountQuad)
            0xF900_0681, // str x1, [x20, #8]
            0xD280_0000 | ((STEP_THUNK & 0xFFFF) << 5) | 16,
            0xF2A0_0000 | (((STEP_THUNK >> 16) & 0xFFFF) << 5) | 16,
            0xD63F_0200, // blr x16 (Step)
            0xF941_9261, // ldr x1, [x19, #0x320] (TickCountQuad after Step)
            0xF900_0A81, // str x1, [x20, #16]
            // Spin up to 1,000,000 iterations (5M insns > 4M slice) until TickCountQuad > x1:
            0xD288_4802, // movz x2, #0x4240
            0xF2A0_01E2, // movk x2, #0xf, lsl #16 (1,000,000)
            0xF941_9263, // loop: ldr x3, [x19, #0x320]
            0xEB01_007F, // cmp x3, x1
            0x5400_0061, // b.ne done (+12)
            0xF100_0442, // subs x2, x2, #1
            0x54FF_FF81, // b.ne loop (-16)
            0xF900_0E83, // done: str x3, [x20, #24]
            0xD280_0000 | ((DONE_THUNK & 0xFFFF) << 5) | 16,
            0xF2A0_0000 | (((DONE_THUNK >> 16) & 0xFFFF) << 5) | 16,
        ];
        let mut arm64: Vec<u8> = arm64_words.iter().flat_map(|w| w.to_le_bytes()).collect();
        arm64.extend(0xD63F_0200u32.to_le_bytes()); // blr x16 (Done)
        let clock_arm = SteppingClock::new();
        let image_arm = make_image(IMAGE_FILE_MACHINE_ARM64, &arm64);
        assert_eq!(crate::cpu::run(&image_arm, clock_arm.clone(), None).unwrap().exit_code, 0);
        let out_arm = clock_arm.out.borrow();
        assert_eq!(u32_at(&out_arm, 0), TICK_COUNT_MULTIPLIER);
        assert_eq!(u64_at(&out_arm, 8), 12_345);
        assert_eq!(u64_at(&out_arm, 16), 12_595);
        assert!(u64_at(&out_arm, 24) > 12_595, "ARM64 TickCount stayed {} across slices", u64_at(&out_arm, 24));
    }
}
