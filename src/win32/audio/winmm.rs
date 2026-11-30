//! WINMM's sound output: the `waveOut` functions (one device, any PCM or
//! float format the mixer takes) and `PlaySound`/`sndPlaySound`.
//!
//! A buffer handed to `waveOutWrite` is copied into the device's stream
//! in the mixer at once; it is marked done (`WHDR_DONE`) and the program
//! told (`WOM_DONE`, by the callback it chose) when the mixer has played
//! its last frame.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, VecDeque};

use super::{Notice, State};
use crate::{
    audio::{format::Format, mixer, wav},
    win32::{unicode, ApiContext, ApiOutcome, GuestMemory},
};

pub const MMSYSERR_NOERROR: u32 = 0;
pub const MMSYSERR_BADDEVICEID: u32 = 2;
pub const MMSYSERR_INVALHANDLE: u32 = 5;
pub const MMSYSERR_NOTSUPPORTED: u32 = 8;
pub const MMSYSERR_INVALPARAM: u32 = 11;
pub const WAVERR_BADFORMAT: u32 = 32;
pub const WAVERR_STILLPLAYING: u32 = 33;
pub const WAVERR_UNPREPARED: u32 = 34;

pub const WOM_OPEN: u32 = 0x3BB;
pub const WOM_CLOSE: u32 = 0x3BC;
pub const WOM_DONE: u32 = 0x3BD;

pub const WHDR_DONE: u32 = 0x01;
pub const WHDR_PREPARED: u32 = 0x02;
pub const WHDR_INQUEUE: u32 = 0x10;

const WAVE_MAPPER: u32 = u32::MAX;
const WAVE_FORMAT_QUERY: u32 = 0x1;
const CALLBACK_TYPEMASK: u32 = 0x7_0000;
const CALLBACK_WINDOW: u32 = 0x1_0000;
const CALLBACK_THREAD: u32 = 0x2_0000;
const CALLBACK_FUNCTION: u32 = 0x3_0000;
const CALLBACK_EVENT: u32 = 0x5_0000;

const SND_ASYNC: u32 = 0x1;
const SND_NODEFAULT: u32 = 0x2;
const SND_MEMORY: u32 = 0x4;
const SND_LOOP: u32 = 0x8;
const SND_NOSTOP: u32 = 0x10;
const SND_ALIAS: u32 = 0x1_0000;
const SND_FILENAME: u32 = 0x2_0000;
const SND_RESOURCE: u32 = 0x4_0004;
const SND_ALIAS_ID: u32 = 0x11_0000;

/// How a device tells the program about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callback {
    None,
    Window(u32),
    Thread(u32),
    Function(u64),
    Event(u32),
}

/// An open `waveOut` device.
#[derive(Debug)]
pub struct WaveOut {
    pub stream: u32,
    pub format: Format,
    callback: Callback,
    instance: u64,
    /// Buffers written and not yet done: (WAVEHDR address, the stream's
    /// frame count when its last frame has played).
    queue: VecDeque<(u32, u64)>,
    /// Frames written since the device opened (or was reset).
    written: u64,
    paused: bool,
    /// The device's callback thread (`Callbacks`), for a function: 0
    /// when it has none.
    token: u32,
}

/// What a callback thread calls: a device's function and its arguments
/// for each message, in turn (as on Windows, on a thread of their own:
/// the function may wait for what the program's own threads hold).
#[derive(Debug, Default)]
pub struct Callbacks {
    pub function: u64,
    pub queue: VecDeque<[u64; 5]>,
    /// Until WOM_CLOSE: then the thread ends once it has called it.
    pub open: bool,
}

/// Tell the program `message` by the device's callback.
fn tell(notices: &mut Vec<Notice>, callbacks: &mut HashMap<u32, Callbacks>, device: &WaveOut, handle: u32, message: u32, parameter: u64) {
    if let Some(thread) = callbacks.get_mut(&device.token) {
        thread.queue.push_back([u64::from(handle), u64::from(message), device.instance, parameter, 0]);
        thread.open &= message != WOM_CLOSE;
        return;
    }
    notices.extend(notice(device, handle, message, parameter));
}

/// A device's callback thread (`OTW_WaveCallbacks(token)`, its start):
/// call what is queued, then wait a little, until the device closes.
pub fn callback_thread<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, token: u32) -> u32 {
    loop {
        super::poll(ctx, memory);
        let (function, calls, open) = {
            let mut shared = ctx.shared.borrow_mut();
            let Some(thread) = shared.audio.callbacks.get_mut(&token) else { return 0 };
            (thread.function, thread.queue.drain(..).collect::<Vec<_>>(), thread.open)
        };
        for args in calls {
            let _ = memory.call_guest_wide(function as u32, &args);
        }
        if !open {
            ctx.shared.borrow_mut().audio.callbacks.remove(&token);
            return 0;
        }
        // Off the CPU (this call is made again when the thread next runs),
        // or a short sleep while the program's other threads run.
        if memory.suspend_thread() {
            return 0;
        }
        let _ = super::api(ctx, memory, "KERNEL32.dll", "Sleep", &[2]);
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "waveOutGetNumDevs" | "waveInGetNumDevs" | "midiOutGetNumDevs" | "midiInGetNumDevs" | "auxGetNumDevs"
        | "mixerGetNumDevs" | "joyGetNumDevs" => 0,
        "waveOutReset" | "waveOutPause" | "waveOutRestart" | "waveOutBreakLoop" | "waveOutClose" => 1,
        "waveOutGetVolume" | "waveOutSetVolume" | "waveOutGetID" | "sndPlaySoundA" | "sndPlaySoundW" => 2,
        "waveOutPrepareHeader" | "waveOutUnprepareHeader" | "waveOutWrite" | "waveOutGetPosition"
        | "waveOutGetDevCapsA" | "waveOutGetDevCapsW" | "waveOutGetErrorTextA" | "waveOutGetErrorTextW"
        | "PlaySoundA" | "PlaySoundW" | "PlaySound" | "waveInGetDevCapsA" | "waveInGetDevCapsW"
        | "midiOutGetDevCapsA" | "midiOutGetDevCapsW" | "auxGetDevCapsA" | "auxGetDevCapsW" => 3,
        "waveOutMessage" | "waveOutGetPitch" | "waveOutSetPitch" | "waveOutGetPlaybackRate"
        | "waveOutSetPlaybackRate" => 4,
        "waveOutOpen" | "waveInOpen" | "midiOutOpen" => 6,
        _ => return None,
    })
}

