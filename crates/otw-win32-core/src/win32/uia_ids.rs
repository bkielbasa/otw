//! UIAutomationCore's UiaLookupId (#2839): the id by which UI Automation
//! knows a property, pattern, event, control type, text attribute,
//! landmark, annotation or style, from its GUID. Godot's accessibility
//! library asks for them as its window opens.
//!
//! The ids are Windows' (`uia_ids.txt`, measured by
//! `scripts/windows-oracle/uia2839.c`). A GUID it does not know, one of
//! another type, no GUID and a type there is none of give 0, and the last
//! error stays as it was.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const IDS: &str = include_str!("uia_ids.txt");

/// The id of `guid` among those of `kind` (AutomationIdentifierType).
pub fn lookup(kind: u32, guid: &[u8]) -> Option<u32> {
    let braced = crate::win32::shell::guid_text(guid);
    let wanted = braced.trim_matches(|c| c == '{' || c == '}');
    IDS.lines().filter(|line| !line.starts_with('#')).find_map(|line| {
        let mut fields = line.split(' ');
        let (of, id, text) = (fields.next()?, fields.next()?, fields.next()?);
        (text.eq_ignore_ascii_case(wanted) && of.parse() == Ok(kind)).then(|| id.parse().ok()).flatten()
    })
}

#[cfg(test)]
#[path = "uia_ids_tests.rs"]
mod tests;
