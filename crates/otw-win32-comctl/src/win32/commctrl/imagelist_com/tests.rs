//! An image list as an IImageList object (#1865), replayed from Windows
//! (`scripts/windows-oracle/il1865.c`, run 51529322496) for 32- and
//! 64-bit programs: every method called through the object's vtable, as a
//! program calls it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::{x64, x86, Sparse};

/// What Windows printed (x86; x64 printed the same but its pointer size).
const WINDOWS: &str = include_str!("../../testdata/il1865-windows.txt");

const IID_ISTREAM: [u8; 16] = [0x0C, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
/// IIDs: IImageList, IImageList2, IUnknown, IStream, 16 bytes apart; the
/// image list class after them.
const IIDS: u32 = 0x200;
const CLSID: u32 = 0x240;
const OUT: u32 = 0x300;
const OUT2: u32 = 0x310;
const BLOCK: u32 = 0x400;

/// Where the vtable's methods are in these tests (a program's image has
/// each as a thunk).
const METHOD_BASE: u32 = 0x7300_0000;

/// A process of `ptr` bytes' pointers with the methods' entry points.
fn process((mut ctx, mut memory): (ApiContext, Sparse)) -> (ApiContext, Sparse) {
    let mut procs: HashMap<String, u32> = (*ctx.builtin).clone();
    for (index, name) in entry_names().enumerate() {
        procs.insert(name.to_owned(), METHOD_BASE + 16 * index as u32);
    }
    ctx.builtin = std::rc::Rc::new(procs);
    let iids = [INTERFACES[1], INTERFACES[2], INTERFACES[0], IID_ISTREAM];
    for (i, iid) in iids.iter().enumerate() {
        let _ = memory.write_bytes(IIDS + 16 * i as u32, iid);
    }
    let _ = memory.write_bytes(CLSID, &CLSID_IMAGE_LIST);
    (ctx, memory)
}

fn iid(n: u32) -> u32 {
    IIDS + 16 * n
}

/// A program's call of `name` in `dll`, through its import.
fn api(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    if memory.1 == 8 {
        let args = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        let outcome = crate::win32::x64::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0);
        outcome.unwrap_or_else(|| panic!("{name} not handled")).value
    } else {
        crate::win32::nt6::testing::call32(ctx, memory, dll, name, args) as u32
    }
}

/// Method `slot` of the object at `this`, found through its vtable as a
/// program finds it.
fn method(ctx: &ApiContext, memory: &mut Sparse, this: u32, slot: u32, args: &[u32]) -> u32 {
    let p = memory.1;
    let vtable = memory.read_ptr(this).unwrap() as u32;
    let entry = memory.read_ptr(vtable + p * slot).unwrap() as u32;
    let name = ctx.builtin.iter().find(|(_, &at)| at == entry).map(|(name, _)| name.clone()).unwrap_or_else(|| panic!("no method at {entry:#x}"));
    let mut all = vec![this];
    all.extend_from_slice(args);
    api(ctx, memory, "COMCTL32.dll", &name, &all)
}

// The slots (commoncontrols.idl's order).
const QUERY: u32 = 0;
const ADD_REF: u32 = 1;
const RELEASE: u32 = 2;
const ADD: u32 = 3;
const REPLACE_ICON: u32 = 4;
const SET_OVERLAY: u32 = 5;
const REPLACE: u32 = 6;
const ADD_MASKED: u32 = 7;
const REMOVE: u32 = 9;
const GET_ICON: u32 = 10;
const GET_IMAGE_INFO: u32 = 11;
const CLONE: u32 = 14;
const GET_IMAGE_RECT: u32 = 15;
const GET_ICON_SIZE: u32 = 16;
const SET_ICON_SIZE: u32 = 17;
const GET_IMAGE_COUNT: u32 = 18;
const SET_IMAGE_COUNT: u32 = 19;
const SET_BK_COLOR: u32 = 20;
const GET_BK_COLOR: u32 = 21;
const GET_ITEM_FLAGS: u32 = 30;
const GET_OVERLAY: u32 = 31;
const INITIALIZE: u32 = 41;