/// Where a WAVEHDR's fields are: (buffer length, flags).
fn header_fields<M: GuestMemory + ?Sized>(memory: &M) -> (u32, u32) {
    if memory.ptr_size() == 8 {
        (8, 24)
    } else {
        (4, 16)
    }
}

fn read_flags<M: GuestMemory + ?Sized>(memory: &mut M, header: u32) -> u32 {
    memory.read_u32(header + header_fields(memory).1).unwrap_or(0)
}

fn write_flags<M: GuestMemory + ?Sized>(memory: &mut M, header: u32, flags: u32) {
    let at = header + header_fields(memory).1;
    let _ = memory.write_u32(at, flags);
}

/// The notice for `message` by a device's callback.
fn notice(device: &WaveOut, handle: u32, message: u32, parameter: u64) -> Option<Notice> {
    let (wparam, lparam) = (u64::from(handle), parameter);
    match device.callback {
        Callback::None => None,
        Callback::Window(hwnd) => Some(Notice::Window { hwnd, message, wparam, lparam }),
        Callback::Thread(thread) => Some(Notice::Thread { thread, message, wparam, lparam }),
        Callback::Event(event) => Some(Notice::Event(event)),
        Callback::Function(function) => {
            Some(Notice::Function { function, args: [u64::from(handle), u64::from(message), device.instance, parameter, 0] })
        }
    }
}

