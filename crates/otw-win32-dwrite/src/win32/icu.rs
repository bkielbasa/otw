//! Windows' own ICU: of `icuuc.dll` the converter API, `ucnv_*`, which Qt 6
//! built against the system ICU imports (qBittorrent 5.3.1 does not start
//! without it, #1875), and of `icuin.dll` the calendar functions the
//! MariaDB 11.4 server imports (`calendar`, #2877). The functions are ICU's unversioned C API, cdecl in a 32-bit
//! process; ICU's documentation is the reference, Windows' answers the
//! measure (`scripts/windows-oracle/icu1875.c`, testdata/icu1875-windows.txt).
//!
//! A converter (`UConverter *`) is a block of the process heap that holds
//! all its state (`Block`): the callbacks, the bytes of a character begun
//! in one call and ended in the next, what did not fit the target, its
//! substitution bytes. The conversions (`convert`) need nothing but guest
//! memory, so a program's callback can call back in (Qt's callbacks call
//! UCNV_TO_U_CALLBACK_SUBSTITUTE and ucnv_cbToUWriteUChars with the
//! arguments they were given). The characters are Windows' own code
//! pages (`codec`); the converters and their names `names`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

pub mod calendar;
pub mod codec;
pub mod convert;
pub mod names;
pub mod zones;

use names::{Encoding, ENCODINGS};

// ── UErrorCode ───────────────────────────────────────────────────────────

pub const U_ZERO_ERROR: i32 = 0;
pub const U_ILLEGAL_ARGUMENT_ERROR: i32 = 1;
pub const U_FILE_ACCESS_ERROR: i32 = 4;
pub const U_INDEX_OUTOFBOUNDS_ERROR: i32 = 8;
pub const U_INVALID_CHAR_FOUND: i32 = 10;
pub const U_TRUNCATED_CHAR_FOUND: i32 = 11;
pub const U_ILLEGAL_CHAR_FOUND: i32 = 12;
pub const U_BUFFER_OVERFLOW_ERROR: i32 = 15;
pub const U_AMBIGUOUS_ALIAS_WARNING: i32 = -122;

// ── Guest memory at whole addresses ──────────────────────────────────────

pub(crate) fn read(memory: &mut dyn GuestMemory, at: u64, len: usize) -> Vec<u8> {
    if len == 0 {
        return Vec::new();
    }
    memory.read_bytes_at(at, len).unwrap_or_else(|| vec![0; len])
}

pub(crate) fn write(memory: &mut dyn GuestMemory, at: u64, bytes: &[u8]) {
    if at != 0 && !bytes.is_empty() {
        let _ = memory.write_bytes_at(at, bytes);
    }
}