/// The probe's `refs`: the count AddRef gives, Released again, less one.
fn refs(ctx: &ApiContext, m: &mut Sparse, list: u32) -> u32 {
    let n = method(ctx, m, list, ADD_REF, &[]);
    method(ctx, m, list, RELEASE, &[]);
    n - 1
}

fn shown(m: &mut Sparse, at: u32) -> &'static str {
    match m.read_ptr(at).unwrap() {
        0x5555 => "untouched",
        0 => "NULL",
        _ => "set",
    }
}

fn int(m: &mut Sparse, at: u32) -> i32 {
    m.read_u32(at).unwrap() as i32
}

fn bitmap(ctx: &ApiContext, m: &mut Sparse, w: u32, h: u32) -> u32 {
    api(ctx, m, "GDI32.dll", "CreateBitmap", &[w, h, 1, 32, 0])
}

/// The probe's part `part` (the lines it printed before "done").
fn probe(ctx: &ApiContext, m: &mut Sparse, part: &str) -> Vec<String> {
    let mut lines = vec![format!("pointer {}", m.1), "HIMAGELIST_QueryInterface found ImageList_CoCreateInstance found".to_owned()];
    let h = api(ctx, m, "COMCTL32.dll", "ImageList_Create", &[16, 16, 0x21, 1, 1]);
    lines.push(format!("create: refs {}", refs(ctx, m, h)));
    for (i, name) in ["IImageList", "IImageList2", "IUnknown", "IStream"].iter().enumerate() {
        for through in ["HIMAGELIST_QueryInterface", "QueryInterface"] {
            let _ = m.write_ptr(OUT, 0x5555);
            let hr = if through == "QueryInterface" {
                method(ctx, m, h, QUERY, &[iid(i as u32), OUT])
            } else {
                api(ctx, m, "COMCTL32.dll", "HIMAGELIST_QueryInterface", &[h, iid(i as u32), OUT])
            };
            let p = m.read_ptr(OUT).unwrap() as u32;
            lines.push(format!("{through} {name} hr={hr:08x} same={} null={} refs {}", u8::from(p == h), u8::from(p == 0), refs(ctx, m, h)));
            if hr == 0 {
                method(ctx, m, p, RELEASE, &[]);
            }
        }
    }
    match part {
        "null" => {
            let _ = m.write_ptr(OUT, 0x5555);
            let hr = api(ctx, m, "COMCTL32.dll", "HIMAGELIST_QueryInterface", &[0, iid(0), OUT]);
            lines.push(format!("HIMAGELIST_QueryInterface NULL hr={hr:08x} p={}", shown(m, OUT)));
        }
        "methods" => methods(ctx, m, h, &mut lines),
        "life" => {
            method(ctx, m, h, ADD_REF, &[]);
            lines.push(format!("AddRef: refs {}", refs(ctx, m, h)));
            let ok = api(ctx, m, "COMCTL32.dll", "ImageList_Destroy", &[h]);
            let count = api(ctx, m, "COMCTL32.dll", "ImageList_GetImageCount", &[h]);
            lines.push(format!("Destroy with 2 refs -> {ok} refs {} count {count}", refs(ctx, m, h)));
            lines.push(format!("Release -> {}", method(ctx, m, h, RELEASE, &[])));
            let h2 = api(ctx, m, "COMCTL32.dll", "ImageList_Create", &[16, 16, 0x20, 1, 1]);
            lines.push(format!("Release of a new list -> {}", method(ctx, m, h2, RELEASE, &[])));
            let h2 = api(ctx, m, "COMCTL32.dll", "ImageList_Create", &[16, 16, 0x20, 1, 1]);
            lines.push(format!("Destroy of a new list -> {}", api(ctx, m, "COMCTL32.dll", "ImageList_Destroy", &[h2])));
            lines.push(format!("Destroy(NULL) -> {}", api(ctx, m, "COMCTL32.dll", "ImageList_Destroy", &[0])));
        }
        "system" => {
            let mut p = 0;
            for _ in 0..2 {
                let hr = api(ctx, m, "SHELL32.dll", "SHGetImageList", &[2, iid(0), OUT]);
                p = m.read_ptr(OUT).unwrap() as u32;
                lines.push(format!("SHGetImageList(2) hr={hr:08x} refs {}", refs(ctx, m, p)));
            }
            let r = method(ctx, m, p, RELEASE, &[]);
            lines.push(format!("Release -> {r} refs {}", refs(ctx, m, p)));
            let ok = api(ctx, m, "COMCTL32.dll", "ImageList_Destroy", &[p]);
            lines.push(format!("Destroy of the system list -> {ok} refs {}", refs(ctx, m, p)));
            let hr = api(ctx, m, "SHELL32.dll", "SHGetImageList", &[2, iid(0), OUT]);
            let p = m.read_ptr(OUT).unwrap() as u32;
            let images = api(ctx, m, "COMCTL32.dll", "ImageList_GetImageCount", &[p]);
            lines.push(format!("SHGetImageList(2) again hr={hr:08x} count>0 {}", u8::from(images > 0)));
            let _ = m.write_ptr(OUT2, 0);
            let hr = method(ctx, m, p, GET_ICON, &[0, 1, OUT2]);
            lines.push(format!("its GetIcon(0) hr={hr:08x} icon={}", shown(m, OUT2)));
            let icon = api(ctx, m, "COMCTL32.dll", "ImageList_GetIcon", &[p, 0, 1]);
            lines.push(format!("ImageList_GetIcon(0) {}", if icon != 0 { "set" } else { "NULL" }));
        }
        "cocreate" => {
            let _ = m.write_ptr(OUT, 0x5555);
            let hr = api(ctx, m, "COMCTL32.dll", "ImageList_CoCreateInstance", &[CLSID, 0, iid(0), OUT]);
            lines.push(format!("ImageList_CoCreateInstance hr={hr:08x} p={}", shown(m, OUT)));
            let l = m.read_ptr(OUT).unwrap() as u32;
            lines.push(format!("  refs {}", refs(ctx, m, l)));
            let _ = m.write_u32(OUT2, -7i32 as u32);
            let _ = m.write_u32(OUT2 + 4, -7i32 as u32);
            let hr = method(ctx, m, l, GET_ICON_SIZE, &[OUT2, OUT2 + 4]);
            lines.push(format!("  GetIconSize hr={hr:08x} {}x{}", int(m, OUT2), int(m, OUT2 + 4)));
            let hr = method(ctx, m, l, GET_IMAGE_COUNT, &[OUT2]);
            lines.push(format!("  GetImageCount hr={hr:08x} n={}", int(m, OUT2)));
            method(ctx, m, l, QUERY, &[iid(1), OUT2]);
            let c = m.read_ptr(OUT2).unwrap() as u32;
            let hr = method(ctx, m, c, INITIALIZE, &[20, 20, 0x20, 1, 1]);
            method(ctx, m, l, GET_ICON_SIZE, &[OUT2, OUT2 + 4]);
            lines.push(format!("  IImageList2::Initialize hr={hr:08x} {}x{}", int(m, OUT2), int(m, OUT2 + 4)));
            method(ctx, m, c, RELEASE, &[]);
            lines.push(format!("  Release -> {}", method(ctx, m, l, RELEASE, &[])));
            let _ = m.write_ptr(OUT, 0x5555);
            let hr = api(ctx, m, "COMCTL32.dll", "ImageList_CoCreateInstance", &[iid(3), 0, iid(0), OUT]);
            lines.push(format!("ImageList_CoCreateInstance other class hr={hr:08x} p={}", shown(m, OUT)));
            let _ = m.write_ptr(OUT, 0x5555);
            let hr = api(ctx, m, "COMCTL32.dll", "ImageList_CoCreateInstance", &[CLSID, 0, iid(3), OUT]);
            lines.push(format!("ImageList_CoCreateInstance IStream hr={hr:08x} p={}", shown(m, OUT)));
        }
        _ => unreachable!(),
    }
    lines
}

