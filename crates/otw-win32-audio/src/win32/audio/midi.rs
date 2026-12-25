//! WINMM's MIDI functions on a machine without MIDI devices (#2197: VS
//! Code's Code.exe imports them for Chromium's Web MIDI).
//!
//! OTW has no MIDI input or output device (midiInGetNumDevs and
//! midiOutGetNumDevs are 0, `winmm`), so no MIDI handle is ever valid.
//! As measured on Windows (`scripts/windows-oracle/vsc2197.c`, section
//! `midi`, run 51809591962; Server 2025 and 2022, x86 and x64 alike; no
//! MIDI input there, one output; the core's
//! `nt6/testdata/vsc2197-windows.txt`):
//!
//! - midiInOpen / midiOutOpen(&handle, id, callback, instance, flags):
//!   no handle out MMSYSERR_INVALPARAM; an id there is no device of (the
//!   mapper's too while there is none, whatever the flags)
//!   MMSYSERR_BADDEVICEID, the handle set to NULL.
//! - midiInGetDevCaps / midiOutGetDevCaps(id, caps, size): a size of 0
//!   MMSYSERR_NOERROR (any id); no caps MMSYSERR_INVALPARAM; an id there
//!   is no device of MMSYSERR_BADDEVICEID.
//! - midiInClose, Start, Stop and Reset, midiOutClose, Reset and
//!   ShortMsg of a handle there is none of: MMSYSERR_INVALHANDLE.
//! - midiInPrepareHeader(handle, header, size): no header, or a size too
//!   small (4), MMSYSERR_INVALPARAM before the handle is looked at, then
//!   MMSYSERR_INVALHANDLE. midiInUnprepareHeader of a header that is not
//!   prepared: MMSYSERR_NOERROR whatever the handle. midiInAddBuffer and
//!   midiOutLongMsg of a header that is not prepared: MIDIERR_UNPREPARED.
//! - midiOutPrepareHeader and midiOutUnprepareHeader look at the handle
//!   first: MMSYSERR_INVALHANDLE (with no header too).
//!
//! Not measured, and answered as the handle's: a prepared header handed
//! to midiInUnprepareHeader, midiInAddBuffer or midiOutLongMsg
//! (MMSYSERR_INVALHANDLE). A header size is too small below MIDIHDR's
//! `dwOffset` (the size before it grew; the probe's 4 was too small, the
//! whole structure enough).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiOutcome, GuestMemory, GuestMemoryAt};

const MMSYSERR_NOERROR: u32 = 0;
const MMSYSERR_BADDEVICEID: u32 = 2;
const MMSYSERR_INVALHANDLE: u32 = 5;
const MMSYSERR_INVALPARAM: u32 = 11;
const MIDIERR_UNPREPARED: u32 = 64;
/// MIDIHDR's dwFlags bit of a prepared header.
const MHDR_PREPARED: u32 = 2;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "midiInClose" | "midiInStart" | "midiInStop" | "midiInReset" | "midiOutClose" | "midiOutReset" => 1,
        "midiOutShortMsg" => 2,
        "midiInGetDevCapsA" | "midiInGetDevCapsW" | "midiOutGetDevCapsA" | "midiOutGetDevCapsW" | "midiInPrepareHeader"
        | "midiInUnprepareHeader" | "midiInAddBuffer" | "midiOutPrepareHeader" | "midiOutUnprepareHeader" | "midiOutLongMsg" => 3,
        "midiInOpen" | "midiOutOpen" => 5,
        _ => return None,
    })
}

/// (Where MIDIHDR's dwFlags is, its size up to dwOffset.)
fn header_layout(memory: &dyn GuestMemory) -> (u64, u64) {
    if memory.ptr_size() == 8 {
        (24, 48)
    } else {
        (16, 28)
    }
}

fn prepared(memory: &mut dyn GuestMemory, header: u64) -> bool {
    let (flags, _) = header_layout(memory);
    header != 0 && memory.read_u32_at(header + flags).unwrap_or(0) & MHDR_PREPARED != 0
}

/// The MMRESULT of MIDI function `name` (`a`: its arguments, whole).
pub fn result(memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match name {
        "midiInOpen" | "midiOutOpen" => {
            if arg(0) == 0 {
                return MMSYSERR_INVALPARAM;
            }
            let _ = memory.write_ptr_at(arg(0), 0);
            MMSYSERR_BADDEVICEID
        }
        "midiInGetDevCapsA" | "midiInGetDevCapsW" | "midiOutGetDevCapsA" | "midiOutGetDevCapsW" => {
            if arg(2) as u32 == 0 {
                MMSYSERR_NOERROR
            } else if arg(1) == 0 {
                MMSYSERR_INVALPARAM
            } else {
                MMSYSERR_BADDEVICEID
            }
        }
        "midiInPrepareHeader" => {
            let (_, least) = header_layout(memory);
            if arg(1) == 0 || (arg(2) as u32 as u64) < least {
                MMSYSERR_INVALPARAM
            } else {
                MMSYSERR_INVALHANDLE
            }
        }
        "midiInUnprepareHeader" if arg(1) != 0 && !prepared(memory, arg(1)) => MMSYSERR_NOERROR,
        "midiInAddBuffer" | "midiOutLongMsg" if arg(1) != 0 && !prepared(memory, arg(1)) => MIDIERR_UNPREPARED,
        _ => MMSYSERR_INVALHANDLE,
    }
}

pub fn call(memory: &mut dyn GuestMemory, name: &str, a: &[u64], count: usize) -> Option<ApiOutcome> {
    arg_count(name)?;
    Some(ApiOutcome::wide(u64::from(result(memory, name, a)), count))
}

#[cfg(test)]
#[path = "midi_tests.rs"]
mod tests;
