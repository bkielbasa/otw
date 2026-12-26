//! The firmware's boot entry for an installed OTW (#2274): `Boot####`
//! with a load option that names the new EFI system partition and the
//! kernel on it, and that number put into `BootOrder`.
//!
//! The running kernel cannot write firmware variables: it leaves the boot
//! services before it looks at a disk and keeps no runtime services. So
//! the install only leaves a request ([`Request`], the file
//! [`REQUEST_FILE`]) on two boot partitions — the new one and the one OTW
//! runs from — and whichever of the two kernels starts next carries it
//! out before it leaves the boot services ([`register`]), while the
//! firmware's SetVariable is called the way the firmware expects. The
//! other one finds the entry there and changes nothing.
//!
//! What is written: one `Boot####` (a number no entry has, or the one an
//! entry described "OTW" has) and `BootOrder`. No entry is deleted, no
//! other variable is touched, and a `BootOrder` that cannot be read whole
//! is not written. The code that runs before the kernel has a heap
//! ([`Request::parse`], [`load_option`], [`order_with`], [`register`])
//! allocates nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::string::String;

/// The request, on a boot partition (OTW's FAT32 paths). A short name:
/// the firmware's FAT driver reads it before the kernel has its own.
pub const REQUEST_FILE: &str = "EFI/OTW/ENTRY.TXT";
/// The same file as the firmware names it.
pub const REQUEST_UEFI: &str = "\\EFI\\OTW\\ENTRY.TXT";
/// What the entry is called in the firmware's boot menu, and what OTW
/// knows its own entry by.
pub const DESCRIPTION: &str = "OTW";
/// EFI_VARIABLE_NON_VOLATILE | BOOTSERVICE_ACCESS | RUNTIME_ACCESS: what
/// `Boot####` and `BootOrder` have (UEFI 2.10, 3.3).
pub const ATTRIBUTES: u32 = 7;
/// LOAD_OPTION_ACTIVE.
const ACTIVE: u32 = 1;
const HEADER: &str = "OTW-BOOT-ENTRY 1";
const PATH_MAX: usize = 96;
/// The largest load option and `BootOrder` looked at.
const OPTION_MAX: usize = 1024;
const ORDER_MAX: usize = 512;

/// What to add to the firmware: the partition and the file on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    /// The partition's own GUID, as its table stores it.
    pub partition: [u8; 16],
    /// Its number in the table, from 1.
    pub number: u32,
    /// Its first sector and how many it has.
    pub start: u64,
    pub sectors: u64,
    path: [u8; PATH_MAX],
    path_len: usize,
    /// Whether OTW goes first in `BootOrder`.
    pub start_first: bool,
}

fn hex(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

fn number(text: &[u8]) -> Option<u64> {
    if text.is_empty() || text.len() > 19 {
        return None;
    }
    text.iter().try_fold(0u64, |value, digit| digit.is_ascii_digit().then(|| value * 10 + (digit - b'0') as u64))
}

impl Request {
    /// A request for the file `path` (`\EFI\...`, ASCII) on a partition;
    /// None for a path the firmware could not be given.
    pub fn new(partition: [u8; 16], number: u32, start: u64, sectors: u64, path: &str, start_first: bool) -> Option<Self> {
        let bytes = path.as_bytes();
        let sound = bytes.len() > 1 && bytes.len() <= PATH_MAX && bytes[0] == b'\\' && bytes.iter().all(|b| b.is_ascii_graphic() || *b == b' ');
        if !sound || partition == [0; 16] || number == 0 || sectors == 0 {
            return None;
        }
        let mut kept = [0u8; PATH_MAX];
        kept[..bytes.len()].copy_from_slice(bytes);
        Some(Self { partition, number, start, sectors, path: kept, path_len: bytes.len(), start_first })
    }

    /// The file on the partition: `\EFI\BOOT\BOOTX64.EFI`.
    pub fn path(&self) -> &str {
        core::str::from_utf8(&self.path[..self.path_len]).unwrap_or("")
    }

    /// The request as its file holds it.
    pub fn text(&self) -> String {
        let partition: String = self.partition.iter().map(|byte| format!("{byte:02X}")).collect();
        format!("{HEADER}\npartition={partition}\nnumber={}\nstart={}\nsectors={}\npath={}\nfirst={}\n", self.number, self.start, self.sectors, self.path(), self.start_first as u8)
    }

    /// The request a file holds; None for anything but a whole one.
    pub fn parse(file: &[u8]) -> Option<Self> {
        let mut lines = file.split(|byte| *byte == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line));
        if lines.next()? != HEADER.as_bytes() {
            return None;
        }
        let (mut partition, mut part_number, mut start, mut sectors, mut path, mut first) = (None, None, None, None, None, None);
        for line in lines.filter(|line| !line.is_empty()) {
            let at = line.iter().position(|byte| *byte == b'=')?;
            let (name, value) = (&line[..at], &line[at + 1..]);
            match name {
                b"partition" => {
                    let mut guid = [0u8; 16];
                    if value.len() != 32 {
                        return None;
                    }
                    for (byte, pair) in guid.iter_mut().zip(value.chunks(2)) {
                        *byte = hex(pair[0])? << 4 | hex(pair[1])?;
                    }
                    partition = Some(guid);
                }
                b"number" => part_number = Some(u32::try_from(number(value)?).ok()?),
                b"start" => start = Some(number(value)?),
                b"sectors" => sectors = Some(number(value)?),
                b"path" => path = Some(core::str::from_utf8(value).ok()?),
                b"first" => first = Some(number(value)? == 1),
                _ => return None,
            }
        }
        Self::new(partition?, part_number?, start?, sectors?, path?, first?)
    }
}

