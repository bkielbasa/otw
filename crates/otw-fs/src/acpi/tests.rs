//! The platform over recorded tables: QEMU q35's (what the VMs OTW is
//! tried in have) and a laptop's (testdata/laptop.asl): powering off,
//! sleeping and waking in the order ACPI wants, restarting, the buttons,
//! the lid, the battery and the backlight.

use super::aml::tests::{TestHost, Q35_DSDT};
use super::aml::{AmlError, Host, PciAddress, Space};
use super::ec::tests::FakeEc;
use super::*;

const Q35_FADT: &[u8] = include_bytes!("testdata/q35-FACP.aml");
const LAPTOP: &[u8] = include_bytes!("testdata/laptop.aml");

fn q35() -> (Platform, TestHost) {
    let mut host = TestHost::default();
    let mut platform = Platform::new(Fadt::parse(Q35_FADT).unwrap());
    platform.load(Q35_DSDT, &mut host).unwrap();
    platform.start(&mut host);
    assert!(platform.aml.warnings.is_empty(), "{:#?}", platform.aml.warnings);
    // PM1 status (0x600-0x601) and GPE0 status (0x620-0x627) clear what
    // is written to them.
    host.clear_on_write = vec![0x600..0x602, 0x620..0x628];
    // In ACPI mode.
    host.set_io(0x604, &[0x01, 0x00]);
    host.writes.clear();
    (platform, host)
}

#[test]
fn q35_powers_off_through_pm1_control() {
    let (mut platform, mut host) = q35();
    assert_eq!(platform.sleep_types(S5, &mut host), Some((0, 0)));
    platform.enter_sleep_state(S5, &mut host).unwrap();
    // The wake status cleared, then SLP_TYP 0 written, then with SLP_EN.
    assert_eq!(
        host.writes,
        [(Space::Io, 0x600, 16, 0x8000), (Space::Io, 0x604, 16, 0x0001), (Space::Io, 0x604, 16, 0x2001)]
    );
}

#[test]
fn q35_sleeps_in_s3() {
    let (mut platform, mut host) = q35();
    assert_eq!(platform.sleep_types(S3, &mut host), Some((1, 1)));
    platform.enter_sleep_state(S3, &mut host).unwrap();
    assert_eq!(host.writes.last(), Some(&(Space::Io, 0x604, 16, 0x2401)));
    assert!(platform.after_waking(S3, &mut host).is_empty());
}

#[test]
fn q35_restarts_through_the_reset_register() {
    let (platform, mut host) = q35();
    assert!(platform.reset(&mut host));
    assert_eq!(host.writes, [(Space::Io, 0xCF9, 8, 0x0F)]);
}

#[test]
fn q35_power_button_is_the_fixed_one() {
    let (mut platform, mut host) = q35();
    platform.enable_events(&mut host).unwrap();
    // PWRBTN_EN (and SLPBTN_EN: q35 has no sleep button device) in PM1's
    // enable half, at 0x602.
    assert_eq!(host.io16(0x602) & pm1::PWRBTN, pm1::PWRBTN);
    // The GPEs with methods (_E01, _E02) are enabled at 0x628.
    assert_eq!(host.io.get(&0x628), Some(&0b110));
    assert!(platform.handle_sci(&mut host).is_empty());
    // QEMU's system_powerdown: PWRBTN_STS.
    host.set_io(0x600, &[0x00, 0x01]);
    assert_eq!(platform.handle_sci(&mut host), [Event::PowerButton]);
    assert_eq!(host.io16(0x600), 0, "the status was cleared");
    assert!(platform.handle_sci(&mut host).is_empty());
}

#[test]
fn q35_gpe_runs_its_method() {
    let (mut platform, mut host) = q35();
    platform.enable_events(&mut host).unwrap();
    // CPU hotplug (GPE 2): the scan runs and tells of CPU 1.
    host.set_io(0xCE0, &[1, 0, 0, 0]);
    host.set_io(0xCDC, &[0b10]);
    host.set_io(0x620, &[0b100]);
    let events = platform.handle_sci(&mut host);
    assert_eq!(events, [Event::Notify(String::from("\\_SB_.CPUS.C001"), 1)]);
    assert_eq!(host.io.get(&0x620), Some(&0), "an edge GPE is cleared");
}

