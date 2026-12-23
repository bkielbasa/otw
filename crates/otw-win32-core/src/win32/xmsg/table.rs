//! What a message sent to a window of another process carries with it, as
//! measured on Windows Server 2022 and 2025, 32- and 64-bit, every way
//! between them (`scripts/windows-oracle/xmsg1537.c`, run 51262073333,
//! testdata/xmsg1537-*windows.txt, #1537, #1536; spi1226.c round r1522,
//! #1522).
//!
//! The system copies by the message's number alone (a window of a class of
//! a program's own gets the same as a real control), for SendMessage and
//! SendMessageTimeout:
//! - texts in, in the receiving window's form (ANSI or Unicode): WM_SETTEXT,
//!   WM_SETTINGCHANGE, WM_DEVMODECHANGE, EM_REPLACESEL, LB_DIR, LB_ADDFILE,
//!   CB_DIR, and the list and combo box strings (LB_ADDSTRING,
//!   LB_INSERTSTRING, LB_FINDSTRING, LB_FINDSTRINGEXACT, LB_SELECTSTRING and
//!   their CB_ forms), which an owner-drawn box without LBS_HASSTRINGS or
//!   CBS_HASSTRINGS gets as the value it is (item data: a pointer of the
//!   sender's arrives as its number);
//! - texts out, into a buffer of the window's and back up to the text's
//!   end: WM_GETTEXT and WM_ASKCBFORMATNAME (wParam characters),
//!   EM_GETLINE (as many as its first WORD says, which is copied in),
//!   LB_GETTEXT and CB_GETLBTEXT (as many as LB_GETTEXTLEN and
//!   CB_GETLBTEXTLEN, asked first, say);
//! - structures, laid out for the receiving process (pointer-sized fields
//!   4 or 8 bytes, a HELPINFO's cbSize 28 or 40), in, back or both;
//! - WM_COPYDATA's data; EM_GETSEL's, CB_GETEDITSEL's (#1567) and
//!   SBM_GETRANGE's two DWORDs (out).
//!
//! A pointer the sender cannot read is not sent: SendMessageTimeout gives
//! 0 and leaves the last error. WM_CREATE and WM_NCCREATE are refused
//! (ERROR_ACCESS_DENIED, as WM_NOTIFY is), WM_MDICREATE answered 0 without
//! reaching the window (a window that is no MDI client was measured). The
//! common controls' structures (LVM_*, TVM_*, TB_*, ...) are not copied:
//! their pointer arrives as it is, and a program puts the structure into
//! the other process itself (VirtualAllocEx and WriteProcessMemory).
//! Handles pass as they are (WM_DROPFILES' HDROP sent, WM_PAINT's and
//! WM_ERASEBKGND's HDC), but a posted WM_DROPFILES takes its HDROP's
//! files along.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemory;
use crate::kernel::syscall::widen;
use crate::win32::x64::{Layout, F};

