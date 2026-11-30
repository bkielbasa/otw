//! An AML interpreter: enough of ACPI's machine language to load a
//! machine's DSDT and SSDTs into a namespace and run the methods an
//! operating system needs for power — `_PTS`, the `_Sx` sleep packages,
//! `_WAK`, the power and sleep buttons and lid (`_LID`, GPE methods and the
//! `Notify`s they make), batteries (`_STA`, `_BIF`/`_BIX`, `_BST`), AC
//! adapters (`_PSR`) and backlights (`_BCL`, `_BCM`, `_BQC`).
//!
//! It is not ACPICA: one thread runs it at a time (the kernel holds it
//! under a lock), mutexes and events do nothing, and `Load`/`LoadTable`
//! are refused. What touches hardware — operation regions in system
//! memory, I/O ports, PCI configuration space, the embedded controller and
//! CMOS — goes through [`Host`], so the whole interpreter runs on Linux in
//! the tests, over recorded tables.
//!
//! Integers are 64-bit, or 32-bit when the DSDT's revision is below 2
//! (as ACPI says): results are cut to that width.

mod eval;
mod field;
pub mod object;
#[cfg(test)]
pub(crate) mod tests;

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub use object::{Object, PciAddress, Space};

/// What running AML may touch, given by the kernel (or a test).
pub trait Host {
    /// Read `bits` (8, 16, 32 or 64) at `address` in `space` (system
    /// memory, I/O, the embedded controller's space, CMOS).
    fn read(&mut self, space: Space, address: u64, bits: u8) -> Result<u64, AmlError>;
    fn write(&mut self, space: Space, address: u64, bits: u8, value: u64) -> Result<(), AmlError>;
    /// PCI configuration space of a function (`bits` 8, 16 or 32).
    fn read_pci(&mut self, at: PciAddress, offset: u64, bits: u8) -> u64;
    fn write_pci(&mut self, at: PciAddress, offset: u64, bits: u8, value: u64);
    /// `Sleep(ms)`: the thread may let others run.
    fn sleep_ms(&mut self, _ms: u64) {}
    /// `Stall(us)`: a busy wait.
    fn stall_us(&mut self, _us: u64) {}
    /// `Notify(object, value)`: an event for the operating system.
    fn notify(&mut self, _path: &str, _value: u64) {}
    /// `Timer`: a clock in 100 ns units.
    fn timer(&mut self) -> u64 {
        0
    }
    /// What AML stored to the Debug object.
    fn debug(&mut self, _text: &str) {}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmlError(pub String);

impl core::fmt::Display for AmlError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

pub(crate) fn error<T>(message: impl Into<String>) -> Result<T, AmlError> {
    Err(AmlError(message.into()))
}

/// The interfaces `\_OSI` says yes to: Windows up to Windows 11 (firmware
/// picks its Windows behaviour from the newest), and the features
/// Windows declares.
const OSI: &[&str] = &[
    "Windows 2000",
    "Windows 2001",
    "Windows 2001 SP1",
    "Windows 2001.1",
    "Windows 2001 SP2",
    "Windows 2001.1 SP1",
    "Windows 2006",
    "Windows 2006 SP1",
    "Windows 2006.1",
    "Windows 2009",
    "Windows 2012",
    "Windows 2013",
    "Windows 2015",
    "Windows 2016",
    "Windows 2017",
    "Windows 2017.2",
    "Windows 2018",
    "Windows 2018.2",
    "Windows 2019",
    "Windows 2020",
    "Windows 2021",
    "Windows 2022",
    "Module Device",
    "Processor Device",
    "3.0 Thermal Model",
    "3.0 _SCP Extensions",
    "Processor Aggregator Device",
    "Extended Address Space Descriptor",
];

/// The namespace, and the interpreter over it.
pub struct Aml {
    names: BTreeMap<String, Object>,
    /// 32 or 64 (from the DSDT's revision).
    integer_bits: u32,
    /// Problems met while loading (the rest of the table still loads).
    pub warnings: Vec<String>,
    /// How deep method calls are.
    depth: usize,
}

impl Default for Aml {
    fn default() -> Self {
        Self::new()
    }
}

/// A name as AML writes it: from the root or `up` scopes up, then
/// segments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawName {
    pub root: bool,
    pub up: usize,
    pub segments: Vec<[u8; 4]>,
}

