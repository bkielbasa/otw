//! What a program file says about itself in its resources, read without
//! loading it: the application manifest (`RT_MANIFEST`) and the execution
//! level it asks for (User Account Control's `requestedExecutionLevel`),
//! and the version resource's strings (`RT_VERSION`: FileDescription,
//! ProductName, ...), which Windows' installer detection looks at.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::pe::PeImage;

pub const RT_VERSION: u32 = 16;
pub const RT_MANIFEST: u32 = 24;
/// The manifest Windows reads when it starts a program.
const PROCESS_MANIFEST: u32 = 1;

/// What a manifest's `requestedExecutionLevel` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionLevel {
    /// The caller's rights, whatever they are.
    AsInvoker,
    /// An administrator's full rights when the user is one, else theirs.
    HighestAvailable,
    /// An administrator's full rights, always.
    RequireAdministrator,
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<usize> {
    Some(u16::from_le_bytes(bytes.get(offset..offset.checked_add(2)?)?.try_into().ok()?) as usize)
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?))
}

/// The image whose `bytes` have `image`'s resources: its own, but for one
/// read in parts (`crate::image_file`).
fn with_resources(image: &PeImage) -> &PeImage {
    image.parts.as_ref().map_or(image, |parts| parts.resources())
}

/// The file offset of the resource directory, from the optional header's
/// data directory 2 (PE32 and PE32+ alike).
fn resource_root(image: &PeImage) -> Option<usize> {
    let bytes = &image.bytes;
    let pe = u32_at(bytes, 0x3C)? as usize;
    let optional = pe + 24;
    let directories = optional + if image.is64 { 112 } else { 96 };
    if u32_at(bytes, directories - 4)? < 3 {
        return None;
    }
    let rva = u32_at(bytes, directories + 2 * 8)?;
    if rva == 0 {
        return None;
    }
    image.rva_to_offset(rva)
}

/// The most header bytes [`resources_only`] reads (a PE header may start
/// anywhere the DOS header's 0x3C says).
const MOST_HEADER: usize = 64 * 1024;

/// The headers and the resource section of a program file `size` bytes
/// long, read through `read` (bytes at an offset into a buffer: how many),
/// laid out as a small PE that [`PeImage::parse`] takes and [`find`],
/// [`names`], [`manifest`] and [`version_strings`] read from: no other
/// section of the file is read (#1889). The shell showed a program's icon
/// by reading all of it: Firefox's 93 MB installer, whose resources are
/// its first 100 KB. In the copy only the resource section has bytes (its
/// export and import directories are cleared: they are not there). None:
/// not a PE file, or no memory for its resources.
pub fn resources_only(size: u64, read: &mut dyn FnMut(u64, &mut [u8]) -> usize) -> Option<Vec<u8>> {
    let mut fetch = |offset: u64, length: usize| -> Option<Vec<u8>> {
        let length = length.min(size.saturating_sub(offset) as usize);
        let mut buffer = crate::sized::zeroed(length)?;
        let n = read(offset, &mut buffer).min(length);
        buffer.truncate(n);
        Some(buffer)
    };
    let mut head = fetch(0, 4096)?;
    if !head.starts_with(b"MZ") {
        return None;
    }
    let pe = u32_at(&head, 0x3C)? as usize;
    // The section table's end: COFF header (20 bytes) after the signature,
    // the optional header, 40 bytes a section.
    let table_end = |head: &[u8]| -> Option<(usize, usize, usize)> {
        let optional_size = u16_at(head, pe + 20)?;
        let sections = u16_at(head, pe + 6)?;
        let table = pe + 24 + optional_size;
        Some((table, sections, table + sections * 40))
    };
    if head.len() < pe + 26 || table_end(&head)?.2 > head.len() {
        let wanted = if head.len() < pe + 26 { pe + 26 } else { table_end(&head)?.2 };
        if wanted > MOST_HEADER {
            return None;
        }
        head = fetch(0, wanted)?;
    }
    let (table, sections, end) = table_end(&head)?;
    let mut out = head.get(..end)?.to_vec();
    if out.get(pe..pe + 4) != Some(b"PE\0\0".as_slice()) {
        return None;
    }
    let optional = pe + 24;
    let directories = optional + if u16_at(&out, optional)? == 0x20B { 112 } else { 96 };
    let count = u32_at(&out, directories.checked_sub(4)?)? as usize;
    // (Exports and imports point into sections not read.)
    for directory in 0..count.min(2) {
        if let Some(entry) = out.get_mut(directories + directory * 8..directories + directory * 8 + 8) {
            entry.fill(0);
        }
    }
    let rva = if count >= 3 { u32_at(&out, directories + 16).unwrap_or(0) } else { 0 };
    let start = (end + 0x1FF) & !0x1FF;
    let mut kept = None;
    for index in 0..sections {
        let header = table + index * 40;
        let (virtual_size, address, raw_size, raw_offset) = (u32_at(&out, header + 8)?, u32_at(&out, header + 12)?, u32_at(&out, header + 16)?, u32_at(&out, header + 20)?);
        let holds = rva != 0 && kept.is_none() && rva >= address && (rva as u64) < address as u64 + virtual_size.max(raw_size) as u64;
        let (new_size, new_offset) = if holds {
            let bytes = fetch(raw_offset as u64, raw_size as usize)?;
            let length = bytes.len() as u32;
            kept = Some(bytes);
            (length, start as u32)
        } else {
            (0, 0)
        };
        out[header + 16..header + 20].copy_from_slice(&new_size.to_le_bytes());
        out[header + 20..header + 24].copy_from_slice(&new_offset.to_le_bytes());
    }
    if let Some(bytes) = kept {
        crate::sized::reserve(&mut out, start - end + bytes.len())?;
        out.resize(start, 0);
        out.extend_from_slice(&bytes);
    }
    Some(out)
}

