//! Resources: strings, icons, bitmaps and cursors from modules.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

// ── Resources ────────────────────────────────────────────────────────────

fn mem_u16(memory: &mut dyn GuestMemory, va: u32) -> Option<u16> {
    let bytes = memory.read_bytes(va, 2)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// Locate a module's resource directory in guest memory. `module` may be
/// the handle of a file loaded as a data file (`datafile`, #2420): the
/// view's address with a low bit, bit 0 for a view of the file's bytes,
/// where an address in the image is looked up through the sections.
pub fn resource_directory(memory: &mut dyn GuestMemory, module: u32) -> Option<u32> {
    let handle = module;
    let module = handle & !3;
    let pe_offset = memory.read_u32(module.wrapping_add(0x3c))?;
    let pe = module.wrapping_add(pe_offset);
    if memory.read_bytes(pe, 4)? != *b"PE\0\0" {
        return None;
    }
    let optional = pe.wrapping_add(24);
    // PE32 or PE32+ (whose data directories start 16 bytes later).
    let table = match mem_u16(memory, optional)? {
        0x10b => optional.wrapping_add(96),
        0x20b => optional.wrapping_add(112),
        _ => return None,
    };
    let directories = memory.read_u32(table.wrapping_sub(4))?;
    if directories <= 2 {
        return None;
    }
    let rva = memory.read_u32(table.wrapping_add(2 * 8))?;
    if rva == 0 {
        return None;
    }
    crate::win32::datafile::address(memory, handle, rva)
}

/// Whether `module` is the handle of a file loaded as a data file: its
/// resources are its own, none looked for in another module.
fn data_file(module: u32) -> bool {
    module & 3 != 0
}

/// The name of a resource directory entry at `string` (its length, then
/// UTF-16), in upper case.
fn directory_name(memory: &mut dyn GuestMemory, string: u32) -> Option<String> {
    let length = mem_u16(memory, string)? as usize;
    let bytes = memory.read_bytes(string + 2, length * 2)?;
    let text: String = bytes.chunks_exact(2).map(|c| char::from_u32(u16::from_le_bytes([c[0], c[1]]) as u32).unwrap_or('?')).collect();
    Some(text.to_ascii_uppercase())
}

/// A resource name or type: integer id or (upper-cased) string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResName {
    Id(u32),
    Name(String),
}

pub fn res_name(memory: &mut dyn GuestMemory, va: u32) -> ResName {
    res_name_at(memory, u64::from(va))
}

/// [`res_name`] of a whole pointer: a 64-bit program's name may be above
/// 4 GiB with a low half under 0x10000, no ID (#2028).
pub fn res_name_at(memory: &mut dyn GuestMemory, va: u64) -> ResName {
    if va < 0x10000 {
        return ResName::Id(va as u32);
    }
    let text = crate::win32::read_cstr_at(memory, va);
    if text.first() == Some(&b'#') {
        if let Ok(id) = String::from_utf8_lossy(&text[1..]).parse::<u32>() {
            return ResName::Id(id);
        }
    }
    ResName::Name(String::from_utf8_lossy(&text).to_ascii_uppercase())
}

/// `res_name` of a W function's name (UTF-16): an ID (`MAKEINTRESOURCE`
/// or "#123") or a name.
pub fn res_name_wide(memory: &mut dyn GuestMemory, va: u32) -> ResName {
    res_name_wide_at(memory, u64::from(va))
}

/// [`res_name_wide`] of a whole pointer: above 4 GiB with a low half
/// under 0x10000 is a name, no ID (#2028).
pub fn res_name_wide_at(memory: &mut dyn GuestMemory, va: u64) -> ResName {
    if va < 0x10000 {
        return ResName::Id(va as u32);
    }
    let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va));
    if let Some(id) = text.strip_prefix('#').and_then(|digits| digits.parse::<u32>().ok()) {
        return ResName::Id(id);
    }
    ResName::Name(text.to_uppercase())
}

