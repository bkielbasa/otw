//! Multi-module PE loader.
//!
//! A genuine MFC application imports thousands of ordinal-only exports from
//! MFC30.DLL. Reimplementing that framework in Rust is not practical, so the
//! loader maps the real Win95 DLLs into guest memory at their preferred bases
//! and resolves ordinal imports to the genuine code. Only imports that still
//! point outside the loaded module set receive an IAT thunk handled by the
//! Rust Win32 layers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::HashMap, fmt};

use super::{
    iat::{Iat, IatEntry, THUNK_BASE, THUNK_STRIDE},
    image_memory::ImageMemory,
    pe::{ImportName, PeError, PeImage},
    syscall::ImportPolicy,
};

/// One PE image and its mapped guest memory, indexed from `image_base`.
#[derive(Clone, Debug)]
pub struct MappedModule {
    pub name: String,
    pub image: PeImage,
    pub memory: ImageMemory,
}

impl MappedModule {
    fn lower_name(&self) -> String {
        self.name.to_ascii_lowercase()
    }
}

#[derive(Debug)]
pub enum LoadError {
    Pe(String, PeError),
    OverlappingImages(String, String),
    SectionOutsideImage(String, String),
    MissingSection(String, u32),
    UnknownDll(String),
    MissingExport(String, String),
    BadForwarder(String),
    /// An image whose SizeOfImage is more than OTW can lay it out in
    /// (#348): Windows fails to map it, the program does not start.
    TooLarge(String, u32),
    /// No memory to lay a part of an image out in, or its file could not
    /// be read there (#2853).
    NoMemory(String),
    /// A program that can only run where it was linked, and cannot have
    /// that place (#2652).
    ConflictingAddresses(String, u64, u32),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pe(name, error) => write!(f, "could not parse {name}: {error}"),
            Self::OverlappingImages(a, b) => {
                write!(f, "guest image bases overlap for {a} and {b}")
            }
            Self::SectionOutsideImage(module, section) => {
                write!(f, "section {section} does not fit in {module}")
            }
            Self::MissingSection(module, rva) => {
                write!(f, "RVA {rva:#010x} is not mapped in {module}")
            }
            Self::UnknownDll(dll) => write!(f, "no loaded module provides {dll}"),
            Self::MissingExport(dll, name) => write!(f, "{dll} has no export {name}"),
            Self::BadForwarder(text) => write!(f, "malformed export forwarder {text:?}"),
            Self::TooLarge(module, size) => write!(f, "{module} is {size:#x} bytes in memory, more than there is room for"),
            Self::NoMemory(module) => write!(f, "{module}'s image could not be read from its file, or there is no room for it"),
            Self::ConflictingAddresses(module, base, size) => {
                write!(f, "{module} has no relocations and cannot be mapped at {base:#x} ({size:#x} bytes), where it was linked (STATUS_CONFLICTING_ADDRESSES)")
            }
        }
    }
}

impl std::error::Error for LoadError {}

/// Result of mapping a module set and resolving every import.
#[derive(Clone, Debug)]
pub struct LoadResult {
    /// Module zero is the executable that starts execution.
    pub modules: Vec<MappedModule>,
    pub iat: Iat,
}

/// A named PE image to map. Names are matched case-insensitively against
/// import descriptor names.
pub fn load(
    inputs: Vec<(String, PeImage)>,
    policy: &dyn ImportPolicy,
) -> Result<LoadResult, LoadError> {
    let mut inputs = inputs;
    if let Some((name, image)) = inputs.first().filter(|(_, image)| crate::link_base::conflicts(image)) {
        return Err(LoadError::ConflictingAddresses(name.clone(), image.preferred_base, image.size_of_image));
    }
    // 64-bit DLLs linked above 4 GiB were all given the same low base when
    // parsed: lay them out one after another instead, x64 ones with code
    // from the DLLs' window on (`dll_base`, #2739), clear of the others.
    let goes_up = |index: usize, image: &PeImage| index != 0 && crate::dll_base::wanted(image);
    let range = |image: &PeImage| (u64::from(image.image_base), u64::from(image.image_base) + u64::from(image.size_of_image));
    let mut taken: Vec<(u64, u64)> = inputs.iter().enumerate().filter(|(index, (_, image))| !goes_up(*index, image)).map(|(_, (_, image))| range(image)).collect();
    let mut next_base = 0x1000_0000u32;
    let mut wanted = Vec::with_capacity(inputs.len());
    for (index, (_, image)) in inputs.iter_mut().enumerate() {
        if goes_up(index, image) {
            if let Some(base) = crate::dll_base::place(image.size_of_image, &taken) {
                image.image_base = base;
                taken.push(range(image));
                wanted.push(Placement { base, size: image.size_of_image, movable: false });
                continue;
            }
        }
        let relaid = image.is64 && image.preferred_base > u32::MAX as u64 && image.image_base != 0x0040_0000 && image.high_base().is_none();
        if relaid {
            image.image_base = next_base;
            next_base = next_base + ((image.size_of_image + 0xFFFF) & !0xFFFF);
        }
        // The program stays where it is; a DLL with base relocations (or
        // one already moved) can go elsewhere when its base is taken.
        let movable = index != 0 && (relaid || image.relocations.is_some());
        wanted.push(Placement { base: image.image_base, size: image.size_of_image, movable });
    }
    let bases = place(&wanted, crate::layout::SENTINEL_BASE).map_err(|(first, second)| {
        let describe = |index: usize| {
            let (name, image) = &inputs[index];
            format!("{name} ({:#x}, {:#x} bytes)", image.image_base, image.size_of_image)
        };
        LoadError::OverlappingImages(describe(first), describe(second))
    })?;

    let mut modules = Vec::with_capacity(inputs.len());
    for ((name, mut image), base) in inputs.into_iter().zip(bases) {
        image.image_base = base;
        let memory = ImageMemory::of(&name, &image)?;
        modules.push(MappedModule {
            name,
            image,
            memory,
        });
    }

    let by_name: HashMap<String, usize> = modules
        .iter()
        .enumerate()
        .map(|(index, module)| (module.lower_name(), index))
        .collect();

    let mut entries = Vec::new();
    let mut next_thunk = THUNK_BASE;
    for importer in 0..modules.len() {
        let imports = modules[importer].image.imports.clone();
        for dll in imports {
            let target = by_name.get(&dll.dll.to_ascii_lowercase()).copied();
            for (index, name) in dll.names.iter().enumerate() {
                let slot_size = if modules[importer].image.is64 { 8 } else { 4 };
                let slot_va = modules[importer]
                    .image
                    .image_base
                    .wrapping_add(dll.first_thunk_rva)
                    .wrapping_add(index as u32 * slot_size);

                let resolved = if policy.prefers_subsystem(&dll.dll, name) {
                    None
                } else {
                    target.and_then(|target| resolve_export(&modules, target, name, 0))
                };
                let value = match resolved {
                    Some(va) => va,
                    None => {
                        let thunk_va = next_thunk;
                        next_thunk = next_thunk.wrapping_add(THUNK_STRIDE);
                        entries.push(IatEntry {
                            dll: dll.dll.clone(),
                            name: name.clone(),
                            slot_va,
                            thunk_va,
                        });
                        thunk_va
                    }
                };
                write_slot(&mut modules, importer, slot_va, value)?;
            }
        }
    }

    Ok(LoadResult {
        modules,
        iat: Iat::from_entries(entries),
    })
}

