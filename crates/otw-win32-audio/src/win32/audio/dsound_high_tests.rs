//! A 64-bit program's GUIDs, descriptions, formats, notification arrays and out pointers above 4 GiB reach DirectSound whole (#1689).

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;
use crate::win32::nt6::testing::High;

/// The program's heap above 4 GiB; the low half of its addresses is
/// nothing of OTW's (and must stay untouched).
const H: u64 = 0x2_F000_0000;
const OUT: u64 = H + 0x100;
const CAPS: u64 = H + 0x400;
const DESC: u64 = H + 0x1000;
const FORMAT: u64 = H + 0x1100;
const GUIDS: u64 = H + 0x2000;
const POSITIONS: u64 = H + 0x3000;

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u32 {
    let outcome = crate::win32::x64::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    outcome.unwrap_or_else(|| panic!("{name}: not handled")).value
}

fn method(ctx: &ApiContext, m: &mut High, kind: Kind, name: &str, args: &[u64]) -> u32 {
    call(ctx, m, "OLE32.dll", &format!("{}{name}", prefix(kind)), args)
}

fn u32_at(m: &mut High, at: u64) -> u32 {
    u32::from_le_bytes(m.read_bytes_at(at, 4).unwrap().try_into().unwrap())
}

#[test]
fn a_64_bit_programs_pointers_above_4_gib_are_used_whole() {
    let _mixer = crate::win32::audio::TEST_MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    mixer::with(|m| m.attach_hardware("test"));
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    // DirectSoundCreate8(&DSDEVID_DefaultPlayback, &device, NULL): the GUID
    // read and the device written at whole addresses.
    let _ = m.write_bytes_at(GUIDS, &guid(DEFAULT_PLAYBACK));
    let _ = m.write_bytes_at(OUT, &[0xAA; 8]);
    assert_eq!(call(&ctx, &mut m, "dsound.dll", "DirectSoundCreate8", &[GUIDS, OUT, 0]), DS_OK);
    let device = read_ptr(&mut m, OUT);
    assert!(device != 0 && device >> 32 == 0, "the device, all 8 bytes: {device:#x}");
    // GetDeviceID(source, &destination), both above 4 GiB.
    assert_eq!(call(&ctx, &mut m, "dsound.dll", "GetDeviceID", &[GUIDS, GUIDS + 16]), DS_OK);
    assert_eq!(m.read_bytes_at(GUIDS + 16, 16), Some(guid(DEVICE_GUID).to_vec()));
    assert_eq!(method(&ctx, &mut m, Kind::Sound, "SetCooperativeLevel", &[device, 0x1234, u64::from(DSSCL_PRIORITY)]), DS_OK);
    assert_eq!(method(&ctx, &mut m, Kind::Sound, "GetCaps", &[device, CAPS]), DS_OK);
    assert_eq!(u32_at(&mut m, CAPS), 96, "DSCAPS at the whole address");
    // CreateSoundBuffer(&desc, &buffer, NULL): the description, its
    // format pointer (8 bytes at +16) and the format above 4 GiB.
    let mut format = vec![1u8, 0, 1, 0];
    format.extend_from_slice(&22_050u32.to_le_bytes());
    format.extend_from_slice(&44_100u32.to_le_bytes());
    format.extend_from_slice(&[2, 0, 16, 0, 0, 0]);
    let _ = m.write_bytes_at(FORMAT, &format);
    let _ = m.write_bytes_at(DESC, &[0; 40]);
    let _ = m.write_bytes_at(DESC, &40u32.to_le_bytes());
    let _ = m.write_bytes_at(DESC + 4, &(DSBCAPS_CTRLVOLUME).to_le_bytes());
    let _ = m.write_bytes_at(DESC + 8, &4096u32.to_le_bytes());
    let _ = m.write_bytes_at(DESC + 16, &FORMAT.to_le_bytes());
    let _ = m.write_bytes_at(OUT + 8, &[0xAA; 8]);
    assert_eq!(method(&ctx, &mut m, Kind::Sound, "CreateSoundBuffer", &[device, DESC, OUT + 8, 0]), DS_OK);
    let buffer = read_ptr(&mut m, OUT + 8);
    assert!(buffer != 0 && buffer >> 32 == 0, "{buffer:#x}");
    // Lock's four outs above 4 GiB: the pointers 8 bytes, the counts 4.
    let _ = m.write_bytes_at(OUT + 16, &[0xAA; 32]);
    assert_eq!(method(&ctx, &mut m, Kind::Buffer, "Lock", &[buffer, 4000, 200, OUT + 16, OUT + 24, OUT + 32, OUT + 40, 0]), DS_OK);
    let first = read_ptr(&mut m, OUT + 16);
    assert!(first != 0 && first >> 32 == 0, "{first:#x}");
    assert_eq!((u32_at(&mut m, OUT + 24), read_ptr(&mut m, OUT + 32), u32_at(&mut m, OUT + 40)), (96, first - 4000, 104));
    // GetFormat, GetVolume and GetStatus write above 4 GiB.
    assert_eq!(method(&ctx, &mut m, Kind::Buffer, "GetFormat", &[buffer, OUT + 48, 18, OUT + 72]), DS_OK);
    assert_eq!(m.read_bytes_at(OUT + 48, 16), Some(format[..16].to_vec()));
    assert_eq!(u32_at(&mut m, OUT + 72), 18);
    assert_eq!(method(&ctx, &mut m, Kind::Buffer, "GetVolume", &[buffer, OUT + 80]), DS_OK);
    assert_eq!(u32_at(&mut m, OUT + 80), 0);
    // IDirectSoundNotify asked for with the IID and out above 4 GiB, its
    // DSBPOSITIONNOTIFY array (16 bytes each) above 4 GiB.
    let _ = m.write_bytes_at(GUIDS + 32, &guid(IID_NOTIFY));
    assert_eq!(method(&ctx, &mut m, Kind::Buffer, "QueryInterface", &[buffer, GUIDS + 32, OUT + 88]), DS_OK);
    let notify = read_ptr(&mut m, OUT + 88);
    assert!(notify != 0 && notify >> 32 == 0);
    let _ = m.write_bytes_at(POSITIONS, &[0; 32]);
    let _ = m.write_bytes_at(POSITIONS, &100u32.to_le_bytes());
    let _ = m.write_bytes_at(POSITIONS + 8, &0x44u32.to_le_bytes());
    let _ = m.write_bytes_at(POSITIONS + 16, &DSBPN_OFFSETSTOP.to_le_bytes());
    let _ = m.write_bytes_at(POSITIONS + 24, &0x48u32.to_le_bytes());
    assert_eq!(method(&ctx, &mut m, Kind::Notify, "SetNotificationPositions", &[notify, 2, POSITIONS]), DS_OK);
    let kept = buffer_of(&ctx, buffer as u32).notifications;
    assert_eq!(kept, [(100, 0x44), (DSBPN_OFFSETSTOP, 0x48)]);
    assert_eq!(m.read_bytes(H as u32, 0x4000), Some(vec![0; 0x4000]), "nothing at the low halves");
    for object in [notify, buffer, device] {
        method(&ctx, &mut m, Kind::Sound, "Release", &[object]);
    }
}

fn buffer_of(ctx: &ApiContext, object: u32) -> Buffer {
    buffer(ctx, object).expect("a buffer")
}
