//! What keeps each DLL of a process loaded (#2451, #2599).
//!
//! Counted are LoadLibrary, LdrLoadDll, LdrAddRefDll and
//! GetModuleHandleEx against FreeLibrary, FreeLibraryAndExitThread and
//! LdrUnloadDll. A DLL is loaded while it has a count, while it is pinned,
//! and while a loaded DLL imports it or forwards to it: DLLs that import
//! each other stay while any of them is held from outside and go together
//! (`scripts/windows-oracle/unload2599.c`, `shared` and `cycle`). A DLL
//! mapped as the process started is not in here: it stays until the process
//! ends, as on Windows.
//!
//! What becomes of one that nothing holds any more is `unload`'s. While
//! any holds it, its file refuses a writer and a delete (`shares::loaded`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::win32::shares::{self, loaded::Kind};
use crate::win32::{ApiContext, GuestMemory};

/// GetModuleHandleEx's flags.
const PIN: u32 = 1;
const UNCHANGED_REFCOUNT: u32 = 2;

/// A DLL loaded while the process runs.
#[derive(Clone, Debug, Default)]
struct Loads {
    count: u32,
    /// Mapped, what it imports being loaded.
    loading: bool,
    /// Being unloaded by this thread: told so, or what it needed is.
    going: Option<u32>,
    /// Never let go (GET_MODULE_HANDLE_EX_FLAG_PIN).
    pinned: bool,
    /// Which of the process's DLLs it was to finish loading.
    order: u32,
    /// The DLLs it imports or forwards to, which it holds, in the order it
    /// first needed them.
    needs: Vec<u32>,
}

impl Loads {
    /// Whether it stays whoever needs it.
    fn stays(&self) -> bool {
        self.count > 0 || self.pinned || self.loading || self.going.is_some()
    }
}

/// A process's DLLs loaded while it runs, by their handles.
#[derive(Clone, Debug, Default)]
pub struct Refs {
    loads: BTreeMap<u32, Loads>,
    loaded: u32,
    /// The hooks whose procedure is in a DLL, and the DLL each holds.
    hooks: Vec<(u32, u32)>,
    /// OTW's own DLLs given where the search found no file, by file name
    /// (lower case): the handle and the loaded DLLs that import it.
    builtins: BTreeMap<String, (u32, BTreeSet<u32>)>,
    /// OTW's own DLLs the process imported at start (or a DLL it started
    /// with forwarded to): kept until the process ends.
    started_builtins: Vec<u32>,
    /// For each of OTW's own DLLs, the loaded DLLs from disk that import
    /// or forward to it at run time.
    builtin_importers: BTreeMap<u32, BTreeSet<u32>>,
    /// OTW's own DLLs held at run time (`LoadLibrary`, pinned, or needed
    /// by a loaded DLL), in the order they became held.
    builtin_order: Vec<u32>,
}

impl Refs {
    /// Whether OTW's own DLL `handle` is held at run time.
    fn builtin_held(&self, handle: u32) -> bool {
        self.loads.get(&handle).is_some_and(|loads| loads.count > 0 || loads.pinned)
            || self.builtin_importers.get(&handle).is_some_and(|importers| !importers.is_empty())
    }

    fn note_runtime_builtin(&mut self, handle: u32) {
        if handle != 0 && !self.builtin_order.contains(&handle) {
            self.builtin_order.push(handle);
        }
    }

    fn prune_runtime_builtins(&mut self) {
        let mut kept = Vec::with_capacity(self.builtin_order.len());
        for &handle in &self.builtin_order {
            if self.builtin_held(handle) {
                kept.push(handle);
            }
        }
        self.builtin_order = kept;
    }

    /// The DLLs `from` need, they too.
    fn needed_by(&self, from: Vec<u32>) -> BTreeSet<u32> {
        let mut found = BTreeSet::new();
        let mut left = from;
        while let Some(handle) = left.pop() {
            if found.insert(handle) {
                left.extend(self.loads.get(&handle).into_iter().flat_map(|loads| &loads.needs));
            }
        }
        found
    }

    /// Whether anything keeps `handle` loaded.
    fn held(&self, handle: u32) -> bool {
        let staying = self.loads.iter().filter(|(_, loads)| loads.stays()).map(|(&handle, _)| handle).collect();
        self.needed_by(staying).contains(&handle)
    }
}