/// The `EFI_LOAD_OPTION` for `request` in `out` (UEFI 2.10, 3.1.3): how
/// long it is. Active; described `description`; its device path a hard
/// drive media node (the GPT partition by its GUID, number, start and
/// size), a file path node and the end node; no optional data.
pub fn load_option(out: &mut [u8], description: &str, request: &Request) -> Option<usize> {
    let name_bytes = (description.encode_utf16().count() + 1) * 2;
    let file_node = 4 + (request.path_len + 1) * 2;
    let (drive_node, end_node) = (42, 4);
    let paths = drive_node + file_node + end_node;
    let total = 6 + name_bytes + paths;
    if total > out.len() || paths > u16::MAX as usize {
        return None;
    }
    out[..4].copy_from_slice(&ACTIVE.to_le_bytes());
    out[4..6].copy_from_slice(&(paths as u16).to_le_bytes());
    let mut at = 6;
    for unit in description.encode_utf16().chain([0]) {
        out[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        at += 2;
    }
    // Media device path (4), hard drive (1), 42 bytes.
    out[at..at + 4].copy_from_slice(&[4, 1, drive_node as u8, 0]);
    out[at + 4..at + 8].copy_from_slice(&request.number.to_le_bytes());
    out[at + 8..at + 16].copy_from_slice(&request.start.to_le_bytes());
    out[at + 16..at + 24].copy_from_slice(&request.sectors.to_le_bytes());
    out[at + 24..at + 40].copy_from_slice(&request.partition);
    // A GUID partition table (2), the signature a GUID (2).
    out[at + 40] = 2;
    out[at + 41] = 2;
    at += drive_node;
    // Media device path (4), file path (4): the name in UTF-16 with a NUL.
    out[at..at + 2].copy_from_slice(&[4, 4]);
    out[at + 2..at + 4].copy_from_slice(&(file_node as u16).to_le_bytes());
    at += 4;
    for byte in request.path[..request.path_len].iter().chain(&[0]) {
        out[at..at + 2].copy_from_slice(&(*byte as u16).to_le_bytes());
        at += 2;
    }
    // End of the whole path.
    out[at..at + 4].copy_from_slice(&[0x7F, 0xFF, 4, 0]);
    Some(at + 4)
}

/// Whether the load option `option` is described `description`.
pub fn described(option: &[u8], description: &str) -> bool {
    let Some(name) = option.get(6..) else {
        return false;
    };
    let mut units = name.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    description.encode_utf16().all(|unit| units.next() == Some(unit)) && units.next() == Some(0)
}

/// `order` (a `BootOrder`: 16-bit numbers) with entry `number` in it, in
/// `out`: how long it is. `first` puts it first; otherwise it stays
/// where it is, or goes last when it is new. Every other number stays, in
/// its order; `number` is there once. None for an order of odd length or
/// one that does not fit.
pub fn order_with(order: &[u8], number: u16, first: bool, out: &mut [u8]) -> Option<usize> {
    if order.len() % 2 != 0 {
        return None;
    }
    let numbers = || order.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    let there = numbers().any(|n| n == number);
    let mut at = 0;
    let mut put = |n: u16| {
        out.get_mut(at..at + 2)?.copy_from_slice(&n.to_le_bytes());
        at += 2;
        Some(())
    };
    if first {
        put(number)?;
    }
    let mut seen = first;
    for n in numbers() {
        if n == number {
            // Once: where it was.
            if seen {
                continue;
            }
            seen = true;
        }
        put(n)?;
    }
    if !there && !first {
        put(number)?;
    }
    Some(at)
}

/// What reading a firmware variable gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    /// So many bytes, in the buffer.
    Found(usize),
    /// There is no such variable.
    Missing,
    /// It could not be read (or is larger than the buffer).
    Failed,
}

/// The firmware's global variables (`EFI_GLOBAL_VARIABLE`), by name.
pub trait Variables {
    fn get(&mut self, name: &str, buffer: &mut [u8]) -> Read;
    /// Write `data` with [`ATTRIBUTES`]; whether it was taken.
    fn set(&mut self, name: &str, data: &[u8]) -> bool;
}

