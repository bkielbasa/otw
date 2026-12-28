//! KERNEL32's FindResource, FindResourceEx and the EnumResource calls
//! (#2450), for programs of both widths, answered before any other
//! handler.
//!
//! As measured on Windows Server 2025 and 2022
//! (`scripts/windows-oracle/resenum2450.c`,
//! `testdata/resenum2450-windows.txt`), the same for a module and for a
//! data file's handle:
//!
//! - A type or a name given as text is compared in upper case; text that
//!   starts with `#` is a number, read as the C library reads one (blanks
//!   and a sign first, digits up to the first that is none, wrapping at
//!   32 bits): none, or more than 0xFFFF, is ERROR_INVALID_PARAMETER.
//! - EnumResourceTypes, EnumResourceNames and EnumResourceLanguages call
//!   back in the directory's order (a name as the file has it, a number
//!   as MAKEINTRESOURCE), with the handle and the type and name as the
//!   caller gave them. TRUE leaves the last error (EnumResourceLanguages
//!   sets 0). A callback that returns FALSE ends it: FALSE with
//!   ERROR_RESOURCE_ENUM_USER_STOP, whatever the callback set. No
//!   callback: ERROR_NOACCESS.
//! - The Ex calls' flags: RESOURCE_ENUM_MUI_SYSTEM (4) is
//!   ERROR_INVALID_PARAMETER; 0, RESOURCE_ENUM_VALIDATE (8) alone and
//!   LN|MUI are the file and its satellite; RESOURCE_ENUM_MUI (2) alone
//!   the satellite only (ERROR_MUI_FILE_NOT_FOUND where there is none);
//!   anything else the file only. The LangId picks the satellite (0: the
//!   thread's, or for the languages every satellite there is); it does
//!   not filter the file's own languages.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::resfind::{self, Key};
use crate::win32::user::ResName;
use crate::win32::{datafile, ApiContext, ApiOutcome, GuestMemory};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_BAD_EXE_FORMAT: u32 = 193;
const ERROR_NOACCESS: u32 = 998;
const ERROR_RESOURCE_ENUM_USER_STOP: u32 = 15106;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "FindResourceA" | "FindResourceW" | "EnumResourceTypesA" | "EnumResourceTypesW" => 3,
        "FindResourceExA" | "FindResourceExW" | "EnumResourceNamesA" | "EnumResourceNamesW" => 4,
        "EnumResourceLanguagesA" | "EnumResourceLanguagesW" | "EnumResourceTypesExA" | "EnumResourceTypesExW" => 5,
        "EnumResourceNamesExA" | "EnumResourceNamesExW" => 6,
        "EnumResourceLanguagesExA" | "EnumResourceLanguagesExW" => 7,
        _ => return None,
    })
}

/// Whether [`call`] answers `name`.
pub fn answers(name: &str) -> bool {
    arg_count(name).is_some() || matches!(name, "LoadResource" | "SizeofResource")
}

/// The number after a `#`: as the C library's `strtoul` reads it in
/// base ten, cut to 32 bits; None for no digit or more than 0xFFFF.
pub fn number(text: &str) -> Option<u32> {
    let text = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let mut value = 0u32;
    let mut any = false;
    for digit in digits.chars().map_while(|c| c.to_digit(10)) {
        value = value.wrapping_mul(10).wrapping_add(digit);
        any = true;
    }
    let value = if negative { value.wrapping_neg() } else { value };
    (any && value <= 0xFFFF).then_some(value)
}

/// A type or a name as the caller gave it at `va`: a number
/// (MAKEINTRESOURCE, or `#` and digits) or text in upper case.
pub fn parse(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Result<ResName, u32> {
    if va < 0x10000 {
        return Ok(ResName::Id(va as u32));
    }
    let text = if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, va)).into_owned()
    };
    match text.strip_prefix('#') {
        Some(digits) => number(digits).map(ResName::Id).ok_or(ERROR_INVALID_PARAMETER),
        None if wide => Ok(ResName::Name(text.to_uppercase())),
        None => Ok(ResName::Name(text.to_ascii_uppercase())),
    }
}

/// The module `handle` names as the subsystem knows it: the program's
/// own for NULL.
fn module_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64) -> u32 {
    match crate::win32::vmem::images::internal_address(ctx, memory, handle) {
        0 => ctx.image_base,
        module => module,
    }
}

/// Which of the file (`.0`) and its satellite (`.1`) the Ex calls' flags
/// ask for.
fn parts(flags: u32) -> Result<(bool, bool), u32> {
    if flags & 4 != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let both = flags & !8 == 0 || flags & 3 == 3;
    Ok((both || flags & 2 == 0, both || flags & 2 != 0))
}