pub(crate) fn read_u32(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    let b = read(memory, at, 4);
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

pub(crate) fn read_u64(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    let b = read(memory, at, 8);
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

pub(crate) fn read_ptr(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    if memory.ptr_size() == 8 { read_u64(memory, at) } else { u64::from(read_u32(memory, at)) }
}

pub(crate) fn write_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    let size = memory.ptr_size() as usize;
    write(memory, at, &value.to_le_bytes()[..size]);
}

/// The UErrorCode at `at` (none: a NULL pointer).
pub(crate) fn read_err(memory: &mut dyn GuestMemory, at: u64) -> Option<i32> {
    (at != 0).then(|| read_u32(memory, at) as i32)
}

pub(crate) fn set_err(memory: &mut dyn GuestMemory, at: u64, code: i32) {
    write(memory, at, &code.to_le_bytes());
}

/// A NUL-terminated name (ICU's are short: at most 256 bytes read).
fn read_name(memory: &mut dyn GuestMemory, at: u64) -> Vec<u8> {
    let mut name = Vec::new();
    while name.len() < 256 {
        let chunk = read(memory, at + name.len() as u64, 16);
        match chunk.iter().position(|&b| b == 0) {
            Some(end) => {
                name.extend_from_slice(&chunk[..end]);
                break;
            }
            None => name.extend_from_slice(&chunk),
        }
    }
    name
}

// ── The converter's block ────────────────────────────────────────────────

/// A converter's state in guest memory: offsets in its block.
pub mod block {
    pub const MAGIC: u64 = 0;
    pub const ENCODING: u64 = 4;
    pub const TO_CALLBACK: u64 = 8;
    pub const TO_CONTEXT: u64 = 16;
    pub const FROM_CALLBACK: u64 = 24;
    pub const FROM_CONTEXT: u64 = 32;
    /// The bytes of a character begun (UTF-8's C3 at the end of a call).
    pub const TO_PENDING_LEN: u64 = 40;
    pub const TO_PENDING: u64 = 41;
    /// A UTF-16 or UTF-32 converter's order: 0 not yet read, 1 little
    /// endian, 2 big endian.
    pub const TO_ORDER: u64 = 49;
    /// Whether the byte order mark has been written.
    pub const FROM_MARKED: u64 = 50;
    pub const SUBST_LEN: u64 = 51;
    pub const SUBST: u64 = 52;
    /// A high surrogate at the end of the last call.
    pub const FROM_LEAD: u64 = 56;
    pub const TO_OVER_LEN: u64 = 58;
    pub const FROM_OVER_LEN: u64 = 59;
    /// What did not fit the target (ICU's error buffers, 32 long).
    pub const TO_OVER: u64 = 64;
    pub const FROM_OVER: u64 = 128;
    pub const OVER_MAX: usize = 32;
    /// Where a callback's arguments, code units and UErrorCode are made.
    pub const ARGS: u64 = 160;
    pub const UNITS: u64 = 224;
    pub const ERR: u64 = 240;
    pub const SIZE: u32 = 256;
    /// "UCNV".
    pub const TAG: u32 = 0x564E_4355;
}

/// A callback kept in a block: the built-in ones by number, a program's
/// by its address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callback {
    Substitute,
    Skip,
    Stop,
    Program(u64),
}

const SUBSTITUTE: u64 = 0;
const SKIP: u64 = 1;
const STOP: u64 = 2;
/// Program callbacks are addresses; none is this low.
const BUILTIN_MAX: u64 = 0x100;

impl Callback {
    fn stored(self) -> u64 {
        match self {
            Self::Substitute => SUBSTITUTE,
            Self::Skip => SKIP,
            Self::Stop => STOP,
            Self::Program(at) => at,
        }
    }

    fn from_stored(value: u64) -> Self {
        match value {
            SUBSTITUTE => Self::Substitute,
            SKIP => Self::Skip,
            STOP => Self::Stop,
            _ if value < BUILTIN_MAX => Self::Substitute,
            at => Self::Program(at),
        }
    }
}

/// A converter: the address of its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conv(pub u64);

impl Conv {
    /// The converter at `at`, if a block of one is there.
    pub fn at(memory: &mut dyn GuestMemory, at: u64) -> Option<Self> {
        (at != 0 && read_u32(memory, at + block::MAGIC) == block::TAG).then_some(Self(at))
    }