/// Find a resource in a module's own directory with no thread to go by
/// (a loaded image's manifest and version, OTW's own lookups): the
/// neutral language, US English, English, then the first. What a program
/// loads goes through [`find_resource_found`]. Returns (data VA, size).
pub fn find_resource(
    memory: &mut dyn GuestMemory,
    module: u32,
    kind: &ResName,
    name: &ResName,
) -> Option<(u32, u32)> {
    let root = resource_directory(memory, module)?;
    let mut directory = root;
    for (level, wanted) in [Some(kind), Some(name), None].into_iter().enumerate() {
        let named = mem_u16(memory, directory + 12)? as u32;
        let ids = mem_u16(memory, directory + 14)? as u32;
        let mut found = None;
        let mut first = None;
        for index in 0..named + ids {
            let entry = directory + 16 + index * 8;
            let id = memory.read_u32(entry)?;
            let value = memory.read_u32(entry + 4)?;
            if first.is_none() {
                first = Some(value);
            }
            let matches = match wanted {
                None => true,
                Some(ResName::Id(wanted)) => id & 0x8000_0000 == 0 && id == *wanted,
                Some(ResName::Name(wanted)) => {
                    if id & 0x8000_0000 == 0 {
                        false
                    } else {
                        directory_name(memory, root + (id & 0x7FFF_FFFF))? == *wanted
                    }
                }
            };
            if matches {
                found = Some(value);
                break;
            }
        }
        let value = if level == 2 {
            // The language Windows finds where none is asked for and the
            // thread has no preference: the neutral one, US English,
            // English, then the first (`resfind::choose`, #2450).
            let languages: Vec<(u16, u32)> =
                (0..named + ids).filter_map(|index| Some((memory.read_u32(directory + 16 + index * 8)? as u16, memory.read_u32(directory + 20 + index * 8)?))).collect();
            let list: Vec<u16> = languages.iter().map(|&(lang, _)| lang).collect();
            crate::win32::resfind::choose(&list, 0, &[0x409, 0x009]).map(|at| languages[at].1).or(found).or(first)?
        } else {
            found?
        };
        if value & 0x8000_0000 != 0 {
            directory = root + (value & 0x7FFF_FFFF);
        } else {
            let data = root + value;
            let rva = memory.read_u32(data)?;
            let size = memory.read_u32(data + 4)?;
            return Some((crate::win32::datafile::address(memory, module, rva)?, size));
        }
    }
    None
}

/// Find a resource in `module`, or in any loaded module when `module` is 0.
pub fn find_resource_any(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    module: u32,
    kind: &ResName,
    name: &ResName,
) -> Option<(u32, u32)> {
    find_resource_found(ctx, memory, module, kind, name).map(|found| (found.va, found.size))
}

/// The resource every loader of USER32 loads (LoadIcon, LoadCursor,
/// LoadImage, LoadBitmap, LoadMenu, LoadAccelerators, the dialog calls,
/// #2483): of `module` in the language FindResource finds for the
/// thread, through its `.mui` satellite (`resfind`; measured,
/// `resuse2483.c`: each of them gives the variant FindResource finds),
/// with the module it is in. One asked of no module or of the program's
/// own that is not there is looked for in the program's other modules
/// (which Windows does not do: OTW's programs have found theirs so);
/// with none, the last error is what the module asked is missing.
pub fn find_resource_found(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, kind: &ResName, name: &ResName) -> Option<crate::win32::resfind::Found> {
    let own = if module != 0 { crate::win32::resfind::find(ctx, memory, module, kind, name, 0) } else { Err(0) };
    if let Ok(found) = own {
        return Some(found);
    }
    // (As FindResource's own, `resenum`: with no module or the program's
    // own. A module that is named has the resource or not.)
    if module == 0 || module == ctx.image_base {
        let candidates: Vec<u32> = std::iter::once(ctx.image_base).chain(ctx.modules.borrow().iter().map(|m| m.image_base)).collect();
        for candidate in candidates {
            if candidate == module {
                continue;
            }
            if let Ok(found) = crate::win32::resfind::find(ctx, memory, candidate, kind, name, 0) {
                return Some(found);
            }
        }
    }
    if let Err(error @ 1..) = own {
        ctx.shared.borrow_mut().last_error = error;
    }
    None
}