/// A directory's entries as (id, offset from the root, is a subdirectory);
/// named entries (strings) have their high bit set in the id.
fn entries(bytes: &[u8], root: usize, offset: usize) -> Vec<(u32, usize, bool)> {
    let at = root + offset;
    let count = u16_at(bytes, at + 12).unwrap_or(0) + u16_at(bytes, at + 14).unwrap_or(0);
    (0..count.min(1024))
        .filter_map(|index| {
            let entry = at + 16 + index * 8;
            let id = u32_at(bytes, entry)?;
            let data = u32_at(bytes, entry + 4)?;
            Some((id, (data & 0x7FFF_FFFF) as usize, data & 0x8000_0000 != 0))
        })
        .collect()
}

/// The data of resource (`kind`, `name`) in its first language; with
/// `name` `None` (or not there), the type's first resource.
pub fn find(image: &PeImage, kind: u32, name: Option<u32>) -> Option<&[u8]> {
    find_of_type(image, |_, id| id == kind, name, false)
}

/// Every language of the resource (`kind`, `name`), in the directory's
/// order: its LANGID and its data (#2483: the version a file has in
/// several languages).
pub fn languages(image: &PeImage, kind: u32, name: u32) -> Vec<(u16, &[u8])> {
    let image = with_resources(image);
    let bytes = &image.bytes;
    let Some(root) = resource_root(image) else { return Vec::new() };
    let Some((_, types, _)) = entries(bytes, root, 0).into_iter().find(|&(id, _, dir)| id == kind && dir) else { return Vec::new() };
    let Some((_, languages, _)) = entries(bytes, root, types).into_iter().find(|&(id, _, dir)| id == name && dir) else { return Vec::new() };
    entries(bytes, root, languages)
        .into_iter()
        .filter(|&(_, _, dir)| !dir)
        .filter_map(|(lang, leaf, _)| {
            let rva = u32_at(bytes, root + leaf)?;
            let size = u32_at(bytes, root + leaf + 4)? as usize;
            let offset = image.rva_to_offset(rva)?;
            Some((lang as u16, bytes.get(offset..offset.checked_add(size)?)?))
        })
        .collect()
}

/// A directory entry's name (`id` with its high bit set: the offset of a
/// counted UTF-16 string from the root).
fn entry_name(bytes: &[u8], root: usize, id: u32) -> Option<String> {
    if id & 0x8000_0000 == 0 {
        return None;
    }
    let at = root + (id & 0x7FFF_FFFF) as usize;
    let length = u16_at(bytes, at)?;
    let units: Vec<u16> = bytes.get(at + 2..at + 2 + length * 2)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(String::from_utf16_lossy(&units))
}

/// The data of resource `name` of the type named `kind` (a string type,
/// as `TYPELIB` is: case ignored) in its first language, as FindResource
/// finds it (a name that is not there: None); with `name` `None`, the
/// type's first resource.
pub fn find_named<'a>(image: &'a PeImage, kind: &str, name: Option<u32>) -> Option<&'a [u8]> {
    let image = with_resources(image);
    find_of_type(image, |root, id| entry_name(&image.bytes, root, id).is_some_and(|n| n.eq_ignore_ascii_case(kind)), name, true)
}

fn find_of_type<'a>(image: &'a PeImage, is_kind: impl Fn(usize, u32) -> bool, name: Option<u32>, exact: bool) -> Option<&'a [u8]> {
    let image = with_resources(image);
    let bytes = &image.bytes;
    let root = resource_root(image)?;
    let (_, types, _) = entries(bytes, root, 0).into_iter().find(|&(id, _, dir)| is_kind(root, id) && dir)?;
    let names = entries(bytes, root, types);
    let named = name.and_then(|n| names.iter().copied().find(|&(id, _, dir)| id == n && dir));
    if exact && name.is_some() && named.is_none() {
        return None;
    }
    let (_, languages, _) = named.or_else(|| names.iter().copied().find(|&(_, _, dir)| dir))?;
    let (_, leaf, is_dir) = *entries(bytes, root, languages).first()?;
    if is_dir {
        return None;
    }
    let rva = u32_at(bytes, root + leaf)?;
    let size = u32_at(bytes, root + leaf + 4)? as usize;
    let offset = image.rva_to_offset(rva)?;
    bytes.get(offset..offset.checked_add(size)?)
}