pub fn call<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, a: &[u64], count: usize) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u32| Some(ApiOutcome::wide(u64::from(value), count));
    super::poll(ctx, memory);
    match name {
        "waveOutGetNumDevs" => ok(1),
        // No input, MIDI, auxiliary devices or joysticks.
        "waveInGetNumDevs" | "midiOutGetNumDevs" | "midiInGetNumDevs" | "auxGetNumDevs" | "mixerGetNumDevs"
        | "joyGetNumDevs" => ok(0),
        "waveInGetDevCapsA" | "waveInGetDevCapsW" | "midiOutGetDevCapsA" | "midiOutGetDevCapsW" | "auxGetDevCapsA"
        | "auxGetDevCapsW" | "waveInOpen" | "midiOutOpen" => ok(MMSYSERR_BADDEVICEID),
        "waveOutGetDevCapsA" | "waveOutGetDevCapsW" => {
            // (device, &caps, size)
            if p(0) != 0 && p(0) != WAVE_MAPPER && !owns(ctx, p(0)) {
                return ok(MMSYSERR_BADDEVICEID);
            }
            let caps = device_caps(name.ends_with('W'));
            let size = (p(2) as usize).min(caps.len());
            let _ = memory.write_bytes(p(1), &caps[..size]);
            ok(MMSYSERR_NOERROR)
        }
        "waveOutGetErrorTextA" | "waveOutGetErrorTextW" => {
            let text = error_text(p(0));
            let capacity = p(2) as usize;
            if capacity == 0 || p(1) == 0 {
                return ok(MMSYSERR_INVALPARAM);
            }
            if name.ends_with('W') {
                let units: Vec<u16> = text.encode_utf16().take(capacity - 1).collect();
                unicode::write_wide(memory, p(1), &units, true);
            } else {
                let mut bytes: Vec<u8> = text.bytes().take(capacity - 1).collect();
                bytes.push(0);
                let _ = memory.write_bytes(p(1), &bytes);
            }
            ok(MMSYSERR_NOERROR)
        }
        "waveOutOpen" => ok(open(ctx, memory, p(0), p(1), p(2), arg(3), arg(4), p(5))),
        "waveOutClose" => {
            let handle = p(0);
            let Some(device) = ctx.shared.borrow().audio.wave_outs.get(&handle).map(|d| (d.queue.len(), d.stream)) else {
                return ok(MMSYSERR_INVALHANDLE);
            };
            if device.0 > 0 {
                return ok(WAVERR_STILLPLAYING);
            }
            mixer::with(|m| m.close(device.1));
            let mut shared = ctx.shared.borrow_mut();
            let State { wave_outs, notices, callbacks, .. } = &mut shared.audio;
            if let Some(device) = wave_outs.remove(&handle) {
                tell(notices, callbacks, &device, handle, WOM_CLOSE, 0);
            }
            ok(MMSYSERR_NOERROR)
        }
        "waveOutPrepareHeader" | "waveOutUnprepareHeader" => {
            if !owns(ctx, p(0)) {
                return ok(MMSYSERR_INVALHANDLE);
            }
            if p(1) == 0 {
                return ok(MMSYSERR_INVALPARAM);
            }
            let flags = read_flags(memory, p(1));
            if name == "waveOutPrepareHeader" {
                write_flags(memory, p(1), flags | WHDR_PREPARED);
            } else {
                if flags & WHDR_INQUEUE != 0 {
                    return ok(WAVERR_STILLPLAYING);
                }
                write_flags(memory, p(1), flags & !WHDR_PREPARED);
            }
            ok(MMSYSERR_NOERROR)
        }
        "waveOutWrite" => ok(write(ctx, memory, p(0), p(1))),
        "waveOutPause" | "waveOutRestart" => {
            let pause = name == "waveOutPause";
            let mut shared = ctx.shared.borrow_mut();
            let Some(device) = shared.audio.wave_outs.get_mut(&p(0)) else {
                return ok(MMSYSERR_INVALHANDLE);
            };
            device.paused = pause;
            mixer::with(|m| m.set_running(device.stream, !pause));
            ok(MMSYSERR_NOERROR)
        }
        "waveOutReset" => ok(reset(ctx, memory, p(0))),
        "waveOutBreakLoop" => ok(if owns(ctx, p(0)) { MMSYSERR_NOERROR } else { MMSYSERR_INVALHANDLE }),
        "waveOutGetPosition" => {
            // (device, &MMTIME, size): in bytes, samples or milliseconds.
            let Some((stream, format)) = ctx.shared.borrow().audio.wave_outs.get(&p(0)).map(|d| (d.stream, d.format)) else {
                return ok(MMSYSERR_INVALHANDLE);
            };
            if p(2) < 8 {
                return ok(MMSYSERR_INVALPARAM);
            }
            let played = mixer::with(|m| m.played(stream));
            let (kind, value) = position(memory.read_u32(p(1)).unwrap_or(0), played, &format);
            let _ = memory.write_u32(p(1), kind);
            let _ = memory.write_u32(p(1) + 4, value);
            ok(MMSYSERR_NOERROR)
        }
        "waveOutGetVolume" => {
            let volume = match ctx.shared.borrow().audio.wave_outs.get(&p(0)) {
                Some(device) => mixer::with(|m| m.stream(device.stream).map(|s| to_word(s.volume))).unwrap_or(u32::MAX),
                None => ctx.shared.borrow().audio.wave_volume.unwrap_or(u32::MAX),
            };
            let _ = memory.write_u32(p(1), volume);
            ok(MMSYSERR_NOERROR)
        }
        "waveOutSetVolume" => {
            let volume = from_word(p(1));
            let mut shared = ctx.shared.borrow_mut();
            match shared.audio.wave_outs.get(&p(0)) {
                Some(device) => {
                    let stream = device.stream;
                    mixer::with(|m| {
                        if let Some(s) = m.stream_mut(stream) {
                            s.volume = volume;
                        }
                    });
                }
                None => {
                    // A device by number: every device of this program.
                    shared.audio.wave_volume = Some(p(1));
                    let streams: Vec<u32> = shared.audio.wave_outs.values().map(|d| d.stream).collect();
                    mixer::with(|m| {
                        for id in streams {
                            if let Some(s) = m.stream_mut(id) {
                                s.volume = volume;
                            }
                        }
                    });
                }
            }
            ok(MMSYSERR_NOERROR)
        }
        "waveOutGetID" => {
            if !owns(ctx, p(0)) {
                return ok(MMSYSERR_INVALHANDLE);
            }
            let _ = memory.write_u32(p(1), 0);
            ok(MMSYSERR_NOERROR)
        }
        "waveOutMessage" | "waveOutGetPitch" | "waveOutSetPitch" | "waveOutGetPlaybackRate" | "waveOutSetPlaybackRate" => {
            ok(MMSYSERR_NOTSUPPORTED)
        }
        "PlaySoundA" | "PlaySound" => ok(play_sound(ctx, memory, p(0), p(1), p(2), false)),
        "PlaySoundW" => ok(play_sound(ctx, memory, p(0), p(1), p(2), true)),
        // sndPlaySound(sound, flags): PlaySound without a module.
        "sndPlaySoundA" => ok(play_sound(ctx, memory, p(0), 0, p(1), false)),
        "sndPlaySoundW" => ok(play_sound(ctx, memory, p(0), 0, p(1), true)),
        _ => None,
    }
}

fn owns(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().audio.wave_outs.contains_key(&handle)
}

/// The volume word (left in the low half, right in the high) as gains.
pub fn from_word(word: u32) -> [f32; 2] {
    [(word & 0xFFFF) as f32 / 65535.0, (word >> 16) as f32 / 65535.0]
}