pub const WM_CREATE: u32 = 0x0001;
pub const WM_SETTEXT: u32 = 0x000C;
pub const WM_GETTEXT: u32 = 0x000D;
pub const WM_GETTEXTLENGTH: u32 = 0x000E;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_ERASEBKGND: u32 = 0x0014;
/// WM_SETTINGCHANGE (WM_WININICHANGE): lParam a section's name.
pub const WM_SETTINGCHANGE: u32 = 0x001A;
/// WM_DEVMODECHANGE: lParam a device's name.
pub const WM_DEVMODECHANGE: u32 = 0x001B;
/// WM_GETMINMAXINFO: lParam a MINMAXINFO (five POINTs, 40 bytes).
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_DRAWITEM: u32 = 0x002B;
pub const WM_MEASUREITEM: u32 = 0x002C;
pub const WM_DELETEITEM: u32 = 0x002D;
pub const WM_COMPAREITEM: u32 = 0x0039;
pub const WM_WINDOWPOSCHANGING: u32 = 0x0046;
pub const WM_WINDOWPOSCHANGED: u32 = 0x0047;
pub const WM_COPYDATA: u32 = 0x004A;
/// WM_NOTIFY: lParam an NMHDR, which Windows does not copy.
pub const WM_NOTIFY: u32 = 0x004E;
/// WM_HELP: lParam a HELPINFO.
pub const WM_HELP: u32 = 0x0053;
pub const WM_STYLECHANGING: u32 = 0x007C;
pub const WM_STYLECHANGED: u32 = 0x007D;
pub const WM_NCCREATE: u32 = 0x0081;
pub const WM_NCCALCSIZE: u32 = 0x0083;
pub const EM_GETSEL: u32 = 0x00B0;
pub const EM_GETRECT: u32 = 0x00B2;
pub const EM_SETRECT: u32 = 0x00B3;
pub const EM_SETRECTNP: u32 = 0x00B4;
/// EM_REPLACESEL: lParam the text.
pub const EM_REPLACESEL: u32 = 0x00C2;
pub const EM_GETLINE: u32 = 0x00C4;
pub const EM_SETTABSTOPS: u32 = 0x00CB;
pub const SBM_GETRANGE: u32 = 0x00E3;
pub const SBM_SETSCROLLINFO: u32 = 0x00E9;
pub const SBM_GETSCROLLINFO: u32 = 0x00EA;
pub const CB_GETEDITSEL: u32 = 0x0140;
pub const CB_ADDSTRING: u32 = 0x0143;
pub const CB_DIR: u32 = 0x0145;
pub const CB_GETLBTEXT: u32 = 0x0148;
pub const CB_GETLBTEXTLEN: u32 = 0x0149;
pub const CB_INSERTSTRING: u32 = 0x014A;
pub const CB_FINDSTRING: u32 = 0x014C;
pub const CB_SELECTSTRING: u32 = 0x014D;
pub const CB_GETDROPPEDCONTROLRECT: u32 = 0x0152;
pub const CB_FINDSTRINGEXACT: u32 = 0x0158;
/// LB_ADDSTRING: lParam the text (or, for an owner-drawn list without
/// LBS_HASSTRINGS, the item's data).
pub const LB_ADDSTRING: u32 = 0x0180;
pub const LB_INSERTSTRING: u32 = 0x0181;
pub const LB_GETTEXT: u32 = 0x0189;
pub const LB_GETTEXTLEN: u32 = 0x018A;
pub const LB_SELECTSTRING: u32 = 0x018C;
pub const LB_DIR: u32 = 0x018D;
pub const LB_FINDSTRING: u32 = 0x018F;
pub const LB_GETSELITEMS: u32 = 0x0191;
pub const LB_SETTABSTOPS: u32 = 0x0192;
pub const LB_ADDFILE: u32 = 0x0196;
pub const LB_GETITEMRECT: u32 = 0x0198;
pub const LB_FINDSTRINGEXACT: u32 = 0x01A2;
/// WM_SIZING and WM_MOVING: lParam a RECT.
pub const WM_SIZING: u32 = 0x0214;
pub const WM_MOVING: u32 = 0x0216;
pub const WM_MDICREATE: u32 = 0x0220;
pub const WM_DROPFILES: u32 = 0x0233;
pub const WM_ASKCBFORMATNAME: u32 = 0x030C;

use F::{A, D, P};

/// HELPINFO { cbSize, iContextType, iCtrlId, hItemHandle, dwContextId,
/// MousePos }: 28 bytes, 40 in a 64-bit process.
pub const HELPINFO: Layout = Layout::sized(&[D, D, D, P, P, A(2)]);
/// NCCALCSIZE_PARAMS { RECT rgrc[3]; WINDOWPOS *lppos }.
pub const NCCALCSIZE_PARAMS: Layout = Layout::new(&[A(12), P]);
pub const COMPAREITEMSTRUCT: Layout = Layout::new(&[D, D, P, D, P, D, P, D]);
pub const DELETEITEMSTRUCT: Layout = Layout::new(&[D, D, D, P, P]);
const RECT: Layout = Layout::new(&[A(4)]);
/// SCROLLINFO: seven 32-bit fields.
const SCROLLINFO: Layout = Layout::new(&[A(7)]);
/// MINMAXINFO: five POINTs.
const MINMAXINFO: Layout = Layout::new(&[A(10)]);
/// STYLESTRUCT { styleOld, styleNew }.
const STYLESTRUCT: Layout = Layout::new(&[A(2)]);