/// Where an image wants to go when a process starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub base: u32,
    pub size: u32,
    /// It can be moved (and relocated) when its base is taken.
    pub movable: bool,
}

/// Where a DLL with no room at its base or above it is put from (`layout`).
const LOWEST_DLL: u32 = 0x1000_0000;

/// The room kept for the import thunks when a process's DLLs are placed,
/// before their number is known: 131,072 of them. A process has one for
/// each import and each function of OTW's own system DLLs.
const THUNK_ROOM: u32 = 0x40_0000;
const _: () = assert!(THUNK_ROOM / THUNK_STRIDE == 131_072);

/// The bases the images of a starting process get, in their order: each
/// at the base it asks for, except a movable image whose range is taken
/// by another, which goes to the first free 64 KiB-aligned place above
/// that base (below `limit`), as Windows rebases a DLL whose preferred
/// base is in use, and with no room there to the first from
/// [`LOWEST_DLL`]. Images that cannot move are placed first, so a movable
/// one never takes their place, nor that of the sentinel and the import
/// thunks (from `limit` on). Err names two images (by index) that cannot
/// both have their place.
///
/// 32-bit DLLs are linked at 0x1000_0000 unless told otherwise: Firefox's
/// mozglue.dll, msvcp140.dll and vcruntime140.dll all are (#146). GNU ld
/// works a base out of the DLL's name, 0x6130_0000 to 0x712C_0000 in both
/// widths: two of LMMS's overlap above the thunks (#2895).
pub fn place(images: &[Placement], limit: u32) -> Result<Vec<u32>, (usize, usize)> {
    let end = |base: u32, size: u32| base as u64 + size as u64;
    // (start, end, index) of the images placed so far.
    let mut placed: Vec<(u64, u64, usize)> = Vec::with_capacity(images.len());
    let mut bases = vec![0u32; images.len()];
    let clash = |placed: &[(u64, u64, usize)], start: u64, stop: u64| placed.iter().filter(|&&(s, e, _)| start < e && s < stop).max_by_key(|&&(_, e, _)| e).copied();
    for (index, image) in images.iter().enumerate().filter(|(_, image)| !image.movable) {
        let (start, stop) = (image.base as u64, end(image.base, image.size));
        if let Some((_, _, other)) = clash(&placed, start, stop) {
            return Err((other.min(index), other.max(index)));
        }
        placed.push((start, stop, index));
        bases[index] = image.base;
    }
    let own = (u64::from(limit), u64::from(THUNK_BASE + THUNK_ROOM));
    for (index, image) in images.iter().enumerate().filter(|(_, image)| image.movable) {
        let (mut start, size) = (u64::from(image.base), u64::from(image.size));
        let other = clash(&placed, start, start + size);
        if other.is_some() || (start < own.1 && own.0 < start + size) {
            let taken: Vec<(u64, u64)> = placed.iter().map(|&(s, e, _)| (s, e)).collect();
            let free = |from: u64| crate::memory::first_free(&taken, from, size, limit.into());
            let Some(place) = free(start).or_else(|| free(LOWEST_DLL.into())) else {
                let other = other.map_or(0, |(_, _, other)| other);
                return Err((other.min(index), other.max(index)));
            };
            start = place;
        }
        placed.push((start, start + size, index));
        bases[index] = start as u32;
    }
    Ok(bases)
}

/// What a DLL loaded with the program is called at for
/// DLL_PROCESS_ATTACH, in order: its TLS callbacks
/// (IMAGE_TLS_DIRECTORY.AddressOfCallBacks, up to the NULL that ends the
/// list), then its entry point, as LoadLibrary's DLLs are (`module.rs`).
/// Each gets the same arguments as the DllMain (the module, 1, the
/// first thread's CONTEXT of [`attach_context`]). GLib checks that its
/// TLS callback ran and stops when it did not (#2003, GIMP 3: "TLS
/// callback not invoked").
pub fn attach_calls(module: &MappedModule) -> Vec<u64> {
    let image = &module.image;
    let mut calls = tls_callbacks(module).unwrap_or_default();
    if image.entry_rva != 0 {
        calls.push(image.high_base().unwrap_or(u64::from(image.image_base)) + u64::from(image.entry_rva));
    }
    calls
}

/// The TLS callbacks of a DLL loaded with the program; None: it has no
/// thread-local storage (no TLS directory).
pub fn tls_callbacks(module: &MappedModule) -> Option<Vec<u64>> {
    let memory = &module.memory;
    let image = &module.image;
    let base = image.high_base().unwrap_or(u64::from(image.image_base));
    let width = if image.is64 { 8 } else { 4 };
    // (A page that cannot be had: `Image::load` has asked for them all.)
    let read = |at: u64, size: usize| usize::try_from(at).ok().and_then(|at| memory.number(at, size)).unwrap_or(0);
    let mut calls = Vec::new();
    let pe = read(0x3C, 4);
    let directory = pe + 24 + if image.is64 { 112 } else { 96 } + 9 * 8;
    let rva = read(directory, 4);
    if rva == 0 {
        return None;
    }
    let list = read(rva + 3 * width as u64, width);
    if list > base {
        for slot in 0..64u64 {
            let callback = read(list - base + slot * width as u64, width);
            if callback == 0 {
                break;
            }
            calls.push(callback);
        }
    }
    Some(calls)
}

