//! What AML works with: integers, strings, buffers, packages, the named
//! objects of the namespace (devices, methods, operation regions and their
//! fields) and references to them.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

/// A buffer, shared: fields made over it (`CreateDWordField`) and
/// references into it (`Index`) see its changes.
pub type SharedBuffer = Rc<RefCell<Vec<u8>>>;
/// A package's elements, shared the same way.
pub type SharedPackage = Rc<RefCell<Vec<Object>>>;

#[derive(Clone, Debug, Default)]
pub enum Object {
    #[default]
    Uninitialized,
    Integer(u64),
    String(String),
    Buffer(SharedBuffer),
    Package(SharedPackage),
    /// A field of an operation region (or an index or bank field).
    FieldUnit(Rc<FieldUnit>),
    /// Bits of a buffer (`CreateField` and the like).
    BufferField(BufferField),
    Method(Rc<Method>),
    /// A method OTW answers itself (`\_OSI`).
    Native(Native),
    Device,
    Processor,
    PowerResource,
    ThermalZone,
    Event,
    Mutex,
    OpRegion(Rc<Region>),
    /// A reference (`RefOf`, `Index`, a name inside a package).
    Reference(Reference),
    /// The Debug object: what is stored to it is logged.
    Debug,
}

impl Object {
    pub fn buffer(bytes: Vec<u8>) -> Object {
        Object::Buffer(Rc::new(RefCell::new(bytes)))
    }

    pub fn package(elements: Vec<Object>) -> Object {
        Object::Package(Rc::new(RefCell::new(elements)))
    }

    pub fn string(text: &str) -> Object {
        Object::String(String::from(text))
    }

    /// The ObjectType operator's number for it.
    pub fn type_code(&self) -> u64 {
        match self {
            Object::Uninitialized => 0,
            Object::Integer(_) => 1,
            Object::String(_) => 2,
            Object::Buffer(_) => 3,
            Object::Package(_) => 4,
            Object::FieldUnit(_) => 5,
            Object::Device => 6,
            Object::Event => 7,
            Object::Method(_) | Object::Native(_) => 8,
            Object::Mutex => 9,
            Object::OpRegion(_) => 10,
            Object::PowerResource => 11,
            Object::Processor => 12,
            Object::ThermalZone => 13,
            Object::BufferField(_) => 14,
            Object::Debug => 16,
            Object::Reference(_) => 20,
        }
    }

    /// A copy that shares nothing with this one (what Store and
    /// CopyObject put somewhere else).
    pub fn deep_copy(&self) -> Object {
        match self {
            Object::Buffer(b) => Object::buffer(b.borrow().clone()),
            Object::Package(p) => Object::package(p.borrow().iter().map(Object::deep_copy).collect()),
            other => other.clone(),
        }
    }

    pub fn as_integer(&self) -> Option<u64> {
        match self {
            Object::Integer(v) => Some(*v),
            _ => None,
        }
    }

    /// A package's elements (copied out).
    pub fn as_package(&self) -> Option<Vec<Object>> {
        match self {
            Object::Package(p) => Some(p.borrow().clone()),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<String> {
        match self {
            Object::String(s) => Some(s.clone()),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<Vec<u8>> {
        match self {
            Object::Buffer(b) => Some(b.borrow().clone()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Native {
    /// `\_OSI(name)`: whether OTW answers as that interface.
    Osi,
}

#[derive(Clone, Debug)]
pub enum Reference {
    /// A named object (by absolute path).
    Name(String),
    /// A method's local or argument variable: only good while that method
    /// runs, so it is resolved to what it holds when made (`RefOf(Local0)`
    /// of a local holding a name refers to that name).
    Value(Rc<RefCell<Object>>),
    /// An element of a package.
    Element(SharedPackage, usize),
    /// A byte of a buffer (or string, copied into a buffer).
    Byte(SharedBuffer, usize),
}

/// The address spaces of operation regions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Space {
    Memory,
    Io,
    PciConfig,
    EmbeddedControl,
    SmBus,
    Cmos,
    PciBarTarget,
    Other(u8),
}

impl Space {
    pub fn from_byte(b: u8) -> Space {
        match b {
            0 => Space::Memory,
            1 => Space::Io,
            2 => Space::PciConfig,
            3 => Space::EmbeddedControl,
            4 => Space::SmBus,
            5 => Space::Cmos,
            6 => Space::PciBarTarget,
            other => Space::Other(other),
        }
    }

    pub fn number(self) -> u8 {
        match self {
            Space::Memory => 0,
            Space::Io => 1,
            Space::PciConfig => 2,
            Space::EmbeddedControl => 3,
            Space::SmBus => 4,
            Space::Cmos => 5,
            Space::PciBarTarget => 6,
            Space::Other(n) => n,
        }
    }
}

#[derive(Debug)]
pub struct Region {
    pub space: Space,
    pub offset: u64,
    pub length: u64,
    /// The scope it was declared in: for PCI configuration space, the
    /// device whose `_ADR` (and bus `_BBN`, segment `_SEG`) it is in.
    pub scope: String,
    /// The PCI device's address, worked out on first use.
    pub pci: RefCell<Option<PciAddress>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PciAddress {
    pub segment: u16,
    pub bus: u8,
    pub device: u8,
    pub function: u8,
}

#[derive(Debug)]
pub enum FieldKind {
    /// In an operation region (by its path).
    Region(String),
    /// Through an index and a data field: the field's byte offset goes to
    /// the index, then the data is read or written.
    Index { index: String, data: String },
    /// In a region once `value` is written to the bank field.
    Bank { region: String, bank: String, value: u64 },
}

#[derive(Debug)]
pub struct FieldUnit {
    pub kind: FieldKind,
    pub bit_offset: u64,
    pub bit_length: u64,
    /// AccessType: 0 any, 1 byte, 2 word, 3 dword, 4 qword, 5 buffer.
    pub access: u8,
    /// UpdateRule: 0 preserve, 1 write as ones, 2 write as zeros.
    pub update: u8,
}

impl FieldUnit {
    /// How many bytes one access takes.
    pub fn access_bytes(&self) -> u64 {
        match self.access {
            1 => 1,
            2 => 2,
            3 => 4,
            4 => 8,
            // Any: the smallest aligned access that holds the whole field,
            // else bytes.
            _ => {
                for size in [1u64, 2, 4] {
                    let bits = size * 8;
                    if self.bit_offset / bits == (self.bit_offset + self.bit_length.max(1) - 1) / bits {
                        return size;
                    }
                }
                1
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct BufferField {
    pub buffer: SharedBuffer,
    pub bit_offset: u64,
    pub bit_length: u64,
}

#[derive(Debug)]
pub struct Method {
    pub code: Rc<[u8]>,
    pub start: usize,
    pub end: usize,
    pub args: u8,
    pub serialized: bool,
}