/// The DLL at `base` was mapped from `file` (None: not a file of the
/// drive), and is being loaded: [`ready`] or [`refused`] ends that. Its
/// file is held from now on.
pub fn mapped(ctx: &ApiContext, base: u32, file: Option<PathBuf>) {
    let pid = {
        let mut shared = ctx.shared.borrow_mut();
        shared.module_refs.loads.insert(base, Loads { loading: true, ..Loads::default() });
        shared.pid
    };
    if let Some(file) = file {
        shares::with(|s| s.hold(&file.to_string_lossy(), (pid, base), Kind::Image));
    }
}

/// The DLL at `base` is loaded: [`add`] counts it.
pub fn ready(ctx: &ApiContext, base: u32) {
    let refs = &mut ctx.shared.borrow_mut().module_refs;
    refs.loaded += 1;
    if let Some(loads) = refs.loads.get_mut(&base) {
        loads.loading = false;
        loads.order = refs.loaded;
    }
}

/// The DLL at `base` refused to be loaded: whatever counted it meanwhile
/// holds it no longer. True when it is to be unloaded (nothing else needs
/// it).
pub(super) fn refused(ctx: &ApiContext, base: u32) -> bool {
    ready(ctx, base);
    let refs = &mut ctx.shared.borrow_mut().module_refs;
    if let Some(loads) = refs.loads.get_mut(&base) {
        loads.count = 0;
        loads.pinned = false;
    }
    !refs.held(base)
}

/// The DLL at `base` stays until the process ends.
pub fn pin(ctx: &ApiContext, base: u32) {
    let own = crate::win32::kernel32::process_module_name(ctx, base).is_some()
        && !ctx.modules.borrow().iter().any(|m| m.image_base == base);
    let refs = &mut ctx.shared.borrow_mut().module_refs;
    if own {
        refs.loads.entry(base).or_default().pinned = true;
        refs.note_runtime_builtin(base);
    } else if let Some(loads) = refs.loads.get_mut(&base) {
        loads.pinned = true;
    }
}

/// How many hold `handle`: each time it was loaded, each loaded DLL that
/// needs it; None for a DLL not counted (one the process started with, or
/// never loaded).
pub fn count(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let refs = &ctx.shared.borrow().module_refs;
    let loads = refs.loads.get(&handle)?;
    let needing = refs.loads.values().filter(|loads| loads.needs.contains(&handle)).count() as u32;
    Some(if loads.pinned { u32::MAX } else { loads.count.saturating_add(needing) })
}

/// `handle` was loaded: once more, or (a DLL OTW provides) for the first
/// time.
pub fn add(ctx: &ApiContext, handle: u32) {
    // (One the process started with stays as it is.)
    let counted = ctx.shared.borrow().module_refs.loads.contains_key(&handle);
    let genuine = ctx.modules.borrow().iter().any(|m| m.image_base == handle);
    if handle == 0 || handle == ctx.image_base || (!counted && genuine) {
        return;
    }
    let own = !genuine && crate::win32::kernel32::process_module_name(ctx, handle).is_some();
    let mut shared = ctx.shared.borrow_mut();
    let loads = shared.module_refs.loads.entry(handle).or_default();
    loads.count = loads.count.saturating_add(1);
    if own {
        shared.module_refs.note_runtime_builtin(handle);
    }
}

/// The DLL at `base` needs `target`, which was loaded for it: held until
/// `base` goes.
pub fn needs(ctx: &ApiContext, base: u32, target: u32) {
    let refs = &mut ctx.shared.borrow_mut().module_refs;
    if base == target || !refs.loads.contains_key(&target) {
        return;
    }
    match refs.loads.get_mut(&base) {
        Some(loads) if loads.needs.contains(&target) => {}
        Some(loads) => loads.needs.push(target),
        // One the process started with, which never goes.
        None => pin_in(refs, target),
    }
}

fn pin_in(refs: &mut Refs, target: u32) {
    if let Some(loads) = refs.loads.get_mut(&target) {
        loads.pinned = true;
    }
}

/// The search for `file` found no file, and `handle` of OTW's own DLL was
/// given for it.
pub fn builtin_given(ctx: &ApiContext, file: &str, handle: u32) {
    let refs = &mut ctx.shared.borrow_mut().module_refs;
    refs.builtins.entry(file.to_ascii_lowercase()).or_default().0 = handle;
}