/// The probe's "methods" part: each method of a 16 x 16 list.
fn methods(ctx: &ApiContext, m: &mut Sparse, l: u32, lines: &mut Vec<String>) {
    let count = |m: &mut Sparse| {
        method(ctx, m, l, GET_IMAGE_COUNT, &[OUT2]);
        int(m, OUT2)
    };
    let _ = m.write_u32(OUT2, -7i32 as u32);
    let hr = method(ctx, m, l, GET_IMAGE_COUNT, &[OUT2]);
    lines.push(format!("GetImageCount hr={hr:08x} n={}", int(m, OUT2)));
    let hr = method(ctx, m, l, SET_IMAGE_COUNT, &[3]);
    let n = count(m);
    lines.push(format!("SetImageCount(3) hr={hr:08x} n={n} api={}", api(ctx, m, "COMCTL32.dll", "ImageList_GetImageCount", &[l])));
    let hr = method(ctx, m, l, GET_ICON_SIZE, &[OUT2, OUT2 + 4]);
    lines.push(format!("GetIconSize hr={hr:08x} {}x{}", int(m, OUT2), int(m, OUT2 + 4)));
    let _ = m.write_u32(OUT2, 0x1234);
    let hr = method(ctx, m, l, SET_BK_COLOR, &[0x030201, OUT2]);
    lines.push(format!("SetBkColor hr={hr:08x} old={:08x}", int(m, OUT2)));
    let _ = m.write_u32(OUT2, 0x1234);
    let hr = method(ctx, m, l, GET_BK_COLOR, &[OUT2]);
    lines.push(format!("GetBkColor hr={hr:08x} {:08x} api={:08x}", int(m, OUT2), api(ctx, m, "COMCTL32.dll", "ImageList_GetBkColor", &[l])));
    let wide = bitmap(ctx, m, 32, 16);
    let _ = m.write_u32(OUT, -7i32 as u32);
    let hr = method(ctx, m, l, ADD, &[wide, 0, OUT]);
    let n = count(m);
    lines.push(format!("Add(32x16) hr={hr:08x} i={} n={n}", int(m, OUT)));
    let square = bitmap(ctx, m, 16, 16);
    let hr = method(ctx, m, l, ADD_MASKED, &[square, 0xFF00FF, OUT]);
    lines.push(format!("AddMasked hr={hr:08x} i={}", int(m, OUT)));
    let hr = method(ctx, m, l, REPLACE, &[0, square, 0]);
    lines.push(format!("Replace(0) hr={hr:08x}"));
    let hr = method(ctx, m, l, REPLACE, &[99, square, 0]);
    lines.push(format!("Replace(99) hr={hr:08x}"));
    let _ = m.write_ptr(OUT, 0x5555);
    let hr = method(ctx, m, l, GET_ICON, &[0, 0, OUT]);
    lines.push(format!("GetIcon(0) hr={hr:08x} icon={}", shown(m, OUT)));
    let icon = m.read_ptr(OUT).unwrap() as u32;
    let hr = method(ctx, m, l, REPLACE_ICON, &[u32::MAX, icon, OUT2]);
    lines.push(format!("ReplaceIcon(-1) hr={hr:08x} i={}", int(m, OUT2)));
    let hr = method(ctx, m, l, REPLACE_ICON, &[0, icon, OUT2]);
    lines.push(format!("ReplaceIcon(0) hr={hr:08x} i={}", int(m, OUT2)));
    let _ = m.write_ptr(OUT, 0x5555);
    let hr = method(ctx, m, l, GET_ICON, &[99, 0, OUT]);
    lines.push(format!("GetIcon(99) hr={hr:08x} icon={}", shown(m, OUT)));
    // IMAGEINFO: the two bitmaps pointer-sized, two ints, the rectangle.
    let p = m.1;
    let _ = m.write_bytes(BLOCK, &[0xAB; 40]);
    let hr = method(ctx, m, l, GET_IMAGE_INFO, &[1, BLOCK]);
    let rect: Vec<i32> = (0..4).map(|i| int(m, BLOCK + 2 * p + 8 + 4 * i)).collect();
    let (image, mask) = (shown(m, BLOCK), shown(m, BLOCK + p));
    lines.push(format!("GetImageInfo(1) hr={hr:08x} rc={},{},{},{} image={image} mask={mask}", rect[0], rect[1], rect[2], rect[3]));
    let hr = method(ctx, m, l, GET_IMAGE_INFO, &[99, BLOCK]);
    lines.push(format!("GetImageInfo(99) hr={hr:08x}"));
    let hr = method(ctx, m, l, GET_IMAGE_RECT, &[1, BLOCK]);
    let rect: Vec<i32> = (0..4).map(|i| int(m, BLOCK + 4 * i)).collect();
    lines.push(format!("GetImageRect(1) hr={hr:08x} rc={},{},{},{}", rect[0], rect[1], rect[2], rect[3]));
    let hr = method(ctx, m, l, GET_IMAGE_RECT, &[99, BLOCK]);
    lines.push(format!("GetImageRect(99) hr={hr:08x}"));
    let hr = method(ctx, m, l, SET_OVERLAY, &[1, 1]);
    lines.push(format!("SetOverlayImage(1, 1) hr={hr:08x}"));
    for overlay in [1, 2] {
        let _ = m.write_u32(OUT2, -7i32 as u32);
        let hr = method(ctx, m, l, GET_OVERLAY, &[overlay, OUT2]);
        lines.push(format!("GetOverlayImage({overlay}) hr={hr:08x} i={}", int(m, OUT2)));
    }
    let _ = m.write_u32(OUT2, 0x5555);
    let hr = method(ctx, m, l, GET_ITEM_FLAGS, &[0, OUT2]);
    lines.push(format!("GetItemFlags(0) hr={hr:08x} flags={:08x}", int(m, OUT2)));
    let _ = m.write_ptr(OUT, 0);
    let hr = method(ctx, m, l, CLONE, &[iid(0), OUT]);
    let c = m.read_ptr(OUT).unwrap() as u32;
    method(ctx, m, c, GET_IMAGE_COUNT, &[OUT2]);
    let n = int(m, OUT2);
    lines.push(format!("Clone hr={hr:08x} other={} n={n} refs {}", u8::from(c != 0 && c != l), refs(ctx, m, c)));
    lines.push(format!("Clone Release -> {}", method(ctx, m, c, RELEASE, &[])));
    let hr = method(ctx, m, l, REMOVE, &[99]);
    lines.push(format!("Remove(99) hr={hr:08x}"));
    let hr = method(ctx, m, l, REMOVE, &[0]);
    let n = count(m);
    lines.push(format!("Remove(0) hr={hr:08x} n={n}"));
    let hr = method(ctx, m, l, SET_ICON_SIZE, &[24, 24]);
    let n = count(m);
    method(ctx, m, l, GET_ICON_SIZE, &[OUT2, OUT2 + 4]);
    lines.push(format!("SetIconSize(24) hr={hr:08x} n={n} {}x{}", int(m, OUT2), int(m, OUT2 + 4)));
    let hr = method(ctx, m, l, REMOVE, &[u32::MAX]);
    let n = count(m);
    lines.push(format!("Remove(-1) hr={hr:08x} n={n}"));
    let hr = method(ctx, m, l, GET_ICON, &[0, 0, OUT]);
    lines.push(format!("GetIcon(0) of none hr={hr:08x}"));
}

