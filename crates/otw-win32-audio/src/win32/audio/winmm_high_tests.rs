//! WINMM's waveOut, waveIn and PlaySound take a 64-bit program's pointers
//! whole (#2028): the &handle, WAVEFORMATEX, WAVEHDR (and the buffer its
//! lpData points at), MMTIME, caps, error text, volume and ID outs, and
//! PlaySound's sound. Each call is made as the program makes it, every
//! pointer at 0x8_0000_0000 and up; a buffer done comes back to the
//! program's window with its WAVEHDR whole; nothing is written in the low
//! 64 KiB.

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;
const OUT: u64 = HEAP + 0x100;
const FORMAT: u64 = HEAP + 0x800;
const HDR: u64 = HEAP + 0x1000;
const DATA: u64 = HEAP + 0x2000;
const HWND: u64 = 0x1234;

/// The system's mixer and recorder, for one test at a time.
fn lock() -> std::sync::MutexGuard<'static, ()> {
    let guard = crate::win32::audio::TEST_MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    mixer::with(|m| {
        m.attach_hardware("test");
        m.outputs = crate::audio::outputs::Outputs::new();
        m.set_master(1.0, false);
    });
    crate::audio::input::with(|r| {
        r.set_level(1.0, false);
        r.attach_hardware("test");
    });
    guard
}

/// A 64-bit process whose notices wait (`delivering`) to be looked at.
fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().delivering = true;
    (ctx, High::new())
}

fn winmm(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let outcome = SystemCalls::call(ctx, m, "WINMM.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    outcome.unwrap_or_else(|| panic!("{name} not handled")).value
}

/// A WAVEFORMATEX for 16-bit mono PCM at 48 kHz, at FORMAT.
fn format(m: &mut High) {
    let mut bytes = vec![1, 0, 1, 0];
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&96_000u32.to_le_bytes());
    bytes.extend_from_slice(&[2, 0, 16, 0, 0, 0]);
    m.write_bytes_at(FORMAT, &bytes).unwrap();
}

/// A WAVEHDR (x64: lpData, dwBufferLength, dwBytesRecorded, dwUser,
/// dwFlags at 24) at `at` for `length` bytes at `data`.
fn header(m: &mut High, at: u64, data: u64, length: u32) {
    m.write_bytes_at(at, &[0; 48]).unwrap();
    m.write_u64_at(at, data).unwrap();
    m.write_u32_at(at + 8, length).unwrap();
}

fn flags(m: &mut High, at: u64) -> u32 {
    m.read_u32_at(at + 24).unwrap()
}

