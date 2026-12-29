//! The packed file: the boot stub with a kernel's section in it, and what
//! staging, trying, installing and rolling back make of one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::boot::{self, Files, BOOT_FILE, KERNEL_SYM, PREVIOUS, STAGED};
use super::super::room;
use super::*;

/// `scripts/pack-kernel.py --test-vectors`' kernels and their sections.
const KERNEL: &[u8] = include_bytes!("testdata/kernel-x64.bin");
const PAYLOAD: &[u8] = include_bytes!("testdata/kernel-x64.section");
const ARM64_KERNEL: &[u8] = include_bytes!("testdata/kernel-arm64.bin");
const ARM64_PAYLOAD: &[u8] = include_bytes!("testdata/kernel-arm64.section");
const STAMP: u32 = 0x6B27_996E;

/// A PE32+ image with `sections` (name, bytes), laid out as lld lays
/// out a UEFI program: headers in 0x400, sections 0x1000 apart in the
/// image and 0x200 in the file.
fn image(stamp: u32, sections: &[(&[u8; 8], &[u8])]) -> Vec<u8> {
    let mut out = vec![0u8; 0x400];
    out[..2].copy_from_slice(b"MZ");
    put_u32(&mut out, 0x3C, 0x80);
    out[0x80..0x84].copy_from_slice(b"PE\0\0");
    put_u16(&mut out, 0x84, 0x8664);
    put_u16(&mut out, 0x86, sections.len());
    put_u32(&mut out, 0x88, stamp as usize);
    put_u16(&mut out, 0x94, 240);
    let optional = 0x98;
    put_u16(&mut out, optional, 0x20B);
    put_u32(&mut out, optional + 32, 0x1000);
    put_u32(&mut out, optional + 36, 0x200);
    put_u32(&mut out, optional + 60, 0x400);
    put_u16(&mut out, optional + 68, 10);
    let mut address = 0x1000;
    for (i, (name, bytes)) in sections.iter().enumerate() {
        let at = optional + 240 + i * 40;
        let raw_at = out.len();
        out[at..at + 8].copy_from_slice(*name);
        put_u32(&mut out, at + 8, bytes.len());
        put_u32(&mut out, at + 12, address);
        put_u32(&mut out, at + 16, align(bytes.len(), 0x200));
        put_u32(&mut out, at + 20, raw_at);
        out.extend_from_slice(bytes);
        out.resize(align(out.len(), 0x200), 0);
        address += align(bytes.len(), 0x1000);
    }
    put_u32(&mut out, optional + 56, address);
    out
}

fn stub() -> Vec<u8> {
    image(1, &[(b".text\0\0\0", &[0xC3; 3000]), (b".reloc\0\0", &[0; 12])])
}

#[test]
fn a_packed_kernel_unpacks_to_the_kernel_and_has_its_timestamp() {
    let stub = stub();
    let packed = pack(&stub, KERNEL, PAYLOAD).unwrap();
    assert!(is_packed(&packed) && !is_packed(KERNEL) && !is_packed(&stub));
    assert_eq!(unpack(&packed).unwrap(), KERNEL);
    assert_eq!(pack(&stub, KERNEL, PAYLOAD).unwrap(), packed, "the same again");
    // The symbol file of the kernel pairs with the packed file.
    assert_eq!(boot::pe_timestamp(&packed), Some(STAMP));
    // The stub is untouched before its new section; the image's size
    // covers the section, which the loader maps where the stub finds it.
    assert_eq!(&packed[0x400..0x400 + 3000], &stub[0x400..0x400 + 3000]);
    assert_eq!(u16_at(&packed, 0x86).unwrap(), 3);
    let entry = 0x98 + 240 + 2 * 40;
    assert_eq!(packed[entry..entry + 8], SECTION);
    let (address, len) = (u32_at(&packed, entry + 12).unwrap(), u32_at(&packed, entry + 8).unwrap());
    assert_eq!(address, 0x3000, "after the stub's sections, aligned");
    assert!(u32_at(&packed, 0x98 + 56).unwrap() >= address + len);
    // Mapped as a loader maps it, the stub finds its section there.
    let mut mapped = vec![0u8; u32_at(&packed, 0x98 + 56).unwrap()];
    mapped[..0x400].copy_from_slice(&packed[..0x400]);
    let (raw_at, _) = unpack::section(&packed, &SECTION, false).unwrap();
    mapped[address..address + len].copy_from_slice(&packed[raw_at..raw_at + len]);
    assert_eq!(unpack::section(&mapped, &SECTION, true), Some((address, len)));
}