/// Windows' lines of each part, as OTW is to print them: the pointer size
/// the process's, and IMAGEINFO without the list's bitmaps, which OTW's
/// image lists do not have.
fn windows(part: usize, pointer: u32) -> Vec<String> {
    let parts: Vec<&str> = WINDOWS.split("exit=0\n").collect();
    parts[part]
        .lines()
        .filter(|line| *line != "done")
        .map(|line| if line.starts_with("pointer ") { format!("pointer {pointer}") } else { line.replace("image=set mask=set", "image=NULL mask=NULL") })
        .collect()
}

fn as_on_windows(made: (ApiContext, Sparse)) {
    let (ctx, mut memory) = process(made);
    for (index, part) in ["methods", "life", "system", "cocreate", "null"].iter().enumerate() {
        let ours = probe(&ctx, &mut memory, part);
        assert_eq!(ours, windows(index, memory.1), "the {part} part");
    }
}

#[test]
fn a_32_bit_programs_image_lists_are_iimagelist_objects_as_on_windows() {
    as_on_windows(x86());
}

#[test]
fn a_64_bit_programs_image_lists_are_iimagelist_objects_as_on_windows() {
    as_on_windows(x64());
}

/// The HIMAGELIST is the object: its first field the vtable, of every
/// method in commoncontrols.idl's order; ImageList_* take the same value.
#[test]
fn the_handle_is_an_object_whose_vtable_holds_the_methods_in_order() {
    for made in [x86(), x64()] {
        let (ctx, mut m) = process(made);
        let p = m.1;
        let list = api(&ctx, &mut m, "COMCTL32.dll", "ImageList_Create", &[32, 32, 0x21, 1, 1]);
        let vtable = m.read_ptr(list).unwrap() as u32;
        for (slot, name) in entry_names().enumerate() {
            assert_eq!(m.read_ptr(vtable + p * slot as u32).unwrap() as u32, ctx.builtin_proc(name), "slot {slot} ({name})");
        }
        assert_eq!(entry_names().count(), 44, "IUnknown's 3, IImageList's 29, IImageList2's 12");
        let other = api(&ctx, &mut m, "COMCTL32.dll", "ImageList_Create", &[16, 16, 0x21, 1, 1]);
        assert_eq!(m.read_ptr(other).unwrap() as u32, vtable, "one vtable for all");
        method(&ctx, &mut m, list, GET_ICON_SIZE, &[OUT2, OUT2 + 4]);
        assert_eq!((int(&mut m, OUT2), int(&mut m, OUT2 + 4)), (32, 32));
    }
}

