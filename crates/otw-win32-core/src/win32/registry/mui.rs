//! `RegLoadMUIStringW(key, value, buffer, size, &used, flags, folder)`
//! (#2146): the text an indirect string `@FILE,-ID` names, string ID of
//! FILE's string table. GIMP 3's GIO reads its file-type and application
//! names so; OTW lacked the function. As measured on Windows
//! (`crt2146.c` round `mui`, `ucrt/testdata/crt2146-windows.txt`):
//!
//! - flags other than REG_MUI_STRING_TRUNCATE (1), an odd size, a `used`
//!   pointer with TRUNCATE or none without it: ERROR_INVALID_PARAMETER,
//!   before the value is looked at.
//! - no value ERROR_FILE_NOT_FOUND; one that is no string, or a string
//!   that is not `@FILE,-ID` (no "@", no comma, an ID without its minus):
//!   ERROR_INVALID_DATA.
//! - FILE may hold %VARIABLES% (in REG_SZ too), a `;comment` may follow,
//!   and a relative FILE is looked for in `folder` or as LoadLibrary
//!   does; a file that is not there ERROR_FILE_NOT_FOUND, an ID it has no
//!   string for ERROR_RESOURCE_NAME_NOT_FOUND.
//! - the text and its terminator, `used` their bytes; too small a buffer
//!   ERROR_MORE_DATA, nothing written, `used` the bytes needed; with
//!   TRUNCATE what fits and a terminator, success.
//! - the A form: ERROR_CALL_NOT_IMPLEMENTED.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const INVALID_DATA: u32 = 13;
const CALL_NOT_IMPLEMENTED: u32 = 120;
const RESOURCE_NAME_NOT_FOUND: u32 = 1814;
const TRUNCATE: u32 = 1;

/// `@FILE,-ID[;comment]`: FILE and ID; None for any other text.
pub(super) fn indirect(text: &str) -> Option<(&str, u32)> {
    let text = text.strip_prefix('@')?;
    let text = text.split(';').next().unwrap_or(text);
    let (file, id) = text.rsplit_once(',')?;
    let id = id.trim().strip_prefix('-')?.parse().ok()?;
    Some((file.trim(), id))
}

/// The call: `wide` false is RegLoadMUIStringA.
pub(super) fn load(ctx: &ApiContext, memory: &mut dyn GuestMemory, token: &Token, wide: bool, (args, whole): (&[u32], &[u64])) -> u32 {
    if !wide {
        return CALL_NOT_IMPLEMENTED;
    }
    let w = |index: usize| whole_at(args, whole, index);
    let (out, size, used, flags, folder) = (w(2), args[3], w(4), args[5], w(6));
    if flags & !TRUNCATE != 0 || size % 2 != 0 || (flags & TRUNCATE != 0) == (used != 0) {
        return INVALID_PARAMETER;
    }
    let Some(base) = with(|r| r.path(args[0])) else { return BAD_HANDLE };
    if !may_read(token, &base) {
        return ACCESS_DENIED;
    }
    let name = read_name(memory, w(1), true);
    let paths = view_read_paths(token, &base, memory.ptr_size() == 4);
    let Some((kind, data)) = with(|r| {
        let found = paths.iter().filter_map(|p| r.root.find(p)).find_map(|k| k.value(&name))?;
        Some((found.kind, found.data.clone()))
    }) else {
        return NOT_FOUND;
    };
    if kind != REG_SZ && kind != REG_EXPAND_SZ {
        return INVALID_DATA;
    }
    let text = String::from_utf8_lossy(data.strip_suffix(&[0]).unwrap_or(&data)).into_owned();
    let Some((file, id)) = indirect(&text) else { return INVALID_DATA };
    let mut file = crate::win32::env::expand(ctx, file);
    if folder != 0 && !file.contains(['\\', '/', ':']) {
        let folder = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, folder));
        file = format!("{}\\{file}", folder.trim_end_matches('\\'));
    }
    let units = match module_string(ctx, memory, &file, id) {
        Ok(units) => units,
        Err(error) => return error,
    };
    let needed = (units.len() as u32 + 1) * 2;
    if needed > size && flags & TRUNCATE == 0 {
        let _ = memory.write_u32_at(used, needed);
        return MORE_DATA;
    }
    let fits = units.len().min((size / 2).saturating_sub(1) as usize);
    if size >= 2 {
        crate::win32::unicode::write_wide_at(memory, out, &units[..fits], true);
    }
    if used != 0 {
        let _ = memory.write_u32_at(used, (fits as u32 + 1) * 2);
    }
    SUCCESS
}

/// String `id` of the string table of `file`: a module the process has
/// loaded with that file name, else the file mapped for its resources
/// for the call.
fn module_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: &str, id: u32) -> Result<Vec<u16>, u32> {
    let file_name = file.rsplit(['\\', '/']).next().unwrap_or(file).to_ascii_lowercase();
    let loaded = ctx.modules.borrow().iter().find(|m| {
        let named = String::from_utf8_lossy(&m.path).to_ascii_lowercase();
        named.rsplit(['\\', '/']).next() == Some(file_name.as_str()) || m.name.eq_ignore_ascii_case(&file_name)
    }).map(|m| m.image_base);
    // (The last error is the caller's: a registry call sets none.)
    let error = ctx.shared.borrow().last_error;
    let module = match loaded {
        Some(base) => Ok(base),
        // (A file that is not there: ERROR_FILE_NOT_FOUND, whatever
        // LoadLibrary says.)
        None => crate::win32::module::load_library(ctx, memory, file, crate::win32::module::AS_DATAFILE).map_err(|_| NOT_FOUND),
    };
    // (A data file's handle has the bit that says its view is the
    // file's bytes: `datafile`.)
    let found = module.map(|module| {
        let found = crate::win32::user::resource_string_entry(memory, module, id).map(|(_, units)| units).filter(|units| !units.is_empty());
        // (A module loaded already was loaded once more.)
        if loaded.is_none() && crate::win32::datafile::free(ctx, memory, module).is_none() {
            crate::win32::modrefs::release(ctx, memory, module);
        }
        found
    });
    ctx.shared.borrow_mut().last_error = error;
    found?.ok_or(RESOURCE_NAME_NOT_FOUND)
}