/// The DLL at `base` imports `file`, which OTW's own DLL answers.
pub fn needs_builtin(ctx: &ApiContext, base: u32, file: &str) {
    let refs = &mut ctx.shared.borrow_mut().module_refs;
    if let Some((_, importers)) = refs.builtins.get_mut(&file.to_ascii_lowercase()) {
        importers.insert(base);
    }
}

/// Record OTW's own DLL `handle` as imported when the process started.
pub fn started_builtin(ctx: &ApiContext, handle: u32) {
    let started = &mut ctx.shared.borrow_mut().module_refs.started_builtins;
    if handle != 0 && !started.contains(&handle) {
        started.push(handle);
    }
}

/// Record OTW's own DLLs among the import entries the process started with.
pub fn note_startup_imports<'a>(ctx: &ApiContext, imports: impl IntoIterator<Item = &'a crate::kernel::iat::IatEntry>) {
    for entry in imports {
        if entry.slot_va == 0 {
            continue;
        }
        let file = crate::win32::module::file_name(&entry.dll);
        let genuine = ctx.modules.borrow().iter().any(|m| {
            !m.going && !m.private && otw_fs::filesystem::same_name(m.name.rsplit(['\\', '/']).next().unwrap_or(&m.name), &file)
        });
        if genuine {
            continue;
        }
        let handle = crate::win32::kernel32::process_module_handle(ctx, &file)
            .or_else(|| crate::win32::kernel32::api_set_module(&file).and_then(|host| crate::win32::kernel32::process_module_handle(ctx, host)));
        if let Some(handle) = handle {
            started_builtin(ctx, handle);
        }
    }
}

/// The DLL at `base` imports or forwards to OTW's own DLL `handle`.
pub fn needs_builtin_handle(ctx: &ApiContext, base: u32, handle: u32) {
    if handle == 0 {
        return;
    }
    if !ctx.shared.borrow().module_refs.loads.contains_key(&base) {
        started_builtin(ctx, handle);
        return;
    }
    let refs = &mut ctx.shared.borrow_mut().module_refs;
    refs.builtin_importers.entry(handle).or_default().insert(base);
    refs.note_runtime_builtin(handle);
}

/// OTW's own DLLs the process imported at start, in import order.
pub fn started_builtins(ctx: &ApiContext) -> Vec<u32> {
    ctx.shared.borrow().module_refs.started_builtins.clone()
}

/// OTW's own DLLs the process holds at run time, in load order.
pub fn runtime_builtins(ctx: &ApiContext) -> Vec<u32> {
    ctx.shared.borrow().module_refs.builtin_order.clone()
}

/// OTW's own DLL of the name `file`, while the process has it loaded: a
/// LoadLibrary counts it or a loaded DLL imports it. It is then found by
/// its name without a search, as any loaded DLL is (#3046).
pub fn builtin_loaded(ctx: &ApiContext, file: &str) -> Option<u32> {
    let refs = &ctx.shared.borrow().module_refs;
    let (handle, importers) = refs.builtins.get(&file.to_ascii_lowercase())?;
    let counted = refs.loads.get(handle).is_some_and(|loads| loads.count > 0 || loads.pinned);
    (counted || !importers.is_empty()).then_some(*handle)
}

/// Whether OTW's own DLL `file` is not there for this process: one there
/// for the programs that import it, not for a search at run time, and
/// this process neither started with an import of it nor has a loaded DLL
/// that imports it. That is icuin.dll (#2877): .NET takes it, with
/// icuuc.dll, for the whole of ICU, which OTW has not got, and ends when
/// it lacks a function (`pal_icushim.c`); without it, it uses NLS.
pub fn hidden(ctx: &ApiContext, file: &str) -> bool {
    file.eq_ignore_ascii_case("icuin.dll")
        && !ctx.shared.borrow().sysaddr.imports_dll(file)
        && builtin_loaded(ctx, file).is_none()
}

/// GetModuleHandleEx with `flags` gave `handle`.
pub fn handle_given(ctx: &ApiContext, handle: u32, flags: u32) {
    if flags & PIN != 0 {
        pin(ctx, handle);
    } else if flags & UNCHANGED_REFCOUNT == 0 && count(ctx, handle).is_some() {
        add(ctx, handle);
    }
}

