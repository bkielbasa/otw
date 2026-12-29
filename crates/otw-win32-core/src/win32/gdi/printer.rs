//! The one printer OTW has, "OTW PDF" (#644, a first step of #27): what a
//! program needs to find it and lay a page out for it. WINSPOOL's
//! GetDefaultPrinter names it, OpenPrinter opens it, DocumentProperties
//! gives and takes its DEVMODE (paper and orientation), CreateDC and
//! CreateIC make a DC whose GetDeviceCaps answers as a 300 dpi raster
//! printer's would (the page, its printable part, the resolution). It
//! prints nothing yet: StartDoc still fails, so a program says it could
//! not print rather than believing it did.
//!
//! IrfanView opens its Print Preview only with a printer it can open and
//! ask for its page (#644).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// The printer's name.
pub const NAME: &str = "OTW PDF";
/// Its resolution, both ways (dots per inch).
pub const DPI: i32 = 300;
/// The handle OpenPrinter gives (any nonzero value would do).
pub const HANDLE: u32 = 0x5052_4E00;

/// DEVMODE's paper sizes (DMPAPER_*) this printer has.
pub const DMPAPER_LETTER: u16 = 1;
pub const DMPAPER_LEGAL: u16 = 5;
pub const DMPAPER_A3: u16 = 8;
pub const DMPAPER_A4: u16 = 9;
pub const DMPAPER_A5: u16 = 11;

/// dmFields bits.
pub const DM_ORIENTATION: u32 = 0x1;
pub const DM_PAPERSIZE: u32 = 0x2;
pub const DM_COPIES: u32 = 0x100;
pub const DM_PRINTQUALITY: u32 = 0x400;
pub const DM_COLOR: u32 = 0x800;
pub const DM_YRESOLUTION: u32 = 0x2000;
pub const DM_FORMNAME: u32 = 0x10000;

/// What the printer's DEVMODE has: its dmFields and dmSpecVersion.
const DEVMODE_FIELDS: u32 = DM_ORIENTATION | DM_PAPERSIZE | DM_COPIES | DM_PRINTQUALITY | DM_COLOR | DM_YRESOLUTION | DM_FORMNAME;
const SPEC_VERSION: u16 = 0x0401;

/// DocumentProperties' modes.
pub const DM_OUT_BUFFER: u32 = 2;
pub const DM_IN_BUFFER: u32 = 8;

/// DEVMODEW's and DEVMODEA's sizes (no driver data).
pub const DEVMODEW_SIZE: u32 = 220;
pub const DEVMODEA_SIZE: u32 = 156;

/// The page a DEVMODE asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub paper: u16,
    pub landscape: bool,
}

impl Default for Page {
    fn default() -> Self {
        Self { paper: DMPAPER_A4, landscape: false }
    }
}

impl Page {
    /// The paper (portrait) in tenths of a millimetre, its form's name;
    /// a paper this printer has not is A4.
    fn paper(&self) -> ((i32, i32), &'static str) {
        match self.paper {
            DMPAPER_LETTER => ((2159, 2794), "Letter"),
            DMPAPER_LEGAL => ((2159, 3556), "Legal"),
            DMPAPER_A3 => ((2970, 4200), "A3"),
            DMPAPER_A5 => ((1480, 2100), "A5"),
            _ => ((2100, 2970), "A4"),
        }
    }

    /// The paper's name.
    pub fn form(&self) -> &'static str {
        self.paper().1
    }

    /// The page in tenths of a millimetre, turned for landscape.
    pub fn size_mm10(&self) -> (i32, i32) {
        let (w, h) = self.paper().0;
        if self.landscape {
            (h, w)
        } else {
            (w, h)
        }
    }

    /// The page in dots. A PDF printer prints to the edge: the printable
    /// part is the whole page.
    pub fn size_dots(&self) -> (i32, i32) {
        let (w, h) = self.size_mm10();
        (w * DPI / 254, h * DPI / 254)
    }

    /// GetDeviceCaps(index) on the printer's DC, for what differs from
    /// the display's.
    pub fn caps(&self, index: u32) -> Option<i32> {
        let (mm_w, mm_h) = self.size_mm10();
        let (w, h) = self.size_dots();
        Some(match index {
            2 => 2, // TECHNOLOGY: DT_RASPRINTER
            4 => mm_w / 10,
            6 => mm_h / 10,
            8 | 110 => w, // HORZRES, PHYSICALWIDTH
            10 | 111 => h,
            12 => 24, // BITSPIXEL
            88 | 90 => DPI,
            112..=115 => 0, // PHYSICALOFFSETX/Y, SCALINGFACTORX/Y
            _ => return None,
        })
    }
}