/// The image `id` (an RT_ICON or RT_CURSOR, `kind`) a group names: in
/// the module the group is in (a satellite's group names the satellite's
/// images) in the group's language, else as any resource of `module`.
pub fn find_group_member(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, group: &crate::win32::resfind::Found, kind: u32, id: u32) -> Option<(u32, u32)> {
    let (kind, name) = (ResName::Id(kind), ResName::Id(id));
    for asked in [group.lang, 0] {
        if let Ok(found) = crate::win32::resfind::find_own(ctx, memory, group.module, &kind, &name, asked) {
            return Some((found.va, found.size));
        }
    }
    find_resource_any(ctx, memory, module, &kind, &name)
}

/// [`find_resource_found`] of an icon's or a cursor's group (`kind`): a
/// name that is not there, or one in a satellite that is not there, is
/// ERROR_RESOURCE_TYPE_NOT_FOUND to LoadIcon, LoadCursor and LoadImage
/// (measured: `resuse2483.c`).
pub fn find_group(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, kind: u32, name: &ResName) -> Option<crate::win32::resfind::Found> {
    use crate::win32::resfind::{ERROR_MUI_FILE_NOT_FOUND, ERROR_MUI_FILE_NOT_LOADED, ERROR_RESOURCE_NAME_NOT_FOUND, ERROR_RESOURCE_TYPE_NOT_FOUND};
    let found = find_resource_found(ctx, memory, module, &ResName::Id(kind), name);
    let mut shared = ctx.shared.borrow_mut();
    if found.is_none() && module != 0 && matches!(shared.last_error, ERROR_RESOURCE_NAME_NOT_FOUND | ERROR_MUI_FILE_NOT_FOUND | ERROR_MUI_FILE_NOT_LOADED) {
        shared.last_error = ERROR_RESOURCE_TYPE_NOT_FOUND;
    }
    drop(shared);
    found
}

/// Read one ANSI string from a module's RT_STRING table.
pub fn resource_string(
    memory: &mut dyn GuestMemory,
    module: u32,
    id: u32,
) -> Option<Vec<u8>> {
    resource_string_units(memory, module, id).map(|units| crate::win32::unicode::wide_to_ansi(&units))
}

/// A string table entry as the resource holds it, UTF-16 (a property
/// sheet page's PSP_USETITLE id, #732); None when absent or empty.
pub fn resource_string_units(memory: &mut dyn GuestMemory, module: u32, id: u32) -> Option<Vec<u16>> {
    resource_string_entry(memory, module, id).map(|(_, units)| units).filter(|units| !units.is_empty())
}

/// A string table entry: the address of its text in the resource (what
/// LoadStringW with no buffer length gives, #767) and the text, UTF-16;
/// an empty entry of a block that is there is its address and no text.
/// None when the block is absent or cut short.
pub fn resource_string_entry(memory: &mut dyn GuestMemory, module: u32, id: u32) -> Option<(u32, Vec<u16>)> {
    let (va, size) = find_resource(memory, module, &ResName::Id(6), &ResName::Id(id / 16 + 1))?;
    let bytes = memory.read_bytes(va, size.min(0x1_0000) as usize)?;
    let (offset, units) = string_table_entry(&bytes, (id % 16) as usize)?;
    Some((va + offset as u32, units))
}

/// Entry `index` (0-15) of an RT_STRING block: the byte offset of its text
/// and the text. Each entry is its length in UTF-16 units, then that many
/// units, no terminating NUL.
pub fn string_table_entry(bytes: &[u8], index: usize) -> Option<(usize, Vec<u16>)> {
    let mut offset = 0usize;
    for current in 0..=index {
        let units = u16::from_le_bytes([*bytes.get(offset)?, *bytes.get(offset + 1)?]) as usize;
        offset += 2;
        let end = offset.checked_add(units * 2)?;
        if end > bytes.len() {
            return None;
        }
        if current == index {
            return Some((offset, bytes[offset..end].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()));
        }
        offset = end;
    }
    None
}

