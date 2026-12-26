//! The firmware's boot entry for an installed OTW (#2274): the load
//! option's bytes, its device path, what becomes of `BootOrder`, which
//! number the entry gets, and that nothing of another system is written.

use std::collections::BTreeMap;

use super::boot_entry::*;
use crate::filesystem::device_path_partition;

const GUID: [u8; 16] = [0x10, 0x32, 0x54, 0x76, 0x98, 0xBA, 0xDC, 0xFE, 0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];
const PATH: &str = "\\EFI\\BOOT\\BOOTX64.EFI";

/// OTW's boot partition as a whole-disk install makes it: the table's
/// first partition, 256 MiB from sector 2048.
fn request(start_first: bool) -> Request {
    Request::new(GUID, 1, 2048, 524_288, PATH, start_first).unwrap()
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// The load option of `request(_)`, written out by hand from the UEFI
/// specification (2.10: 3.1.3 EFI_LOAD_OPTION, 10.3.5.1 hard drive,
/// 10.3.5.4 file path, 10.3.1 end of path).
fn expected() -> Vec<u8> {
    let mut option = vec![1, 0, 0, 0]; // LOAD_OPTION_ACTIVE
    option.extend([94, 0]); // the paths: 42 + 48 + 4 bytes
    option.extend(utf16("OTW"));
    option.extend([4, 1, 42, 0]); // media, hard drive, 42 bytes
    option.extend([1, 0, 0, 0]); // partition 1
    option.extend([0, 8, 0, 0, 0, 0, 0, 0]); // from sector 2048
    option.extend([0, 0, 8, 0, 0, 0, 0, 0]); // 524288 sectors
    option.extend(GUID);
    option.extend([2, 2]); // a GUID partition table; signed by a GUID
    option.extend([4, 4, 48, 0]); // media, file path, 4 + 22 * 2 bytes
    option.extend(utf16(PATH));
    option.extend([0x7F, 0xFF, 4, 0]); // end of the whole path
    option
}

fn option_of(request: &Request, description: &str) -> Vec<u8> {
    let mut out = [0u8; 512];
    let length = load_option(&mut out, description, request).unwrap();
    out[..length].to_vec()
}

#[test]
fn the_load_option_is_the_specifications_bytes() {
    let option = option_of(&request(true), DESCRIPTION);
    assert_eq!(option.len(), 108);
    assert_eq!(option, expected());
    // Whether OTW goes first is the order's business, not the entry's.
    assert_eq!(option_of(&request(false), DESCRIPTION), expected());
    // What does not fit is not written short.
    let mut small = [0u8; 107];
    assert_eq!(load_option(&mut small, DESCRIPTION, &request(true)), None);
    assert_eq!(ATTRIBUTES, 7, "non-volatile, boot services, runtime: what Boot#### has");
}

#[test]
fn the_device_path_is_a_hard_drive_node_a_file_node_and_the_end() {
    let option = option_of(&request(true), DESCRIPTION);
    let paths = &option[6 + 8..];
    assert_eq!(paths.len(), u16::from_le_bytes([option[4], option[5]]) as usize);
    let mut nodes = Vec::new();
    let mut at = 0;
    while at < paths.len() {
        let length = u16::from_le_bytes([paths[at + 2], paths[at + 3]]) as usize;
        nodes.push((paths[at], paths[at + 1], length));
        at += length;
    }
    assert_eq!(nodes, [(4, 1, 42), (4, 4, 48), (0x7F, 0xFF, 4)]);
    // The kernel's own reader of device paths (which finds the partition
    // it was started from) finds this partition in it.
    assert_eq!(device_path_partition(paths), Some(GUID));
    // The file's name, as the firmware reads it.
    let name: Vec<u16> = paths[46..90].chunks(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
    assert_eq!(String::from_utf16(&name[..21]).unwrap(), PATH);
    assert_eq!(name[21], 0);
    // Another partition, another file: the nodes say so.
    let other = Request::new([7; 16], 5, 1 << 33, 1 << 20, "\\EFI\\OTW\\OTW.EFI", false).unwrap();
    let option = option_of(&other, DESCRIPTION);
    assert_eq!(option[18..22], [5, 0, 0, 0]);
    assert_eq!(u64::from_le_bytes(option[22..30].try_into().unwrap()), 1 << 33);
    assert_eq!(u64::from_le_bytes(option[30..38].try_into().unwrap()), 1 << 20);
    assert_eq!(option[38..54], [7; 16]);
}

#[test]
fn an_entry_is_known_by_its_whole_description() {
    let ours = option_of(&request(true), DESCRIPTION);
    assert!(described(&ours, "OTW"));
    assert!(!described(&ours, "OT"));
    assert!(!described(&ours, "OTW2"));
    assert!(!described(&option_of(&request(true), "OTW (old)"), "OTW"));
    assert!(!described(&option_of(&request(true), "Windows Boot Manager"), "OTW"));
    assert!(!described(&ours[..10], "OTW"), "cut before the name's end");
    assert!(!described(&[], "OTW"));
}

fn order(numbers: &[u16]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

fn edited(before: &[u16], number: u16, first: bool) -> Vec<u16> {
    let mut out = [0u8; 64];
    let length = order_with(&order(before), number, first, &mut out).unwrap();
    out[..length].chunks(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect()
}

#[test]
fn the_boot_order_gets_the_entry_once_and_keeps_every_other_in_place() {
    // First: before the others, which keep their order.
    assert_eq!(edited(&[0, 1, 0x10], 2, true), [2, 0, 1, 0x10]);
    assert_eq!(edited(&[], 2, true), [2]);
    // There already: moved, not doubled.
    assert_eq!(edited(&[0, 2, 1], 2, true), [2, 0, 1]);
    assert_eq!(edited(&[2, 0, 1], 2, true), [2, 0, 1]);
    assert_eq!(edited(&[0, 2, 1, 2], 2, true), [2, 0, 1], "a number listed twice is listed once");
    // Not first: last when new, where it was when there.
    assert_eq!(edited(&[0, 1], 2, false), [0, 1, 2]);
    assert_eq!(edited(&[0, 2, 1], 2, false), [0, 2, 1]);
    assert_eq!(edited(&[0, 2, 1, 2], 2, false), [0, 2, 1]);
    assert_eq!(edited(&[], 2, false), [2]);
    // An order of odd length is not a list of numbers; one that does not
    // fit is not cut.
    let mut out = [0u8; 64];
    assert_eq!(order_with(&[0, 0, 1], 2, true, &mut out), None);
    assert_eq!(order_with(&order(&[0, 1]), 2, true, &mut out[..4]), None);
    assert_eq!(order_with(&order(&[0, 1]), 2, false, &mut out[..4]), None);
}

/// A firmware's variables, and what was written to them.
#[derive(Default)]
struct Firmware {
    variables: BTreeMap<String, Vec<u8>>,
    written: Vec<String>,
    /// Variables that cannot be read, and that cannot be written.
    unreadable: Vec<&'static str>,
    read_only: Vec<&'static str>,
}

impl Firmware {
    /// Windows as entry 0000 and a network entry 0001, in that order.
    fn laptop() -> Self {
        let mut firmware = Self::default();
        let windows = Request::new([0x77; 16], 1, 2048, 204_800, "\\EFI\\Microsoft\\Boot\\bootmgfw.efi", false).unwrap();
        firmware.variables.insert("Boot0000".into(), option_of(&windows, "Windows Boot Manager"));
        firmware.variables.insert("Boot0001".into(), option_of(&windows, "Network"));
        firmware.variables.insert("BootOrder".into(), order(&[0, 1]));
        firmware
    }

    fn order(&self) -> Vec<u16> {
        self.variables["BootOrder"].chunks(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect()
    }
}

impl Variables for Firmware {
    fn get(&mut self, name: &str, buffer: &mut [u8]) -> Read {
        if self.unreadable.contains(&name) {
            return Read::Failed;
        }
        match self.variables.get(name) {
            None => Read::Missing,
            Some(data) if data.len() > buffer.len() => Read::Failed,
            Some(data) => {
                buffer[..data.len()].copy_from_slice(data);
                Read::Found(data.len())
            }
        }
    }

    fn set(&mut self, name: &str, data: &[u8]) -> bool {
        if self.read_only.contains(&name) {
            return false;
        }
        self.written.push(name.into());
        self.variables.insert(name.into(), data.to_vec());
        true
    }
}

#[test]
fn a_new_entry_takes_the_lowest_free_number_and_goes_first_when_asked() {
    let mut firmware = Firmware::laptop();
    let before = firmware.variables.clone();
    assert_eq!(register(&mut firmware, &request(true)), Ok(Registered { number: 2, entry: Entry::Made, order_changed: true }));
    assert_eq!(firmware.variables["Boot0002"], expected());
    assert_eq!(firmware.order(), [2, 0, 1]);
    // The entry before the order that names it; nothing else written.
    assert_eq!(firmware.written, ["Boot0002", "BootOrder"]);
    for name in ["Boot0000", "Boot0001"] {
        assert_eq!(firmware.variables[name], before[name], "another system's entry changed");
    }
    assert_eq!(firmware.variables.len(), 4);

    // Beside another system, not first: last in the order.
    let mut firmware = Firmware::laptop();
    assert_eq!(register(&mut firmware, &request(false)), Ok(Registered { number: 2, entry: Entry::Made, order_changed: true }));
    assert_eq!(firmware.order(), [0, 1, 2]);
}

#[test]
fn the_second_kernel_to_look_finds_the_entry_and_writes_nothing() {
    // The stick made it; the installed OTW has the same request.
    let mut firmware = Firmware::laptop();
    register(&mut firmware, &request(true)).unwrap();
    firmware.written.clear();
    assert_eq!(register(&mut firmware, &request(true)), Ok(Registered { number: 2, entry: Entry::Kept, order_changed: false }));
    assert!(firmware.written.is_empty());
    // The user moved OTW down in the firmware's setup since; a request
    // that does not ask to be first leaves it there.
    firmware.variables.insert("BootOrder".into(), order(&[0, 2, 1]));
    assert_eq!(register(&mut firmware, &request(false)), Ok(Registered { number: 2, entry: Entry::Kept, order_changed: false }));
    assert_eq!(firmware.order(), [0, 2, 1]);
    assert!(firmware.written.is_empty());
}

#[test]
fn an_entry_described_otw_is_used_again_for_a_new_install() {
    // An earlier install's entry, for a partition that is gone, as 0003;
    // the firmware lists it last.
    let mut firmware = Firmware::laptop();
    let old = Request::new([0x55; 16], 3, 1 << 20, 524_288, PATH, true).unwrap();
    firmware.variables.insert("Boot0003".into(), option_of(&old, DESCRIPTION));
    firmware.variables.insert("BootOrder".into(), order(&[0, 1, 3]));
    assert_eq!(register(&mut firmware, &request(true)), Ok(Registered { number: 3, entry: Entry::Rewritten, order_changed: true }));
    assert_eq!(firmware.variables["Boot0003"], expected());
    assert_eq!(firmware.order(), [3, 0, 1]);
    assert_eq!(firmware.written, ["Boot0003", "BootOrder"]);
    assert!(!firmware.variables.contains_key("Boot0002"), "no second entry");

    // One the order does not name (the firmware dropped it) is found too.
    let mut firmware = Firmware::laptop();
    firmware.variables.insert("Boot0007".into(), option_of(&old, DESCRIPTION));
    assert_eq!(register(&mut firmware, &request(false)), Ok(Registered { number: 7, entry: Entry::Rewritten, order_changed: true }));
    assert_eq!(firmware.order(), [0, 1, 7]);
}

#[test]
fn numbers_others_have_or_the_order_names_are_not_taken() {
    let mut firmware = Firmware::laptop();
    // 0002 exists but is too large to read here; 0003 is named by the
    // order though it has no entry; 0004 cannot be read at all.
    firmware.variables.insert("Boot0002".into(), vec![0xAA; 4000]);
    firmware.variables.insert("BootOrder".into(), order(&[0, 1, 3, 0x2001]));
    firmware.unreadable.push("Boot0004");
    assert_eq!(register(&mut firmware, &request(false)), Ok(Registered { number: 5, entry: Entry::Made, order_changed: true }));
    assert_eq!(firmware.order(), [0, 1, 3, 0x2001, 5]);
    assert_eq!(firmware.variables["Boot0002"], vec![0xAA; 4000]);
    assert_eq!(firmware.written, ["Boot0005", "BootOrder"]);

    // A firmware without a BootOrder yet gets one with OTW alone.
    let mut empty = Firmware::default();
    assert_eq!(register(&mut empty, &request(false)), Ok(Registered { number: 0, entry: Entry::Made, order_changed: true }));
    assert_eq!(empty.order(), [0]);

    // Every number to 00FF taken: nothing is written.
    let mut full = Firmware::laptop();
    for number in 0..=0xFFu16 {
        full.variables.insert(String::from_utf8(entry_name(number).to_vec()).unwrap(), option_of(&request(true), "Other"));
    }
    assert_eq!(register(&mut full, &request(true)), Err(Refused::NoNumber));
    assert!(full.written.is_empty());
}

#[test]
fn an_order_that_cannot_be_read_whole_is_never_written() {
    // Writing an order made from a part of it would drop others' entries.
    let mut firmware = Firmware::laptop();
    firmware.unreadable.push("BootOrder");
    assert_eq!(register(&mut firmware, &request(true)), Err(Refused::Order));
    assert!(firmware.written.is_empty());
    // More than 256 entries, or an odd number of bytes.
    for bytes in [vec![0u8; 514], vec![0u8; 3]] {
        let mut firmware = Firmware::laptop();
        firmware.variables.insert("BootOrder".into(), bytes);
        assert_eq!(register(&mut firmware, &request(true)), Err(Refused::Order));
        assert!(firmware.written.is_empty());
    }
    // 256 entries and OTW already among them: it fits.
    let mut firmware = Firmware::laptop();
    firmware.variables.insert("Boot0002".into(), expected());
    firmware.variables.insert("BootOrder".into(), order(&(0..256).collect::<Vec<u16>>()));
    assert_eq!(register(&mut firmware, &request(true)), Ok(Registered { number: 2, entry: Entry::Kept, order_changed: true }));
    assert_eq!(firmware.order()[..4], [2, 0, 1, 3]);
    assert_eq!(firmware.order().len(), 256);
}

#[test]
fn a_firmware_that_takes_no_write_is_said_and_the_order_stays() {
    let mut firmware = Firmware::laptop();
    firmware.read_only.push("Boot0002");
    assert_eq!(register(&mut firmware, &request(true)), Err(Refused::EntryNotWritten(2)));
    assert_eq!(firmware.order(), [0, 1], "no order that names an entry not written");
    assert!(firmware.written.is_empty());

    let mut firmware = Firmware::laptop();
    firmware.read_only.push("BootOrder");
    assert_eq!(register(&mut firmware, &request(true)), Err(Refused::OrderNotWritten(2)));
    assert_eq!(firmware.written, ["Boot0002"]);
    assert_eq!(firmware.order(), [0, 1]);
}

#[test]
fn entries_are_named_by_four_hexadecimal_digits_in_capitals() {
    assert_eq!(&entry_name(0), b"Boot0000");
    assert_eq!(&entry_name(0x1A), b"Boot001A");
    assert_eq!(&entry_name(0x2001), b"Boot2001");
    assert_eq!(&entry_name(0xFFFF), b"BootFFFF");
}

#[test]
fn the_request_is_read_back_as_it_was_written() {
    let asked = request(true);
    let text = asked.text();
    assert_eq!(text, "OTW-BOOT-ENTRY 1\npartition=1032547698BADCFE0123456789ABCDEF\nnumber=1\nstart=2048\nsectors=524288\npath=\\EFI\\BOOT\\BOOTX64.EFI\nfirst=1\n");
    assert_eq!(Request::parse(text.as_bytes()), Some(asked));
    assert_eq!(asked.path(), PATH);
    assert_eq!(Request::parse(request(false).text().as_bytes()), Some(request(false)));
    // Lines ended the Windows way, and small letters, read the same.
    assert_eq!(Request::parse(text.replace('\n', "\r\n").replace("BADCFE", "badcfe").as_bytes()), Some(asked));
    assert!(text.len() < 512, "the kernel reads it into 512 bytes");
}

#[test]
fn anything_but_a_whole_request_is_none() {
    let text = request(true).text();
    for (what, broken) in [
        ("another file", "DISPLAY 1024x768\n".to_string()),
        ("nothing", String::new()),
        ("another version", text.replace("ENTRY 1", "ENTRY 2")),
        ("cut short", text[..text.len() - 9].to_string()),
        ("no partition", text.replace("partition=1032547698BADCFE0123456789ABCDEF\n", "")),
        ("a short GUID", text.replace("89ABCDEF\n", "89ABCD\n")),
        ("a GUID of zeros", text.replace("1032547698BADCFE0123456789ABCDEF", "00000000000000000000000000000000")),
        ("not hexadecimal", text.replace("1032", "10G2")),
        ("partition 0", text.replace("number=1", "number=0")),
        ("no sectors", text.replace("sectors=524288", "sectors=0")),
        ("a number that is none", text.replace("start=2048", "start=0x800")),
        ("a number too large", text.replace("start=2048", "start=99999999999999999999")),
        ("a path not from the root", text.replace("path=\\EFI", "path=EFI")),
        ("a path of other letters", text.replace("BOOTX64", "BÓÓTX64")),
        ("a line it does not know", text.replace("first=1\n", "first=1\nmore=1\n")),
        ("a line without a value", text.replace("first=1\n", "first\n")),
    ] {
        assert_eq!(Request::parse(broken.as_bytes()), None, "{what}");
    }
    // What cannot be asked for is not made either.
    assert!(Request::new([0; 16], 1, 2048, 1, PATH, true).is_none());
    assert!(Request::new(GUID, 1, 2048, 1, &format!("\\{}", "A".repeat(96)), true).is_none());
    assert!(Request::new(GUID, 1, 2048, 1, "\\", true).is_none());
}

#[test]
fn another_systems_loader_is_never_replaced() {
    let fallback = "EFI/BOOT/BOOTX64.EFI";
    // A partition OTW made for itself: its kernel is the file a firmware
    // tries by itself (and the one OTW's updater replaces); one file.
    assert_eq!(kernel_place(true, false, fallback), KernelPlace { kernel: fallback, fallback: false });
    assert_eq!(kernel_place(true, true, fallback), KernelPlace { kernel: fallback, fallback: false });
    // A partition shared with another system: OTW's kernel under
    // \EFI\OTW only; the fallback path only where nothing is.
    assert_eq!(kernel_place(false, true, fallback), KernelPlace { kernel: "EFI/OTW/OTW.EFI", fallback: false });
    assert_eq!(kernel_place(false, false, fallback), KernelPlace { kernel: "EFI/OTW/OTW.EFI", fallback: true });
}