/// Which way a structure is copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Into the receiver only.
    In,
    /// Into the receiver, and what it left there back.
    Both,
    /// Not copied in (the receiver's buffer is its own), but back.
    Out,
}

/// How many characters a text answered fits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    /// wParam's.
    WParam,
    /// The buffer's first WORD's (EM_GETLINE).
    FirstWord,
    /// What the message (LB_GETTEXTLEN, CB_GETLBTEXTLEN) asked of the
    /// window first says, and one.
    Asked(u32),
}

/// What a message carries to another process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carry {
    /// Its values as they are.
    Value,
    /// lParam a text, to its end.
    Text,
    /// lParam a text, unless the receiving list or combo box keeps no
    /// strings: then the value as it is.
    ListText,
    /// lParam a buffer the window puts a text in.
    TextOut(Room),
    /// lParam a structure.
    Struct(Layout, Way),
    /// lParam wParam INTs (tab stops in, selected items out).
    Ints(Way),
    /// wParam and lParam each a DWORD the window sets (either may be 0).
    TwoOut,
    /// WM_COPYDATA's COPYDATASTRUCT and its data.
    CopyData,
    /// WM_NCCALCSIZE: wParam TRUE a NCCALCSIZE_PARAMS and its WINDOWPOS,
    /// FALSE a RECT; both ways.
    NcCalcSize,
}

impl PartialEq for Layout {
    fn eq(&self, other: &Self) -> bool {
        self.sized == other.sized && self.fields.len() == other.fields.len() && self.fields.iter().zip(other.fields).all(|(a, b)| a.size_align(true) == b.size_align(true) && a.size_align(false) == b.size_align(false))
    }
}

impl Eq for Layout {}

/// What `message` carries to another process's window (#1537).
pub fn carry(message: u32) -> Carry {
    use crate::win32::x64::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, WINDOWPOS};
    match message {
        WM_SETTEXT | WM_SETTINGCHANGE | WM_DEVMODECHANGE | EM_REPLACESEL | LB_DIR | LB_ADDFILE | CB_DIR => Carry::Text,
        LB_ADDSTRING | LB_INSERTSTRING | LB_FINDSTRING | LB_FINDSTRINGEXACT | LB_SELECTSTRING | CB_ADDSTRING | CB_INSERTSTRING | CB_FINDSTRING | CB_FINDSTRINGEXACT | CB_SELECTSTRING => Carry::ListText,
        WM_GETTEXT | WM_ASKCBFORMATNAME => Carry::TextOut(Room::WParam),
        EM_GETLINE => Carry::TextOut(Room::FirstWord),
        LB_GETTEXT => Carry::TextOut(Room::Asked(LB_GETTEXTLEN)),
        CB_GETLBTEXT => Carry::TextOut(Room::Asked(CB_GETLBTEXTLEN)),
        LB_GETITEMRECT | EM_SETRECT | EM_SETRECTNP | WM_SIZING | WM_MOVING => Carry::Struct(RECT, Way::Both),
        CB_GETDROPPEDCONTROLRECT | EM_GETRECT => Carry::Struct(RECT, Way::Out),
        SBM_GETSCROLLINFO | SBM_SETSCROLLINFO => Carry::Struct(SCROLLINFO, Way::Both),
        WM_GETMINMAXINFO => Carry::Struct(MINMAXINFO, Way::Both),
        WM_WINDOWPOSCHANGING => Carry::Struct(WINDOWPOS, Way::Both),
        WM_WINDOWPOSCHANGED => Carry::Struct(WINDOWPOS, Way::In),
        WM_STYLECHANGING => Carry::Struct(STYLESTRUCT, Way::Both),
        WM_STYLECHANGED => Carry::Struct(STYLESTRUCT, Way::In),
        WM_HELP => Carry::Struct(HELPINFO, Way::In),
        WM_DRAWITEM => Carry::Struct(DRAWITEMSTRUCT, Way::In),
        WM_MEASUREITEM => Carry::Struct(MEASUREITEMSTRUCT, Way::Both),
        WM_COMPAREITEM => Carry::Struct(COMPAREITEMSTRUCT, Way::In),
        WM_DELETEITEM => Carry::Struct(DELETEITEMSTRUCT, Way::In),
        LB_SETTABSTOPS | EM_SETTABSTOPS => Carry::Ints(Way::In),
        LB_GETSELITEMS => Carry::Ints(Way::Out),
        EM_GETSEL | CB_GETEDITSEL | SBM_GETRANGE => Carry::TwoOut,
        WM_COPYDATA => Carry::CopyData,
        WM_NCCALCSIZE => Carry::NcCalcSize,
        _ => Carry::Value,
    }
}

