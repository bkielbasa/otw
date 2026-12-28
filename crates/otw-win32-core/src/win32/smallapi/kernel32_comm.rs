//! BuildCommDCB and BuildCommDCBAndTimeouts, A and W: a serial port's
//! settings from the text the `mode` command takes (#2260). They read a
//! text and fill in a structure; no port is touched.
//!
//! As Windows did in `kern2260.c` (section `comm`) and `conf2255.c`:
//!
//! - The old form, `baud[,parity[,data[,stop[,x|p]]]]`, with spaces after
//!   its commas and any part left out; baud rates by their first two
//!   digits (96 is 9600, 19 is 19200). It sets the flow control too: `x`
//!   XON/XOFF, `p` hardware handshaking, else neither.
//! - The new one, `baud= parity= data= stop= to= xon= odsr= octs= dtr=
//!   rts= idsr=` in any case, words set apart by spaces, each value one
//!   of its few. The documentation's `dtr=hs`, `rts=hs` and `rts=tg` are
//!   refused.
//! - What the text does not name stays, but for the stop bits: without
//!   `stop` it is one, or two at 110 baud (the new form's).
//! - A text that is neither is ERROR_INVALID_PARAMETER and changes
//!   nothing; so is one that starts with a port's name, for a machine
//!   without that port, which every OTW is.
//! - `to=on` makes the timeouts none but 60 seconds for a write, `to=off`
//!   none at all.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{is_wide, read_text_at, set_error, whole};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_PARAMETER: u32 = 87;

// The DCB's flags.
const OUTX_CTS_FLOW: u32 = 0x4;
const OUTX_DSR_FLOW: u32 = 0x8;
const DTR_CONTROL: u32 = 0x30;
const DTR_ENABLE: u32 = 0x10;
const DTR_HANDSHAKE: u32 = 0x20;
const DSR_SENSITIVITY: u32 = 0x40;
const OUT_X_IN_X: u32 = 0x300;
const RTS_CONTROL: u32 = 0x3000;
const RTS_ENABLE: u32 = 0x1000;
const RTS_HANDSHAKE: u32 = 0x2000;
/// What the old form sets, whichever flow control it names.
const FLOW: u32 = OUTX_CTS_FLOW | OUTX_DSR_FLOW | DTR_CONTROL | OUT_X_IN_X | RTS_CONTROL;

const TWO_STOP_BITS: u8 = 2;

/// What a text says: None for what it leaves as it was.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Settings {
    baud: Option<u32>,
    parity: Option<u8>,
    data: Option<u8>,
    stop: u8,
    /// The flags' bits it says something about, and what they become.
    mask: u32,
    flags: u32,
    /// `to=`
    timeouts: Option<bool>,
}

impl Settings {
    fn flag(&mut self, mask: u32, value: u32) {
        self.mask |= mask;
        self.flags = self.flags & !mask | value;
    }
}

fn baud(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let rate: u32 = text.parse().ok()?;
    Some(match rate {
        11 => 110,
        15 => 150,
        30 => 300,
        60 => 600,
        12 => 1200,
        24 => 2400,
        48 => 4800,
        96 => 9600,
        19 => 19200,
        other => other,
    })
}

fn one_of<T: Copy>(text: &str, values: &[(&str, T)]) -> Option<T> {
    values.iter().find(|(name, _)| name.eq_ignore_ascii_case(text)).map(|&(_, value)| value)
}

fn parity(text: &str) -> Option<u8> {
    one_of(text, &[("n", 0), ("o", 1), ("e", 2), ("m", 3), ("s", 4)])
}

fn data(text: &str) -> Option<u8> {
    one_of(text, &[("5", 5), ("6", 6), ("7", 7), ("8", 8)])
}

fn stop(text: &str) -> Option<u8> {
    one_of(text, &[("1", 0), ("1.5", 1), ("2", TWO_STOP_BITS)])
}

fn on(text: &str) -> Option<bool> {
    one_of(text, &[("on", true), ("off", false)])
}

/// `text`'s settings, or None for a text that is none.
pub fn settings(text: &str) -> Option<Settings> {
    let mut settings = Settings::default();
    let named = if text.starts_with(|c: char| c.is_ascii_digit()) { mode(text, &mut settings)? } else { words(text, &mut settings)? };
    settings.stop = named.unwrap_or(if settings.baud == Some(110) { TWO_STOP_BITS } else { 0 });
    Some(settings)
}