pub fn to_word(volume: [f32; 2]) -> u32 {
    let one = |v: f32| (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u32;
    one(volume[0]) | one(volume[1]) << 16
}

/// A position as MMTIME wants it (TIME_MS 1, TIME_SAMPLES 2, TIME_BYTES
/// 4; anything else gets bytes): the type given, and the value.
pub fn position(kind: u32, frames: u64, format: &Format) -> (u32, u32) {
    match kind {
        1 => (1, (frames * 1000 / format.rate.max(1) as u64) as u32),
        2 => (2, frames as u32),
        _ => (4, (frames * format.block_align() as u64) as u32),
    }
}

/// WAVEOUTCAPSA or WAVEOUTCAPSW.
fn device_caps(wide: bool) -> Vec<u8> {
    let name = "Speakers (OTW Audio)";
    let mut caps = Vec::new();
    caps.extend_from_slice(&1u16.to_le_bytes()); // MM_MICROSOFT
    caps.extend_from_slice(&100u16.to_le_bytes());
    caps.extend_from_slice(&0x0A00u32.to_le_bytes());
    if wide {
        let mut units: Vec<u16> = name.encode_utf16().collect();
        units.resize(32, 0);
        caps.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    } else {
        let mut bytes = name.as_bytes().to_vec();
        bytes.resize(32, 0);
        caps.extend_from_slice(&bytes);
    }
    // Every WAVE_FORMAT_* (11.025 to 96 kHz, mono and stereo, 8 and
    // 16-bit), two channels, volume (left and right), sample accurate.
    caps.extend_from_slice(&0x000F_FFFFu32.to_le_bytes());
    caps.extend_from_slice(&2u16.to_le_bytes());
    caps.extend_from_slice(&0u16.to_le_bytes());
    caps.extend_from_slice(&(0x4u32 | 0x8 | 0x20).to_le_bytes());
    caps
}

fn error_text(code: u32) -> &'static str {
    match code {
        MMSYSERR_NOERROR => "The specified command was carried out.",
        MMSYSERR_BADDEVICEID => "The specified device ID is out of range for your system.",
        MMSYSERR_INVALHANDLE => "The specified device handle is invalid.",
        MMSYSERR_NOTSUPPORTED => "The function requested is not supported by the device driver.",
        MMSYSERR_INVALPARAM => "An invalid parameter was passed to a system function.",
        WAVERR_BADFORMAT => "The specified format is not supported or cannot be translated.",
        WAVERR_STILLPLAYING => "Cannot perform this operation while media data is still playing.",
        WAVERR_UNPREPARED => "The wave header was not prepared.",
        _ => "Undefined external error.",
    }
}

/// `waveOutOpen(&handle, device, format, callback, instance, flags)`.
#[allow(clippy::too_many_arguments)]
fn open<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, out: u32, device: u32, format: u32, callback: u64, instance: u64, flags: u32) -> u32 {
    if device != 0 && device != WAVE_MAPPER {
        return MMSYSERR_BADDEVICEID;
    }
    if format == 0 {
        return MMSYSERR_INVALPARAM;
    }
    let size = memory.read_u32(format + 16).map_or(0, |cb| cb & 0xFFFF);
    let bytes = memory.read_bytes(format, 18 + size.min(64) as usize).unwrap_or_default();
    let Some(format) = Format::parse(&bytes).filter(Format::supported) else {
        return WAVERR_BADFORMAT;
    };
    if flags & WAVE_FORMAT_QUERY != 0 {
        return MMSYSERR_NOERROR;
    }
    if out == 0 {
        return MMSYSERR_INVALPARAM;
    }
    let callback = match flags & CALLBACK_TYPEMASK {
        CALLBACK_WINDOW => Callback::Window(callback as u32),
        CALLBACK_THREAD => Callback::Thread(callback as u32),
        CALLBACK_FUNCTION => Callback::Function(callback),
        CALLBACK_EVENT => Callback::Event(callback as u32),
        _ => Callback::None,
    };
    let (owner, name) = (super::pid(ctx), super::stream_name(ctx));
    let volume = ctx.shared.borrow().audio.wave_volume;
    let stream = mixer::with(|m| {
        let id = m.open(owner, format.rate, &name);
        if let (Some(volume), Some(s)) = (volume, m.stream_mut(id)) {
            s.volume = from_word(volume);
        }
        id
    });
    let handle = ctx.shared.borrow_mut().alloc_handle();
    // A function is called on a thread of the device's own.
    let mut token = 0;
    if let Callback::Function(function) = callback {
        let start = ctx.builtin_proc("OTW_WaveCallbacks");
        if memory.create_thread(start, handle, 0x1_0000).is_some() {
            token = handle;
            ctx.shared.borrow_mut().audio.callbacks.insert(token, Callbacks { function, queue: VecDeque::new(), open: true });
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    let device = WaveOut { stream, format, callback, instance, queue: VecDeque::new(), written: 0, paused: false, token };
    let State { wave_outs, notices, callbacks, .. } = &mut shared.audio;
    tell(notices, callbacks, &device, handle, WOM_OPEN, 0);
    wave_outs.insert(handle, device);
    drop(shared);
    let _ = memory.write_ptr(out, u64::from(handle));
    MMSYSERR_NOERROR
}

/// `waveOutWrite(device, header, size)`.
fn write<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, handle: u32, header: u32) -> u32 {
    let Some((stream, format, paused)) = ctx.shared.borrow().audio.wave_outs.get(&handle).map(|d| (d.stream, d.format, d.paused)) else {
        return MMSYSERR_INVALHANDLE;
    };
    if header == 0 {
        return MMSYSERR_INVALPARAM;
    }
    let flags = read_flags(memory, header);
    if flags & WHDR_PREPARED == 0 {
        return WAVERR_UNPREPARED;
    }
    if flags & WHDR_INQUEUE != 0 {
        return WAVERR_STILLPLAYING;
    }
    let data = memory.read_ptr(header).unwrap_or(0) as u32;
    let length = memory.read_u32(header + header_fields(memory).0).unwrap_or(0);
    let bytes = memory.read_bytes(data, length as usize).unwrap_or_default();
    let frames = crate::audio::format::decode(&bytes, &format);
    write_flags(memory, header, (flags | WHDR_INQUEUE) & !WHDR_DONE);
    mixer::with(|m| {
        m.write(stream, &frames);
        if !paused {
            m.set_running(stream, true);
        }
    });
    let mut shared = ctx.shared.borrow_mut();
    if let Some(device) = shared.audio.wave_outs.get_mut(&handle) {
        device.written += frames.len() as u64;
        let end = device.written;
        device.queue.push_back((header, end));
    }
    drop(shared);
    // An empty buffer is done at once.
    poll(ctx, memory);
    MMSYSERR_NOERROR
}

/// `waveOutReset`: stop, every buffer done, the position back to 0.
fn reset<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, handle: u32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let State { wave_outs, notices, callbacks, .. } = &mut shared.audio;
    let Some(device) = wave_outs.get_mut(&handle) else {
        return MMSYSERR_INVALHANDLE;
    };
    mixer::with(|m| {
        m.reset(device.stream);
        m.set_running(device.stream, !device.paused);
    });
    device.written = 0;
    let headers: Vec<u32> = device.queue.drain(..).map(|(h, _)| h).collect();
    for &header in &headers {
        tell(notices, callbacks, device, handle, WOM_DONE, u64::from(header));
    }
    drop(shared);
    for header in headers {
        let flags = read_flags(memory, header);
        write_flags(memory, header, (flags & !WHDR_INQUEUE) | WHDR_DONE);
    }
    MMSYSERR_NOERROR
}