/// Whether PostMessage (and SendNotifyMessage to one window) of `message`
/// to another process is refused with ERROR_MESSAGE_SYNC_ONLY, whatever its
/// parameters, as measured on Windows (#1522, #1537): the messages copied
/// when sent but LB_DIR and CB_DIR, the ones whose answer or creation
/// structure they are (WM_GETTEXTLENGTH, LB_GETTEXTLEN, CB_GETLBTEXTLEN,
/// WM_CREATE, WM_NCCREATE, WM_MDICREATE), and WM_ERASEBKGND. Posted
/// WM_PAINT, WM_DROPFILES, EM_SETCUEBANNER and the common controls'
/// messages go.
pub fn sync_only(message: u32) -> bool {
    match carry(message) {
        Carry::Value => matches!(message, WM_GETTEXTLENGTH | LB_GETTEXTLEN | CB_GETLBTEXTLEN | WM_CREATE | WM_NCCREATE | WM_MDICREATE | WM_ERASEBKGND),
        // (A posted CB_GETEDITSEL was not measured: it goes, as before
        // its DWORDs were copied, #1567.)
        _ => !matches!(message, LB_DIR | CB_DIR | CB_GETEDITSEL),
    }
}

/// Whether the receiver's buffer comes back to the sender.
pub fn copied_back(message: u32) -> bool {
    matches!(carry(message), Carry::TextOut(_) | Carry::Struct(_, Way::Both | Way::Out) | Carry::Ints(Way::Out) | Carry::TwoOut | Carry::NcCalcSize)
}

/// What the sender gives, read out of its memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Carried {
    /// Nothing to copy: the values go as they are.
    Nothing,
    /// What is copied (in the form [`lay_out`] takes).
    Data(Vec<u8>),
    /// A pointer the sender cannot read: not sent (but see
    /// [`Carry::ListText`]).
    Unreadable,
}

/// A structure in the layout of a 32-bit (`from_x64` false) or 64-bit
/// process, in the other's: each field where it goes there, pointer-sized
/// ones widened (`widen`) or cut to their low half.
pub fn relayout(layout: &Layout, bytes: &[u8], from_x64: bool, to_x64: bool) -> Vec<u8> {
    let (from, _) = layout.offsets(from_x64);
    let (to, size) = layout.offsets(to_x64);
    let mut out = vec![0u8; size as usize];
    for (index, field) in layout.fields.iter().enumerate() {
        let (from_size, _) = field.size_align(from_x64);
        let (to_size, _) = field.size_align(to_x64);
        let at = from[index] as usize;
        let mut value = bytes.get(at..at + from_size as usize).map(<[u8]>::to_vec).unwrap_or_else(|| vec![0; from_size as usize]);
        if matches!(field, F::P) && from_size != to_size {
            value = if to_size == 8 {
                widen(u32::from_le_bytes(value[..4].try_into().unwrap())).to_le_bytes().to_vec()
            } else {
                value[..4].to_vec()
            };
        }
        let at = to[index] as usize;
        out[at..at + to_size as usize].copy_from_slice(&value);
    }
    if layout.sized {
        out[..4].copy_from_slice(&size.to_le_bytes());
    }
    out
}

/// A text of `wide` units at `at`, with its terminating zero.
fn read_text(at: u32, wide: bool, read: &mut dyn FnMut(u32, u32) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let unit = if wide { 2 } else { 1 };
    let mut out = Vec::new();
    let mut at = at;
    loop {
        let chunk = read(at, unit)?;
        out.extend_from_slice(&chunk);
        if chunk.iter().all(|&b| b == 0) || out.len() > 1 << 20 {
            return Some(out);
        }
        at += unit;
    }
}