/// Whether `name` is this printer's.
pub fn is_printer(name: &str) -> bool {
    name.eq_ignore_ascii_case(NAME)
}

/// Where a DEVMODE's fields after the device name start (it is 32 WCHARs
/// or 32 bytes).
fn fields_at(wide: bool) -> u64 {
    if wide {
        64
    } else {
        32
    }
}

/// Whether the DEVMODE at `va` is a DEVMODEW: its dmSize says so (220;
/// a DEVMODEA has its dmCollate there, 0 or 1). Every address here is
/// whole: a 64-bit program's DEVMODE above 4 GiB was read at its low
/// half (#2126).
pub fn is_wide(memory: &mut dyn GuestMemory, va: u64) -> bool {
    read_u16(memory, va + 68) == DEVMODEW_SIZE as u16
}

fn read_u16(memory: &mut dyn GuestMemory, va: u64) -> u16 {
    memory.read_u16_at(va).unwrap_or(0)
}

/// The page a DEVMODE asks for: `base`'s, its orientation and paper
/// where dmFields has them.
pub fn read_devmode(memory: &mut dyn GuestMemory, va: u64, wide: bool, base: Page) -> Page {
    let at = fields_at(wide);
    let fields = memory.read_u32_at(va + at + 8).unwrap_or(0);
    let mut page = base;
    if fields & DM_ORIENTATION != 0 {
        page.landscape = read_u16(memory, va + at + 12) == 2;
    }
    if fields & DM_PAPERSIZE != 0 {
        page.paper = read_u16(memory, va + at + 14);
    }
    page
}

/// Write the printer's DEVMODE (W or A) for `page`.
pub fn write_devmode(memory: &mut dyn GuestMemory, va: u64, wide: bool, page: Page) {
    let size = if wide { DEVMODEW_SIZE } else { DEVMODEA_SIZE };
    let _ = memory.write_bytes_at(va, &vec![0u8; size as usize]);
    let text = |s: &str| -> Vec<u8> {
        if wide {
            s.encode_utf16().flat_map(u16::to_le_bytes).collect()
        } else {
            s.bytes().collect()
        }
    };
    let _ = memory.write_bytes_at(va, &text(NAME));
    let at = va + fields_at(wide);
    let put16 = |memory: &mut dyn GuestMemory, offset: u64, value: u16| {
        let _ = memory.write_bytes_at(at + offset, &value.to_le_bytes());
    };
    put16(memory, 0, SPEC_VERSION);
    put16(memory, 4, size as u16);
    let _ = memory.write_u32_at(at + 8, DEVMODE_FIELDS);
    put16(memory, 12, if page.landscape { 2 } else { 1 });
    put16(memory, 14, page.paper);
    put16(memory, 22, 1); // dmCopies
    put16(memory, 26, DPI as u16); // dmPrintQuality
    put16(memory, 28, 2); // dmColor: DMCOLOR_COLOR
    put16(memory, 32, DPI as u16); // dmYResolution
    // dmFormName, after dmCollate.
    let _ = memory.write_bytes_at(at + 38, &text(page.paper().1));
}

/// DocumentProperties(hwnd, printer, device, out, in, mode), W or A: with
/// no mode the DEVMODE's size; else the page `in` asks for
/// (DM_IN_BUFFER) written to `out` (DM_OUT_BUFFER), IDOK. Asking the user
/// (DM_IN_PROMPT) changes nothing: there is no dialog yet.
pub fn document_properties(memory: &mut dyn GuestMemory, wide: bool, out: u64, input: u64, mode: u32) -> u32 {
    if mode == 0 {
        return if wide { DEVMODEW_SIZE } else { DEVMODEA_SIZE };
    }
    let mut page = Page::default();
    if mode & DM_IN_BUFFER != 0 && input != 0 {
        page = read_devmode(memory, input, wide, page);
    }
    if mode & DM_OUT_BUFFER != 0 && out != 0 {
        write_devmode(memory, out, wide, page);
    }
    1
}