/// Mark the buffers the mixer has played as done; end `PlaySound`'s
/// stream when it has played.
pub fn poll<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M) {
    let mut done: Vec<u32> = Vec::new();
    {
        let mut shared = ctx.shared.borrow_mut();
        let State { wave_outs, notices, play_sound, callbacks, .. } = &mut shared.audio;
        if wave_outs.is_empty() && play_sound.is_none() {
            return;
        }
        mixer::with(|m| {
            for (&handle, device) in wave_outs.iter_mut() {
                let played = m.played(device.stream);
                while let Some(&(header, end)) = device.queue.front() {
                    if end > played {
                        break;
                    }
                    device.queue.pop_front();
                    done.push(header);
                    tell(notices, callbacks, device, handle, WOM_DONE, u64::from(header));
                }
            }
            if let Some(stream) = *play_sound {
                if m.drained(stream) {
                    m.close(stream);
                    *play_sound = None;
                }
            }
        });
    }
    for header in done {
        let flags = read_flags(memory, header);
        write_flags(memory, header, (flags & !WHDR_INQUEUE) | WHDR_DONE);
    }
}

/// Play frames on the process's `PlaySound` stream (stopping what played
/// there), looping or not, without waiting.
pub fn play_frames(ctx: &ApiContext, frames: Vec<[f32; 2]>, rate: u32, looping: bool) {
    stop(ctx);
    let (owner, name) = (super::pid(ctx), super::stream_name(ctx));
    let stream = mixer::with(|m| {
        let id = m.open(owner, rate, &name);
        if looping {
            m.set_loop(id, frames);
        } else {
            m.write(id, &frames);
        }
        m.set_running(id, true);
        id
    });
    ctx.shared.borrow_mut().audio.play_sound = Some(stream);
}

/// Stop `PlaySound`'s sound.
fn stop(ctx: &ApiContext) {
    if let Some(stream) = ctx.shared.borrow_mut().audio.play_sound.take() {
        mixer::with(|m| m.close(stream));
    }
}

/// The system sound names `PlaySound` knows (with SND_ALIAS or without a
/// flag saying what the name is).
fn is_alias(name: &str) -> bool {
    const ALIASES: &[&str] = &[
        "SystemAsterisk", "SystemDefault", "SystemExclamation", "SystemExit", "SystemHand", "SystemQuestion",
        "SystemStart", "SystemWelcome", "SystemNotification", ".Default", "MailBeep", "Minimize", "Maximize",
        "Open", "Close", "RestoreDown", "RestoreUp", "MenuCommand", "MenuPopup", "AppGPFault", "DeviceConnect",
        "DeviceDisconnect", "Notification.Default",
    ];
    ALIASES.iter().any(|a| a.eq_ignore_ascii_case(name))
}

/// A sound's WAV bytes, by what PlaySound was given; Err(true) when it is
/// an alias with no file (the default sound plays).
fn sound_bytes<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, sound: u32, module: u32, flags: u32, wide: bool) -> Result<Vec<u8>, bool> {
    if flags & SND_RESOURCE == SND_RESOURCE {
        return resource(ctx, memory, module, sound, wide).ok_or(false);
    }
    if flags & SND_MEMORY != 0 {
        let size = memory.read_u32(sound + 4).unwrap_or(0).min(256 << 20);
        return memory.read_bytes(sound, size as usize + 8).ok_or(false);
    }
    if flags & SND_ALIAS_ID == SND_ALIAS_ID {
        return Err(true);
    }
    let name = if wide {
        String::from_utf16_lossy(&unicode::read_wstr(memory, sound))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr(memory, sound)).into_owned()
    };
    let alias = flags & SND_ALIAS != 0 || (flags & SND_FILENAME == 0 && is_alias(&name));
    let path = if alias {
        let key = format!("HKEY_CURRENT_USER\\AppEvents\\Schemes\\Apps\\.Default\\{name}\\.Current");
        let file = crate::win32::registry::query(&key, "").map(|(_, v)| String::from_utf8_lossy(&v).trim_end_matches('\0').to_owned());
        match file.filter(|f| !f.is_empty()) {
            Some(file) => file,
            None => return Err(true),
        }
    } else {
        name
    };
    read_sound_file(ctx, &path).ok_or(false)
}