/// The order the DLLs of a process (modules after the first, the
/// program) initialise in, as Windows runs their DllMains: a DLL after
/// the DLLs it imports (MSVCP140 after VCRUNTIME140, whose C++ runtime it
/// uses). DLLs nothing imports come last, in their order.
pub fn init_order(modules: &[MappedModule]) -> Vec<usize> {
    let index_of = |dll: &str| modules.iter().position(|module| module.name.eq_ignore_ascii_case(dll));
    let mut order = Vec::new();
    let mut state = vec![0u8; modules.len()]; // 0 new, 1 visiting, 2 done
    // Depth first, without recursion (dependency chains can be long).
    fn visit(start: usize, modules: &[MappedModule], index_of: &dyn Fn(&str) -> Option<usize>, state: &mut [u8], order: &mut Vec<usize>) {
        let mut stack = vec![(start, 0usize)];
        state[start] = 1;
        while let Some(&mut (module, ref mut next)) = stack.last_mut() {
            let imports = &modules[module].image.imports;
            if let Some(import) = imports.get(*next) {
                *next += 1;
                if let Some(target) = index_of(&import.dll) {
                    // A cycle is broken where it closes, as Windows does.
                    if state[target] == 0 {
                        state[target] = 1;
                        stack.push((target, 0));
                    }
                }
            } else {
                state[module] = 2;
                order.push(module);
                stack.pop();
            }
        }
    }
    for start in 0..modules.len() {
        if state[start] == 0 {
            visit(start, modules, &index_of, &mut state, &mut order);
        }
    }
    order.retain(|&index| index != 0);
    order
}

/// A DLL loaded with the program, as its process attaches it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attach {
    pub name: String,
    pub base: u32,
    /// [`attach_calls`]' addresses.
    pub calls: Vec<u64>,
    /// The last of them is its entry point (a DllMain).
    pub dll_main: bool,
}

/// The DLLs of a process in their [`init_order`], with what each is called
/// at: all the images are still asked for once the program is mapped, so
/// they need not be kept while it runs ([`crate::image::Image::let_go`]).
pub fn attaches(modules: &[MappedModule]) -> Vec<Attach> {
    let attach = |module: &MappedModule| Attach {
        name: module.name.clone(),
        base: module.image.image_base,
        calls: attach_calls(module),
        dll_main: module.image.entry_rva != 0,
    };
    init_order(modules).into_iter().map(|index| attach(&modules[index])).collect()
}

/// Room at the top of the first thread's stack for [`attach_context`]
/// (an x64 CONTEXT, 0x4D0 bytes, rounded up): the DllMains' frames go
/// below it.
pub const ATTACH_CONTEXT_SPACE: u64 = 0x500;

/// What the third argument of DllMain(DLL_PROCESS_ATTACH) points at for a
/// DLL loaded with the program (#1999): Windows passes NULL only to a DLL
/// LoadLibrary loads, and to the others a CONTEXT of the first thread in
/// its stack, with the program's entry point in the first-argument
/// register (Eax / Rcx) and ContextFlags 0x10017 (x86, Server 2025;
/// 0x1003F on 2022) or 0x10001B (x64), measured by `apc1999.c`. The MSYS2
/// (Cygwin) runtime tells a program it was linked with from one it was
/// loaded into by that argument. Its instruction pointer (Windows'
/// RtlUserThreadStart) is left 0: OTW has no such routine.
pub fn attach_context(x64: bool, entry: u64) -> Vec<u8> {
    let (size, flags_at, flags, entry_at) = if x64 { (0x4D0, 0x30, 0x0010_001Bu32, 0x80) } else { (0x2CC, 0, 0x0001_0017, 0xB0) };
    let mut context = vec![0u8; size];
    context[flags_at..flags_at + 4].copy_from_slice(&flags.to_le_bytes());
    if x64 {
        context[entry_at..entry_at + 8].copy_from_slice(&entry.to_le_bytes());
    } else {
        context[entry_at..entry_at + 4].copy_from_slice(&(entry as u32).to_le_bytes());
    }
    context
}

#[cfg(test)]
#[path = "loader_attach_tests.rs"]
mod attach_tests;

#[cfg(test)]
#[path = "loader_tls_attach_tests.rs"]
mod tls_attach_tests;