/// Its port, as WIN.INI and PRINTER_INFO name it.
pub const PORT: &str = "PORTPROMPT:";

/// What WIN.INI says of the printer (Windows maps these keys to the
/// registry): [windows] device= the default printer as "name,driver,port",
/// [devices] and [PrinterPorts] its driver and port. None for another key.
pub fn win_ini_value(section: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let section = String::from_utf8_lossy(section).to_ascii_lowercase();
    let key = String::from_utf8_lossy(key);
    match section.as_str() {
        "windows" if key.eq_ignore_ascii_case("device") => Some(format!("{NAME},winspool,{PORT}").into_bytes()),
        "devices" if is_printer(&key) => Some(format!("winspool,{PORT}").into_bytes()),
        "printerports" if is_printer(&key) => Some(format!("winspool,{PORT},15,45").into_bytes()),
        _ => None,
    }
}

/// A PRINTER_INFO_N field.
enum Field {
    Text(&'static str),
    Null,
    DevMode,
    Dword(u32),
}

/// PRINTER_ATTRIBUTE_DEFAULT | PRINTER_ATTRIBUTE_LOCAL.
const ATTRIBUTES: u32 = 0x4 | 0x40;

/// PRINTER_INFO_1, 2, 4 or 5's fields for the printer, as Windows fills
/// them for its own printer to PDF (`prn2712.c`): no string is NULL but
/// the server's, and the default priority is 0. (There is no security
/// descriptor.)
fn info_fields(level: u32) -> Option<Vec<Field>> {
    use Field::*;
    Some(match level {
        // Flags (PRINTER_ENUM_ICON8), pDescription, pName, pComment.
        1 => vec![Dword(0x0080_0000), Text("OTW PDF,OTW PDF,"), Text(NAME), Text("")],
        2 => vec![
            Null,
            Text(NAME),
            Text(""),
            Text(PORT),
            Text(NAME),
            Text(""),
            Text(""),
            DevMode,
            Text(""),
            Text("winprint"),
            Text("RAW"),
            Text(""),
            Null,
            Dword(ATTRIBUTES),
            Dword(1),
            Dword(0),
            Dword(0),
            Dword(0),
            Dword(0),
            Dword(0),
            Dword(0),
        ],
        4 => vec![Text(NAME), Null, Dword(ATTRIBUTES)],
        5 => vec![Text(NAME), Text(PORT), Dword(ATTRIBUTES), Dword(45000), Dword(45000)],
        _ => return None,
    })
}

/// EnumPrinters(flags, name, level, buffer, size, needed out, count
/// out), W or A: the one printer as PRINTER_INFO_1, 2, 4 or 5 (its
/// strings and DEVMODE after it), for the local or default printers or
/// by its name; none for the network's, a remote server's or the shared
/// ones. A buffer too small: the size needed and
/// ERROR_INSUFFICIENT_BUFFER.
fn enum_printers(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u64]) -> u32 {
    let (flags, server, level, buffer, size, needed, returned) = (args[0] as u32, args[1], args[2] as u32, args[3], args[4] as u32, args[5], args[6]);
    let set_error = |code: u32| ctx.shared.borrow_mut().last_error = code;
    let put = |memory: &mut dyn GuestMemory, va: u64, value: u32| {
        if va != 0 {
            let _ = memory.write_u32_at(va, value);
        }
    };
    put(memory, returned, 0);
    put(memory, needed, 0);
    let Some(fields) = info_fields(level) else {
        set_error(124); // ERROR_INVALID_LEVEL
        return 0;
    };
    // PRINTER_ENUM_DEFAULT, LOCAL, CONNECTIONS, NAME; a server named
    // other than this machine has none.
    let server = read_name(memory, server, wide);
    if flags & (0x1 | 0x2 | 0x8) == 0 || !(server.is_empty() || is_printer(&server)) {
        return 1;
    }
    let (fixed, devmode, total) = info_sizes(memory.ptr_size(), level, &fields, wide);
    put(memory, needed, total);
    if buffer == 0 || size < total {
        set_error(122);
        return 0;
    }
    put_info(memory, buffer, level, &fields, (fixed, devmode), wide);
    put(memory, returned, 1);
    1
}