/// Hook `hook` calls the function at `procedure`: the DLL it is in stays
/// until the hook is gone ([`hooks_gone`]). On Windows a hook takes its
/// module when it is first called, and loads it again if it went before
/// that (`unload2599.c`, `hook` and `hook-used`): here it never goes.
pub fn hooked(ctx: &ApiContext, hook: u32, procedure: u32) {
    let module = ctx.modules.borrow().iter().find(|m| m.contains(procedure)).map(|m| m.image_base);
    let Some(module) = module.filter(|&module| count(ctx, module).is_some()) else { return };
    add(ctx, module);
    ctx.shared.borrow_mut().module_refs.hooks.push((hook, module));
}

/// The DLLs of hooks that are gone (UnhookWindowsHookEx, the end of their
/// thread) are held for them no longer.
pub fn hooks_gone(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let gone: Vec<u32> = {
        let shared = &mut *ctx.shared.borrow_mut();
        let hooks = &shared.gui.hooks;
        let mut gone = Vec::new();
        shared.module_refs.hooks.retain(|&(hook, module)| {
            let there = hooks.iter().any(|h| h.handle == hook);
            if !there {
                gone.push(module);
            }
            there
        });
        gone
    };
    for module in gone {
        release(ctx, memory, module);
    }
}

/// FreeLibrary of `handle`: once less, and gone with the last. False when
/// it is no loaded module's.
pub fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> bool {
    crate::win32::unload::free(ctx, memory, handle, false)
}

/// `handle` is loaded once less. True when nothing holds it any more.
pub(super) fn less(ctx: &ApiContext, handle: u32) -> bool {
    let refs = &mut ctx.shared.borrow_mut().module_refs;
    match refs.loads.get_mut(&handle) {
        Some(loads) if loads.count > 0 => loads.count -= 1,
        _ => return false,
    }
    refs.prune_runtime_builtins();
    !refs.held(handle)
}

/// The DLLs to be unloaded with `handle`, which nothing holds: those that
/// need it and that it needs, the last loaded first. `thread` unloads
/// them from now on; what they need stays until they no longer do
/// ([`take_need`]).
pub(super) fn going(ctx: &ApiContext, handle: u32, thread: u32) -> Vec<u32> {
    let refs = &mut ctx.shared.borrow_mut().module_refs;
    let needed = refs.needed_by(vec![handle]);
    let mut group: Vec<u32> = needed.into_iter().filter(|&other| refs.needed_by(vec![other]).contains(&handle)).collect();
    group.retain(|other| refs.loads.contains_key(other));
    group.sort_by_key(|other| std::cmp::Reverse(refs.loads.get(other).map_or(0, |loads| loads.order)));
    for other in &group {
        if let Some(loads) = refs.loads.get_mut(other) {
            loads.going = Some(thread);
        }
    }
    group
}

/// The thread unloading the DLL at `base`, if one is.
pub(super) fn unloaded_by(ctx: &ApiContext, base: u32) -> Option<u32> {
    ctx.shared.borrow().module_refs.loads.get(&base).and_then(|loads| loads.going)
}

/// `handle`, which was told that it goes, needs the next of its DLLs no
/// more: that DLL, and whether nothing holds it now. None: it needs none.
pub(super) fn take_need(ctx: &ApiContext, handle: u32) -> Option<(u32, bool)> {
    let refs = &mut ctx.shared.borrow_mut().module_refs;
    let loads = refs.loads.get_mut(&handle).filter(|loads| !loads.needs.is_empty())?;
    let needed = loads.needs.remove(0);
    let gone = refs.loads.contains_key(&needed) && !refs.held(needed);
    Some((needed, gone))
}

/// The DLL at `base` is unloaded: its file is let go.
pub(super) fn gone(ctx: &ApiContext, base: u32) {
    let pid = {
        let mut shared = ctx.shared.borrow_mut();
        shared.module_refs.loads.remove(&base);
        for (_, importers) in shared.module_refs.builtins.values_mut() {
            importers.remove(&base);
        }
        for importers in shared.module_refs.builtin_importers.values_mut() {
            importers.remove(&base);
        }
        shared.module_refs.prune_runtime_builtins();
        shared.pid
    };
    shares::with(|s| s.let_go((pid, base)));
}

#[cfg(test)]
#[path = "modrefs_tests.rs"]
mod tests;
