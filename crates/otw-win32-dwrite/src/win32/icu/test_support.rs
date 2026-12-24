//! A process to call the converters in, and the probe's lines made from
//! their answers, to be compared with what Windows printed
//! (`scripts/windows-oracle/icu1875.c`, testdata/icu1875-windows.txt: the
//! x64 run; the x86 one printed the same but the callback arguments'
//! size, 28).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::rc::Rc;

use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

pub const WINDOWS: &str = include_str!("testdata/icu1875-windows.txt");

/// Whether Windows printed `line`.
pub fn measured(line: &str) -> bool {
    WINDOWS.lines().any(|l| l == line)
}

/// A program's function: what it does when called.
pub type Program = fn(&mut Guest, &[u64]);

/// Memory, and the program's functions a converter may call.
pub struct Guest {
    pub memory: Sparse,
    pub programs: Vec<(u64, Program)>,
    /// What the program's functions printed.
    pub log: Vec<String>,
    /// How many calls into the program were made.
    pub called: usize,
}

impl GuestMemory for Guest {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.called += 1;
        let program = self.programs.iter().find(|(at, _)| *at == func).map(|(_, program)| *program)?;
        program(self, args);
        Some(0)
    }
}

/// Where GetProcAddress's thunks begin in the test process.
pub const THUNKS: u32 = 0x7000_0000;

/// A 64-bit (`wide`) or 32-bit process.
pub fn process(wide: bool) -> (ApiContext, Guest) {
    let mut builtin = HashMap::new();
    builtin.insert("__dynamic_base".to_owned(), THUNKS);
    let ctx = ApiContext { builtin: Rc::new(builtin), ..ApiContext::default() };
    ctx.shared.borrow_mut().x64 = wide;
    let guest = Guest { memory: Sparse::new(if wide { 8 } else { 4 }), programs: Vec::new(), log: Vec::new(), called: 0 };
    (ctx, guest)
}

/// The places the calls' arguments are made at.
pub const ERR: u64 = 0x2_0000;
pub const NAME: u64 = 0x2_1000;
pub const NAME2: u64 = 0x2_1100;
pub const OUT: u64 = 0x2_2000;
pub const SOURCE: u64 = 0x3_0000;
pub const TARGET: u64 = 0x4_0000;
pub const OFFSETS: u64 = 0x5_0000;
pub const TARGET_P: u64 = 0x6_0000;
pub const SOURCE_P: u64 = 0x6_0010;

pub fn icu(ctx: &ApiContext, guest: &mut Guest, name: &str, args: &[u64]) -> u64 {
    super::call(ctx, guest, name, args).unwrap_or_else(|| panic!("{name} is ICU's"))
}

pub fn put(guest: &mut Guest, at: u64, bytes: &[u8]) {
    guest.write_bytes(at as u32, bytes).unwrap();
}

pub fn get(guest: &mut Guest, at: u64, len: usize) -> Vec<u8> {
    guest.read_bytes(at as u32, len).unwrap()
}

pub fn ptr(guest: &mut Guest, at: u64) -> u64 {
    super::read_ptr(guest, at)
}

pub fn set_ptr(guest: &mut Guest, at: u64, value: u64) {
    super::write_ptr(guest, at, value)
}

pub fn err(guest: &mut Guest) -> i32 {
    super::read_u32(guest, ERR) as i32
}

pub fn set_err(guest: &mut Guest, value: i32) {
    put(guest, ERR, &value.to_le_bytes());
}

/// `text` NUL-terminated at `at`.
pub fn c_string(guest: &mut Guest, at: u64, text: &str) -> u64 {
    put(guest, at, &[text.as_bytes(), &[0]].concat());
    at
}

/// The string a function answered (None: NULL).
pub fn string_at(guest: &mut Guest, at: u64) -> Option<String> {
    (at != 0).then(|| {
        let bytes = get(guest, at, 128);
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    })
}

pub fn shown(text: Option<String>) -> String {
    text.unwrap_or_else(|| "(null)".to_owned())
}

/// `ucnv_open(name, &err)`: the converter and the error.
pub fn open(ctx: &ApiContext, guest: &mut Guest, name: Option<&str>) -> (u64, i32) {
    set_err(guest, 0);
    let at = name.map_or(0, |name| c_string(guest, NAME, name));
    let cnv = icu(ctx, guest, "ucnv_open", &[at, ERR]);
    (cnv, err(guest))
}

/// The probe's `hex`: " label=" and the values, "-" for none.
pub fn hex(label: &str, values: &[i64], width: usize) -> String {
    let mut out = format!(" {label}=");
    if values.is_empty() {
        out.push('-');
    }
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        match width {
            1 => out.push_str(&format!("{:02x}", value)),
            2 => out.push_str(&format!("{:04x}", value)),
            _ => out.push_str(&format!("{value}")),
        }
    }
    out
}

