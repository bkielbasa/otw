//! Files the probe built and Windows changed, built and changed here: the
//! same bytes, by their hash (`testdata/kern2260-upd-windows.txt`, #2260).

use super::*;

pub(in crate::win32::smallapi) const WINDOWS: &str = include_str!("../testdata/kern2260-upd-windows.txt");

fn put16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

pub(in crate::win32::smallapi) fn fnv(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811C_9DC5, |hash, &b| (hash ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// A file as the probe's `build` makes it, from the words of its line
/// (`TDRL x64 0 res 64 ...`).
#[derive(Clone, Default)]
pub(in crate::win32::smallapi) struct Base {
    sections: String,
    fields: BTreeMap<String, u32>,
}

impl Base {
    pub(in crate::win32::smallapi) fn of(line: &str) -> Base {
        let words: Vec<&str> = line.split(' ').collect();
        let fields = words[1..].chunks_exact(2).map(|pair| (pair[0].to_string(), u32::from_str_radix(pair[1], 16).unwrap())).collect();
        Base { sections: words[0].into(), fields }
    }

    pub(in crate::win32::smallapi) fn field(&self, name: &str) -> u32 {
        self.fields.get(name).copied().unwrap_or(0)
    }

    pub(in crate::win32::smallapi) fn build(&self) -> Vec<u8> {
        let or = |value: u32, other: u32| if value == 0 { other } else { value };
        let (headers, align, x64) = (or(self.field("headers"), 0x400), or(self.field("align"), 0x200), self.field("x64") != 0);
        let optional = 0x80 + 24;
        let directories = optional + if x64 { 112 } else { 96 };
        let table = directories + 128;
        let mut image = vec![0u8; 0x1_0000];
        image[..2].copy_from_slice(b"MZ");
        put(&mut image, 0x3C, 0x80);
        put(&mut image, 0x80, 0x4550);
        put16(&mut image, 0x84, if x64 { 0x8664 } else { 0x14C });
        put16(&mut image, 0x86, self.sections.len() as u16);
        put(&mut image, 0x88, 0x5F00_0000);
        put16(&mut image, 0x94, if x64 { 240 } else { 224 });
        put16(&mut image, 0x96, if x64 { 0x22 } else { 0x102 });
        put16(&mut image, optional, if x64 { 0x20B } else { 0x10B });
        image[optional + 2] = 14;
        let narrow = [(24, 0x2000), (28, 0x40_0000), (76, 0x1000), (80, 0x10_0000), (84, 0x1000), (92, 16)];
        let wide = [(24, 0x4000_0000), (28, 1), (80, 0x1000), (88, 0x10_0000), (96, 0x1000), (108, 16)];
        let both = [(16, 0x1000), (20, 0x1000), (32, 0x1000), (36, align), (60, headers), (72, 0x10_0000)];
        for (at, value) in both.into_iter().chain(if x64 { wide } else { narrow }) {
            put(&mut image, optional + at, value);
        }
        put16(&mut image, optional + 40, 6);
        put16(&mut image, optional + 48, 6);
        put16(&mut image, optional + 68, 3);
        let (mut raw, mut address, mut last, mut data) = (headers, 0x1000u32, 0, 0);
        let directory = |image: &mut [u8], index: usize, address: u32, size: u32| {
            put(image, directories + 8 * index, address);
            put(image, directories + 8 * index + 4, size);
        };
        for (index, letter) in self.sections.chars().enumerate() {
            let (name, mut virtual_size, mut size, flags): (&[u8], u32, u32, u32) = match letter {
                'T' => (b".text", 0x123, 0x123, 0x6000_0020),
                'D' => (b".data", 0x1800, 0x300, 0xC000_0040),
                'B' => (b".bss", 0x900, 0, 0xC000_0080),
                'L' => (b".reloc", 0xC, 0xC, 0x4200_0040),
                _ => (b".rsrc", 0, 0, 0x4000_0040),
            };
            let at = raw as usize;
            for k in 0..size {
                image[at + k as usize] = (31 * (index as u32 + 1) + k) as u8;
            }
            if size != 0 {
                last = raw;
            }
            match letter {
                'R' => {
                    size = self.resource(&mut image[at..], address);
                    virtual_size = size;
                    directory(&mut image, RESOURCE, address, size);
                }
                'L' => {
                    for (offset, value) in [(0, 0x1000), (4, 0xC), (8, 0)] {
                        put(&mut image, at + offset, value);
                    }
                    directory(&mut image, RELOCATIONS, address, 0xC);
                }
                'D' => {
                    data = raw;
                    if self.field("inside") != 0 {
                        let size = self.resource(&mut image[at + 0x100..], address + 0x100);
                        directory(&mut image, RESOURCE, address + 0x100, size);
                    }
                    if self.field("debug") != 0 {
                        image[at..at + 28].fill(0);
                        directory(&mut image, DEBUG, address, 28);
                    }
                }
                _ => {}
            }
            let header = table + SECTION_HEADER * index;
            image[header..header + name.len()].copy_from_slice(name);
            let own = size.next_multiple_of(align);
            for (offset, value) in [(8, virtual_size), (12, address), (16, own), (20, if size == 0 { 0 } else { raw }), (36, flags)] {
                put(&mut image, header + offset, value);
            }
            if flags & 0x20 != 0 {
                put(&mut image, optional + 4, own);
            }
            if flags & 0x40 != 0 {
                let sum = u32_at(&image, optional + 8).unwrap() + own;
                put(&mut image, optional + 8, sum);
            }
            if flags & 0x80 != 0 {
                put(&mut image, optional + 12, virtual_size.next_multiple_of(align));
            }
            raw += own;
            address += virtual_size.next_multiple_of(0x1000);
        }
        put(&mut image, optional + 56, address);
        if self.field("debug") != 0 {
            let at = data as usize;
            put(&mut image, at + 12, 2);
            put(&mut image, at + 16, 0x10);
            put(&mut image, at + 24, [last, raw, data + 0x40][self.field("debug") as usize - 1]);
        }
        if self.field("symbols") != 0 {
            put(&mut image, 0x8C, raw);
            put(&mut image, 0x90, 1);
        }
        for i in 0..self.field("overlay") {
            image[(raw + i) as usize] = (0x55 + i) as u8;
        }
        raw += self.field("overlay");
        let cert = self.field("cert");
        if cert != 0 {
            raw = raw.next_multiple_of(8);
            directory(&mut image, 4, raw, cert);
            put(&mut image, raw as usize, cert);
            put16(&mut image, raw as usize + 4, 0x200);
            put16(&mut image, raw as usize + 6, 2);
            for i in 8..cert {
                image[(raw + i) as usize] = (0xC0 + i) as u8;
            }
            raw += cert;
        }
        image.truncate(raw as usize);
        match self.field("checksum") {
            0 => {}
            1 => {
                let sum = checksum(&image);
                put(&mut image, optional + 64, sum);
            }
            value => put(&mut image, optional + 64, value),
        }
        image
    }

    /// Type 10, name 1, language 0x409: `res` bytes from 0xA0 on.
    fn resource(&self, out: &mut [u8], address: u32) -> u32 {
        let size = self.field("res");
        out[..0x58].fill(0);
        for (at, id, to) in [(0, 10, 0x8000_0018), (0x18, 1, 0x8000_0030), (0x30, 0x409, 0x48)] {
            out[at + 14] = 1;
            put(out, at + 16, id);
            put(out, at + 20, to);
        }
        put(out, 0x48, address + 0x58);
        put(out, 0x4C, size);
        for i in 0..size {
            out[0x58 + i as usize] = (0xA0 + i) as u8;
        }
        0x58 + size
    }
}

/// The image's checksum with that field 0 (the probe's files have it at
/// 0xD8).
fn checksum(image: &[u8]) -> u32 {
    let sum = image.chunks(2).map(|c| u32::from(c[0]) | c.get(1).map_or(0, |&b| u32::from(b) << 8)).fold(0u32, |sum, word| {
        let sum = sum + word;
        (sum & 0xFFFF) + (sum >> 16)
    });
    (sum & 0xFFFF) + (sum >> 16) + image.len() as u32
}

/// What Windows printed of `name`'s `kind` ("built", "ops", "size").
pub(in crate::win32::smallapi) fn line(name: &str, kind: &str) -> &'static str {
    let start = format!("upd {name} {kind} ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(start.as_str())).unwrap_or_else(|| panic!("no {start}"))
}

/// The cases Windows' lines have, in order.
pub(in crate::win32::smallapi) fn cases() -> Vec<&'static str> {
    WINDOWS.lines().filter_map(|line| line.strip_prefix("upd ")?.split_once(" built ").map(|(name, _)| name)).collect()
}

fn id(text: &str) -> Id {
    text.parse().map_or_else(|_| Id::Name(text.to_uppercase().encode_utf16().collect()), Id::Number)
}

/// `+TYPE/NAME/LANG:SIZE` or `-TYPE/NAME/LANG`.
fn change(resources: &mut Resources, op: &str) {
    let (what, size) = op[1..].split_once(':').unwrap_or((&op[1..], "0"));
    let parts: Vec<&str> = what.split('/').collect();
    let (kind, name, language) = (id(parts[0]), id(parts[1]), u16::from_str_radix(parts[2], 16).unwrap());
    let size = size.strip_prefix("0x").map_or_else(|| size.parse().unwrap(), |hex| u32::from_str_radix(hex, 16).unwrap());
    if size == 0 {
        resources.remove(&kind, &name, language);
    } else {
        resources.set(kind, name, language, (0..size).map(|i| (u32::from(parts[1].as_bytes()[0]) + i) as u8).collect());
    }
}

/// `file` after `ops`, each update's divided by `|`.
fn updated(file: Vec<u8>, ops: &str) -> Vec<u8> {
    ops.split('|').fold(file, |file, ops| {
        let mut resources = read(&file).unwrap();
        ops.split_whitespace().for_each(|op| change(&mut resources, op));
        write(&file, &resources).unwrap()
    })
}

fn built(sections: &str, res: u32) -> Vec<u8> {
    Base { sections: sections.into(), fields: BTreeMap::from([("res".into(), res)]) }.build()
}

#[test]
fn the_probes_files_are_built_as_the_probe_built_them() {
    for name in cases() {
        let base = Base::of(line(name, "built"));
        assert_eq!(fnv(&base.build()), base.field("hash"), "{name}");
    }
}

/// The file OTW wrote for `name` with what Windows gets wrong in it (see
/// the module's notes) in the place of what is right.
pub(in crate::win32::smallapi) fn with_windows_mistakes(name: &str, file: &mut [u8]) {
    let mut wrong = |at: usize, right: u32, windows: u32| {
        assert_eq!(u32_at(file, at), Some(right), "{name}");
        put(file, at, windows);
    };
    match name {
        // SizeOfInitializedData: less the old .rsrc1 once more.
        "middleagain" => wrong(0xA0, 0x1C00, 0x800),
        "middleagainbig" => wrong(0xA0, 0x3C00, 0x2800),
        // The debug data in .data, which moved from 0x800 to 0xA00.
        "debugmoved" => wrong(0xA00 + 24, 0xA40, 0x840),
        // The same where the headers grew.
        "debugtight" => wrong(0x600 + 24, 0x640, 0x440),
        _ => {}
    }
    if Base::of(line(name, "built")).field("inside") != 0 {
        // The resources were in .data (raw at 0x600), at 0x100 in it.
        // Windows takes the data they had from as far behind the
        // section's start as it is behind the directory's: something
        // else (here the fill).
        let (kept, windows) = (0xA00 + 0x88, 0x600 + 0x58);
        assert_eq!(file[kept..kept + 0x64], file[windows + 0x100..windows + 0x164], "{name}: the resource's data");
        file.copy_within(windows..windows + 0x64, kept);
    }
}

#[test]
fn the_file_written_is_the_one_windows_wrote_byte_for_byte() {
    for name in cases().into_iter().filter(|&name| name != "absent") {
        let base = Base::of(line(name, "built"));
        let mut file = base.build();
        for (round, ops) in line(name, "ops").split('|').enumerate() {
            let mut resources = if round == 0 && base.field("del") != 0 { Resources::default() } else { read(&file).unwrap() };
            for op in ops.split_whitespace().filter(|op| op.starts_with(['+', '-', '!'])) {
                let (op, result) = op.rsplit_once('=').unwrap();
                if result == "1/0" {
                    change(&mut resources, op);
                }
            }
            file = write(&file, &resources).unwrap();
        }
        with_windows_mistakes(name, &mut file);
        let after: Vec<&str> = line(name, "size").split(' ').collect();
        assert_eq!(format!("{:X} {:08X}", file.len(), fnv(&file)), format!("{} {}", after[0], after[4]), "{name}");
    }
}

/// Every section where the next begins (what a loader asks), and the
/// addresses by name.
fn addresses(file: &[u8]) -> Vec<(String, u32)> {
    let headers = Headers::read(file).unwrap();
    let mut next = 0x1000;
    for section in &headers.sections {
        assert_eq!(section.address, next);
        assert!(section.raw as usize + section.raw_size as usize <= file.len());
        next = section.address + section.extent().next_multiple_of(0x1000);
    }
    assert_eq!(u32_at(file, headers.optional + 56), Some(next), "SizeOfImage");
    headers.sections.iter().map(|s| (String::from_utf8_lossy(&s.header[..8]).trim_end_matches('\0').to_string(), s.address)).collect()
}

fn at(sections: &[(&str, u32)]) -> Vec<(String, u32)> {
    sections.iter().map(|&(name, address)| (name.into(), address)).collect()
}

#[test]
fn a_section_the_code_points_at_stays_where_it_is_in_memory() {
    // Windows moves .data in these (middlenoreloc and relocfirstnew no
    // longer load there): the resources go behind it here.
    let file = updated(built("TRD", 0x64), "+10/2/409:0x1300");
    assert_eq!(addresses(&file), at(&[(".text", 0x1000), (".rsrc", 0x2000), (".data", 0x3000), (".rsrc1", 0x5000)]));
    let file = updated(built("TLD", 0), "+10/1/409:7");
    assert_eq!(addresses(&file), at(&[(".text", 0x1000), (".reloc", 0x2000), (".data", 0x3000), (".rsrc", 0x5000)]));
    let before = built("TRDL", 0x2400);
    let file = updated(before.clone(), "+10/1/409:4");
    assert_eq!(addresses(&file), addresses(&before));
    // The section made for what did not fit goes when nothing is in it.
    let before = built("TRDL", 0x64);
    let file = updated(before.clone(), "+10/2/409:0x1300 | -10/2/409");
    assert_eq!(addresses(&file), addresses(&before));
    assert_eq!(file.len(), before.len());
    let headers = Headers::read(&file).unwrap();
    assert_eq!(u32_at(&file, headers.optional + 8), u32_at(&before, headers.optional + 8), "SizeOfInitializedData");
}

#[test]
fn every_resource_written_is_read_back() {
    for sections in ["TDRL", "TRDL", "TRD", "TDL", "TD"] {
        let mut wanted = Resources::default();
        for op in ["+3/1/409:0x900", "+3/2/409:0xA00", "+ICON/NAME/0:17", "+16/1/415:0x1234", "+10/1/409:0"] {
            change(&mut wanted, op);
        }
        let file = write(&built(sections, 0x64), &wanted).unwrap();
        assert_eq!(read(&file).unwrap(), wanted, "{sections}");
        addresses(&file);
        // And taken out again, none.
        assert_eq!(read(&write(&file, &Resources::default()).unwrap()).unwrap(), Resources::default());
    }
}

#[test]
fn a_resource_section_that_holds_something_else_too_is_left_alone() {
    // A packer's: the import directory (1) in .rsrc.
    let mut before = built("TRDL", 0x64);
    put(&mut before, 0x80 + 24 + 96 + 8, 0x2050);
    put(&mut before, 0x80 + 24 + 96 + 12, 0x14);
    let file = updated(before.clone(), "+10/2/409:9");
    let headers = Headers::read(&file).unwrap();
    assert_eq!(headers.sections.len(), 5);
    let kept = Headers::read(&before).unwrap().sections[1].clone();
    assert_eq!(headers.sections[1].address, kept.address);
    let bytes = |file: &[u8], s: &Section| file[s.raw as usize..][..s.raw_size as usize].to_vec();
    assert_eq!(bytes(&file, &headers.sections[1]), bytes(&before, &kept));
    assert_eq!(headers.directory(&file, RESOURCE).0, headers.sections[3].address);
}

#[test]
fn a_file_whose_headers_lead_out_of_it_is_refused() {
    let good = built("TDRL", 0x64);
    for cut in [0x40, 0x84, 0x100, 0x200] {
        assert_eq!(write(&good[..cut], &Resources::default()), Err(ERROR_BAD_EXE_FORMAT), "{cut:#x}");
    }
    // The type's directory is the root again: it never ends.
    let mut looped = good.clone();
    let root = Headers::read(&good).unwrap().sections[2].raw as usize;
    put(&mut looped, root + 20, 0x8000_0000);
    assert_eq!(read(&looped), Err(ERROR_BAD_EXE_FORMAT));
    // The data's address is in no section.
    let mut far = good;
    put(&mut far, root + 0x48, 0x7000_0000);
    assert_eq!(read(&far), Err(ERROR_BAD_EXE_FORMAT));
    assert!(!is_image(b"MZ"));
}
