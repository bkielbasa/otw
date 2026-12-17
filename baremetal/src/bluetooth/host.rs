//! The Bluetooth host: sets the adapter up (vendor firmware first, where
//! needed), looks for devices, connects and pairs with them (classic:
//! Secure Simple Pairing, which the adapter runs, or a PIN; LE: SMP), keeps
//! their keys, reconnects the paired ones, and turns keyboards and mice
//! into input (HIDP, HOGP). Sans-I/O: packets and the user's requests go
//! in, packets to send, files to read and write and input come out; the
//! kernel's USB transport (`super`) does the rest. Tested with recorded
//! and hand-built packet traces.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::gatt::{self, Phase};
use super::hci::{self, Event};
use super::hidp::{self, Reports};
use super::keys::{self, Key, Paired};
use super::l2cap::{self, Accept, ChannelEvent, Recombine, Signaling};
use super::smp::{self, Action, Pairing};
use super::{firmware, sdp, Address, DeviceKind, DeviceStatus, Prompt, Request, Status};
use crate::usb::class::InputEvent;

/// What the host wants done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    /// An HCI command (over the control endpoint).
    Command(Vec<u8>),
    /// An ACL packet (over the bulk endpoint).
    Acl(Vec<u8>),
    /// Read this firmware file (under `firmware::DIRECTORY`): `firmware`.
    Firmware(String),
    /// Keep this as the store of paired devices (`keys::PATH`).
    Save(String),
    Log(String),
}

/// A device a scan found.
#[derive(Clone, Debug, Default)]
struct Found {
    address: Address,
    le: bool,
    address_type: u8,
    name: String,
    kind: DeviceKind,
    rssi: Option<i8>,
    page_scan_mode: u8,
    clock_offset: u16,
}

/// Where setting the adapter up is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Setup {
    Reset,
    Version,
    RealtekRom { lmp: u16, hci: u16 },
    IntelVersion,
    IntelBootParams(firmware::IntelVersion),
    /// Firmware commands are going; then (Intel) a reset into it.
    Loading { intel_boot: Option<u32> },
    /// Waiting for an Intel adapter to boot its firmware.
    IntelBooting { since_us: u64 },
    /// The ordinary commands (an index into `INIT`).
    Init(usize),
    Ready,
}

/// What a classic connection is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClassicStep {
    /// Authenticating and encrypting.
    Securing,
    /// Asking SDP for the report descriptor.
    Sdp,
    /// Opening the HID channels.
    Channels,
    Ready,
}

/// A connection to a device.
struct Connection {
    handle: u16,
    address: Address,
    address_type: u8,
    le: bool,
    /// The user asked to pair (or a scan's device is being connected).
    pairing: bool,
    encrypted: bool,
    signaling: Signaling,
    recombine: Recombine,
    step: ClassicStep,
    /// SDP: its channel, the answer so far, and where to continue.
    sdp: Option<(u16, Vec<u8>)>,
    sdp_transaction: u16,
    reports: Option<Reports>,
    lights: Option<u8>,
    /// LE: the pairing under way, the GATT client.
    smp: Option<Pairing>,
    gatt: Option<gatt::Client>,
    /// Classic: the device's IO capability (from its answer).
    their_io: Option<u8>,
}

impl Connection {
    fn new(handle: u16, address: Address, address_type: u8, le: bool, pairing: bool) -> Self {
        Self {
            handle,
            address,
            address_type,
            le,
            pairing,
            encrypted: false,
            signaling: Signaling::new(le),
            recombine: Recombine::default(),
            step: ClassicStep::Securing,
            sdp: None,
            sdp_transaction: 0,
            reports: None,
            lights: None,
            smp: None,
            gatt: None,
            their_io: None,
        }
    }
}

/// Who answers the prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asker {
    /// The adapter's User Confirmation Request (classic).
    Classic(Address),
    /// SMP on this connection.
    Le(u16),
    /// Nothing to answer (a passkey to type): "no" cancels the pairing.
    Shown(Address),
}

/// LE scan intervals: looking for devices (the user), or for paired ones
/// coming back (in the background, lightly).
const SCAN_ACTIVE: (u16, u16) = (0x0060, 0x0030);
const SCAN_BACKGROUND: (u16, u16) = (0x0800, 0x0012);
/// How long a scan the user starts runs (about half a minute, as the
/// panel and Settings promise), and the inquiry's length in its 1.28 s
/// units (23: 29.4 s).
const SCAN_US: u64 = 30_000_000;
const INQUIRY_LENGTH: u8 = 23;
/// Give up connecting to an LE device after this long.
const CONNECT_US: u64 = 10_000_000;

pub struct Host {
    setup: Setup,
    pub vendor: (u16, u16),
    /// Commands waiting to be sent, and the opcode we wait on.
    commands: VecDeque<Vec<u8>>,
    waiting: Option<u16>,
    /// When the command waited on went.
    sent_us: u64,
    firmware: VecDeque<Vec<u8>>,
    out: Vec<Output>,
    input: Vec<InputEvent>,
    now_us: u64,
    rng: Box<dyn FnMut() -> u64 + Send>,

    pub address: Address,
    pub name: String,
    powered: bool,
    /// LE commands work (the adapter does LE).
    le: bool,
    /// ACL packets: the adapter's size, how many it takes now; LE's own.
    acl_mtu: usize,
    acl_credits: u16,
    le_mtu: usize,
    le_credits: u16,
    acl_queue: VecDeque<(u16, Vec<u8>)>,
    in_flight: Vec<(u16, u16)>,

    /// The user's scan: until when; whether inquiry is still on.
    scan_until: Option<u64>,
    inquiring: bool,
    /// The LE scan as set: off, active, background.
    le_scan: Option<bool>,
    /// An LE connection being made: to whom, since when.
    le_connecting: Option<(Address, u64, bool)>,
    /// Classic devices to ask for their names, after the inquiry.
    names: VecDeque<Found>,
    found: Vec<Found>,
    paired: Vec<Paired>,
    connections: Vec<Connection>,
    /// The adapter's P-256 key (for LE Secure Connections), and the
    /// connection waiting for it or for a Diffie-Hellman key.
    local_key: Option<[u8; 64]>,
    key_wanted: Vec<u16>,
    dhkey_for: Option<u16>,
    prompt: Option<(Prompt, Asker)>,
    message: Option<String>,
    /// The device `message` tells a failure about.
    failed: Option<Address>,
    changed: bool,
    /// The device the user asked to pair, being connected.
    pending_pair: Option<Address>,
    /// The paired device the user asked to connect, being connected.
    pending_connect: Option<Address>,
    /// A Realtek adapter's ROM version (which patch it takes).
    firmware_rom: u8,
    /// Firmware was loaded: the adapter set up as it is now.
    firmware_done: bool,
}

/// The commands that set an adapter up (after its reset and firmware).
fn init(index: usize, name: &str) -> Option<Vec<u8>> {
    Some(match index {
        0 => hci::command(hci::READ_BD_ADDR, &[]),
        1 => hci::command(hci::READ_BUFFER_SIZE, &[]),
        // Every event, LE's too.
        2 => hci::set_event_mask(0x3DBF_FFFF_FFFF_FFFF),
        3 => hci::command(hci::WRITE_SIMPLE_PAIRING_MODE, &[1]),
        // Inquiry answers with RSSI and extended data (names).
        4 => hci::command(hci::WRITE_INQUIRY_MODE, &[2]),
        // A desktop computer.
        5 => hci::write_class_of_device(0x00_0104),
        6 => hci::write_local_name(name),
        7 => hci::command(hci::WRITE_LE_HOST_SUPPORTED, &[1, 0]),
        // Connections, advertising reports, long term key requests, the
        // P-256 key and Diffie-Hellman key, enhanced connections.
        8 => hci::le_set_event_mask(0x0000_0000_0000_03FF),
        9 => hci::command(hci::LE_READ_BUFFER_SIZE, &[]),
        _ => return None,
    })
}

fn kind_of_class(class: u32) -> DeviceKind {
    match (class >> 8) & 0x1F {
        0x01 => DeviceKind::Computer,
        0x02 => DeviceKind::Phone,
        0x04 => DeviceKind::Audio,
        0x05 => match ((class >> 6) & 3, (class >> 2) & 0xF) {
            (0, 1 | 2) => DeviceKind::Gamepad,
            (1, _) => DeviceKind::Keyboard,
            (2, _) => DeviceKind::Mouse,
            (3, _) => DeviceKind::Combo,
            _ => DeviceKind::Other,
        },
        _ => DeviceKind::Other,
    }
}

fn kind_of_appearance(appearance: u16) -> DeviceKind {
    match appearance {
        0x03C1 => DeviceKind::Keyboard,
        0x03C2 => DeviceKind::Mouse,
        0x03C3 | 0x03C4 => DeviceKind::Gamepad,
        0x03C0 => DeviceKind::Combo,
        0x0040..=0x007F => DeviceKind::Phone,
        0x0080..=0x00BF => DeviceKind::Computer,
        0x0940..=0x097F => DeviceKind::Audio,
        _ => DeviceKind::Other,
    }
}

impl Host {
    /// A host for a new adapter (USB `vendor`:`product`), with the
    /// paired devices `store` keeps (its text, if any).
    pub fn new(vendor: (u16, u16), store: Option<&str>, rng: Box<dyn FnMut() -> u64 + Send>) -> Self {
        let paired = store.map(keys::read).unwrap_or_default();
        let powered = !store.is_some_and(|s| s.lines().any(|l| l == "radio\toff"));
        let mut host = Self {
            setup: Setup::Reset,
            vendor,
            commands: VecDeque::new(),
            waiting: None,
            sent_us: 0,
            firmware: VecDeque::new(),
            out: Vec::new(),
            input: Vec::new(),
            now_us: 0,
            rng,
            address: Address::default(),
            name: String::from("OTW"),
            powered,
            le: false,
            acl_mtu: 27,
            acl_credits: 1,
            le_mtu: 0,
            le_credits: 0,
            acl_queue: VecDeque::new(),
            in_flight: Vec::new(),
            scan_until: None,
            inquiring: false,
            le_scan: None,
            le_connecting: None,
            names: VecDeque::new(),
            found: Vec::new(),
            paired,
            connections: Vec::new(),
            local_key: None,
            key_wanted: Vec::new(),
            dhkey_for: None,
            prompt: None,
            message: None,
            failed: None,
            changed: true,
            pending_pair: None,
            pending_connect: None,
            firmware_rom: 0,
            firmware_done: false,
        };
        host.send(hci::command(hci::RESET, &[]));
        host
    }

    #[cfg(test)]
    pub fn ready(&self) -> bool {
        self.setup == Setup::Ready
    }

    /// What to do now (taken).
    pub fn take_output(&mut self) -> Vec<Output> {
        self.pump();
        core::mem::take(&mut self.out)
    }

    /// Input from keyboards and mice (taken).
    pub fn take_input(&mut self, into: &mut Vec<InputEvent>) {
        into.append(&mut self.input);
    }

    /// Whether the status changed since asked last.
    pub fn take_changed(&mut self) -> bool {
        core::mem::take(&mut self.changed)
    }

    fn log(&mut self, text: String) {
        self.out.push(Output::Log(text));
    }

    fn tell(&mut self, text: String) {
        self.log(format!("Bluetooth: {text}"));
        self.message = Some(text);
        self.failed = None;
        self.changed = true;
    }

    /// Tell that connecting or pairing `address` failed, and why.
    fn fail(&mut self, address: Address, text: String) {
        self.tell(text);
        self.failed = Some(address);
    }

    // ── Commands ──

    fn send(&mut self, command: Vec<u8>) {
        self.commands.push_back(command);
    }

