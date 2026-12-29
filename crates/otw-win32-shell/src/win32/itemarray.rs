//! `SHCreateShellItemArrayFromShellItem` (#2712): an `IShellItemArray` of
//! one item. LibreOffice makes one of its Save dialog's `GetResult` and
//! reads the names to save to from it, as it does from an Open dialog's
//! `GetResults`; with the stub that stood for it nothing was saved and
//! nothing said so. What Windows does (`lo2712.c` `arr-*`, run
//! 52464487874, `testdata/lo2712-items.txt`): the array counts one, item 0
//! is an object of its own for the same path, item 1 is E_FAIL; an
//! interface other than IShellItemArray and IUnknown is E_NOINTERFACE
//! with the out pointer NULL. A NULL item is an access violation there and
//! E_INVALIDARG here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::filedialog;
use crate::win32::nt6::typeinfo::{call_method, read_ptr, wide_at, write_ptr};
use crate::win32::{ApiContext, GuestMemory};

const E_INVALIDARG: u32 = 0x8007_0057;
const SIGDN_FILESYSPATH: u32 = 0x8005_8000;
/// IShellItem's GetDisplayName in its vtable.
const GET_DISPLAY_NAME: u32 = 5;

/// The path of an item of the program's own, as it names it.
fn asked(ctx: &ApiContext, memory: &mut dyn GuestMemory, item: u64) -> Option<String> {
    let out = ctx.shared.borrow_mut().heap.alloc(8)?;
    let _ = memory.write_ptr(out, 0);
    let hr = call_method(memory, item, GET_DISPLAY_NAME, &[SIGDN_FILESYSPATH.into(), out.into()]).map(|hr| hr as u32);
    let name = read_ptr(memory, out.into());
    let path = (hr == Some(0) && name != 0).then(|| wide_at(memory, name));
    let shared = ctx.shared.borrow_mut();
    shared.heap.free(out);
    // (CoTaskMemAlloc's, from the same heap.)
    if let Some(name) = u32::try_from(name).ok().filter(|&name| name != 0) {
        shared.heap.free(name);
    }
    path
}

/// SHCreateShellItemArrayFromShellItem(item, &iid, &array).
pub fn from_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, item: u64, iid: u64, out: u64) -> u32 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    if item == 0 {
        return E_INVALIDARG;
    }
    let own = u32::try_from(item).ok().and_then(|item| filedialog::item_path(ctx, item));
    let Some(path) = own.or_else(|| asked(ctx, memory, item)) else {
        return E_INVALIDARG;
    };
    let iid = memory.read_bytes_at(iid, 16).unwrap_or_default();
    filedialog::create_array(ctx, memory, vec![path], &iid, out)
}

#[cfg(test)]
#[path = "itemarray_tests.rs"]
mod tests;
