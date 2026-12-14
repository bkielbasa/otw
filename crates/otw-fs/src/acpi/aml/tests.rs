//! The interpreter on recorded tables: QEMU q35's DSDT (dumped from a VM
//! with OTW_ACPI_DUMP=1), and tables compiled from ASL written for these
//! tests (`testdata/*.asl`).

use std::collections::BTreeMap;

use super::*;

pub(crate) const Q35_DSDT: &[u8] = include_bytes!("../testdata/q35-DSDT.aml");
const OPS: &[u8] = include_bytes!("../testdata/ops.aml");

/// Pretend hardware: I/O ports and memory as bytes, PCI configuration
/// space, an index/data register pair at 0x500, and what AML told.
#[derive(Default)]
pub(crate) struct TestHost {
    pub io: BTreeMap<u64, u8>,
    pub memory: BTreeMap<u64, u8>,
    pub pci: BTreeMap<(PciAddress, u64), u8>,
    pub index: u8,
    pub indexed: BTreeMap<u8, u8>,
    /// Every write: (space, address, bits, value).
    pub writes: Vec<(Space, u64, u8, u64)>,
    pub notes: Vec<(String, u64)>,
    pub debug: Vec<String>,
    pub slept_ms: u64,
    /// Status registers: writing a bit clears it (PM1 and GPE status).
    pub clear_on_write: Vec<std::ops::Range<u64>>,
}

impl TestHost {
    fn bytes(&mut self, space: Space) -> &mut BTreeMap<u64, u8> {
        if space == Space::Memory {
            &mut self.memory
        } else {
            &mut self.io
        }
    }

    pub fn set_io(&mut self, port: u64, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            self.io.insert(port + i as u64, *b);
        }
    }

    pub fn io16(&self, port: u64) -> u16 {
        u16::from_le_bytes([*self.io.get(&port).unwrap_or(&0), *self.io.get(&(port + 1)).unwrap_or(&0)])
    }
}

impl Host for TestHost {
    fn read(&mut self, space: Space, address: u64, bits: u8) -> Result<u64, AmlError> {
        if space == Space::Io && address == 0x501 {
            return Ok(*self.indexed.get(&self.index).unwrap_or(&0) as u64);
        }
        let bytes = self.bytes(space);
        let mut v = 0u64;
        for i in 0..(bits / 8) as u64 {
            v |= (*bytes.get(&(address + i)).unwrap_or(&0) as u64) << (8 * i);
        }
        Ok(v)
    }

    fn write(&mut self, space: Space, address: u64, bits: u8, value: u64) -> Result<(), AmlError> {
        self.writes.push((space, address, bits, value));
        if space == Space::Io && address == 0x500 {
            self.index = value as u8;
            return Ok(());
        }
        if space == Space::Io && address == 0x501 {
            self.indexed.insert(self.index, value as u8);
            return Ok(());
        }
        let clears = space == Space::Io && self.clear_on_write.iter().any(|r| r.contains(&address));
        let bytes = self.bytes(space);
        for i in 0..(bits / 8) as u64 {
            let byte = (value >> (8 * i)) as u8;
            let old = *bytes.get(&(address + i)).unwrap_or(&0);
            bytes.insert(address + i, if clears { old & !byte } else { byte });
        }
        Ok(())
    }

    fn read_pci(&mut self, at: PciAddress, offset: u64, bits: u8) -> u64 {
        let mut v = 0u64;
        for i in 0..(bits / 8) as u64 {
            v |= (*self.pci.get(&(at, offset + i)).unwrap_or(&0) as u64) << (8 * i);
        }
        v
    }

    fn write_pci(&mut self, at: PciAddress, offset: u64, bits: u8, value: u64) {
        for i in 0..(bits / 8) as u64 {
            self.pci.insert((at, offset + i), (value >> (8 * i)) as u8);
        }
    }

    fn sleep_ms(&mut self, ms: u64) {
        self.slept_ms += ms;
    }

    fn notify(&mut self, path: &str, value: u64) {
        self.notes.push((String::from(path), value));
    }

    fn debug(&mut self, text: &str) {
        self.debug.push(String::from(text));
    }
}

