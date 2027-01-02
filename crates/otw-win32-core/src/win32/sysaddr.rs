//! The one address each system function has in a process (#2530).
//!
//! On Windows a function is one piece of code: what a program's import
//! slot holds, what GetProcAddress gives and what a DLL's export table
//! says are the same address, and a hook library that writes a jump there
//! is asked by every call, whoever makes it. OTW had a thunk for every
//! import slot, another for GetProcAddress, a stub in the images of NTDLL
//! and KERNEL32 for some and a copy of its machine code for others: a
//! detour of one was not seen through the others.
//!
//! Here a function's address is, in this order:
//!
//! 1. its stub in NTDLL's or KERNEL32's image, if their export tables
//!    have it (`nt::exports`): a program that walks the table finds that;
//! 2. the machine code it runs as in this process (`native`);
//! 3. its thunk (`kernel::thunk`): the first one an import slot of the
//!    program was given, else one of the dynamic slots.
//!
//! The function is named as the DLL that has it names it ([`canonical`]):
//! an API set's or KERNELBASE's name of one of KERNEL32's functions, an
//! ordinal of a named one and NTDLL's `Zw` names are all the same
//! function. Each of these begins with instructions a detour may copy.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::kernel::{iat::IatEntry, thunk::Width};
use crate::win32::{also_exported, kernel32, native, ApiContext, GuestMemory, ImportName};

/// What a process knows of its functions' addresses.
#[derive(Debug, Default)]
pub struct State {
    /// The import slots of functions the program started with, each still
    /// holding a thunk of its own; none once [`bind_imports`] has run.
    pub imports: Vec<IatEntry>,
    /// The thunk of each function they name: by DLL (lower case), then by
    /// name (`#n`: an ordinal).
    thunks: HashMap<String, HashMap<String, u32>>,
    /// The stubs in the images of NTDLL and KERNEL32, by name.
    ntdll: HashMap<&'static str, u32>,
    kernel32: HashMap<&'static str, u32>,
}

impl State {
    fn stubs(&mut self, dll: &str) -> Option<&mut HashMap<&'static str, u32>> {
        if dll.eq_ignore_ascii_case("ntdll.dll") {
            Some(&mut self.ntdll)
        } else if dll.eq_ignore_ascii_case("kernel32.dll") {
            Some(&mut self.kernel32)
        } else {
            None
        }
    }

    /// `dll`'s export table has `name`, its code at `at`.
    pub fn exported(&mut self, dll: &str, name: &'static str, at: u32) {
        if let Some(stubs) = self.stubs(dll) {
            stubs.insert(name, at);
        }
    }

    /// Whether the process started with an import of a function of `dll`.
    pub fn imports_dll(&self, dll: &str) -> bool {
        self.thunks.contains_key(&dll.to_ascii_lowercase())
    }

    /// The thunk an import slot of the program has for `dll!name`.
    pub fn thunk(&self, dll: &str, name: &str) -> Option<u32> {
        if self.thunks.is_empty() {
            return None;
        }
        self.thunks.get(&dll.to_ascii_lowercase())?.get(name).copied()
    }
}

/// The code a process's thunks and stubs are written in.
pub fn width(ctx: &ApiContext, memory: &dyn GuestMemory) -> Width {
    let shared = ctx.shared.borrow();
    Width::of(shared.x64 || memory.ptr_size() == 8, shared.arm64 || memory.is_arm64())
}

/// An import's name as text: `#n` for an ordinal.
pub fn text(name: &ImportName) -> String {
    match name {
        ImportName::ByName(name) => name.clone(),
        ImportName::Ordinal(ordinal) => format!("#{ordinal}"),
    }
}

/// The DLL OTW has `dll!name` in, and the name it has there.
pub fn canonical(dll: &str, name: &str) -> (String, String) {
    let host = also_exported::host(dll, name);
    let import = match name.strip_prefix('#').and_then(|n| n.parse::<u16>().ok()) {
        Some(ordinal) => ImportName::Ordinal(ordinal),
        None => ImportName::ByName(name.to_owned()),
    };
    let named = text(crate::win32::ole::import_as_named(host, &import));
    (also_exported::host(host, &named).to_owned(), named)
}

/// The address of `dll!name` in this process, if OTW has the function.
pub fn of(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str) -> Option<u32> {
    let (dll, name) = canonical(dll, name);
    if let Some(stub) = ctx.shared.borrow_mut().sysaddr.stubs(&dll).and_then(|stubs| stubs.get(name.as_str()).copied()) {
        return Some(stub);
    }
    native::address(ctx, memory, &dll, &name, || kernel32::dynamic_thunk(ctx, &dll, &name))
        .or_else(|| kernel32::dynamic_thunk(ctx, &dll, &name))
}

/// The address an import of `dll!name` is bound to: the function's, or a
/// thunk that says which function is missing when it is called.
pub fn of_import(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName) -> Option<u32> {
    let name = text(name);
    of(ctx, memory, dll, &name).or_else(|| kernel32::import_thunk(ctx, dll, &name))
}

/// The thunks of the program's own import slots become their functions'
/// (the first slot of each, and the built-in window procedures'), before
/// any other is given out.
pub fn note_thunks(ctx: &ApiContext) {
    let startup = {
        let mut shared = ctx.shared.borrow_mut();
        let state = &mut shared.sysaddr;
        for (name, &at) in ctx.builtin.iter().filter(|(name, &at)| name.starts_with("Def") && at != 0) {
            state.thunks.entry("user32.dll".to_owned()).or_default().insert(name.clone(), at);
        }
        let State { imports, thunks, .. } = state;
        for entry in imports.iter() {
            let (mut dll, name) = canonical(&entry.dll, &text(&entry.name));
            dll.make_ascii_lowercase();
            thunks.entry(dll).or_default().entry(name).or_insert(entry.thunk_va);
        }
        imports.clone()
    };
    crate::win32::modrefs::note_startup_imports(ctx, &startup);
}

/// Each import slot of the program gets its function's one address, as
/// Windows' loader binds it; one OTW does not have keeps its thunk.
///
/// NTDLL's are in its image: Firefox's launcher process walks
/// firefox.exe's import address table for ntdll.dll and sets up no DLL
/// blocklist for its child (ERROR_INVALID_DATA, DllBlocklistInit.cpp:126)
/// unless every entry lies there; it copies those entries into the child's
/// table, where the same addresses are NTDLL's too (#208).
pub fn bind_imports(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let imports = core::mem::take(&mut ctx.shared.borrow_mut().sysaddr.imports);
    for entry in &imports {
        if let Some(at) = of(ctx, memory, &entry.dll, &text(&entry.name)).filter(|&at| at != entry.thunk_va) {
            let _ = memory.write_ptr(entry.slot_va, u64::from(at));
        }
    }
}

#[cfg(test)]
#[path = "sysaddr_tests.rs"]
mod tests;