/// The names (ids, or string names with their high bit set) of the
/// resources of type `kind`, in the directory's order: how Windows numbers
/// a file's icons (`ExtractIcon`'s index, a shortcut's icon index).
pub fn names(image: &PeImage, kind: u32) -> Vec<u32> {
    let image = with_resources(image);
    let bytes = &image.bytes;
    let Some(root) = resource_root(image) else {
        return Vec::new();
    };
    let Some((_, types, _)) = entries(bytes, root, 0).into_iter().find(|&(id, _, dir)| id == kind && dir) else {
        return Vec::new();
    };
    entries(bytes, root, types).into_iter().filter(|&(_, _, dir)| dir).map(|(id, _, _)| id).collect()
}

/// The program's manifest as text (UTF-8, or UTF-16 with its mark).
pub fn manifest(image: &PeImage) -> Option<String> {
    let data = find(image, RT_MANIFEST, Some(PROCESS_MANIFEST))?;
    Some(decode_text(data))
}

/// The first of the manifests numbered `numbers`, as text.
pub fn manifest_numbered(image: &PeImage, numbers: std::ops::RangeInclusive<u32>) -> Option<String> {
    let first = names(image, RT_MANIFEST).into_iter().filter(|name| numbers.contains(name)).min()?;
    find(image, RT_MANIFEST, Some(first)).map(decode_text)
}

/// The text of a manifest or a configuration file (UTF-8, or UTF-16 with
/// its mark).
pub fn decode_text(data: &[u8]) -> String {
    if let Some(rest) = data.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    let data = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    String::from_utf8_lossy(data).into_owned()
}

/// The execution level a manifest asks for: the `level` of its
/// `requestedExecutionLevel` element (any namespace prefix), comments
/// left out. `None` when it names none (or one Windows does not know).
pub fn execution_level(manifest: &str) -> Option<ExecutionLevel> {
    let text = strip_comments(manifest);
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find("requestedexecutionlevel") {
        let at = from + found;
        from = at + 1;
        // An element's name: after '<' or a namespace prefix's ':'.
        let before = &lower[..at];
        let is_element = before.ends_with('<') || (before.ends_with(':') && before.rfind('<').is_some_and(|lt| before[lt..].chars().all(|c| c != '>' && !c.is_whitespace())));
        let after = &lower[at + "requestedexecutionlevel".len()..];
        if !is_element || !after.starts_with(|c: char| c.is_whitespace() || c == '/' || c == '>') {
            continue;
        }
        let end = after.find('>').unwrap_or(after.len());
        let tag = &text[at + "requestedexecutionlevel".len()..][..end];
        return attribute(tag, "level").and_then(|level| match level.trim().to_ascii_lowercase().as_str() {
            "asinvoker" => Some(ExecutionLevel::AsInvoker),
            "highestavailable" => Some(ExecutionLevel::HighestAvailable),
            "requireadministrator" => Some(ExecutionLevel::RequireAdministrator),
            _ => None,
        });
    }
    None
}

/// A Windows version a manifest's compatibility section says the program
/// was written for (`<supportedOS Id="{GUID}"/>`), oldest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SupportedOs {
    Vista,
    Windows7,
    Windows8,
    Windows81,
    /// Windows 10 and 11 (one GUID for both).
    Windows10,
}

impl SupportedOs {
    /// The version's GUID, as manifests write it (without braces).
    pub const fn guid(self) -> &'static str {
        match self {
            SupportedOs::Vista => "e2011457-1546-43c5-a5fe-008deee3d3f0",
            SupportedOs::Windows7 => "35138b9a-5d96-4fbd-8e2d-a2440225f93a",
            SupportedOs::Windows8 => "4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38",
            SupportedOs::Windows81 => "1f676c76-80e1-4239-95bb-83d0f6d0da78",
            SupportedOs::Windows10 => "8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a",
        }
    }

    const ALL: [SupportedOs; 5] = [SupportedOs::Vista, SupportedOs::Windows7, SupportedOs::Windows8, SupportedOs::Windows81, SupportedOs::Windows10];
}