fn notices(ctx: &ApiContext) -> Vec<Notice> {
    std::mem::take(&mut ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().notices)
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn wave_out_takes_its_handle_format_header_buffer_and_outs_whole() {
    let _lock = lock();
    let (ctx, mut m) = x64();
    // The caps and the error texts.
    assert_eq!(winmm(&ctx, &mut m, "waveOutGetDevCapsW", &[0, OUT + 0x40, 84]), 0);
    assert_eq!(m.read_bytes_at(OUT + 0x48, 4).unwrap(), [b'S', 0, b'p', 0]);
    assert_eq!(winmm(&ctx, &mut m, "waveOutGetDevCapsA", &[0, OUT + 0x40, 52]), 0);
    assert_eq!(m.read_bytes_at(OUT + 0x48, 8).unwrap(), b"Speakers".to_vec());
    assert_eq!(winmm(&ctx, &mut m, "waveOutGetErrorTextA", &[u64::from(MMSYSERR_INVALHANDLE), OUT + 0x200, 64]), 0);
    assert_eq!(m.read_bytes_at(OUT + 0x200, 13).unwrap(), b"The specified".to_vec());
    assert_eq!(winmm(&ctx, &mut m, "waveOutGetErrorTextW", &[u64::from(MMSYSERR_INVALHANDLE), OUT + 0x280, 64]), 0);
    assert_eq!(m.read_bytes_at(OUT + 0x280, 4).unwrap(), [b'T', 0, b'h', 0]);
    // Open: the format read whole, the handle written 8 bytes whole.
    format(&mut m);
    m.write_u64_at(OUT, u64::MAX).unwrap();
    assert_eq!(winmm(&ctx, &mut m, "waveOutOpen", &[OUT, u64::from(WAVE_MAPPER), FORMAT, HWND, 0x77, u64::from(CALLBACK_WINDOW)]), 0);
    let device = m.read_u64_at(OUT).unwrap();
    assert!(device != 0 && device < 1 << 32, "a handle, written whole: {device:#x}");
    assert_eq!(notices(&ctx), vec![Notice::Window { hwnd: HWND as u32, message: WOM_OPEN, wparam: device, lparam: 0 }]);
    // Ten frames of a ramp, the header and its buffer above 4 GiB.
    let samples: Vec<u8> = (0..10i16).flat_map(|i| (i * 1000).to_le_bytes()).collect();
    m.write_bytes_at(DATA, &samples).unwrap();
    header(&mut m, HDR, DATA, 20);
    assert_eq!(winmm(&ctx, &mut m, "waveOutWrite", &[device, HDR, 48]), WAVERR_UNPREPARED);
    assert_eq!(winmm(&ctx, &mut m, "waveOutPrepareHeader", &[device, HDR, 48]), 0);
    assert_eq!(flags(&mut m, HDR), WHDR_PREPARED);
    assert_eq!(winmm(&ctx, &mut m, "waveOutWrite", &[device, HDR, 48]), 0);
    assert_eq!(flags(&mut m, HDR), WHDR_PREPARED | WHDR_INQUEUE);
    assert_eq!(winmm(&ctx, &mut m, "waveOutUnprepareHeader", &[device, HDR, 48]), WAVERR_STILLPLAYING);
    let mut out = vec![[0.0f32; 2]; 10];
    mixer::with(|m| m.render(&mut out));
    assert_eq!(out[3], [3000.0 / 32768.0; 2], "the samples at lpData, whole");
    poll(&ctx, &mut m);
    assert_eq!(flags(&mut m, HDR), WHDR_PREPARED | WHDR_DONE);
    assert_eq!(notices(&ctx), vec![Notice::Window { hwnd: HWND as u32, message: WOM_DONE, wparam: device, lparam: HDR }]);
    // The position (bytes), the volume and the ID, at whole addresses.
    m.write_u32_at(OUT + 0x300, 4).unwrap();
    assert_eq!(winmm(&ctx, &mut m, "waveOutGetPosition", &[device, OUT + 0x300, 12]), 0);
    assert_eq!((m.read_u32_at(OUT + 0x300), m.read_u32_at(OUT + 0x304)), (Some(4), Some(20)));
    m.write_u32_at(OUT + 0x310, 0).unwrap();
    assert_eq!(winmm(&ctx, &mut m, "waveOutGetVolume", &[device, OUT + 0x310]), 0);
    assert_eq!(m.read_u32_at(OUT + 0x310), Some(u32::MAX));
    m.write_u32_at(OUT + 0x318, 0xAAAA_AAAA).unwrap();
    assert_eq!(winmm(&ctx, &mut m, "waveOutGetID", &[device, OUT + 0x318]), 0);
    assert_eq!(m.read_u32_at(OUT + 0x318), Some(0));
    assert_eq!(winmm(&ctx, &mut m, "waveOutUnprepareHeader", &[device, HDR, 48]), 0);
    assert_eq!(flags(&mut m, HDR), WHDR_DONE);
    assert_eq!(winmm(&ctx, &mut m, "waveOutClose", &[device]), 0);
    // A header whose low half is 0 is a header.
    assert_eq!(winmm(&ctx, &mut m, "waveOutOpen", &[OUT, u64::from(WAVE_MAPPER), FORMAT, 0, 0, 0]), 0);
    let device = m.read_u64_at(OUT).unwrap();
    header(&mut m, HEAP, DATA, 0);
    assert_eq!(winmm(&ctx, &mut m, "waveOutPrepareHeader", &[device, HEAP, 48]), 0);
    assert_eq!(flags(&mut m, HEAP), WHDR_PREPARED);
    assert_eq!(winmm(&ctx, &mut m, "waveOutPrepareHeader", &[device, 0, 48]), MMSYSERR_INVALPARAM);
    assert_eq!(winmm(&ctx, &mut m, "waveOutClose", &[device]), 0);
    low_half_untouched(&m);
}

#[test]
fn wave_in_records_into_a_header_and_buffer_above_4_gib() {
    let _lock = lock();
    let (ctx, mut m) = x64();
    assert_eq!(winmm(&ctx, &mut m, "waveInGetDevCapsA", &[0, OUT + 0x40, 48]), 0);
    assert_eq!(m.read_bytes_at(OUT + 0x48, 7).unwrap(), b"Line In".to_vec());
    assert_eq!(winmm(&ctx, &mut m, "waveInGetDevCapsW", &[0, OUT + 0x40, 80]), 0);
    assert_eq!(m.read_bytes_at(OUT + 0x48, 4).unwrap(), [b'L', 0, b'i', 0]);
    assert_eq!(winmm(&ctx, &mut m, "waveInGetErrorTextA", &[u64::from(WAVERR_UNPREPARED), OUT + 0x200, 64]), 0);
    assert_eq!(m.read_bytes_at(OUT + 0x200, 8).unwrap(), b"The wave".to_vec());
    assert_eq!(winmm(&ctx, &mut m, "waveInGetErrorTextW", &[u64::from(WAVERR_UNPREPARED), OUT + 0x280, 64]), 0);
    assert_eq!(m.read_bytes_at(OUT + 0x280, 4).unwrap(), [b'T', 0, b'h', 0]);
    format(&mut m);
    m.write_u64_at(OUT, u64::MAX).unwrap();
    assert_eq!(winmm(&ctx, &mut m, "waveInOpen", &[OUT, u64::from(WAVE_MAPPER), FORMAT, HWND, 0x77, u64::from(CALLBACK_WINDOW)]), 0);
    let device = m.read_u64_at(OUT).unwrap();
    assert!(device != 0 && device < 1 << 32, "a handle, written whole: {device:#x}");
    assert_eq!(notices(&ctx), vec![Notice::Window { hwnd: HWND as u32, message: WIM_OPEN, wparam: device, lparam: 0 }]);
    // Four frames' room at lpData above 4 GiB.
    header(&mut m, HDR, DATA, 8);
    m.write_u32_at(HDR + 12, 0xAAAA).unwrap();
    assert_eq!(winmm(&ctx, &mut m, "waveInAddBuffer", &[device, HDR, 48]), WAVERR_UNPREPARED);
    assert_eq!(winmm(&ctx, &mut m, "waveInPrepareHeader", &[device, HDR, 48]), 0);
    assert_eq!(winmm(&ctx, &mut m, "waveInAddBuffer", &[device, HDR, 48]), 0);
    assert_eq!((flags(&mut m, HDR), m.read_u32_at(HDR + 12)), (WHDR_PREPARED | WHDR_INQUEUE, Some(0)));
    assert_eq!(winmm(&ctx, &mut m, "waveInUnprepareHeader", &[device, HDR, 48]), WAVERR_STILLPLAYING);
    assert_eq!(winmm(&ctx, &mut m, "waveInStart", &[device]), 0);
    let ramp: Vec<[f32; 2]> = (1..=4).map(|i| [i as f32 / 8.0; 2]).collect();
    crate::audio::input::with(|r| r.push(&ramp));
    poll(&ctx, &mut m);
    assert_eq!((flags(&mut m, HDR), m.read_u32_at(HDR + 12)), (WHDR_PREPARED | WHDR_DONE, Some(8)));
    assert_eq!(m.read_bytes_at(DATA, 8).unwrap(), crate::audio::format::encode(&ramp, &Format::pcm(48_000, 1, 16)));
    assert_eq!(notices(&ctx), vec![Notice::Window { hwnd: HWND as u32, message: WIM_DATA, wparam: device, lparam: HDR }]);
    // The position (samples) and the ID, at whole addresses.
    m.write_u32_at(OUT + 0x300, 2).unwrap();
    assert_eq!(winmm(&ctx, &mut m, "waveInGetPosition", &[device, OUT + 0x300, 12]), 0);
    assert_eq!(m.read_u32_at(OUT + 0x304), Some(4), "four samples recorded");
    m.write_u32_at(OUT + 0x318, 0xAAAA_AAAA).unwrap();
    assert_eq!(winmm(&ctx, &mut m, "waveInGetID", &[device, OUT + 0x318]), 0);
    assert_eq!(m.read_u32_at(OUT + 0x318), Some(0));
    assert_eq!(winmm(&ctx, &mut m, "waveInStop", &[device]), 0);
    assert_eq!(winmm(&ctx, &mut m, "waveInUnprepareHeader", &[device, HDR, 48]), 0);
    assert_eq!(flags(&mut m, HDR), WHDR_DONE);
    assert_eq!(winmm(&ctx, &mut m, "waveInClose", &[device]), 0);
    low_half_untouched(&m);
}

#[test]
fn a_done_buffer_posted_to_the_window_is_retrieved_with_its_header_whole() {
    let _lock = lock();
    let (ctx, mut m) = x64();
    let device = 0x44;
    let notify = Notify { callback: Callback::Window(HWND as u32), instance: 0, token: 0 };
    let notice = notice(notify, device, WOM_DONE, HDR).expect("a window's");
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().notices.push(notice);
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().delivering = false;
    super::super::deliver(&ctx, &mut m);
    // The posted message's lParam, its low half the narrow one, in flight.
    let params = crate::win32::x64::message_params(&ctx, HWND as u32, WOM_DONE, device, HDR as u32);
    assert_eq!(params, (u64::from(device), HDR));
}

#[test]
fn play_sound_reads_a_64_bit_programs_sound_whole() {
    let _lock = lock();
    let (ctx, mut m) = x64();
    let mut wav = crate::audio::wav::header(8000, 1, 8).to_vec();
    wav.extend_from_slice(&[0, 0x40, 0, 0x40, 0, 0x40, 0, 0x40]);
    // At HEAP itself: a sound whose low half is 0 is not NULL.
    m.write_bytes_at(HEAP, &wav).unwrap();
    let alias: Vec<u8> = "SystemAsterisk".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(HEAP + 0x4000, &alias).unwrap();
    m.write_bytes_at(HEAP + 0x5000, b"SystemAsterisk\0").unwrap();
    let flags = u64::from(SND_MEMORY | SND_ASYNC);
    let playing = |ctx: &ApiContext| ctx.shared.borrow().ext.get::<crate::win32::audio::State>().play_sound;
    for (name, args) in [
        ("PlaySoundA", vec![HEAP, 0, flags]),
        ("PlaySoundW", vec![HEAP, 0, flags]),
        ("sndPlaySoundA", vec![HEAP, flags]),
        ("sndPlaySoundW", vec![HEAP, flags]),
    ] {
        assert_eq!(winmm(&ctx, &mut m, "PlaySoundA", &[0, 0, 0]), 1);
        assert_eq!(winmm(&ctx, &mut m, name, &args), 1, "{name}");
        let stream = playing(&ctx).expect("playing");
        assert_eq!(mixer::with(|m| m.queued(stream)), 4, "{name}: the WAV's four frames");
    }
    // A system sound by name (no file for it: the default sound plays).
    for (name, args) in [
        ("PlaySoundW", vec![HEAP + 0x4000, 0, u64::from(SND_ASYNC)]),
        ("sndPlaySoundW", vec![HEAP + 0x4000, u64::from(SND_ASYNC)]),
        ("PlaySoundA", vec![HEAP + 0x5000, 0, u64::from(SND_ASYNC)]),
        ("sndPlaySoundA", vec![HEAP + 0x5000, u64::from(SND_ASYNC)]),
    ] {
        assert_eq!(winmm(&ctx, &mut m, name, &args), 1, "{name}: an alias");
        assert!(playing(&ctx).is_some());
    }
    assert_eq!(winmm(&ctx, &mut m, "PlaySoundA", &[0, 0, 0]), 1);
    assert!(playing(&ctx).is_none());
    low_half_untouched(&m);
}