/// The bytes a PRINTER_INFO takes: its fields, the DEVMODE after them,
/// and all of it with the strings.
fn info_sizes(ptr: u32, level: u32, fields: &[Field], wide: bool) -> (u32, u32, u32) {
    let char_size = if wide { 2 } else { 1 };
    let fixed: u32 = fields.iter().map(|f| if matches!(f, Field::Dword(_)) { 4 } else { ptr }).sum();
    // PRINTER_INFO_1 starts with its DWORD, padded to a pointer's width
    // in 64-bit code; the structure's size is a whole number of pointers.
    let fixed = if level == 1 && ptr == 8 { fixed + 4 } else { fixed };
    let fixed = if fields.iter().all(|f| matches!(f, Field::Dword(_))) { fixed } else { fixed.div_ceil(ptr) * ptr };
    let strings: u32 = fields.iter().map(|f| if let Field::Text(t) = f { (t.len() as u32 + 1) * char_size } else { 0 }).sum();
    let devmode = if fields.iter().any(|f| matches!(f, Field::DevMode)) { if wide { DEVMODEW_SIZE } else { DEVMODEA_SIZE } } else { 0 };
    (fixed, devmode, (fixed + devmode + strings + 3) & !3)
}

/// Write a PRINTER_INFO to `buffer`, what its pointers lead to after it
/// (`sizes`: of [`info_sizes`], the fields' and the DEVMODE's).
fn put_info(memory: &mut dyn GuestMemory, buffer: u64, level: u32, fields: &[Field], sizes: (u32, u32), wide: bool) {
    let (fixed, devmode) = sizes;
    let ptr = memory.ptr_size();
    let char_size = if wide { 2 } else { 1 };
    // (The buffer whole, and the pointers into it: a 64-bit program's
    // above 4 GiB was filled at its low half, #2126.)
    let mut at = buffer;
    let mut tail = buffer + u64::from(fixed);
    let devmode_at = tail;
    tail += u64::from(devmode);
    for (i, field) in fields.iter().enumerate() {
        let pointer = |memory: &mut dyn GuestMemory, at: u64, value: u64| {
            if ptr == 8 {
                let _ = memory.write_u64_at(at, value);
            } else {
                let _ = memory.write_u32_at(at, value as u32);
            }
        };
        match field {
            Field::Dword(value) => {
                let _ = memory.write_u32_at(at, *value);
                at += if level == 1 && i == 0 && ptr == 8 { 8 } else { 4 };
            }
            Field::Null => {
                pointer(memory, at, 0);
                at += u64::from(ptr);
            }
            Field::DevMode => {
                write_devmode(memory, devmode_at, wide, Page::default());
                pointer(memory, at, devmode_at);
                at += u64::from(ptr);
            }
            Field::Text(text) => {
                let mut bytes: Vec<u8> = if wide { text.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { text.bytes().collect() };
                bytes.extend_from_slice(&[0, 0][..char_size as usize]);
                let _ = memory.write_bytes_at(tail, &bytes);
                pointer(memory, at, tail);
                at += u64::from(ptr);
                tail += bytes.len() as u64;
            }
        }
    }
}

/// GetPrinter(handle, level, buffer, size, &needed) (LibreOffice asks it
/// of the default printer as it opens a spreadsheet, #2712), as measured
/// (`scripts/windows-oracle/prn2712.c`, `testdata/prn2712-windows.txt`):
/// the size first with ERROR_INSUFFICIENT_BUFFER, a buffer too small
/// cleared; ERROR_INVALID_USER_BUFFER and 0 for a NULL buffer of a size;
/// ERROR_INVALID_LEVEL; ERROR_INVALID_HANDLE leaves the size alone.
/// OTW has levels 1, 2, 4, 5, 6 (the status), 8 and 9 (the DEVMODE);
/// Windows 0, 3 and 7 too.
fn get_printer(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, a: &[u64]) -> u32 {
    let (handle, level, buffer, size, needed) = (a[0], a[1] as u32, a[2], a[3] as u32, a[4]);
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        0
    };
    if handle != u64::from(HANDLE) {
        return fail(6);
    }
    let put = |memory: &mut dyn GuestMemory, value: u32| {
        if needed != 0 {
            let _ = memory.write_u32_at(needed, value);
        }
    };
    put(memory, 0);
    let fields = match level {
        6 => Some(vec![Field::Dword(0)]),
        8 | 9 => Some(vec![Field::DevMode]),
        _ => info_fields(level),
    };
    let Some(fields) = fields else {
        return fail(124);
    };
    if buffer == 0 && size != 0 {
        return fail(1784);
    }
    let (fixed, devmode, total) = info_sizes(memory.ptr_size(), level, &fields, wide);
    put(memory, total);
    if size < total {
        let _ = memory.write_bytes_at(buffer, &vec![0; size as usize]);
        return fail(122);
    }
    put_info(memory, buffer, level, &fields, (fixed, devmode), wide);
    1
}

