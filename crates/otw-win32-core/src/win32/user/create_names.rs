//! The names in the CREATESTRUCT of a window OTW makes from a dialog
//! template: the dialog and its controls (#2261).
//!
//! On Windows `lpszName` and `lpszClass` of such a window point at its
//! title and its class's name (`scripts/windows-oracle/gui2261b.c`, part
//! `dlgname`, the same on Server 2025 and 2022, 64-bit and 32-bit): a
//! control without a title gets an empty string, not NULL, and one whose
//! title in the template is a resource ordinal (0xFFFF and the ordinal:
//! an icon's or bitmap's static) gets the byte 0xFF and the ordinal's two
//! bytes in an ANSI window procedure, 0xFFFF and the ordinal in a Unicode
//! one. A procedure a program put on a control's class reads them in
//! WM_NCCREATE and WM_CREATE; OTW gave NULL for both, which a program
//! that reads the name's first bytes does not survive.
//!
//! OTW's messages carry ANSI text and are made UTF-16 for a Unicode
//! procedure (`unicode::messages`), so the names are written as ANSI
//! after a mark that says they are OTW's: DefWindowProc then leaves the
//! window's text as the template gave it, and an ordinal is converted as
//! an ordinal, not as text.
//!
//! A control's class given by atom in the template is named by that
//! atom on Windows; OTW names it by its text.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::GuestMemory;
#[allow(unused_imports)]
use crate::win32::GuestMemoryAt;

/// What precedes a template's title that is text, and one that is an
/// ordinal.
const TEXT_MARK: [u8; 8] = *b"OTW\0txt\0";
const ORDINAL_MARK: [u8; 8] = *b"OTW\0ord\0";

/// The bytes to put after a CREATESTRUCT for a template's window, and
/// where in them its name and its class's name start.
#[derive(Debug, PartialEq, Eq)]
pub struct TemplateNames {
    pub bytes: Vec<u8>,
    pub name: u32,
    pub class: u32,
}

/// The names of a window made from a template: its `title` (or the
/// resource `ordinal` its title is) and its `class`.
pub fn template_names(title: &[u8], ordinal: Option<u16>, class: &str) -> TemplateNames {
    let mut bytes = Vec::new();
    match ordinal {
        Some(ordinal) => {
            bytes.extend(ORDINAL_MARK);
            bytes.push(0xFF);
            bytes.extend(ordinal.to_le_bytes());
        }
        None => {
            bytes.extend(TEXT_MARK);
            bytes.extend(title.iter().copied().take_while(|&b| b != 0));
        }
    }
    bytes.push(0);
    let class_at = bytes.len() as u32;
    bytes.extend(class.bytes());
    bytes.push(0);
    TemplateNames { bytes, name: TEXT_MARK.len() as u32, class: class_at }
}

/// What a CREATESTRUCT's `lpszName` at `name` is, if OTW wrote it for a
/// template's window: `Some(None)` its text, `Some(Some(ordinal))` a
/// resource ordinal; None for a program's own name.
pub fn template_name(memory: &mut dyn GuestMemory, name: u64) -> Option<Option<u16>> {
    if name < 0x10000 {
        return None;
    }
    let mark = memory.read_bytes_at(name - TEXT_MARK.len() as u64, TEXT_MARK.len())?;
    if mark == TEXT_MARK {
        return Some(None);
    }
    if mark != ORDINAL_MARK {
        return None;
    }
    let bytes = memory.read_bytes_at(name, 3)?;
    (bytes[0] == 0xFF).then(|| Some(u16::from_le_bytes([bytes[1], bytes[2]])))
}

#[cfg(test)]
#[path = "create_names_tests.rs"]
mod tests;