/// What a message's pointers point to, read from the sender's memory
/// (`read(address, length)`), in the form the receiver lays out
/// (structures in the 64-bit layout). `wide`: a W sender; `x64`: a 64-bit
/// one.
pub fn carried(message: u32, wparam: u32, lparam: u32, wide: bool, x64: bool, read: &mut dyn FnMut(u32, u32) -> Option<Vec<u8>>) -> Carried {
    let found = |data: Option<Vec<u8>>| data.map_or(Carried::Unreadable, Carried::Data);
    let unit = if wide { 2 } else { 1 };
    match carry(message) {
        Carry::Value => Carried::Nothing,
        // (EM_GETSEL's and CB_GETEDITSEL's window gets two DWORDs even
        // when the sender gave none, #1608.)
        Carry::TwoOut if wparam == 0 && lparam == 0 && !matches!(message, EM_GETSEL | CB_GETEDITSEL) => Carried::Nothing,
        Carry::TwoOut => Carried::Data(vec![0; 8]),
        _ if lparam == 0 => Carried::Nothing,
        // (A value below 64 KiB is none of these texts' pointers, #1522.)
        Carry::Text if lparam < 0x10000 && matches!(message, WM_SETTINGCHANGE | WM_DEVMODECHANGE | EM_REPLACESEL) => Carried::Nothing,
        Carry::Text | Carry::ListText => found(read_text(lparam, wide, read)),
        Carry::TextOut(room) => {
            let units = match room {
                Room::WParam => wparam.min(1 << 20),
                Room::FirstWord => match read(lparam, 2) {
                    Some(word) => u32::from(u16::from_le_bytes([word[0], word[1]])),
                    None => return Carried::Unreadable,
                },
                // (The receiver asks the window.)
                Room::Asked(_) => return if read(lparam, 1).is_some() { Carried::Data(Vec::new()) } else { Carried::Unreadable },
            };
            if read(lparam, 1).is_none() {
                return Carried::Unreadable;
            }
            let mut buffer = vec![0; (units * unit) as usize];
            if room == Room::FirstWord {
                // (Its first WORD is copied in: the room there is.)
                buffer.resize(buffer.len().max(2), 0);
                buffer[..2].copy_from_slice(&(units as u16).to_le_bytes());
            }
            Carried::Data(buffer)
        }
        Carry::Struct(layout, way) => {
            let size = layout.size(x64);
            match read(lparam, size) {
                Some(_) if way == Way::Out => Carried::Data(vec![0; layout.size(true) as usize]),
                Some(bytes) => Carried::Data(relayout(&layout, &bytes, x64, true)),
                None => Carried::Unreadable,
            }
        }
        Carry::Ints(way) => {
            let len = wparam.min(1 << 16) * 4;
            match read(lparam, len.max(1)) {
                Some(bytes) if way == Way::In => Carried::Data(bytes[..len as usize].to_vec()),
                Some(_) => Carried::Data(vec![0; len as usize]),
                None => Carried::Unreadable,
            }
        }
        Carry::NcCalcSize if wparam == 0 => found(read(lparam, 16)),
        Carry::NcCalcSize => {
            let Some(params) = read(lparam, NCCALCSIZE_PARAMS.size(x64)) else { return Carried::Unreadable };
            let mut out = relayout(&NCCALCSIZE_PARAMS, &params, x64, true);
            let pos = u32::from_le_bytes(params[48..52].try_into().unwrap());
            let layout = crate::win32::x64::WINDOWPOS;
            if let Some(bytes) = (pos != 0).then(|| read(pos, layout.size(x64))).flatten() {
                out.extend(relayout(&layout, &bytes, x64, true));
            }
            Carried::Data(out)
        }
        // COPYDATASTRUCT { ULONG_PTR dwData; DWORD cbData; PVOID lpData }:
        // 12 bytes in a 32-bit process, 24 in a 64-bit one (dwData and
        // lpData 8 bytes, cbData padded to 8). Copied as dwData (8 bytes),
        // cbData (4) and the data, whatever the layout, so that either
        // kind of process can receive it (#120).
        Carry::CopyData => {
            let (size_at, pointer_at, header_len) = if x64 { (8, 16, 24) } else { (4, 8, 12) };
            let Some(header) = read(lparam, header_len) else { return Carried::Unreadable };
            let word = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
            let dw_data = if x64 { u64::from_le_bytes(header[0..8].try_into().unwrap()) } else { u64::from(word(0)) };
            let size = word(size_at);
            // Guest pointers are below 4 GiB (the high half of a 64-bit
            // one is 0).
            let at = word(pointer_at);
            let mut out = dw_data.to_le_bytes().to_vec();
            out.extend_from_slice(&size.to_le_bytes());
            if size > 0 && at != 0 {
                match read(at, size.min(64 << 20)) {
                    Some(bytes) => out.extend(bytes),
                    None => return Carried::Unreadable,
                }
            }
            Carried::Data(out)
        }
    }
}

