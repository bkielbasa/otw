//! `midi` against what Windows answered `vsc2197.c midi` (the core's
//! `nt6/testdata/vsc2197-windows.txt`; Server 2025 and 2022, x86 and x64
//! alike): the answers of a machine without a MIDI input, which OTW's
//! outputs answer too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/nt6/testdata/vsc2197-windows.txt");

/// Windows' `ret N` for `case`.
fn windows(version: &str, bits: &str, case: &str) -> u32 {
    let prefix = format!("{version} {bits} midi {case}: ret ");
    let rest = WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}"));
    rest.split(' ').next().unwrap().parse().unwrap()
}

const OUT: u64 = 0x1000;
const CAPS: u64 = 0x2000;
const HDR: u64 = 0x3000;

#[test]
fn no_midi_device_answers_as_windows_does_without_one() {
    for (bits, mut m) in [("x64", Sparse::new(8)), ("x86", Sparse::new(4))] {
        let hdr_size = if bits == "x64" { 120 } else { 64 };
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, case);
            for (case, id) in [("in-open-bad-id", 5u64), ("in-open-numdevs", 0), ("in-open-mapper", u64::from(u32::MAX))] {
                m.write_ptr(OUT as u32, 0x1234).unwrap();
                assert_eq!(result(&mut m, "midiInOpen", &[OUT, id, 0, 0, 0]), w(case), "{case}");
                assert_eq!(m.read_ptr(OUT as u32).unwrap(), 0, "{case}: the handle NULL");
            }
            assert_eq!(result(&mut m, "midiInOpen", &[OUT, 0, 0x40_1000, 0, 0x70000]), w("in-open-bad-flags"));
            assert_eq!(result(&mut m, "midiInOpen", &[0, 0, 0, 0, 0]), w("in-open-null-out"));
            assert_eq!(result(&mut m, "midiInGetDevCapsW", &[5, CAPS, 80]), w("in-caps-bad-id"));
            assert_eq!(result(&mut m, "midiInGetDevCapsW", &[0, CAPS, 80]), w("in-caps-numdevs"));
            assert_eq!(result(&mut m, "midiInGetDevCapsW", &[0, CAPS, 0]), w("in-caps-size0"));
            assert_eq!(result(&mut m, "midiInGetDevCapsW", &[0, 0, 80]), w("in-caps-null"));
            assert_eq!(result(&mut m, "midiInGetDevCapsW", &[u64::from(u32::MAX), CAPS, 80]), w("in-caps-mapper"));
            assert_eq!(result(&mut m, "midiInGetDevCapsW", &[5, CAPS, 0]), w("in-caps-bad-id-size0"));
            assert_eq!(result(&mut m, "midiInClose", &[0]), w("in-close-null"));
            assert_eq!(result(&mut m, "midiInClose", &[0x1234]), w("in-close-bad"));
            assert_eq!(result(&mut m, "midiInStart", &[0]), w("in-start-null"));
            assert_eq!(result(&mut m, "midiInReset", &[0]), w("in-reset-null"));
            // An unprepared header.
            m.write_bytes(HDR as u32, &[0; 120]).unwrap();
            assert_eq!(result(&mut m, "midiInPrepareHeader", &[0, HDR, hdr_size]), w("in-prepare-null"));
            assert_eq!(result(&mut m, "midiInUnprepareHeader", &[0, HDR, hdr_size]), w("in-unprepare-null"));
            assert_eq!(result(&mut m, "midiInAddBuffer", &[0, HDR, hdr_size]), w("in-addbuffer-null"));
            assert_eq!(result(&mut m, "midiInPrepareHeader", &[0, 0, hdr_size]), w("in-prepare-null-hdr"));
            assert_eq!(result(&mut m, "midiInPrepareHeader", &[0, HDR, 4]), w("in-prepare-small"));
            assert_eq!(result(&mut m, "midiOutClose", &[0]), w("out-close-null"));
            assert_eq!(result(&mut m, "midiOutClose", &[0x1234]), w("out-close-bad"));
            assert_eq!(result(&mut m, "midiOutReset", &[0]), w("out-reset-null"));
            assert_eq!(result(&mut m, "midiOutShortMsg", &[0, 0x90]), w("out-shortmsg-null"));
            assert_eq!(result(&mut m, "midiOutLongMsg", &[0, HDR, hdr_size]), w("out-longmsg-null"));
            assert_eq!(result(&mut m, "midiOutPrepareHeader", &[0, HDR, hdr_size]), w("out-prepare-null"));
            assert_eq!(result(&mut m, "midiOutUnprepareHeader", &[0, HDR, hdr_size]), w("out-unprepare-null"));
            assert_eq!(result(&mut m, "midiOutPrepareHeader", &[0, 0, hdr_size]), w("out-prepare-null-hdr"));
            m.write_ptr(OUT as u32, 0x1234).unwrap();
            assert_eq!(result(&mut m, "midiOutOpen", &[OUT, 6, 0, 0, 0]), w("out-open-bad-id"));
            assert_eq!(m.read_ptr(OUT as u32).unwrap(), 0);
            assert_eq!(result(&mut m, "midiOutGetDevCapsW", &[6, 0, 0]), w("out-caps-bad-id"));
        }
    }
}

#[test]
fn a_32_bit_caller_s_midi_calls_take_their_stack_arguments() {
    // midiOutOpen(&handle, id, callback, instance, flags): five, as
    // midiInOpen.
    for name in ["midiInOpen", "midiOutOpen"] {
        assert_eq!(crate::win32::audio::arg_count("WINMM.dll", name), Some(5), "{name}");
    }
    assert_eq!(crate::win32::audio::arg_count("WINMM.dll", "midiOutShortMsg"), Some(2));
    assert_eq!(crate::win32::audio::arg_count("WINMM.dll", "midiOutGetDevCapsW"), Some(3));
}