fn loaded(tables: &[&[u8]]) -> (Aml, TestHost) {
    let mut aml = Aml::new();
    let mut host = TestHost::default();
    for table in tables {
        aml.load(table, &mut host).unwrap();
    }
    assert!(aml.warnings.is_empty(), "{:#?}", aml.warnings);
    (aml, host)
}

fn int(aml: &mut Aml, host: &mut TestHost, path: &str) -> u64 {
    match aml.evaluate(path, Vec::new(), host).unwrap() {
        Object::Integer(v) => v,
        other => panic!("{path} gave {other:?}"),
    }
}

#[test]
fn q35_loads_whole() {
    let (mut aml, mut host) = loaded(&[Q35_DSDT]);
    // DSDT revision 1: 32-bit integers.
    assert_eq!(aml.ones(), 0xFFFF_FFFF);
    for name in ["\\_S3_", "\\_S4_", "\\_S5_", "\\_SB_.PCI0", "\\_SB_.PCI0.SF8_.KBD_", "\\_GPE._E02", "\\_SB_.CPUS.C000", "\\_SB_.PCI0.PRES.CSEL"] {
        assert!(aml.exists(name), "{name} missing");
    }
    let s5 = aml.evaluate("\\_S5", Vec::new(), &mut host).unwrap().as_package().unwrap();
    assert_eq!(s5.iter().map(|o| o.as_integer().unwrap()).collect::<Vec<_>>(), [0, 0, 0, 0]);
    let s3 = aml.evaluate("\\_S3", Vec::new(), &mut host).unwrap().as_package().unwrap();
    assert_eq!(s3[0].as_integer(), Some(1));
    assert_eq!(aml.ids("\\_SB.PCI0", &mut host), ["PNP0A08", "PNP0A03"]);
    assert_eq!(aml.ids("\\_SB.PCI0.FWCF", &mut host), ["QEMU0002"]);
    assert_eq!(aml.devices_with_id("PNP0C0F", &mut host).len(), 16);
    assert_eq!(aml.status("\\_SB.PCI0.FWCF", &mut host), 0x0B);
    // q35 has no _PTS and no power button device (it is the fixed one).
    assert!(!aml.exists("\\_PTS"));
    assert!(aml.devices_with_id("PNP0C0C", &mut host).is_empty());
}

#[test]
fn q35_cpu_status_reads_its_registers() {
    let (mut aml, mut host) = loaded(&[Q35_DSDT]);
    // CPEN is bit 0 of the byte at 0xCDC (PRST at 0xCD8, offset 4).
    host.set_io(0xCDC, &[1]);
    let status = aml.evaluate("\\_SB.CPUS.CSTA", vec![Object::Integer(3)], &mut host).unwrap();
    assert_eq!(status.as_integer(), Some(0x0F));
    // CSEL (a DWord at 0xCD8) was set to the CPU asked about.
    assert!(host.writes.contains(&(Space::Io, 0xCD8, 32, 3)));
    host.set_io(0xCDC, &[0]);
    assert_eq!(aml.evaluate("\\_SB.CPUS.CSTA", vec![Object::Integer(0)], &mut host).unwrap().as_integer(), Some(0));
}

#[test]
fn q35_pci_config_fields_find_their_device() {
    let (mut aml, mut host) = loaded(&[Q35_DSDT]);
    // PRQA is in SF8's PIRQ region (PCI_Config 0x60): the LPC bridge at
    // 00:1f.0, by SF8's _ADR under PCI0 (bus 0).
    let lpc = PciAddress { segment: 0, bus: 0, device: 0x1F, function: 0 };
    host.pci.insert((lpc, 0x60), 0x0B);
    host.pci.insert((lpc, 0x69), 0x0A);
    assert_eq!(int(&mut aml, &mut host, "\\_SB.PRQA"), 0x0B);
    assert_eq!(int(&mut aml, &mut host, "\\_SB.PRQF"), 0x0A);
    aml.evaluate("\\_SB.PRQB", Vec::new(), &mut host).unwrap();
    aml.store_named(&mut host, "\\_SB_.PRQB", Object::Integer(0x80)).unwrap();
    assert_eq!(host.pci.get(&(lpc, 0x61)), Some(&0x80));
}