    /// Send the next command if the adapter takes one; ACL data while it
    /// has room.
    fn pump(&mut self) {
        if self.waiting.is_none() {
            if let Some(command) = self.firmware.pop_front().or_else(|| self.commands.pop_front()) {
                let opcode = u16::from_le_bytes([command[0], command[1]]);
                // Intel's reset answers with its boot event, not with a
                // completion.
                if opcode != firmware::INTEL_RESET {
                    self.waiting = Some(opcode);
                    self.sent_us = self.now_us;
                }
                self.out.push(Output::Command(command));
            }
        }
        while let Some((handle, _)) = self.acl_queue.front() {
            let le = self.connections.iter().find(|c| c.handle == *handle).is_some_and(|c| c.le) && self.le_mtu > 0;
            let credits = if le { &mut self.le_credits } else { &mut self.acl_credits };
            if *credits == 0 {
                break;
            }
            *credits -= 1;
            let Some((handle, packet)) = self.acl_queue.pop_front() else { break };
            match self.in_flight.iter_mut().find(|(h, _)| *h == handle) {
                Some((_, n)) => *n += 1,
                None => self.in_flight.push((handle, 1)),
            }
            self.out.push(Output::Acl(packet));
        }
    }

    /// An L2CAP frame to a connection, cut to the adapter's packet size.
    fn send_frame(&mut self, handle: u16, cid: u16, payload: &[u8]) {
        self.send_l2cap(handle, l2cap::frame(cid, payload));
    }

    fn send_l2cap(&mut self, handle: u16, frame: Vec<u8>) {
        let le = self.connections.iter().find(|c| c.handle == handle).is_some_and(|c| c.le);
        let mtu = if le && self.le_mtu > 0 { self.le_mtu } else { self.acl_mtu };
        for packet in l2cap::fragment(handle, le, &frame, mtu) {
            self.acl_queue.push_back((handle, packet));
        }
    }

    fn connection(&mut self, handle: u16) -> Option<&mut Connection> {
        self.connections.iter_mut().find(|c| c.handle == handle)
    }

    // ── Events ──

    /// An event packet from the adapter.
    pub fn event(&mut self, packet: &[u8]) {
        let Some(event) = Event::decode(packet) else {
            return self.log(format!("Bluetooth: an event cut short: {packet:02x?}"));
        };
        match event {
            Event::CommandComplete { opcode, status, data } => {
                if self.waiting == Some(opcode) {
                    self.waiting = None;
                }
                self.completed(opcode, status, &data);
            }
            Event::CommandStatus { status, opcode } => {
                if self.waiting == Some(opcode) {
                    self.waiting = None;
                }
                if status != 0 {
                    self.command_failed(opcode, status);
                }
            }
            Event::Vendor(data) => self.vendor_event(&data),
            Event::HardwareError(code) => {
                self.tell(format!("The adapter reported a hardware error ({code:#x})."));
            }
            event if self.setup == Setup::Ready => self.ready_event(event),
            _ => {}
        }
    }

    fn command_failed(&mut self, opcode: u16, status: u8) {
        match opcode {
            hci::CREATE_CONNECTION | hci::LE_CREATE_CONNECTION => {
                self.le_connecting = None;
                let address = self.pending_pair.take().or(self.pending_connect.take());
                match address {
                    Some(address) => {
                        let text = format!("{} couldn't be connected: {}", self.title(address), hci_why(status, false));
                        self.fail(address, text);
                    }
                    None => self.tell(format!("The device could not be connected (error {status:#04x}).")),
                }
            }
            hci::INQUIRY => {
                self.inquiring = false;
                self.scan_done();
            }
            hci::LE_GENERATE_DHKEY => {
                if let Some(handle) = self.dhkey_for.take() {
                    self.smp_input(handle, |p, _| p.dhkey(None));
                }
            }
            _ => self.log(format!("Bluetooth: command {opcode:#06x} failed ({status:#04x})")),
        }
    }

    fn completed(&mut self, opcode: u16, status: u8, data: &[u8]) {
        match (self.setup, opcode) {
            (Setup::Reset, hci::RESET) => {
                self.setup = Setup::Version;
                self.send(hci::command(hci::READ_LOCAL_VERSION, &[]));
            }
            (Setup::Version, hci::READ_LOCAL_VERSION) => {
                // Status, HCI version and revision, LMP version, maker,
                // LMP subversion.
                let word = |at: usize| data.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
                let (hci_revision, manufacturer, lmp) = (word(2), word(5), word(7));
                self.log(format!(
                    "Bluetooth: adapter {:04x}:{:04x}, HCI {}, maker {manufacturer}, LMP subversion {lmp:#06x}",
                    self.vendor.0,
                    self.vendor.1,
                    data.get(1).copied().unwrap_or(0)
                ));
                match manufacturer {
                    _ if self.firmware_done => self.start_init(),
                    firmware::MANUFACTURER_REALTEK if firmware::realtek_file(lmp, hci_revision).is_some() => {
                        self.setup = Setup::RealtekRom { lmp, hci: hci_revision };
                        self.send(hci::command(firmware::RTL_READ_ROM_VERSION, &[]));
                    }
                    firmware::MANUFACTURER_INTEL => {
                        self.setup = Setup::IntelVersion;
                        self.send(hci::command(firmware::INTEL_READ_VERSION, &[]));
                    }
                    _ => self.start_init(),
                }
            }
            (Setup::RealtekRom { lmp, hci }, firmware::RTL_READ_ROM_VERSION) => {
                let file = firmware::realtek_file(lmp, hci).unwrap_or_default();
                self.out.push(Output::Firmware(file.into()));
                self.setup = Setup::Loading { intel_boot: None };
                // (The ROM version is wanted with the file: kept here.)
                self.firmware_rom = data.get(1).copied().unwrap_or(0);
            }
            (Setup::IntelVersion, firmware::INTEL_READ_VERSION) => match firmware::IntelVersion::parse(data) {
                Some(version) if version.bootloader() => {
                    self.setup = Setup::IntelBootParams(version);
                    self.send(hci::command(firmware::INTEL_READ_BOOT_PARAMS, &[]));
                }
                Some(_) => self.start_init(),
                None => {
                    self.log("Bluetooth: a newer Intel adapter (its version comes as TLV): firmware loading is not supported yet".into());
                    self.start_init();
                }
            },
            (Setup::IntelBootParams(version), firmware::INTEL_READ_BOOT_PARAMS) => match firmware::intel_file(version, data) {
                Some(file) => {
                    self.out.push(Output::Firmware(file));
                    self.setup = Setup::Loading { intel_boot: Some(0) };
                }
                None => self.start_init(),
            },
            (Setup::Loading { intel_boot }, _) => {
                if status != 0 {
                    self.tell(format!("The adapter refused its firmware (error {status:#04x})."));
                    self.firmware.clear();
                }
                if self.firmware.is_empty() && self.waiting.is_none() {
                    match intel_boot {
                        Some(boot) if status == 0 => {
                            // Into the firmware; it says when it runs.
                            self.firmware.push_back(firmware::intel_reset(boot));
                            self.setup = Setup::IntelBooting { since_us: self.now_us };
                        }
                        _ => {
                            // Realtek's patch runs at once; start over.
                            self.setup = Setup::Reset;
                            self.firmware_done = true;
                            self.send(hci::command(hci::RESET, &[]));
                        }
                    }
                }
            }
            (Setup::Init(index), _) => {
                self.init_answer(opcode, status, data);
                self.next_init(index + 1);
            }
            (Setup::Ready, _) => self.ready_answer(opcode, status),
            _ => {}
        }
    }

    fn start_init(&mut self) {
        self.next_init(0);
    }

    fn next_init(&mut self, index: usize) {
        match init(index, &self.name) {
            Some(command) => {
                self.setup = Setup::Init(index);
                self.send(command);
            }
            None => {
                self.setup = Setup::Ready;
                self.log(format!("Bluetooth: ready, address {}{}", self.address.text(), if self.le { ", LE too" } else { "" }));
                self.changed = true;
                self.apply_power();
            }
        }
    }

    fn init_answer(&mut self, opcode: u16, status: u8, data: &[u8]) {
        if status != 0 {
            return;
        }
        match opcode {
            hci::READ_BD_ADDR => {
                if let Some(a) = data.get(1..7) {
                    self.address = Address(a.try_into().unwrap_or_default());
                }
            }
            hci::READ_BUFFER_SIZE => {
                if let (Some(mtu), Some(count)) = (data.get(1..3), data.get(4..6)) {
                    self.acl_mtu = u16::from_le_bytes([mtu[0], mtu[1]]).max(27) as usize;
                    self.acl_credits = u16::from_le_bytes([count[0], count[1]]).max(1);
                }
            }
            hci::LE_READ_BUFFER_SIZE => {
                self.le = true;
                if let (Some(mtu), Some(&count)) = (data.get(1..3), data.get(3)) {
                    self.le_mtu = u16::from_le_bytes([mtu[0], mtu[1]]) as usize;
                    self.le_credits = count as u16;
                    if self.le_mtu == 0 || count == 0 {
                        // Shared with classic.
                        self.le_mtu = 0;
                    }
                }
            }
            _ => {}
        }
    }

    /// The firmware file asked for (None: not there).
    pub fn firmware(&mut self, file: Option<Vec<u8>>) {
        let Setup::Loading { intel_boot } = self.setup else { return };
        let commands = match (file, intel_boot) {
            (None, _) => Err("its firmware file is not there".into()),
            (Some(file), None) => firmware::realtek_patch(&file, self.firmware_rom).map(|p| (firmware::realtek_commands(&p), 0)),
            (Some(file), Some(_)) => firmware::intel_commands(&file),
        };
        match commands {
            Ok((commands, boot)) => {
                self.log(format!("Bluetooth: loading firmware ({} commands)", commands.len()));
                self.firmware.extend(commands);
                if intel_boot.is_some() {
                    self.setup = Setup::Loading { intel_boot: Some(boot) };
                }
            }
            Err(error) => {
                self.tell(format!("The adapter's firmware could not be loaded: {error}. Copy linux-firmware's file into C:\\ProgramData\\OTW\\Bluetooth\\firmware."));
                if intel_boot.is_some() {
                    // In its bootloader the adapter can do nothing else:
                    // it stays unusable.
                    self.setup = Setup::Reset;
                } else {
                    self.start_init();
                }
            }
        }
    }

    fn vendor_event(&mut self, data: &[u8]) {
        // Intel: the firmware booted.
        if let (Setup::IntelBooting { .. }, Some(0x02)) = (self.setup, data.first()) {
            self.setup = Setup::Reset;
            self.firmware_done = true;
            self.send(hci::command(hci::RESET, &[]));
        }
    }

    // ── The user ──

    /// A request from the user (the Settings page).
    pub fn request(&mut self, request: Request) {
        if self.setup != Setup::Ready {
            return;
        }
        self.message = None;
        self.failed = None;
        self.changed = true;
        match request {
            Request::Power(on) => {
                self.powered = on;
                self.save();
                self.apply_power();
            }
            Request::Scan(on) if self.powered => {
                if on {
                    self.found.retain(|f| self.paired.iter().any(|p| p.address == f.address));
                    self.scan_until = Some(self.now_us + SCAN_US);
                    self.inquiring = true;
                    self.send(hci::inquiry(INQUIRY_LENGTH));
                } else {
                    self.stop_scan();
                }
                self.update_le_scan();
            }
            Request::Scan(_) => {}
            Request::Pair { address, le } => self.pair(address, le),
            Request::Answer(yes) => self.answer(yes),
            Request::Remove(address) => {
                self.paired.retain(|p| p.address != address);
                self.save();
                self.disconnect(address);
            }
            Request::Disconnect(address) => self.disconnect(address),
            Request::Connect(address) => self.connect(address),
            Request::Rename { address, name } => {
                let name: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().into();
                if let Some(p) = self.paired.iter_mut().find(|p| p.address == address) {
                    if !name.is_empty() && p.name != name {
                        p.name = name;
                        self.save();
                    }
                }
            }
        }
    }

    /// Connect a paired device that is away: classic, by paging it (the
    /// link key kept secures it); LE, by connecting to it when it
    /// advertises (at once, to its address as kept).
    fn connect(&mut self, address: Address) {
        let Some(p) = self.paired.iter().find(|p| p.address == address) else { return };
        if !self.powered || self.connections.iter().any(|c| c.address == address || Some(c.address) == identity(p)) {
            return;
        }
        let name = self.title(address);
        if let Key::Le { address_type, .. } = p.key {
            if self.le_connecting.is_some() {
                return;
            }
            self.stop_scan();
            self.le_connecting = Some((address, self.now_us, false));
            self.pending_connect = Some(address);
            self.update_le_scan();
            self.send(hci::le_create_connection(address_type, address));
        } else {
            self.stop_scan();
            self.pending_connect = Some(address);
            self.send(hci::create_connection(address, 0, 0));
        }
        self.tell(format!("Connecting to {name}..."));
    }

