//! IDCompositionDevice, DirectComposition's first interface (#3020): which
//! function makes which device, as `dcomp3020.c` printed it on Windows
//! Server 2025 and 2022 (run 52714193860), and its methods in its own
//! order. Qt Quick's Direct3D 11 backend asks for it to show a window with
//! alpha; refused, it drew Audacity's menus with a black frame.

use super::*;
use crate::win32::nt6::testing::{x64, Sparse};

const IID: u32 = 0x9000;
const OUT: u32 = 0x9100;

fn create(ctx: &ApiContext, m: &mut Sparse, name: &str, iid: &str) -> (u64, u32) {
    m.write_bytes(IID, &com::guid_bytes(iid)).unwrap();
    m.write_bytes(OUT, &[0x77; 8]).unwrap();
    let hr = super::super::call(ctx, m, name, &[0, u64::from(IID), u64::from(OUT)]).unwrap().wide.unwrap();
    (hr, get_ptr(m, OUT))
}

/// Method number `slot` of `this` through its vtable's names.
fn by_slot(ctx: &ApiContext, m: &mut Sparse, this: u32, slot: usize, args: &[u64]) -> u64 {
    let kind = object(ctx, this).unwrap().kind();
    let name = com::vtable_methods(kind)[slot];
    let mut all = vec![u64::from(this)];
    all.extend(args);
    let outcome = super::super::call(ctx, m, &format!("{}{name}", com::prefix(kind)), &all).unwrap();
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn each_function_makes_the_devices_windows_makes() {
    let (ctx, mut m) = x64();
    for (name, iid, made) in [
        ("DCompositionCreateDevice", com::IUNKNOWN, false),
        ("DCompositionCreateDevice", com::IDCOMPOSITIONDEVICE, true),
        ("DCompositionCreateDevice", com::IDCOMPOSITIONDEVICE2, false),
        ("DCompositionCreateDevice", com::IDCOMPOSITIONDESKTOPDEVICE, false),
        ("DCompositionCreateDevice2", com::IUNKNOWN, false),
        ("DCompositionCreateDevice2", com::IDCOMPOSITIONDEVICE, true),
        ("DCompositionCreateDevice2", com::IDCOMPOSITIONDEVICE2, false),
        ("DCompositionCreateDevice2", com::IDCOMPOSITIONDESKTOPDEVICE, true),
        ("DCompositionCreateDevice3", com::IDCOMPOSITIONDEVICE, true),
        ("DCompositionCreateDevice3", com::IDCOMPOSITIONDESKTOPDEVICE, true),
    ] {
        let (hr, device) = create(&ctx, &mut m, name, iid);
        assert_eq!((hr, device != 0), (if made { S_OK } else { E_NOINTERFACE }, made), "{name} {iid}");
    }
}

#[test]
fn the_first_device_answers_for_itself_and_not_for_the_second() {
    let (ctx, mut m) = x64();
    let (_, device) = create(&ctx, &mut m, "DCompositionCreateDevice", com::IDCOMPOSITIONDEVICE);
    for (iid, hr) in [(com::IUNKNOWN, S_OK), (com::IDCOMPOSITIONDEVICE, S_OK), (com::IDCOMPOSITIONDEVICE2, E_NOINTERFACE), (com::IDCOMPOSITIONDESKTOPDEVICE, E_NOINTERFACE)] {
        m.write_bytes(IID, &com::guid_bytes(iid)).unwrap();
        assert_eq!(by_slot(&ctx, &mut m, device, 0, &[u64::from(IID), u64::from(OUT)]), hr, "{iid}");
    }
}

#[test]
fn its_methods_come_in_the_order_of_its_own_interface() {
    // What Qt Quick calls, by the slot a program calls it through:
    // CreateTargetForHwnd 6 and CreateVisual 7 (the second device has
    // CreateVisual at 6 and CreateTargetForHwnd at 24).
    let (ctx, mut m) = x64();
    let hwnd = 0x1_2000;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, style: 0x9000_0000, visible: true, width: 8, height: 4, ..Default::default() });
    let (_, device) = create(&ctx, &mut m, "DCompositionCreateDevice", com::IDCOMPOSITIONDEVICE);
    assert_eq!(by_slot(&ctx, &mut m, device, 6, &[u64::from(hwnd), 1, u64::from(OUT)]), S_OK);
    let target = get_ptr(&mut m, OUT);
    assert!(matches!(object(&ctx, target), Some(Object::DcompTarget { hwnd: 0x1_2000, .. })));
    assert_eq!(by_slot(&ctx, &mut m, device, 7, &[u64::from(OUT)]), S_OK);
    let visual = get_ptr(&mut m, OUT);
    assert!(matches!(object(&ctx, visual), Some(Object::DcompVisual(_))));
    // CheckDeviceState, the last: valid.
    m.write_u32(OUT, 0x77).unwrap();
    assert_eq!(by_slot(&ctx, &mut m, device, 26, &[u64::from(OUT)]), S_OK);
    assert_eq!(m.read_u32(OUT), Some(1));
    // Commit, the first.
    assert_eq!(by_slot(&ctx, &mut m, device, 3, &[]), S_OK);
}