#[test]
fn q35_cpu_hotplug_scan_runs_and_cleans_up() {
    let (mut aml, mut host) = loaded(&[Q35_DSDT]);
    // CPU 2 was added: CINS (bit 1 at 0xCDC) and CDAT (0xCE0) say so the
    // first time round.
    host.set_io(0xCE0, &[2, 0, 0, 0]);
    host.set_io(0xCDC, &[0b11]);
    aml.evaluate("\\_GPE._E02", Vec::new(), &mut host).unwrap_or_else(|e| panic!("{e}"));
    // The scan made its temporary packages inside the method only.
    assert!(!aml.exists("\\_SB_.CPUS.CSCN.CNEW"));
    assert!(host.notes.iter().any(|(path, value)| path == "\\_SB_.CPUS.C002" && *value == 1), "{:?}", host.notes);
    assert!(host.debug.contains(&String::from("0x2")));
}

#[test]
fn operators() {
    let (mut aml, mut host) = loaded(&[OPS]);
    assert_eq!(int(&mut aml, &mut host, "\\ARIT"), 8070);
    assert_eq!(int(&mut aml, &mut host, "\\LOOP"), 25);
    assert_eq!(aml.evaluate("\\FACT", vec![Object::Integer(5)], &mut host).unwrap().as_integer(), Some(120));
    assert_eq!(aml.evaluate("\\STRS", Vec::new(), &mut host).unwrap().as_str().as_deref(), Some("0x2A0000000000000006"));
    assert_eq!(int(&mut aml, &mut host, "\\BUFS"), 0x5BBAA);
    assert_eq!(aml.evaluate("\\BUFV", Vec::new(), &mut host).unwrap().as_bytes(), Some(vec![1, 0xAA, 0xBB, 5]));
    assert_eq!(int(&mut aml, &mut host, "\\PKGS"), 4 * 256 + 20 + 2 * 65536);
    assert_eq!(int(&mut aml, &mut host, "\\REFS"), 99);
    assert_eq!(int(&mut aml, &mut host, "\\TEMP"), 7);
    assert_eq!(int(&mut aml, &mut host, "\\TEMP"), 7);
    assert!(!aml.exists("\\TEMP.TMPV"));
    assert_eq!(int(&mut aml, &mut host, "\\TYPS"), 0x0F20_0104);
}

#[test]
fn fields_in_io_space() {
    let (mut aml, mut host) = loaded(&[OPS]);
    assert_eq!(int(&mut aml, &mut host, "\\PRTS"), 0x12F3);
    assert_eq!(host.io.get(&0x400), Some(&0x12));
    assert_eq!(host.io.get(&0x401), Some(&0xF3));
    // A 16-bit field with byte access: two byte writes.
    assert_eq!(host.io16(0x402), 0xBEEF);
    assert!(host.writes.contains(&(Space::Io, 0x402, 8, 0xEF)));
    assert!(host.writes.contains(&(Space::Io, 0x403, 8, 0xBE)));
}

#[test]
fn index_fields_go_through_their_registers() {
    let (mut aml, mut host) = loaded(&[OPS]);
    host.indexed.insert(0x10, 0x42);
    assert_eq!(int(&mut aml, &mut host, "\\IDXM"), 0x42);
    assert_eq!(host.indexed.get(&0x11), Some(&0x77));
}

#[test]
fn osi_answers_as_windows() {
    let mut aml = Aml::new();
    let mut host = TestHost::default();
    let yes = aml.evaluate("\\_OSI", vec![Object::string("Windows 2015")], &mut host).unwrap();
    assert_eq!(yes.as_integer(), Some(u64::MAX));
    let no = aml.evaluate("\\_OSI", vec![Object::string("Linux")], &mut host).unwrap();
    assert_eq!(no.as_integer(), Some(0));
}

/// A definition block of hand-assembled AML.
fn block(signature: &[u8; 4], revision: u8, body: &[u8]) -> Vec<u8> {
    let mut table = vec![0u8; 36];
    table[..4].copy_from_slice(signature);
    table[4..8].copy_from_slice(&((36 + body.len()) as u32).to_le_bytes());
    table[8] = revision;
    table.extend_from_slice(body);
    table
}

