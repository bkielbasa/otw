//! Looking a resource up in a module: the language that is found, what is
//! missing, and a `.mui` satellite's resources through its main file's
//! handle (#2450).
//!
//! As measured on Windows Server 2025 and 2022, 32- and 64-bit
//! (`scripts/windows-oracle/resenum2450.c`,
//! `testdata/resenum2450-windows.txt`), the same for a module, for a file
//! loaded as a data file and for one loaded as an image resource:
//!
//! - What is missing: no resources at all ERROR_RESOURCE_DATA_NOT_FOUND,
//!   the type ERROR_RESOURCE_TYPE_NOT_FOUND, the name
//!   ERROR_RESOURCE_NAME_NOT_FOUND, the language
//!   ERROR_RESOURCE_LANG_NOT_FOUND.
//! - A language asked for (FindResourceEx with a LANGID that has a
//!   primary language): that one, else its primary language alone
//!   (0x09 for 0x409), else the neutral one (0); no other sublanguage,
//!   never the first.
//! - No language asked for (FindResource, LoadString, FindResourceEx with
//!   0, or with a default: 0x400, 0x800, 0xC00, 0x1000, 0x1400): the ID
//!   as asked if the resource has it (so the neutral one for 0), else
//!   each of the thread's preferred UI languages and after each its
//!   primary language alone, the user's the same way, the thread's
//!   locale, and then the first there is.
//! - A file with a "MUI" resource that says it is the main file of
//!   satellites (`LANG\NAME.mui` beside it): a resource the main file has
//!   not is looked for in the satellite of the first preferred language
//!   that has one; a language asked for is looked for in that
//!   language's satellite first, then in the main file. A satellite that
//!   is not there is ERROR_MUI_FILE_NOT_FOUND the first time and
//!   ERROR_MUI_FILE_NOT_LOADED after. (Windows takes a satellite only
//!   with the main file's checksum; OTW takes the one that is there.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::security::FileOp;
use crate::win32::user::{self, ResName};
use crate::win32::{crt, datafile, ApiContext, GuestMemory};

pub const ERROR_RESOURCE_DATA_NOT_FOUND: u32 = 1812;
pub const ERROR_RESOURCE_TYPE_NOT_FOUND: u32 = 1813;
pub const ERROR_RESOURCE_NAME_NOT_FOUND: u32 = 1814;
pub const ERROR_RESOURCE_LANG_NOT_FOUND: u32 = 1815;
pub const ERROR_MUI_FILE_NOT_FOUND: u32 = 15100;
pub const ERROR_MUI_FILE_NOT_LOADED: u32 = 15105;

/// A directory entry's type, name or language: a number, or the string
/// as the file has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Id(u32),
    Name(Vec<u16>),
}

/// A resource that was found: its bytes, its language and the module (a
/// satellite's handle, or the one asked) they are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub va: u32,
    pub size: u32,
    pub lang: u16,
    pub module: u32,
}

