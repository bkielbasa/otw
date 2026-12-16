//! The paired devices and their keys, kept on drive C: so that they
//! reconnect after a restart (`C:\WINDOWS\system32\config\BTHPORT`).
//! A line per device, its fields separated by tabs; lines not understood
//! are skipped. Pure: what is read and written is tested.
//!
//! The keys let whoever has them pose as a paired keyboard or read its
//! traffic. Windows keeps them under
//! `HKLM\SYSTEM\CurrentControlSet\Services\BTHPORT\Parameters\Keys`,
//! which only SYSTEM may read; here they are in the kernel's own folder,
//! which no program may open, elevated or not (`access`, #539). Before
//! that they were in `C:\ProgramData\OTW\Bluetooth\devices.txt`, which
//! every user could read: [`load`] moves such a store over.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write;

use super::smp::Bond;
use super::{Address, DeviceKind};

/// Where the store is kept (as the kernel's file system names it).
pub const PATH: &str = "/C/WINDOWS/system32/config/BTHPORT";

/// Where it was kept before #539, readable by every user.
pub const OLD_PATH: &str = "/C/ProgramData/OTW/Bluetooth/devices.txt";

/// The folders [`PATH`] is in, outermost first.
const FOLDERS: [&str; 3] = ["/C/WINDOWS", "/C/WINDOWS/system32", "/C/WINDOWS/system32/config"];

/// What the store needs of the kernel's file system.
pub trait Files {
    fn read(&self, path: &str) -> Option<Vec<u8>>;
    fn write(&self, path: &str, data: &[u8]) -> bool;
    fn exists(&self, path: &str) -> bool;
    fn create_dir(&self, path: &str) -> bool;
    fn remove(&self, path: &str) -> bool;
}

/// Keep the store's text at [`PATH`].
pub fn save(files: &dyn Files, text: &str) -> bool {
    for dir in FOLDERS {
        if !files.exists(dir) {
            files.create_dir(dir);
        }
    }
    files.write(PATH, text.as_bytes())
}

/// The store's text at start, if there is one. A store still at
/// [`OLD_PATH`] is moved to [`PATH`] first (and removed from the old place
/// only once it is kept in the new one), so the devices paired before stay
/// paired; a copy left at the old place beside a new store is removed.
pub fn load(files: &dyn Files) -> Option<String> {
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).ok();
    if let Some(store) = files.read(PATH) {
        if files.exists(OLD_PATH) {
            files.remove(OLD_PATH);
        }
        return text(store);
    }
    let old = text(files.read(OLD_PATH)?)?;
    if save(files, &old) {
        files.remove(OLD_PATH);
    }
    Some(old)
}

/// A paired device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paired {
    pub address: Address,
    pub name: String,
    pub kind: DeviceKind,
    pub key: Key,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// A classic link key and its type.
    Classic { key: [u8; 16], key_type: u8 },
    /// An LE bond (its address type too).
    Le { address_type: u8, bond: Bond },
}

impl Paired {
    pub fn le(&self) -> bool {
        matches!(self.key, Key::Le { .. })
    }
}

const KINDS: [DeviceKind; 8] = [
    DeviceKind::Keyboard,
    DeviceKind::Mouse,
    DeviceKind::Combo,
    DeviceKind::Gamepad,
    DeviceKind::Audio,
    DeviceKind::Phone,
    DeviceKind::Computer,
    DeviceKind::Other,
];

