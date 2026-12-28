//! WSAProviderConfigChange (#2265): `ws2265.c pcc-*` replayed against
//! what Windows printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::ws2265_tests::{both, windows, Probe, BUF, LENGTH};
use crate::win32::GuestMemory;

/// The OVERLAPPED.
const O: u32 = 0x6800;
const CHANGE: &str = "WSAProviderConfigChange";

impl Probe {
    fn k32(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("KERNEL32.dll", name, args)
    }

    fn unset(&mut self, event: u32) {
        self.m.write_bytes(O, &[0; 32]);
        let at = O + 2 * self.ptr() + 8;
        self.m.write_ptr(at, u64::from(event));
    }

    /// `Internal` (the probe's %lx) and whether `event` is set.
    fn ended(&mut self, event: u32) -> (u32, u32) {
        (self.m.read_u32(O).unwrap(), u32::from(self.k32("WaitForSingleObject", &[event, 0]) == 0))
    }
}

#[test]
fn a_provider_change_is_waited_for_until_cancelled_or_closed() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let event = p.k32("CreateEventW", &[0, 1, 1, 0]);
        p.unset(event);
        p.say("pcc-null", CHANGE, &[0, 0, 0]);
        p.m.write_ptr(BUF, 0x7FFF_FFF0);
        p.say("pcc-bad", CHANGE, &[BUF, O, 0]);

        p.m.write_ptr(BUF, 0);
        let ret = p.ws2(CHANGE, &[BUF, 0, 0]);
        let handle = p.m.read_ptr(BUF).unwrap() as u32;
        let (info, kind) = (p.k32("GetHandleInformation", &[handle, LENGTH]), p.k32("GetFileType", &[handle]));
        let line = format!("pcc-first ret={ret} wsa=0 handle={} info={info} type={kind}", if handle != 0 { "set" } else { "none" });
        assert_eq!(line, windows("pcc-first", x64));

        p.say("pcc-second", CHANGE, &[BUF, O, 0]);
        let (internal, set) = p.ended(event);
        assert_eq!((internal, set, p.k32("WaitForSingleObject", &[handle, 0])), (0x103, 0, 258));
        let ret = p.k32("CancelIo", &[handle]);
        let (internal, set) = p.ended(event);
        assert_eq!(format!("pcc-cancel ret={ret} gle=0 internal={internal:x} event={set}"), windows("pcc-cancel", x64));

        p.unset(event);
        p.say("pcc-third", CHANGE, &[BUF, O, 0]);
        let ret = p.k32("CloseHandle", &[handle]);
        let (internal, set) = p.ended(event);
        assert_eq!(format!("pcc-close ret={ret} internal={internal:x} info=0 event={set}"), windows("pcc-close", x64));
        assert_eq!(p.ws2(CHANGE, &[BUF, O, 0]), u32::MAX, "closed");
        assert_eq!(p.error(), 6);
    });
}

#[test]
fn the_first_call_leaves_its_overlapped_alone() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let event = p.k32("CreateEventW", &[0, 1, 1, 0]);
        p.unset(event);
        p.m.write_ptr(BUF, 0);
        p.say("pcc-first-overlapped", CHANGE, &[BUF, O, 0]);
        assert_ne!(p.m.read_ptr(BUF), Some(0));
        assert_eq!(p.ended(event), (0, 1));

        let mut p = Probe::new(x64);
        p.say("no-configchange", CHANGE, &[BUF, 0, 0]);
    });
}