fn offsets_of(guest: &mut Guest, count: usize) -> Vec<i64> {
    get(guest, OFFSETS, count * 4).chunks_exact(4).map(|o| i64::from(i32::from_le_bytes([o[0], o[1], o[2], o[3]]))).collect()
}

/// One `ucnv_toUnicode` call as the probe's `to_u` prints it.
#[allow(clippy::too_many_arguments)]
pub fn to_u(ctx: &ApiContext, guest: &mut Guest, cnv: u64, label: &str, input: &[u8], room: usize, flush: bool, with_offsets: bool) -> String {
    put(guest, SOURCE, input);
    put(guest, TARGET, &vec![0xCC; 600]);
    set_ptr(guest, TARGET_P, TARGET);
    set_ptr(guest, SOURCE_P, SOURCE);
    set_err(guest, 0);
    let offsets = if with_offsets { OFFSETS } else { 0 };
    let args = [cnv, TARGET_P, TARGET + 2 * room as u64, SOURCE_P, SOURCE + input.len() as u64, offsets, u64::from(flush), ERR];
    icu(ctx, guest, "ucnv_toUnicode", &args);
    let code = err(guest);
    let read = ptr(guest, SOURCE_P) - SOURCE;
    let wrote = ((ptr(guest, TARGET_P) - TARGET) / 2) as usize;
    let units: Vec<i64> = get(guest, TARGET, wrote * 2).chunks_exact(2).map(|u| i64::from(u16::from_le_bytes([u[0], u[1]]))).collect();
    let mut line = format!("T {label} room={room} flush={} -> err={code} read={read} wrote={wrote}", u8::from(flush));
    line += &hex("units", &units, 2);
    if with_offsets {
        line += &hex("offsets", &offsets_of(guest, wrote), 4);
    }
    set_err(guest, 0);
    let pending = icu(ctx, guest, "ucnv_toUCountPending", &[cnv, ERR]) as u32 as i32;
    line + &format!(" pending={pending}")
}

/// One `ucnv_fromUnicode` call as the probe's `from_u` prints it.
#[allow(clippy::too_many_arguments)]
pub fn from_u(ctx: &ApiContext, guest: &mut Guest, cnv: u64, label: &str, input: &[u16], room: usize, flush: bool, with_offsets: bool) -> String {
    let bytes: Vec<u8> = input.iter().flat_map(|u| u.to_le_bytes()).collect();
    put(guest, SOURCE, &bytes);
    put(guest, TARGET, &vec![0xCC; 600]);
    set_ptr(guest, TARGET_P, TARGET);
    set_ptr(guest, SOURCE_P, SOURCE);
    set_err(guest, 0);
    let offsets = if with_offsets { OFFSETS } else { 0 };
    let args = [cnv, TARGET_P, TARGET + room as u64, SOURCE_P, SOURCE + bytes.len() as u64, offsets, u64::from(flush), ERR];
    icu(ctx, guest, "ucnv_fromUnicode", &args);
    let code = err(guest);
    let read = (ptr(guest, SOURCE_P) - SOURCE) / 2;
    let wrote = (ptr(guest, TARGET_P) - TARGET) as usize;
    let out: Vec<i64> = get(guest, TARGET, wrote).into_iter().map(i64::from).collect();
    let mut line = format!("F {label} room={room} flush={} -> err={code} read={read} wrote={wrote}", u8::from(flush));
    line += &hex("bytes", &out, 1);
    if with_offsets {
        line += &hex("offsets", &offsets_of(guest, wrote), 4);
    }
    set_err(guest, 0);
    let pending = icu(ctx, guest, "ucnv_fromUCountPending", &[cnv, ERR]) as u32 as i32;
    line + &format!(" pending={pending}")
}

/// The probe's test text: A é € ą 中 NBSP U+FFFD 😀, a lone high
/// surrogate, B.
pub const TEXT: [u16; 11] = [0x41, 0xE9, 0x20AC, 0x105, 0x4E2D, 0xA0, 0xFFFD, 0xD83D, 0xDE00, 0xD800, 0x42];
/// The probe's bytes 80 81 8D 8F 90 9D A0 A4 AA D2 FF.
pub const TAIL: [u8; 11] = [0x80, 0x81, 0x8D, 0x8F, 0x90, 0x9D, 0xA0, 0xA4, 0xAA, 0xD2, 0xFF];
/// The names the probe opens that Windows' ICU has a converter of and
/// OTW has not (no table of their characters): ucnv_open says
/// U_FILE_ACCESS_ERROR, as of a name ICU does not know.
pub const NOT_OTWS: &[&str] = &[
    "GB2312", "GB18030", "cp950", "EUC-KR", "cp949", "KOI8-R", "ISO-8859-2", "ISO-8859-5", "ISO-8859-15", "EUC-JP", "ISO-2022-JP",
    "windows-1254", "windows-1257", "x-mac-roman", "macintosh",
];