#[cfg(test)]
#[path = "forwarder_tests.rs"]
mod forwarder_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::pe::testing::pe;

    fn module(name: &str, imports: &[&str]) -> MappedModule {
        let imports: Vec<(&str, &[&str])> = imports.iter().map(|dll| (*dll, &["f"][..])).collect();
        MappedModule { name: name.into(), image: PeImage::parse(pe(true, true, &imports, &["f"])).unwrap(), memory: ImageMemory::default() }
    }

    #[test]
    fn dlls_initialise_after_the_dlls_they_import() {
        // As the loader lists them: by name.
        let modules = [
            module("NotepadNext.exe", &["Qt6Core.dll", "MSVCP140.dll", "KERNEL32.dll"]),
            module("MSVCP140.dll", &["VCRUNTIME140.dll", "api-ms-win-crt-runtime-l1-1-0.dll"]),
            module("plugin.dll", &["Qt6Core.dll"]),
            module("Qt6Core.dll", &["MSVCP140.dll", "VCRUNTIME140.dll"]),
            module("VCRUNTIME140.dll", &["KERNEL32.dll"]),
        ];
        let order: Vec<&str> = init_order(&modules).into_iter().map(|index| modules[index].name.as_str()).collect();
        // What nothing imports (a DLL given on the command line) comes last.
        assert_eq!(order, ["VCRUNTIME140.dll", "MSVCP140.dll", "Qt6Core.dll", "plugin.dll"]);
    }

    fn at(base: u32, size: u32, movable: bool) -> Placement {
        Placement { base, size, movable }
    }

    #[test]
    fn a_dll_whose_base_is_taken_goes_to_the_next_free_place_above_it() {
        // 32-bit Firefox: the program, then mozglue.dll, msvcp140.dll and
        // vcruntime140.dll, all linked at 0x1000_0000 (#146).
        let images = [at(0x40_0000, 0xFA000, false), at(0x1000_0000, 0xAB000, true), at(0x1000_0000, 0x96000, true), at(0x1000_0000, 0x1D000, true)];
        assert_eq!(place(&images, 0x6FFF_0000), Ok(vec![0x40_0000, 0x1000_0000, 0x100B_0000, 0x1015_0000]));
    }

    #[test]
    fn images_that_cannot_move_keep_their_bases_and_the_others_go_around_them() {
        // A DLL without relocations listed after one that has them: the
        // movable one makes way, wherever it is listed.
        let images = [at(0x40_0000, 0x1000, false), at(0x1000_0000, 0x2_0000, true), at(0x1001_0000, 0x1000, false), at(0x1000_0000, 0x1000, true)];
        assert_eq!(place(&images, 0x6FFF_0000), Ok(vec![0x40_0000, 0x1002_0000, 0x1001_0000, 0x1000_0000]));
    }

    #[test]
    fn images_that_cannot_move_and_overlap_do_not_load() {
        let images = [at(0x40_0000, 0x1000, false), at(0x1000_0000, 0x2_0000, false), at(0x1001_0000, 0x1000, false)];
        assert_eq!(place(&images, 0x6FFF_0000), Err((1, 2)));
        // Nor does the program move for a DLL.
        assert_eq!(place(&[at(0x1000_0000, 0x1000, false), at(0x1000_0000, 0x1000, false)], 0x6FFF_0000), Err((0, 1)));
    }

    #[test]
    fn a_dll_with_no_room_left_below_the_limit_does_not_load() {
        let images = [at(0x40_0000, 0x1000, false), at(0x1000_0000, 0x5FF0_0000, true), at(0x6FE0_0000, 0x10_0000, true)];
        assert_eq!(place(&images, 0x6FFF_0000), Err((1, 2)));
        // Where it is linked it stays, limit or not.
        assert_eq!(place(&[at(0x40_0000, 0x1000, false), at(0x7700_0000, 0x1000, true)], 0x6FFF_0000), Ok(vec![0x40_0000, 0x7700_0000]));
    }

    #[test]
    fn a_dll_with_no_room_above_its_base_goes_below_it() {
        let images = [at(0x40_0000, 0x1000, false), at(0x6FF0_0000, 0x1_0000, true), at(0x6FF0_0000, 0x10_0000, true)];
        assert_eq!(place(&images, 0x6FFF_0000), Ok(vec![0x40_0000, 0x6FF0_0000, 0x1000_0000]));
        // LMMS's libogg-0.dll and libsndfile-1.dll, linked by GNU ld above
        // the import thunks (#2895); a third one after what is there.
        let images = [at(0x40_0000, 0x42_A000, false), at(0x7068_0000, 0x2_E000, true), at(0x7044_0000, 0x2A_5000, true), at(0x7068_0000, 0x1000, true)];
        assert_eq!(place(&images, 0x6FFF_0000), Ok(vec![0x40_0000, 0x7068_0000, 0x1000_0000, 0x102B_0000]));
    }

    #[test]
    fn a_dll_linked_on_the_import_thunks_goes_elsewhere() {
        for base in [0x6FFC_0000, 0x7000_0000, 0x703C_0000] {
            let images = [at(0x40_0000, 0x1000, false), at(base, 0x5_0000, true)];
            assert_eq!(place(&images, 0x6FFF_0000), Ok(vec![0x40_0000, 0x1000_0000]), "{base:#x}");
        }
        // Right below and right behind them it stays.
        let images = [at(0x40_0000, 0x1000, false), at(0x6FFA_0000, 0x5_0000, true), at(0x7040_0000, 0x5_0000, true)];
        assert_eq!(place(&images, 0x6FFF_0000), Ok(vec![0x40_0000, 0x6FFA_0000, 0x7040_0000]));
    }

    #[test]
    fn dlls_that_import_each_other_initialise_once() {
        let modules = [module("app.exe", &["a.dll"]), module("a.dll", &["b.dll"]), module("b.dll", &["a.dll"])];
        assert_eq!(init_order(&modules), [2, 1]);
    }
}

/// Lay out a PE image's headers and sections as they appear in memory.
pub fn map_image(name: &str, image: &PeImage) -> Result<Vec<u8>, LoadError> {
    if image.parts.is_some() {
        return crate::image_file::lay_out(name, image);
    }
    let size = image.size_of_image as usize;
    if size < image.size_of_headers as usize {
        return Err(LoadError::SectionOutsideImage(
            name.to_owned(),
            "headers".to_owned(),
        ));
    }
    // SizeOfImage is the file's: a garbage one fails the load, not the
    // kernel's heap (#348).
    let mut memory = super::sized::zeroed(size).ok_or_else(|| LoadError::TooLarge(name.to_owned(), image.size_of_image))?;
    let header_bytes = (image.size_of_headers as usize).min(image.bytes.len());
    memory[..header_bytes].copy_from_slice(&image.bytes[..header_bytes]);
    for section in &image.sections {
        let available = image
            .bytes
            .len()
            .saturating_sub(section.raw_offset as usize)
            .min(section.raw_size as usize);
        if available == 0 {
            continue;
        }
        let start = section.virtual_address as usize;
        let end = start + available;
        if end > memory.len() {
            return Err(LoadError::SectionOutsideImage(
                name.to_owned(),
                section.name_string(),
            ));
        }
        let raw = section.raw_offset as usize;
        memory[start..end].copy_from_slice(&image.bytes[raw..raw + available]);
    }
    // A 32-bit DLL moved because its base was taken (`place`).
    if !image.is64 && image.preferred_base != image.image_base as u64 {
        let delta = image.image_base.wrapping_sub(image.preferred_base as u32);
        relocate(&mut memory, image.relocations, delta);
        let pe = u32::from_le_bytes([memory[0x3C], memory[0x3D], memory[0x3E], memory[0x3F]]) as usize;
        if let Some(field) = memory.get_mut(pe + 24 + 28..pe + 24 + 32) {
            field.copy_from_slice(&image.image_base.to_le_bytes());
        }
    }
    // (An image mapped at its preferred base above 4 GiB keeps it.)
    if image.is64 && image.preferred_base != image.image_base as u64 && image.high_base().is_none() {
        let delta = (image.image_base as u64).wrapping_sub(image.preferred_base);
        relocate64(&mut memory, image.relocations, delta);
        // The header records the base the image now has.
        let pe = u32::from_le_bytes([memory[0x3C], memory[0x3D], memory[0x3E], memory[0x3F]]) as usize;
        if let Some(field) = memory.get_mut(pe + 24 + 24..pe + 24 + 32) {
            field.copy_from_slice(&(image.image_base as u64).to_le_bytes());
        }
    }
    Ok(memory)
}

