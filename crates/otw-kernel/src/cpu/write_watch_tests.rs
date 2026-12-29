//! `GuestMemory`'s watched memory on the emulator (#2571): what system
//! calls write, map and give up for the program is noted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::memory::GuestMemory;

const LOW: u64 = 0x80_0000;
const HIGH: u64 = 0x2_0070_0000;

#[test]
fn system_calls_writes_are_written_pages() {
    let process = ProcessShared::new(true);
    process.space.keep_data_from_running();
    let mut uc = thread_cpu(true).unwrap();
    assert!(process.space.install_dep(&mut uc).unwrap().is_some());
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let mut guest = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
    assert!(guest.map_exact(LOW as u32, 0x10000));
    assert!(guest.watch_writes(LOW, 0x10000));
    guest.write_bytes(LOW as u32 + 0x0FFF, &[1, 2]).unwrap();
    guest.write_u32(LOW as u32 + 0x3000, 7).unwrap();
    guest.write_bytes_at(LOW + 0x5000, &[1]).unwrap();
    assert_eq!(guest.compare_exchange_u32(LOW as u32 + 0x7000, 0, 1), Some(Ok(0)));
    let pages = |guest: &mut UnicornGuestMemory<'_, '_, '_, '_>, base: u64, reset| -> Vec<u64> {
        guest.written_pages(base, 0x10000, usize::MAX, reset).iter().map(|page| (page - base) / 0x1000).collect()
    };
    assert_eq!(pages(&mut guest, LOW, false), [0, 1, 3, 5, 7]);
    // Given up, unless its protection was changed since it was written.
    guest.protection_changed(LOW + 0x3000, 0x1000);
    assert!(guest.discard_at(LOW + 0x3000, 0x3000));
    assert_eq!(pages(&mut guest, LOW, true), [0, 1, 3, 7]);
    assert!(pages(&mut guest, LOW, false).is_empty());
    guest.end_watch(LOW);
    guest.write_u32(LOW as u32, 7).unwrap();
    assert!(pages(&mut guest, LOW, false).is_empty());

    // Above 4 GiB, seen through its window below too.
    assert!(guest.watch_writes(HIGH, 0x2_0000_0000));
    assert!(guest.map_exact(HIGH as u32, 0x10000));
    assert!(guest.map_shared(HIGH, 0x10000, Some(HIGH as u32)));
    guest.write_u32(HIGH as u32 + 0x2000, 7).unwrap();
    guest.write_bytes_at(HIGH + 0x4000, &[1]).unwrap();
    assert_eq!(pages(&mut guest, HIGH, true), [2, 4]);
    assert!(guest.unmap_shared(HIGH));
    process.space.detach(cursor);
}
