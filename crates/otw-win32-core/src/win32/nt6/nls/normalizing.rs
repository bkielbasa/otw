//! NormalizeString and IsNormalizedString (#2572), as Windows answered
//! `norm2572.c`: what they refuse, the room they ask for and the places of
//! what has no normalization form. The text's work is `unicode::normalize`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::unicode::{is_normalized, normalize_into, Failure, Form};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

use super::idn::{STATUS_BUFFER_TOO_SMALL, STATUS_INVALID_PARAMETER, STATUS_SUCCESS};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_NO_UNICODE_TRANSLATION: u32 = 1113;

fn last_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// (form, source, length): the form, and the text with its NUL when the
/// length is -1. None with no form, no source or a length below -1.
fn arguments(memory: &mut dyn GuestMemory, a: &[u64]) -> Option<(Form, Vec<u16>)> {
    let (form, source, length) = (Form::from_number(a[0] as u32)?, a[1], a[2] as i32);
    if source == 0 || length < -1 {
        return None;
    }
    let mut text = super::units(memory, source, length);
    if length < 0 {
        text.push(0);
    }
    Some((form, text))
}

/// NormalizeString(form, source, length, destination, room): the units
/// written, or with no room the estimate; 0 or less when it fails.
pub(super) fn normalize_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (source, destination, room) = (a[1], a[3], a[4] as i32);
    let arguments = arguments(memory, a).filter(|_| room >= 0);
    // The buffer's room may not share memory with the text.
    let shared = |length: usize| {
        let buffer = destination != 0 && room > 0 && length > 0;
        buffer && destination < source.saturating_add(length as u64 * 2) && source < destination.saturating_add(room as u64 * 2)
    };
    let Some((form, text)) = arguments.filter(|(_, text)| !shared(text.len())) else {
        last_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    };
    last_error(ctx, 0);
    if destination == 0 || room == 0 {
        return form.estimate(text.len()).min(i32::MAX as u64);
    }
    let (out, failure) = normalize_into(form, &text, room as usize);
    crate::win32::unicode::write_wide_at(memory, destination, &out, false);
    // The failures' numbers are negative.
    let negative = |value: u64| u64::from((value.min(i32::MAX as u64) as u32).wrapping_neg());
    match failure {
        None => out.len() as u64,
        Some(Failure::Bad(place)) => {
            last_error(ctx, ERROR_NO_UNICODE_TRANSLATION);
            negative(place as u64)
        }
        Some(Failure::Short(needed)) => {
            last_error(ctx, ERROR_INSUFFICIENT_BUFFER);
            negative(needed)
        }
    }
}

/// IsNormalizedString(form, source, length): TRUE or FALSE, the last error
/// left as it was; FALSE with an error for what cannot be answered.
pub(super) fn is_normalized_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let Some((form, text)) = arguments(memory, a) else {
        last_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    };
    match is_normalized(form, &text) {
        Ok(normalized) => u64::from(normalized),
        Err(_) => {
            last_error(ctx, ERROR_NO_UNICODE_TRANSLATION);
            0
        }
    }
}

const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
const STATUS_NO_UNICODE_TRANSLATION: u32 = 0xC000_0717;

/// NTDLL's form argument, or the status that refuses it.
fn native_form(number: u32) -> Result<Form, u32> {
    Form::from_number(number).ok_or(if number == 0 { STATUS_INVALID_PARAMETER } else { STATUS_OBJECT_NAME_NOT_FOUND })
}

/// RtlNormalizeString(form, source, length, destination, LONG *room):
/// NormalizeString's answers as an NTSTATUS, the room becoming the length,
/// the estimate or the place (`idn2622.c`, #2622).
pub(super) fn rtl_normalize(memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (source, destination, size) = (a[1], a[3], a[4]);
    let form = match native_form(a[0] as u32) {
        Ok(form) => form,
        Err(status) => return u64::from(status),
    };
    let room = if size == 0 { None } else { memory.read_u32_at(size).map(|room| room as i32) };
    let (Some(room), Some((_, text))) = (room, arguments(memory, a)) else {
        return u64::from(STATUS_INVALID_PARAMETER);
    };
    // A NULL buffer asks for the estimate whatever the room says.
    let room = if destination == 0 { 0 } else { room };
    let shared = room > 0 && !text.is_empty() && destination < source + text.len() as u64 * 2 && source < destination + room as u64 * 2;
    if room < 0 || shared {
        return u64::from(STATUS_INVALID_PARAMETER);
    }
    let (status, length) = if room == 0 {
        (STATUS_SUCCESS, form.estimate(text.len()))
    } else {
        let (out, failure) = normalize_into(form, &text, room as usize);
        crate::win32::unicode::write_wide_at(memory, destination, &out, false);
        match failure {
            None => (STATUS_SUCCESS, out.len() as u64),
            Some(Failure::Bad(place)) => (STATUS_NO_UNICODE_TRANSLATION, place as u64),
            Some(Failure::Short(needed)) => (STATUS_BUFFER_TOO_SMALL, needed),
        }
    };
    let _ = memory.write_u32_at(size, length.min(i32::MAX as u64) as u32);
    u64::from(status)
}

/// RtlIsNormalizedString(form, source, length, BOOLEAN *answer).
pub(super) fn rtl_is_normalized(memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let answer = a[3];
    let form = match native_form(a[0] as u32) {
        Ok(form) => form,
        Err(status) => return u64::from(status),
    };
    let Some((_, text)) = arguments(memory, a).filter(|_| answer != 0) else {
        return u64::from(STATUS_INVALID_PARAMETER);
    };
    match is_normalized(form, &text) {
        Ok(normalized) => {
            let _ = memory.write_bytes_at(answer, &[u8::from(normalized)]);
            u64::from(STATUS_SUCCESS)
        }
        Err(_) => u64::from(STATUS_NO_UNICODE_TRANSLATION),
    }
}

#[cfg(test)]
#[path = "normalizing_tests.rs"]
mod tests;