    pub fn encoding(self, memory: &mut dyn GuestMemory) -> &'static Encoding {
        let index = read_u32(memory, self.0 + block::ENCODING) as usize;
        &ENCODINGS[index.min(ENCODINGS.len() - 1)]
    }

    pub fn u8_at(self, memory: &mut dyn GuestMemory, offset: u64) -> u8 {
        read(memory, self.0 + offset, 1)[0]
    }

    pub fn set_u8(self, memory: &mut dyn GuestMemory, offset: u64, value: u8) {
        write(memory, self.0 + offset, &[value]);
    }

    pub fn callback(self, memory: &mut dyn GuestMemory, offset: u64) -> (Callback, u64) {
        (Callback::from_stored(read_u64(memory, self.0 + offset)), read_u64(memory, self.0 + offset + 8))
    }

    fn set_callback(self, memory: &mut dyn GuestMemory, offset: u64, callback: Callback, context: u64) {
        write(memory, self.0 + offset, &callback.stored().to_le_bytes());
        write(memory, self.0 + offset + 8, &context.to_le_bytes());
    }

    /// Bytes kept at `offset` with their count at `len_offset`.
    pub fn kept(self, memory: &mut dyn GuestMemory, len_offset: u64, offset: u64, unit: usize) -> Vec<u8> {
        let len = usize::from(self.u8_at(memory, len_offset));
        read(memory, self.0 + offset, len * unit)
    }

    pub fn keep(self, memory: &mut dyn GuestMemory, len_offset: u64, offset: u64, unit: usize, bytes: &[u8]) {
        let len = (bytes.len() / unit).min(block::OVER_MAX);
        write(memory, self.0 + offset, &bytes[..len * unit]);
        self.set_u8(memory, len_offset, len as u8);
    }

    pub fn subst(self, memory: &mut dyn GuestMemory) -> Vec<u8> {
        self.kept(memory, block::SUBST_LEN, block::SUBST, 1)
    }

    pub fn from_lead(self, memory: &mut dyn GuestMemory) -> u16 {
        let b = read(memory, self.0 + block::FROM_LEAD, 2);
        u16::from_le_bytes([b[0], b[1]])
    }

    pub fn set_from_lead(self, memory: &mut dyn GuestMemory, lead: u16) {
        write(memory, self.0 + block::FROM_LEAD, &lead.to_le_bytes());
    }

    /// The Unicode side's state as it is before the first call.
    pub fn clear_to(self, memory: &mut dyn GuestMemory) {
        for offset in [block::TO_PENDING_LEN, block::TO_ORDER, block::TO_OVER_LEN] {
            self.set_u8(memory, offset, 0);
        }
    }

    pub fn clear_from(self, memory: &mut dyn GuestMemory) {
        self.set_from_lead(memory, 0);
        self.set_u8(memory, block::FROM_MARKED, 0);
        self.set_u8(memory, block::FROM_OVER_LEN, 0);
    }
}

// ── Strings the library owns ─────────────────────────────────────────────

/// The names handed out (`ucnv_getName`, `ucnv_getStandardName`, ...):
/// each made once in the process's memory, as ICU's live as long as the
/// library (Qt keeps the standard name's pointer in its converter).
#[derive(Default)]
pub struct Strings(core::cell::RefCell<std::collections::BTreeMap<&'static str, u32>>);

fn guest_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &'static str) -> u64 {
    let known = ctx.shared.borrow().ext.get::<Strings>().0.borrow().get(text).copied();
    if let Some(at) = known {
        return u64::from(at);
    }
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(text.len() as u32 + 1) else {
        return 0;
    };
    write(memory, u64::from(at), &[text.as_bytes(), &[0]].concat());
    ctx.shared.borrow().ext.get::<Strings>().0.borrow_mut().insert(text, at);
    u64::from(at)
}

// ── The functions ────────────────────────────────────────────────────────