impl RawName {
    fn is_simple(&self) -> bool {
        !self.root && self.up == 0 && self.segments.len() == 1
    }
}

/// The parent of an absolute path (`\` for the root's children).
pub fn parent(path: &str) -> String {
    match path.rfind('.') {
        Some(at) => String::from(&path[..at]),
        None => String::from("\\"),
    }
}

/// `scope` and one more segment.
pub fn join(scope: &str, segment: &str) -> String {
    if scope == "\\" {
        format!("\\{segment}")
    } else {
        format!("{scope}.{segment}")
    }
}

/// An absolute path as people write it (`\_SB.PCI0.LPC`) in AML's form,
/// each segment four characters (`\_SB_.PCI0.LPC_`).
pub fn normalize(path: &str) -> String {
    let rest = path.trim_start_matches('\\');
    let mut out = String::from("\\");
    for (index, segment) in rest.split('.').filter(|s| !s.is_empty()).enumerate() {
        if index > 0 {
            out.push('.');
        }
        out.push_str(segment);
        for _ in segment.len()..4 {
            out.push('_');
        }
    }
    out
}

/// The last segment of a path.
pub fn last_segment(path: &str) -> &str {
    let at = path.rfind(['.', '\\']).map(|i| i + 1).unwrap_or(0);
    &path[at..]
}

impl Aml {
    pub fn new() -> Self {
        let mut names = BTreeMap::new();
        for scope in ["\\_GPE", "\\_PR_", "\\_SB_", "\\_SI_", "\\_TZ_"] {
            names.insert(String::from(scope), Object::Device);
        }
        names.insert(String::from("\\_OSI"), Object::Native(object::Native::Osi));
        names.insert(String::from("\\_OS_"), Object::string("Microsoft Windows NT"));
        names.insert(String::from("\\_REV"), Object::Integer(2));
        names.insert(String::from("\\_GL_"), Object::Mutex);
        Self { names, integer_bits: 64, warnings: Vec::new(), depth: 0 }
    }

    /// The integers' all-ones value (their width's mask).
    pub fn ones(&self) -> u64 {
        if self.integer_bits == 32 {
            0xFFFF_FFFF
        } else {
            u64::MAX
        }
    }

    /// Load a definition block (a DSDT or SSDT, header and all): its
    /// names go into the namespace and its top-level code runs.
    pub fn load(&mut self, table: &[u8], host: &mut dyn Host) -> Result<(), AmlError> {
        if table.len() < 36 {
            return error("the table is shorter than its header");
        }
        let length = u32::from_le_bytes(table[4..8].try_into().unwrap()) as usize;
        if length < 36 || length > table.len() {
            return error(format!("the table says it is {length} bytes, but {} are there", table.len()));
        }
        if &table[0..4] == b"DSDT" {
            self.integer_bits = if table[8] < 2 { 32 } else { 64 };
        }
        let code: Rc<[u8]> = Rc::from(&table[..length]);
        let mut frame = eval::Frame::new(String::from("\\"), Vec::new(), false);
        let mut cursor = eval::Cursor { code: code.clone(), pos: 36, end: length };
        self.exec_list_recovering(host, &mut frame, &mut cursor, length);
        Ok(())
    }

    /// Whether a name exists (an absolute path, as [`normalize`] makes).
    pub fn exists(&self, path: &str) -> bool {
        self.names.contains_key(&normalize(path))
    }

