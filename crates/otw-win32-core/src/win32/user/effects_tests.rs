//! "Are effects on?" as programs ask SystemParametersInfo (#2961):
//! `testdata/fx2961-windows.txt` is what
//! scripts/windows-oracle/fx2961.c printed on Windows Server 2025 and
//! 2022. A Server keeps several effects off that a client has on: those
//! are held to the user preferences mask Microsoft documents.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::framemetrics_tests::{call, context, DATA};
use super::*;
use crate::win32::access;

const WINDOWS: &str = include_str!("../testdata/fx2961-windows.txt");
/// `UserPreferencesMask`'s documented default.
const DOCUMENTED: u32 = 0x8000_3E9E;
const SPI_GETUIEFFECTS: u32 = 0x103E;

fn animate(on: bool) {
    access::set(access::Settings { animation: on, ..access::current() });
}

fn field<'a>(line: &'a str, key: &str) -> &'a str {
    line.split_whitespace().find_map(|w| w.strip_prefix(key)?.strip_prefix('=')).unwrap_or_else(|| panic!("{key} in {line}"))
}

/// Each effect of `CLIENT_EFFECTS` sets, on Windows, the mask's bit
/// (action - 0x1000) / 2, which is on in the documented default.
#[test]
fn the_client_effects_are_on_in_the_documented_mask() {
    for action in CLIENT_EFFECTS {
        let bit = 1u32 << ((action - 0x1000) / 2);
        let line = WINDOWS.lines().find(|l| l.starts_with(&format!("mask {action:#x}=1 "))).unwrap();
        let bin = field(line, "bin");
        let bytes: Vec<u8> = (0..4).map(|i| u8::from_str_radix(&bin[2 * i..2 * i + 2], 16).unwrap()).collect();
        assert_eq!(u32::from_le_bytes(bytes.try_into().unwrap()), 0x8003_1290 | bit, "{line}");
        assert_ne!(DOCUMENTED & bit, 0, "{action:#x}");
    }
}

/// Menus, combo boxes, list boxes, selections and tool tips are animated
/// for a user who changed nothing, and not with "Reduce motion"; the
/// master switch stays on.
#[test]
fn the_effects_are_on_until_the_user_reduces_motion() {
    for x64 in [false, true] {
        let (ctx, mut memory) = context();
        ctx.shared.borrow_mut().x64 = x64;
        for on in [true, false] {
            animate(on);
            for name in ["SystemParametersInfoW", "SystemParametersInfoA"] {
                for action in CLIENT_EFFECTS {
                    memory.write_bytes(DATA, &[0xCD; 8]).unwrap();
                    assert_eq!(call(&ctx, &mut memory, name, &[action, 0, DATA, 0]), 1);
                    assert_eq!((memory.read_u32(DATA), memory.read_u32(DATA + 4)), (Some(u32::from(on)), Some(0xCDCD_CDCD)), "{action:#x}");
                }
                assert_eq!(call(&ctx, &mut memory, name, &[SPI_GETUIEFFECTS, 0, DATA, 0]), 1);
                assert_eq!(memory.read_u32(DATA), Some(1));
            }
        }
        animate(true);
    }
}

/// SPI_GETANIMATION answers in ANIMATIONINFO's iMinAnimate and leaves
/// cbSize; a wrong cbSize or uiParam fails as on Windows (whose lines
/// after "setanimation 1" have the animation on, as a client does).
#[test]
fn minimize_animation_is_answered_in_its_structure() {
    for x64 in [false, true] {
        let (ctx, mut memory) = context();
        ctx.shared.borrow_mut().x64 = x64;
        animate(true);
        let mut seen = 0;
        for line in WINDOWS.lines().filter(|l| l.starts_with("animation W ") || l.starts_with("animation A ")) {
            // (The Server's own default, off, is not a client's.)
            if line.contains("r=1") && line.contains("bytes=0800000000000000") {
                continue;
            }
            let name = if line.contains(" W ") { "SystemParametersInfoW" } else { "SystemParametersInfoA" };
            let number = |key: &str| field(line, key).parse::<u32>().unwrap();
            memory.write_bytes(DATA, &[0xCD; 12]).unwrap();
            memory.write_u32(DATA, number("cbSize")).unwrap();
            ctx.shared.borrow_mut().last_error = 57005;
            assert_eq!(call(&ctx, &mut memory, name, &[SPI_GETANIMATION, number("uiParam"), DATA, 0]), number("r"), "{line}");
            let bytes: String = memory.read_bytes(DATA, 12).unwrap().iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(bytes, field(line, "bytes"), "{line}");
            assert_eq!(ctx.shared.borrow().last_error, number("err"), "{line}");
            seen += 1;
        }
        assert_eq!(seen, 9);
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[SPI_GETANIMATION, 8, 0, 0]), 0, "no structure");
        // With "Reduce motion": off.
        animate(false);
        memory.write_u32(DATA, 8).unwrap();
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[SPI_GETANIMATION, 8, DATA, 0]), 1);
        assert_eq!((memory.read_u32(DATA), memory.read_u32(DATA + 4)), (Some(8), Some(0)));
        animate(true);
    }
}

/// No remote session, and no battery saver on a machine without a
/// battery: what else programs take for "save effects".
#[test]
fn the_session_is_local_and_the_battery_saver_off() {
    let (ctx, mut memory) = context();
    assert!(WINDOWS.contains("\nremote=0\n"));
    assert_eq!(call(&ctx, &mut memory, "GetSystemMetrics", &[0x1000]), 0, "SM_REMOTESESSION");
    let status: String = crate::win32::power::Status::default().bytes().iter().map(|b| format!("{b:02x}")).collect();
    assert!(WINDOWS.contains(&format!("\npower r=1 bytes={status}\n")), "{status}");
}