/// Inno Setup 6's setup (Git for Windows' installer) as it builds its
/// wizard (#1865): SHGetStockIconInfo(SIID_ERROR, SHGSI_SYSICONINDEX),
/// SHGetImageList(SHIL_EXTRALARGE, IID_IImageList), then
/// ImageList_GetIcon(list, that index, ILD_TRANSPARENT). With no index
/// (-1) and no images it had no icon, and stopped.
#[test]
fn inno_setups_stock_icon_is_in_the_system_image_list() {
    for made in [x86(), x64()] {
        let (ctx, mut m) = process(made);
        let p = m.1;
        let info = BLOCK;
        let _ = m.write_u32(info, if p == 8 { 0x218 } else { 0x214 });
        assert_eq!(api(&ctx, &mut m, "SHELL32.dll", "SHGetStockIconInfo", &[80, 0x4000, info]), 0);
        let index = m.read_u32(info + 2 * p).unwrap();
        assert_ne!(index, u32::MAX, "an index");
        assert_eq!(api(&ctx, &mut m, "SHELL32.dll", "SHGetImageList", &[2, iid(0), OUT]), 0);
        let list = m.read_ptr(OUT).unwrap() as u32;
        let icon = api(&ctx, &mut m, "COMCTL32.dll", "ImageList_GetIcon", &[list, index, 1]);
        assert_ne!(icon, 0, "its icon");
        let _ = m.write_u32(OUT2, 0);
        assert_eq!(method(&ctx, &mut m, list, GET_ICON_SIZE, &[OUT2, OUT2 + 4]), 0);
        let _ = m.write_u32(OUT2, 0);
        assert_eq!(method(&ctx, &mut m, list, GET_ICON_SIZE, &[OUT2, OUT2 + 4]), 0);
        assert_eq!((int(&mut m, OUT2), int(&mut m, OUT2 + 4)), (48, 48));
        assert_eq!(method(&ctx, &mut m, list, GET_IMAGE_COUNT, &[OUT2]), 0);
        assert_eq!(method(&ctx, &mut m, list, RELEASE, &[]), 2, "the shell's two stay");
        assert_eq!(api(&ctx, &mut m, "COMCTL32.dll", "ImageList_GetIconSize", &[list, OUT2, OUT2 + 4]), 1, "still a list");
    }
}