/// Apply a 64-bit image's base relocations (DIR64 and HIGHLOW fixups) for
/// a move by `delta`.
pub fn relocate64(memory: &mut [u8], relocations: Option<(u32, u32)>, delta: u64) {
    let Some((rva, size)) = relocations else {
        return;
    };
    let read = |memory: &[u8], at: usize| memory.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut block = rva as usize;
    let end = (rva as usize + size as usize).min(memory.len());
    while block + 8 <= end {
        let (Some(page), Some(length)) = (read(memory, block), read(memory, block + 4)) else {
            break;
        };
        if length < 8 {
            break;
        }
        for entry in (block + 8..block + length as usize).step_by(2) {
            let Some(bytes) = memory.get(entry..entry + 2) else {
                break;
            };
            let value = u16::from_le_bytes([bytes[0], bytes[1]]);
            let at = page as usize + (value & 0xFFF) as usize;
            match value >> 12 {
                10 => {
                    if let Some(slot) = memory.get_mut(at..at + 8) {
                        let old = u64::from_le_bytes(slot.try_into().expect("8 bytes"));
                        slot.copy_from_slice(&old.wrapping_add(delta).to_le_bytes());
                    }
                }
                3 => {
                    if let Some(old) = read(memory, at) {
                        memory[at..at + 4].copy_from_slice(&old.wrapping_add(delta as u32).to_le_bytes());
                    }
                }
                _ => {}
            }
        }
        block += length as usize;
    }
}

fn write_slot(
    modules: &mut [MappedModule],
    importer: usize,
    slot_va: u32,
    value: u32,
) -> Result<(), LoadError> {
    let name = modules[importer].name.clone();
    let offset = slot_va
        .checked_sub(modules[importer].image.image_base)
        .ok_or_else(|| LoadError::MissingSection(name.clone(), slot_va))? as usize;
    // A 64-bit image's slots are 8 bytes; addresses stay below 4 GiB.
    let width = if modules[importer].image.is64 { 8 } else { 4 };
    let memory = &mut modules[importer].memory;
    if offset + width > memory.len() {
        return Err(LoadError::MissingSection(name, slot_va));
    }
    memory.write(offset, &(value as u64).to_le_bytes()[..width]).ok_or(LoadError::NoMemory(name))
}

/// The DLL's file name and the export a forwarder's text names: split at
/// the last dot, `.dll` added unless the DLL's part ends so already. The
/// openblas builds of conda (FreeCAD's `libcblas.dll`) write
/// `openblas.dll.cblas_sdot`.
pub fn forward_target(forwarder: &str) -> Option<(String, ImportName)> {
    let (dll, symbol) = forwarder.rsplit_once('.')?;
    if dll.is_empty() || symbol.is_empty() {
        return None;
    }
    let extended = dll.len() > 4 && dll.as_bytes()[dll.len() - 4..].eq_ignore_ascii_case(b".dll");
    let file = if extended { dll.to_owned() } else { format!("{dll}.dll") };
    let symbol = match symbol.strip_prefix('#') {
        Some(ordinal) => ImportName::Ordinal(ordinal.parse().ok()?),
        None => ImportName::ByName(symbol.to_owned()),
    };
    Some((file, symbol))
}

fn resolve_export(
    modules: &[MappedModule],
    index: usize,
    name: &ImportName,
    depth: usize,
) -> Option<u32> {
    if depth > 8 {
        return None;
    }
    let directory = modules[index].image.export_directory.as_ref()?;
    let (rva, table_index) = match name {
        ImportName::ByName(name) => (directory.rva_for_name(name)?, *directory.names.get(name)?),
        ImportName::Ordinal(ordinal) => (
            directory.rva_for_ordinal(*ordinal)?,
            directory.index_for_ordinal(*ordinal)?,
        ),
    };
    if let Some(forwarder) = directory.forwarder_for_index(table_index) {
        let (dll, symbol) = forward_target(forwarder)?;
        let target = modules.iter().position(|module| module.lower_name() == dll.to_ascii_lowercase())?;
        return resolve_export(modules, target, &symbol, depth + 1);
    }
    Some(modules[index].image.image_base.wrapping_add(rva))
}