    /// The object at a path (not evaluated).
    pub fn get(&self, path: &str) -> Option<&Object> {
        self.names.get(&normalize(path))
    }

    /// Every path in the namespace.
    pub fn paths(&self) -> impl Iterator<Item = &String> {
        self.names.keys()
    }

    /// The objects directly under `scope`.
    pub fn children(&self, scope: &str) -> Vec<String> {
        let scope = normalize(scope);
        let prefix = if scope == "\\" { String::from("\\") } else { format!("{scope}.") };
        self.names
            .range(prefix.clone()..)
            .take_while(|(k, _)| k.starts_with(&prefix))
            .filter(|(k, _)| !k[prefix.len()..].contains('.') && k.len() > prefix.len())
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// The devices (and processors, thermal zones) in the namespace.
    pub fn devices(&self) -> Vec<String> {
        self.names
            .iter()
            .filter(|(_, o)| matches!(o, Object::Device | Object::Processor | Object::ThermalZone | Object::PowerResource))
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// Evaluate a name: run it if it is a method (with `args`), else its
    /// value (a field is read).
    pub fn evaluate(&mut self, path: &str, args: Vec<Object>, host: &mut dyn Host) -> Result<Object, AmlError> {
        let path = normalize(path);
        let Some(object) = self.names.get(&path).cloned() else {
            return error(format!("{path} does not exist"));
        };
        let value = match object {
            Object::Method(method) => self.call(host, &path, method, args)?,
            Object::Native(native) => self.native(native, &args),
            other => self.read_value(host, other)?,
        };
        self.resolve(host, value)
    }

    /// Evaluate a name if it exists (None if it does not).
    pub fn evaluate_optional(&mut self, path: &str, args: Vec<Object>, host: &mut dyn Host) -> Result<Option<Object>, AmlError> {
        if !self.exists(path) {
            return Ok(None);
        }
        self.evaluate(path, args, host).map(Some)
    }

    /// An integer a name evaluates to.
    pub fn integer(&mut self, path: &str, host: &mut dyn Host) -> Result<u64, AmlError> {
        let value = self.evaluate(path, Vec::new(), host)?;
        self.to_integer(host, &value, false)
    }

    /// A device's `_STA` (present, enabled, shown, working, battery
    /// present), 0x0F when it has none.
    pub fn status(&mut self, device: &str, host: &mut dyn Host) -> u64 {
        let path = join(&normalize(device), "_STA");
        if !self.names.contains_key(&path) {
            return 0x0F;
        }
        self.integer(&path, host).unwrap_or(0)
    }

    /// A device's hardware id (`_HID`) and compatible ids (`_CID`), as
    /// strings ("PNP0C0C", "ACPI0003").
    pub fn ids(&mut self, device: &str, host: &mut dyn Host) -> Vec<String> {
        let device = normalize(device);
        let mut out = Vec::new();
        for name in ["_HID", "_CID"] {
            let path = join(&device, name);
            if !self.names.contains_key(&path) {
                continue;
            }
            let Ok(value) = self.evaluate(&path, Vec::new(), host) else { continue };
            match value {
                Object::Package(list) => {
                    for item in list.borrow().iter() {
                        out.extend(id_text(item));
                    }
                }
                other => out.extend(id_text(&other)),
            }
        }
        out
    }

    /// The devices with this hardware or compatible id.
    pub fn devices_with_id(&mut self, id: &str, host: &mut dyn Host) -> Vec<String> {
        let mut found = Vec::new();
        for device in self.devices() {
            if self.ids(&device, host).iter().any(|i| i == id) {
                found.push(device);
            }
        }
        found
    }

    /// Run `_REG(space, 1)` under every device with a region in `space`
    /// (and under the root's): AML may wait for it before using the
    /// region (an embedded controller's, typically).
    pub fn connect_space(&mut self, space: Space, host: &mut dyn Host) {
        let mut scopes: Vec<String> = Vec::new();
        for (path, object) in &self.names {
            if let Object::OpRegion(region) = object {
                if region.space == space {
                    let scope = parent(path);
                    if !scopes.contains(&scope) {
                        scopes.push(scope);
                    }
                }
            }
        }
        for scope in scopes {
            let reg = join(&scope, "_REG");
            if matches!(self.names.get(&reg), Some(Object::Method(_))) {
                if let Err(e) = self.evaluate(&reg, vec![Object::Integer(space.number() as u64), Object::Integer(1)], host) {
                    self.warnings.push(format!("{reg}: {e}"));
                }
            }
        }
    }

    fn native(&self, native: object::Native, args: &[Object]) -> Object {
        match native {
            object::Native::Osi => {
                let name = match args.first() {
                    Some(Object::String(s)) => s.clone(),
                    _ => String::new(),
                };
                Object::Integer(if OSI.contains(&name.as_str()) { self.ones() } else { 0 })
            }
        }
    }

    /// The path of a PCI device's region (the device, its bus and
    /// segment), as ACPI works it out: `_ADR` of the device, `_BBN` and
    /// `_SEG` of its host bridge, the bridges' secondary bus numbers in
    /// between.
    pub(crate) fn pci_address(&mut self, host: &mut dyn Host, scope: &str) -> PciAddress {
        // The chain from the device up to the root bridge.
        let mut chain = Vec::new();
        let mut at = String::from(scope);
        let mut root = None;
        loop {
            if at == "\\" {
                break;
            }
            let ids = self.ids(&at, host);
            if ids.iter().any(|i| i == "PNP0A03" || i == "PNP0A08") {
                root = Some(at.clone());
                break;
            }
            if self.names.contains_key(&join(&at, "_ADR")) {
                chain.push(at.clone());
            }
            at = parent(&at);
        }
        let mut address = PciAddress { segment: 0, bus: 0, device: 0, function: 0 };
        if let Some(root) = &root {
            if let Ok(Some(v)) = self.evaluate_optional(&join(root, "_SEG"), Vec::new(), host) {
                address.segment = self.to_integer(host, &v, false).unwrap_or(0) as u16;
            }
            if let Ok(Some(v)) = self.evaluate_optional(&join(root, "_BBN"), Vec::new(), host) {
                address.bus = self.to_integer(host, &v, false).unwrap_or(0) as u8;
            }
        }
        // From the root bridge down: each bridge's secondary bus.
        for (index, device) in chain.iter().rev().enumerate() {
            let adr = self.integer(&join(device, "_ADR"), host).unwrap_or(0);
            address.device = (adr >> 16) as u8;
            address.function = adr as u8;
            if index + 1 < chain.len() {
                let header = host.read_pci(address, 0x0E, 8) & 0x7F;
                if header == 1 || header == 2 {
                    address.bus = host.read_pci(address, 0x19, 8) as u8;
                }
            }
        }
        address
    }
}

/// A `_HID`/`_CID` value as text: an EISA id (a compressed integer) or a
/// string.
pub fn id_text(value: &Object) -> Option<String> {
    match value {
        Object::Integer(v) => Some(eisa_id(*v as u32)),
        Object::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// An EISA id ("PNP0C0A") from its compressed form (`EisaId` in ASL).
pub fn eisa_id(value: u32) -> String {
    let v = value.swap_bytes();
    let letter = |shift: u32| (((v >> shift) & 0x1F) as u8 + 0x40) as char;
    let mut out = String::new();
    out.push(letter(26));
    out.push(letter(21));
    out.push(letter(16));
    out.push_str(&format!("{:04X}", v & 0xFFFF));
    out
}

impl Aml {
    pub(crate) fn int_bytes(&self) -> usize {
        (self.integer_bits / 8) as usize
    }

    pub(crate) fn warn(&mut self, text: impl ToString) {
        if self.warnings.len() < 200 {
            self.warnings.push(text.to_string());
        }
    }
}