/// The Windows versions a manifest's `<supportedOS Id="..."/>` elements
/// name (any namespace prefix, comments left out, GUIDs in any case, with
/// or without braces), in the manifest's order; unknown GUIDs left out.
pub fn supported_os(manifest: &str) -> Vec<SupportedOs> {
    let text = strip_comments(manifest);
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = lower[from..].find("supportedos").map(|found| from + found) {
        from = at + 1;
        let before = &lower[..at];
        let is_element = before.ends_with('<') || (before.ends_with(':') && before.rfind('<').is_some_and(|lt| before[lt..].chars().all(|c| c != '>' && !c.is_whitespace())));
        let after = &lower[at + "supportedos".len()..];
        if !is_element || !after.starts_with(|c: char| c.is_whitespace() || c == '/' || c == '>') {
            continue;
        }
        let end = after.find('>').unwrap_or(after.len());
        let tag = &text[at + "supportedos".len()..][..end];
        let Some(id) = attribute(tag, "id") else { continue };
        let id = id.trim().trim_start_matches('{').trim_end_matches('}').to_ascii_lowercase();
        if let Some(os) = SupportedOs::ALL.into_iter().find(|os| os.guid() == id) {
            if !found.contains(&os) {
                found.push(os);
            }
        }
    }
    found
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        rest = match rest[start + 4..].find("-->") {
            Some(end) => &rest[start + 4 + end + 3..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// The value of attribute `name` in a tag's text (quoted with ' or ").
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find(name) {
        let at = from + found;
        from = at + 1;
        let starts_word = at == 0 || lower[..at].ends_with(|c: char| c.is_whitespace());
        let rest = lower[at + name.len()..].trim_start();
        if !starts_word || !rest.starts_with('=') {
            continue;
        }
        let value_at = tag.len() - rest.len() + 1;
        let value = tag[value_at..].trim_start();
        let quote = value.chars().next().filter(|&c| c == '"' || c == '\'')?;
        let inner = &value[1..];
        return inner.find(quote).map(|end| &inner[..end]);
    }
    None
}

/// The strings of the version resource (every language's), as (name,
/// value): `CompanyName`, `FileDescription`, `ProductName`, ...
pub fn version_strings(image: &PeImage) -> Vec<(String, String)> {
    find(image, RT_VERSION, None).map(parse_version_strings).unwrap_or_default()
}

/// One node of a version resource: its key, its value's bytes, its
/// children's bytes.
struct Node<'a> {
    key: String,
    value: &'a [u8],
    children: &'a [u8],
}

fn node(bytes: &[u8]) -> Option<(Node<'_>, usize)> {
    let length = u16_at(bytes, 0)?;
    if length < 6 {
        return None;
    }
    let block = bytes.get(..length.min(bytes.len()))?;
    let value_length = u16_at(block, 2)?;
    let text = u16_at(block, 4)? == 1;
    let mut cursor = 6;
    let mut key = Vec::new();
    while let Some(unit) = u16_at(block, cursor) {
        cursor += 2;
        if unit == 0 {
            break;
        }
        key.push(unit as u16);
    }
    let value_at = (cursor + 3) & !3;
    let value_bytes = if text { value_length * 2 } else { value_length };
    let value_end = (value_at + value_bytes).min(block.len());
    let value = block.get(value_at.min(value_end)..value_end).unwrap_or(&[]);
    let children_at = ((value_at + value_bytes + 3) & !3).min(block.len());
    Some((Node { key: String::from_utf16_lossy(&key), value, children: &block[children_at..] }, length))
}

fn nodes(mut bytes: &[u8]) -> Vec<Node<'_>> {
    let mut list = Vec::new();
    while bytes.len() >= 6 && list.len() < 512 {
        let Some((node, length)) = node(bytes) else {
            break;
        };
        list.push(node);
        let next = (length + 3) & !3;
        if next >= bytes.len() {
            break;
        }
        bytes = &bytes[next..];
    }
    list
}

/// The strings of a VS_VERSIONINFO block.
pub fn parse_version_strings(block: &[u8]) -> Vec<(String, String)> {
    let Some((root, _)) = node(block) else {
        return Vec::new();
    };
    let mut strings = Vec::new();
    for info in nodes(root.children).into_iter().filter(|n| n.key.eq_ignore_ascii_case("StringFileInfo")) {
        for table in nodes(info.children) {
            for string in nodes(table.children) {
                // (A string is UTF-16 whatever the node's type says:
                // WiX's bundles, Microsoft's runtime setup among them,
                // call theirs binary, with the length in bytes, #2969.)
                let units: Vec<u16> = string.value.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                let value = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
                strings.push((string.key, value));
            }
        }
    }
    strings
}

