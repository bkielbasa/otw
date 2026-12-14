//! The DLL registry (#399, #401): the DLL families outside the core (the
//! leaves: Direct3D 11 and OpenGL, DirectWrite, GDI+, ...) tell the core
//! what they serve, so that the core's dispatch never names them.
//!
//! A call still goes the way it went when the core named each leaf in its
//! chains of `if`s (`call_subsystem`, `own_arg_count` and
//! `dispatch_with_memory` in `win32/mod.rs`, `x64::call` and
//! `x64::arg_count`): where a leaf stood in a chain, the chain now asks the
//! registered leaves, in their [`Dll::order`]. Each place a chain asks is
//! one pair of methods of [`Dll`], so the order relative to the core's own
//! steps (the sandbox first, then the C runtimes, a metafile DC's
//! recording before GDI, ...) is the one the chain has always had.
//!
//! The leaves are registered once, by what builds the system (`leaves`,
//! for the runner and the bare-metal kernel alike, before a program's image
//! is made), with an explicit list: a linker-section registry (`inventory`,
//! `linkme`) does not work on the UEFI targets built with `build-std`.
//!
//! The call path stays free of allocations (#390, #397): the registered
//! list is a slice read through a `OnceLock`, and asking it is a loop.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::OnceLock;

use crate::kernel::{pe::ImportName, syscall::Native};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// What a leaf says about a call: `None` when the call is not its (the
/// chain goes on), `Some(answer)` when it is, `answer` itself `None` when
/// the leaf has no such function (the chain ends there all the same, as
/// it did when the core asked the leaf by name).
pub type Answer<T> = Option<Option<T>>;

/// A DLL family outside the core. Every method has a default that claims
/// nothing, so a leaf implements only the places it is asked at.
pub trait Dll: Sync {
    /// The family's name (`"gdiplus"`, `"d3d11"`): for tests and traces.
    fn name(&self) -> &'static str;

    /// Where it is asked among the leaves at each place: lower first. The
    /// leaves registered so far each serve DLLs of their own, so no two
    /// claim the same call and the order among them changes nothing; it
    /// is kept as the chains had it (DirectWrite, GDI+, audio, OpenGL,
    /// Direct3D 11, the Task Scheduler, the Windows Runtime).
    fn order(&self) -> u8 {
        50
    }

    /// A 32-bit program's call that runs the leaf's 64-bit code with its
    /// arguments widened: asked in `call_subsystem` after the C runtimes
    /// and before the process list, and first in `own_arg_count`.
    fn wide32_arg_count(&self, _dll: &str, _name: &ImportName) -> Answer<usize> {
        None
    }

    /// The call of [`Dll::wide32_arg_count`].
    fn wide32_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &[u32]) -> Answer<ApiOutcome> {
        None
    }

    /// A 32-bit call by name, the leaf's own 32-bit code: asked in
    /// `dispatch_with_memory` (and `own_arg_count`) among the DLLs served
    /// by their name, after the CryptoAPI and before VERSION.
    fn arg_count32(&self, _dll: &str, _name: &str) -> Answer<usize> {
        None
    }

    /// The call of [`Dll::arg_count32`]. `caller` is the guest return
    /// address.
    fn call32(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &str, _args: &[u32], _caller: u32) -> Answer<ApiOutcome> {
        None
    }

    /// A 64-bit program's call: asked in `x64::call` and `x64::arg_count`
    /// after the C runtimes, before a thread is preempted.
    fn arg_count64(&self, _dll: &str, _name: &ImportName) -> Answer<usize> {
        None
    }

    /// The call of [`Dll::arg_count64`]: `args` are the call's arguments,
    /// whole.
    fn call64(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &[u64]) -> Answer<ApiOutcome> {
        None
    }

    /// The machine code a 32-bit process runs one of the leaf's functions
    /// as (a FLOAT result put on the x87 stack), instead of a plain
    /// system call.
    fn native32(&self, _dll: &str, _name: &str) -> Answer<Native> {
        None
    }

    /// Guest-callable entry points that are not a DLL's exports: COM
    /// methods by pseudo-DLL (`d3d11.dll`, `DWrite.dll`), added to the
    /// process image as `(DLL, name)`.
    fn entry_points(&self, _entries: &mut Vec<(String, String)>) {}
}

static DLLS: OnceLock<Vec<&'static dyn Dll>> = OnceLock::new();

/// Register the leaves, once, before the first program's image is made.
/// They are asked in their [`Dll::order`] (equal orders as listed). A
/// later call is ignored: there is one system, and one list.
pub fn register(dlls: &[&'static dyn Dll]) {
    DLLS.get_or_init(|| {
        let mut sorted = dlls.to_vec();
        sorted.sort_by_key(|dll| dll.order());
        sorted
    });
}

/// The registered leaves, in order. Unit tests reach the subsystem
/// without a runner, so in them the system's list is registered on first
/// use.
pub fn dlls() -> &'static [&'static dyn Dll] {
    if let Some(dlls) = DLLS.get() {
        return dlls;
    }
    #[cfg(test)]
    crate::leaves::register();
    DLLS.get().map_or(&[], Vec::as_slice)
}

