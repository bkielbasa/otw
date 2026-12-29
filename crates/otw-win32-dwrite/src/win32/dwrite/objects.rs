//! OTW's DirectWrite objects in the program's memory, the font sets behind them, font tables handed out, and small writers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if let Some(&table) = ctx.shared.borrow().ext.get::<State>().vtables.get(&kind) {
        return table;
    }
    let names: Vec<String> = UNKNOWN.iter().chain(methods(kind)).map(|m| format!("{}{m}", prefix(kind))).collect();
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let thunk = ctx.builtin_proc(name);
        // A 32-bit FLOAT getter's result goes on the x87 stack: its entry
        // is machine code that puts it there (`native32`).
        let entry = if size == 4 && thunk != 0 && float_result(name) {
            crate::win32::native::address(ctx, memory, "DWrite.dll", name, || Some(thunk)).unwrap_or(thunk)
        } else {
            thunk
        };
        let _ = memory.write_ptr(table + size * index as u32, u64::from(entry));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().vtables.insert(kind, table);
    table
}

/// A new object of set `set`.
pub(super) fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, object: Object) -> u32 {
    let kind = object.kind();
    let table = vtable(ctx, memory, kind);
    let va = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    let _ = memory.write_bytes(va, &[0; 16]);
    let _ = memory.write_ptr(va, u64::from(table));
    ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(va, (object, 1, set));
    va
}

/// The one object of its kind in set `set` (the factory, a set's
/// collection, the local loader).
pub(super) fn singleton(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, object: Object) -> u32 {
    let kind = object.kind();
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().singletons.get(&(kind, set)) {
        return va;
    }
    let va = new_object(ctx, memory, set, object);
    ctx.shared.borrow_mut().ext.get_mut::<State>().singletons.insert((kind, set), va);
    va
}

/// The families a collection object lists: their numbers in the set's
/// database, in the object's order, and how many of the database's it
/// has seen.
#[derive(Default)]
pub(super) struct Listing {
    families: Vec<usize>,
    seen: usize,
}

/// The collection of set `set`. When a font it lists was removed since,
/// it is a new object without that family, and the old one keeps its
/// numbers for whoever holds it (#2475), as a collection of Windows
/// stays as it was made.
pub(super) fn collection_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize) -> u32 {
    let collection = singleton(ctx, memory, set, Object::Collection);
    let db = db_of(ctx, set);
    if listed_families(ctx, collection, &db).iter().all(|&family| db.has_family(family)) {
        return collection;
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().singletons.remove(&(Kind::Collection, set));
    singleton(ctx, memory, set, Object::Collection)
}

/// The families of the collection object `this`, by their index in it:
/// those the database had when it was first asked, then those that came
/// since. One that has gone since keeps its place (`has_family`).
pub(super) fn listed_families(ctx: &ApiContext, this: u32, db: &FontDb) -> Vec<usize> {
    let mut shared = ctx.shared.borrow_mut();
    let listing = shared.ext.get_mut::<State>().collections.entry(this).or_default();
    let new = listing.seen.min(db.families.len())..db.families.len();
    listing.families.extend(new.filter(|&family| db.has_family(family)));
    listing.seen = db.families.len();
    listing.families.clone()
}

pub(super) fn face_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, face: usize, simulations: u32) -> u32 {
    instance_object(ctx, memory, set, face, simulations, Vec::new())
}

/// The Windows family the object `this` (a font list, a font, a face or
/// a face reference of a stand-in) was taken from (`State::named`).
pub(super) fn named(ctx: &ApiContext, this: u32) -> Option<usize> {
    ctx.shared.borrow().ext.get::<State>().named.get(&this).copied()
}

/// `object`, noted as taken from the Windows family `family`, if any.
pub(super) fn note_named(ctx: &ApiContext, object: u32, family: Option<usize>) -> u32 {
    if let Some(family) = family {
        ctx.shared.borrow_mut().ext.get_mut::<State>().named.insert(object, family);
    }
    object
}

/// A font of family `family`: when `face` stands in for that family, the
/// font, and what is made of it, says it is of that family (#2763).
pub(super) fn font_of_family(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, face: usize, family: Option<usize>) -> u32 {
    let db = db_of(ctx, set);
    let family = family.filter(|&f| db.windows_names(face).contains(&db.families[f].name));
    let font = new_object(ctx, memory, set, Object::Font(face));
    note_named(ctx, font, family)
}