/// [`carried`]'s data, None when nothing is copied (or what is pointed to
/// cannot be read; a list string's is then empty: the receiving box may
/// keep no strings and take the value).
pub fn marshal(message: u32, wparam: u32, lparam: u32, wide: bool, x64: bool, read: &mut dyn FnMut(u32, u32) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    match carried(message, wparam, lparam, wide, x64, read) {
        Carried::Data(data) => Some(data),
        Carried::Unreadable if carry(message) == Carry::ListText => Some(Vec::new()),
        _ => None,
    }
}

/// What the receiver lays out at `at` (`x64`: a 64-bit receiver): the
/// bytes to write there and the wParam and lParam its window gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Laid {
    pub bytes: Vec<u8>,
    pub wparam: u32,
    pub lparam: u32,
}

/// Lay out a marshalled `data` at `at` (`wparam`, `lparam`: the sender's).
pub fn lay_out(message: u32, wparam: u32, lparam: u32, data: &[u8], at: u32, x64: bool) -> Laid {
    let laid = |bytes: Vec<u8>| Laid { bytes, wparam, lparam: at };
    match carry(message) {
        Carry::Struct(layout, _) => laid(relayout(&layout, data, true, x64)),
        Carry::TwoOut if matches!(message, EM_GETSEL | CB_GETEDITSEL) => Laid { bytes: vec![0; 8], wparam: at, lparam: at + 4 },
        Carry::TwoOut => Laid { bytes: vec![0; 8], wparam: if wparam != 0 { at } else { 0 }, lparam: if lparam != 0 { at + 4 } else { 0 } },
        Carry::NcCalcSize if wparam != 0 => {
            let params = data.get(..56).unwrap_or(data);
            let mut bytes = relayout(&NCCALCSIZE_PARAMS, params, true, x64);
            let pos = data.get(56..).filter(|pos| !pos.is_empty());
            let size = bytes.len() as u32;
            let pointer = if pos.is_some() { at + size } else { 0 };
            if x64 {
                bytes[48..56].copy_from_slice(&u64::from(pointer).to_le_bytes());
            } else {
                bytes[48..52].copy_from_slice(&pointer.to_le_bytes());
            }
            if let Some(pos) = pos {
                bytes.extend(relayout(&crate::win32::x64::WINDOWPOS, pos, true, x64));
            }
            laid(bytes)
        }
        Carry::CopyData => {
            // The header in the receiver's layout, then the data, the
            // header's pointer to it fixed up.
            let field = |range: std::ops::Range<usize>| {
                let mut bytes = data.get(range.clone()).unwrap_or(&[]).to_vec();
                bytes.resize(range.len(), 0);
                bytes
            };
            let (dw_data, size, bytes) = (field(0..8), field(8..12), data.get(12..).unwrap_or(&[]));
            let header_len = if x64 { 24 } else { 12 };
            let pointer = if bytes.is_empty() { 0 } else { at + header_len };
            let mut out = Vec::with_capacity(header_len as usize + bytes.len());
            if x64 {
                out.extend_from_slice(&dw_data);
                out.extend_from_slice(&size);
                out.extend_from_slice(&[0; 4]);
                out.extend_from_slice(&u64::from(pointer).to_le_bytes());
            } else {
                out.extend_from_slice(&dw_data[..4]);
                out.extend_from_slice(&size);
                out.extend_from_slice(&pointer.to_le_bytes());
            }
            out.extend_from_slice(bytes);
            laid(out)
        }
        _ => laid(data.to_vec()),
    }
}