    /// A paired device was connected: it goes first in the list (most
    /// recently used first), kept so after a restart.
    fn used(&mut self, address: Address) {
        let Some(index) = self.paired.iter().position(|p| p.address == address || identity(p) == Some(address)) else { return };
        if index > 0 {
            let p = self.paired.remove(index);
            self.paired.insert(0, p);
            self.save();
        }
    }

    fn disconnect(&mut self, address: Address) {
        let handles: Vec<u16> = self.connections.iter().filter(|c| c.address == address).map(|c| c.handle).collect();
        for handle in handles {
            // Remote user terminated the connection.
            self.send(hci::disconnect(handle, 0x13));
        }
    }

    fn apply_power(&mut self) {
        if self.powered {
            // Page scan: paired classic devices may connect.
            self.send(hci::write_scan_enable(false, true));
        } else {
            self.stop_scan();
            for handle in self.connections.iter().map(|c| c.handle).collect::<Vec<_>>() {
                self.send(hci::disconnect(handle, 0x15));
            }
            self.send(hci::write_scan_enable(false, false));
        }
        self.update_le_scan();
    }

    fn stop_scan(&mut self) {
        if self.inquiring {
            self.inquiring = false;
            self.send(hci::command(hci::INQUIRY_CANCEL, &[]));
        }
        self.scan_until = None;
    }

    fn scan_done(&mut self) {
        if !self.inquiring && self.scan_until.is_none() {
            self.changed = true;
        }
        // Names of classic devices that gave none.
        if !self.inquiring {
            if let Some(f) = self.names.pop_front() {
                self.send(hci::remote_name_request(f.address, f.page_scan_mode, f.clock_offset));
            }
        }
    }

    /// The LE scan as it should be: active while the user scans, in the
    /// background while paired LE devices are away, else off.
    fn update_le_scan(&mut self) {
        if !self.le {
            return;
        }
        let user = self.scan_until.is_some();
        let away = self.paired.iter().any(|p| p.le() && !self.connections.iter().any(|c| c.address == p.address || Some(c.address) == identity(p)));
        let want = match (self.powered, user, away && self.le_connecting.is_none()) {
            (false, _, _) => None,
            (true, true, _) => Some(true),
            (true, false, true) => Some(false),
            (true, false, false) => None,
        };
        if want == self.le_scan {
            return;
        }
        if self.le_scan.is_some() {
            self.send(hci::le_set_scan_enable(false));
        }
        if let Some(active) = want {
            let (interval, window) = if active { SCAN_ACTIVE } else { SCAN_BACKGROUND };
            self.send(hci::le_set_scan_parameters(active, interval, window));
            self.send(hci::le_set_scan_enable(true));
        }
        self.le_scan = want;
    }

    fn pair(&mut self, address: Address, le: bool) {
        if !self.powered || self.connections.iter().any(|c| c.address == address && c.encrypted) {
            return;
        }
        self.stop_scan();
        let found = self.found.iter().find(|f| f.address == address).cloned().unwrap_or(Found { address, le, ..Found::default() });
        // A device already connected (without keys) pairs on that link.
        if let Some(c) = self.connections.iter_mut().find(|c| c.address == address) {
            c.pairing = true;
            let handle = c.handle;
            return self.secure(handle);
        }
        if le {
            self.le_connecting = Some((address, self.now_us, false));
            self.update_le_scan();
            self.send(hci::le_create_connection(found.address_type, address));
            self.pending_pair = Some(address);
        } else {
            self.pending_pair = Some(address);
            self.send(hci::create_connection(address, found.page_scan_mode, found.clock_offset));
        }
        self.tell(format!("Connecting to {}...", if found.name.is_empty() { address.text() } else { found.name.clone() }));
    }

    fn answer(&mut self, yes: bool) {
        let Some((_, asker)) = self.prompt.take() else { return };
        self.changed = true;
        match asker {
            Asker::Classic(address) => {
                let opcode = if yes { hci::USER_CONFIRMATION_REPLY } else { hci::USER_CONFIRMATION_NEGATIVE_REPLY };
                self.send(hci::with_address(opcode, address));
            }
            Asker::Le(handle) => self.smp_input(handle, |p, _| p.answer(yes)),
            Asker::Shown(address) => {
                if !yes {
                    self.disconnect(address);
                }
            }
        }
    }

    // ── Events once set up ──

    fn ready_answer(&mut self, opcode: u16, status: u8) {
        match opcode {
            hci::INQUIRY_CANCEL => self.scan_done(),
            hci::LE_CREATE_CONNECTION_CANCEL if status != 0 => self.le_connecting = None,
            hci::LINK_KEY_REPLY | hci::LINK_KEY_NEGATIVE_REPLY | hci::PIN_CODE_REPLY | hci::IO_CAPABILITY_REPLY => {}
            hci::LE_LTK_NEGATIVE_REPLY | hci::LE_SET_SCAN_ENABLE | hci::LE_SET_SCAN_PARAMETERS => {}
            _ if status != 0 => self.log(format!("Bluetooth: command {opcode:#06x} failed ({status:#04x})")),
            _ => {}
        }
    }

    fn ready_event(&mut self, event: Event) {
        match event {
            Event::Inquiry(answers) => {
                for answer in answers {
                    let name = hci::name(&answer.eir).unwrap_or_default();
                    let found = Found {
                        address: answer.address,
                        le: false,
                        address_type: 0,
                        name,
                        kind: kind_of_class(answer.class),
                        rssi: answer.rssi,
                        page_scan_mode: answer.page_scan_mode,
                        clock_offset: answer.clock_offset,
                    };
                    if found.name.is_empty() && !self.names.iter().any(|f| f.address == found.address) {
                        self.names.push_back(found.clone());
                    }
                    self.add_found(found);
                }
            }
            Event::InquiryComplete { .. } => {
                self.inquiring = false;
                self.scan_done();
            }
            Event::RemoteName { status, address, name } => {
                if status == 0 {
                    if let Some(f) = self.found.iter_mut().find(|f| f.address == address) {
                        f.name = name.clone();
                    }
                    if let Some(p) = self.paired.iter_mut().find(|p| p.address == address && p.name.is_empty()) {
                        p.name = name;
                    }
                    self.changed = true;
                }
                self.scan_done();
            }
            Event::LeAdvertising(reports) => {
                for report in reports {
                    self.advertisement(report);
                }
            }
            Event::ConnectionRequest { address, link_type, .. } => {
                let paired = self.paired.iter().any(|p| p.address == address && !p.le());
                if link_type == 1 && paired && self.powered {
                    self.send(hci::accept_connection(address));
                } else {
                    // Unacceptable address.
                    self.send(hci::reject_connection(address, 0x0F));
                }
            }
            Event::ConnectionComplete { status, handle, address, link_type, encrypted } => {
                let pairing = self.pending_pair == Some(address);
                if pairing {
                    self.pending_pair = None;
                }
                let connecting = self.pending_connect == Some(address);
                if connecting {
                    self.pending_connect = None;
                }
                if status != 0 {
                    if pairing || connecting {
                        let text = format!("{} couldn't be connected: {}", self.title(address), hci_why(status, pairing));
                        self.fail(address, text);
                    }
                    return;
                }
                if link_type != 1 {
                    return;
                }
                let mut c = Connection::new(handle, address, 0, false, pairing);
                c.encrypted = encrypted;
                self.connections.push(c);
                self.changed = true;
                self.log(format!("Bluetooth: connected to {} (handle {handle:#x})", address.text()));
                self.secure(handle);
            }
            Event::LeConnectionComplete { status, handle, address_type, address, central } => {
                let target = self.le_connecting.take().map(|(a, _, _)| a);
                if status != 0 {
                    let asked = target.filter(|t| self.pending_pair == Some(*t) || self.pending_connect == Some(*t));
                    if let Some(target) = asked {
                        let pairing = self.pending_pair == Some(target);
                        self.pending_pair = None;
                        self.pending_connect = None;
                        let text = format!("{} couldn't be connected: {}", self.title(target), hci_why(status, pairing));
                        self.fail(target, text);
                    }
                    self.update_le_scan();
                    return;
                }
                if target.is_some() && self.pending_connect == target {
                    self.pending_connect = None;
                }
                if !central {
                    // We do not advertise; nothing should connect to us.
                    self.send(hci::disconnect(handle, 0x13));
                    return;
                }
                let pairing = self.pending_pair == Some(address);
                if pairing {
                    self.pending_pair = None;
                }
                self.connections.push(Connection::new(handle, address, address_type, true, pairing));
                self.changed = true;
                self.log(format!("Bluetooth: LE connected to {} (handle {handle:#x})", address.text()));
                self.update_le_scan();
                self.secure(handle);
            }
            Event::DisconnectionComplete { status, handle, reason } => {
                if status != 0 {
                    return;
                }
                if let Some(index) = self.connections.iter().position(|c| c.handle == handle) {
                    let mut c = self.connections.remove(index);
                    if let Some(reports) = c.reports.as_mut() {
                        reports.release_all(&mut self.input);
                    }
                    if let Some(reports) = c.gatt.as_mut().and_then(|g| g.reports.as_mut()) {
                        reports.release_all(&mut self.input);
                    }
                    if matches!(self.prompt, Some((_, Asker::Le(h))) if h == handle) || matches!(self.prompt, Some((ref p, _)) if p.address() == c.address) {
                        self.prompt = None;
                    }
                    self.log(format!("Bluetooth: {} disconnected ({reason:#04x})", c.address.text()));
                    self.changed = true;
                }
                self.acl_queue.retain(|(h, _)| *h != handle);
                if let Some(index) = self.in_flight.iter().position(|(h, _)| *h == handle) {
                    // The adapter frees what was in flight.
                    let (_, n) = self.in_flight.remove(index);
                    self.acl_credits = self.acl_credits.saturating_add(n);
                }
                self.update_le_scan();
            }
            Event::CompletedPackets(done) => {
                for (handle, n) in done {
                    let le = self.connections.iter().find(|c| c.handle == handle).is_some_and(|c| c.le) && self.le_mtu > 0;
                    if le {
                        self.le_credits += n;
                    } else {
                        self.acl_credits += n;
                    }
                    if let Some((_, count)) = self.in_flight.iter_mut().find(|(h, _)| *h == handle) {
                        *count = count.saturating_sub(n);
                    }
                }
            }
            // Classic pairing (Secure Simple Pairing runs in the adapter).
            Event::LinkKeyRequest(address) => {
                let key = self.paired.iter().find_map(|p| match p.key {
                    Key::Classic { key, .. } if p.address == address => Some(key),
                    _ => None,
                });
                match key {
                    Some(key) => self.send(hci::link_key_reply(address, &key)),
                    None => self.send(hci::with_address(hci::LINK_KEY_NEGATIVE_REPLY, address)),
                }
            }
            Event::IoCapabilityRequest(address) => {
                if self.connections.iter().any(|c| c.address == address && c.pairing) {
                    self.send(hci::io_capability_reply(address));
                } else {
                    // Pairing nobody asked for: refused (pairing not allowed).
                    let mut p = address.0.to_vec();
                    p.push(0x18);
                    self.send(hci::command(hci::IO_CAPABILITY_NEGATIVE_REPLY, &p));
                }
            }
            Event::IoCapabilityResponse { address, capability, .. } => {
                if let Some(c) = self.connections.iter_mut().find(|c| c.address == address) {
                    c.their_io = Some(capability);
                }
            }
            Event::UserConfirmationRequest { address, passkey } => {
                let their_io = self.connections.iter().find(|c| c.address == address).and_then(|c| c.their_io);
                // Nothing to compare on a device without a display: the
                // user asked to pair it, which is the agreement.
                if matches!(their_io, Some(hci::NO_INPUT_NO_OUTPUT | hci::DISPLAY_ONLY | hci::KEYBOARD_ONLY)) {
                    self.send(hci::with_address(hci::USER_CONFIRMATION_REPLY, address));
                } else {
                    let name = self.title(address);
                    self.ask(Prompt::Confirm { address, name, passkey }, Asker::Classic(address));
                }
            }
            Event::UserPasskeyNotification { address, passkey } => {
                let name = self.title(address);
                self.ask(Prompt::Type { address, name, passkey }, Asker::Shown(address));
            }
            Event::UserPasskeyRequest(address) => {
                // We have no keyboard to type the device's number on.
                self.send(hci::with_address(hci::USER_PASSKEY_NEGATIVE_REPLY, address));
            }
            Event::PinCodeRequest(address) => {
                // An older device: a keyboard gets a PIN to type, others
                // the usual 0000.
                let keyboard = matches!(self.kind(address), DeviceKind::Keyboard | DeviceKind::Combo);
                if !self.connections.iter().any(|c| c.address == address && c.pairing) {
                    self.send(hci::with_address(hci::PIN_CODE_NEGATIVE_REPLY, address));
                } else if keyboard {
                    let pin = ((self.rng)() % 1_000_000) as u32;
                    let text = format!("{pin:06}");
                    self.send(hci::pin_code_reply(address, text.as_bytes()));
                    let name = self.title(address);
                    self.ask(Prompt::Type { address, name, passkey: pin }, Asker::Shown(address));
                } else {
                    self.send(hci::pin_code_reply(address, b"0000"));
                }
            }
            Event::LinkKeyNotification { address, key, key_type } => {
                let name = self.title(address);
                let kind = self.kind(address);
                self.paired.retain(|p| p.address != address);
                self.paired.push(Paired { address, name, kind, key: Key::Classic { key, key_type } });
                self.save();
                self.changed = true;
            }
            Event::SimplePairingComplete { status, address } => {
                if matches!(self.prompt, Some((ref p, _)) if p.address() == address) {
                    self.prompt = None;
                    self.changed = true;
                }
                if status != 0 {
                    let text = format!("Pairing with {} failed: {}", self.title(address), hci_why(status, true));
                    self.fail(address, text);
                }
            }
            Event::AuthenticationComplete { status, handle } => {
                if matches!(self.prompt, Some((Prompt::Type { .. }, _))) {
                    self.prompt = None;
                    self.changed = true;
                }
                if status == 0 {
                    self.send(hci::set_connection_encryption(handle, true));
                } else {
                    let address = self.connections.iter().find(|c| c.handle == handle).map(|c| c.address);
                    if let Some(address) = address {
                        let pairing = self.connections.iter().any(|c| c.handle == handle && c.pairing);
                        let text = if pairing { format!("Pairing with {} failed: {}", self.title(address), hci_why(status, true)) } else { format!("{} couldn't be connected: {}", self.title(address), hci_why(status, false)) };
                        self.fail(address, text);
                        // A key the device no longer has is forgotten.
                        if status == 0x06 {
                            self.paired.retain(|p| p.address != address);
                            self.save();
                        }
                    }
                    self.send(hci::disconnect(handle, 0x05));
                }
            }
            Event::EncryptionChange { status, handle, on } => self.encryption_changed(handle, status == 0 && on),
            Event::LeLongTermKeyRequest { handle, .. } => {
                // (Only a peripheral is asked; we are central.)
                self.send(hci::with_handle(hci::LE_LTK_NEGATIVE_REPLY, handle));
            }
            Event::LeLocalP256Key { status, key } => {
                if status == 0 {
                    self.local_key = Some(key);
                    for handle in core::mem::take(&mut self.key_wanted) {
                        self.smp_input(handle, |p, _| p.local_key(key));
                    }
                } else {
                    for handle in core::mem::take(&mut self.key_wanted) {
                        self.smp_input(handle, |p, _| p.dhkey(None));
                    }
                }
            }
            Event::LeDhKey { status, key } => {
                if let Some(handle) = self.dhkey_for.take() {
                    self.smp_input(handle, |p, _| p.dhkey((status == 0).then_some(key)));
                }
            }
            _ => {}
        }
    }