/// The string table entry LoadString reads: in `instance` (the calling
/// module's for NULL) in the language Windows finds and through its
/// `.mui` satellite (`resfind`, #2450), else the first module with it;
/// or what is missing, LoadString's last error.
pub(super) fn load_string_entry(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, id: u32, caller: u32) -> Result<(u32, Vec<u16>), u32> {
    let module = if instance != 0 {
        instance
    } else {
        ctx.modules
            .borrow()
            .iter()
            .find(|m| caller >= m.image_base && caller < m.image_base.wrapping_add(m.size))
            .map(|m| m.image_base)
            .unwrap_or(ctx.image_base)
    };
    let own = crate::win32::resfind::string(ctx, memory, module, id);
    // (Another module's string only for the program itself, asked for
    // with no module or its own: a module that is named has its own
    // strings or none, `resenum2450.c`, #2450.)
    if own.as_ref().is_ok_and(|(_, units)| !units.is_empty()) || data_file(module) || (instance != 0 && instance != ctx.image_base) {
        return own;
    }
    for candidate in ctx.modules.borrow().iter().map(|m| m.image_base).collect::<Vec<_>>() {
        if let Some(found) = resource_string_entry(memory, candidate, id).filter(|(_, units)| !units.is_empty()) {
            return Ok(found);
        }
    }
    own
}

/// LoadStringW (#767): the entry's UTF-16 whole, cut to the buffer and
/// NUL-terminated, its length in units returned; with a buffer length of
/// 0, a pointer to the read-only text in the resource (not terminated)
/// stored in the buffer and the entry's full length returned.
pub fn load_string_w(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], caller: u32) -> u32 {
    // (The buffer whole and the module as the subsystem knows it: a
    // 64-bit program's buffer may be above 4 GiB, its module's high view
    // too, #2171.)
    let (id, capacity) = (args[1], args[3]);
    let buffer = crate::win32::x64::whole_arg(ctx, args, 2);
    let instance = crate::win32::vmem::images::internal_address(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0));
    if buffer == 0 {
        // (No buffer, whatever the length: `resenum2450.c`, #2450.)
        ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
        return 0;
    }
    let entry = load_string_entry(ctx, memory, instance, id, caller);
    // (A block that is not there: what FindResource says of it.)
    if let Err(error) = &entry {
        ctx.shared.borrow_mut().last_error = *error;
    }
    let entry = entry.ok();
    if capacity == 0 {
        // A pointer to the text: pointer-sized, where the program sees
        // its module.
        let Some((va, units)) = entry else { return 0 };
        let text = crate::win32::vmem::images::public_address(ctx, memory, va);
        let _ = memory.write_ptr_at(buffer, text);
        return units.len() as u32;
    }
    let units = entry.map(|(_, units)| units).unwrap_or_default();
    let copied = units.len().min(capacity as usize - 1);
    crate::win32::unicode::write_wide_at(memory, buffer, &units[..copied], true);
    copied as u32
}

/// Keep where icon or cursor `handle` of resource `name` (the program's
/// name at `name_va` when it is a string, in its own case; else the one
/// looked up) of module `instance` came from, for GetIconInfoEx (#2111,
/// measured: `icon2111.c`): its id or name, its module's whole path, the
/// system's (`instance` 0) `USER32`.
fn remember_origin(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, instance: u32, name: &ResName, name_va: Option<u64>) {
    let module = if instance == 0 { "USER32".encode_utf16().collect() } else { crate::win32::unicode::ansi_to_wide(&crate::win32::kernel32::module_path(ctx, instance)) };
    let (id, name) = match name {
        ResName::Id(id) => (*id as u16, Vec::new()),
        ResName::Name(looked_up) => {
            let given = name_va.filter(|&va| va >= 0x10000).map(|va| crate::win32::read_cstr_at(memory, va)).unwrap_or_else(|| looked_up.as_bytes().to_vec());
            (0, crate::win32::unicode::ansi_to_wide(&given))
        }
    };
    super::icon_planes::remember_icon_origin(ctx, handle, super::icon_planes::IconOrigin { id, module, name });
}