/// The types of `module` (no `kind`), the names of `kind` (no `name`) or
/// the languages of `kind`, `name`, of the file and its satellites as
/// `flags` and `lang` say.
pub fn listed(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, kind: Option<&ResName>, name: Option<&ResName>, flags: u32, lang: u16) -> Result<Vec<Key>, u32> {
    let (file, satellite) = parts(flags)?;
    let of = |memory: &mut dyn GuestMemory, module: u32| -> Result<Vec<Key>, u32> {
        match (kind, name) {
            (None, _) => resfind::own_types(memory, module),
            (Some(kind), None) => resfind::own_names(memory, module, kind),
            (Some(kind), Some(name)) => Ok(resfind::own_languages(memory, module, kind, name)?.into_iter().map(|(lang, _)| Key::Id(u32::from(lang))).collect()),
        }
    };
    let own = of(memory, module);
    if !resfind::is_main(memory, module) {
        return if file { own } else { Err(resfind::ERROR_MUI_FILE_NOT_FOUND) };
    }
    if !satellite {
        return own;
    }
    let satellites = if lang != 0 {
        resfind::satellite_of_id(ctx, memory, module, lang).map(|handle| vec![handle])
    } else if name.is_some() {
        Ok(resfind::all_satellites(ctx, memory, module)).and_then(|all| if all.is_empty() { Err(resfind::ERROR_MUI_FILE_NOT_FOUND) } else { Ok(all) })
    } else {
        resfind::preferred_satellite(ctx, memory, module).map(|handle| vec![handle])
    };
    let Ok(satellites) = satellites else {
        return if file { own } else { Err(resfind::ERROR_MUI_FILE_NOT_FOUND) };
    };
    let (mut merged, mut error) = match own {
        Ok(keys) if file => (Some(keys), None),
        Err(error) if file => (None, Some(error)),
        _ => (None, None),
    };
    for handle in satellites {
        match of(memory, handle) {
            Ok(keys) => {
                let merged = merged.get_or_insert_with(Vec::new);
                for key in keys {
                    if !merged.contains(&key) {
                        merged.push(key);
                    }
                }
            }
            Err(in_satellite) => {
                error.get_or_insert(in_satellite);
            }
        }
    }
    let mut merged = merged.ok_or(error.unwrap_or(resfind::ERROR_RESOURCE_DATA_NOT_FOUND))?;
    // (As one directory: names first, then numbers.)
    merged.sort_by(|a, b| match (a, b) {
        (Key::Name(a), Key::Name(b)) => a.cmp(b),
        (Key::Name(_), Key::Id(_)) => core::cmp::Ordering::Less,
        (Key::Id(_), Key::Name(_)) => core::cmp::Ordering::Greater,
        (Key::Id(a), Key::Id(b)) => a.cmp(b),
    });
    Ok(merged)
}

/// Call `callback` for each of `keys` with the handle, `given` (the type,
/// or the type and the name, as the caller gave them), the key and
/// `param`: TRUE, or FALSE where the callback said so.
fn each(ctx: &ApiContext, memory: &mut dyn GuestMemory, callback: u64, handle: u64, given: &[u64], keys: Vec<Key>, param: u64, wide: bool) -> bool {
    let mut texts = Vec::new();
    let mut whole = true;
    for key in keys {
        let key = match key {
            Key::Id(id) => u64::from(id),
            Key::Name(units) => {
                let bytes: Vec<u8> = if wide {
                    units.iter().chain(&[0]).flat_map(|unit| unit.to_le_bytes()).collect()
                } else {
                    [crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units).as_slice(), &[0]].concat()
                };
                let at = ctx.shared.borrow().heap.alloc(bytes.len() as u32).unwrap_or(0);
                let _ = memory.write_bytes(at, &bytes);
                texts.push(at);
                u64::from(at)
            }
        };
        let args: Vec<u64> = [handle].into_iter().chain(given.iter().copied()).chain([key, param]).collect();
        if memory.call_guest_at(callback, &args).unwrap_or(0) as u32 == 0 {
            whole = false;
            break;
        }
    }
    for at in texts {
        ctx.shared.borrow().heap.free(at);
    }
    whole
}

