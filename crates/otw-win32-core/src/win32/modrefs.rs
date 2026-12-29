//! How many times each DLL of a process is loaded (#2451).
//!
//! OTW never takes a loaded DLL out of a process: its code stays mapped
//! after the last FreeLibrary. What the rest of the system sees of it goes
//! then all the same, as on Windows (`scripts/windows-oracle/image2451.c`):
//! its file may be written and deleted again (`shares::loaded`: NSIS
//! deletes the plug-ins it unpacked and freed), and LoadLibraryEx as a
//! data file of a DLL OTW provides itself gives a view of its file again.
//!
//! Counted are LoadLibrary, LdrLoadDll, LdrAddRefDll and
//! GetModuleHandleEx against FreeLibrary, FreeLibraryAndExitThread and
//! LdrUnloadDll. A DLL a loaded one imports is held by it, once however
//! often it is loaded, until it goes itself. A DLL mapped as the process
//! started has no count here: it stays until the process ends, as on
//! Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::win32::shares::{self, loaded::Kind};
use crate::win32::ApiContext;

/// GetModuleHandleEx's flags.
const PIN: u32 = 1;
const UNCHANGED_REFCOUNT: u32 = 2;

/// A DLL loaded while the process runs.
#[derive(Clone, Debug, Default)]
struct Loads {
    count: u32,
    /// Mapped, what it imports being loaded.
    loading: bool,
    /// Never let go (GET_MODULE_HANDLE_EX_FLAG_PIN).
    pinned: bool,
    /// Its host file, when it came from a file of the drive.
    file: Option<PathBuf>,
    /// The DLLs it imports or forwards to, which it holds.
    needs: Vec<u32>,
}

/// A process's DLLs loaded while it runs, by their handles.
#[derive(Clone, Debug, Default)]
pub struct Refs(BTreeMap<u32, Loads>);

/// The DLL at `base` was mapped from `file` (None: not a file of the
/// drive), and is being loaded: [`ready`] or [`failed`] ends that. Its
/// file is held from now on.
pub fn mapped(ctx: &ApiContext, base: u32, file: Option<PathBuf>) {
    ctx.shared.borrow_mut().module_refs.0.insert(base, Loads { file, loading: true, ..Loads::default() });
    hold(ctx, base);
}

/// The DLL at `base` is loaded: [`add`] counts it.
pub fn ready(ctx: &ApiContext, base: u32) {
    if let Some(loads) = ctx.shared.borrow_mut().module_refs.0.get_mut(&base) {
        loads.loading = false;
    }
}

/// The DLL at `base` was mapped and did not start: not loaded.
pub fn failed(ctx: &ApiContext, base: u32) {
    ready(ctx, base);
    for needed in let_go(ctx, base) {
        release(ctx, needed);
    }
}

/// How many times `handle` is loaded; None for a DLL not counted (one the
/// process started with, or never loaded).
pub fn count(ctx: &ApiContext, handle: u32) -> Option<u32> {
    ctx.shared.borrow().module_refs.0.get(&handle).map(|loads| if loads.pinned { u32::MAX } else { loads.count })
}

/// `handle` was loaded: once more, or (a DLL OTW provides) for the first
/// time.
pub fn add(ctx: &ApiContext, handle: u32) {
    // (One the process started with stays as it is.)
    let counted = ctx.shared.borrow().module_refs.0.contains_key(&handle);
    if handle == 0 || handle == ctx.image_base || (!counted && ctx.modules.borrow().iter().any(|m| m.image_base == handle)) {
        return;
    }
    let first = {
        let mut shared = ctx.shared.borrow_mut();
        let loads = shared.module_refs.0.entry(handle).or_default();
        loads.count = loads.count.saturating_add(1);
        loads.count == 1 && !loads.pinned
    };
    // (Loaded again after its last FreeLibrary.)
    if first {
        hold(ctx, handle);
    }
}

/// The DLL at `base` needs `target`, which was loaded for it: held until
/// `base` goes. (Not one that is being loaded itself: two DLLs that
/// import each other would hold each other for good.)
pub fn needs(ctx: &ApiContext, base: u32, target: u32) {
    let new = {
        let shared = ctx.shared.borrow();
        let refs = &shared.module_refs.0;
        base != target
            && refs.get(&target).is_none_or(|loads| !loads.loading)
            && refs.get(&base).is_some_and(|loads| !loads.needs.contains(&target))
    };
    if new {
        add(ctx, target);
        if let Some(loads) = ctx.shared.borrow_mut().module_refs.0.get_mut(&base) {
            loads.needs.push(target);
        }
    }
}

/// GetModuleHandleEx with `flags` gave `handle`.
pub fn handle_given(ctx: &ApiContext, handle: u32, flags: u32) {
    if flags & PIN != 0 {
        if let Some(loads) = ctx.shared.borrow_mut().module_refs.0.get_mut(&handle) {
            loads.pinned = true;
        }
    } else if flags & UNCHANGED_REFCOUNT == 0 && count(ctx, handle).is_some() {
        add(ctx, handle);
    }
}

/// FreeLibrary of `handle`: once less, and gone with the last.
pub fn release(ctx: &ApiContext, handle: u32) {
    let mut going = vec![handle];
    while let Some(handle) = going.pop() {
        let last = {
            let mut shared = ctx.shared.borrow_mut();
            let Some(loads) = shared.module_refs.0.get_mut(&handle).filter(|loads| loads.count > 0 && !loads.pinned) else { continue };
            loads.count -= 1;
            loads.count == 0
        };
        if last {
            going.append(&mut let_go(ctx, handle));
        }
    }
}

/// The file of `handle` is held, by this process.
fn hold(ctx: &ApiContext, handle: u32) {
    let (pid, file) = {
        let shared = ctx.shared.borrow();
        (shared.pid, shared.module_refs.0.get(&handle).and_then(|loads| loads.file.clone()))
    };
    if let Some(file) = file {
        shares::with(|s| s.hold(&file.to_string_lossy(), (pid, handle), Kind::Image));
    }
}

/// The file of `handle` is let go, and what it needed is given back.
fn let_go(ctx: &ApiContext, handle: u32) -> Vec<u32> {
    let (pid, needs) = {
        let mut shared = ctx.shared.borrow_mut();
        let pid = shared.pid;
        (pid, shared.module_refs.0.get_mut(&handle).map(|loads| std::mem::take(&mut loads.needs)).unwrap_or_default())
    };
    shares::with(|s| s.let_go((pid, handle)));
    needs
}

#[cfg(test)]
#[path = "modrefs_tests.rs"]
mod tests;