/// The functions and their arguments (one stack slot each in a 32-bit
/// process: UBool and int8_t arguments are a slot's low byte).
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "ucnv_countAvailable" | "ucnv_getDefaultName" => 0,
        "ucnv_close" | "ucnv_reset" | "ucnv_resetToUnicode" | "ucnv_resetFromUnicode" | "ucnv_getMaxCharSize" | "ucnv_getMinCharSize"
        | "ucnv_getAvailableName" => 1,
        "ucnv_open" | "ucnv_getName" | "ucnv_toUCountPending" | "ucnv_fromUCountPending" | "ucnv_compareNames" | "ucnv_countAliases" => 2,
        "ucnv_getStandardName" | "ucnv_getToUCallBack" | "ucnv_getFromUCallBack" | "ucnv_getAlias" => 3,
        "ucnv_getSubstChars" | "ucnv_setSubstChars" => 4,
        "ucnv_cbToUWriteUChars" | "ucnv_cbFromUWriteBytes" | "ucnv_cbFromUWriteUChars" => 5,
        "ucnv_setToUCallBack" | "ucnv_setFromUCallBack" | "UCNV_TO_U_CALLBACK_SUBSTITUTE" | "UCNV_TO_U_CALLBACK_SKIP" | "UCNV_TO_U_CALLBACK_STOP" => 6,
        "UCNV_FROM_U_CALLBACK_SUBSTITUTE" | "UCNV_FROM_U_CALLBACK_SKIP" | "UCNV_FROM_U_CALLBACK_STOP" => 7,
        "ucnv_toUnicode" | "ucnv_fromUnicode" => 8,
        _ => return calendar::common_arg_count(name),
    })
}

/// The address a program calls a built-in callback at.
fn builtin_address(ctx: &ApiContext, callback: Callback, to_unicode: bool) -> u64 {
    let name = match (callback, to_unicode) {
        (Callback::Program(at), _) => return at,
        (Callback::Substitute, true) => "UCNV_TO_U_CALLBACK_SUBSTITUTE",
        (Callback::Skip, true) => "UCNV_TO_U_CALLBACK_SKIP",
        (Callback::Stop, true) => "UCNV_TO_U_CALLBACK_STOP",
        (Callback::Substitute, false) => "UCNV_FROM_U_CALLBACK_SUBSTITUTE",
        (Callback::Skip, false) => "UCNV_FROM_U_CALLBACK_SKIP",
        (Callback::Stop, false) => "UCNV_FROM_U_CALLBACK_STOP",
    };
    crate::win32::kernel32::dynamic_thunk(ctx, "icuuc.dll", name).map_or(0, u64::from)
}

