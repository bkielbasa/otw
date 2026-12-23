//! A 64-bit program's IIDs, formats, keys, out pointers and notification clients above 4 GiB reach WASAPI whole (#1689).

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;
use crate::win32::nt6::testing::High;

/// The program's heap above 4 GiB; the low half of its addresses is
/// nothing of OTW's (and must stay untouched).
const H: u64 = 0x2_F000_0000;
const OUT: u64 = H + 0x100;
const IIDS: u64 = H + 0x1000;
const FORMAT: u64 = H + 0x2000;
const KEY: u64 = H + 0x3000;
const VALUE: u64 = H + 0x3100;
/// The program's IMMNotificationClient, its vtable, and its methods'
/// code at METHODS + 16n, all above 4 GiB.
const LISTENER: u64 = H + 0x4000;
const METHODS: u64 = 0x3_1000_0000;

/// `name` called as a 64-bit program makes the call.
fn call(ctx: &ApiContext, m: &mut High, kind: Kind, method: &str, args: &[u64]) -> u32 {
    let name = format!("{}{method}", prefix(kind));
    let outcome = crate::win32::x64::call(ctx, m, "OLE32.dll", &ImportName::ByName(name.clone().into()), &Args::new(args.to_vec(), true), 0);
    outcome.unwrap_or_else(|| panic!("{name}: not handled")).value
}

fn iid(m: &mut High, slot: u64, text: &str) -> u64 {
    let at = IIDS + 16 * slot;
    let _ = m.write_bytes_at(at, &guid(text));
    at
}

fn u32_at(m: &mut High, at: u64) -> u32 {
    u32::from_le_bytes(m.read_bytes_at(at, 4).unwrap().try_into().unwrap())
}

#[test]
fn a_64_bit_programs_pointers_and_notification_client_above_4_gib_are_used_whole() {
    let _mixer = crate::win32::audio::TEST_MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    mixer::with(|m| {
        use crate::audio::outputs::{Kind as Out, Output};
        m.attach_hardware("test");
        m.outputs = crate::audio::outputs::Outputs::new();
        m.set_master(1.0, false);
        m.add_output(Output::new("hda:0:14", "Speakers", "HD Audio", Out::Speakers, true));
        m.add_output(Output::new("hda:0:21", "Headphones", "HD Audio", Out::Headphones, false));
    });
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().delivering = true;
    let mut m = High::new();
    assert_eq!(create(&ctx, &mut m, &guid(IID_ENUMERATOR), 0x100), S_OK);
    let enumerator = read_ptr(&mut m, 0x100);
    // The device, its client (IID and out pointer above 4 GiB), each
    // object's pointer written whole.
    let _ = m.write_bytes_at(OUT, &[0xAA; 8]);
    assert_eq!(call(&ctx, &mut m, Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, 0, 0, OUT]), S_OK);
    let device = read_ptr(&mut m, OUT);
    assert!(device != 0 && device < 1 << 32, "the device, 8 bytes: {device:#x}");
    let audio_client = iid(&mut m, 0, IID_AUDIO_CLIENT);
    let _ = m.write_bytes_at(OUT + 8, &[0xAA; 8]);
    assert_eq!(call(&ctx, &mut m, Kind::Device, "Activate", &[device, audio_client, 1, 0, OUT + 8]), S_OK);
    let client = read_ptr(&mut m, OUT + 8);
    assert!(client != 0 && client < 1 << 32, "{client:#x}");
    // Initialize with its format above 4 GiB: the REFERENCE_TIMEs one
    // argument each, the format after them whole.
    assert_eq!(call(&ctx, &mut m, Kind::Client, "GetMixFormat", &[client, OUT + 16]), S_OK);
    let mix = read_ptr(&mut m, OUT + 16);
    let bytes = m.read_bytes_at(mix, 40).unwrap();
    let _ = m.write_bytes_at(FORMAT, &bytes);
    assert_eq!(call(&ctx, &mut m, Kind::Client, "Initialize", &[client, 0, 0, 1_000_000, 0, FORMAT, 0]), S_OK);
    assert_eq!(call(&ctx, &mut m, Kind::Client, "GetBufferSize", &[client, OUT + 24]), S_OK);
    assert!(u32_at(&mut m, OUT + 24) >= 4800, "a buffer of 100 ms or more");
    assert_eq!(call(&ctx, &mut m, Kind::Client, "GetDevicePeriod", &[client, OUT + 32, OUT + 40]), S_OK);
    assert_eq!((read_ptr(&mut m, OUT + 32), read_ptr(&mut m, OUT + 40)), (DEFAULT_PERIOD, MINIMUM_PERIOD));
    let render = iid(&mut m, 1, IID_RENDER_CLIENT);
    assert_eq!(call(&ctx, &mut m, Kind::Client, "GetService", &[client, render, OUT + 48]), S_OK);
    assert!(read_ptr(&mut m, OUT + 48) >> 32 == 0 && read_ptr(&mut m, OUT + 48) != 0);
    // The property store: the key read and the PROPVARIANT written at
    // whole addresses, its string pointer 8 bytes.
    assert_eq!(call(&ctx, &mut m, Kind::Device, "OpenPropertyStore", &[device, 0, OUT + 56]), S_OK);
    let store = read_ptr(&mut m, OUT + 56);
    let _ = m.write_bytes_at(KEY, &guid(FRIENDLY_NAME));
    let _ = m.write_bytes_at(KEY + 16, &14u32.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, Kind::Properties, "GetValue", &[store, KEY, VALUE]), S_OK);
    assert_eq!(m.read_bytes_at(VALUE, 2), Some(vec![31, 0]), "VT_LPWSTR");
    let name = read_ptr(&mut m, VALUE + 8);
    assert!(!crate::win32::nt6::typeinfo::wide_at(&mut m, name).is_empty());
    assert_eq!(m.read_bytes(H as u32, 0x4000), Some(vec![0; 0x4000]), "nothing at the low halves");
    // The program's IMMNotificationClient above 4 GiB: kept whole, its
    // methods found through its whole vtable and called with it whole.
    let methods: Vec<u64> = (0..8).map(|n| METHODS + 16 * n).collect();
    m.object(LISTENER, LISTENER + 0x100, &methods);
    assert_eq!(call(&ctx, &mut m, Kind::Enumerator, "RegisterEndpointNotificationCallback", &[enumerator, LISTENER]), S_OK);
    assert_eq!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().listeners.clients, [LISTENER]);
    mixer::with(|m| m.plug("hda:0:21", true));
    tell_listeners(&ctx, &mut m);
    let calls: Vec<(u64, Vec<u64>)> = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<crate::win32::audio::State>();
        let mut calls: Vec<(u64, Vec<u64>)> = state.callbacks.remove(&NOTIFY_TOKEN).map(|c| c.queue.into_iter().collect()).unwrap_or_default();
        for notice in state.notices.drain(..) {
            if let crate::win32::audio::Notice::Function { function, args } = notice {
                calls.push((function, args.to_vec()));
            }
        }
        calls
    };
    assert!(!calls.is_empty());
    assert_eq!(calls[0].0, METHODS + 16 * 3, "OnDeviceStateChanged, at its whole address");
    assert!(calls.iter().all(|(_, args)| args[0] == LISTENER), "{calls:x?}");
    assert_eq!(call(&ctx, &mut m, Kind::Enumerator, "UnregisterEndpointNotificationCallback", &[enumerator, LISTENER]), S_OK);
    mixer::with(|m| m.outputs = crate::audio::outputs::Outputs::new());
}