    fn add_found(&mut self, found: Found) {
        self.changed = true;
        match self.found.iter_mut().find(|f| f.address == found.address) {
            Some(f) => {
                if !found.name.is_empty() {
                    f.name = found.name;
                }
                if found.kind != DeviceKind::Other {
                    f.kind = found.kind;
                }
                f.rssi = found.rssi.or(f.rssi);
                if !found.le {
                    f.page_scan_mode = found.page_scan_mode;
                    f.clock_offset = found.clock_offset;
                }
            }
            None => self.found.push(found),
        }
    }

    fn advertisement(&mut self, report: hci::Advertisement) {
        // A paired device coming back: connect to it.
        let paired = self.paired.iter().find(|p| match &p.key {
            Key::Le { bond, .. } => p.address == report.address || bond.irk.is_some_and(|irk| smp::resolves(&irk, report.address)),
            _ => false,
        });
        if let Some(p) = paired {
            let connected = self.connections.iter().any(|c| c.address == report.address || c.address == p.address);
            if report.kind <= 1 && !connected && self.le_connecting.is_none() && self.scan_until.is_none() {
                self.log(format!("Bluetooth: {} is back", p.address.text()));
                self.le_connecting = Some((report.address, self.now_us, false));
                self.update_le_scan();
                self.send(hci::le_create_connection(report.address_type, report.address));
            }
            return;
        }
        if self.scan_until.is_none() {
            return;
        }
        let kind = match hci::appearance(&report.data) {
            Some(appearance) => kind_of_appearance(appearance),
            None if hci::advertises_hid(&report.data) => DeviceKind::Combo,
            None => DeviceKind::Other,
        };
        // Not connectable, and nothing more to say: not listed.
        if report.kind == 3 {
            return;
        }
        let name = hci::name(&report.data).unwrap_or_default();
        self.add_found(Found { address: report.address, le: true, address_type: report.address_type, name, kind, rssi: Some(report.rssi), ..Found::default() });
    }

    /// A new connection: encrypt it with the key kept, or pair.
    fn secure(&mut self, handle: u16) {
        let Some(c) = self.connections.iter().find(|c| c.handle == handle) else { return };
        let (address, le, pairing, encrypted) = (c.address, c.le, c.pairing, c.encrypted);
        let bond = self.paired.iter().find_map(|p| match &p.key {
            Key::Le { bond, .. } if p.address == address || bond.irk.is_some_and(|irk| smp::resolves(&irk, address)) => Some(bond.clone()),
            _ => None,
        });
        if !le {
            if encrypted {
                return self.encryption_changed(handle, true);
            }
            // The adapter asks for the key, or pairs.
            if pairing || self.paired.iter().any(|p| p.address == address) {
                self.send(hci::with_handle(hci::AUTHENTICATION_REQUESTED, handle));
            }
            return;
        }
        match bond {
            Some(bond) if !pairing => self.send(hci::le_enable_encryption(handle, bond.rand, bond.ediv, &bond.ltk)),
            _ if pairing => {
                let address_type = self.connections.iter().find(|c| c.handle == handle).map_or(0, |c| c.address_type);
                let (pairing, action) = Pairing::start((0, self.address), (address_type, address));
                if let Some(c) = self.connection(handle) {
                    c.smp = Some(pairing);
                }
                self.smp_actions(handle, alloc::vec![action]);
            }
            _ => self.send(hci::disconnect(handle, 0x05)),
        }
    }

    fn encryption_changed(&mut self, handle: u16, on: bool) {
        let Some(c) = self.connection(handle) else { return };
        c.encrypted = on;
        if c.le {
            if c.smp.as_ref().is_some_and(|p| !p.finished()) {
                return self.smp_input(handle, |p, _| p.encrypted(on));
            }
            if on {
                let address = c.address;
                self.used(address);
                return self.start_gatt(handle);
            }
            let address = c.address;
            let text = format!("{} could not be secured: remove it and pair it again.", self.title(address));
            self.fail(address, text);
            return self.send(hci::disconnect(handle, 0x05));
        }
        if !on {
            return;
        }
        let address = c.address;
        self.used(address);
        let Some(c) = self.connection(handle) else { return };
        // The device's own requests for its channels may go on now; we
        // ask for its report descriptor.
        let out = c.signaling.accept_pending();
        for frame in out.frames {
            self.send_l2cap(handle, frame);
        }
        let Some(c) = self.connection(handle) else { return };
        if c.step == ClassicStep::Securing {
            c.step = ClassicStep::Sdp;
            let (_, request) = c.signaling.connect(l2cap::PSM_SDP);
            self.send_l2cap(handle, request);
        }
        self.changed = true;
    }

    // ── SMP ──

    fn smp_input(&mut self, handle: u16, f: impl FnOnce(&mut Pairing, &mut dyn FnMut() -> u64) -> Vec<Action>) {
        let Some(c) = self.connections.iter_mut().find(|c| c.handle == handle) else { return };
        let Some(pairing) = c.smp.as_mut() else { return };
        let actions = f(pairing, &mut *self.rng);
        self.smp_actions(handle, actions);
    }