/// `lay_out`'s bytes and lParam.
pub fn unmarshal(message: u32, data: &[u8], at: u32, x64: bool) -> (Vec<u8>, u32) {
    let laid = lay_out(message, 0, at, data, at, x64);
    (laid.bytes, laid.lparam)
}

/// What goes back to the sender from `laid` at `at` in the receiver
/// (`x64`) after its window answered: a text up to its end (`wide` units;
/// all the room there is if it has none), a structure in the 64-bit
/// layout, the INTs, the two DWORDs. None: nothing goes back.
pub fn read_back(message: u32, laid: &Laid, at: u32, wide: bool, x64: bool, memory: &mut dyn GuestMemory) -> Option<Vec<u8>> {
    if !copied_back(message) {
        return None;
    }
    let len = laid.bytes.len();
    match carry(message) {
        Carry::TextOut(_) => {
            let unit = if wide { 2 } else { 1 };
            let bytes = memory.read_bytes(at, len)?;
            let end = bytes.chunks(unit).position(|c| c.iter().all(|&b| b == 0)).map_or(len, |i| (i + 1) * unit);
            Some(bytes[..end.min(len)].to_vec())
        }
        Carry::Struct(layout, _) => Some(relayout(&layout, &memory.read_bytes(at, len)?, x64, true)),
        Carry::NcCalcSize if laid.wparam != 0 => {
            let size = NCCALCSIZE_PARAMS.size(x64) as usize;
            let mut out = relayout(&NCCALCSIZE_PARAMS, &memory.read_bytes(at, size)?, x64, true);
            if len > size {
                let pos = memory.read_bytes(at + size as u32, len - size)?;
                out.extend(relayout(&crate::win32::x64::WINDOWPOS, &pos, x64, true));
            }
            Some(out)
        }
        _ => memory.read_bytes(at, len),
    }
}

/// Write what came back (`data`, from [`read_back`]) into the sender's
/// memory (`x64`) where its pointers point.
pub fn write_back(message: u32, wparam: u32, lparam: u32, data: &[u8], x64: bool, memory: &mut dyn GuestMemory) {
    match carry(message) {
        Carry::Struct(layout, _) => {
            let _ = memory.write_bytes(lparam, &relayout(&layout, data, true, x64));
        }
        Carry::TwoOut => {
            for (at, part) in [(wparam, data.get(0..4)), (lparam, data.get(4..8))] {
                if let (true, Some(part)) = (at != 0, part) {
                    let _ = memory.write_bytes(at, part);
                }
            }
        }
        Carry::NcCalcSize if wparam != 0 => {
            // The three rectangles; the WINDOWPOS where the sender's
            // lppos points.
            let params = relayout(&NCCALCSIZE_PARAMS, data.get(..56).unwrap_or(data), true, x64);
            let _ = memory.write_bytes(lparam, &params[..48]);
            let pos = memory.read_u32(lparam + 48).unwrap_or(0);
            if let Some(bytes) = data.get(56..).filter(|b| !b.is_empty() && pos != 0) {
                let _ = memory.write_bytes(pos, &relayout(&crate::win32::x64::WINDOWPOS, bytes, true, x64));
            }
        }
        _ if lparam != 0 => {
            let _ = memory.write_bytes(lparam, data);
        }
        _ => {}
    }
}

/// Whether a list or combo box string message for `class` (the receiving
/// window's, with `style` and whether it is a combo box) is a value: the
/// box is owner-drawn without LBS_HASSTRINGS or CBS_HASSTRINGS, as Windows
/// passes it then (#1537).
pub fn list_value(message: u32, class: &str, combo: bool, style: u32) -> bool {
    if carry(message) != Carry::ListText {
        return false;
    }
    if message >= LB_ADDSTRING {
        let list = class.eq_ignore_ascii_case("ListBox") || class.eq_ignore_ascii_case("ComboLBox");
        // LBS_OWNERDRAWFIXED/VARIABLE, LBS_HASSTRINGS.
        list && style & 0x30 != 0 && style & 0x40 == 0
    } else {
        let combo = combo || class.eq_ignore_ascii_case("ComboBox");
        // CBS_OWNERDRAWFIXED/VARIABLE, CBS_HASSTRINGS.
        combo && style & 0x30 != 0 && style & 0x200 == 0
    }
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
