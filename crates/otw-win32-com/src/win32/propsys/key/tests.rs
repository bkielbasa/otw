//! A property key as text against what Windows gave `xmlkey2901.cpp`
//! (`../testdata/propkey2885-windows.txt`), asked as a 64-bit program with
//! its memory above 4 GiB and as a 32-bit one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::dlls::Dll;
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::propsys::DLL;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/propkey2885-windows.txt");

const E_POINTER: u32 = 0x8000_4003;

struct Program {
    ctx: ApiContext,
    m: Box<dyn GuestMemory>,
    base: u64,
}

impl Program {
    fn new(ptr: u32) -> Program {
        let (m, base): (Box<dyn GuestMemory>, u64) = match ptr {
            8 => (Box::new(High::new()), 0x2_0000_0000),
            _ => (Box::new(Sparse::new(ptr)), 0),
        };
        Program { ctx: ApiContext::default(), m, base }
    }

    fn at(&self, offset: u64) -> u64 {
        self.base + offset
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let import = ImportName::ByName(name.into());
        let outcome = if self.base != 0 {
            assert_eq!(DLL.arg_count64("PROPSYS.dll", &import), Some(Some(args.len())), "{name}");
            DLL.call64(&self.ctx, &mut *self.m, "PROPSYS.dll", &import, args)
        } else {
            let args: Vec<u32> = args.iter().map(|&arg| arg as u32).collect();
            DLL.late32_call(&self.ctx, &mut *self.m, "propsys.dll", &import, &args)
        };
        outcome.flatten().expect(name).value
    }

    fn put(&mut self, at: u64, bytes: &[u8]) {
        self.m.write_bytes_at(at, bytes).unwrap();
    }

    fn get(&mut self, at: u64, len: usize) -> Vec<u8> {
        self.m.read_bytes_at(at, len).unwrap()
    }
}

/// The probe's escapes undone.
fn units(text: &str) -> Vec<u16> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c as u16);
            continue;
        }
        out.push(match chars.next().unwrap() {
            'n' => 10,
            'r' => 13,
            't' => 9,
            'u' => u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).unwrap(),
            other => other as u16,
        });
    }
    out
}

fn bytes(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn a_key_is_read_as_on_windows() {
    for ptr in [4, 8] {
        let mut p = Program::new(ptr);
        let (text, key) = (p.at(0x1000), p.at(0x2000));
        let mut rows = 0;
        for line in WINDOWS.lines().filter(|line| line.starts_with("from|")) {
            let words: Vec<&str> = line.split('|').collect();
            p.put(text, &bytes(&[units(words[1]), vec![0]].concat()));
            p.put(key, &[0xAA; 20]);
            let hr = p.call("PSPropertyKeyFromString", &[text, key]);
            let got = p.get(key, 20);
            let pid = u32::from_le_bytes(got[16..].try_into().unwrap());
            assert_eq!(format!("{hr:08x}|{}|{pid:08x}", hex(&got[..16])), words[2..].join("|"), "{ptr}: {line}");
            rows += 1;
        }
        assert!(rows > 50);
        // NULL pointers: nothing is written.
        p.put(key, &[0xAA; 20]);
        assert_eq!(p.call("PSPropertyKeyFromString", &[0, key]), E_POINTER);
        assert_eq!(p.get(key, 20), [0xAA; 20]);
        assert_eq!(p.call("PSPropertyKeyFromString", &[text, 0]), E_POINTER);
    }
}

#[test]
fn a_key_is_written_as_on_windows() {
    const GUID: [u8; 16] = [0xE0, 0x85, 0x9F, 0xF2, 0xF9, 0x4F, 0x68, 0x10, 0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27, 0xB3, 0xD9];
    for ptr in [4, 8] {
        let mut p = Program::new(ptr);
        let (key, buffer) = (p.at(0x1000), p.at(0x2000));
        let mut rows = 0;
        for line in WINDOWS.lines().filter(|line| line.starts_with("to|")) {
            let words: Vec<&str> = line.split('|').collect();
            let pid = u32::from_str_radix(words[1], 16).unwrap();
            p.put(key, &[&GUID[..], &pid.to_le_bytes()].concat());
            p.put(buffer, &bytes(&[0x5555; 64]));
            let count: u32 = words[2].parse().unwrap();
            let hr = p.call("PSStringFromPropertyKey", &[key, buffer, count.into()]);
            let got: Vec<u16> = p.get(buffer, 128).chunks(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
            let used = got.iter().rposition(|&unit| unit != 0x5555).map_or(0, |last| last + 1);
            assert_eq!(hr, u32::from_str_radix(words[3], 16).unwrap(), "{ptr}: {line}");
            assert_eq!(used, words[4].parse::<usize>().unwrap(), "{ptr}: {line}");
            assert_eq!(got[..used], units(words[5]), "{ptr}: {line}");
            rows += 1;
        }
        assert!(rows > 20);
        assert_eq!(p.call("PSStringFromPropertyKey", &[key, 0, 0]), E_POINTER);
        assert_eq!(p.call("PSStringFromPropertyKey", &[key, 0, 60]), E_POINTER);
        assert_eq!(p.call("PSStringFromPropertyKey", &[0, buffer, 60]), 0x8007_007A);
    }
}