/// Apply base relocations to a mapped image moved by `delta` bytes from its
/// preferred base. Only 32-bit (HIGHLOW) fixups occur in 32-bit images.
pub fn relocate(memory: &mut [u8], relocations: Option<(u32, u32)>, delta: u32) {
    let Some((rva, size)) = relocations else {
        return;
    };
    let read = |memory: &[u8], at: usize| {
        memory
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let mut block = rva as usize;
    let end = (rva as usize + size as usize).min(memory.len());
    while block + 8 <= end {
        let (Some(page), Some(length)) = (read(memory, block), read(memory, block + 4)) else {
            break;
        };
        if length < 8 {
            break;
        }
        for entry in (block + 8..block + length as usize).step_by(2) {
            let Some(bytes) = memory.get(entry..entry + 2) else {
                break;
            };
            let value = u16::from_le_bytes([bytes[0], bytes[1]]);
            if value >> 12 != 3 {
                continue;
            }
            let at = page as usize + (value & 0xFFF) as usize;
            if let Some(old) = read(memory, at) {
                memory[at..at + 4].copy_from_slice(&old.wrapping_add(delta).to_le_bytes());
            }
        }
        block += length as usize;
    }
}

/// How much of an image `map_image_into` lays out at a time.
pub const MAP_WINDOW: usize = 4 << 20;

/// Bytes `start..start + len` of a PE image as it lies in memory (headers
/// and sections, unrelocated; zeros past them), without laying out the
/// rest of it.
pub fn image_window(name: &str, image: &PeImage, start: usize, len: usize) -> Result<Vec<u8>, LoadError> {
    let size = image.size_of_image as usize;
    let end = (start + len).min(size);
    let mut window = crate::sized::zeroed(end.saturating_sub(start)).ok_or_else(|| LoadError::NoMemory(name.to_owned()))?;
    let mut copy = |at: usize, bytes: &[u8]| {
        let (from, to) = (at.max(start), (at + bytes.len()).min(end));
        if from < to {
            window[from - start..to - start].copy_from_slice(&bytes[from - at..to - at]);
        }
    };
    let header_bytes = (image.size_of_headers as usize).min(image.bytes.len());
    copy(0, &image.bytes[..header_bytes]);
    for section in &image.sections {
        let available = image.bytes.len().saturating_sub(section.raw_offset as usize).min(section.raw_size as usize);
        if available == 0 {
            continue;
        }
        let at = section.virtual_address as usize;
        if at + available > size {
            return Err(LoadError::SectionOutsideImage(name.to_owned(), section.name_string()));
        }
        let raw = section.raw_offset as usize;
        copy(at, &image.bytes[raw..raw + available]);
    }
    Ok(window)
}

/// Map a PE image into `memory` at `base` (reserved by the caller), with
/// its base relocations applied, a window (`MAP_WINDOW`) at a time: the
/// kernel never holds the whole image (Firefox's xul.dll is 180 MB, and
/// each of its processes loads it). What `map_image` and `relocate`
/// (`relocate64`) do, for that base. Ok(false) when the memory could not
/// be written.
pub fn map_image_into(
    name: &str,
    image: &PeImage,
    memory: &mut dyn crate::memory::GuestMemory,
    base: u32,
) -> Result<bool, LoadError> {
    map_image_windows(name, image, memory, base, MAP_WINDOW)
}

fn map_image_windows(
    name: &str,
    image: &PeImage,
    memory: &mut dyn crate::memory::GuestMemory,
    base: u32,
    window: usize,
) -> Result<bool, LoadError> {
    let file = &image.bytes;
    let mut read = |at: u64, out: &mut [u8]| file.as_slice().read_at(at, out);
    let layout = ImageLayout::new(name, image, base, file.len() as u64, &mut read)?;
    let size = layout.size();
    let mut start = 0;
    while start < size {
        let end = (start + window).min(size);
        let Some(bytes) = layout.window(start, end, &mut read) else { return Ok(false) };
        if memory.write_bytes(base + start as u32, &bytes).is_none() {
            return Ok(false);
        }
        start = end;
    }
    Ok(true)
}

/// A slice read as a file.
trait SliceRead {
    fn read_at(&self, at: u64, out: &mut [u8]) -> usize;
}

impl SliceRead for [u8] {
    fn read_at(&self, at: u64, out: &mut [u8]) -> usize {
        let start = at.min(self.len() as u64) as usize;
        let n = out.len().min(self.len() - start);
        out[..n].copy_from_slice(&self[start..start + n]);
        n
    }
}

/// A DIR64 fixup in [`ImageLayout`]'s list (else HIGHLOW).
const DIR64: u32 = 1 << 31;

/// How a PE image lies in memory at a base: its headers and sections from
/// the file, and its base relocations for that base applied. What
/// `map_image_into` writes a window at a time and a lazily filled image
/// (`lazy_pages::ImageSource`, #1952) a run of pages at a time, so both
/// make the same bytes; the file is read through `read` (offset, buffer:
/// bytes read), only where the bytes asked for are.
pub struct ImageLayout {
    size: usize,
    /// The header bytes (from the file's start).
    headers: usize,
    /// Each section's (RVA, offset in the file, bytes of it in the file).
    sections: Vec<(usize, u64, usize)>,
    is64: bool,
    delta: u64,
    /// The fixups' RVAs in address order, DIR64's with [`DIR64`] set.
    fixups: Vec<u32>,
    /// Where the header names the base (and what it says), for a 64-bit
    /// image moved below 4 GiB.
    header_field: Option<(usize, u64)>,
}

impl ImageLayout {
    /// `image` (from a file `file_len` bytes long) at `base`: its
    /// relocation table read through `read` if it moved.
    pub fn new(name: &str, image: &PeImage, base: u32, file_len: u64, read: &mut dyn FnMut(u64, &mut [u8]) -> usize) -> Result<Self, LoadError> {
        let size = image.size_of_image as usize;
        if size < image.size_of_headers as usize {
            return Err(LoadError::SectionOutsideImage(name.to_owned(), "headers".to_owned()));
        }
        let mut sections = Vec::with_capacity(image.sections.len());
        for section in &image.sections {
            let available = file_len.saturating_sub(u64::from(section.raw_offset)).min(u64::from(section.raw_size)) as usize;
            if available == 0 {
                continue;
            }
            let at = section.virtual_address as usize;
            if at + available > size {
                return Err(LoadError::SectionOutsideImage(name.to_owned(), section.name_string()));
            }
            sections.push((at, u64::from(section.raw_offset), available));
        }
        // A 64-bit image moves from the base it was linked for (it may be
        // above 4 GiB) and its header says where it was put below 4 GiB.
        let (delta, header_base) = if image.is64 {
            let moved = image.preferred_base != image.image_base as u64;
            ((base as u64).wrapping_sub(image.preferred_base), moved.then_some(image.image_base as u64))
        } else {
            (u64::from(base.wrapping_sub(image.image_base)), None)
        };
        let header_field = header_base.map(|value| {
            let pe = image.bytes.get(0x3C..0x40).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) as usize;
            (pe + 48, value)
        });
        let mut layout = Self {
            size,
            headers: (image.size_of_headers as u64).min(file_len) as usize,
            sections,
            is64: image.is64,
            delta,
            fixups: Vec::new(),
            header_field,
        };
        if delta != 0 {
            // (An image without its fixups would run, and go wrong far from
            // here: it is not laid out at all.)
            layout.fixups = layout.relocation_fixups(image.relocations, read).ok_or_else(|| LoadError::NoMemory(name.to_owned()))?;
        }
        Ok(layout)
    }

    /// The image's size in memory.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Bytes `start..end` (to the image's end) as they lie in memory,
    /// unrelocated: zeros past the headers and the sections' bytes. None
    /// when the file gives fewer bytes than it has there, or there is no
    /// memory for them.
    fn raw(&self, start: usize, end: usize, read: &mut dyn FnMut(u64, &mut [u8]) -> usize) -> Option<Vec<u8>> {
        let end = end.min(self.size).max(start);
        let mut window = crate::sized::zeroed(end - start)?;
        let pieces = core::iter::once((0usize, 0u64, self.headers)).chain(self.sections.iter().copied());
        for (at, raw, available) in pieces {
            let (from, to) = (at.max(start), (at + available).min(end));
            if from < to {
                let out = &mut window[from - start..to - start];
                if read(raw + (from - at) as u64, out) != out.len() {
                    return None;
                }
            }
        }
        Some(window)
    }

    /// Bytes `start..end` (to the image's end) as they lie in memory, its
    /// base relocations applied. None when the file cannot be read there.
    pub fn window(&self, start: usize, end: usize, read: &mut dyn FnMut(u64, &mut [u8]) -> usize) -> Option<Vec<u8>> {
        let end = end.min(self.size).max(start);
        // A fixup may start up to 7 bytes before the window and reach into
        // it, or start in it and reach past its end: lay out the bytes it
        // covers too, apply it, give only the window. Only those: a run's
        // neighbours are other 64 KiB blocks of the file, read from the
        // disk for nothing otherwise (#1973).
        let place = |fixup: u32| ((fixup & !DIR64) as usize, if fixup & DIR64 != 0 { 8 } else { 4 });
        let (mut from, mut to) = (start, end);
        let near = self.fixups.partition_point(|&at| ((at & !DIR64) as usize) < start.saturating_sub(7));
        for &fixup in self.fixups[near..].iter().take_while(|&&at| ((at & !DIR64) as usize) < start) {
            let (at, width) = place(fixup);
            if at + width > start && (width == 4 || self.is64) {
                from = from.min(at);
            }
        }
        let near = self.fixups.partition_point(|&at| ((at & !DIR64) as usize) < end.saturating_sub(7).max(start));
        for &fixup in self.fixups[near..].iter().take_while(|&&at| ((at & !DIR64) as usize) < end) {
            let (at, width) = place(fixup);
            if width == 4 || self.is64 {
                to = to.max(at + width);
            }
        }
        let mut bytes = self.raw(from, to, read)?;
        let first = self.fixups.partition_point(|&at| ((at & !DIR64) as usize) < from);
        for &fixup in self.fixups[first..].iter().take_while(|&&at| ((at & !DIR64) as usize) < end) {
            let at = (fixup & !DIR64) as usize - from;
            if fixup & DIR64 != 0 {
                if let Some(slot) = bytes.get_mut(at..at + 8).filter(|_| self.is64) {
                    let old = u64::from_le_bytes(slot.try_into().expect("8 bytes"));
                    slot.copy_from_slice(&old.wrapping_add(self.delta).to_le_bytes());
                }
            } else if let Some(slot) = bytes.get_mut(at..at + 4) {
                let old = u32::from_le_bytes(slot.try_into().expect("4 bytes"));
                slot.copy_from_slice(&old.wrapping_add(self.delta as u32).to_le_bytes());
            }
        }
        if let Some((at, value)) = self.header_field {
            for (i, byte) in value.to_le_bytes().iter().enumerate() {
                if (start..end).contains(&(at + i)) {
                    bytes[at + i - from] = *byte;
                }
            }
        }
        bytes.truncate(end - from);
        bytes.drain(..start - from);
        Some(bytes)
    }

    /// The image's base relocations (its table at `relocations`, as laid
    /// out): where each fixup is, in address order (HIGHLOW and DIR64).
    /// None when the table cannot be read or there is no memory for it.
    fn relocation_fixups(&self, relocations: Option<(u32, u32)>, read: &mut dyn FnMut(u64, &mut [u8]) -> usize) -> Option<Vec<u32>> {
        let Some((rva, size)) = relocations else {
            return Some(Vec::new());
        };
        let start = rva as usize;
        let table = self.raw(start, start.saturating_add(size as usize), read)?;
        let word = |at: usize| table.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        // (An entry of the table is 2 bytes: no more fixups than that.)
        let mut fixups = crate::sized::with_capacity(table.len() / 2)?;
        let mut block = 0;
        while block + 8 <= table.len() {
            let (Some(page), Some(length)) = (word(block), word(block + 4)) else {
                break;
            };
            if length < 8 {
                break;
            }
            for entry in (block + 8..block + length as usize).step_by(2) {
                let Some(bytes) = table.get(entry..entry + 2) else {
                    break;
                };
                let value = u16::from_le_bytes([bytes[0], bytes[1]]);
                let at = page.wrapping_add(u32::from(value & 0xFFF));
                // (One past 2 GiB is past any image a process holds.)
                match value >> 12 {
                    3 if at & DIR64 == 0 => fixups.push(at),
                    10 if at & DIR64 == 0 => fixups.push(at | DIR64),
                    _ => {}
                }
            }
            block += length as usize;
        }
        // In address order, HIGHLOW before DIR64 at one address (as the
        // pairs of address and type sorted).
        fixups.sort_unstable_by_key(|&fixup| (fixup & !DIR64, fixup));
        Some(fixups)
    }
}