/// The callback a program hands over: one of the built-in ones when it
/// is the address GetProcAddress gives for one (then called without
/// leaving OTW), else the program's (also when it is the import of a
/// built-in one: called, it comes back here all the same).
fn callback_of(ctx: &ApiContext, address: u64, to_unicode: bool) -> Callback {
    if address == 0 {
        return Callback::Substitute;
    }
    for builtin in [Callback::Substitute, Callback::Skip, Callback::Stop] {
        if builtin_address(ctx, builtin, to_unicode) == address {
            return builtin;
        }
    }
    Callback::Program(address)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let count = arg_count(name)?;
    let mut a = args.to_vec();
    a.resize(count.max(8), 0);
    if let Some(value) = convert::call(memory, name, &a).or_else(|| calendar::common(ctx, memory, name, &a)) {
        return Some(value);
    }
    let byte = |v: u64| v as u8;
    Some(match name {
        "ucnv_open" => open(ctx, memory, a[0], a[1]),
        "ucnv_close" => {
            if let Some(conv) = Conv::at(memory, a[0]) {
                convert::notify(memory, conv, convert::CLOSE, true, true);
                write(memory, conv.0, &[0; 4]);
                ctx.shared.borrow_mut().heap.free(conv.0 as u32);
            }
            0
        }
        "ucnv_reset" | "ucnv_resetToUnicode" | "ucnv_resetFromUnicode" => {
            if let Some(conv) = Conv::at(memory, a[0]) {
                let (to, from) = (name != "ucnv_resetFromUnicode", name != "ucnv_resetToUnicode");
                convert::notify(memory, conv, convert::RESET, to, from);
                if to {
                    conv.clear_to(memory);
                }
                if from {
                    conv.clear_from(memory);
                }
            }
            0
        }
        "ucnv_getName" => match (read_err(memory, a[1]), Conv::at(memory, a[0])) {
            (Some(err), _) if err > 0 => 0,
            (_, None) => {
                set_err(memory, a[1], U_ILLEGAL_ARGUMENT_ERROR);
                0
            }
            (_, Some(conv)) => {
                let name = conv.encoding(memory).name();
                guest_string(ctx, memory, name)
            }
        },
        "ucnv_getStandardName" => standard_name(ctx, memory, a[0], a[1], a[2]),
        "ucnv_getMaxCharSize" | "ucnv_getMinCharSize" => match Conv::at(memory, a[0]) {
            Some(conv) => {
                let encoding = conv.encoding(memory);
                u64::from(if name == "ucnv_getMaxCharSize" { encoding.max } else { encoding.min })
            }
            None => 0,
        },
        "ucnv_getSubstChars" => {
            if let (Some(0), Some(conv)) = (read_err(memory, a[3]).map(|e| e.max(0)), Conv::at(memory, a[0])) {
                let subst = conv.subst(memory);
                let room = read(memory, a[2], 1)[0] as i8;
                if (room as usize) < subst.len() || room < 0 {
                    set_err(memory, a[3], U_INDEX_OUTOFBOUNDS_ERROR);
                } else {
                    write(memory, a[1], &subst);
                    write(memory, a[2], &[subst.len() as u8]);
                }
            }
            0
        }
        "ucnv_setSubstChars" => {
            if let (Some(0), Some(conv)) = (read_err(memory, a[3]).map(|e| e.max(0)), Conv::at(memory, a[0])) {
                let encoding = conv.encoding(memory);
                let len = byte(a[2]) as i8;
                // Windows: "ab" in windows-1252 (one byte a character)
                // is U_ILLEGAL_ARGUMENT_ERROR, "?" taken ("S set").
                if len < encoding.min as i8 || len > encoding.max as i8 || a[1] == 0 {
                    set_err(memory, a[3], U_ILLEGAL_ARGUMENT_ERROR);
                } else {
                    let bytes = read(memory, a[1], len as usize);
                    conv.keep(memory, block::SUBST_LEN, block::SUBST, 1, &bytes);
                }
            }
            0
        }
        "ucnv_setToUCallBack" | "ucnv_setFromUCallBack" => {
            let to = name == "ucnv_setToUCallBack";
            let offset = if to { block::TO_CALLBACK } else { block::FROM_CALLBACK };
            match (read_err(memory, a[5]), Conv::at(memory, a[0])) {
                (None, _) => {}
                (Some(err), _) if err > 0 => {}
                (_, None) => set_err(memory, a[5], U_ILLEGAL_ARGUMENT_ERROR),
                (_, Some(conv)) => {
                    let (old, old_context) = conv.callback(memory, offset);
                    if a[3] != 0 {
                        let address = builtin_address(ctx, old, to);
                        write_ptr(memory, a[3], address);
                    }
                    if a[4] != 0 {
                        write_ptr(memory, a[4], old_context);
                    }
                    let new = callback_of(ctx, a[1], to);
                    conv.set_callback(memory, offset, new, a[2]);
                }
            }
            0
        }
        "ucnv_getToUCallBack" | "ucnv_getFromUCallBack" => {
            let to = name == "ucnv_getToUCallBack";
            if let Some(conv) = Conv::at(memory, a[0]) {
                let (callback, context) = conv.callback(memory, if to { block::TO_CALLBACK } else { block::FROM_CALLBACK });
                let address = builtin_address(ctx, callback, to);
                if a[1] != 0 {
                    write_ptr(memory, a[1], address);
                }
                if a[2] != 0 {
                    write_ptr(memory, a[2], context);
                }
            }
            0
        }
        "ucnv_toUCountPending" | "ucnv_fromUCountPending" => match (read_err(memory, a[1]), Conv::at(memory, a[0])) {
            (Some(err), _) if err > 0 => u64::MAX,
            (_, None) => {
                set_err(memory, a[1], U_ILLEGAL_ARGUMENT_ERROR);
                u64::MAX
            }
            (_, Some(conv)) if name == "ucnv_toUCountPending" => u64::from(conv.u8_at(memory, block::TO_PENDING_LEN)),
            (_, Some(conv)) => u64::from(conv.from_lead(memory) != 0),
        },
        "ucnv_countAvailable" => ENCODINGS.len() as u64,
        "ucnv_getAvailableName" => match ENCODINGS.get(a[0] as u32 as usize) {
            Some(encoding) => guest_string(ctx, memory, encoding.name()),
            None => 0,
        },
        "ucnv_getDefaultName" => guest_string(ctx, memory, ENCODINGS[names::DEFAULT].name()),
        "ucnv_compareNames" => {
            let (x, y) = (read_name(memory, a[0]), read_name(memory, a[1]));
            names::compare(&x, &y) as i64 as u64
        }
        "ucnv_countAliases" => match read_err(memory, a[1]) {
            Some(err) if err > 0 => 0,
            _ => {
                let alias = read_name(memory, a[0]);
                names::find(&alias).map_or(0, |(index, _)| ENCODINGS[index].aliases.len() as u64)
            }
        },
        "ucnv_getAlias" => match read_err(memory, a[2]) {
            Some(err) if err > 0 => 0,
            _ => {
                let alias = read_name(memory, a[0]);
                match names::find(&alias).and_then(|(index, _)| ENCODINGS[index].aliases.get(a[1] as u16 as usize)) {
                    Some(found) => guest_string(ctx, memory, found),
                    None => {
                        set_err(memory, a[2], U_INDEX_OUTOFBOUNDS_ERROR);
                        0
                    }
                }
            }
        },
        _ => return None,
    })
}

