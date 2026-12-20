//! What the registry's tests share: flat guest memory, callers of the functions, a drive and users.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// Guest memory for calling the registry functions: flat, from 0.
pub(super) struct Flat(pub(super) Vec<u8>);

impl GuestMemory for Flat {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
}

/// Call a registry function with strings at 0x100.. and out-values at 0x10.
pub(super) struct Calls {
    pub(super) token: Token,
    pub(super) memory: Flat,
}

pub(super) const OUT: u32 = 0x10;
pub(super) const NAME: u32 = 0x100;
pub(super) const VALUE: u32 = 0x200;
pub(super) const DATA: u32 = 0x300;

impl Calls {
    pub(super) fn new(token: Token) -> Self {
        set_current_user(&token.hkcu());
        Self { token, memory: Flat(vec![0; 0x1000]) }
    }
    pub(super) fn put(&mut self, at: u32, text: &str) {
        let _ = self.memory.write_bytes(at, &[text.as_bytes(), &[0]].concat());
    }
    pub(super) fn create(&mut self, root: u32, path: &str) -> Result<u32, u32> {
        self.put(NAME, path);
        let status = call(&mut self.memory, &self.token, "RegCreateKey", false, &[root, NAME, OUT]);
        if status == SUCCESS { Ok(self.memory.read_u32(OUT).unwrap()) } else { Err(status) }
    }
    pub(super) fn open(&mut self, root: u32, path: &str, access: u32) -> Result<u32, u32> {
        self.put(NAME, path);
        let status = call(&mut self.memory, &self.token, "RegOpenKeyEx", false, &[root, NAME, 0, access, OUT]);
        if status == SUCCESS { Ok(self.memory.read_u32(OUT).unwrap()) } else { Err(status) }
    }
    pub(super) fn set(&mut self, key: u32, value: &str, data: &str) -> u32 {
        self.put(VALUE, value);
        self.put(DATA, data);
        call(&mut self.memory, &self.token, "RegSetValueEx", false, &[key, VALUE, 0, REG_SZ, DATA, data.len() as u32 + 1])
    }
    pub(super) fn get(&mut self, key: u32, value: &str) -> Option<String> {
        self.put(VALUE, value);
        let _ = self.memory.write_u32(0x20, 0x80);
        let status = call(&mut self.memory, &self.token, "RegQueryValueEx", false, &[key, VALUE, 0, 0, 0x400, 0x20]);
        (status == SUCCESS).then(|| String::from_utf8_lossy(&read_cstr(&mut self.memory, 0x400)).into_owned())
    }
}

pub(super) fn drive(tag: &str) -> std::path::PathBuf {
    let root = crate::win32::crt::TestDir::drive(&format!("registry-{tag}")).kept();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    root
}

pub(super) fn user(rid: u32, elevated: bool) -> Token {
    Token::user("U", crate::win32::security::Sid::new(5, &[21, 1, 2, 3, rid]), true, &format!("C:\\Users\\U{rid}"), elevated)
}

pub(super) const HKCU: u32 = 0x8000_0001;
pub(super) const HKLM: u32 = 0x8000_0002;
pub(super) const HKU: u32 = 0x8000_0003;

/// [`Flat`] of a 64-bit process.
pub(super) struct Flat64(pub(super) Flat);

impl GuestMemory for Flat64 {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
}

/// [`Calls`] from a 64-bit process.
pub(super) struct Calls64 {
    pub(super) token: Token,
    pub(super) memory: Flat64,
}

impl Calls64 {
    pub(super) fn new(token: Token) -> Self {
        set_current_user(&token.hkcu());
        Self { token, memory: Flat64(Flat(vec![0; 0x1000])) }
    }
    pub(super) fn put(&mut self, at: u32, text: &str) {
        let _ = self.memory.write_bytes(at, &[text.as_bytes(), &[0]].concat());
    }
    pub(super) fn open(&mut self, root: u32, path: &str, access: u32) -> Result<u32, u32> {
        self.put(NAME, path);
        let status = call(&mut self.memory, &self.token, "RegOpenKeyEx", false, &[root, NAME, 0, access, OUT]);
        if status == SUCCESS { Ok(self.memory.read_u32(OUT).unwrap()) } else { Err(status) }
    }
    pub(super) fn create(&mut self, root: u32, path: &str, access: u32) -> Result<u32, u32> {
        self.put(NAME, path);
        let status = call(&mut self.memory, &self.token, "RegCreateKeyEx", false, &[root, NAME, 0, 0, 0, 0x20006 | access, 0, OUT, 0]);
        if status == SUCCESS { Ok(self.memory.read_u32(OUT).unwrap()) } else { Err(status) }
    }
    pub(super) fn set(&mut self, key: u32, value: &str, data: &str) -> u32 {
        self.put(VALUE, value);
        self.put(DATA, data);
        call(&mut self.memory, &self.token, "RegSetValueEx", false, &[key, VALUE, 0, REG_SZ, DATA, data.len() as u32 + 1])
    }
    pub(super) fn get(&mut self, key: u32, value: &str) -> Option<String> {
        self.put(VALUE, value);
        let _ = self.memory.write_u32(0x20, 0x80);
        let status = call(&mut self.memory, &self.token, "RegQueryValueEx", false, &[key, VALUE, 0, 0, 0x400, 0x20]);
        (status == SUCCESS).then(|| String::from_utf8_lossy(&read_cstr(&mut self.memory, 0x400)).into_owned())
    }
}