/// FindResource, FindResourceEx and the EnumResource calls. None for any
/// other call.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    // LoadResource and SizeofResource of no resource: nothing, and
    // ERROR_INVALID_PARAMETER (LockResource of none leaves the error).
    if matches!(name, "LoadResource" | "SizeofResource") {
        if args.get(1).copied().unwrap_or(0) != 0 {
            return None;
        }
        ctx.shared.borrow_mut().last_error = 87;
        return Some(ApiOutcome::new(0, 2));
    }
    let count = arg_count(name)?;
    let a = |index: usize| args.get(index).copied().unwrap_or(0);
    let fail = |error: u32| {
        ctx.shared.borrow_mut().last_error = error;
        Some(ApiOutcome::new(0, count))
    };
    let wide = name.ends_with('W');
    let ex = name.contains("Ex");
    let module = module_of(ctx, memory, a(0));
    let handle = if a(0) == 0 { crate::win32::vmem::images::public_base(memory, module) } else { a(0) };
    // The language a find asks for. (Arms of their own:
    // `scripts/api-inventory.py` takes the functions OTW exports from
    // the arms that answer them.)
    let asked = match name {
        "FindResourceA" | "FindResourceW" => Some(0),
        "FindResourceExA" | "FindResourceExW" => Some(a(3) as u16),
        _ => None,
    };
    if let Some(lang) = asked {
        let (kind_at, name_at) = if ex { (a(1), a(2)) } else { (a(2), a(1)) };
        if datafile::is_bytes_without_the_bit(ctx, module) {
            return fail(ERROR_NOACCESS);
        }
        let (kind, resource) = match (parse(memory, kind_at, wide), parse(memory, name_at, wide)) {
            (Ok(kind), Ok(resource)) => (kind, resource),
            (Err(error), _) | (_, Err(error)) => return fail(error),
        };
        let found = match resfind::find(ctx, memory, module, &kind, &resource, lang) {
            Ok(found) => Ok((found.va, found.size)),
            // (A resource of another module of the program, as OTW's
            // programs have found one before: no language asked for, and
            // no module or the program's own. A module that is named has
            // the resource or not, as on Windows.)
            Err(error) if (a(0) == 0 || module == ctx.image_base) && resfind::is_default(lang) => {
                crate::win32::user::find_resource_any(ctx, memory, a(0) as u32, &kind, &resource).ok_or(error)
            }
            Err(error) => Err(error),
        };
        return match found {
            Ok((va, size)) => {
                ctx.shared.borrow_mut().resource_sizes.insert(va, size);
                Some(ApiOutcome::new(va, count))
            }
            Err(error) => fail(error),
        };
    }
    // (module, [type, [name,]] callback, parameter[, flags, language])
    let level = match name {
        "EnumResourceTypesA" | "EnumResourceTypesW" | "EnumResourceTypesExA" | "EnumResourceTypesExW" => 0,
        "EnumResourceNamesA" | "EnumResourceNamesW" | "EnumResourceNamesExA" | "EnumResourceNamesExW" => 1,
        "EnumResourceLanguagesA" | "EnumResourceLanguagesW" | "EnumResourceLanguagesExA" | "EnumResourceLanguagesExW" => 2,
        _ => return None,
    };
    let (callback, param) = (a(level + 1), a(level + 2));
    let (flags, lang) = if ex { (a(level + 3) as u32, a(level + 4) as u16) } else { (0, 0) };
    if callback == 0 {
        return fail(ERROR_NOACCESS);
    }
    let mut asked = Vec::new();
    for index in 1..=level {
        match parse(memory, a(index), wide) {
            Ok(key) => asked.push(key),
            Err(error) => return fail(error),
        }
    }
    // (A handle that is no module's: the languages say so.)
    if level == 2 && memory.read_bytes(module & !3, 2).as_deref() != Some(b"MZ") {
        return fail(ERROR_BAD_EXE_FORMAT);
    }
    let keys = match listed(ctx, memory, module, asked.first(), asked.get(1), flags, lang) {
        Ok(keys) => keys,
        Err(error) => return fail(error),
    };
    let given: Vec<u64> = (1..=level).map(a).collect();
    if !each(ctx, memory, callback, handle, &given, keys, param, wide) {
        return fail(ERROR_RESOURCE_ENUM_USER_STOP);
    }
    if level == 2 {
        ctx.shared.borrow_mut().last_error = 0;
    }
    Some(ApiOutcome::new(1, count))
}

#[cfg(test)]
mod tests {
    use super::{number, parts};

    #[test]
    fn a_number_after_the_hash_is_read_as_strtoul_reads_it() {
        // (`resenum2450.c`: "#10", "#0010", "#10x", "# 10", "#+10" and
        // "#4294967306" are type 10; "#0x0A" is 0; "#", "#65546" and
        // "#-65526" are ERROR_INVALID_PARAMETER.)
        for text in ["10", "0010", "10x", " 10", "+10", "4294967306"] {
            assert_eq!(number(text), Some(10), "{text:?}");
        }
        assert_eq!(number("0x0A"), Some(0));
        for text in ["", "65546", "-65526", "x"] {
            assert_eq!(number(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_ex_calls_flags_pick_the_file_and_its_satellite() {
        assert_eq!(parts(0), Ok((true, true)));
        assert_eq!(parts(1), Ok((true, false)));
        assert_eq!(parts(2), Ok((false, true)));
        assert_eq!(parts(3), Ok((true, true)));
        assert_eq!(parts(4), Err(87));
        assert_eq!(parts(8), Ok((true, true)));
        assert_eq!(parts(0x10), Ok((true, false)));
    }
}