/// Load a bitmap resource as a GDI bitmap handle.
/// `LoadIconA`: a handle whose images come from the module's icon
/// resources, or the system icons for a null instance. A handle is returned
/// even when no image is found, as programs rarely check.
pub fn load_icon(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name_va: u32,
) -> u32 {
    load_icon_at(ctx, memory, instance, u64::from(name_va))
}

/// [`load_icon`] of a name at a whole address: a 64-bit program's may be
/// above 4 GiB with a low half under 0x10000, no ID (#2028).
pub fn load_icon_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, name_va: u64) -> u32 {
    let name = (instance != 0).then(|| res_name_at(memory, name_va));
    let images = match &name {
        // (The system's icons are IDs: none above 4 GiB.)
        None => crate::win32::icon::system_icon(u32::try_from(name_va).unwrap_or(0)),
        Some(name) => icon_resource(ctx, memory, instance, name),
    };
    // A module's icon that is not there: NULL, the last error
    // ERROR_RESOURCE_TYPE_NOT_FOUND (`find_group`; measured,
    // `resuse2483.c`, #2483).
    if images.is_none() && name.is_some() {
        return 0;
    }
    let handle = ctx.shared.borrow_mut().alloc_user_handle();
    if let Some(images) = images {
        ctx.shared.borrow_mut().gui.icons.insert(handle, images);
        // Its planes, at the system's icon size, and its small image's
        // (#2106).
        if let Some(name) = &name {
            crate::win32::icon::remember_resource_planes(ctx, memory, handle, instance, name, 32, true);
        }
        let name = name.unwrap_or(ResName::Id(u32::try_from(name_va).unwrap_or(0)));
        remember_origin(ctx, memory, handle, instance, &name, Some(name_va));
    }
    handle
}

/// An icon handle with the resource's image closest to `size` pixels
/// (both of its images that size), as LoadIconWithScaleDown and
/// LoadImage with a size give: 0 when there is no such icon.
pub fn load_icon_sized(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, name_va: u32, size: i32) -> u32 {
    load_icon_sized_at(ctx, memory, instance, u64::from(name_va), size)
}

/// [`load_icon_sized`] of a name at a whole address (#2028).
pub fn load_icon_sized_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, name_va: u64, size: i32) -> u32 {
    if instance == 0 || size <= 0 {
        return load_icon_at(ctx, memory, instance, name_va);
    }
    let name = res_name_at(memory, name_va);
    let Some(image) = crate::win32::icon::load(ctx, memory, instance, &name, size) else {
        return 0;
    };
    let handle = ctx.shared.borrow_mut().alloc_user_handle();
    ctx.shared.borrow_mut().gui.icons.insert(handle, crate::win32::icon::Icon { large: image.clone(), small: image });
    crate::win32::icon::remember_resource_planes(ctx, memory, handle, instance, &name, size, false);
    remember_origin(ctx, memory, handle, instance, &name, Some(name_va));
    handle
}

/// LoadImage(IMAGE_ICON, LR_LOADFROMFILE): the `.ico` file at `path_va`
/// at `size` pixels (its image Windows draws there), planes and all
/// (icon2106.c); 0 when there is no such file or it is no icon file.
pub(super) fn load_icon_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, path_va: u64, size: i32) -> u32 {
    let path = crate::win32::crt::read_path_at(ctx, memory, path_va);
    let Some(bytes) = crate::win32::crt::host_path_in(ctx, &path).and_then(|p| std::fs::read(p).ok()) else {
        ctx.shared.borrow_mut().last_error = 2; // ERROR_FILE_NOT_FOUND
        return 0;
    };
    let group = crate::win32::icon::file_icon_groups(&bytes).filter(|_| !bytes.starts_with(b"MZ")).and_then(|groups| groups.into_iter().next());
    match group.and_then(|group| crate::win32::icon::group_handle(ctx, &group, size)) {
        Some((handle, _)) => handle,
        None => {
            ctx.shared.borrow_mut().last_error = 13; // ERROR_INVALID_DATA
            0
        }
    }
}