/// Small PE files with resources, for the tests here and above
/// (`otw_vm::shell`'s icons and installed programs).
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    pub(super) fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    fn pad(bytes: &mut Vec<u8>) {
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
    }

    /// A version-resource node: header, key, value, children.
    pub(super) fn version_node(key: &str, value: &[u8], text: bool, children: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = vec![0; 6];
        bytes.extend(wide(key));
        pad(&mut bytes);
        bytes.extend_from_slice(value);
        pad(&mut bytes);
        for child in children {
            bytes.extend_from_slice(child);
            pad(&mut bytes);
        }
        let length = bytes.len() as u16;
        let value_length = if text { (value.len() / 2) as u16 } else { value.len() as u16 };
        bytes[0..2].copy_from_slice(&length.to_le_bytes());
        bytes[2..4].copy_from_slice(&value_length.to_le_bytes());
        bytes[4..6].copy_from_slice(&u16::from(text).to_le_bytes());
        bytes
    }

    /// A VS_VERSIONINFO block with these strings.
    pub fn version_block(strings: &[(&str, &str)]) -> Vec<u8> {
        let entries: Vec<Vec<u8>> = strings.iter().map(|(k, v)| version_node(k, &wide(v), true, &[])).collect();
        let table = version_node("040904B0", &[], true, &entries);
        let info = version_node("StringFileInfo", &[], true, &[table]);
        let var = version_node("VarFileInfo", &[], true, &[version_node("Translation", &[9, 4, 0xB0, 4], false, &[])]);
        let mut fixed = vec![0u8; 52];
        fixed[0..4].copy_from_slice(&0xFEEF04BDu32.to_le_bytes());
        version_node("VS_VERSION_INFO", &fixed, false, &[info, var])
    }

    /// `pe::testing::pe`'s one-section `file` with these manifests (number,
    /// text) as its resources, in a section of their own.
    pub fn with_manifests(mut file: Vec<u8>, manifests: &[(u32, String)]) -> Vec<u8> {
        const OPTIONAL: usize = 0x58;
        let u32_at = |file: &[u8], at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        fn put(file: &mut [u8], at: usize, value: u32) {
            file[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        let is64 = file[OPTIONAL + 1] == 2;
        let list: Vec<_> = manifests.iter().map(|(number, text)| (super::RT_MANIFEST, *number, text.clone().into_bytes())).collect();
        let mut tree = image_with(is64, &list).split_off(0x200);
        // `image_with` lays them out for 0x1000, where the code is here.
        let rva = u32_at(&file, OPTIONAL + 56);
        for index in 0..list.len() {
            let entry = 24 + 16 + 8 * list.len() + 40 * index + 24;
            let at = u32_at(&tree, entry) + rva - 0x1000;
            put(&mut tree, entry, at);
        }
        let (size, raw) = (tree.len() as u32, file.len() as u32);
        let (directories, sections) = if is64 { (OPTIONAL + 112, OPTIONAL + 240) } else { (OPTIONAL + 96, OPTIONAL + 224) };
        put(&mut file, directories + 16, rva);
        put(&mut file, directories + 20, size);
        file[0x46] = 2;
        put(&mut file, OPTIONAL + 56, rva + size.next_multiple_of(0x1000));
        let section = sections + 40;
        file[section..section + 5].copy_from_slice(b".rsrc");
        for (at, value) in [(8, size), (12, rva), (16, size), (20, raw), (36, 0x4000_0040)] {
            put(&mut file, section + at, value);
        }
        file.extend(tree);
        file
    }

    /// A minimal PE file (32- or 64-bit) whose only section holds a
    /// resource directory with these resources (type, name id, data).
    pub fn image_with(is64: bool, resources: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
        image_with_types(is64, &[], resources)
    }

    /// As [`image_with`], where a type with its high bit set is the
    /// string type `type_names[type & 0x7FFF_FFFF]` (`TYPELIB`).
    pub fn image_with_types(is64: bool, type_names: &[&str], resources: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
        const SECTION_RVA: u32 = 0x1000;
        const SECTION_FILE: usize = 0x200;
        // The tree: root -> types -> names -> one language -> data entries.
        // String types come first in a directory, as the format wants.
        let mut kinds: Vec<u32> = resources.iter().map(|r| r.0).collect();
        kinds.sort_unstable_by_key(|&kind| (kind & 0x8000_0000 == 0, kind));
        kinds.dedup();
        let dir = |count: usize| {
            let mut d = vec![0u8; 16];
            d[14..16].copy_from_slice(&(count as u16).to_le_bytes());
            d
        };
        // Lay out: root, then per type a names directory, per resource a
        // language directory and a data entry, then the data.
        let mut tree = dir(0);
        let named_types = kinds.iter().filter(|&&kind| kind & 0x8000_0000 != 0).count();
        tree[12..14].copy_from_slice(&(named_types as u16).to_le_bytes());
        tree[14..16].copy_from_slice(&((kinds.len() - named_types) as u16).to_le_bytes());
        let root_entries = tree.len();
        tree.extend(vec![0u8; kinds.len() * 8]);
        let mut fixups: Vec<(usize, usize)> = Vec::new(); // (entry offset, data entry offset)
        for (k, kind) in kinds.iter().enumerate() {
            let named: Vec<&(u32, u32, Vec<u8>)> = resources.iter().filter(|r| r.0 == *kind).collect();
            let id = if kind & 0x8000_0000 != 0 {
                // The type's name: a counted UTF-16 string.
                let at = tree.len();
                let text: Vec<u16> = type_names[(kind & 0x7FFF_FFFF) as usize].encode_utf16().collect();
                tree.extend((text.len() as u16).to_le_bytes());
                tree.extend(text.iter().flat_map(|u| u.to_le_bytes()));
                pad(&mut tree);
                0x8000_0000 | at as u32
            } else {
                *kind
            };
            let names_at = tree.len();
            tree[root_entries + k * 8..root_entries + k * 8 + 4].copy_from_slice(&id.to_le_bytes());
            tree[root_entries + k * 8 + 4..root_entries + k * 8 + 8].copy_from_slice(&(names_at as u32 | 0x8000_0000).to_le_bytes());
            tree.extend(dir(named.len()));
            let name_entries = tree.len();
            tree.extend(vec![0u8; named.len() * 8]);
            for (n, resource) in named.iter().enumerate() {
                let languages_at = tree.len();
                tree[name_entries + n * 8..name_entries + n * 8 + 4].copy_from_slice(&resource.1.to_le_bytes());
                tree[name_entries + n * 8 + 4..name_entries + n * 8 + 8].copy_from_slice(&(languages_at as u32 | 0x8000_0000).to_le_bytes());
                tree.extend(dir(1));
                let language_entry = tree.len();
                tree.extend(1033u32.to_le_bytes());
                tree.extend([0u8; 4]);
                let data_entry = tree.len();
                tree[language_entry + 4..language_entry + 8].copy_from_slice(&(data_entry as u32).to_le_bytes());
                tree.extend(vec![0u8; 16]);
                fixups.push((data_entry, resources.iter().position(|r| std::ptr::eq(r, *resource)).unwrap()));
            }
        }
        for (data_entry, index) in fixups {
            pad(&mut tree);
            let at = tree.len();
            tree.extend_from_slice(&resources[index].2);
            tree[data_entry..data_entry + 4].copy_from_slice(&(SECTION_RVA + at as u32).to_le_bytes());
            tree[data_entry + 4..data_entry + 8].copy_from_slice(&(resources[index].2.len() as u32).to_le_bytes());
        }
        let raw_size = (tree.len() + 0x1FF) & !0x1FF;
        let mut file = vec![0u8; SECTION_FILE + raw_size];
        file[0..2].copy_from_slice(b"MZ");
        let pe = 0x40usize;
        file[0x3C..0x40].copy_from_slice(&(pe as u32).to_le_bytes());
        file[pe..pe + 4].copy_from_slice(b"PE\0\0");
        let coff = pe + 4;
        file[coff..coff + 2].copy_from_slice(&(if is64 { 0x8664u16 } else { 0x14C }).to_le_bytes());
        file[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
        let optional_size: u16 = if is64 { 240 } else { 224 };
        file[coff + 16..coff + 18].copy_from_slice(&optional_size.to_le_bytes());
        let optional = coff + 20;
        file[optional..optional + 2].copy_from_slice(&(if is64 { 0x20Bu16 } else { 0x10B }).to_le_bytes());
        if is64 {
            file[optional + 24..optional + 32].copy_from_slice(&0x40_0000u64.to_le_bytes());
        } else {
            file[optional + 28..optional + 32].copy_from_slice(&0x40_0000u32.to_le_bytes());
        }
        file[optional + 56..optional + 60].copy_from_slice(&(SECTION_RVA + raw_size as u32).to_le_bytes());
        file[optional + 60..optional + 64].copy_from_slice(&(SECTION_FILE as u32).to_le_bytes());
        let directories = optional + if is64 { 112 } else { 96 };
        file[directories - 4..directories].copy_from_slice(&16u32.to_le_bytes());
        file[directories + 16..directories + 20].copy_from_slice(&SECTION_RVA.to_le_bytes());
        file[directories + 20..directories + 24].copy_from_slice(&(tree.len() as u32).to_le_bytes());
        let section = optional + optional_size as usize;
        file[section..section + 8].copy_from_slice(b".rsrc\0\0\0");
        file[section + 8..section + 12].copy_from_slice(&(tree.len() as u32).to_le_bytes());
        file[section + 12..section + 16].copy_from_slice(&SECTION_RVA.to_le_bytes());
        file[section + 16..section + 20].copy_from_slice(&(raw_size as u32).to_le_bytes());
        file[section + 20..section + 24].copy_from_slice(&(SECTION_FILE as u32).to_le_bytes());
        file[SECTION_FILE..SECTION_FILE + tree.len()].copy_from_slice(&tree);
        file
    }

    pub fn manifest_text(level: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security><requestedPrivileges>
      <requestedExecutionLevel level="{level}" uiAccess="false"/>
    </requestedPrivileges></security>
  </trustInfo>
</assembly>"#
        )
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use super::testing::*;

    /// `image_with`'s file with a 1 MiB code section first in the file
    /// (the resources moved after it, at the same RVA), the import
    /// directory pointing into the code, and `overlay` bytes after all (an
    /// installer's archive): what each read asked for is kept.
    fn big_program(is64: bool, resources: &[(u32, u32, Vec<u8>)], overlay: usize) -> Vec<u8> {
        const CODE: usize = 1 << 20;
        let small = image_with(is64, resources);
        let pe = 0x40;
        let optional = pe + 24;
        let table = optional + if is64 { 240 } else { 224 };
        let directories = optional + if is64 { 112 } else { 96 };
        let rsrc = small[0x200..].to_vec();
        let mut file = small[..0x200].to_vec();
        file.extend(vec![0xCCu8; CODE]);
        file.extend_from_slice(&rsrc);
        file.extend(vec![0x7Au8; overlay]);
        file[pe + 6..pe + 8].copy_from_slice(&2u16.to_le_bytes());
        file[table + 20..table + 24].copy_from_slice(&((0x200 + CODE) as u32).to_le_bytes());
        let code = table + 40;
        file[code..code + 8].copy_from_slice(b".text\0\0\0");
        file[code + 8..code + 12].copy_from_slice(&(CODE as u32).to_le_bytes());
        file[code + 12..code + 16].copy_from_slice(&0x10_0000u32.to_le_bytes());
        file[code + 16..code + 20].copy_from_slice(&(CODE as u32).to_le_bytes());
        file[code + 20..code + 24].copy_from_slice(&0x200u32.to_le_bytes());
        file[optional + 56..optional + 60].copy_from_slice(&0x20_0000u32.to_le_bytes());
        file[directories + 8..directories + 12].copy_from_slice(&0x10_0010u32.to_le_bytes());
        file
    }

    #[test]
    fn a_program_s_resources_are_read_without_its_other_sections_or_overlay() {
        for is64 in [false, true] {
            let icon = vec![0x42u8; 3000];
            let file = big_program(is64, &[(3, 1, icon.clone()), (RT_MANIFEST, 1, manifest_text("asInvoker").into_bytes())], 4 << 20);
            let mut asked: Vec<(u64, usize)> = Vec::new();
            let mut read = |offset: u64, buffer: &mut [u8]| {
                asked.push((offset, buffer.len()));
                let from = (offset as usize).min(file.len());
                let n = buffer.len().min(file.len() - from);
                buffer[..n].copy_from_slice(&file[from..from + n]);
                n
            };
            let compact = resources_only(file.len() as u64, &mut read).expect("a PE file");
            let image = PeImage::parse(compact.clone()).expect("the copy parses (its imports cleared)");
            assert_eq!(image.is64, is64);
            assert_eq!(find(&image, 3, Some(1)), Some(&icon[..]));
            assert_eq!(execution_level(&manifest(&image).unwrap()), Some(ExecutionLevel::AsInvoker));
            let bytes: usize = asked.iter().map(|&(_, n)| n).sum();
            assert!(bytes < 16 * 1024, "headers and resources only: {asked:?}");
            assert!(compact.len() < 16 * 1024);
            let code = 0x200u64..0x200 + (1 << 20);
            // (The first read takes a page for the headers.)
            assert!(asked.iter().all(|&(at, n)| at + n as u64 <= code.start.max(4096) || at >= code.end), "{asked:?}");
        }
    }

    #[test]
    fn a_file_that_is_not_a_program_has_no_resources_view() {
        let text = b"just some text, longer than a header would be".repeat(10);
        let mut read = |offset: u64, buffer: &mut [u8]| {
            let from = (offset as usize).min(text.len());
            let n = buffer.len().min(text.len() - from);
            buffer[..n].copy_from_slice(&text[from..from + n]);
            n
        };
        assert_eq!(resources_only(text.len() as u64, &mut read), None);
        let mut nothing = |_: u64, _: &mut [u8]| 0;
        assert_eq!(resources_only(0, &mut nothing), None);
        // A PE without resources: its headers, nothing found in them.
        let mut plain = image_with(true, &[]);
        let directories = 0x40 + 24 + 112;
        plain[directories + 16..directories + 24].fill(0);
        let mut read = |offset: u64, buffer: &mut [u8]| {
            let from = (offset as usize).min(plain.len());
            let n = buffer.len().min(plain.len() - from);
            buffer[..n].copy_from_slice(&plain[from..from + n]);
            n
        };
        let compact = resources_only(plain.len() as u64, &mut read).expect("a PE file");
        assert!(names(&PeImage::parse(compact).unwrap(), 3).is_empty());
    }

    #[test]
    fn manifests_and_their_levels_are_read_from_the_resources() {
        for is64 in [false, true] {
            let bytes = image_with(is64, &[(RT_MANIFEST, 1, manifest_text("requireAdministrator").into_bytes())]);
            let image = PeImage::parse(bytes).unwrap();
            assert_eq!(image.is64, is64);
            let text = manifest(&image).expect("a manifest");
            assert_eq!(execution_level(&text), Some(ExecutionLevel::RequireAdministrator));
            assert_eq!(image.execution_level(), Some(ExecutionLevel::RequireAdministrator));
            assert!(image.requests_execution_level());
        }
        let none = PeImage::parse(image_with(false, &[(RT_VERSION, 1, version_block(&[]))])).unwrap();
        assert_eq!(manifest(&none), None);
        assert!(!none.requests_execution_level());
    }

    #[test]
    fn resources_of_a_string_type_are_found_by_its_name() {
        // A COM server keeps its type library as resource 1 of type
        // "TYPELIB" (a string type, not a number): VLC's axvlc.dll (#591).
        let bytes = image_with_types(true, &["TYPELIB"], &[(0x8000_0000, 1, b"MSFT one".to_vec()), (0x8000_0000, 2, b"MSFT two".to_vec()), (RT_VERSION, 1, b"v".to_vec())]);
        let image = PeImage::parse(bytes).unwrap();
        assert_eq!(find_named(&image, "TYPELIB", Some(1)), Some(&b"MSFT one"[..]));
        assert_eq!(find_named(&image, "typelib", Some(2)), Some(&b"MSFT two"[..]), "case ignored");
        assert_eq!(find_named(&image, "TYPELIB", None), Some(&b"MSFT one"[..]), "the first");
        assert_eq!(find_named(&image, "REGISTRY", Some(1)), None);
        assert_eq!(find_named(&image, "TYPELIB", Some(3)), None, "no such resource");
        assert_eq!(find(&image, RT_VERSION, Some(1)), Some(&b"v"[..]), "numbered types still found");
    }

    #[test]
    fn supported_os_entries_are_read_from_the_compatibility_section() {
        // Firefox's, Notepad++'s, VLC's installers: Vista to 10.
        let firefox = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <ms_compatibility:compatibility xmlns:ms_compatibility="urn:schemas-microsoft-com:compatibility.v1">
    <ms_compatibility:application>
      <ms_compatibility:supportedOS Id="{e2011457-1546-43c5-a5fe-008deee3d3f0}"/>
      <ms_compatibility:supportedOS Id="{35138b9a-5d96-4fbd-8e2d-a2440225f93a}"/>
      <ms_compatibility:supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/>
      <ms_compatibility:supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
      <ms_compatibility:supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </ms_compatibility:application>
  </ms_compatibility:compatibility>
</assembly>"#;
        use SupportedOs::*;
        assert_eq!(supported_os(firefox), vec![Vista, Windows7, Windows8, Windows81, Windows10]);
        // Upper-case GUIDs, no braces, single quotes, other attributes;
        // up to 8.1 only.
        let older = r#"<assembly><compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
            <supportedOS Id='{1F676C76-80E1-4239-95BB-83D0F6D0DA78}' /><supportedOS Id="35138b9a-5d96-4fbd-8e2d-a2440225f93a"></supportedOS>
            <maxversiontested Id="10.0.18362.1"/></application></compatibility></assembly>"#;
        assert_eq!(supported_os(older), vec![Windows81, Windows7]);
        assert_eq!(supported_os(older).into_iter().max(), Some(Windows81));
        // IrfanView's installers: a manifest without a compatibility
        // section; one in a comment does not count, nor an unknown GUID.
        assert!(supported_os(&manifest_text("highestAvailable")).is_empty());
        let commented = r#"<assembly><!-- <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/> -->
            <supportedOS Id="{00000000-0000-0000-0000-000000000000}"/><supportedOSes Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></assembly>"#;
        assert!(supported_os(commented).is_empty());
        // From the program file's resources.
        let image = PeImage::parse(image_with(true, &[(RT_MANIFEST, 1, firefox.as_bytes().to_vec())])).unwrap();
        assert_eq!(image.supported_os().into_iter().max(), Some(Windows10));
        let none = PeImage::parse(image_with(true, &[(RT_VERSION, 1, version_block(&[]))])).unwrap();
        assert!(none.supported_os().is_empty());
    }

    #[test]
    fn the_process_manifest_is_resource_one() {
        let bytes = image_with(
            false,
            &[(RT_MANIFEST, 2, manifest_text("asInvoker").into_bytes()), (RT_MANIFEST, 1, manifest_text("highestAvailable").into_bytes())],
        );
        let image = PeImage::parse(bytes).unwrap();
        assert_eq!(image.execution_level(), Some(ExecutionLevel::HighestAvailable));
    }

    #[test]
    fn levels_are_found_however_the_manifest_is_written() {
        assert_eq!(execution_level(&manifest_text("asInvoker")), Some(ExecutionLevel::AsInvoker));
        assert_eq!(execution_level(&manifest_text("HIGHESTAVAILABLE")), Some(ExecutionLevel::HighestAvailable));
        // A namespace prefix, single quotes, spaces around '='.
        let prefixed = "<ms_asmv2:requestedExecutionLevel uiAccess='false' level = 'requireAdministrator' />";
        assert_eq!(execution_level(prefixed), Some(ExecutionLevel::RequireAdministrator));
        // Commented out: not asked for.
        let commented = "<!-- <requestedExecutionLevel level=\"requireAdministrator\"/> --><requestedExecutionLevel level=\"asInvoker\"/>";
        assert_eq!(execution_level(commented), Some(ExecutionLevel::AsInvoker));
        assert_eq!(execution_level("<!-- <requestedExecutionLevel level=\"requireAdministrator\"/> -->"), None);
        // The name in text, or an unknown level, is not a request.
        assert_eq!(execution_level("<description>requestedExecutionLevel level=\"requireAdministrator\"</description>"), None);
        assert_eq!(execution_level("<requestedExecutionLevel level=\"root\"/>"), None);
        // `uiAccess` is not `level`; a `xlevel` attribute neither.
        assert_eq!(execution_level("<requestedExecutionLevel xlevel=\"requireAdministrator\"/>"), None);
        // UTF-16 with its byte-order mark.
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(manifest_text("requireAdministrator").encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(execution_level(&decode_text(&utf16)), Some(ExecutionLevel::RequireAdministrator));
    }

    #[test]
    fn version_strings_are_read() {
        let block = version_block(&[("CompanyName", "Example Ltd"), ("FileDescription", "Example Setup"), ("ProductName", "Example")]);
        let strings = parse_version_strings(&block);
        assert_eq!(
            strings,
            vec![
                ("CompanyName".to_string(), "Example Ltd".to_string()),
                ("FileDescription".to_string(), "Example Setup".to_string()),
                ("ProductName".to_string(), "Example".to_string())
            ]
        );
        let image = PeImage::parse(image_with(false, &[(RT_VERSION, 1, block)])).unwrap();
        assert_eq!(version_strings(&image).len(), 3);
        assert!(parse_version_strings(&[1, 2, 3]).is_empty());
    }

    /// #2969: WiX's bundles give their strings the type "binary", the
    /// length in bytes; they are UTF-16 all the same.
    #[test]
    fn a_version_string_typed_binary_is_still_utf_16() {
        let entry = version_node("ProductName", &wide("Runtime (x64)"), false, &[]);
        let table = version_node("040904B0", &[], true, &[entry]);
        let info = version_node("StringFileInfo", &[], true, &[table]);
        let block = version_node("VS_VERSION_INFO", &[0; 52], false, &[info]);
        assert_eq!(parse_version_strings(&block), vec![("ProductName".to_string(), "Runtime (x64)".to_string())]);
    }

    #[test]
    fn real_installers_ask_for_administrators() {
        // The Notepad++ installer (NSIS) asks for an administrator.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../npp.8.9.9.1.Installer.exe");
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let image = PeImage::parse(bytes).unwrap();
        assert_eq!(image.execution_level(), Some(ExecutionLevel::RequireAdministrator));
    }
}