/// `96,n,8,1,x`: the stop bits it names, if any.
fn mode(text: &str, settings: &mut Settings) -> Option<Option<u8>> {
    let parts: Vec<&str> = text.split(',').map(|part| part.trim_start_matches(' ')).collect();
    if parts.len() > 5 {
        return None;
    }
    let part = |index: usize| parts.get(index).copied().filter(|part| !part.is_empty());
    settings.baud = Some(baud(parts[0])?);
    if let Some(text) = part(1) {
        settings.parity = Some(parity(text)?);
    }
    if let Some(text) = part(2) {
        settings.data = Some(data(text)?);
    }
    let named = match part(3) {
        Some(text) => Some(stop(text)?),
        None => None,
    };
    let flow = match part(4) {
        None => DTR_ENABLE | RTS_ENABLE,
        Some(text) => one_of(text, &[("x", OUT_X_IN_X | DTR_ENABLE | RTS_ENABLE), ("p", OUTX_CTS_FLOW | OUTX_DSR_FLOW | DTR_HANDSHAKE | RTS_HANDSHAKE)])?,
    };
    settings.flag(FLOW, flow);
    Some(named)
}

/// `baud=9600 parity=n`: the stop bits it names, if any.
fn words(text: &str, settings: &mut Settings) -> Option<Option<u8>> {
    let mut named = None;
    if text.starts_with(' ') {
        return None;
    }
    for word in text.split(' ').filter(|word| !word.is_empty()) {
        let (key, value) = word.split_once('=')?;
        let switch = |mask: u32| on(value).map(|on| if on { mask } else { 0 });
        match key.to_ascii_lowercase().as_str() {
            "baud" => settings.baud = Some(baud(value)?),
            "parity" => settings.parity = Some(parity(value)?),
            "data" => settings.data = Some(data(value)?),
            "stop" => named = Some(stop(value)?),
            "to" => settings.timeouts = Some(on(value)?),
            "xon" => settings.flag(OUT_X_IN_X, switch(OUT_X_IN_X)?),
            "odsr" => settings.flag(OUTX_DSR_FLOW, switch(OUTX_DSR_FLOW)?),
            "octs" => settings.flag(OUTX_CTS_FLOW, switch(OUTX_CTS_FLOW)?),
            "dtr" => settings.flag(DTR_CONTROL, switch(DTR_ENABLE)?),
            "rts" => settings.flag(RTS_CONTROL, switch(RTS_ENABLE)?),
            "idsr" => settings.flag(DSR_SENSITIVITY, switch(DSR_SENSITIVITY)?),
            _ => return None,
        }
    }
    Some(named)
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "BuildCommDCBA" | "BuildCommDCBW" => 2,
        "BuildCommDCBAndTimeoutsA" | "BuildCommDCBAndTimeoutsW" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let count = arg_count(name)?;
    let (text, dcb) = (whole(ctx, args, 0), whole(ctx, args, 1));
    let timeouts = if count == 3 { whole(ctx, args, 2) } else { 0 };
    let text = if text == 0 { None } else { Some(String::from_utf16_lossy(&read_text_at(memory, text, is_wide(name)))) };
    let Some(settings) = text.as_deref().and_then(settings).filter(|_| dcb != 0) else {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return Some(0);
    };
    fill(memory, dcb, &settings);
    if let Some(on) = settings.timeouts.filter(|_| timeouts != 0) {
        const WRITE_CONSTANT: u32 = 60_000;
        for field in 0..5 {
            let _ = memory.write_u32_at(timeouts + field * 4, if on && field == 4 { WRITE_CONSTANT } else { 0 });
        }
    }
    Some(1)
}

fn fill(memory: &mut dyn GuestMemory, dcb: u64, settings: &Settings) {
    if let Some(baud) = settings.baud {
        let _ = memory.write_u32_at(dcb + 4, baud);
    }
    let flags = memory.read_u32_at(dcb + 8).unwrap_or(0);
    let _ = memory.write_u32_at(dcb + 8, flags & !settings.mask | settings.flags);
    for (at, value) in [(18, settings.data), (19, settings.parity), (20, Some(settings.stop))] {
        if let Some(value) = value {
            let _ = memory.write_bytes_at(dcb + at, &[value]);
        }
    }
}

#[cfg(test)]
#[path = "kernel32_comm_tests.rs"]
mod tests;