/// The large and small images of the icon resource `name` of a module.
fn icon_resource(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name: &ResName,
) -> Option<crate::win32::icon::Icon> {
    let large = crate::win32::icon::load(ctx, memory, instance, name, 32);
    let small = crate::win32::icon::load(ctx, memory, instance, name, 16);
    large
        .zip(small)
        .map(|(large, small)| crate::win32::icon::Icon { large, small })
}

/// A handle to the icon resource `name` of a module, if it has one.
pub fn load_icon_named(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name: &ResName,
) -> Option<u32> {
    let images = icon_resource(ctx, memory, instance, name)?;
    let handle = ctx.shared.borrow_mut().alloc_user_handle();
    ctx.shared.borrow_mut().gui.icons.insert(handle, images);
    crate::win32::icon::remember_resource_planes(ctx, memory, handle, instance, name, 32, true);
    remember_origin(ctx, memory, handle, instance, name, None);
    Some(handle)
}

pub fn load_bitmap(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name_va: u32,
) -> u32 {
    load_bitmap_at(ctx, memory, instance, u64::from(name_va))
}

/// [`load_bitmap`] of a name at a whole address (#2028).
pub fn load_bitmap_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, name_va: u64) -> u32 {
    let name = res_name_at(memory, name_va);
    load_bitmap_named(ctx, memory, instance, &name)
}

/// A handle to the bitmap resource `name` of a module (0 when it has none).
pub fn load_bitmap_named(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name: &ResName,
) -> u32 {
    if instance == 0 {
        return 0;
    }
    let Some((va, _size)) = find_resource_any(ctx, memory, instance, &ResName::Id(2), name) else {
        return 0;
    };
    let Some(surface) = gdi::surface_from_dib(memory, va, None) else {
        return 0;
    };
    ctx.shared
        .borrow_mut()
        .gdi
        .insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface, dib: None }))
}

/// `LoadImage(IMAGE_BITMAP, LR_LOADFROMFILE)`: the bitmap in the `.bmp`
/// file at `path_va`, scaled to `width` x `height` when they are not 0.
pub fn load_bitmap_file(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    path_va: u64,
    width: i32,
    height: i32,
) -> u32 {
    let path = crate::win32::crt::read_path_at(ctx, memory, path_va);
    let Some(bytes) = crate::win32::crt::host_path_in(ctx, &path).and_then(|p| std::fs::read(p).ok())
    else {
        return 0;
    };
    let Some(mut surface) = gdi::surface_from_bmp_file(&bytes) else {
        return 0;
    };
    if width > 0 || height > 0 {
        let w = if width > 0 { width } else { surface.width };
        let h = if height > 0 { height } else { surface.height };
        // (The program's cx and cy: a picture larger than a surface may
        // be is NULL, as Windows fails it, #350.)
        if !crate::win32::gfx::surface_fits(w, h) {
            ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
            return 0;
        }
        surface = gdi::scaled_surface(&surface, w, h);
    }
    ctx.shared
        .borrow_mut()
        .gdi
        .insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface, dib: None }))
}

/// The images of the cursors and icons the program made, by handle.
#[derive(Default)]
pub(super) struct CursorImages(pub(super) std::collections::HashMap<u32, std::sync::Arc<crate::win32::cursor::PointerImage>>);

/// The image of cursor `handle` the program made, if it has one.
pub fn cursor_image(ctx: &ApiContext, handle: u32) -> Option<std::sync::Arc<crate::win32::cursor::PointerImage>> {
    ctx.shared.borrow_mut().ext.get_mut::<CursorImages>().0.get(&handle).cloned()
}

