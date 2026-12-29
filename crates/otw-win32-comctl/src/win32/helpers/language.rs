//! InitMUILanguage and GetMUILanguage: the language a program names for the
//! common controls' own texts (Notepad3 at its start, #2911).
//!
//! As `scripts/windows-oracle/muilang2911.c` found it: the process's, for
//! every thread; 0 until named, whatever the thread's UI language is; kept
//! as given, a language or not; the last error left alone. (OTW's controls
//! have their texts in English alone, so naming one changes no text.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ApiContext;

/// The language the process named.
#[derive(Default)]
pub(super) struct Language(u16);

pub(super) fn call(ctx: &ApiContext, name: &str, a: &[u64]) -> Option<u64> {
    let mut shared = ctx.shared.borrow_mut();
    match name {
        "InitMUILanguage" => shared.ext.get_mut::<Language>().0 = a[0] as u16,
        "GetMUILanguage" => return Some(shared.ext.get_mut::<Language>().0.into()),
        _ => return None,
    }
    Some(0)
}

#[cfg(test)]
#[path = "language_tests.rs"]
mod tests;