#[cfg(test)]
mod window_tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::pe::Section;

    /// Guest memory that records what is written.
    #[derive(Default)]
    struct Flat(std::collections::BTreeMap<u32, u8>);
    impl crate::memory::GuestMemory for Flat {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &byte) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, byte);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    /// A three-page image with a section of data (pages 1 and 2, the last
    /// partly in the file) and relocations: one at each end of a page, one
    /// straddling the pages, and one HIGHLOW.
    fn relocated(is64: bool, preferred_base: u64, image_base: u32) -> PeImage {
        let mut bytes = vec![0u8; 0x400 + 0x1800];
        bytes[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        let data = 0x400;
        for (i, byte) in bytes[data..].iter_mut().enumerate() {
            *byte = (i * 7 + 1) as u8;
        }
        // The relocation table, at RVA 0x2800 (file 0x1C00).
        let table = data + 0x1800 - 0x20;
        let mut block = Vec::new();
        block.extend_from_slice(&0x1000u32.to_le_bytes());
        block.extend_from_slice(&16u32.to_le_bytes());
        for entry in [0xA000u16, 0xAFF8, 0xAFFC, 0x3100] {
            block.extend_from_slice(&entry.to_le_bytes());
        }
        bytes[table..table + 16].copy_from_slice(&block);
        PeImage {
            bytes: bytes.into(),
            machine: if is64 { 0x8664 } else { 0x14C },
            image_base,
            entry_rva: 0,
            size_of_image: 0x3000,
            size_of_headers: 0x200,
            sections: vec![Section { name: *b".data\0\0\0", virtual_size: 0x2000, virtual_address: 0x1000, raw_size: 0x1800, raw_offset: 0x400 }],
            imports: Vec::new(),
            export_directory: None,
            relocations: Some((0x1000 + 0x1800 - 0x20, 16)),
            is64,
            preferred_base,
            parts: None,
        }
    }

    #[test]
    fn an_image_too_large_to_lay_out_fails_its_load_not_the_kernel() {
        // A garbage SizeOfImage (#348): the load fails, naming the
        // module, with no block that size made.
        let mut image = relocated(false, 0x1000_0000, 0x1000_0000);
        image.size_of_image = 0xFFFF_0000;
        match map_image("x.dll", &image) {
            Err(LoadError::TooLarge(name, size)) => assert_eq!((name.as_str(), size), ("x.dll", 0xFFFF_0000)),
            other => panic!("{:?}", other.map(|bytes| bytes.len())),
        }
        // As it was: laid out.
        image.size_of_image = 0x3000;
        assert_eq!(map_image("x.dll", &image).unwrap().len(), 0x3000);
    }

    /// What `map_image` and `relocate`/`relocate64` make of it at `base`.
    fn whole(image: &PeImage, base: u32) -> Vec<u8> {
        let mut mapped = map_image("x.dll", image).unwrap();
        if base != image.image_base {
            if image.is64 {
                relocate64(&mut mapped, image.relocations, (base as u64).wrapping_sub(image.image_base as u64));
            } else {
                relocate(&mut mapped, image.relocations, base.wrapping_sub(image.image_base));
            }
        }
        mapped
    }

    #[test]
    fn an_image_mapped_a_window_at_a_time_is_the_image_mapped_whole() {
        // Firefox's xul.dll (180 MB) is mapped so in every process that
        // loads it, not laid out whole in the kernel's heap first (#77).
        let cases = [
            relocated(true, 0x1_8000_0000, 0x1000_0000),
            relocated(true, 0x1000_0000, 0x1000_0000),
            relocated(false, 0x1000_0000, 0x1000_0000),
        ];
        for image in &cases {
            for base in [0x1000_0000u32, 0x2345_0000] {
                for window in [0x1000, 0x1004, MAP_WINDOW] {
                    let mut memory = Flat::default();
                    assert_eq!(map_image_windows("x.dll", image, &mut memory, base, window).unwrap(), true);
                    let mapped: Vec<u8> = memory.0.range(base..).map(|(_, &byte)| byte).collect();
                    assert_eq!(mapped, whole(image, base), "64-bit {} at {base:#x}, windows of {window:#x}", image.is64);
                }
            }
        }
    }

    struct Genuine;
    impl crate::syscall::ImportPolicy for Genuine {
        fn prefers_subsystem(&self, _dll: &str, _name: &ImportName) -> bool {
            false
        }
    }

    /// The image base its header gives.
    fn header_base(memory: &ImageMemory, is64: bool) -> u64 {
        let (at, width) = if is64 { (24, 8) } else { (28, 4) };
        memory.number(0x80 + 24 + at, width).unwrap()
    }

    /// All of a module's memory.
    fn bytes(memory: &ImageMemory) -> Vec<u8> {
        memory.read(0, memory.len()).unwrap()
    }

    fn start(is64: bool, dlls: [PeImage; 2]) -> LoadResult {
        let program = PeImage::parse(crate::pe::testing::pe(is64, false, &[], &[])).unwrap();
        let [a, b] = dlls;
        load(vec![("app.exe".into(), program), ("a.dll".into(), a), ("b.dll".into(), b)], &Genuine).unwrap()
    }

    #[test]
    fn two_32_bit_dlls_linked_at_one_base_both_load_the_second_relocated() {
        // 32-bit Firefox's mozglue.dll and msvcp140.dll, both linked at
        // 0x1000_0000, made it "guest image bases overlap" (#146).
        let dll = relocated(false, 0x1000_0000, 0x1000_0000);
        let loaded = start(false, [dll.clone(), dll.clone()]);
        let (a, b) = (&loaded.modules[1], &loaded.modules[2]);
        assert_eq!((a.image.image_base, b.image.image_base), (0x1000_0000, 0x1001_0000));
        assert_eq!(bytes(&a.memory), whole(&dll, 0x1000_0000));
        // The second one's fixups moved with it, and its header says where
        // it is (as Windows' loader leaves it).
        let mut expected = whole(&dll, 0x1001_0000);
        expected[0x80 + 24 + 28..0x80 + 24 + 32].copy_from_slice(&0x1001_0000u32.to_le_bytes());
        assert_eq!(bytes(&b.memory), expected);
        assert_eq!(header_base(&b.memory, false), 0x1001_0000);
    }

    #[test]
    fn overlapping_dlls_linked_above_the_thunks_load_in_both_widths() {
        // GNU ld's bases (#2895): the second goes below, relocated.
        for is64 in [false, true] {
            let a = relocated(is64, 0x7068_0000, 0x7068_0000);
            let b = relocated(is64, 0x7067_F000, 0x7067_F000);
            let loaded = start(is64, [a.clone(), b.clone()]);
            let (first, second) = (&loaded.modules[1], &loaded.modules[2]);
            assert_eq!((first.image.image_base, second.image.image_base), (0x7068_0000, 0x1000_0000), "64-bit {is64}");
            assert_eq!(bytes(&first.memory), whole(&a, 0x7068_0000));
            assert_eq!(bytes(&second.memory)[0x1000..], whole(&b, 0x1000_0000)[0x1000..]);
            assert_eq!(header_base(&second.memory, is64), 0x1000_0000);
        }
    }

    #[test]
    fn two_64_bit_dlls_linked_at_one_base_above_4_gib_go_one_after_the_other() {
        // As the loader gets them: both moved to the same low base when
        // parsed, relocated where they are laid out.
        let dll = relocated(true, 0x1_8000_0000, 0x1000_0000);
        let loaded = start(true, [dll.clone(), dll.clone()]);
        let (a, b) = (&loaded.modules[1], &loaded.modules[2]);
        // (Their headers do not say they are DLLs: a DLL goes to the DLLs'
        // window, `dll_base_tests.rs`.)
        assert_eq!((a.image.image_base, b.image.image_base), (0x1000_0000, 0x1001_0000));
        assert_eq!((header_base(&a.memory, true), header_base(&b.memory, true)), (0x1000_0000, 0x1001_0000));
    }

    #[test]
    fn dlls_that_cannot_move_and_overlap_still_do_not_load() {
        let mut fixed = relocated(false, 0x1000_0000, 0x1000_0000);
        fixed.relocations = None;
        let program = PeImage::parse(crate::pe::testing::pe(false, false, &[], &[])).unwrap();
        let error = load(vec![("app.exe".into(), program), ("a.dll".into(), fixed.clone()), ("b.dll".into(), fixed)], &Genuine).err().unwrap();
        assert_eq!(error.to_string(), "guest image bases overlap for a.dll (0x10000000, 0x3000 bytes) and b.dll (0x10000000, 0x3000 bytes)");
    }

    #[test]
    fn memory_that_cannot_be_written_fails_the_mapping() {
        struct Full;
        impl crate::memory::GuestMemory for Full {
            fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
                None
            }
            fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
                None
            }
            fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
                None
            }
        }
        let image = relocated(true, 0x1000_0000, 0x1000_0000);
        assert_eq!(map_image_into("x.dll", &image, &mut Full, 0x1000_0000).unwrap(), false);
    }
}