/// Keep `image` as the program's cursor `handle`'s: SetCursor (and a
/// class cursor over its window) shows it (#709).
pub fn remember_cursor_image(ctx: &ApiContext, handle: u32, image: crate::win32::cursor::PointerImage) {
    ctx.shared.borrow_mut().ext.get_mut::<CursorImages>().0.insert(handle, std::sync::Arc::new(image));
}

/// A new cursor handle with `image` (None: an image OTW could not read,
/// shown as the arrow).
pub(super) fn new_cursor(ctx: &ApiContext, image: Option<crate::win32::cursor::PointerImage>) -> u32 {
    let handle = ctx.shared.borrow_mut().alloc_user_handle();
    if let Some(image) = image {
        remember_cursor_image(ctx, handle, image);
    }
    handle
}

/// The image of cursor resource `name` of module `instance` (#709):
/// its `RT_GROUP_CURSOR`'s image for a 32-pixel cursor, an `RT_CURSOR`
/// of its hot spot (two WORDs) and a DIB. A new cursor handle of it, its
/// planes kept for DrawIconEx and GetIconInfo (#2106).
pub(super) fn cursor_resource(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, name: &ResName) -> Option<u32> {
    // (The group in the language found for the thread, a satellite's
    // too; its image where the group is, #2483.)
    let found = find_group(ctx, memory, instance, 12, name)?;
    let group = memory.read_bytes(found.va, found.size.min(4096) as usize)?;
    let id = crate::win32::cursor::pick_cursor(&group, 32)?;
    let (va, size) = find_group_member(ctx, memory, instance, &found, 1, id)?;
    let data = memory.read_bytes(va, size.min(0x40_0000) as usize)?;
    let hot = (u16::from_le_bytes([*data.first()?, *data.get(1)?]) as i32, u16::from_le_bytes([*data.get(2)?, *data.get(3)?]) as i32);
    let image = crate::win32::cursor::PointerImage::from_cursor_dib(data.get(4..)?, hot)?;
    let handle = new_cursor(ctx, Some(image));
    super::icon_planes::remember_loaded_planes(ctx, handle, &data[4..], 0, Some(hot), None);
    remember_origin(ctx, memory, handle, instance, name, None);
    Some(handle)
}

/// LoadCursorFromFile, LoadImage(IMAGE_CURSOR, LR_LOADFROMFILE): a
/// `.cur` or `.ani` file's cursor (an animated one's first frame); 0 when
/// there is no such file or it is not a cursor (#709). Its planes and hot
/// spot kept for GetIconInfo and DrawIconEx, `size` (0: its own) scaled
/// to, the hot spot with it (#2111, measured: `icon2111.c`, 3, 5 of 32
/// at 16 is 2, 3).
pub(super) fn load_cursor_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, path_va: u64, (cx, cy): (i32, i32)) -> u32 {
    let path = crate::win32::read_cstr_at(memory, path_va);
    let bytes = crate::win32::crt::host_path_in(ctx, &path).and_then(|p| std::fs::read(p).ok());
    let Some(bytes) = bytes else {
        ctx.shared.borrow_mut().last_error = 2; // ERROR_FILE_NOT_FOUND
        return 0;
    };
    match crate::win32::cursor::PointerImage::from_cursor_file(&bytes) {
        Some(image) => {
            let handle = new_cursor(ctx, Some(image));
            if let Some(mut planes) = crate::win32::cursor::cursor_file_image(&bytes).and_then(|(dib, hot)| super::icon_planes::IconPlanes::of_dib(dib).map(|planes| super::icon_planes::IconPlanes { hot: Some(hot), ..planes })) {
                if cx > 0 || cy > 0 {
                    let side = |given: i32, own: i32| if given > 0 { given } else { own };
                    planes = planes.scaled(side(cx, planes.width), side(cy, planes.height));
                }
                super::icon_planes::remember_icon_planes(ctx, handle, planes);
            }
            handle
        }
        None => {
            ctx.shared.borrow_mut().last_error = 13; // ERROR_INVALID_DATA
            0
        }
    }
}