/// A sound file by name: as given (with `.wav` when it has no extension),
/// else in the Windows media folder.
fn read_sound_file(ctx: &ApiContext, name: &str) -> Option<Vec<u8>> {
    let file_name = name.rsplit(['\\', '/']).next().unwrap_or(name);
    let name = if file_name.contains('.') { name.to_owned() } else { format!("{name}.wav") };
    let candidates = [name.clone(), format!("C:\\WINDOWS\\MEDIA\\{name}")];
    candidates.iter().find_map(|candidate| {
        let host = crate::win32::crt::host_path_in(ctx, candidate.as_bytes())?;
        std::fs::read(host).ok()
    })
}

/// A WAVE resource of a module.
fn resource<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, module: u32, name: u32, wide: bool) -> Option<Vec<u8>> {
    let kind = ctx.shared.borrow_mut().heap.alloc(16)?;
    if wide {
        unicode::write_wide(memory, kind, &"WAVE".encode_utf16().collect::<Vec<_>>(), true);
    } else {
        let _ = memory.write_bytes(kind, b"WAVE\0");
    }
    let find = if wide { "FindResourceW" } else { "FindResourceA" };
    let found = super::api(ctx, memory, "KERNEL32.dll", find, &[module, name, kind]);
    ctx.shared.borrow_mut().heap.free(kind);
    if found == 0 {
        return None;
    }
    let loaded = super::api(ctx, memory, "KERNEL32.dll", "LoadResource", &[module, found]);
    let data = super::api(ctx, memory, "KERNEL32.dll", "LockResource", &[loaded]);
    let size = super::api(ctx, memory, "KERNEL32.dll", "SizeofResource", &[module, found]);
    (data != 0).then(|| memory.read_bytes(data, size as usize)).flatten()
}