/// GetJob(handle, job, level, buffer, size, &needed) (Inkscape follows
/// its print job with it, #2643): this printer has no jobs, so there is
/// never one to tell of. As measured (`prndlg2643.c`, group `jobs`):
/// ERROR_INVALID_HANDLE and ERROR_INVALID_LEVEL leave the size alone; a
/// NULL buffer of a size is ERROR_INVALID_USER_BUFFER, a job that is not
/// there ERROR_INVALID_PARAMETER, both with 0 needed.
fn get_job(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (handle, level, buffer, size, needed) = (a[0], a[2] as u32, a[3], a[4] as u32, a[5]);
    let code = match level {
        _ if handle != u64::from(HANDLE) => 6,
        0 | 5.. => 124,
        _ if buffer == 0 && size != 0 => 1784,
        _ => 87,
    };
    if matches!(code, 87 | 1784) && needed != 0 {
        let _ = memory.write_u32_at(needed, 0);
    }
    ctx.shared.borrow_mut().last_error = code;
    0
}

/// The papers the printer has, in DeviceCapabilities' order.
pub const PAPERS: [u16; 5] = [DMPAPER_LETTER, DMPAPER_LEGAL, DMPAPER_A3, DMPAPER_A4, DMPAPER_A5];

/// DeviceCapabilities(device, port, capability, output, DEVMODE), as
/// measured of Windows' own printer to PDF (`prn2712.c`): how many there
/// are, the list written where there is an output, -1 for what the driver
/// does not know (ERROR_NOT_SUPPORTED from the capabilities no driver
/// has). The port and the DEVMODE change nothing: the papers' sizes are
/// upright for a landscape page too. The numbers that are the printer's
/// own (papers, resolution, their extents) are OTW's.
fn device_capabilities(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, a: &[u64]) -> u32 {
    let (device, output) = (a[0], a[3]);
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        u32::MAX
    };
    if device == 0 {
        return fail(6);
    }
    let device = read_name(memory, device, wide);
    if !is_printer(&device) {
        return fail(1801);
    }
    let size = |paper: u16| Page { paper, landscape: false }.size_mm10();
    let name = |paper: u16| {
        let form = Page { paper, landscape: false }.paper().1;
        let mut bytes: Vec<u8> = if wide { form.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { form.bytes().collect() };
        bytes.resize(if wide { 128 } else { 64 }, 0);
        bytes
    };
    let extent = |pick: fn(i32, i32) -> i32| {
        let (w, h) = PAPERS.iter().map(|&paper| size(paper)).reduce(|a, b| (pick(a.0, b.0), pick(a.1, b.1))).unwrap_or((0, 0));
        (w | h << 16) as u32
    };
    let long = |(x, y): (i32, i32)| [x.to_le_bytes(), y.to_le_bytes()].concat();
    let list: Vec<Vec<u8>> = match a[2] as u16 {
        1 => return DEVMODE_FIELDS,
        2 => PAPERS.iter().map(|paper| paper.to_le_bytes().to_vec()).collect(),
        3 => PAPERS.iter().map(|&paper| long(size(paper))).collect(),
        4 => return extent(i32::min),
        5 => return extent(i32::max),
        8 => return if wide { DEVMODEW_SIZE } else { DEVMODEA_SIZE },
        10 => return SPEC_VERSION.into(),
        13 => vec![long((DPI, DPI))],
        16 => PAPERS.iter().map(|&paper| name(paper)).collect(),
        17 => return 90,
        // One copy at a time, in colour.
        18 | 32 => return 1,
        // DC_MEDIAREADY: the paper it is set to.
        29 => vec![name(Page::default().paper)],
        // No bins, duplex, driver data, driver version, files, TrueType,
        // personalities, staples, or pages on one sheet.
        6 | 7 | 9 | 11 | 12 | 14 | 15 | 22 | 25 | 30 | 33..=35 => return 0,
        26..=28 | 31 => return u32::MAX,
        _ => return fail(50),
    };
    if output != 0 {
        let _ = memory.write_bytes_at(output, &list.concat());
    }
    list.len() as u32
}

