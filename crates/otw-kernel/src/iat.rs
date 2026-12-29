//! Import Address Table construction.
//!
//! Every import not bound to genuine DLL code receives a synthetic thunk
//! address. The CPU recognises a call to a thunk and turns it into a system
//! call (see [`super::syscall`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::pe::{ImportName, PeError, PeImage};

/// Synthetic thunk region. Well above the guest image and below typical
/// guest stack addresses used by Win95 programs.
pub const THUNK_BASE: u32 = 0x7000_0000;
/// From one thunk to the next: a function's code with room for a detour
/// ([`super::thunk`], #2530).
pub const THUNK_STRIDE: u32 = 32;

#[derive(Clone, Debug)]
pub struct IatEntry {
    pub dll: String,
    pub name: ImportName,
    /// VA of the guest IAT slot that holds this thunk.
    pub slot_va: u32,
    /// Synthetic VA written into the slot and used as the dispatch key.
    pub thunk_va: u32,
}

/// What the bare-metal kernel says when it stops (`message`, from its
/// panic handler) while it serves a program's call: the import too. A
/// block a program's numbers asked for that the kernel's heap could not
/// give stops the kernel (no unwinding to end only the program, #348), and
/// the call is where to look; without it, finding Paint's
/// `CreateDIBSection` in #336 took a kernel that logged every call.
pub fn stopped_during(message: &str, call: Option<&IatEntry>) -> String {
    match call {
        None => String::from(message),
        Some(entry) => format!("{message} (in {})", call_name(entry)),
    }
}

/// An import as `DLL!name` (`DLL!#ordinal`).
pub fn call_name(entry: &IatEntry) -> String {
    match &entry.name {
        ImportName::ByName(name) => format!("{}!{name}", entry.dll),
        ImportName::Ordinal(ordinal) => format!("{}!#{ordinal}", entry.dll),
    }
}

#[derive(Clone, Debug)]
pub struct Iat {
    pub entries: Vec<IatEntry>,
    by_thunk: HashMap<u32, usize>,
}

impl Iat {
    pub fn build(image: &PeImage) -> Result<Self, PeError> {
        let mut entries = Vec::new();
        let mut by_thunk = HashMap::new();
        let mut next_thunk = THUNK_BASE;

        for dll in &image.imports {
            for (index, name) in dll.names.iter().enumerate() {
                let slot_rva = dll
                    .first_thunk_rva
                    .wrapping_add(index as u32 * if image.is64 { 8 } else { 4 });
                let slot_va = image.image_base.wrapping_add(slot_rva);
                let entry = IatEntry {
                    dll: dll.dll.clone(),
                    name: name.clone(),
                    slot_va,
                    thunk_va: next_thunk,
                };
                by_thunk.insert(next_thunk, entries.len());
                entries.push(entry);
                next_thunk = next_thunk.wrapping_add(THUNK_STRIDE);
            }
        }
        Ok(Self { entries, by_thunk })
    }

    /// Build an IAT from entries created by the multi-module loader.
    pub fn from_entries(entries: Vec<IatEntry>) -> Self {
        let by_thunk = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.thunk_va, index))
            .collect();
        Self { entries, by_thunk }
    }

    /// Number of genuine import slots (synthetic built-in thunks excluded).
    pub fn len(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.slot_va != 0)
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of thunk addresses, including synthetic built-in procedures.
    pub fn thunk_count(&self) -> usize {
        self.entries.len()
    }

    pub fn entry_for_thunk(&self, thunk_va: u32) -> Option<&IatEntry> {
        self.by_thunk
            .get(&thunk_va)
            .and_then(|index| self.entries.get(*index))
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_kernels_last_words_name_the_call_it_served() {
        // #336: what the blue screen says now, without a kernel that logs
        // every call.
        let entry = IatEntry { dll: "GDI32.dll".into(), name: ImportName::ByName("CreateDIBSection".into()), slot_va: 0, thunk_va: THUNK_BASE };
        let panic = "panicked at library/alloc/src/alloc.rs:699:9:\nmemory allocation of 8570923464 bytes failed";
        assert_eq!(stopped_during(panic, Some(&entry)), format!("{panic} (in GDI32.dll!CreateDIBSection)"));
        let by_ordinal = IatEntry { dll: "COMCTL32.dll".into(), name: ImportName::Ordinal(17), slot_va: 0, thunk_va: THUNK_BASE };
        assert_eq!(stopped_during("stopped", Some(&by_ordinal)), "stopped (in COMCTL32.dll!#17)");
        // The kernel's own work: the message alone.
        assert_eq!(stopped_during("stopped", None), "stopped");
    }
}