/// `PlaySound(sound, module, flags)`: whether the sound plays.
fn play_sound<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, sound: u32, module: u32, flags: u32, wide: bool) -> u32 {
    if sound == 0 && flags & SND_ALIAS_ID != SND_ALIAS_ID {
        stop(ctx);
        return 1;
    }
    if flags & SND_NOSTOP != 0 {
        let playing = ctx.shared.borrow().audio.play_sound.is_some_and(|s| !mixer::with(|m| m.drained(s)));
        if playing {
            return 0;
        }
    }
    let (frames, rate, found) = match sound_bytes(ctx, memory, sound, module, flags, wide) {
        Ok(bytes) => match wav::parse(&bytes).filter(|(format, _)| format.supported()) {
            Some((format, data)) => (crate::audio::format::decode(data, &format), format.rate, true),
            None => return 0,
        },
        // Not found: the default sound, unless the program said not to.
        Err(alias) => {
            if flags & SND_NODEFAULT != 0 {
                return 0;
            }
            (wav::chime(), mixer::RATE, alias)
        }
    };
    if flags & SND_ASYNC != 0 {
        play_frames(ctx, frames, rate, flags & SND_LOOP != 0);
    } else {
        stop(ctx);
        super::play_and_wait(ctx, &frames, rate);
    }
    u32::from(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    /// The system's mixer, for one test at a time, with its frames taken
    /// only when the test says (`render`).
    fn mixer_lock() -> std::sync::MutexGuard<'static, ()> {
        let guard = crate::win32::audio::TEST_MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        mixer::with(|m| m.attach_hardware("test"));
        guard
    }

    fn render(frames: usize) {
        mixer::with(|m| m.render(&mut vec![[0.0; 2]; frames]));
    }

    fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u32 {
        super::super::call(ctx, memory, "WINMM.dll", name, args).map(|o| o.value).unwrap_or_else(|| panic!("{name}"))
    }

    /// A WAVEFORMATEX for 16-bit PCM at `rate`, at 0x1000.
    fn format(memory: &mut Sparse, rate: u32, channels: u16) {
        let mut bytes = vec![1, 0];
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * 2 * channels as u32).to_le_bytes());
        bytes.extend_from_slice(&(2 * channels).to_le_bytes());
        bytes.extend_from_slice(&[16, 0, 0, 0]);
        let _ = memory.write_bytes(0x1000, &bytes);
    }

    /// A WAVEHDR at `at` for `frames` frames of 16-bit mono at `data`.
    fn header(memory: &mut Sparse, at: u32, data: u32, frames: u32) {
        let x64 = memory.ptr_size() == 8;
        let _ = memory.write_bytes(at, &[0u8; 48]);
        if x64 {
            let _ = memory.write_u64(at, data as u64);
        } else {
            let _ = memory.write_u32(at, data);
        }
        let _ = memory.write_u32(at + if x64 { 8 } else { 4 }, frames * 2);
    }

    fn flags(memory: &mut Sparse, at: u32) -> u32 {
        read_flags(memory, at)
    }

    fn open(ctx: &ApiContext, memory: &mut Sparse, callback: u64, flags: u64) -> u32 {
        assert_eq!(call(ctx, memory, "waveOutOpen", &[0x900, WAVE_MAPPER as u64, 0x1000, callback, 0x77, flags]), 0);
        memory.read_u32(0x900).unwrap()
    }

    #[test]
    fn a_buffer_is_done_when_its_last_frame_has_played() {
        let _mixer = mixer_lock();
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            let mut memory = Sparse::new(ptr_size);
            format(&mut memory, 48_000, 1);
            let device = open(&ctx, &mut memory, 0x4321, u64::from(CALLBACK_EVENT));
            // Ten frames of a ramp.
            let samples: Vec<u8> = (0..10i16).flat_map(|i| (i * 1000).to_le_bytes()).collect();
            let _ = memory.write_bytes(0x3000, &samples);
            header(&mut memory, 0x2000, 0x3000, 10);
            assert_eq!(call(&ctx, &mut memory, "waveOutWrite", &[device as u64, 0x2000, 32]), WAVERR_UNPREPARED);
            assert_eq!(call(&ctx, &mut memory, "waveOutPrepareHeader", &[device as u64, 0x2000, 32]), 0);
            assert_eq!(call(&ctx, &mut memory, "waveOutWrite", &[device as u64, 0x2000, 32]), 0);
            assert_eq!(flags(&mut memory, 0x2000), WHDR_PREPARED | WHDR_INQUEUE);
            assert_eq!(call(&ctx, &mut memory, "waveOutWrite", &[device as u64, 0x2000, 32]), WAVERR_STILLPLAYING);
            assert_eq!(call(&ctx, &mut memory, "waveOutClose", &[device as u64]), WAVERR_STILLPLAYING);
            // The mixer has the frames, as floats.
            let mut out = vec![[0.0f32; 2]; 9];
            mixer::with(|m| m.render(&mut out));
            assert_eq!(out[3], [3000.0 / 32768.0; 2]);
            super::super::poll(&ctx, &mut memory);
            assert_eq!(flags(&mut memory, 0x2000) & WHDR_DONE, 0, "one frame still to play");
            render(1);
            super::super::poll(&ctx, &mut memory);
            assert_eq!(flags(&mut memory, 0x2000), WHDR_PREPARED | WHDR_DONE);
            // The position: ten frames, in bytes, samples and milliseconds.
            let _ = memory.write_u32(0x5000, 4);
            assert_eq!(call(&ctx, &mut memory, "waveOutGetPosition", &[device as u64, 0x5000, 12]), 0);
            assert_eq!((memory.read_u32(0x5000), memory.read_u32(0x5004)), (Some(4), Some(20)));
            assert_eq!(call(&ctx, &mut memory, "waveOutUnprepareHeader", &[device as u64, 0x2000, 32]), 0);
            assert_eq!(call(&ctx, &mut memory, "waveOutClose", &[device as u64]), 0);
            assert!(ctx.shared.borrow().audio.wave_outs.is_empty());
        }
    }

    #[test]
    fn the_callback_chosen_is_told_of_open_done_and_close() {
        let _mixer = mixer_lock();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        format(&mut memory, 48_000, 1);
        // Notices are taken as they are made, to look at them.
        ctx.shared.borrow_mut().audio.delivering = true;
        let device = open(&ctx, &mut memory, 0x1234, u64::from(CALLBACK_WINDOW));
        assert_eq!(
            ctx.shared.borrow().audio.notices,
            vec![Notice::Window { hwnd: 0x1234, message: WOM_OPEN, wparam: device as u64, lparam: 0 }]
        );
        ctx.shared.borrow_mut().audio.notices.clear();
        header(&mut memory, 0x2000, 0x3000, 4);
        call(&ctx, &mut memory, "waveOutPrepareHeader", &[device as u64, 0x2000, 32]);
        call(&ctx, &mut memory, "waveOutWrite", &[device as u64, 0x2000, 32]);
        render(4);
        poll(&ctx, &mut memory);
        call(&ctx, &mut memory, "waveOutClose", &[device as u64]);
        assert_eq!(
            ctx.shared.borrow().audio.notices,
            vec![
                Notice::Window { hwnd: 0x1234, message: WOM_DONE, wparam: device as u64, lparam: 0x2000 },
                Notice::Window { hwnd: 0x1234, message: WOM_CLOSE, wparam: device as u64, lparam: 0 },
            ]
        );
        // A function: (handle, message, instance, parameter 1, 2).
        ctx.shared.borrow_mut().audio.notices.clear();
        let device = open(&ctx, &mut memory, 0x40_1000, u64::from(CALLBACK_FUNCTION));
        assert_eq!(
            ctx.shared.borrow().audio.notices,
            vec![Notice::Function { function: 0x40_1000, args: [device as u64, WOM_OPEN as u64, 0x77, 0, 0] }]
        );
        call(&ctx, &mut memory, "waveOutClose", &[device as u64]);
    }

    #[test]
    fn reset_finishes_every_buffer_and_starts_the_count_again() {
        let _mixer = mixer_lock();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        format(&mut memory, 48_000, 1);
        let device = open(&ctx, &mut memory, 0, 0);
        for at in [0x2000, 0x2100] {
            header(&mut memory, at, 0x3000, 100);
            call(&ctx, &mut memory, "waveOutPrepareHeader", &[device as u64, at as u64, 32]);
            call(&ctx, &mut memory, "waveOutWrite", &[device as u64, at as u64, 32]);
        }
        render(50);
        assert_eq!(call(&ctx, &mut memory, "waveOutReset", &[device as u64]), 0);
        assert_eq!(flags(&mut memory, 0x2000), WHDR_PREPARED | WHDR_DONE);
        assert_eq!(flags(&mut memory, 0x2100), WHDR_PREPARED | WHDR_DONE);
        let _ = memory.write_u32(0x5000, 2);
        call(&ctx, &mut memory, "waveOutGetPosition", &[device as u64, 0x5000, 12]);
        assert_eq!(memory.read_u32(0x5004), Some(0));
        assert_eq!(call(&ctx, &mut memory, "waveOutClose", &[device as u64]), 0);
    }

    #[test]
    fn a_paused_device_plays_nothing_until_restarted() {
        let _mixer = mixer_lock();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        format(&mut memory, 48_000, 1);
        let device = open(&ctx, &mut memory, 0, 0);
        call(&ctx, &mut memory, "waveOutPause", &[device as u64]);
        header(&mut memory, 0x2000, 0x3000, 10);
        call(&ctx, &mut memory, "waveOutPrepareHeader", &[device as u64, 0x2000, 32]);
        call(&ctx, &mut memory, "waveOutWrite", &[device as u64, 0x2000, 32]);
        render(20);
        poll(&ctx, &mut memory);
        assert_eq!(flags(&mut memory, 0x2000) & WHDR_DONE, 0);
        call(&ctx, &mut memory, "waveOutRestart", &[device as u64]);
        render(20);
        poll(&ctx, &mut memory);
        assert_ne!(flags(&mut memory, 0x2000) & WHDR_DONE, 0);
        call(&ctx, &mut memory, "waveOutClose", &[device as u64]);
    }

    #[test]
    fn formats_the_mixer_cannot_play_are_refused() {
        let _mixer = mixer_lock();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        format(&mut memory, 48_000, 1);
        let _ = memory.write_u32(0x1000, 2 | 1 << 16); // ADPCM
        assert_eq!(call(&ctx, &mut memory, "waveOutOpen", &[0x900, 0, 0x1000, 0, 0, 0]), WAVERR_BADFORMAT);
        format(&mut memory, 44_100, 2);
        // A query opens nothing.
        assert_eq!(call(&ctx, &mut memory, "waveOutOpen", &[0, 0, 0x1000, 0, 0, WAVE_FORMAT_QUERY as u64]), 0);
        assert!(ctx.shared.borrow().audio.wave_outs.is_empty());
        assert_eq!(call(&ctx, &mut memory, "waveOutOpen", &[0x900, 5, 0x1000, 0, 0, 0]), MMSYSERR_BADDEVICEID);
        assert_eq!(call(&ctx, &mut memory, "waveOutWrite", &[0x9999, 0x2000, 32]), MMSYSERR_INVALHANDLE);
    }

    #[test]
    fn devices_capabilities_and_volume() {
        let _mixer = mixer_lock();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        assert_eq!(call(&ctx, &mut memory, "waveOutGetNumDevs", &[]), 1);
        assert_eq!(call(&ctx, &mut memory, "waveOutGetDevCapsW", &[0, 0x1000, 84]), 0);
        assert_eq!(memory.read_bytes(0x1008, 4).unwrap(), vec![b'S', 0, b'p', 0]);
        assert_eq!(memory.read_u32(0x1000 + 72), Some(0x000F_FFFF));
        assert_eq!(call(&ctx, &mut memory, "waveOutGetDevCapsA", &[0, 0x2000, 52]), 0);
        assert_eq!(memory.read_bytes(0x2008, 8).unwrap(), b"Speakers".to_vec());
        format(&mut memory, 22_050, 2);
        let device = open(&ctx, &mut memory, 0, 0);
        assert_eq!(call(&ctx, &mut memory, "waveOutSetVolume", &[device as u64, 0x8000_FFFF]), 0);
        call(&ctx, &mut memory, "waveOutGetVolume", &[device as u64, 0x3000]);
        assert_eq!(memory.read_u32(0x3000), Some(0x8000_FFFF));
        let stream = ctx.shared.borrow().audio.wave_outs[&device].stream;
        let volume = mixer::with(|m| m.stream(stream).unwrap().volume);
        assert!((volume[0] - 1.0).abs() < 1e-6 && (volume[1] - 0.5).abs() < 1e-4, "{volume:?}");
        call(&ctx, &mut memory, "waveOutClose", &[device as u64]);
        assert_eq!(to_word([1.0, 0.0]), 0xFFFF);
    }

    #[test]
    fn play_sound_plays_a_wav_in_memory_without_waiting() {
        let _mixer = mixer_lock();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let mut bytes = wav::header(8000, 1, 8).to_vec();
        bytes.extend_from_slice(&[0, 0x40, 0, 0x40, 0, 0x40, 0, 0x40]);
        let _ = memory.write_bytes(0x4000, &bytes);
        assert_eq!(call(&ctx, &mut memory, "PlaySoundA", &[0x4000, 0, u64::from(SND_MEMORY | SND_ASYNC)]), 1);
        let stream = ctx.shared.borrow().audio.play_sound.expect("playing");
        assert_eq!(mixer::with(|m| m.queued(stream)), 4);
        // At 8 kHz four frames last 24 of the mixer's (and a few more, for
        // the rounding of the resampler's steps).
        render(30);
        poll(&ctx, &mut memory);
        assert!(ctx.shared.borrow().audio.play_sound.is_none(), "the stream ends with the sound");
        // A sound that is not there: the default one, unless not wanted.
        let _ = memory.write_bytes(0x6000, b"C:\\no\\such.wav\0");
        assert_eq!(call(&ctx, &mut memory, "PlaySoundA", &[0x6000, 0, u64::from(SND_FILENAME | SND_ASYNC | SND_NODEFAULT)]), 0);
        assert!(ctx.shared.borrow().audio.play_sound.is_none());
        let _ = memory.write_bytes(0x6000, b"SystemAsterisk\0");
        assert_eq!(call(&ctx, &mut memory, "PlaySoundA", &[0x6000, 0, u64::from(SND_ASYNC)]), 1);
        assert!(ctx.shared.borrow().audio.play_sound.is_some(), "the chime");
        // PlaySound(NULL) stops it.
        assert_eq!(call(&ctx, &mut memory, "PlaySoundA", &[0, 0, 0]), 1);
        assert!(ctx.shared.borrow().audio.play_sound.is_none());
    }
}