/// The leaf named `name`, if registered.
pub fn named(name: &str) -> Option<&'static dyn Dll> {
    dlls().iter().copied().find(|dll| dll.name() == name)
}

/// The first leaf's answer at [`Dll::wide32_arg_count`].
pub fn wide32_arg_count(dll: &str, name: &ImportName) -> Answer<usize> {
    dlls().iter().find_map(|leaf| leaf.wide32_arg_count(dll, name))
}

/// The first leaf's answer at [`Dll::wide32_call`].
pub fn wide32_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u32]) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.wide32_call(ctx, memory, dll, name, args))
}

/// The first leaf's answer at [`Dll::arg_count32`].
pub fn arg_count32(dll: &str, name: &str) -> Answer<usize> {
    dlls().iter().find_map(|leaf| leaf.arg_count32(dll, name))
}

/// The first leaf's answer at [`Dll::call32`].
pub fn call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], caller: u32) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.call32(ctx, memory, dll, name, args, caller))
}

/// The first leaf's answer at [`Dll::arg_count64`].
pub fn arg_count64(dll: &str, name: &ImportName) -> Answer<usize> {
    dlls().iter().find_map(|leaf| leaf.arg_count64(dll, name))
}

/// The first leaf's answer at [`Dll::call64`].
pub fn call64(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> Answer<ApiOutcome> {
    dlls().iter().find_map(|leaf| leaf.call64(ctx, memory, dll, name, args))
}

/// The first leaf's answer at [`Dll::native32`].
pub fn native32(dll: &str, name: &str) -> Answer<Native> {
    dlls().iter().find_map(|leaf| leaf.native32(dll, name))
}

/// Every leaf's entry points, in order.
pub fn entry_points(entries: &mut Vec<(String, String)>) {
    for leaf in dlls() {
        leaf.entry_points(entries);
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_leaves_are_asked_in_their_order() {
        let names: Vec<&str> = dlls().iter().map(|dll| dll.name()).collect();
        assert_eq!(names, ["dwrite", "gdiplus", "opengl", "d3d11"]);
        assert!(named("gdiplus").is_some());
        assert!(named("user32").is_none(), "the core is not a leaf");
    }

    #[test]
    fn no_two_leaves_claim_the_same_call() {
        // The order among the leaves changes nothing only while each
        // serves calls no other one does: at each place a chain asks,
        // one leaf at most claims a call.
        let mut entries = Vec::new();
        entry_points(&mut entries);
        assert!(!entries.is_empty());
        let mut calls: Vec<(String, String)> = entries;
        for (dll, name) in [
            ("DWrite.dll", "DWriteCreateFactory"),
            ("gdiplus.dll", "GdipCreatePen1"),
            ("opengl32.dll", "glBegin"),
            ("glu32.dll", "gluOrtho2D"),
            ("gdi32.dll", "SwapBuffers"),
            ("d3d11.dll", "D3D11CreateDevice"),
            ("dxgi.dll", "CreateDXGIFactory1"),
            ("dcomp.dll", "DCompositionCreateDevice"),
            ("d3dcompiler_47.dll", "D3DCompile"),
        ] {
            calls.push((dll.to_owned(), name.to_owned()));
        }
        for (dll, name) in &calls {
            let import = ImportName::ByName(name.clone());
            let claim = |ask: &dyn Fn(&dyn Dll) -> bool| dlls().iter().filter(|leaf| ask(**leaf)).count();
            let wide32 = claim(&|leaf| leaf.wide32_arg_count(dll, &import).is_some());
            let by_name = claim(&|leaf| leaf.arg_count32(dll, name).is_some());
            let x64 = claim(&|leaf| leaf.arg_count64(dll, &import).is_some());
            assert!(wide32 <= 1 && by_name <= 1, "{dll}!{name}: {wide32} {by_name}");
            assert_eq!(x64, 1, "{dll}!{name}");
            assert_eq!(wide32 + by_name, 1, "{dll}!{name}: one leaf, one place, for 32-bit programs");
        }
    }

    #[test]
    fn asking_the_leaves_about_a_call_of_the_core_allocates_nothing() {
        // Every call of the core's own DLLs now asks the leaves first at
        // their places in the chains: that must stay free of allocations
        // (#390, #397).
        let _ = dlls();
        for (dll, name) in [("KERNEL32.dll", "GetTickCount"), ("USER32.dll", "PeekMessageW"), ("gdi32.dll", "BitBlt")] {
            let import = ImportName::ByName(name.into());
            let (answers, made) = crate::kernel::sized::TestHeap::counted(|| {
                (wide32_arg_count(dll, &import), arg_count32(dll, name), arg_count64(dll, &import), native32(dll, name).is_some())
            });
            assert_eq!(answers, (None, None, None, false), "{dll}!{name}");
            assert_eq!(made, 0, "{dll}!{name}");
        }
    }
}