fn word(memory: &mut dyn GuestMemory, va: u32) -> Option<u16> {
    let bytes = memory.read_bytes(va, 2)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// The entries of the directory at `directory` in the resources at
/// `root`, in the file's order: each key and its value (a directory's
/// offset with the high bit, or a data entry's).
fn entries(memory: &mut dyn GuestMemory, root: u32, directory: u32) -> Vec<(Key, u32)> {
    let count = u32::from(word(memory, directory + 12).unwrap_or(0)) + u32::from(word(memory, directory + 14).unwrap_or(0));
    let mut list = Vec::new();
    for index in 0..count.min(0x1_0000) {
        let entry = directory + 16 + index * 8;
        let (Some(id), Some(value)) = (memory.read_u32(entry), memory.read_u32(entry + 4)) else { break };
        let key = if id & 0x8000_0000 == 0 {
            Key::Id(id)
        } else {
            let string = root + (id & 0x7FFF_FFFF);
            let length = usize::from(word(memory, string).unwrap_or(0));
            let bytes = memory.read_bytes(string + 2, length * 2).unwrap_or_default();
            Key::Name(bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
        };
        list.push((key, value));
    }
    list
}

/// Whether the entry `key` is the one `wanted` asks for: a name by its
/// ASCII letters in upper case, as the lookups of `user` compare them.
fn is(key: &Key, wanted: &ResName) -> bool {
    match (key, wanted) {
        (Key::Id(id), ResName::Id(wanted)) => id == wanted,
        (Key::Name(units), ResName::Name(wanted)) => String::from_utf16_lossy(units).to_ascii_uppercase() == *wanted,
        _ => false,
    }
}

/// The directory `wanted` names in the one at `directory`.
fn child(memory: &mut dyn GuestMemory, root: u32, directory: u32, wanted: &ResName) -> Option<u32> {
    let (_, value) = entries(memory, root, directory).into_iter().find(|(key, _)| is(key, wanted))?;
    (value & 0x8000_0000 != 0).then(|| root + (value & 0x7FFF_FFFF))
}

/// The types `module` itself has, in its directory's order.
pub fn own_types(memory: &mut dyn GuestMemory, module: u32) -> Result<Vec<Key>, u32> {
    let root = user::resource_directory(memory, module).ok_or(ERROR_RESOURCE_DATA_NOT_FOUND)?;
    Ok(entries(memory, root, root).into_iter().map(|(key, _)| key).collect())
}

/// The names of the type `kind` `module` itself has.
pub fn own_names(memory: &mut dyn GuestMemory, module: u32, kind: &ResName) -> Result<Vec<Key>, u32> {
    let root = user::resource_directory(memory, module).ok_or(ERROR_RESOURCE_DATA_NOT_FOUND)?;
    let names = child(memory, root, root, kind).ok_or(ERROR_RESOURCE_TYPE_NOT_FOUND)?;
    Ok(entries(memory, root, names).into_iter().map(|(key, _)| key).collect())
}

/// The languages of the resource `kind`, `name` `module` itself has, in
/// its directory's order: each with the address of its data entry.
pub fn own_languages(memory: &mut dyn GuestMemory, module: u32, kind: &ResName, name: &ResName) -> Result<Vec<(u16, u32)>, u32> {
    let root = user::resource_directory(memory, module).ok_or(ERROR_RESOURCE_DATA_NOT_FOUND)?;
    let names = child(memory, root, root, kind).ok_or(ERROR_RESOURCE_TYPE_NOT_FOUND)?;
    let languages = child(memory, root, names, name).ok_or(ERROR_RESOURCE_NAME_NOT_FOUND)?;
    let list: Vec<(u16, u32)> = entries(memory, root, languages)
        .into_iter()
        .filter_map(|(key, value)| match key {
            Key::Id(id) if value & 0x8000_0000 == 0 => Some((id as u16, root + value)),
            _ => None,
        })
        .collect();
    if list.is_empty() { Err(ERROR_RESOURCE_NAME_NOT_FOUND) } else { Ok(list) }
}

/// Whether `asked` names no language: 0, or a default (a sublanguage of
/// no primary language).
pub fn is_default(asked: u16) -> bool {
    asked & 0x3FF == 0
}

/// Which of a resource's languages `list` is found for `asked`, with the
/// languages `preferred` (in order) for one that names none.
pub fn choose(list: &[u16], asked: u16, preferred: &[u16]) -> Option<usize> {
    let at = |wanted: u16| list.iter().position(|&lang| lang == wanted);
    if let Some(exact) = at(asked) {
        return Some(exact);
    }
    if !is_default(asked) {
        return at(asked & 0x3FF).or_else(|| at(0));
    }
    preferred.iter().find_map(|&lang| at(lang)).or(if list.is_empty() { None } else { Some(0) })
}

/// The languages looked for, in order, where none is asked for: the
/// thread's preferred UI languages (the thread's, the process's, the
/// user's), each followed by its primary language alone, then the
/// thread's locale.
pub fn preferred(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u16> {
    preferred_of(ctx, memory.current_thread(), true)
}

/// [`preferred`] for the thread `thread`; without `locale`, without the
/// thread's locale at its end (the language-neutral part of a file's
/// version is found so, #2483). The locale is the one SetThreadLocale
/// set (#2482: after `SetThreadLocale(0x415)` an entry 0x415 is found
/// before the first in the file, where the user's language has none).
pub fn preferred_of(ctx: &ApiContext, thread: u32, locale: bool) -> Vec<u16> {
    let mut list: Vec<u16> = Vec::new();
    let mut push = |lang: u16| {
        if !list.contains(&lang) {
            list.push(lang);
        }
    };
    for name in crate::win32::nt6::mui::resource_languages(ctx, thread) {
        let id = crate::win32::nt6::mui::language_id(name);
        if !is_default(id) {
            push(id);
        }
    }
    if locale {
        push(crate::win32::nt6::mui::thread_locale(ctx, thread) as u16);
    }
    list
}

/// The resource `kind`, `name` in `module` itself, in the language found
/// for `asked`: that language and the address of the data entry.
pub fn own_entry(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, kind: &ResName, name: &ResName, asked: u16) -> Result<(u16, u32), u32> {
    let languages = own_languages(memory, module, kind, name)?;
    let ids: Vec<u16> = languages.iter().map(|&(lang, _)| lang).collect();
    let preferred = if is_default(asked) { preferred(ctx, memory) } else { Vec::new() };
    Ok(languages[choose(&ids, asked, &preferred).ok_or(ERROR_RESOURCE_LANG_NOT_FOUND)?])
}

/// [`own_entry`]'s data.
pub fn find_own(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, kind: &ResName, name: &ResName, asked: u16) -> Result<Found, u32> {
    let (lang, entry) = own_entry(ctx, memory, module, kind, name, asked)?;
    let (rva, size) = (memory.read_u32(entry).ok_or(ERROR_RESOURCE_DATA_NOT_FOUND)?, memory.read_u32(entry + 4).ok_or(ERROR_RESOURCE_DATA_NOT_FOUND)?);
    let va = datafile::address(memory, module, rva).ok_or(ERROR_RESOURCE_DATA_NOT_FOUND)?;
    Ok(Found { va, size, lang, module })
}

// ── Satellites ───────────────────────────────────────────────────────

/// The "MUI" resource's signature, and where its file type is: 0x21 for
/// a main file, 0x22 for a satellite (as the probe's own files, built
/// by the resource compiler, have them).
const MUI_SIGNATURE: u32 = 0xFECD_FECD;
const MUI_FILE_TYPE: u32 = 16;
const MUI_MAIN: u32 = 0x21;

/// The satellites looked for so far: by the main file's address and the
/// language's name, the satellite's handle or 0 for none.
#[derive(Debug, Default)]
pub struct Satellites {
    tried: Vec<(u32, String, u32)>,
}

fn state<R>(ctx: &ApiContext, f: impl FnOnce(&mut Satellites) -> R) -> R {
    f(ctx.shared.borrow_mut().ext.get_mut::<Satellites>())
}

/// Whether `module` is the main file of satellites: its "MUI" resource
/// says so.
pub fn is_main(memory: &mut dyn GuestMemory, module: u32) -> bool {
    let Ok(languages) = own_languages(memory, module, &ResName::Name("MUI".into()), &ResName::Id(1)) else { return false };
    languages.iter().any(|&(_, entry)| {
        let Some(rva) = memory.read_u32(entry) else { return false };
        let Some(data) = datafile::address(memory, module, rva) else { return false };
        memory.read_u32(data) == Some(MUI_SIGNATURE) && memory.read_u32(data + MUI_FILE_TYPE) == Some(MUI_MAIN)
    })
}

/// The path of the file `module` is of, if OTW has it.
fn path_of(ctx: &ApiContext, module: u32) -> Option<String> {
    let path = if let Some(path) = datafile::path_of(ctx, module) {
        path
    } else if module == ctx.image_base {
        ctx.shared.borrow().program_path.clone()
    } else {
        ctx.modules.borrow().iter().find(|m| m.image_base == module).map(|m| m.path.clone())?
    };
    (!path.is_empty()).then(|| String::from_utf8_lossy(&path).into_owned())
}

/// Where the satellite of `module` for the language `lang` ("pl-PL") is.
fn satellite_path(ctx: &ApiContext, module: u32, lang: &str) -> Option<String> {
    satellite_file(&path_of(ctx, module & !3)?, lang)
}

/// Where the satellite of the file at `path` for the language `lang` is:
/// `LANG\NAME.mui` in the file's folder.
pub fn satellite_file(path: &str, lang: &str) -> Option<String> {
    let (folder, file) = path.rsplit_once(['\\', '/'])?;
    Some(format!("{folder}\\{lang}\\{file}.mui"))
}

/// Whether `module` has a satellite for `lang` on the disk.
fn satellite_exists(ctx: &ApiContext, module: u32, lang: &str) -> bool {
    satellite_path(ctx, module, lang).is_some_and(|path| crt::resolve(ctx, path.as_bytes(), FileOp::Read).is_ok_and(|host| host.is_file()))
}

/// The satellite of `module` for the language `lang`, loaded as a data
/// file the first time it is asked for: its handle, or
/// ERROR_MUI_FILE_NOT_FOUND the first time there is none and
/// ERROR_MUI_FILE_NOT_LOADED after.
pub fn satellite(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, lang: &str) -> Result<u32, u32> {
    let owner = module & !3;
    if let Some(handle) = state(ctx, |s| s.tried.iter().find(|(of, name, _)| *of == owner && name.eq_ignore_ascii_case(lang)).map(|&(_, _, handle)| handle)) {
        return if handle == 0 { Err(ERROR_MUI_FILE_NOT_LOADED) } else { Ok(handle) };
    }
    let error = ctx.shared.borrow().last_error;
    let loaded = match satellite_path(ctx, module, lang) {
        Some(path) if satellite_exists(ctx, module, lang) => datafile::load(ctx, memory, &path, datafile::AS_DATAFILE).ok().filter(|handle| handle & 3 != 0),
        _ => None,
    };
    ctx.shared.borrow_mut().last_error = error;
    state(ctx, |s| s.tried.push((owner, lang.to_string(), loaded.unwrap_or(0))));
    loaded.ok_or(ERROR_MUI_FILE_NOT_FOUND)
}

/// The satellite of `module` for the first of the thread's preferred
/// languages that has one.
pub fn preferred_satellite(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32) -> Result<u32, u32> {
    let names = crate::win32::nt6::mui::resource_languages(ctx, memory.current_thread());
    first_satellite(ctx, memory, module, &names)
}

/// The first satellite `module` has of the languages `names`; with none,
/// what the last one looked for says (ERROR_MUI_FILE_NOT_FOUND where it
/// was looked for the first time, ERROR_MUI_FILE_NOT_LOADED where it had
/// been: `resuse2483.c`, #2483).
fn first_satellite(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, names: &[&str]) -> Result<u32, u32> {
    let mut last = ERROR_MUI_FILE_NOT_LOADED;
    for lang in names {
        match satellite(ctx, memory, module, lang) {
            Ok(handle) => return Ok(handle),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// The satellite of `module` for the language with the ID `lang`: the
/// language's own, else its neutral language's ("pl" after "pl-PL").
pub fn satellite_of_id(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, lang: u16) -> Result<u32, u32> {
    use crate::win32::nt6::mui::language_of_id;
    // (A language OTW has no name of: by its number, never there.)
    let number = format!("{lang:04X}");
    let own = language_of_id(lang).unwrap_or(&number);
    let neutral = language_of_id(lang & 0x3FF).filter(|neutral| lang & 0x3FF != lang && *neutral != own);
    let names: Vec<&str> = [Some(own), neutral].into_iter().flatten().collect();
    first_satellite(ctx, memory, module, &names)
}

/// The message `id` of `module`'s message table (RT_MESSAGETABLE 1), as
/// FormatMessage with FORMAT_MESSAGE_FROM_HMODULE finds it (#2483,
/// measured: `resuse2483.c`): the table is found as FindResourceEx finds
/// it for `lang` (0 and the defaults: the thread's languages; a language:
/// that one, its primary language or the neutral one, else
/// ERROR_RESOURCE_LANG_NOT_FOUND; through a satellite as any resource),
/// and a message that table has not is ERROR_MR_MID_NOT_FOUND, whatever
/// another language's table has.
pub fn message(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, id: u32, lang: u16) -> Result<Vec<u16>, u32> {
    const ERROR_MR_MID_NOT_FOUND: u32 = 317;
    let table = find(ctx, memory, module, &ResName::Id(11), &ResName::Id(1), lang)?;
    let data = memory.read_bytes(table.va, table.size.min(1 << 20) as usize).ok_or(ERROR_RESOURCE_DATA_NOT_FOUND)?;
    crate::win32::misc::table_message(&data, id).ok_or(ERROR_MR_MID_NOT_FOUND)
}

/// Whether FormatMessage with FORMAT_MESSAGE_FROM_SYSTEM too goes on to
/// the system's messages after `error` from the module: where the
/// module's table has not the message or its satellite is not there, not
/// where the module has no table or none in the language.
pub fn message_falls_to_system(error: u32) -> bool {
    matches!(error, 317 | ERROR_MUI_FILE_NOT_FOUND | ERROR_MUI_FILE_NOT_LOADED)
}

/// Every satellite `module` has on the disk, of the languages OTW knows.
pub fn all_satellites(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32) -> Vec<u32> {
    let names: Vec<&'static str> = crate::win32::nt6::mui::known_languages().filter(|lang| satellite_exists(ctx, module, lang)).collect();
    names.into_iter().filter_map(|lang| satellite(ctx, memory, module, lang).ok()).collect()
}

/// The satellites of the file at `owner` go with it when it is unloaded.
pub fn forget(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32) {
    let gone: Vec<u32> = state(ctx, |s| {
        let (of_owner, rest): (Vec<_>, Vec<_>) = core::mem::take(&mut s.tried).into_iter().partition(|(of, _, _)| *of == owner & !3);
        s.tried = rest;
        of_owner.into_iter().map(|(_, _, handle)| handle).filter(|&handle| handle != 0).collect()
    });
    for handle in gone {
        let _ = datafile::free(ctx, memory, handle);
    }
}

/// The resource `kind`, `name` of `module` in the language found for
/// `asked`: in the module, or in its satellite.
pub fn find(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, kind: &ResName, name: &ResName, asked: u16) -> Result<Found, u32> {
    let own = find_own(ctx, memory, module, kind, name, asked);
    if !is_main(memory, module) {
        return own;
    }
    if is_default(asked) {
        // The main file's own first, then the preferred satellite's.
        if own.is_ok() {
            return own;
        }
        // (LOCALE_CUSTOM_DEFAULT, 0xC00: the satellite of the user's
        // language before the thread's. One case measured, `resuse2483.c`:
        // with pl-PL preferred and both satellites there, the en-US one's.)
        let users = if asked == 0x0C00 { first_satellite(ctx, memory, module, &crate::win32::nt6::mui::merged(&[], &[], true)).ok() } else { None };
        // (A type the main file has, with no such name: the name is what
        // is missing, with a satellite or without, `resuse2483.c`.)
        let in_main = own.err().unwrap_or(ERROR_RESOURCE_DATA_NOT_FOUND);
        let satellite = match users {
            Some(satellite) => satellite,
            None => preferred_satellite(ctx, memory, module).map_err(|no_satellite| if in_main >= ERROR_RESOURCE_NAME_NOT_FOUND { in_main } else { no_satellite })?,
        };
        return find_own(ctx, memory, satellite, kind, name, asked).map_err(|in_satellite| in_main.max(in_satellite));
    }
    // The language's satellite first, then the main file.
    match satellite_of_id(ctx, memory, module, asked) {
        Ok(satellite) => match find_own(ctx, memory, satellite, kind, name, asked) {
            Ok(found) => Ok(found),
            // (What is missing is what the one that came furthest says.)
            Err(in_satellite) => own.map_err(|in_main| in_main.max(in_satellite)),
        },
        Err(no_satellite) => match own {
            Err(ERROR_RESOURCE_DATA_NOT_FOUND | ERROR_RESOURCE_TYPE_NOT_FOUND | ERROR_RESOURCE_NAME_NOT_FOUND) => Err(no_satellite),
            own => own,
        },
    }
}

/// The string `id` of `module`'s string table (and its satellite's): the
/// address of its text in the resource and the text, an empty string of
/// a block that is there with no text; or what is missing.
pub fn string(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, id: u32) -> Result<(u32, Vec<u16>), u32> {
    let block = find(ctx, memory, module, &ResName::Id(6), &ResName::Id(id / 16 + 1), 0)?;
    let bytes = memory.read_bytes(block.va, block.size.min(0x1_0000) as usize).ok_or(ERROR_RESOURCE_NAME_NOT_FOUND)?;
    let (offset, units) = user::string_table_entry(&bytes, (id % 16) as usize).ok_or(ERROR_RESOURCE_NAME_NOT_FOUND)?;
    Ok((block.va + offset as u32, units))
}

#[cfg(test)]
mod tests {
    use super::choose;

    #[test]
    fn a_language_asked_for_is_itself_its_primary_language_or_the_neutral_one() {
        assert_eq!(choose(&[0x407, 0x409, 0x415], 0x409, &[]), Some(1));
        assert_eq!(choose(&[0x407, 0x409, 0x415], 0x809, &[]), None);
        assert_eq!(choose(&[0x009, 0x415], 0x809, &[]), Some(0));
        assert_eq!(choose(&[0x000, 0x009, 0x415], 0x409, &[]), Some(1));
        assert_eq!(choose(&[0x000, 0x415], 0x409, &[]), Some(0));
        assert_eq!(choose(&[0x409], 0x009, &[]), None);
    }

    #[test]
    fn no_language_asked_for_is_the_id_itself_a_preferred_one_or_the_first() {
        assert_eq!(choose(&[0x000, 0x409, 0x415], 0, &[0x409, 0x009]), Some(0));
        assert_eq!(choose(&[0x000, 0x409, 0x415], 0x400, &[0x409, 0x009]), Some(1));
        assert_eq!(choose(&[0x000, 0x009, 0x415], 0x400, &[0x409, 0x009]), Some(1));
        assert_eq!(choose(&[0x407, 0x800], 0x800, &[0x409, 0x009]), Some(1));
        assert_eq!(choose(&[0x415, 0x809], 0, &[0x409, 0x009]), Some(0));
        assert_eq!(choose(&[], 0, &[0x409]), None);
    }
}