/// The image an ICONINFO at `info` makes (CreateIconIndirect): its
/// colour bitmap (with alpha, or the mask's see-through pixels) or, for a
/// monochrome one, its mask; a cursor's hot spot, an icon's centre. With
/// it the bitmaps' planes DrawIconEx draws (#2081).
pub(super) fn icon_indirect_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u64) -> Option<(crate::win32::cursor::PointerImage, Option<super::icon_planes::IconPlanes>)> {
    // ICONINFO { BOOL fIcon; DWORD xHotspot, yHotspot; HBITMAP hbmMask, hbmColor }.
    let x64 = memory.ptr_size() == 8;
    let icon = memory.read_u32_at(info)? != 0;
    let hot = (memory.read_u32_at(info + 4)? as i32, memory.read_u32_at(info + 8)? as i32);
    let (mask_at, colour_at) = if x64 { (16, 24) } else { (12, 16) };
    let mask = memory.read_ptr_at(info + mask_at).unwrap_or(0) as u32;
    let colour = memory.read_ptr_at(info + colour_at).unwrap_or(0) as u32;
    let mask = crate::win32::gdi::bitmap_argb(ctx, memory, mask)?;
    let colour = if colour != 0 { crate::win32::gdi::bitmap_argb(ctx, memory, colour) } else { None };
    // A 32-bit colour bitmap whose alpha bytes are all 0 is drawn by its
    // mask, as one of another depth; with any alpha set, by its alpha and
    // not the mask (measured, icon2070.c: Total Commander's button bar
    // icons, a display-format bitmap filled from a 24-bit DIB, #2070).
    let mut image = crate::win32::cursor::PointerImage::from_icon(
        (mask.width, mask.height, &mask.pixels),
        colour.as_ref().map(|c| (c.width, c.height, c.pixels.as_slice(), c.alpha && c.bits_per_pixel == 32 && c.pixels.iter().any(|p| p >> 24 != 0))),
        hot,
    )?;
    if icon {
        image.hot = (image.width / 2, image.height / 2);
    }
    let planes = super::icon_planes::IconPlanes::of_bitmaps(&mask, colour.as_ref()).map(|planes| super::icon_planes::IconPlanes { hot: (!icon).then_some(hot), ..planes });
    Some((image, planes))
}

/// For tests: a module at `base` (a PE image's headers) whose resources
/// hold one resource, of type `kind` and id `name`, with `data` at RVA
/// 0x2000 (`find_resource` gives `base + 0x2000`).
#[cfg(any(test, feature = "testing"))]
pub fn resource_module(memory: &mut dyn GuestMemory, base: u32, kind: u32, name: u32, data: &[u8]) {
    let _ = memory.write_u32(base + 0x3c, 0x80);
    let _ = memory.write_bytes(base + 0x80, b"PE\0\0");
    let optional = base + 0x98;
    let _ = memory.write_bytes(optional, &0x10bu16.to_le_bytes());
    let _ = memory.write_u32(optional + 92, 16);
    let _ = memory.write_u32(optional + 96 + 16, 0x1000);
    let root = base + 0x1000;
    // Three levels (type, name, language), one entry each.
    for (at, id, value) in [(0, kind, 0x8000_0018), (0x18, name, 0x8000_0030), (0x30, 0x409, 0x48)] {
        let _ = memory.write_bytes(root + at + 12, &[0, 0, 1, 0]);
        let _ = memory.write_u32(root + at + 16, id);
        let _ = memory.write_u32(root + at + 20, value);
    }
    let _ = memory.write_u32(root + 0x48, 0x2000);
    let _ = memory.write_u32(root + 0x4c, data.len() as u32);
    let _ = memory.write_bytes(base + 0x2000, data);
}
