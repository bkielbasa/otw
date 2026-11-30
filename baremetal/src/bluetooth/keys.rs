//! The paired devices and their keys, kept on drive C: so that they
//! reconnect after a restart (`C:\ProgramData\OTW\Bluetooth\devices.txt`).
//! A line per device, its fields separated by tabs; lines not understood
//! are skipped. Pure: what is read and written is tested.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write;

use super::smp::Bond;
use super::{Address, DeviceKind};

/// Where the store is kept (as the kernel's file system names it).
pub const PATH: &str = "/C/ProgramData/OTW/Bluetooth/devices.txt";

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
    use alloc::vec;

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