#[test]
fn what_is_not_a_kernel_or_a_stub_is_refused() {
    let stub = stub();
    assert!(pack(&stub, b"not a kernel", PAYLOAD).is_err());
    assert!(pack(b"MZ", KERNEL, PAYLOAD).is_err());
    let packed = pack(&stub, KERNEL, PAYLOAD).unwrap();
    assert!(pack(&stub, &packed, PAYLOAD).is_err(), "packed twice");
    assert!(pack(&packed, KERNEL, PAYLOAD).is_err(), "a stub with a kernel in it");
    // The section of another kernel, and a kernel for another machine.
    assert!(pack(&stub, KERNEL, ARM64_PAYLOAD).unwrap_err().contains("another kernel"));
    assert!(pack(&stub, ARM64_KERNEL, ARM64_PAYLOAD).unwrap_err().contains("another machine"));
    // Changed: its Adler-32 tells; cut or of an older OTW: its header.
    let (at, _) = unpack::section(&packed, &SECTION, false).unwrap();
    let mut bad = packed.clone();
    bad[at + 16] ^= 1;
    assert!(unpack(&bad).unwrap_err().contains("Adler-32"));
    let mut old = packed.clone();
    old[at + 7] = b'1';
    assert!(unpack(&old).unwrap_err().contains("header"));
    let mut damaged = packed;
    damaged[at + 24 + 100] ^= 1;
    assert!(unpack(&damaged).is_err());
    // A stub whose headers are full has no room for the section.
    let mut full = image(1, &[(b".text\0\0\0", &[0xC3; 100])]);
    put_u32(&mut full, 0x98 + 60, 0x98 + 240 + 40);
    assert!(pack(&full, KERNEL, PAYLOAD).unwrap_err().contains("no room"));
}

/// A kernel as 0.6.0's development builds packed them (#1782): the stub
/// with "OTWPACK1" and a deflate stream. Nothing but its stub reads it.
fn deflated_kernel() -> Vec<u8> {
    image(2, &[(b".text\0\0\0", &[0xC3; 3000]), (b".otwkrnl", &[&b"OTWPACK1"[..], &[7; 5000]].concat())])
}

#[test]
fn every_otw_stages_it_with_its_symbols_installs_it_and_rolls_back_from_it() {
    let new = pack(&stub(), KERNEL, PAYLOAD).unwrap();
    let symbols = room::stand_in_symbols(300, STAMP);
    let (raw, deflated) = (room::stand_in_kernel(9000, 1), deflated_kernel());
    // OTW 0.5.0 (its kernel not packed) with its own code, and a
    // development build whose kernel is deflated.
    for (installed, by_0_5_0) in [(&raw, true), (&deflated, false)] {
        let staged = || {
            let fs = room::empty_esp(5).unwrap();
            fs.write(BOOT_FILE, installed).unwrap();
            let stage = if by_0_5_0 { room::stage_0_5_0 } else { boot::stage_with_symbols };
            assert_eq!(stage(&fs, &new, Some(&symbols), "0.6.0"), Ok(true), "with its symbols");
            // What is started on trial is the file, whole.
            assert_eq!(fs.read(STAGED).as_ref(), Some(&new));
            assert!(boot::staged(&fs).unwrap().matches(&new));
            fs
        };
        let fs = staged();
        boot::install(&fs, "0.6.0").unwrap();
        assert_eq!(fs.read(BOOT_FILE).as_ref(), Some(&new));
        assert_eq!(fs.read(KERNEL_SYM).as_ref(), Some(&symbols));
        assert_eq!(fs.read(PREVIOUS).as_ref(), Some(installed), "the one before is kept");
        assert_eq!(unpack(&fs.read(BOOT_FILE).unwrap()).unwrap(), KERNEL);
        // It never reached its desktop: the installed one stays.
        let fs = staged();
        boot::roll_back(&fs, "0.6.0").unwrap();
        assert_eq!(fs.read(BOOT_FILE).as_ref(), Some(installed));
        assert_eq!((fs.read(STAGED), boot::refused(&fs)), (None, vec![String::from("0.6.0")]));
    }
    // And the other way: from the new file to a deflated one and back.
    let fs = room::empty_esp(5).unwrap();
    fs.write(BOOT_FILE, &new).unwrap();
    boot::stage(&fs, &deflated, "0.6.1").unwrap();
    boot::roll_back(&fs, "0.6.1").unwrap();
    assert_eq!(fs.read(BOOT_FILE).as_ref(), Some(&new));
    boot::stage(&fs, &deflated, "0.6.2").unwrap();
    boot::install(&fs, "0.6.2").unwrap();
    assert_eq!((fs.read(BOOT_FILE).as_ref(), fs.read(PREVIOUS).as_ref()), (Some(&deflated), Some(&new)));
}
