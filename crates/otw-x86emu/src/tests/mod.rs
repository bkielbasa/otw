//! The interpreter's tests: hand-written ones (`pure`, no Unicorn) and
//! the differential ones against Unicorn (`diff`, feature `emulator`).

use std::collections::BTreeMap;
use std::vec::Vec;

use crate::{Access, Fault, Memory};

mod canon64;
mod ext_long;
mod ext_sse;
mod ext_x87;
mod pure;
mod pure64;
mod pure_ops;

#[cfg(feature = "emulator")]
mod diff;

pub(crate) const PAGE: u64 = 0x1000;
pub(crate) const R: u8 = 1;
pub(crate) const W: u8 = 2;
pub(crate) const X: u8 = 4;

/// Pages with permissions, as a test's address space.
#[derive(Clone, Default)]
pub(crate) struct TestMemory {
    pages: BTreeMap<u64, (Vec<u8>, u8)>,
    /// `lock_begin` calls not yet ended, and how many there were.
    pub locked: u32,
    pub locks: u32,
}

impl TestMemory {
    pub fn map(&mut self, at: u64, len: u64, perms: u8) {
        let mut page = at & !(PAGE - 1);
        while page < at + len {
            self.pages.insert(page, (std::vec![0; PAGE as usize], perms));
            page += PAGE;
        }
    }

    /// Writes bytes whatever the permissions (setting a test up).
    pub fn poke(&mut self, at: u64, data: &[u8]) {
        let mut done = 0;
        while done < data.len() {
            let a = at + done as u64;
            let off = (a & (PAGE - 1)) as usize;
            let n = (data.len() - done).min(PAGE as usize - off);
            let page = self.pages.get_mut(&(a & !(PAGE - 1))).expect("poke: page mapped");
            page.0[off..off + n].copy_from_slice(&data[done..done + n]);
            done += n;
        }
    }

    /// Bytes at `at` (zeros where nothing is mapped).
    pub fn peek(&self, at: u64, len: usize) -> Vec<u8> {
        let mut out = std::vec![0; len];
        let mut done = 0;
        while done < len {
            let a = at + done as u64;
            let off = (a & (PAGE - 1)) as usize;
            let n = (len - done).min(PAGE as usize - off);
            if let Some(page) = self.pages.get(&(a & !(PAGE - 1))) {
                out[done..done + n].copy_from_slice(&page.0[off..off + n]);
            }
            done += n;
        }
        out
    }

    /// The first address of `at..at + len` whose page lacks `perm`.
    fn check(&self, at: u64, len: usize, perm: u8) -> Option<u64> {
        // (64-bit addresses may end at or wrap past 2^64.)
        let end = at.saturating_add(len as u64);
        let mut page = at & !(PAGE - 1);
        while page < end {
            match self.pages.get(&page) {
                Some((_, p)) if p & perm != 0 => {}
                _ => return Some(page.max(at)),
            }
            match page.checked_add(PAGE) {
                Some(next) => page = next,
                None => break,
            }
        }
        None
    }
}

impl Memory for TestMemory {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        if let Some(bad) = self.check(address, buf.len(), R) {
            return Err(Fault { address: bad, access: Access::Read });
        }
        buf.copy_from_slice(&self.peek(address, buf.len()));
        Ok(())
    }

    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        if let Some(bad) = self.check(address, data.len(), W) {
            return Err(Fault { address: bad, access: Access::Write });
        }
        self.poke(address, data);
        Ok(())
    }

    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let mut n = 0;
        while n < buf.len() {
            let a = address + n as u64;
            let page = a & !(PAGE - 1);
            match self.pages.get(&page) {
                Some((data, p)) if p & X != 0 => {
                    let off = (a - page) as usize;
                    let k = (buf.len() - n).min(PAGE as usize - off);
                    buf[n..n + k].copy_from_slice(&data[off..off + k]);
                    n += k;
                }
                _ => break,
            }
        }
        if n == 0 {
            return Err(Fault { address, access: Access::Execute });
        }
        Ok(n)
    }

    fn lock_begin(&mut self) {
        self.locked += 1;
        self.locks += 1;
    }

    fn lock_end(&mut self) {
        self.locked -= 1;
    }
}