/// The face of a variable font's instance at axis values `values` (user
/// units, one per axis; none, or the defaults: its default instance).
pub(super) fn instance_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, face: usize, simulations: u32, values: Vec<f32>) -> u32 {
    named_instance(ctx, memory, set, face, simulations, values, None)
}

/// [`instance_object`] of a stand-in taken from the Windows family
/// `family`: a face of its own, as that family's font is on Windows.
pub(super) fn named_instance(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, face: usize, simulations: u32, values: Vec<f32>, family: Option<usize>) -> u32 {
    let (face, values) = canonical(ctx, set, face, values);
    let key = (set, face, simulations, values.iter().map(|v| v.to_bits()).collect::<Vec<u32>>(), family);
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().faces.get(&key) {
        return va;
    }
    let va = new_object(ctx, memory, set, Object::Face(face, simulations));
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().faces.insert(key, va);
    if !values.is_empty() {
        shared.ext.get_mut::<State>().instances.insert(va, values);
    }
    drop(shared);
    note_named(ctx, va, family)
}

/// A face reference to a variable font's instance at `values`.
pub(super) fn reference_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, face: usize, simulations: u32, values: Vec<f32>) -> u32 {
    let (face, values) = canonical(ctx, set, face, values);
    let va = new_object(ctx, memory, set, Object::Reference(face, simulations));
    if !values.is_empty() {
        ctx.shared.borrow_mut().ext.get_mut::<State>().instances.insert(va, values);
    }
    va
}

/// A face and axis values as an instance keeps them: the values none
/// when they are the font's defaults (none asked for: the face's own
/// named instance's), and the face the named instance's at them, else
/// the font's default one (#392), so that a face made from a resource
/// at Bold's values is the collection's Bold.
pub(super) fn canonical(ctx: &ApiContext, set: usize, face: usize, values: Vec<f32>) -> (usize, Vec<f32>) {
    let db = db_of(ctx, set);
    let values = if values.is_empty() { db.faces[face].instance.clone() } else { values };
    if values.is_empty() {
        return (face, values);
    }
    // From `fvar` alone (#1993: Firefox's CreateFontFace of each of Noto
    // Emoji's named instances read its 2 MB whole).
    let defaults: Vec<f32> = axes_of(ctx, &db, face).iter().map(|a| a.default).collect();
    let values = if values == defaults { Vec::new() } else { values };
    (db.instance_face(face, &values), values)
}

/// The description of a face object's font at its instance: the
/// collection's face, or at axis values no named instance has, its
/// font-wide metrics varied there (`MVAR`, #392).
pub(super) fn described(ctx: &ApiContext, db: &FontDb, object: u32, face: usize) -> fonts::Face {
    let values = ctx.shared.borrow().ext.get::<State>().instances.get(&object).cloned();
    let info = &db.faces[face];
    match values {
        Some(values) if values != info.instance => {
            let data = face_data(ctx, db, face);
            fonts::vary(info, &data.data, &data.tables, &values)
        }
        _ => info.clone(),
    }
}

/// What `MVAR` changes the font-wide value `tag` by at `coords`.
pub(super) fn metric_delta(data: &fonts::FaceData, coords: &[f32], tag: &[u8; 4]) -> i32 {
    data.table(b"MVAR").map_or(0, |mvar| crate::win32::fontvar::metric_delta(mvar, tag, coords).round() as i32)
}

/// The named values `STAT` has for axis `axis` (of `fvar`'s order).
pub(super) fn axis_value_names(data: &fonts::FaceData, axis: u32) -> Vec<crate::win32::fontvar::AxisValue> {
    let Some(tag) = data.axes().get(axis as usize).map(|a| a.tag) else { return Vec::new() };
    data.table(b"STAT").map(crate::win32::fontvar::axis_values).unwrap_or_default().into_iter().filter(|v| v.tag == tag).collect()
}

/// The axis values of a face or face reference: its instance's, else
/// its font's defaults (none for a font that does not vary).
pub(super) fn axis_values(ctx: &ApiContext, object: u32, data: &fonts::FaceData) -> Vec<f32> {
    match ctx.shared.borrow().ext.get::<State>().instances.get(&object) {
        Some(values) => values.clone(),
        None => data.axes().iter().map(|a| a.default).collect(),
    }
}

