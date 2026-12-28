//! WSAEnumNameSpaceProvidersA and W (#2265): `ws2265.c ns-*` replayed
//! against what Windows printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::ws2265_tests::{both, windows, Probe, BUF, LENGTH};
use crate::win32::GuestMemory;

/// NS_NLA's provider's GUID (the probe's `ns-a-15`: its line is not kept,
/// the length of its name differs between the two servers).
const NLA: &str = "3a244266a83ba64abaa52e0bd71fdd83";

#[test]
fn the_name_spaces_are_named() {
    both(|x64| {
        for (w, name) in [("a", "WSAEnumNameSpaceProvidersA"), ("w", "WSAEnumNameSpaceProvidersW")] {
            let mut p = Probe::listening(x64);
            p.m.write_u32(LENGTH, 0);
            let ret = p.ws2(name, &[LENGTH, 0]) as i32;
            let needed = p.m.read_u32(LENGTH).unwrap();
            let line = format!("ns-{w}-query ret={ret} wsa={} needed={}", p.error(), if needed != 0 { "set" } else { "0" });
            assert_eq!(line, windows(&format!("ns-{w}-query"), x64));

            p.m.write_u32(LENGTH, needed - 1);
            let ret = p.ws2(name, &[LENGTH, BUF]) as i32;
            let same = u32::from(p.m.read_u32(LENGTH) == Some(needed));
            assert_eq!(format!("ns-{w}-short ret={ret} wsa={} same={same}", p.error()), windows(&format!("ns-{w}-short"), x64));

            // Exactly enough, and more: the length is left.
            for room in [needed, 1024] {
                p.m.write_u32(LENGTH, room);
                assert_eq!((p.ws2(name, &[LENGTH, BUF]), p.m.read_u32(LENGTH)), (2, Some(room)));
            }
            let size = p.ptr();
            let entry = if x64 { 40 } else { 32 };
            for (index, space) in [12, 15].into_iter().enumerate() {
                let at = BUF + index as u32 * entry;
                assert_eq!(p.m.read_u32(at + 16), Some(space));
                let guid: String = p.m.read_bytes(at, 16).unwrap().iter().map(|b| format!("{b:02x}")).collect();
                let (active, version) = (p.m.read_u32(at + 20).unwrap(), p.m.read_u32(at + 24).unwrap());
                let text = p.m.read_ptr(at + entry - size).unwrap() as u32;
                let unit = if w == "w" { 2 } else { 1 };
                let chars = (0..).take_while(|i| p.m.read_bytes(text + i * unit, unit as usize).unwrap() != vec![0; unit as usize]).count();
                assert!(text >= BUF + 2 * entry && text < BUF + needed);
                if space == 12 {
                    let line = format!("ns-{w}-12 active={active} version={version} chars={chars} first=- guid={guid}");
                    assert_eq!(line, windows(&format!("ns-{w}-12"), x64));
                } else {
                    assert_eq!((active, version, guid.as_str()), (1, 0, NLA));
                    assert!(chars > 0);
                }
            }
            p.say(&format!("ns-{w}-nolength"), name, &[0, BUF]);
        }
        let mut p = Probe::new(x64);
        p.say("no-namespaces", "WSAEnumNameSpaceProvidersW", &[LENGTH, 0]);
    });
}