/// `ucnv_open`: NULL is the default converter, "" an illegal argument, a
/// name no converter has U_FILE_ACCESS_ERROR, an ambiguous alias (Windows:
/// "windows-1252", "Shift_JIS") opens with U_AMBIGUOUS_ALIAS_WARNING.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, name_at: u64, err_at: u64) -> u64 {
    match read_err(memory, err_at) {
        None => return 0,
        Some(err) if err > 0 => return 0,
        _ => {}
    }
    let (index, ambiguous) = if name_at == 0 {
        (names::DEFAULT, false)
    } else {
        let name = read_name(memory, name_at);
        if name.is_empty() {
            set_err(memory, err_at, U_ILLEGAL_ARGUMENT_ERROR);
            return 0;
        }
        match names::find(&name) {
            Some(found) => found,
            None => {
                set_err(memory, err_at, U_FILE_ACCESS_ERROR);
                return 0;
            }
        }
    };
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(block::SIZE) else {
        set_err(memory, err_at, 7); // U_MEMORY_ALLOCATION_ERROR
        return 0;
    };
    let at = u64::from(at);
    write(memory, at, &[0; block::SIZE as usize]);
    write(memory, at + block::MAGIC, &block::TAG.to_le_bytes());
    write(memory, at + block::ENCODING, &(index as u32).to_le_bytes());
    let conv = Conv(at);
    conv.keep(memory, block::SUBST_LEN, block::SUBST, 1, ENCODINGS[index].subst);
    if ambiguous && read_err(memory, err_at) == Some(U_ZERO_ERROR) {
        set_err(memory, err_at, U_AMBIGUOUS_ALIAS_WARNING);
    }
    at
}