    fn smp_actions(&mut self, handle: u16, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Send(pdu) => self.send_frame(handle, l2cap::SMP, &pdu),
                Action::LocalKey => match self.local_key {
                    Some(key) => self.smp_input(handle, |p, _| p.local_key(key)),
                    None => {
                        if self.key_wanted.is_empty() {
                            self.send(hci::command(hci::LE_READ_LOCAL_P256_KEY, &[]));
                        }
                        self.key_wanted.push(handle);
                    }
                },
                Action::DhKey(key) => {
                    self.dhkey_for = Some(handle);
                    self.send(hci::le_generate_dhkey(&key));
                }
                Action::Confirm(passkey) => {
                    let address = self.connections.iter().find(|c| c.handle == handle).map(|c| c.address).unwrap_or_default();
                    let name = self.title(address);
                    self.ask(Prompt::Confirm { address, name, passkey }, Asker::Le(handle));
                }
                Action::Show(passkey) => {
                    let address = self.connections.iter().find(|c| c.handle == handle).map(|c| c.address).unwrap_or_default();
                    let name = self.title(address);
                    self.ask(Prompt::Type { address, name, passkey }, Asker::Shown(address));
                }
                Action::Encrypt { ltk, rand, ediv } => self.send(hci::le_enable_encryption(handle, rand, ediv, &ltk)),
                Action::Done(bond) => {
                    let Some(c) = self.connections.iter().find(|c| c.handle == handle) else { continue };
                    let (address, address_type) = (c.address, c.address_type);
                    if matches!(self.prompt, Some((ref p, _)) if p.address() == address) {
                        self.prompt = None;
                    }
                    let name = self.title(address);
                    let kind = self.kind(address);
                    // Kept under its identity, if it gave one.
                    let (address_type, kept) = bond.identity.map_or((address_type, address), |(t, a)| (t, a));
                    self.paired.retain(|p| p.address != kept && p.address != address);
                    self.paired.push(Paired { address: kept, name, kind, key: Key::Le { address_type, bond } });
                    self.used(kept);
                    self.save();
                    self.tell(format!("Paired with {}.", self.title(kept)));
                    self.start_gatt(handle);
                }
                Action::Failed(reason) => {
                    let address = self.connections.iter().find(|c| c.handle == handle).map(|c| c.address).unwrap_or_default();
                    if matches!(self.prompt, Some((ref p, _)) if p.address() == address) {
                        self.prompt = None;
                    }
                    let text = format!("Pairing with {} failed: {}", self.title(address), smp_why(reason));
                    self.fail(address, text);
                    self.send(hci::disconnect(handle, 0x05));
                }
            }
        }
    }

    // ── L2CAP ──

    /// An ACL packet from the adapter.
    pub fn acl(&mut self, packet: &[u8]) {
        let Some((handle, first, data)) = l2cap::parse_acl(packet) else { return };
        let Some(c) = self.connection(handle) else { return };
        let Some((cid, payload)) = c.recombine.push(first, data) else { return };
        self.frame(handle, cid, &payload);
    }

    fn frame(&mut self, handle: u16, cid: u16, payload: &[u8]) {
        let Some(c) = self.connection(handle) else { return };
        let le = c.le;
        match cid {
            l2cap::SIGNALING | l2cap::LE_SIGNALING => {
                let encrypted = c.encrypted;
                let accept = move |psm: u16| match psm {
                    l2cap::PSM_SDP => Accept::Yes,
                    l2cap::PSM_HID_CONTROL | l2cap::PSM_HID_INTERRUPT if encrypted => Accept::Yes,
                    l2cap::PSM_HID_CONTROL | l2cap::PSM_HID_INTERRUPT => Accept::Pending,
                    _ => Accept::No,
                };
                let out = c.signaling.receive(payload, &accept);
                for frame in out.frames {
                    self.send_l2cap(handle, frame);
                }
                for event in out.events {
                    self.channel_event(handle, event);
                }
            }
            l2cap::SMP if le => {
                if payload.first() == Some(&smp::SECURITY_REQUEST) {
                    // The device wants a secure link: it gets one.
                    if !c.encrypted && c.smp.is_none() {
                        self.secure(handle);
                    }
                    return;
                }
                self.smp_input(handle, |p, rng| p.receive(payload, rng));
            }
            l2cap::ATT if le => {
                let now = self.now_us;
                let Some(c) = self.connection(handle) else { return };
                let mut input = Vec::new();
                let answer = match c.gatt.as_mut() {
                    Some(gatt) => gatt.receive(payload, now, &mut input),
                    // (Before discovery starts: the device's own requests.)
                    None => gatt::Client::new().receive(payload, now, &mut input),
                };
                self.input.append(&mut input);
                if let Some(answer) = answer {
                    self.send_frame(handle, l2cap::ATT, &answer);
                }
                self.gatt_next(handle);
            }
            cid => {
                let Some(channel) = c.signaling.channel(cid).copied() else { return };
                match channel.psm {
                    l2cap::PSM_SDP => self.sdp_frame(handle, channel, payload),
                    l2cap::PSM_HID_CONTROL | l2cap::PSM_HID_INTERRUPT => self.hid_frame(handle, payload),
                    _ => {}
                }
            }
        }
    }

    fn channel_event(&mut self, handle: u16, event: ChannelEvent) {
        match event {
            ChannelEvent::Opened { local, psm } => {
                let Some(c) = self.connection(handle) else { return };
                match psm {
                    l2cap::PSM_SDP if c.step == ClassicStep::Sdp && c.sdp.is_none() => {
                        c.sdp = Some((local, Vec::new()));
                        c.sdp_transaction += 1;
                        let request = sdp::search_attribute_request(c.sdp_transaction, sdp::HID_SERVICE, sdp::HID_DESCRIPTOR_LIST, &[]);
                        let remote = c.signaling.channel(local).map_or(0, |ch| ch.remote);
                        self.send_frame(handle, remote, &request);
                    }
                    l2cap::PSM_HID_CONTROL => {
                        // Ours: the interrupt channel next.
                        if c.step == ClassicStep::Channels && c.signaling.channels.iter().all(|ch| ch.psm != l2cap::PSM_HID_INTERRUPT) {
                            let (_, request) = c.signaling.connect(l2cap::PSM_HID_INTERRUPT);
                            self.send_l2cap(handle, request);
                        }
                        self.hid_ready(handle);
                    }
                    l2cap::PSM_HID_INTERRUPT => self.hid_ready(handle),
                    _ => {}
                }
            }
            ChannelEvent::Closed { psm, .. } => {
                if psm == l2cap::PSM_HID_INTERRUPT || psm == l2cap::PSM_HID_CONTROL {
                    if let Some(c) = self.connection(handle) {
                        if c.step == ClassicStep::Ready && c.signaling.channels.iter().all(|ch| ch.psm != l2cap::PSM_HID_CONTROL && ch.psm != l2cap::PSM_HID_INTERRUPT) {
                            // Both gone: so is the device (it disconnects).
                            self.send(hci::disconnect(handle, 0x13));
                        }
                    }
                }
            }
            ChannelEvent::Refused { psm, result } => {
                let address = self.connections.iter().find(|c| c.handle == handle).map(|c| c.address).unwrap_or_default();
                if psm == l2cap::PSM_SDP {
                    self.sdp_done(handle, None);
                } else {
                    let text = format!("{} refused its input channel ({result}): turn it off and on, then connect it again.", self.title(address));
                    self.fail(address, text);
                }
            }
            ChannelEvent::ParameterUpdate { min, max, latency, timeout } => {
                let mut p = handle.to_le_bytes().to_vec();
                for v in [min, max, latency, timeout, 0, 0] {
                    p.extend_from_slice(&v.to_le_bytes());
                }
                self.send(hci::command(hci::opcode(8, 0x13), &p));
            }
        }
    }

    fn sdp_frame(&mut self, handle: u16, channel: l2cap::Channel, payload: &[u8]) {
        let Some(c) = self.connection(handle) else { return };
        let ours = c.sdp.as_ref().is_some_and(|(cid, _)| *cid == channel.local);
        if !ours {
            // A request of the device's.
            if let Some(answer) = sdp::answer(payload) {
                self.send_frame(handle, channel.remote, &answer);
            }
            return;
        }
        match sdp::parse_response(payload) {
            Some(sdp::Response::Part { bytes, continuation, .. }) => {
                let Some((_, so_far)) = c.sdp.as_mut() else { return };
                so_far.extend_from_slice(&bytes);
                if continuation.is_empty() || so_far.len() > 8192 {
                    let all = so_far.clone();
                    self.sdp_done(handle, sdp::hid_descriptor(&all));
                } else {
                    c.sdp_transaction += 1;
                    let request = sdp::search_attribute_request(c.sdp_transaction, sdp::HID_SERVICE, sdp::HID_DESCRIPTOR_LIST, &continuation);
                    self.send_frame(handle, channel.remote, &request);
                }
            }
            _ => self.sdp_done(handle, None),
        }
    }

    /// SDP is done (with the report descriptor, if it gave one): close
    /// its channel, and open the HID channels unless the device did.
    fn sdp_done(&mut self, handle: u16, descriptor: Option<Vec<u8>>) {
        let Some(c) = self.connection(handle) else { return };
        let reports = descriptor.as_deref().and_then(Reports::from_descriptor).unwrap_or_else(Reports::boot);
        c.reports = Some(reports);
        let sdp = c.sdp.take();
        let mut frames = Vec::new();
        if let Some((cid, _)) = sdp {
            frames.extend(c.signaling.disconnect(cid));
        }
        c.step = ClassicStep::Channels;
        if c.signaling.channels.iter().all(|ch| ch.psm != l2cap::PSM_HID_CONTROL) {
            let (_, request) = c.signaling.connect(l2cap::PSM_HID_CONTROL);
            frames.push(request);
        }
        for frame in frames {
            self.send_l2cap(handle, frame);
        }
        self.hid_ready(handle);
    }

    /// Both HID channels open and the reports known: input comes.
    fn hid_ready(&mut self, handle: u16) {
        let Some(c) = self.connection(handle) else { return };
        let (Some(control), Some(_)) = (c.signaling.open(l2cap::PSM_HID_CONTROL).copied(), c.signaling.open(l2cap::PSM_HID_INTERRUPT)) else { return };
        let Some(reports) = c.reports.as_ref() else { return };
        if c.step == ClassicStep::Ready {
            return;
        }
        c.step = ClassicStep::Ready;
        let boot = reports.is_boot();
        let address = c.address;
        self.send_frame(handle, control.remote, &hidp::set_protocol(boot));
        if let Some(p) = self.paired.iter().find(|p| p.address == address) {
            let text = format!("{} is connected.", p.name);
            self.tell(text);
        }
        self.changed = true;
    }

    fn hid_frame(&mut self, handle: u16, payload: &[u8]) {
        let now = self.now_us;
        let Some(c) = self.connections.iter_mut().find(|c| c.handle == handle) else { return };
        match hidp::parse(payload) {
            hidp::Message::Input(report) => {
                if let Some(reports) = c.reports.as_mut() {
                    reports.input(report, now, &mut self.input);
                }
            }
            hidp::Message::Unplug => {
                let address = c.address;
                self.paired.retain(|p| p.address != address);
                self.save();
                self.send(hci::disconnect(handle, 0x13));
            }
            _ => {}
        }
    }

    // ── GATT ──

    fn start_gatt(&mut self, handle: u16) {
        let Some(c) = self.connection(handle) else { return };
        if c.gatt.is_none() {
            c.gatt = Some(gatt::Client::new());
        }
        self.gatt_next(handle);
        self.changed = true;
    }

    fn gatt_next(&mut self, handle: u16) {
        let Some(c) = self.connection(handle) else { return };
        let Some(gatt) = c.gatt.as_mut() else { return };
        let request = gatt.next();
        let failed = gatt.phase == Phase::Failed;
        let address = c.address;
        if let Some(request) = request {
            self.send_frame(handle, l2cap::ATT, &request);
        }
        if failed {
            if let Some(c) = self.connection(handle) {
                c.gatt = None;
            }
            let text = format!("{} offers no keyboard or mouse OTW can use.", self.title(address));
            self.fail(address, text);
        }
    }

    // ── Time ──

    /// Called every millisecond or so: timed work (key repeat, scans
    /// ending, connections given up on, lights).
    pub fn tick(&mut self, now_us: u64) {
        self.now_us = now_us;
        // An adapter that never answers a command is not waited on
        // forever.
        if let Some(opcode) = self.waiting {
            if now_us.saturating_sub(self.sent_us) > 3_000_000 {
                self.log(format!("Bluetooth: command {opcode:#06x} got no answer"));
                self.waiting = None;
            }
        }
        if let Setup::IntelBooting { since_us } = self.setup {
            if now_us.saturating_sub(since_us) > 2_000_000 {
                self.tell("The adapter did not start its firmware.".into());
                self.setup = Setup::Reset;
                self.firmware_done = true;
                self.send(hci::command(hci::RESET, &[]));
            }
        }
        if self.scan_until.is_some_and(|until| now_us >= until) {
            self.scan_until = None;
            self.update_le_scan();
            self.scan_done();
        }
        if let Some((address, since, false)) = self.le_connecting {
            if now_us.saturating_sub(since) > CONNECT_US {
                // (Its connection completes with an error.)
                self.le_connecting = Some((address, since, true));
                self.send(hci::command(hci::LE_CREATE_CONNECTION_CANCEL, &[]));
            }
        }
        let lights = crate::usb::hid::lights();
        let mut frames = Vec::new();
        for c in self.connections.iter_mut() {
            let Some(reports) = c.reports.as_mut() else { continue };
            reports.tick(now_us, &mut self.input);
            if c.step == ClassicStep::Ready && c.lights != Some(lights) {
                if let (Some(id), Some(channel)) = (reports.keyboard_id(), c.signaling.open(l2cap::PSM_HID_INTERRUPT)) {
                    c.lights = Some(lights);
                    frames.push((c.handle, channel.remote, hidp::output_report(if reports.is_boot() { 1 } else { id }, &[lights])));
                }
            }
        }
        for c in self.connections.iter_mut() {
            if let Some(reports) = c.gatt.as_mut().and_then(|g| g.reports.as_mut()) {
                reports.tick(now_us, &mut self.input);
            }
        }
        for (handle, cid, frame) in frames {
            self.send_frame(handle, cid, &frame);
        }
    }

    /// The adapter went away: what its devices held goes up.
    pub fn removed(&mut self) {
        for c in self.connections.iter_mut() {
            if let Some(reports) = c.reports.as_mut() {
                reports.release_all(&mut self.input);
            }
            if let Some(reports) = c.gatt.as_mut().and_then(|g| g.reports.as_mut()) {
                reports.release_all(&mut self.input);
            }
        }
        self.connections.clear();
    }

    // ── What the user sees ──

    fn ask(&mut self, prompt: Prompt, asker: Asker) {
        self.prompt = Some((prompt, asker));
        self.changed = true;
    }

    fn title(&self, address: Address) -> String {
        let name = self
            .paired
            .iter()
            .find(|p| p.address == address)
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| self.found.iter().find(|f| f.address == address).map(|f| f.name.clone()).filter(|n| !n.is_empty()));
        name.unwrap_or_else(|| address.text())
    }

    fn kind(&self, address: Address) -> DeviceKind {
        self.paired
            .iter()
            .find(|p| p.address == address)
            .map(|p| p.kind)
            .filter(|k| *k != DeviceKind::Other)
            .or_else(|| self.found.iter().find(|f| f.address == address).map(|f| f.kind))
            .unwrap_or_default()
    }

    fn save(&mut self) {
        let mut text = keys::write(&self.paired);
        if !self.powered {
            text.push_str("radio\toff\n");
        }
        self.out.push(Output::Save(text));
    }

    pub fn status(&self) -> Status {
        // Connected: secured (classic: its channels up).
        let up = |c: &Connection| c.encrypted && (c.le || c.step == ClassicStep::Ready);
        let mut devices: Vec<DeviceStatus> = self
            .paired
            .iter()
            .map(|p| DeviceStatus {
                address: p.address,
                le: p.le(),
                name: p.name.clone(),
                kind: p.kind,
                paired: true,
                connected: self.connections.iter().any(|c| up(c) && bond_matches(p, c.address)),
                connecting: !self.connections.iter().any(|c| up(c) && bond_matches(p, c.address)) && self.connecting_to(|a| bond_matches(p, a)),
                rssi: None,
                battery: None,
            })
            .collect();
        for f in self.found.iter().filter(|f| !self.paired.iter().any(|p| p.address == f.address)) {
            devices.push(DeviceStatus {
                address: f.address,
                le: f.le,
                name: f.name.clone(),
                kind: f.kind,
                paired: false,
                connected: self.connections.iter().any(|c| up(c) && c.address == f.address),
                connecting: !self.connections.iter().any(|c| up(c) && c.address == f.address) && self.connecting_to(|a| a == f.address),
                rssi: f.rssi,
                battery: None,
            });
        }
        Status {
            present: true,
            adapter: format!("{} {:04x}:{:04x}", vendor_name(self.vendor.0), self.vendor.0, self.vendor.1),
            address: self.address,
            powered: self.powered && self.setup == Setup::Ready,
            scanning: self.scan_until.is_some() || self.inquiring,
            devices,
            prompt: self.prompt.as_ref().map(|(p, _)| p.clone()),
            message: self.message.clone(),
            failed: self.failed,
        }
    }

    /// Whether a device (`is` its address) is being connected: asked
    /// for, or connected but not secured and set up yet.
    fn connecting_to(&self, is: impl Fn(Address) -> bool) -> bool {
        let up = |c: &Connection| c.encrypted && (c.le || c.step == ClassicStep::Ready);
        self.pending_pair.is_some_and(&is)
            || self.pending_connect.is_some_and(&is)
            || self.le_connecting.is_some_and(|(a, _, _)| is(a) && (self.pending_pair == Some(a) || self.pending_connect == Some(a)))
            || self.connections.iter().any(|c| is(c.address) && !up(c))
    }
}