fn kind_index(kind: DeviceKind) -> usize {
    KINDS.iter().position(|k| *k == kind).unwrap_or(7)
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::new();
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != 2 * N {
        return None;
    }
    let mut out = [0u8; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Names keep to one field.
fn clean(name: &str) -> String {
    name.chars().map(|c| if c == '\t' || c == '\n' || c == '\r' { ' ' } else { c }).collect()
}

/// The store's text.
pub fn write(devices: &[Paired]) -> String {
    let mut text = String::from("# OTW's paired Bluetooth devices. Do not share: these are their keys.\n");
    for d in devices {
        let kind = kind_index(d.kind);
        let name = clean(&d.name);
        let address = d.address.text();
        match &d.key {
            Key::Classic { key, key_type } => {
                let _ = writeln!(text, "classic\t{address}\t{}\t{key_type}\t{kind}\t{name}", hex(key));
            }
            Key::Le { address_type, bond } => {
                let irk = bond.irk.map_or("-".to_string(), |k| hex(&k));
                let identity = bond.identity.map_or("-".to_string(), |(t, a)| alloc::format!("{t}/{}", a.text()));
                let _ = writeln!(
                    text,
                    "le\t{address}\t{address_type}\t{}\t{}\t{}\t{}\t{}\t{irk}\t{identity}\t{kind}\t{name}",
                    hex(&bond.ltk),
                    bond.ediv,
                    bond.rand,
                    bond.secure_connections as u8,
                    bond.authenticated as u8,
                );
            }
        }
    }
    text
}

/// The devices in the store's text.
pub fn read(text: &str) -> Vec<Paired> {
    text.lines().filter(|l| !l.starts_with('#')).filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<Paired> {
    let f: Vec<&str> = line.split('\t').collect();
    let kind = |i: usize| f.get(i).and_then(|k| k.parse::<usize>().ok()).and_then(|k| KINDS.get(k)).copied().unwrap_or_default();
    let name = |i: usize| f.get(i).map(|n| n.to_string()).unwrap_or_default();
    match *f.first()? {
        "classic" => Some(Paired {
            address: Address::parse(f.get(1)?)?,
            key: Key::Classic { key: unhex(f.get(2)?)?, key_type: f.get(3)?.parse().ok()? },
            kind: kind(4),
            name: name(5),
        }),
        "le" => {
            let identity = match *f.get(9)? {
                "-" => None,
                text => {
                    let (t, a) = text.split_once('/')?;
                    Some((t.parse().ok()?, Address::parse(a)?))
                }
            };
            Some(Paired {
                address: Address::parse(f.get(1)?)?,
                key: Key::Le {
                    address_type: f.get(2)?.parse().ok()?,
                    bond: Bond {
                        ltk: unhex(f.get(3)?)?,
                        ediv: f.get(4)?.parse().ok()?,
                        rand: f.get(5)?.parse().ok()?,
                        secure_connections: *f.get(6)? == "1",
                        authenticated: *f.get(7)? == "1",
                        irk: match *f.get(8)? {
                            "-" => None,
                            text => Some(unhex(text)?),
                        },
                        identity,
                    },
                },
                kind: kind(10),
                name: name(11),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    use alloc::vec;
    use core::cell::RefCell;

    /// Files and folders in memory; `read_only` fails every write.
    #[derive(Default)]
    struct Disk {
        files: RefCell<BTreeMap<String, Vec<u8>>>,
        dirs: RefCell<Vec<String>>,
        read_only: bool,
    }

    impl Files for Disk {
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            self.files.borrow().get(path).cloned()
        }
        fn write(&self, path: &str, data: &[u8]) -> bool {
            let parent = &path[..path.rfind('/').unwrap()];
            if self.read_only || !self.dirs.borrow().iter().any(|d| d == parent) {
                return false;
            }
            self.files.borrow_mut().insert(path.into(), data.into());
            true
        }
        fn exists(&self, path: &str) -> bool {
            self.files.borrow().contains_key(path) || self.dirs.borrow().iter().any(|d| d == path)
        }
        fn create_dir(&self, path: &str) -> bool {
            self.dirs.borrow_mut().push(path.into());
            true
        }
        fn remove(&self, path: &str) -> bool {
            self.files.borrow_mut().remove(path).is_some()
        }
    }

    const STORE: &str = "classic\t01:02:03:04:05:06\t000102030405060708090a0b0c0d0e0f\t4\t0\tKeys\n";

    #[test]
    fn the_keys_are_kept_in_the_kernels_own_folder() {
        // The folder `access` refuses every program, elevated or not
        // (`access::tests::the_bluetooth_link_keys_are_nobodys`).
        assert_eq!(PATH, "/C/WINDOWS/system32/config/BTHPORT");
        let disk = Disk::default();
        assert!(save(&disk, STORE), "the folders are made");
        assert_eq!(disk.read(PATH).as_deref(), Some(STORE.as_bytes()));
        assert_eq!(load(&disk).as_deref(), Some(STORE));
        assert!(!disk.exists(OLD_PATH));
    }

    #[test]
    fn a_store_in_the_old_place_is_moved() {
        let disk = Disk::default();
        disk.files.borrow_mut().insert(OLD_PATH.into(), STORE.into());
        assert_eq!(load(&disk).as_deref(), Some(STORE), "the devices paired before stay paired");
        assert_eq!(disk.read(PATH).as_deref(), Some(STORE.as_bytes()));
        assert!(!disk.exists(OLD_PATH), "no copy is left where every user may read it");
        assert_eq!(read(&load(&disk).unwrap()).len(), 1);
    }

    #[test]
    fn the_old_store_stays_until_the_new_one_is_kept() {
        let disk = Disk { read_only: true, ..Disk::default() };
        disk.files.borrow_mut().insert(OLD_PATH.into(), STORE.into());
        assert_eq!(load(&disk).as_deref(), Some(STORE));
        assert!(disk.exists(OLD_PATH), "not lost when it could not be moved");
    }

    #[test]
    fn a_new_store_wins_over_an_old_copy() {
        let disk = Disk::default();
        save(&disk, STORE);
        disk.files.borrow_mut().insert(OLD_PATH.into(), b"stale".to_vec());
        assert_eq!(load(&disk).as_deref(), Some(STORE));
        assert!(!disk.exists(OLD_PATH));
    }

    #[test]
    fn no_store_is_none() {
        assert_eq!(load(&Disk::default()), None);
    }

    #[test]
    fn devices_survive_being_written_and_read_back() {
        let devices = vec![
            Paired { address: Address([1, 2, 3, 4, 5, 6]), name: "K380\tKeys".into(), kind: DeviceKind::Keyboard, key: Key::Classic { key: [0xAB; 16], key_type: 5 } },
            Paired {
                address: Address([6, 5, 4, 3, 2, 0xC1]),
                name: "MX Master".into(),
                kind: DeviceKind::Mouse,
                key: Key::Le {
                    address_type: 1,
                    bond: Bond {
                        ltk: [0x10; 16],
                        ediv: 0x1234,
                        rand: u64::MAX,
                        authenticated: false,
                        secure_connections: true,
                        irk: Some([0x77; 16]),
                        identity: Some((1, Address([9, 9, 9, 9, 9, 0xC9]))),
                    },
                },
            },
            Paired {
                address: Address([7; 6]),
                name: String::new(),
                kind: DeviceKind::Other,
                key: Key::Le { address_type: 0, bond: Bond { ltk: [1; 16], ediv: 0, rand: 0, authenticated: true, secure_connections: false, irk: None, identity: None } },
            },
        ];
        let text = write(&devices);
        assert!(text.contains("classic\t06:05:04:03:02:01\tabababababababababababababababab\t5\t0\tK380 Keys\n"));
        let back = read(&text);
        assert_eq!(back.len(), 3);
        assert_eq!(back[0].name, "K380 Keys");
        assert_eq!(back[1..], devices[1..]);
        assert!(back[1].le() && !back[0].le());
    }

    #[test]
    fn lines_not_understood_are_skipped() {
        let text = "# comment\nclassic\tnot-an-address\t00\t0\nclassic\t01:02:03:04:05:06\tshort\t5\nnonsense\n\nclassic\t01:02:03:04:05:06\t000102030405060708090a0b0c0d0e0f\t4\n";
        let devices = read(text);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].kind, DeviceKind::Other);
        assert_eq!(devices[0].key, Key::Classic { key: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], key_type: 4 });
    }
}