/// What became of the entry's own variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A new one, under a number no entry had.
    Made,
    /// The entry described "OTW" that was there, written anew.
    Rewritten,
    /// It was there, byte for byte.
    Kept,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registered {
    /// The entry is `Boot####` of this number.
    pub number: u16,
    pub entry: Entry,
    /// Whether `BootOrder` was written.
    pub order_changed: bool,
}

/// Why no entry was made. Nothing was written unless said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The request does not fit a load option.
    Request,
    /// `BootOrder` could not be read whole, or is not a list of numbers.
    Order,
    /// Every number from 0000 to 00FF has an entry.
    NoNumber,
    /// The firmware did not take the entry.
    EntryNotWritten(u16),
    /// The entry was written; the firmware did not take `BootOrder`.
    OrderNotWritten(u16),
}

/// `Boot0001` for 1.
pub fn entry_name(number: u16) -> [u8; 8] {
    let mut name = *b"Boot0000";
    for (slot, shift) in name[4..].iter_mut().zip([12, 8, 4, 0]) {
        *slot = b"0123456789ABCDEF"[(number >> shift & 0xF) as usize];
    }
    name
}

/// Carry `request` out: the entry under a number of its own (the one an
/// entry described "OTW" has, else the lowest free), then `BootOrder`
/// with that number in it. Entries of others are read, never written.
pub fn register(variables: &mut dyn Variables, request: &Request) -> Result<Registered, Refused> {
    let mut ours = [0u8; OPTION_MAX];
    let length = load_option(&mut ours, DESCRIPTION, request).ok_or(Refused::Request)?;
    let ours = &ours[..length];
    let mut order = [0u8; ORDER_MAX];
    let order = match variables.get("BootOrder", &mut order) {
        Read::Found(length) if length <= ORDER_MAX && length % 2 == 0 => &order[..length],
        Read::Missing => &order[..0],
        _ => return Err(Refused::Order),
    };
    // The entries the order names, then every number to 00FF.
    let listed = order.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    let (mut own, mut free) = (None, None);
    let mut there = [0u8; OPTION_MAX];
    for number in listed.chain(0..=0xFF) {
        let name = entry_name(number);
        let name = core::str::from_utf8(&name).unwrap_or("");
        match variables.get(name, &mut there) {
            Read::Found(length) if length <= OPTION_MAX && described(&there[..length], DESCRIPTION) => {
                own = Some((number, &there[..length] == ours));
                break;
            }
            // (Only among the low numbers: the order's are taken.)
            Read::Missing if free.is_none() && number <= 0xFF && !order.chunks_exact(2).any(|pair| u16::from_le_bytes([pair[0], pair[1]]) == number) => free = Some(number),
            _ => {}
        }
    }
    let (number, entry) = match (own, free) {
        (Some((number, true)), _) => (number, Entry::Kept),
        (Some((number, false)), _) => (number, Entry::Rewritten),
        (None, Some(number)) => (number, Entry::Made),
        (None, None) => return Err(Refused::NoNumber),
    };
    let mut new_order = [0u8; ORDER_MAX + 2];
    let new_length = order_with(order, number, request.start_first, &mut new_order).ok_or(Refused::Order)?;
    let name = entry_name(number);
    if entry != Entry::Kept && !variables.set(core::str::from_utf8(&name).unwrap_or(""), ours) {
        return Err(Refused::EntryNotWritten(number));
    }
    let order_changed = &new_order[..new_length] != order;
    if order_changed && !variables.set("BootOrder", &new_order[..new_length]) {
        return Err(Refused::OrderNotWritten(number));
    }
    Ok(Registered { number, entry, order_changed })
}

/// Where OTW's kernel goes on an EFI system partition, and whether the
/// path a firmware tries by itself is OTW's to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelPlace {
    /// The kernel's file, which the boot entry names.
    pub kernel: &'static str,
    /// Whether the kernel is also put at the fallback path
    /// (`\EFI\BOOT\BOOT*.EFI`). Never where a file is there already.
    pub fallback: bool,
}

/// OTW's kernel on a partition it shares with another system. (No
/// install takes that way yet: OTW's updater keeps the kernel at the
/// fallback path of the partition it was started from, #2355.)
pub const SHARED_KERNEL: &str = "EFI/OTW/OTW.EFI";

/// Where the kernel goes on a boot partition: `own` when OTW made the
/// partition for itself, `fallback_there` when a file is at the fallback
/// path `fallback_path` already. On its own partition OTW's kernel is the
/// fallback file (what its updater replaces). On a shared one it is under
/// `\EFI\OTW\` only, and the fallback path is written only if empty:
/// another system's loader is never replaced.
pub fn kernel_place(own: bool, fallback_there: bool, fallback_path: &'static str) -> KernelPlace {
    if own {
        KernelPlace { kernel: fallback_path, fallback: false }
    } else {
        KernelPlace { kernel: SHARED_KERNEL, fallback: !fallback_there }
    }
}