/// The laptop: the q35 FADT, made a laptop's (a mobile profile, a
/// control-method power button).
fn laptop_fadt() -> Fadt {
    let mut bytes = Q35_FADT.to_vec();
    bytes[45] = 2;
    bytes[112] |= fadt::flags::PWR_BUTTON as u8;
    Fadt::parse(&bytes).unwrap()
}

/// The laptop's hardware: its embedded controller behind ports 0x62 and
/// 0x66, the rest as plain registers.
struct Laptop {
    ec: FakeEc,
    rest: TestHost,
}

impl Host for Laptop {
    fn read(&mut self, space: Space, address: u64, bits: u8) -> Result<u64, AmlError> {
        if space == Space::Io && (address == 0x62 || address == 0x66) {
            return self.ec.read(space, address, bits);
        }
        self.rest.read(space, address, bits)
    }
    fn write(&mut self, space: Space, address: u64, bits: u8, value: u64) -> Result<(), AmlError> {
        if space == Space::Io && (address == 0x62 || address == 0x66) {
            return self.ec.write(space, address, bits, value);
        }
        self.rest.write(space, address, bits, value)
    }
    fn read_pci(&mut self, at: PciAddress, offset: u64, bits: u8) -> u64 {
        self.rest.read_pci(at, offset, bits)
    }
    fn write_pci(&mut self, at: PciAddress, offset: u64, bits: u8, value: u64) {
        self.rest.write_pci(at, offset, bits, value)
    }
    fn notify(&mut self, path: &str, value: u64) {
        self.rest.notify(path, value)
    }
}

fn laptop() -> (Platform, Laptop) {
    let mut host = Laptop { ec: FakeEc::new(), rest: TestHost::default() };
    // The lid open, on battery, a battery in.
    host.ec.space[0x30] = 0b101;
    let mut put16 = |at: usize, v: u16| host.ec.space[at..at + 2].copy_from_slice(&v.to_le_bytes());
    put16(0x34, 1500); // rate
    put16(0x36, 2250); // remaining
    put16(0x38, 11800); // voltage
    put16(0x3A, 4500); // last full
    put16(0x3C, 5000); // design
    put16(0x3E, 11100); // design voltage
    host.ec.space[0x32] = 1; // discharging
    let mut platform = Platform::new(laptop_fadt());
    platform.load(LAPTOP, &mut host).unwrap();
    platform.start(&mut host);
    assert!(platform.aml.warnings.is_empty(), "{:#?}", platform.aml.warnings);
    host.rest.clear_on_write = vec![0x600..0x602, 0x620..0x628];
    host.rest.set_io(0x604, &[0x01, 0x00]);
    (platform, host)
}

#[test]
fn laptop_starts_its_embedded_controller() {
    let (mut platform, mut host) = laptop();
    let ec = platform.ec.clone().unwrap();
    assert_eq!(ec.path, "\\_SB_.PCI0.LPCB.EC0_");
    assert_eq!(ec.ports, ec::Ports { data: 0x62, command: 0x66 });
    assert_eq!(ec.gpe, Some(0x17));
    // _REG(EmbeddedControl, 1) ran, and _INI found Windows 2015.
    assert_eq!(platform.aml.integer("\\_SB.PCI0.LPCB.EC0.ECOK", &mut host).unwrap(), 1);
    assert_eq!(platform.aml.integer("\\OSYS", &mut host).unwrap(), 2015);
    assert!(platform.fadt.mobile() && !platform.fadt.fixed_power_button());
}

#[test]
fn laptop_battery_and_ac() {
    let (mut platform, mut host) = laptop();
    let source = platform.power_source(&mut host);
    assert_eq!(source.ac_online, Some(false));
    assert_eq!(source.batteries.len(), 1);
    let battery = &source.batteries[0];
    assert!(battery.present);
    assert_eq!(battery.info.model, "OTW-LAPTOP");
    assert_eq!((battery.info.design_capacity, battery.info.full_capacity, battery.info.warning_capacity), (5000, 4500, 450));
    assert!(battery.info.milliamp_hours);
    assert_eq!(battery.percent(), Some(50));
    assert_eq!(battery.seconds_left(), Some(5400));
    assert!(!source.on_ac());
    // Plugged in and charging; the EC gives the rate as a negative number.
    host.ec.space[0x30] = 0b111;
    host.ec.space[0x32] = 2;
    host.ec.space[0x34..0x36].copy_from_slice(&(-1500i16 as u16).to_le_bytes());
    let source = platform.power_source(&mut host);
    assert_eq!(source.ac_online, Some(true));
    assert!(source.charging());
    assert_eq!(source.batteries[0].state.rate, 1500);
    assert_eq!(source.batteries[0].seconds_left(), None);
    // The battery taken out: _STA without bit 4.
    host.ec.space[0x30] = 0b011;
    let source = platform.power_source(&mut host);
    assert!(!source.has_battery());
}

