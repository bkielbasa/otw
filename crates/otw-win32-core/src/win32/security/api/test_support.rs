//! What the tests of the security functions share: a user's token, sparse guest memory, text and SIDs put into it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

pub(super) fn alice(elevated: bool) -> Token {
    Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), true, "C:\\Users\\Alice", elevated)
}

#[derive(Default)]
pub(super) struct Sparse(std::collections::BTreeMap<u32, u8>);
impl GuestMemory for Sparse {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.0.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
}

pub(super) fn wide_at(m: &mut Sparse, at: u32, text: &str) {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes(at, &units).unwrap();
}

pub(super) fn sid_at(m: &mut Sparse, at: u32) -> Sid {
    read_sid(m, at).expect("a SID")
}