/// The normalized coordinates a face's glyphs are drawn at: none for
/// its font's default instance (a font's: its named instance's).
pub(super) fn coords_of(ctx: &ApiContext, object: u32, data: &fonts::FaceData) -> Vec<f32> {
    match ctx.shared.borrow().ext.get::<State>().instances.get(&object) {
        Some(values) => data.normalize(values),
        None => data.coords.clone(),
    }
}

/// A DWRITE_FONT_AXIS_TAG: the tag's four characters, the first in the
/// low byte.
pub(super) fn axis_tag(tag: [u8; 4]) -> u32 {
    u32::from_le_bytes(tag)
}

/// The axis values a program asks for (`count` DWRITE_FONT_AXIS_VALUEs:
/// a tag and a FLOAT) over the font's defaults, each in its axis's
/// range; tags of no axis are left out.
pub(super) fn asked_values(memory: &mut dyn GuestMemory, at: u64, count: u32, axes: &[fonts::Axis]) -> Vec<f32> {
    let mut values: Vec<f32> = axes.iter().map(|a| a.default).collect();
    if at == 0 || axes.is_empty() {
        return values;
    }
    let bytes = memory.read_bytes_at(at, count.min(256) as usize * 8).unwrap_or_default();
    for pair in bytes.chunks_exact(8) {
        let tag = u32::from_le_bytes([pair[0], pair[1], pair[2], pair[3]]);
        let value = f32::from_le_bytes([pair[4], pair[5], pair[6], pair[7]]);
        if let Some(i) = axes.iter().position(|a| axis_tag(a.tag) == tag) {
            if value.is_finite() {
                values[i] = value.clamp(axes[i].min, axes[i].max);
            }
        }
    }
    values
}

/// Whether two faces or references are of the same instance.
pub(super) fn same_instance(ctx: &ApiContext, a: u32, b: u32) -> bool {
    let shared = ctx.shared.borrow();
    shared.ext.get::<State>().instances.get(&a) == shared.ext.get::<State>().instances.get(&b)
}

/// The fonts of set `set`.
pub(super) fn db_of(ctx: &ApiContext, set: usize) -> Db {
    match set.checked_sub(1).and_then(|i| ctx.shared.borrow().ext.get::<State>().sets.get(i).map(|s| s.db.clone())) {
        Some(db) => Db::Custom(db),
        None => Db::System,
    }
}

/// Where file `file` of set `set` came from.
pub(super) fn origin(ctx: &ApiContext, set: usize, file: usize) -> Origin {
    set.checked_sub(1)
        .and_then(|i| ctx.shared.borrow().ext.get::<State>().sets.get(i).and_then(|s| s.origins.get(file).cloned()))
        .unwrap_or(Origin::Local)
}

/// A new set of these files (name, bytes, origin): its number.
pub(super) fn add_set(ctx: &ApiContext, files: Vec<(String, std::sync::Arc<Vec<u8>>, Origin)>) -> usize {
    let origins = files.iter().map(|f| f.2.clone()).collect();
    let db = FontDb::from_bytes(files.into_iter().map(|(name, data, _)| (name, data)).collect());
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().sets.push(Set { db: std::sync::Arc::new(db), origins });
    shared.ext.get_mut::<State>().sets.len()
}

/// Table `tag` of `face`: the table alone, not the face's whole file
/// (#1993), a read done without the process's lock (#110).
pub(super) fn table_of(ctx: &ApiContext, db: &FontDb, face: usize, tag: &[u8; 4]) -> Option<fonts::Table> {
    db.cached_table(face, tag).unwrap_or_else(|| crate::win32::slow::blocking(ctx, || db.table(face, tag)))
}

/// The `fvar` axes of `face`, from that table alone.
pub(super) fn axes_of(ctx: &ApiContext, db: &FontDb, face: usize) -> Vec<fonts::Axis> {
    table_of(ctx, db, face, b"fvar").map(|(_, fvar)| crate::win32::fontvar::axes(&fvar)).unwrap_or_default()
}