#[test]
fn laptop_lid() {
    let (mut platform, mut host) = laptop();
    assert_eq!(platform.lid_open(&mut host), Some(true));
    host.ec.space[0x30] &= !1;
    assert_eq!(platform.lid_open(&mut host), Some(false));
}

#[test]
fn laptop_backlight() {
    let (mut platform, mut host) = laptop();
    let lights = platform.backlights(&mut host);
    assert_eq!(lights.len(), 1);
    let light = &lights[0];
    assert_eq!(light.path, "\\_SB_.PCI0.GFX0.LCD0");
    assert_eq!(light.levels, [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100]);
    assert_eq!((light.on_ac, light.on_battery), (Some(80), Some(50)));
    assert_eq!(platform.set_brightness(&mut host, light, 43).unwrap(), 40);
    // _BCM put 40% of 255 into the EC's brightness byte.
    assert_eq!(host.ec.space[0x50], 102);
    assert_eq!(platform.brightness(&mut host, light), Some(40));
}

#[test]
fn laptop_events_come_from_the_embedded_controller_and_gpes() {
    let (mut platform, mut host) = laptop();
    platform.enable_events(&mut host).unwrap();
    // The fixed power button is not enabled (it is a control-method one);
    // the EC's GPE 0x17 (0x622 bit 7) and _L1D (0x623 bit 5) are.
    assert_eq!(host.rest.io16(0x602) & pm1::PWRBTN, 0);
    assert_eq!(host.rest.io.get(&0x62A), Some(&0x80));
    assert_eq!(host.rest.io.get(&0x62B), Some(&0x20));
    // The lid closes: the EC raises its GPE with query 0x1A.
    host.ec.queries.push(0x1A);
    host.rest.set_io(0x622, &[0x80]);
    assert_eq!(platform.handle_sci(&mut host), [Event::Lid]);
    // The AC adapter, and brightness keys.
    host.ec.queries.extend([0x20, 0x21]);
    host.rest.set_io(0x622, &[0x80]);
    assert_eq!(platform.handle_sci(&mut host), [Event::Ac, Event::Battery, Event::BrightnessUp]);
    // The power button, through _L1D's Notify.
    host.rest.set_io(0x623, &[0x20]);
    assert_eq!(platform.handle_sci(&mut host), [Event::PowerButton]);
    assert_eq!(host.rest.io.get(&0x623), Some(&0), "the level GPE is cleared after its method");
}

#[test]
fn laptop_powers_off_after_pts() {
    let (mut platform, mut host) = laptop();
    host.rest.writes.clear();
    platform.enter_sleep_state(S5, &mut host).unwrap();
    let writes = &host.rest.writes;
    let pts = writes.iter().position(|w| *w == (Space::Io, 0x80, 8, 0x55)).expect("_PTS(5) ran");
    let off = writes.iter().position(|w| *w == (Space::Io, 0x604, 16, 0x3C01)).expect("SLP_TYP 7 with SLP_EN");
    assert!(pts < off);
    assert_eq!(writes[off - 1], (Space::Io, 0x604, 16, 0x1C01));
    assert_eq!(platform.aml.integer("\\SSTV", &mut host).unwrap(), 0);
}

#[test]
fn laptop_sleeps_and_wakes() {
    let (mut platform, mut host) = laptop();
    platform.enter_sleep_state(S3, &mut host).unwrap();
    assert!(host.rest.writes.contains(&(Space::Io, 0x80, 8, 0x53)));
    assert_eq!(host.rest.writes.last(), Some(&(Space::Io, 0x604, 16, 0x3401)));
    assert_eq!(platform.aml.integer("\\SSTV", &mut host).unwrap(), 3);
    platform.after_waking(S3, &mut host);
    assert_eq!(host.rest.io.get(&0x80), Some(&0xA3));
    assert_eq!(platform.aml.integer("\\SSTV", &mut host).unwrap(), 1);
    assert_eq!(platform.aml.integer("\\WAKN", &mut host).unwrap(), 1);
}