/// Why a connection or pairing failed, from its HCI error, in words a
/// user can act on.
fn hci_why(status: u8, pairing: bool) -> String {
    let text = match status {
        // Page timeout, connection timeout, LMP/LL response timeout,
        // failed to be established, cancelled after our own timeout.
        0x04 | 0x08 | 0x22 | 0x3E | 0x02 if pairing => "it didn't answer. Make sure it is turned on, nearby and in pairing mode.",
        0x04 | 0x08 | 0x22 | 0x3E | 0x02 => "it didn't answer. Make sure it is turned on and nearby.",
        0x05 => "it refused. The numbers may not have matched, or the PIN was typed wrong.",
        0x06 => "it no longer knows this computer. Remove it and pair it again.",
        0x0D..=0x0F | 0x18 => "it refused. Put it in pairing mode and try again.",
        0x13 => "it cancelled.",
        0x16 => "this computer cancelled.",
        _ => return format!("something went wrong (error {status:#04x}). Turn it off and on, and try again."),
    };
    text.into()
}

/// Why an LE pairing failed, from its SMP reason.
fn smp_why(reason: u8) -> String {
    let text = match reason {
        0x01 => "the PIN wasn't typed on it, or was typed wrong.",
        0x03 => "it asks for a kind of pairing OTW doesn't offer yet.",
        0x04 | 0x0C => "the numbers didn't match.",
        0x05 => "it can't pair with this computer.",
        0x08 => "it stopped the pairing. Put it in pairing mode and try again.",
        0x09 => "it refused too many attempts. Wait a minute, then try again.",
        _ => return format!("something went wrong (reason {reason:#04x}). Turn it off and on, and try again."),
    };
    text.into()
}

/// The identity address an LE device was kept under, if it differs.
fn identity(p: &Paired) -> Option<Address> {
    match &p.key {
        Key::Le { bond, .. } => bond.identity.map(|(_, a)| a),
        _ => None,
    }
}

fn bond_matches(p: &Paired, address: Address) -> bool {
    match &p.key {
        Key::Le { bond, .. } => p.address == address || bond.identity.is_some_and(|(_, a)| a == address) || bond.irk.is_some_and(|irk| smp::resolves(&irk, address)),
        Key::Classic { .. } => p.address == address,
    }
}