/// A program's own font file (CreateFontFileReference of a file outside
/// the fonts folder): read once for every process while its size and
/// write time stay (#1993: each of Firefox's six processes read its
/// bundled Twemoji Mozilla, 1.5 MB, again).
pub(super) fn program_font(host: &std::path::Path) -> Option<std::sync::Arc<Vec<u8>>> {
    type Read = std::collections::HashMap<std::path::PathBuf, ((u64, Option<std::time::SystemTime>), std::sync::Arc<Vec<u8>>)>;
    static READ: std::sync::OnceLock<std::sync::Mutex<Read>> = std::sync::OnceLock::new();
    let metadata = std::fs::metadata(host).ok()?;
    let stamp = (metadata.len(), metadata.modified().ok());
    let read = READ.get_or_init(Default::default);
    if let Some((was, bytes)) = read.lock().expect("program fonts").get(host) {
        if *was == stamp {
            return Some(bytes.clone());
        }
    }
    let bytes = std::sync::Arc::new(std::fs::read(host).ok()?);
    read.lock().expect("program fonts").insert(host.to_path_buf(), (stamp, bytes.clone()));
    Some(bytes)
}

/// A face's tables, cmap and metrics. On a face's first use (by any
/// process: the font cache is shared, and locked on its own) its file is
/// read and parsed, slow work done without the process's lock (#110).
pub(super) fn face_data(ctx: &ApiContext, db: &FontDb, face: usize) -> std::sync::Arc<fonts::FaceData> {
    db.cached_face_data(face).unwrap_or_else(|| crate::win32::slow::blocking(ctx, || db.face_data(face)))
}

/// The `name` table of a face that stands in for Windows families, with
/// their names added (`fonts::name_table_with_families`): a face of the
/// system's set, and one of a set made of a system font's file that the
/// program read itself. Chromium finds "Consolas" in the system
/// collection, loads the family's file through its own font file loader
/// and keeps the font only if its `name` table says "Consolas" (#2364).
/// None for any other face: its table is handed out as it is.
fn windows_name_table(ctx: &ApiContext, set: usize, db: &FontDb, face: usize, table: &[u8]) -> Option<Vec<u8>> {
    let system = fonts::db();
    let stand_in = if set == SYSTEM {
        face
    } else {
        let info = db.faces.get(face)?;
        let bytes = db.file_data(info.file);
        crate::win32::slow::blocking(ctx, || system.face_of_bytes(&bytes, info.index))?
    };
    fonts::name_table_with_families(table, &system.windows_names(stand_in))
}

/// Font table `tag` of `face` in guest memory: (address, length), or None
/// when the face has no such table. Copied once per process and font-file
/// place (faces of a collection share tables), then handed out again.
pub(super) fn font_table(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, db: &FontDb, face: usize, tag: &[u8; 4]) -> Option<(u32, u32)> {
    let (at, table) = table_of(ctx, db, face, tag)?;
    let named = if tag == b"name" { windows_name_table(ctx, set, db, face, &table) } else { None };
    let table = named.as_deref().unwrap_or(table.as_slice());
    let key = (set, db.faces[face].file, at, table.len());
    if let Some(&copied) = ctx.shared.borrow().ext.get::<State>().tables.get(&key) {
        return Some(copied);
    }
    let block = ctx.shared.borrow_mut().heap.alloc((table.len() as u32).max(1)).unwrap_or(0);
    if block == 0 {
        return None;
    }
    let _ = memory.write_bytes(block, table);
    ctx.shared.borrow_mut().ext.get_mut::<State>().tables.insert(key, (block, table.len() as u32));
    Some((block, table.len() as u32))
}

/// An object of OTW's and the set it is of.
pub(super) fn object_in(ctx: &ApiContext, va: u64) -> Option<(Object, usize)> {
    let va = u32::try_from(va).ok()?;
    ctx.shared.borrow().ext.get::<State>().objects.get(&va).map(|(o, _, set)| (o.clone(), *set))
}

/// The program's out pointers and buffers at their whole addresses: a
/// 64-bit program's heap and stack may be above 4 GiB (#1690). OTW's
/// objects (`value`) are below 4 GiB.
pub(super) fn put_ptr(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    if at != 0 {
        crate::win32::nt6::typeinfo::write_ptr(memory, at, u64::from(value));
    }
}

pub(super) fn put32(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    if at != 0 {
        let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    }
}

pub(super) fn put64(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    if at != 0 {
        let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    }
}

/// `units` and a terminating NUL written at `at`.
pub(super) fn put_wide(memory: &mut dyn GuestMemory, at: u64, units: &[u16]) {
    let bytes: Vec<u8> = units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(at, &bytes);
}

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}