/// `ucnv_getStandardName(name, standard, err)`: the converter's MIME or
/// IANA name, NULL when it has none, the name opens nothing or the
/// standard is another, with U_AMBIGUOUS_ALIAS_WARNING for an ambiguous
/// alias (Windows: "mime-of-alias=(null)(-122)" of windows-1252).
fn standard_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, name_at: u64, standard_at: u64, err_at: u64) -> u64 {
    if read_err(memory, err_at).is_some_and(|err| err > 0) {
        return 0;
    }
    if name_at == 0 || standard_at == 0 {
        if name_at == 0 {
            set_err(memory, err_at, U_ILLEGAL_ARGUMENT_ERROR);
        }
        return 0;
    }
    let (name, standard) = (read_name(memory, name_at), read_name(memory, standard_at));
    let Some((index, ambiguous)) = names::find(&name) else {
        return 0;
    };
    if ambiguous && read_err(memory, err_at) == Some(U_ZERO_ERROR) {
        set_err(memory, err_at, U_AMBIGUOUS_ALIAS_WARNING);
    }
    let encoding = &ENCODINGS[index];
    // ICU's own aliases of byte order (UTF16_PlatformEndian) are no
    // standard's: Windows answers NULL for them, UTF-16LE for UTF-16LE.
    if names::folded(&name).ends_with(b"endian") {
        return 0;
    }
    let found = if standard.eq_ignore_ascii_case(b"MIME") {
        encoding.mime
    } else if standard.eq_ignore_ascii_case(b"IANA") {
        encoding.iana
    } else {
        None
    };
    found.map_or(0, |text| guest_string(ctx, memory, text))
}

// ── The DLL ──────────────────────────────────────────────────────────────

pub struct Icu;

pub static DLL: Icu = Icu;

/// icuuc.dll only. Windows' combined icu.dll is left out on purpose: .NET
/// loads it when it is there and then wants all of ICU (u_charsToUChars and
/// the rest), which OTW does not have; without it .NET uses NLS.
pub fn is_icu(dll: &str) -> bool {
    stem(dll).eq_ignore_ascii_case("icuuc")
}

/// icuin.dll, which on Windows exports none of icuuc.dll's functions, nor
/// that one its.
pub fn is_icuin(dll: &str) -> bool {
    stem(dll).eq_ignore_ascii_case("icuin")
}

fn stem(dll: &str) -> &str {
    let stem = dll.rsplit(['\\', '/']).next().unwrap_or(dll);
    stem.strip_suffix(".dll").or_else(|| stem.strip_suffix(".DLL")).unwrap_or(stem)
}

/// The arguments of `dll`'s function (None: not ICU's DLL).
fn arguments(dll: &str, name: Option<&str>, wide: bool) -> Option<Option<usize>> {
    if is_icu(dll) {
        Some(name.and_then(arg_count))
    } else {
        is_icuin(dll).then(|| name.and_then(|name| calendar::arg_count(name, wide)))
    }
}

fn call_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u64]) -> Option<u64> {
    if is_icuin(dll) { calendar::call(ctx, memory, name, args) } else { call(ctx, memory, name, args) }
}

impl crate::win32::dlls::Dll for Icu {
    fn name(&self) -> &'static str {
        "icu"
    }

    fn order(&self) -> u8 {
        13
    }

    fn arg_count32(&self, dll: &str, name: &str) -> crate::win32::dlls::Answer<usize> {
        arguments(dll, Some(name), false)
    }

    /// cdecl: the caller removes the arguments.
    fn call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], _caller: u32) -> crate::win32::dlls::Answer<ApiOutcome> {
        arguments(dll, Some(name), false).map(|_| {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            call_of(ctx, memory, dll, name, &wide).map(|value| ApiOutcome::wide(value, 0))
        })
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        arguments(dll, name.as_str(), true)
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        arguments(dll, name.as_str(), true).map(|count| {
            let value = call_of(ctx, memory, dll, name.as_str()?, args)?;
            count.map(|count| ApiOutcome::wide(value, count))
        })
    }
}

#[cfg(test)]
#[path = "icu/test_support.rs"]
pub(crate) mod test_support;
#[cfg(test)]
#[path = "icu/tests.rs"]
mod tests;
#[cfg(test)]
#[path = "icu/calendar_tests.rs"]
mod calendar_tests;