fn vendor_name(vendor: u16) -> &'static str {
    match vendor {
        0x8087 => "Intel",
        0x0BDA => "Realtek",
        0x0A12 => "Cambridge Silicon Radio",
        0x0A5C => "Broadcom",
        0x0CF3 | 0x0489 => "Qualcomm Atheros",
        0x13D3 => "IMC Networks",
        0x2357 => "TP-Link",
        _ => "Bluetooth adapter",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::class::InputEvent::Scan;
    use alloc::vec;

    const ADAPTER: [u8; 6] = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60];
    const KEYBOARD: Address = Address([0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6]);

    fn event(code: u8, parameters: &[u8]) -> Vec<u8> {
        let mut e = vec![code, parameters.len() as u8];
        e.extend_from_slice(parameters);
        e
    }

    fn complete(opcode: u16, data: &[u8]) -> Vec<u8> {
        let mut p = vec![1];
        p.extend_from_slice(&opcode.to_le_bytes());
        p.extend_from_slice(data);
        event(0x0E, &p)
    }

    fn status(opcode: u16) -> Vec<u8> {
        let o = opcode.to_le_bytes();
        event(0x0F, &[0, 1, o[0], o[1]])
    }

    /// What a Broadcom-like adapter answers each command with.
    fn answer(host: &mut Host, opcode: u16) {
        let reply = match opcode {
            hci::READ_LOCAL_VERSION => complete(opcode, &[0, 9, 0, 0, 9, 0x0F, 0, 0, 0]),
            hci::READ_BD_ADDR => complete(opcode, &[&[0][..], &ADAPTER].concat()),
            hci::READ_BUFFER_SIZE => complete(opcode, &[0, 0xFD, 0x03, 0x40, 8, 0, 0, 0]),
            hci::LE_READ_BUFFER_SIZE => complete(opcode, &[0, 0xFB, 0, 8]),
            hci::INQUIRY
            | hci::CREATE_CONNECTION
            | hci::DISCONNECT
            | hci::ACCEPT_CONNECTION
            | hci::REJECT_CONNECTION
            | hci::AUTHENTICATION_REQUESTED
            | hci::SET_CONNECTION_ENCRYPTION
            | hci::REMOTE_NAME_REQUEST
            | hci::LE_CREATE_CONNECTION
            | hci::LE_ENABLE_ENCRYPTION
            | hci::LE_READ_LOCAL_P256_KEY
            | hci::LE_GENERATE_DHKEY => status(opcode),
            _ => complete(opcode, &[0]),
        };
        host.event(&reply);
    }

    /// Run the host until it has nothing more to send, answering its
    /// commands; everything it put out.
    fn settle(host: &mut Host) -> Vec<Output> {
        let mut all = vec![];
        loop {
            let out = host.take_output();
            if out.is_empty() {
                return all;
            }
            for o in &out {
                match o {
                    Output::Command(c) => answer(host, u16::from_le_bytes([c[0], c[1]])),
                    // The adapter sent it: its buffer is free again.
                    Output::Acl(p) => {
                        let h = [p[0], p[1] & 0x0F];
                        host.event(&event(0x13, &[1, h[0], h[1], 1, 0]));
                    }
                    _ => {}
                }
            }
            all.extend(out);
        }
    }

    fn commands(out: &[Output]) -> Vec<u16> {
        out.iter().filter_map(|o| if let Output::Command(c) = o { Some(u16::from_le_bytes([c[0], c[1]])) } else { None }).collect()
    }

    fn command(out: &[Output], opcode: u16) -> Option<Vec<u8>> {
        out.iter().find_map(|o| match o {
            Output::Command(c) if u16::from_le_bytes([c[0], c[1]]) == opcode => Some(c[3..].to_vec()),
            _ => None,
        })
    }

    /// The L2CAP frames sent: (handle, channel, payload).
    fn frames(out: &[Output]) -> Vec<(u16, u16, Vec<u8>)> {
        let mut recombine = Recombine::default();
        out.iter()
            .filter_map(|o| if let Output::Acl(p) = o { Some(p) } else { None })
            .filter_map(|p| {
                let (handle, first, data) = l2cap::parse_acl(p).unwrap();
                recombine.push(first, data).map(|(cid, payload)| (handle, cid, payload))
            })
            .collect()
    }

    fn saved(out: &[Output]) -> Option<String> {
        out.iter().rev().find_map(|o| if let Output::Save(t) = o { Some(t.clone()) } else { None })
    }

    fn counter() -> Box<dyn FnMut() -> u64 + Send> {
        let mut n = 0u64;
        Box::new(move || {
            n += 1;
            n * 7919
        })
    }

    fn ready(store: Option<&str>) -> (Host, Vec<Output>) {
        let mut host = Host::new((0x0A5C, 0x21E8), store, counter());
        let out = settle(&mut host);
        assert!(host.ready());
        (host, out)
    }

    fn acl(host: &mut Host, handle: u16, cid: u16, payload: &[u8]) {
        host.acl(&l2cap::acl(handle, true, false, &l2cap::frame(cid, payload)));
    }

    fn signal(host: &mut Host, handle: u16, code: u8, id: u8, data: &[u8]) {
        let mut p = vec![code, id];
        p.extend_from_slice(&(data.len() as u16).to_le_bytes());
        p.extend_from_slice(data);
        acl(host, handle, l2cap::SIGNALING, &p);
    }

    #[test]
    fn the_adapter_is_reset_and_set_up() {
        let (host, out) = ready(None);
        let sent = commands(&out);
        assert_eq!(sent[..3], [hci::RESET, hci::READ_LOCAL_VERSION, hci::READ_BD_ADDR]);
        assert!(sent.contains(&hci::WRITE_SIMPLE_PAIRING_MODE));
        assert!(sent.contains(&hci::LE_SET_EVENT_MASK));
        // Ready, the radio on: paired devices may connect (page scan).
        assert_eq!(command(&out, hci::WRITE_SCAN_ENABLE), Some(vec![0x02]));
        let s = host.status();
        assert!(s.present && s.powered);
        assert_eq!(s.address, Address(ADAPTER));
        assert_eq!(s.adapter, "Broadcom 0a5c:21e8");
    }

    #[test]
    fn one_command_at_a_time() {
        let mut host = Host::new((0, 0), None, counter());
        assert_eq!(commands(&host.take_output()), [hci::RESET]);
        // Nothing more until the reset completes.
        assert!(host.take_output().is_empty());
        host.event(&complete(hci::RESET, &[0]));
        assert_eq!(commands(&host.take_output()), [hci::READ_LOCAL_VERSION]);
    }

    #[test]
    fn a_realtek_adapter_asks_for_its_patch_and_works_without_it() {
        let mut host = Host::new((0x0BDA, 0x8771), None, counter());
        host.take_output();
        host.event(&complete(hci::RESET, &[0]));
        host.take_output();
        // Realtek (93), LMP subversion 0x8761, HCI revision 0xB.
        host.event(&complete(hci::READ_LOCAL_VERSION, &[0, 9, 0x0B, 0, 9, 93, 0, 0x61, 0x87]));
        assert_eq!(commands(&host.take_output()), [firmware::RTL_READ_ROM_VERSION]);
        host.event(&complete(firmware::RTL_READ_ROM_VERSION, &[0, 1]));
        let out = host.take_output();
        assert!(out.contains(&Output::Firmware("rtl_bt/rtl8761bu_fw.bin".into())));
        host.firmware(None);
        settle(&mut host);
        assert!(host.ready());
        assert!(host.status().message.unwrap().contains("firmware"));
    }

    /// A keyboard's report descriptor (report 1, boot layout) as SDP
    /// answers with it.
    fn sdp_answer() -> Vec<u8> {
        let descriptor: &[u8] = &[
            0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08,
            0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
        ];
        let mut d = vec![0x35, (descriptor.len() + 6) as u8, 0x35, (descriptor.len() + 4) as u8, 0x08, 0x22, 0x25, descriptor.len() as u8];
        d.extend_from_slice(descriptor);
        let mut service = vec![0x09, 0x02, 0x06];
        service.extend(d);
        let mut lists = vec![0x35, (service.len() + 2) as u8, 0x35, service.len() as u8];
        lists.extend(service);
        let mut pdu = vec![0x07, 0, 1];
        pdu.extend_from_slice(&((lists.len() + 3) as u16).to_be_bytes());
        pdu.extend_from_slice(&(lists.len() as u16).to_be_bytes());
        pdu.extend(lists);
        pdu.push(0);
        pdu
    }

    #[test]
    fn a_classic_keyboard_is_found_paired_and_types() {
        let (mut host, _) = ready(None);
        host.request(Request::Scan(true));
        let out = settle(&mut host);
        assert!(commands(&out).contains(&hci::INQUIRY));
        assert!(host.status().scanning);
        // A keyboard answers, with its name.
        let mut p = vec![1];
        p.extend_from_slice(&KEYBOARD.0);
        p.extend_from_slice(&[1, 0, 0x40, 0x05, 0x00, 0x34, 0x12, 0xC8]);
        p.extend_from_slice(&[5, 0x09, b'K', b'e', b'y', b's', 0]);
        host.event(&event(0x2F, &p));
        let device = host.status().devices[0].clone();
        assert_eq!((device.name.as_str(), device.kind, device.paired), ("Keys", DeviceKind::Keyboard, false));

        // Pair: connect, authenticate.
        host.request(Request::Pair { address: KEYBOARD, le: false });
        let out = settle(&mut host);
        assert!(commands(&out).contains(&hci::INQUIRY_CANCEL));
        assert_eq!(command(&out, hci::CREATE_CONNECTION).unwrap()[..6], KEYBOARD.0);
        let a = KEYBOARD.0;
        host.event(&event(0x03, &[&[0, 0x0B, 0][..], &a, &[1, 0]].concat()));
        assert_eq!(command(&settle(&mut host), hci::AUTHENTICATION_REQUESTED), Some(vec![0x0B, 0]));
        // No key yet; the keyboard can only type: it gets a passkey to type.
        host.event(&event(0x17, &a));
        assert_eq!(commands(&settle(&mut host)), [hci::LINK_KEY_NEGATIVE_REPLY]);
        host.event(&event(0x31, &a));
        assert_eq!(command(&settle(&mut host), hci::IO_CAPABILITY_REPLY).unwrap()[6..], [hci::DISPLAY_YES_NO, 0, 0x05]);
        host.event(&event(0x32, &[&a[..], &[hci::KEYBOARD_ONLY, 0, 0x04]].concat()));
        host.event(&event(0x3B, &[&a[..], &123456u32.to_le_bytes()].concat()));
        assert_eq!(host.status().prompt, Some(Prompt::Type { address: KEYBOARD, name: "Keys".into(), passkey: 123456 }));
        // Typed: its key is kept, the link encrypted.
        host.event(&event(0x36, &[&[0][..], &a].concat()));
        host.event(&event(0x18, &[&a[..], &[0x5C; 16], &[5]].concat()));
        let out = settle(&mut host);
        let store = saved(&out).unwrap();
        assert!(store.contains("classic\tA6:A5:A4:A3:A2:A1\t5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c\t5\t0\tKeys"), "{store}");
        host.event(&event(0x06, &[0, 0x0B, 0]));
        assert_eq!(command(&settle(&mut host), hci::SET_CONNECTION_ENCRYPTION), Some(vec![0x0B, 0, 1]));
        assert_eq!(host.status().prompt, None);
        host.event(&event(0x08, &[0, 0x0B, 0, 1]));

        // SDP for its report descriptor.
        let out = settle(&mut host);
        let f = frames(&out);
        assert_eq!(f[0].2[..2], [0x02, 1]);
        assert_eq!(f[0].2[4..6], l2cap::PSM_SDP.to_le_bytes());
        signal(&mut host, 0x0B, 0x03, 1, &[0x50, 0, 0x40, 0, 0, 0, 0, 0]);
        signal(&mut host, 0x0B, 0x04, 9, &[0x40, 0, 0, 0]);
        signal(&mut host, 0x0B, 0x05, 2, &[0x40, 0, 0, 0, 0, 0]);
        let out = settle(&mut host);
        let request = frames(&out).into_iter().find(|(_, cid, _)| *cid == 0x50).unwrap().2;
        assert_eq!(request[0], 0x06);
        acl(&mut host, 0x0B, 0x40, &sdp_answer());
        // SDP closes; the control channel opens, then the interrupt one.
        let out = settle(&mut host);
        let f = frames(&out);
        assert!(f.iter().any(|(_, _, p)| p[0] == 0x06));
        let control = f.iter().find(|(_, _, p)| p[0] == 0x02).unwrap();
        assert_eq!(control.2[4..8], [0x11, 0, 0x41, 0]);
        let id = control.2[1];
        signal(&mut host, 0x0B, 0x03, id, &[0x51, 0, 0x41, 0, 0, 0, 0, 0]);
        signal(&mut host, 0x0B, 0x04, 10, &[0x41, 0, 0, 0]);
        let out = settle(&mut host);
        let config = frames(&out).into_iter().find(|(_, _, p)| p[0] == 0x04).unwrap();
        signal(&mut host, 0x0B, 0x05, config.2[1], &[0x41, 0, 0, 0, 0, 0]);
        let out = settle(&mut host);
        let interrupt = frames(&out).into_iter().find(|(_, _, p)| p[0] == 0x02).unwrap();
        assert_eq!(interrupt.2[4..8], [0x13, 0, 0x42, 0]);
        signal(&mut host, 0x0B, 0x03, interrupt.2[1], &[0x52, 0, 0x42, 0, 0, 0, 0, 0]);
        signal(&mut host, 0x0B, 0x04, 11, &[0x42, 0, 0, 0]);
        let out = settle(&mut host);
        let config = frames(&out).into_iter().find(|(_, _, p)| p[0] == 0x04).unwrap();
        signal(&mut host, 0x0B, 0x05, config.2[1], &[0x42, 0, 0, 0, 0, 0]);
        // Report protocol, as its descriptor describes.
        let out = settle(&mut host);
        assert!(frames(&out).contains(&(0x0B, 0x51, vec![0x71])));
        assert!(host.status().devices[0].connected);

        // It types "a".
        acl(&mut host, 0x0B, 0x42, &[0xA1, 1, 0, 0, 0x04, 0, 0, 0, 0, 0]);
        let mut input = vec![];
        host.take_input(&mut input);
        assert_eq!(input, [Scan(0x1E)]);
        // Its lights follow the session's (output report 1).
        host.tick(1000);
        let out = settle(&mut host);
        assert!(frames(&out).iter().any(|(_, cid, p)| *cid == 0x52 && p[..2] == [0xA2, 1]));
        // It goes away with "a" held: "a" goes up.
        host.event(&event(0x05, &[0, 0x0B, 0, 0x13]));
        let mut input = vec![];
        host.take_input(&mut input);
        assert_eq!(input, [Scan(0x9E)]);
        assert!(!host.status().devices[0].connected);
    }

    #[test]
    fn a_paired_keyboard_reconnects_after_a_restart() {
        let store = "classic\tA6:A5:A4:A3:A2:A1\t5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c\t5\t0\tKeys\n";
        let (mut host, _) = ready(Some(store));
        let s = host.status();
        assert_eq!((s.devices[0].name.as_str(), s.devices[0].paired, s.devices[0].connected), ("Keys", true, false));
        // It pages us: accepted; the adapter asks for its key.
        let a = KEYBOARD.0;
        host.event(&event(0x04, &[&a[..], &[0x40, 0x05, 0x00, 1]].concat()));
        assert_eq!(command(&settle(&mut host), hci::ACCEPT_CONNECTION).unwrap()[..6], a);
        host.event(&event(0x03, &[&[0, 0x0C, 0][..], &a, &[1, 0]].concat()));
        assert!(commands(&settle(&mut host)).contains(&hci::AUTHENTICATION_REQUESTED));
        host.event(&event(0x17, &a));
        assert_eq!(command(&settle(&mut host), hci::LINK_KEY_REPLY).unwrap()[6..], [0x5C; 16]);
        // Its control channel before the link is encrypted: pending.
        signal(&mut host, 0x0C, 0x02, 3, &[0x11, 0, 0x70, 0]);
        let out = settle(&mut host);
        assert_eq!(frames(&out)[0].2[..], [0x03, 3, 8, 0, 0x40, 0, 0x70, 0, 1, 0, 1, 0]);
        host.event(&event(0x06, &[0, 0x0C, 0]));
        settle(&mut host);
        host.event(&event(0x08, &[0, 0x0C, 0, 1]));
        // Encrypted: the channel is accepted, and SDP asked.
        let out = settle(&mut host);
        let f = frames(&out);
        assert_eq!(f[0].2[..], [0x03, 3, 8, 0, 0x40, 0, 0x70, 0, 0, 0, 0, 0]);
        assert!(f.iter().any(|(_, _, p)| p[0] == 0x02 && p[4..6] == l2cap::PSM_SDP.to_le_bytes()));
    }

    #[test]
    fn acl_data_waits_for_room_in_the_adapter() {
        let (mut host, _) = ready(None);
        host.connections.push(Connection::new(1, KEYBOARD, 0, false, false));
        host.acl_credits = 1;
        // A frame longer than the adapter's packets goes in pieces.
        host.acl_mtu = 27;
        host.send_frame(1, 0x40, &[7; 30]);
        let acl = |out: &[Output]| out.iter().filter(|o| matches!(o, Output::Acl(_))).count();
        assert_eq!(acl(&host.take_output()), 1);
        assert_eq!(acl(&host.take_output()), 0);
        host.event(&event(0x13, &[1, 1, 0, 1, 0]));
        let out = host.take_output();
        assert_eq!(acl(&out), 1);
        let Some(Output::Acl(p)) = out.last() else { panic!() };
        // A continuation.
        assert_eq!(p[..2], [0x01, 0x10]);
    }

    #[test]
    fn strangers_cannot_connect_or_pair() {
        let (mut host, _) = ready(None);
        let a = KEYBOARD.0;
        host.event(&event(0x04, &[&a[..], &[0x40, 0x05, 0x00, 1]].concat()));
        assert_eq!(command(&settle(&mut host), hci::REJECT_CONNECTION), Some([&a[..], &[0x0F]].concat()));
        host.event(&event(0x31, &a));
        assert_eq!(commands(&settle(&mut host)), [hci::IO_CAPABILITY_NEGATIVE_REPLY]);
        host.event(&event(0x16, &a));
        assert_eq!(commands(&settle(&mut host)), [hci::PIN_CODE_NEGATIVE_REPLY]);
    }

    #[test]
    fn numeric_comparison_waits_for_the_user() {
        let (mut host, _) = ready(None);
        let a = KEYBOARD.0;
        host.request(Request::Pair { address: KEYBOARD, le: false });
        settle(&mut host);
        host.event(&event(0x03, &[&[0, 0x0B, 0][..], &a, &[1, 0]].concat()));
        settle(&mut host);
        host.event(&event(0x32, &[&a[..], &[hci::DISPLAY_YES_NO, 0, 0x05]].concat()));
        host.event(&event(0x33, &[&a[..], &4242u32.to_le_bytes()].concat()));
        assert!(matches!(host.status().prompt, Some(Prompt::Confirm { passkey: 4242, .. })));
        assert!(command(&settle(&mut host), hci::USER_CONFIRMATION_REPLY).is_none());
        host.request(Request::Answer(false));
        assert_eq!(command(&settle(&mut host), hci::USER_CONFIRMATION_NEGATIVE_REPLY), Some(a.to_vec()));
        assert_eq!(host.status().prompt, None);
    }

    #[test]
    fn the_radio_off_is_kept() {
        let (mut host, _) = ready(None);
        host.request(Request::Power(false));
        let out = settle(&mut host);
        assert_eq!(command(&out, hci::WRITE_SCAN_ENABLE), Some(vec![0]));
        let store = saved(&out).unwrap();
        assert!(!host.status().powered);
        let (host, out) = ready(Some(&store));
        assert!(!host.status().powered);
        assert_eq!(command(&out, hci::WRITE_SCAN_ENABLE), Some(vec![0]));
    }

    #[test]
    fn a_paired_keyboard_away_is_connected_when_the_user_asks() {
        let store = "classic\tA6:A5:A4:A3:A2:A1\t5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c\t5\t0\tKeys\n";
        let (mut host, _) = ready(Some(store));
        host.request(Request::Connect(KEYBOARD));
        assert_eq!(command(&settle(&mut host), hci::CREATE_CONNECTION).unwrap()[..6], KEYBOARD.0);
        let s = host.status();
        assert!(s.devices[0].connecting && !s.devices[0].connected);
        assert_eq!(s.message.as_deref(), Some("Connecting to Keys..."));
        // Connected: secured with the key kept, still connecting until
        // its channels are up.
        host.event(&event(0x03, &[&[0, 0x0C, 0][..], &KEYBOARD.0, &[1, 0]].concat()));
        assert!(commands(&settle(&mut host)).contains(&hci::AUTHENTICATION_REQUESTED));
        assert!(host.status().devices[0].connecting);
        host.event(&event(0x17, &KEYBOARD.0));
        assert_eq!(command(&settle(&mut host), hci::LINK_KEY_REPLY).unwrap()[6..], [0x5C; 16]);
        // Not a device that is not paired, nor one already connected.
        host.request(Request::Connect(Address([9; 6])));
        host.request(Request::Connect(KEYBOARD));
        assert!(!commands(&settle(&mut host)).contains(&hci::CREATE_CONNECTION));
    }

    #[test]
    fn a_device_that_does_not_answer_is_named_with_what_to_do() {
        let store = "classic\tA6:A5:A4:A3:A2:A1\t5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c\t5\t0\tKeys\n";
        let (mut host, _) = ready(Some(store));
        host.request(Request::Connect(KEYBOARD));
        settle(&mut host);
        // Page timeout.
        host.event(&event(0x03, &[&[0x04, 0, 0][..], &KEYBOARD.0, &[1, 0]].concat()));
        let s = host.status();
        assert_eq!(s.message.as_deref(), Some("Keys couldn't be connected: it didn't answer. Make sure it is turned on and nearby."));
        assert_eq!(s.failed, Some(KEYBOARD));
        assert!(!s.devices[0].connecting);
        // The next request clears it.
        host.request(Request::Scan(true));
        assert_eq!((host.status().message, host.status().failed), (None, None));
        // Pairing: the same, and that it must be in pairing mode.
        let (mut host, _) = ready(None);
        host.found.push(Found { address: KEYBOARD, name: "Keys".into(), kind: DeviceKind::Keyboard, ..Found::default() });
        host.request(Request::Pair { address: KEYBOARD, le: false });
        settle(&mut host);
        assert!(host.status().devices.iter().any(|d| d.address == KEYBOARD && d.connecting));
        host.event(&event(0x03, &[&[0x04, 0, 0][..], &KEYBOARD.0, &[1, 0]].concat()));
        assert!(host.status().message.unwrap().ends_with("it didn't answer. Make sure it is turned on, nearby and in pairing mode."));
        assert_eq!(hci_why(0x05, true), "it refused. The numbers may not have matched, or the PIN was typed wrong.");
        assert_eq!(hci_why(0x99, true), "something went wrong (error 0x99). Turn it off and on, and try again.");
        assert_eq!(smp_why(0x0C), "the numbers didn't match.");
    }

    #[test]
    fn a_renamed_device_keeps_its_name() {
        let store = "classic\tA6:A5:A4:A3:A2:A1\t5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c\t5\t0\tKeys\n";
        let (mut host, _) = ready(Some(store));
        host.request(Request::Rename { address: KEYBOARD, name: "  Desk\tkeyboard ".into() });
        let store = saved(&settle(&mut host)).unwrap();
        assert!(store.contains("\tDesk keyboard\n"), "{store}");
        let (host, _) = ready(Some(&store));
        assert_eq!(host.status().devices[0].name, "Desk keyboard");
        // An empty name changes nothing.
        let (mut host, _) = ready(Some(&store));
        host.request(Request::Rename { address: KEYBOARD, name: " ".into() });
        assert!(saved(&settle(&mut host)).is_none());
    }

    #[test]
    fn the_device_used_last_comes_first() {
        let store = "classic\tB6:B5:B4:B3:B2:B1\t5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c\t5\t1\tMouse\nclassic\tA6:A5:A4:A3:A2:A1\t5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c\t5\t0\tKeys\n";
        let (mut host, _) = ready(Some(store));
        assert_eq!(host.status().devices[0].name, "Mouse");
        let a = KEYBOARD.0;
        host.event(&event(0x04, &[&a[..], &[0x40, 0x05, 0x00, 1]].concat()));
        settle(&mut host);
        host.event(&event(0x03, &[&[0, 0x0C, 0][..], &a, &[1, 0]].concat()));
        settle(&mut host);
        host.event(&event(0x06, &[0, 0x0C, 0]));
        settle(&mut host);
        host.event(&event(0x08, &[0, 0x0C, 0, 1]));
        let store = saved(&settle(&mut host)).expect("kept in the new order");
        assert!(store.find("Keys").unwrap() < store.find("Mouse").unwrap(), "{store}");
        let names: Vec<String> = host.status().devices.iter().map(|d| d.name.clone()).collect();
        assert_eq!(names, ["Keys", "Mouse"]);
    }

    #[test]
    fn a_search_runs_about_half_a_minute() {
        let (mut host, _) = ready(None);
        host.tick(1_000_000);
        host.request(Request::Scan(true));
        let inquiry = command(&settle(&mut host), hci::INQUIRY).unwrap();
        assert_eq!(inquiry[3], 23, "29.4 s of inquiry");
        host.tick(29_000_000);
        assert!(host.status().scanning);
        // The inquiry ends; the LE part of the scan runs to its time.
        host.event(&event(0x01, &[0]));
        host.tick(30_000_000);
        assert!(host.status().scanning);
        host.tick(31_000_000);
        assert!(!host.status().scanning);
    }

    #[test]
    fn removing_a_device_forgets_its_key() {
        let store = "classic\tA6:A5:A4:A3:A2:A1\t5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c\t5\t0\tKeys\n";
        let (mut host, _) = ready(Some(store));
        host.request(Request::Remove(KEYBOARD));
        let out = settle(&mut host);
        assert!(!saved(&out).unwrap().contains("classic"));
        assert!(host.status().devices.is_empty());
    }

    #[test]
    fn a_paired_le_mouse_coming_back_is_connected_and_encrypted() {
        let store = "le\tC6:A5:A4:A3:A2:A1\t1\t10101010101010101010101010101010\t4660\t99\t0\t0\t-\t-\t1\tMouse\n";
        let (mut host, out) = ready(Some(store));
        // Away: a light background scan looks for it.
        assert_eq!(command(&out, hci::LE_SET_SCAN_PARAMETERS).unwrap()[0], 0);
        assert_eq!(command(&out, hci::LE_SET_SCAN_ENABLE), Some(vec![1, 1]));
        let mouse = Address([0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xC6]);
        // It advertises: we connect.
        let mut p = vec![0x02, 1, 0, 1];
        p.extend_from_slice(&mouse.0);
        p.extend_from_slice(&[0, 0xC0]);
        host.event(&event(0x3E, &p));
        let out = settle(&mut host);
        assert_eq!(command(&out, hci::LE_SET_SCAN_ENABLE), Some(vec![0, 1]));
        assert_eq!(command(&out, hci::LE_CREATE_CONNECTION).unwrap()[5..12], [&[1][..], &mouse.0].concat()[..]);
        let mut p = vec![0x01, 0, 0x40, 0, 0, 1];
        p.extend_from_slice(&mouse.0);
        p.extend_from_slice(&[6, 0, 0, 0, 200, 0, 0]);
        host.event(&event(0x3E, &p));
        // Encrypted with the kept key (EDIV 4660, Rand 99).
        let out = settle(&mut host);
        let mut expected = vec![0x40, 0];
        expected.extend_from_slice(&99u64.to_le_bytes());
        expected.extend_from_slice(&4660u16.to_le_bytes());
        expected.extend_from_slice(&[0x10; 16]);
        assert_eq!(command(&out, hci::LE_ENABLE_ENCRYPTION), Some(expected));
        // Then its HID service is looked for (an MTU exchange first).
        host.event(&event(0x08, &[0, 0x40, 0, 1]));
        let out = settle(&mut host);
        assert_eq!(frames(&out), [(0x40, l2cap::ATT, vec![0x02, gatt::MTU as u8, 0])]);
        assert!(host.status().devices[0].connected);
    }

    #[test]
    fn le_pairing_runs_smp_with_the_adapters_keys() {
        let (mut host, _) = ready(None);
        let mouse = Address([1, 2, 3, 4, 5, 6]);
        host.request(Request::Scan(true));
        settle(&mut host);
        let mut p = vec![0x02, 1, 0, 0];
        p.extend_from_slice(&mouse.0);
        p.extend_from_slice(&[7, 3, 0x19, 0xC2, 0x03, 2, 0x01, 0x06, 0xB0]);
        host.event(&event(0x3E, &p));
        assert_eq!(host.status().devices[0].kind, DeviceKind::Mouse);
        host.request(Request::Pair { address: mouse, le: true });
        let out = settle(&mut host);
        assert!(commands(&out).contains(&hci::LE_CREATE_CONNECTION));
        let mut p = vec![0x01, 0, 0x41, 0, 0, 0];
        p.extend_from_slice(&mouse.0);
        p.extend_from_slice(&[6, 0, 0, 0, 200, 0, 0]);
        host.event(&event(0x3E, &p));
        // Our pairing request goes.
        let out = settle(&mut host);
        assert_eq!(frames(&out), [(0x41, l2cap::SMP, vec![smp::PAIRING_REQUEST, 1, 0, 0x0D, 16, 0, 3])]);
        // A mouse with Secure Connections: the adapter's key is fetched.
        acl(&mut host, 0x41, l2cap::SMP, &[smp::PAIRING_RESPONSE, 3, 0, 0x09, 16, 0, 2]);
        let out = settle(&mut host);
        assert!(commands(&out).contains(&hci::LE_READ_LOCAL_P256_KEY));
        let mut p = vec![0x08, 0];
        p.extend_from_slice(&[0xAA; 64]);
        host.event(&event(0x3E, &p));
        let out = settle(&mut host);
        assert_eq!(frames(&out)[0].2[0], smp::PUBLIC_KEY);
        // Its key: the adapter computes the shared one.
        acl(&mut host, 0x41, l2cap::SMP, &[&[smp::PUBLIC_KEY][..], &[0xBB; 64]].concat());
        let out = settle(&mut host);
        assert_eq!(command(&out, hci::LE_GENERATE_DHKEY), Some(vec![0xBB; 64]));
        // It gives up: the pairing fails, the link goes.
        acl(&mut host, 0x41, l2cap::SMP, &[smp::PAIRING_FAILED, smp::UNSPECIFIED]);
        let out = settle(&mut host);
        assert_eq!(command(&out, hci::DISCONNECT), Some(vec![0x41, 0, 0x05]));
        assert!(host.status().message.unwrap().contains("failed"));
    }
}