#[test]
fn integers_are_32_bit_in_an_old_dsdt() {
    // Method (TEST) { Return (Ones + 2) }
    let body = [0x14, 0x0C, b'T', b'E', b'S', b'T', 0x00, 0xA4, 0x72, 0xFF, 0x0A, 0x02, 0x00];
    let mut aml = Aml::new();
    let mut host = TestHost::default();
    aml.load(&block(b"DSDT", 1, &body), &mut host).unwrap();
    assert_eq!(int(&mut aml, &mut host, "\\TEST"), 1);
    let mut aml = Aml::new();
    aml.load(&block(b"DSDT", 2, &body), &mut host).unwrap();
    assert_eq!(int(&mut aml, &mut host, "\\TEST"), 1);
    // Ones itself.
    let body = [0x14, 0x08, b'O', b'N', b'E', b'S', 0x00, 0xA4, 0xFF];
    let mut aml = Aml::new();
    aml.load(&block(b"DSDT", 1, &body), &mut host).unwrap();
    assert_eq!(int(&mut aml, &mut host, "\\ONES"), 0xFFFF_FFFF);
}

#[test]
fn a_bad_corner_does_not_lose_the_rest() {
    // Device (DEV1) { <unknown opcode 0xEE> }, Name (GOOD, 5)
    let body = [0x5B, 0x82, 0x07, b'D', b'E', b'V', b'1', 0xEE, 0xEE, 0x08, b'G', b'O', b'O', b'D', 0x0A, 0x05];
    let mut aml = Aml::new();
    let mut host = TestHost::default();
    aml.load(&block(b"SSDT", 2, &body), &mut host).unwrap();
    assert!(aml.exists("\\DEV1"));
    assert_eq!(int(&mut aml, &mut host, "\\GOOD"), 5);
    assert_eq!(aml.warnings.len(), 1);
}

#[test]
fn a_loop_that_never_ends_is_stopped() {
    // Method (SPIN) { While (One) { } }
    let body = [0x14, 0x09, b'S', b'P', b'I', b'N', 0x00, 0xA2, 0x02, 0x01];
    let mut aml = Aml::new();
    let mut host = TestHost::default();
    aml.load(&block(b"SSDT", 2, &body), &mut host).unwrap();
    let error = aml.evaluate("\\SPIN", Vec::new(), &mut host).unwrap_err();
    assert!(error.0.contains("While"), "{error}");
}

#[test]
fn eisa_ids() {
    assert_eq!(eisa_id(0x0C0C_D041), "PNP0C0C");
    assert_eq!(eisa_id(0x0A0C_D041), "PNP0C0A");
    assert_eq!(normalize("\\_SB.PCI0.LPC"), "\\_SB_.PCI0.LPC_");
    assert_eq!(normalize("\\"), "\\");
    assert_eq!(parent("\\_SB_.PCI0"), "\\_SB_");
    assert_eq!(parent("\\_SB_"), "\\");
}

/// A real machine's tables (a directory of DSDT.aml and SSDT*.aml, from
/// OTW_ACPI_TABLES, e.g. copied out of /sys/firmware/acpi/tables): they
/// load, and the sleep packages are there.
#[test]
#[ignore = "a real machine's ACPI tables (OTW_ACPI_TABLES=dir); make test-real"]
fn real_machine_tables() {
    let Some(dir) = std::env::var_os("OTW_ACPI_TABLES") else {
        eprintln!("skipping: OTW_ACPI_TABLES is not set");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let mut tables = vec![std::fs::read(dir.join("DSDT.aml")).unwrap()];
    let mut ssdts: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("SSDT")).collect();
    ssdts.sort();
    for p in ssdts {
        tables.push(std::fs::read(p).unwrap());
    }
    let mut aml = Aml::new();
    let mut host = TestHost::default();
    for table in &tables {
        aml.load(table, &mut host).unwrap();
    }
    for w in &aml.warnings {
        eprintln!("warning: {w}");
    }
    eprintln!("{} names", aml.paths().count());
    assert!(aml.exists("\\_S5"));
    let s5 = aml.evaluate("\\_S5", Vec::new(), &mut host).unwrap();
    eprintln!("_S5 = {s5:?}");
    if aml.exists("\\_PTS") {
        let r = aml.evaluate("\\_PTS", vec![Object::Integer(5)], &mut host);
        eprintln!("_PTS(5): {r:?}");
        assert!(r.is_ok());
    }
    assert!(aml.warnings.len() < 5, "{:#?}", aml.warnings);
}
