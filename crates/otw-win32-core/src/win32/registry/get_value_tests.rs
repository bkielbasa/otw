//! RegGetValueA as `ea2694.c reg` calls it, against what Windows printed
//! (the `regA-` lines of `testdata/ea2694-windows.txt`, #2694).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::testing::{drive, user, HKCU};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/ea2694-windows.txt");
const PATH: u32 = 0x4000;
const NAME: u32 = 0x4100;
const DATA: u32 = 0x4200;
const OUT: u32 = 0x4300;
const TYPE: u32 = 0x4310;
const SIZE: u32 = 0x4318;
const ANY: u64 = 0xFFFF;

struct Me {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
}

impl Me {
    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let args = if self.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        SystemCalls::call(&self.ctx, &mut self.m, "ADVAPI32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    fn text(&mut self, at: u32, text: Option<&str>) -> u64 {
        let Some(text) = text else { return 0 };
        self.m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
        u64::from(at)
    }

    /// RegSetValueExW of the value `name` ("": the default one).
    fn set(&mut self, key: u64, name: &str, kind: u64, data: &[u8]) {
        self.m.write_bytes(NAME, &wide(name)).unwrap();
        self.m.write_bytes(DATA, data).unwrap();
        assert_eq!(self.call("RegSetValueExW", &[key, u64::from(NAME), 0, kind, u64::from(DATA), data.len() as u64]), 0);
    }

    /// The probe's line, of the data only what its size says is there.
    fn get(&mut self, case: &str, key: u64, sub: Option<&str>, name: Option<&str>, flags: u64, room: u32) -> String {
        let (sub, name) = (self.text(PATH, sub), self.text(NAME, name));
        self.m.write_bytes(DATA, &[0xCC; 128]).unwrap();
        self.m.write_u32(TYPE, 0xAA).unwrap();
        self.m.write_u32(SIZE, room).unwrap();
        let ret = self.call("RegGetValueA", &[key, sub, name, flags, u64::from(TYPE), u64::from(DATA), u64::from(SIZE)]);
        let size = self.m.read_u32(SIZE).unwrap();
        let data: String = self.m.read_bytes(DATA, size.min(40) as usize).unwrap().iter().map(|b| format!("{b:02x}")).collect();
        format!("regA-{case} ret={ret} type=0x{:x} size={size} data={data}", self.m.read_u32(TYPE).unwrap())
    }
}

/// UTF-16 with its end.
fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// The kept lines, their data cut to its size (past it is what Windows'
/// conversion left in the buffer).
fn windows() -> Vec<String> {
    WINDOWS
        .lines()
        .filter(|line| line.starts_with("regA-"))
        .map(|line| {
            let (head, data) = line.split_once(" data=").unwrap();
            let size: usize = head.rsplit_once("size=").unwrap().1.parse().unwrap();
            format!("{head} data={}", &data[..2 * size.min(40)])
        })
        .collect()
}

#[test]
fn reg_get_value_a_reads_values_in_the_code_page_as_on_windows() {
    for is_64 in [false, true] {
        let _root = drive(&format!("get2694-{is_64}"));
        let token = user(1000, false);
        super::set_current_user(&token.hkcu());
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = is_64;
            shared.token = token;
        }
        let mut me = Me { ctx, m: Sparse::new(if is_64 { 8 } else { 4 }), wide: is_64 };
        let root = u64::from(HKCU);
        let path = me.text(PATH, Some("Software\\otw2694"));
        assert_eq!(me.call("RegCreateKeyExA", &[root, path, 0, 0, 0, 0xF_003F, 0, u64::from(OUT), 0]), 0);
        let key = u64::from(me.m.read_u32(OUT).unwrap());
        me.set(key, "", 1, &wide("dflt"));
        me.set(key, "s", 1, &wide("hello"));
        me.set(key, "o", 1, &wide("\u{e4}\u{416}"));
        me.set(key, "d", 4, &0x0102_0304u32.to_le_bytes());
        me.set(key, "b", 3, &[4, 3, 2]);
        let lines = vec![
            me.get("string", root, Some("Software\\otw2694"), Some("s"), ANY, 128),
            me.get("string-key", key, None, Some("s"), 2, 128),
            me.get("default", key, None, None, ANY, 128),
            me.get("other-letters", key, None, Some("o"), ANY, 128),
            me.get("dword", key, None, Some("d"), 0x10, 128),
            me.get("dword-small", key, None, Some("d"), 0x10, 2),
            me.get("binary", key, None, Some("b"), ANY, 128),
            me.get("missing-key", key, Some("nosuch"), Some("s"), ANY, 128),
        ];
        assert_eq!(lines, windows(), "64-bit {is_64}");
    }
}