/// A string argument, W or A ("" for none).
fn read_name(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    if va == 0 {
        String::new()
    } else if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
    } else {
        let mut bytes = Vec::new();
        while let Some(b) = memory.read_bytes_at(va + bytes.len() as u64, 1).and_then(|b| b.first().copied()) {
            if b == 0 || bytes.len() >= 260 {
                break;
            }
            bytes.push(b);
        }
        crate::win32::unicode::ansi_to_string(&bytes)
    }
}

/// WINSPOOL's functions for the printer, W and A; None for another.
/// - GetDefaultPrinter(buffer, size in characters): its name, the size
///   needed (ERROR_INSUFFICIENT_BUFFER when it is more than given);
/// - OpenPrinter(name, handle out, defaults): this printer's handle (or
///   the server's, for no name); another name ERROR_INVALID_PRINTER_NAME;
/// - ClosePrinter(handle);
/// - EnumPrinters: see [`enum_printers`];
/// - GetPrinter: see [`get_printer`];
/// - GetJob: see [`get_job`];
/// - DeviceCapabilities: see [`device_capabilities`];
/// - DocumentProperties(hwnd, handle, device, out, in, mode): see
///   [`document_properties`].
///
/// The arguments are taken whole (`x64::whole_args`): a 64-bit program's
/// names, buffers, outs and DEVMODEs above 4 GiB were read and written at
/// their low halves (#2126).
pub fn winspool(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let wide = name.ends_with('W');
    let set_error = |code: u32| ctx.shared.borrow_mut().last_error = code;
    let mut a = crate::win32::x64::whole_args(ctx, args);
    a.resize(a.len().max(7), 0);
    let a = &a[..];
    Some(match name {
        "GetDefaultPrinterW" | "GetDefaultPrinterA" => {
            let (buffer, size) = (a[0], a[1]);
            if size == 0 {
                set_error(87);
                return Some(0);
            }
            let needed = NAME.len() as u32 + 1;
            let given = memory.read_u32_at(size).unwrap_or(0);
            let _ = memory.write_u32_at(size, needed);
            if buffer == 0 || given < needed {
                set_error(122);
                return Some(0);
            }
            let mut bytes: Vec<u8> = if wide { NAME.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { NAME.bytes().collect() };
            bytes.extend_from_slice(if wide { &[0, 0] } else { &[0] });
            let _ = memory.write_bytes_at(buffer, &bytes);
            1
        }
        "OpenPrinterW" | "OpenPrinterA" => {
            let printer = read_name(memory, a[0], wide);
            let open = a[0] == 0 || is_printer(&printer);
            // The HANDLE out is a pointer's size: in a 64-bit program its
            // upper half was left as it was.
            if a[1] != 0 {
                let _ = memory.write_ptr_at(a[1], if open { u64::from(HANDLE) } else { 0 });
            }
            if !open {
                set_error(1801);
            }
            open as u32
        }
        "ClosePrinter" => (a[0] == u64::from(HANDLE)) as u32,
        "EnumPrintersW" | "EnumPrintersA" => enum_printers(ctx, memory, wide, a),
        "GetPrinterW" | "GetPrinterA" => get_printer(ctx, memory, wide, a),
        "GetJobW" | "GetJobA" => get_job(ctx, memory, a),
        "DeviceCapabilitiesW" | "DeviceCapabilitiesA" => device_capabilities(ctx, memory, wide, a),
        "DocumentPropertiesW" | "DocumentPropertiesA" => {
            let device = read_name(memory, a[2], wide);
            if a[1] != u64::from(HANDLE) && !is_printer(&device) {
                return Some(u32::MAX);
            }
            document_properties(memory, wide, a[3], a[4], a[5] as u32)
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "printer_query_tests.rs"]
mod query_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// #644: EnumPrinters(PRINTER_ENUM_LOCAL, level 2 and 4; IrfanView
    /// asks): the size first (ERROR_INSUFFICIENT_BUFFER), then the one
    /// printer, its name, port and DEVMODE where the fields point, in
    /// 32- and 64-bit layouts and W and A; none for the network's.
    #[test]
    fn enum_printers_lists_the_printer() {
        for ptr_size in [4, 8] {
            for wide in [true, false] {
                let ctx = ApiContext::default();
                let mut memory = crate::win32::nt6::testing::Sparse::new(ptr_size);
                let (buffer, needed, count) = (0x1_0000, 0x2000, 0x2004);
                let name = if wide { "EnumPrintersW" } else { "EnumPrintersA" };
                let call = |memory: &mut dyn GuestMemory, flags: u32, level: u32, size: u32| winspool(&ctx, memory, name, &[flags, 0, level, buffer, size, needed, count]).unwrap();
                assert_eq!(call(&mut memory, 2, 2, 0), 0);
                let size = memory.read_u32(needed).unwrap();
                assert_eq!(ctx.shared.borrow().last_error, 122);
                let fixed = if ptr_size == 8 { 13 * 8 + 8 * 4 } else { 13 * 4 + 8 * 4 };
                assert!(size > fixed + if wide { 220 } else { 156 }, "{ptr_size} {wide}: {size}");
                assert_eq!(call(&mut memory, 2, 2, size), 1);
                assert_eq!(memory.read_u32(count), Some(1));
                let pointer = |memory: &mut dyn GuestMemory, i: u32| u64::from(memory.read_u32(buffer + i * ptr_size).unwrap());
                let (printer, port) = (pointer(&mut memory, 1), pointer(&mut memory, 3));
                assert_eq!(read_name(&mut memory, printer, wide), NAME, "{ptr_size} {wide}: pPrinterName");
                assert_eq!(read_name(&mut memory, port, wide), PORT);
                assert_eq!(pointer(&mut memory, 0), 0, "no server");
                let devmode = pointer(&mut memory, 7);
                assert_eq!(read_devmode(&mut memory, devmode, wide, Page { paper: 0, landscape: true }), Page::default());
                assert_eq!(memory.read_u32(buffer + 13 * ptr_size), Some(ATTRIBUTES), "{ptr_size} {wide}: Attributes");
                // Level 4: the name and the attributes.
                assert_eq!(call(&mut memory, 2, 4, 0x1000), 1);
                let printer = pointer(&mut memory, 0);
                assert_eq!(read_name(&mut memory, printer, wide), NAME);
                assert_eq!(memory.read_u32(buffer + 2 * ptr_size), Some(ATTRIBUTES));
                // The network's: none; a level there is not.
                assert_eq!((call(&mut memory, 0x40, 2, 0x1000), memory.read_u32(count)), (1, Some(0)));
                assert_eq!(call(&mut memory, 2, 3, 0x1000), 0, "{ptr_size} {wide}");
            }
        }
        // WIN.INI's keys for it.
        assert_eq!(win_ini_value(b"Windows", b"Device"), Some(b"OTW PDF,winspool,PORTPROMPT:".to_vec()));
        assert_eq!(win_ini_value(b"devices", b"OTW PDF"), Some(b"winspool,PORTPROMPT:".to_vec()));
        assert_eq!(win_ini_value(b"windows", b"load"), None);
    }

    /// A4 at 300 dpi is 2480 x 3507 dots, Letter 2550 x 3300; landscape
    /// turns it; the DC says it is a raster printer printing to the edge.
    #[test]
    fn the_printers_page_in_dots() {
        let a4 = Page::default();
        assert_eq!(a4.size_dots(), (2480, 3507));
        assert_eq!(Page { paper: DMPAPER_LETTER, landscape: false }.size_dots(), (2550, 3300));
        let turned = Page { landscape: true, ..a4 };
        assert_eq!(turned.size_dots(), (3507, 2480));
        assert_eq!((turned.caps(4), turned.caps(6)), (Some(297), Some(210)), "HORZSIZE, VERTSIZE in mm");
        assert_eq!((a4.caps(2), a4.caps(88), a4.caps(110), a4.caps(112)), (Some(2), Some(300), Some(2480), Some(0)));
        assert_eq!(a4.caps(38), None, "RASTERCAPS: the display's");
        assert!(is_printer("otw pdf") && !is_printer("HP"));
    }

    /// DocumentProperties: the size first (220 W, 156 A); the DEVMODE
    /// written, read back, the input's landscape and Letter kept, in both
    /// forms.
    #[test]
    fn document_properties_gives_and_takes_the_page() {
        for wide in [true, false] {
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            let (out, input) = (0x1000, 0x2000);
            let size = document_properties(&mut memory, wide, 0, 0, 0);
            assert_eq!(size, if wide { 220 } else { 156 });
            assert_eq!(document_properties(&mut memory, wide, out, 0, DM_OUT_BUFFER), 1);
            assert_eq!(is_wide(&mut memory, out), wide);
            assert_eq!(read_devmode(&mut memory, out, wide, Page { paper: 0, landscape: true }), Page::default(), "{wide}");
            write_devmode(&mut memory, input, wide, Page { paper: DMPAPER_LETTER, landscape: true });
            document_properties(&mut memory, wide, out, input, DM_IN_BUFFER | DM_OUT_BUFFER);
            assert_eq!(read_devmode(&mut memory, out, wide, Page::default()), Page { paper: DMPAPER_LETTER, landscape: true }, "{wide}");
            let name = memory.read_bytes_at(out, if wide { 14 } else { 7 }).unwrap();
            let name = if wide { String::from_utf16_lossy(&name.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) } else { String::from_utf8(name).unwrap() };
            assert_eq!(name, NAME);
        }
    }

    /// WINSPOOL: GetDefaultPrinter names it (the size asked for first),
    /// OpenPrinter opens it and refuses another, DocumentProperties
    /// answers for it; W and A.
    #[test]
    fn winspool_finds_and_opens_the_printer() {
        for wide in [true, false] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            let w = |n: &str| if wide { format!("{n}W") } else { format!("{n}A") };
            let (buffer, size, handle, text) = (0x1000, 0x2000, 0x2100, 0x3000);
            let _ = memory.write_u32(size, 0);
            assert_eq!(winspool(&ctx, &mut memory, &w("GetDefaultPrinter"), &[0, size]), Some(0));
            assert_eq!((memory.read_u32(size), ctx.shared.borrow().last_error), (Some(8), 122), "{wide}");
            assert_eq!(winspool(&ctx, &mut memory, &w("GetDefaultPrinter"), &[buffer, size]), Some(1));
            assert_eq!(read_name(&mut memory, u64::from(buffer), wide), NAME);
            assert_eq!(winspool(&ctx, &mut memory, &w("OpenPrinter"), &[buffer, handle, 0]), Some(1));
            assert_eq!(memory.read_u32(handle), Some(HANDLE));
            assert_eq!(winspool(&ctx, &mut memory, &w("DocumentProperties"), &[0, HANDLE, buffer, 0, 0, 0]), Some(if wide { 220 } else { 156 }));
            let other: Vec<u8> = if wide { "HP\0".encode_utf16().flat_map(u16::to_le_bytes).collect() } else { b"HP\0".to_vec() };
            let _ = memory.write_bytes(text, &other);
            assert_eq!(winspool(&ctx, &mut memory, &w("OpenPrinter"), &[text, handle, 0]), Some(0), "{wide}");
            assert_eq!((memory.read_u32(handle), ctx.shared.borrow().last_error), (Some(0), 1801));
            assert_eq!(winspool(&ctx, &mut memory, "ClosePrinter", &[HANDLE]), Some(1));
            assert_eq!(winspool(&ctx, &mut memory, "StartDocPrinterW", &[]), None);
        }
    }
}
