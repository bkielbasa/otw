//! WINMM's sound: the `waveOut` functions (one device, any PCM or float
//! format the mixer takes), `PlaySound`/`sndPlaySound`, and recording
//! with the `waveIn` functions (one device: the sound card's input).
//!
//! A buffer handed to `waveOutWrite` is copied into the device's stream
//! in the mixer at once; it is marked done (`WHDR_DONE`) and the program
//! told (`WOM_DONE`, by the callback it chose) when the mixer has played
//! its last frame.
//!
//! A buffer handed to `waveInAddBuffer` waits in the device's queue; once
//! started, what the recorder (`crate::audio::input`) takes is written
//! into the first buffer in the program's format, and a full buffer is
//! done (`WIM_DATA`) with its `dwBytesRecorded` set. Stopping returns the
//! buffer being filled; resetting returns them all.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, VecDeque};

use super::{Notice, State};
use crate::{
    audio::{format::Format, mixer, wav},
    win32::{unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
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
pub const WIM_OPEN: u32 = 0x3BE;
pub const WIM_CLOSE: u32 = 0x3BF;
pub const WIM_DATA: u32 = 0x3C0;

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

/// How a device tells the program: its callback, the instance value it
/// gave, and its callback thread (`Callbacks`, for a function: 0 when it
/// has none).
#[derive(Clone, Copy, Debug)]
pub struct Notify {
    callback: Callback,
    instance: u64,
    token: u32,
}

/// An open `waveOut` device.
#[derive(Debug)]
pub struct WaveOut {
    pub stream: u32,
    pub format: Format,
    notify: Notify,
    /// Buffers written and not yet done: (WAVEHDR address, the stream's
    /// frame count when its last frame has played).
    queue: VecDeque<(u64, u64)>,
    /// Frames written since the device opened (or was reset).
    written: u64,
    paused: bool,
}

/// An open `waveIn` device.
#[derive(Debug)]
pub struct WaveIn {
    /// Its stream in the recorder.
    pub stream: u32,
    pub format: Format,
    notify: Notify,
    /// Buffers added and not yet done (WAVEHDR addresses, whole: a 64-bit
    /// program's may be above 4 GiB, #2028), the first being filled.
    queue: VecDeque<u64>,
    /// Bytes in the first buffer so far.
    filled: u32,
    started: bool,
}

/// What a callback thread calls: a device's function and its arguments
/// for each message, in turn (as on Windows, on a thread of their own:
/// the function may wait for what the program's own threads hold). The
/// endpoints' notification clients (`wasapi`, #501) are called the same
/// way, each call with a method of its own.
#[derive(Debug, Default)]
pub struct Callbacks {
    pub function: u64,
    /// The functions to call, and their arguments, in turn.
    pub queue: VecDeque<(u64, Vec<u64>)>,
    /// Until WOM_CLOSE: then the thread ends once it has called it.
    pub open: bool,
}

/// Tell the program `message` by the device's callback.
fn tell(notices: &mut Vec<Notice>, callbacks: &mut HashMap<u32, Callbacks>, device: Notify, handle: u32, message: u32, parameter: u64) {
    if let Some(thread) = callbacks.get_mut(&device.token) {
        thread.queue.push_back((thread.function, vec![u64::from(handle), u64::from(message), device.instance, parameter, 0]));
        thread.open &= message != WOM_CLOSE && message != WIM_CLOSE;
        return;
    }
    notices.extend(notice(device, handle, message, parameter));
}

/// The callback threads off the CPU with nothing to call, and the token
/// of the device each waits for (#2254). A thread that came off with no
/// wait filed was ready at every look of the scheduler, and its call was
/// made again each time, for as long as its device was open.
#[derive(Default)]
pub struct CallbackWaits(HashMap<u32, u32>);

/// The calling callback thread comes off the CPU, if it can, until its
/// device `token` has a callback queued for it or closes
/// (`callback_ready`); its call is made again then.
fn off_cpu(ctx: &ApiContext, memory: &mut dyn GuestMemory, token: u32) -> bool {
    let thread = memory.current_thread();
    if !memory.suspend_thread() {
        return false;
    }
    ctx.shared.borrow_mut().ext.get_mut::<CallbackWaits>().0.insert(thread, token);
    true
}

/// Callback thread `thread` runs again: it no longer waits.
fn on_cpu(ctx: &ApiContext, thread: u32) {
    if let Some(waits) = ctx.shared.borrow_mut().ext.find_mut::<CallbackWaits>() {
        waits.0.remove(&thread);
    }
}

/// Whether `thread`, a callback thread off the CPU, has something to do
/// (a callback queued, its device closed or gone); None when it is not
/// one waiting so. The scheduler's look (`Dll::wait_ready`): the thread
/// that queues the callback is the one that looks (the sound's poll runs
/// in its wait), so no wake is needed.
pub fn callback_ready(shared: &crate::win32::SharedState, thread: u32) -> Option<bool> {
    let token = *shared.ext.find::<CallbackWaits>()?.0.get(&thread)?;
    let waits = shared.ext.find::<crate::win32::audio::State>().and_then(|state| state.callbacks.get(&token)).is_some_and(|c| c.queue.is_empty() && c.open);
    Some(!waits)
}

/// A device's callback thread (`OTW_WaveCallbacks(token)`, its start, and
/// where each callback returns): it goes on in the next queued callback as
/// its own code, returning here, or waits a little, until the device
/// closes. Nothing of OTW's is under a callback, so one that waits (for a
/// lock another thread holds, say) comes off the CPU, even when that thread
/// is below it on the host stack (#245).
pub fn callback_thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, token: u32) -> u32 {
    use crate::win32::own_code;
    let thread = memory.current_thread();
    let (start, token) = match own_code::running(ctx, thread) {
        Some(running) => (running.start, running.state[0] as u32),
        None => match own_code::start(memory) {
            Some(start) => (start, token),
            None => return callback_loop(ctx, memory, token),
        },
    };
    own_code::keep(ctx, thread, own_code::Running { start, state: [u64::from(token), 0] });
    let back = u64::from(ctx.builtin_proc("OTW_WaveCallbacks"));
    loop {
        on_cpu(ctx, thread);
        super::poll(ctx, memory);
        let next = {
            let mut shared = ctx.shared.borrow_mut();
            shared.ext.get_mut::<crate::win32::audio::State>().callbacks.get_mut(&token).map(|thread| (thread.queue.pop_front(), thread.open))
        };
        let Some((call, open)) = next else {
            own_code::forget(ctx, thread);
            own_code::finish(memory, start, 0);
            return 0;
        };
        if let Some((function, args)) = call {
            if back != 0 && own_code::enter(memory, start, function, &args, back) {
                return 0;
            }
            let _ = memory.call_guest_at(function, &args);
            continue;
        }
        if !open {
            ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().callbacks.remove(&token);
            own_code::forget(ctx, thread);
            own_code::finish(memory, start, 0);
            return 0;
        }
        // Off the CPU (this call is made again when the thread next runs),
        // or a short sleep while the program's other threads run.
        if off_cpu(ctx, memory, token) {
            return 0;
        }
        // (The process ending: a wait returns at once, and this loop
        // would go round for good holding the process's lock, #472.)
        if crate::win32::sync::ending(ctx, memory) {
            return 0;
        }
        let _ = super::api(ctx, memory, "KERNEL32.dll", "Sleep", &[2]);
    }
}

/// The same, each callback called into from here: where the runner cannot
/// say where the thread is.
fn callback_loop(ctx: &ApiContext, memory: &mut dyn GuestMemory, token: u32) -> u32 {
    loop {
        on_cpu(ctx, memory.current_thread());
        super::poll(ctx, memory);
        let (calls, open) = {
            let mut shared = ctx.shared.borrow_mut();
            let Some(thread) = shared.ext.get_mut::<crate::win32::audio::State>().callbacks.get_mut(&token) else { return 0 };
            (thread.queue.drain(..).collect::<Vec<_>>(), thread.open)
        };
        for (function, args) in calls {
            let _ = memory.call_guest_at(function, &args);
        }
        if !open {
            ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().callbacks.remove(&token);
            return 0;
        }
        // Off the CPU (this call is made again when the thread next runs),
        // or a short sleep while the program's other threads run.
        if off_cpu(ctx, memory, token) {
            return 0;
        }
        // (The process ending: a wait returns at once, and this loop
        // would go round for good holding the process's lock, #472.)
        if crate::win32::sync::ending(ctx, memory) {
            return 0;
        }
        let _ = super::api(ctx, memory, "KERNEL32.dll", "Sleep", &[2]);
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "waveOutGetNumDevs" | "waveInGetNumDevs" | "midiOutGetNumDevs" | "midiInGetNumDevs" | "auxGetNumDevs"
        | "mixerGetNumDevs" | "joyGetNumDevs" => 0,
        "waveOutReset" | "waveOutPause" | "waveOutRestart" | "waveOutBreakLoop" | "waveOutClose" | "waveInStart"
        | "waveInStop" | "waveInReset" | "waveInClose" => 1,
        "waveOutGetVolume" | "waveOutSetVolume" | "waveOutGetID" | "sndPlaySoundA" | "sndPlaySoundW" | "waveInGetID" => 2,
        "waveOutPrepareHeader" | "waveOutUnprepareHeader" | "waveOutWrite" | "waveOutGetPosition"
        | "waveOutGetDevCapsA" | "waveOutGetDevCapsW" | "waveOutGetErrorTextA" | "waveOutGetErrorTextW"
        | "PlaySoundA" | "PlaySoundW" | "PlaySound" | "waveInGetDevCapsA" | "waveInGetDevCapsW"
        | "auxGetDevCapsA" | "auxGetDevCapsW" | "waveInPrepareHeader"
        | "waveInUnprepareHeader" | "waveInAddBuffer" | "waveInGetPosition" | "waveInGetErrorTextA"
        | "waveInGetErrorTextW" => 3,
        // waveOutGetPitch(hwo, &pitch) and its three siblings.
        "waveOutGetPitch" | "waveOutSetPitch" | "waveOutGetPlaybackRate" | "waveOutSetPlaybackRate" => 2,
        "waveOutMessage" | "waveInMessage" => 4,
        // midiOutOpen(&handle, device, callback, instance, flags) is
        // midi.rs's (five, #2197).
        "waveOutOpen" | "waveInOpen" => 6,
        _ => return None,
    })
}

/// Where a WAVEHDR's fields are: (buffer length, flags).
fn header_fields(memory: &dyn GuestMemory) -> (u32, u32) {
    if memory.ptr_size() == 8 {
        (8, 24)
    } else {
        (4, 16)
    }
}

/// Where a WAVEHDR's `dwBytesRecorded` is (after `dwBufferLength`).
fn recorded_field(memory: &dyn GuestMemory) -> u32 {
    header_fields(memory).0 + 4
}

fn read_flags(memory: &mut dyn GuestMemory, header: u64) -> u32 {
    let at = header + u64::from(header_fields(memory).1);
    memory.read_u32_at(at).unwrap_or(0)
}

fn write_flags(memory: &mut dyn GuestMemory, header: u64, flags: u32) {
    let at = header + u64::from(header_fields(memory).1);
    let _ = memory.write_u32_at(at, flags);
}

/// The notice for `message` by a device's callback.
fn notice(device: Notify, handle: u32, message: u32, parameter: u64) -> Option<Notice> {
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

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], count: usize) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u32| Some(ApiOutcome::wide(u64::from(value), count));
    super::poll(ctx, memory);
    match name {
        "waveOutGetNumDevs" | "waveInGetNumDevs" => ok(1),
        // No MIDI, auxiliary devices or joysticks.
        "midiOutGetNumDevs" | "midiInGetNumDevs" | "auxGetNumDevs" | "mixerGetNumDevs" | "joyGetNumDevs" => ok(0),
        "auxGetDevCapsA" | "auxGetDevCapsW" => {
            ok(MMSYSERR_BADDEVICEID)
        }
        "waveInGetDevCapsA" | "waveInGetDevCapsW" => {
            if p(0) != 0 && p(0) != WAVE_MAPPER && !owns_in(ctx, p(0)) {
                return ok(MMSYSERR_BADDEVICEID);
            }
            let caps = input_caps(name.ends_with('W'));
            let size = (p(2) as usize).min(caps.len());
            let _ = memory.write_bytes_at(arg(1), &caps[..size]);
            ok(MMSYSERR_NOERROR)
        }
        name if name.starts_with("waveIn") => wave_in(ctx, memory, name, a, count),
        "waveOutGetDevCapsA" | "waveOutGetDevCapsW" => {
            // (device, &caps, size)
            if p(0) != 0 && p(0) != WAVE_MAPPER && !owns(ctx, p(0)) {
                return ok(MMSYSERR_BADDEVICEID);
            }
            let caps = device_caps(name.ends_with('W'));
            let size = (p(2) as usize).min(caps.len());
            let _ = memory.write_bytes_at(arg(1), &caps[..size]);
            ok(MMSYSERR_NOERROR)
        }
        "waveOutGetErrorTextA" | "waveOutGetErrorTextW" => ok(write_error_text(memory, p(0), arg(1), p(2), name.ends_with('W'))),
        "waveOutOpen" => ok(open(ctx, memory, arg(0), p(1), arg(2), arg(3), arg(4), p(5))),
        "waveOutClose" => {
            let handle = p(0);
            let Some(device) = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_outs.get(&handle).map(|d| (d.queue.len(), d.stream)) else {
                return ok(MMSYSERR_INVALHANDLE);
            };
            if device.0 > 0 {
                return ok(WAVERR_STILLPLAYING);
            }
            mixer::with(|m| m.close(device.1));
            let mut shared = ctx.shared.borrow_mut();
            let State { wave_outs, notices, callbacks, .. } = shared.ext.get_mut::<crate::win32::audio::State>();
            if let Some(device) = wave_outs.remove(&handle) {
                tell(notices, callbacks, device.notify, handle, WOM_CLOSE, 0);
            }
            ok(MMSYSERR_NOERROR)
        }
        "waveOutPrepareHeader" | "waveOutUnprepareHeader" => {
            if !owns(ctx, p(0)) {
                return ok(MMSYSERR_INVALHANDLE);
            }
            if arg(1) == 0 {
                return ok(MMSYSERR_INVALPARAM);
            }
            let flags = read_flags(memory, arg(1));
            if name == "waveOutPrepareHeader" {
                write_flags(memory, arg(1), flags | WHDR_PREPARED);
            } else {
                if flags & WHDR_INQUEUE != 0 {
                    return ok(WAVERR_STILLPLAYING);
                }
                write_flags(memory, arg(1), flags & !WHDR_PREPARED);
            }
            ok(MMSYSERR_NOERROR)
        }
        "waveOutWrite" => ok(write(ctx, memory, p(0), arg(1))),
        "waveOutPause" | "waveOutRestart" => {
            let pause = name == "waveOutPause";
            let mut shared = ctx.shared.borrow_mut();
            let Some(device) = shared.ext.get_mut::<crate::win32::audio::State>().wave_outs.get_mut(&p(0)) else {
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
            let Some((stream, format)) = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_outs.get(&p(0)).map(|d| (d.stream, d.format)) else {
                return ok(MMSYSERR_INVALHANDLE);
            };
            if p(2) < 8 {
                return ok(MMSYSERR_INVALPARAM);
            }
            let played = mixer::with(|m| m.played(stream));
            let (kind, value) = position(memory.read_u32_at(arg(1)).unwrap_or(0), played, &format);
            let _ = memory.write_u32_at(arg(1), kind);
            let _ = memory.write_u32_at(arg(1) + 4, value);
            ok(MMSYSERR_NOERROR)
        }
        "waveOutGetVolume" => {
            let volume = match ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_outs.get(&p(0)) {
                Some(device) => mixer::with(|m| m.stream(device.stream).map(|s| to_word(s.volume))).unwrap_or(u32::MAX),
                None => ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_volume.unwrap_or(u32::MAX),
            };
            let _ = memory.write_u32_at(arg(1), volume);
            ok(MMSYSERR_NOERROR)
        }
        "waveOutSetVolume" => {
            let volume = from_word(p(1));
            let mut shared = ctx.shared.borrow_mut();
            match shared.ext.get_mut::<crate::win32::audio::State>().wave_outs.get(&p(0)) {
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
                    shared.ext.get_mut::<crate::win32::audio::State>().wave_volume = Some(p(1));
                    let streams: Vec<u32> = shared.ext.get_mut::<crate::win32::audio::State>().wave_outs.values().map(|d| d.stream).collect();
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
            let _ = memory.write_u32_at(arg(1), 0);
            ok(MMSYSERR_NOERROR)
        }
        "waveOutMessage" | "waveOutGetPitch" | "waveOutSetPitch" | "waveOutGetPlaybackRate" | "waveOutSetPlaybackRate" => {
            ok(MMSYSERR_NOTSUPPORTED)
        }
        "PlaySoundA" | "PlaySound" => ok(play_sound(ctx, memory, arg(0), p(1), p(2), false)),
        "PlaySoundW" => ok(play_sound(ctx, memory, arg(0), p(1), p(2), true)),
        // sndPlaySound(sound, flags): PlaySound without a module.
        "sndPlaySoundA" => ok(play_sound(ctx, memory, arg(0), 0, p(1), false)),
        "sndPlaySoundW" => ok(play_sound(ctx, memory, arg(0), 0, p(1), true)),
        _ => None,
    }
}

fn owns(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_outs.contains_key(&handle)
}

fn owns_in(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_ins.contains_key(&handle)
}

/// `wave*GetErrorText(error, text, capacity)`.
fn write_error_text(memory: &mut dyn GuestMemory, error: u32, at: u64, capacity: u32, wide: bool) -> u32 {
    let text = error_text(error);
    let capacity = capacity as usize;
    if capacity == 0 || at == 0 {
        return MMSYSERR_INVALPARAM;
    }
    if wide {
        let units: Vec<u16> = text.encode_utf16().take(capacity - 1).collect();
        unicode::write_wide_at(memory, at, &units, true);
    } else {
        let mut bytes: Vec<u8> = text.bytes().take(capacity - 1).collect();
        bytes.push(0);
        let _ = memory.write_bytes_at(at, &bytes);
    }
    MMSYSERR_NOERROR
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

/// The recording device's name.
pub const INPUT_NAME: &str = "Line In (OTW Audio)";

/// WAVEINCAPSA or WAVEINCAPSW: the name, every format, stereo.
fn input_caps(wide: bool) -> Vec<u8> {
    let mut caps = device_caps(wide);
    let name_end = 8 + if wide { 64 } else { 32 };
    let mut name: Vec<u8> = if wide {
        INPUT_NAME.encode_utf16().flat_map(u16::to_le_bytes).collect()
    } else {
        INPUT_NAME.as_bytes().to_vec()
    };
    name.resize(name_end - 8, 0);
    caps[8..name_end].copy_from_slice(&name);
    // No dwSupport: dwFormats, wChannels, wReserved1.
    caps.truncate(name_end + 8);
    caps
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
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, device: u32, format: u64, callback: u64, instance: u64, flags: u32) -> u32 {
    if device != 0 && device != WAVE_MAPPER {
        return MMSYSERR_BADDEVICEID;
    }
    if format == 0 {
        return MMSYSERR_INVALPARAM;
    }
    let Some(format) = read_format(memory, format) else {
        return WAVERR_BADFORMAT;
    };
    if flags & WAVE_FORMAT_QUERY != 0 {
        return MMSYSERR_NOERROR;
    }
    if out == 0 {
        return MMSYSERR_INVALPARAM;
    }
    let (owner, name) = (super::pid(ctx), super::stream_name(ctx));
    let volume = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_volume;
    let stream = mixer::with(|m| {
        let id = m.open(owner, format.rate, &name);
        if let (Some(volume), Some(s)) = (volume, m.stream_mut(id)) {
            s.volume = from_word(volume);
        }
        id
    });
    let handle = ctx.shared.borrow_mut().alloc_handle();
    let notify = notify_for(ctx, memory, handle, callback, instance, flags);
    let mut shared = ctx.shared.borrow_mut();
    let device = WaveOut { stream, format, notify, queue: VecDeque::new(), written: 0, paused: false };
    let State { wave_outs, notices, callbacks, .. } = shared.ext.get_mut::<crate::win32::audio::State>();
    tell(notices, callbacks, notify, handle, WOM_OPEN, 0);
    wave_outs.insert(handle, device);
    drop(shared);
    let _ = memory.write_ptr_at(out, u64::from(handle));
    MMSYSERR_NOERROR
}

/// How the device `handle` tells the program, by the callback it chose
/// (`flags`): a function is called on a thread of the device's own.
fn notify_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, callback: u64, instance: u64, flags: u32) -> Notify {
    let callback = match flags & CALLBACK_TYPEMASK {
        CALLBACK_WINDOW => Callback::Window(callback as u32),
        CALLBACK_THREAD => Callback::Thread(callback as u32),
        CALLBACK_FUNCTION => Callback::Function(callback),
        CALLBACK_EVENT => Callback::Event(callback as u32),
        _ => Callback::None,
    };
    let mut token = 0;
    if let Callback::Function(function) = callback {
        let start = ctx.builtin_proc("OTW_WaveCallbacks");
        if crate::win32::callback_stacks::thread(ctx, memory, start, handle).is_some() {
            token = handle;
            ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().callbacks.insert(token, Callbacks { function, queue: VecDeque::new(), open: true });
        }
    }
    Notify { callback, instance, token }
}

/// A WAVEFORMATEX a program gave, if the mixer and recorder take it.
fn read_format(memory: &mut dyn GuestMemory, format: u64) -> Option<Format> {
    let size = memory.read_u32_at(format + 16).map_or(0, |cb| cb & 0xFFFF);
    let bytes = memory.read_bytes_at(format, 18 + size.min(64) as usize).unwrap_or_default();
    Format::parse(&bytes).filter(Format::supported)
}

/// The `waveIn` functions.
fn wave_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], count: usize) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u32| Some(ApiOutcome::wide(u64::from(value), count));
    let handle = p(0);
    let known = owns_in(ctx, handle);
    match name {
        "waveInOpen" => ok(open_in(ctx, memory, arg(0), p(1), arg(2), arg(3), arg(4), p(5))),
        "waveInGetErrorTextA" | "waveInGetErrorTextW" => ok(write_error_text(memory, p(0), arg(1), p(2), name.ends_with('W'))),
        _ if !known => ok(MMSYSERR_INVALHANDLE),
        "waveInClose" => {
            let busy = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_ins.get(&handle).is_some_and(|d| !d.queue.is_empty());
            if busy {
                return ok(WAVERR_STILLPLAYING);
            }
            let mut shared = ctx.shared.borrow_mut();
            let State { wave_ins, notices, callbacks, .. } = shared.ext.get_mut::<crate::win32::audio::State>();
            if let Some(device) = wave_ins.remove(&handle) {
                crate::audio::input::with(|r| r.close(device.stream));
                tell(notices, callbacks, device.notify, handle, WIM_CLOSE, 0);
            }
            ok(MMSYSERR_NOERROR)
        }
        "waveInPrepareHeader" | "waveInUnprepareHeader" => {
            if arg(1) == 0 {
                return ok(MMSYSERR_INVALPARAM);
            }
            let flags = read_flags(memory, arg(1));
            if name == "waveInPrepareHeader" {
                write_flags(memory, arg(1), flags | WHDR_PREPARED);
            } else {
                if flags & WHDR_INQUEUE != 0 {
                    return ok(WAVERR_STILLPLAYING);
                }
                write_flags(memory, arg(1), flags & !WHDR_PREPARED);
            }
            ok(MMSYSERR_NOERROR)
        }
        "waveInAddBuffer" => {
            let header = arg(1);
            if header == 0 {
                return ok(MMSYSERR_INVALPARAM);
            }
            let flags = read_flags(memory, header);
            if flags & WHDR_PREPARED == 0 {
                return ok(WAVERR_UNPREPARED);
            }
            if flags & WHDR_INQUEUE != 0 {
                return ok(WAVERR_STILLPLAYING);
            }
            let at = header + u64::from(recorded_field(memory));
            let _ = memory.write_u32_at(at, 0);
            write_flags(memory, header, (flags | WHDR_INQUEUE) & !WHDR_DONE);
            if let Some(device) = ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().wave_ins.get_mut(&handle) {
                device.queue.push_back(header);
            }
            poll_in(ctx, memory);
            ok(MMSYSERR_NOERROR)
        }
        "waveInStart" | "waveInStop" => {
            let start = name == "waveInStart";
            let stream = {
                let mut shared = ctx.shared.borrow_mut();
                let device = shared.ext.get_mut::<crate::win32::audio::State>().wave_ins.get_mut(&handle).expect("known");
                device.started = start;
                device.stream
            };
            if !start {
                // What has been recorded goes into the buffers first.
                poll_in(ctx, memory);
            }
            crate::audio::input::with(|r| r.set_running(stream, start));
            if !start {
                // The buffer being filled is done, with what it has.
                finish_in(ctx, memory, handle, false);
            }
            ok(MMSYSERR_NOERROR)
        }
        "waveInReset" => {
            let stream = {
                let mut shared = ctx.shared.borrow_mut();
                let device = shared.ext.get_mut::<crate::win32::audio::State>().wave_ins.get_mut(&handle).expect("known");
                device.started = false;
                device.stream
            };
            crate::audio::input::with(|r| {
                r.set_running(stream, false);
                r.reset(stream);
            });
            finish_in(ctx, memory, handle, true);
            ok(MMSYSERR_NOERROR)
        }
        "waveInGetPosition" => {
            let (stream, format) = {
                let shared = ctx.shared.borrow();
                let device = &shared.ext.get::<crate::win32::audio::State>().wave_ins[&handle];
                (device.stream, device.format)
            };
            if p(2) < 8 {
                return ok(MMSYSERR_INVALPARAM);
            }
            let recorded = crate::audio::input::with(|r| r.recorded(stream));
            let (kind, value) = position(memory.read_u32_at(arg(1)).unwrap_or(0), recorded, &format);
            let _ = memory.write_u32_at(arg(1), kind);
            let _ = memory.write_u32_at(arg(1) + 4, value);
            ok(MMSYSERR_NOERROR)
        }
        "waveInGetID" => {
            let _ = memory.write_u32_at(arg(1), 0);
            ok(MMSYSERR_NOERROR)
        }
        _ => ok(MMSYSERR_NOTSUPPORTED),
    }
}

/// `waveInOpen(&handle, device, format, callback, instance, flags)`.
#[allow(clippy::too_many_arguments)]
fn open_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, device: u32, format: u64, callback: u64, instance: u64, flags: u32) -> u32 {
    if device != 0 && device != WAVE_MAPPER {
        return MMSYSERR_BADDEVICEID;
    }
    if format == 0 {
        return MMSYSERR_INVALPARAM;
    }
    let Some(format) = read_format(memory, format) else { return WAVERR_BADFORMAT };
    if flags & WAVE_FORMAT_QUERY != 0 {
        return MMSYSERR_NOERROR;
    }
    if out == 0 {
        return MMSYSERR_INVALPARAM;
    }
    let (owner, name) = (super::pid(ctx), super::stream_name(ctx));
    let stream = crate::audio::input::with(|r| r.open(owner, format.rate, &name));
    let handle = ctx.shared.borrow_mut().alloc_handle();
    let notify = notify_for(ctx, memory, handle, callback, instance, flags);
    let mut shared = ctx.shared.borrow_mut();
    let device = WaveIn { stream, format, notify, queue: VecDeque::new(), filled: 0, started: false };
    let State { wave_ins, notices, callbacks, .. } = shared.ext.get_mut::<crate::win32::audio::State>();
    tell(notices, callbacks, notify, handle, WIM_OPEN, 0);
    wave_ins.insert(handle, device);
    drop(shared);
    let _ = memory.write_ptr_at(out, u64::from(handle));
    MMSYSERR_NOERROR
}

/// Give back the buffer being filled (if it has anything, or `all`), or
/// every buffer (`all`), done, with what was recorded into them.
fn finish_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, all: bool) {
    let done: Vec<u64> = {
        let mut shared = ctx.shared.borrow_mut();
        let State { wave_ins, notices, callbacks, .. } = shared.ext.get_mut::<crate::win32::audio::State>();
        let Some(device) = wave_ins.get_mut(&handle) else { return };
        let done: Vec<u64> = if all {
            device.queue.drain(..).collect()
        } else if device.filled > 0 {
            device.queue.pop_front().into_iter().collect()
        } else {
            Vec::new()
        };
        device.filled = 0;
        for &header in &done {
            tell(notices, callbacks, device.notify, handle, WIM_DATA, header);
        }
        done
    };
    for header in done {
        let flags = read_flags(memory, header);
        write_flags(memory, header, (flags & !WHDR_INQUEUE) | WHDR_DONE);
    }
}

/// Write what the recorder has into the started devices' buffers; a full
/// buffer is done.
pub fn poll_in(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let handles: Vec<u32> = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_ins.iter().filter(|(_, d)| d.started && !d.queue.is_empty()).map(|(&h, _)| h).collect();
    let (length_at, recorded_at) = (u64::from(header_fields(memory).0), u64::from(recorded_field(memory)));
    for handle in handles {
        loop {
            let Some((stream, format, header, filled)) = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_ins.get(&handle).and_then(|d| Some((d.stream, d.format, *d.queue.front()?, d.filled))) else {
                break;
            };
            let block = format.block_align() as u32;
            let length = memory.read_u32_at(header + length_at).unwrap_or(0) / block * block;
            let want = (length.saturating_sub(filled) / block) as usize;
            let frames = crate::audio::input::with(|r| r.read(stream, want));
            let bytes = crate::audio::format::encode(&frames, &format);
            // (lpData whole: a 64-bit program's buffer may be above 4 GiB.)
            let data = memory.read_ptr_at(header).unwrap_or(0);
            if !bytes.is_empty() {
                let _ = memory.write_bytes_at(data + u64::from(filled), &bytes);
            }
            let filled = filled + bytes.len() as u32;
            let _ = memory.write_u32_at(header + recorded_at, filled);
            let full = filled + block > length;
            {
                let mut shared = ctx.shared.borrow_mut();
                let State { wave_ins, notices, callbacks, .. } = shared.ext.get_mut::<crate::win32::audio::State>();
                let Some(device) = wave_ins.get_mut(&handle) else { break };
                if !full {
                    device.filled = filled;
                    break;
                }
                device.queue.pop_front();
                device.filled = 0;
                tell(notices, callbacks, device.notify, handle, WIM_DATA, header);
            }
            let flags = read_flags(memory, header);
            write_flags(memory, header, (flags & !WHDR_INQUEUE) | WHDR_DONE);
        }
    }
}

/// `waveOutWrite(device, header, size)`.
fn write(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, header: u64) -> u32 {
    let Some((stream, format, paused)) = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_outs.get(&handle).map(|d| (d.stream, d.format, d.paused)) else {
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
    // (lpData whole: a 64-bit program's buffer may be above 4 GiB.)
    let data = memory.read_ptr_at(header).unwrap_or(0);
    let length = memory.read_u32_at(header + u64::from(header_fields(memory).0)).unwrap_or(0);
    let bytes = memory.read_bytes_at(data, length as usize).unwrap_or_default();
    let frames = crate::audio::format::decode(&bytes, &format);
    write_flags(memory, header, (flags | WHDR_INQUEUE) & !WHDR_DONE);
    mixer::with(|m| {
        m.write(stream, &frames);
        if !paused {
            m.set_running(stream, true);
        }
    });
    let mut shared = ctx.shared.borrow_mut();
    if let Some(device) = shared.ext.get_mut::<crate::win32::audio::State>().wave_outs.get_mut(&handle) {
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
fn reset(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let State { wave_outs, notices, callbacks, .. } = shared.ext.get_mut::<crate::win32::audio::State>();
    let Some(device) = wave_outs.get_mut(&handle) else {
        return MMSYSERR_INVALHANDLE;
    };
    mixer::with(|m| {
        m.reset(device.stream);
        m.set_running(device.stream, !device.paused);
    });
    device.written = 0;
    let headers: Vec<u64> = device.queue.drain(..).map(|(h, _)| h).collect();
    for &header in &headers {
        tell(notices, callbacks, device.notify, handle, WOM_DONE, header);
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
pub fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    poll_in(ctx, memory);
    let mut done: Vec<u64> = Vec::new();
    {
        let mut shared = ctx.shared.borrow_mut();
        let State { wave_outs, notices, play_sound, callbacks, .. } = shared.ext.get_mut::<crate::win32::audio::State>();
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
                    tell(notices, callbacks, device.notify, handle, WOM_DONE, header);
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
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().play_sound = Some(stream);
}

/// Stop `PlaySound`'s sound.
fn stop(ctx: &ApiContext) {
    if let Some(stream) = ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().play_sound.take() {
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
fn sound_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, sound: u64, module: u32, flags: u32, wide: bool) -> Result<Vec<u8>, bool> {
    if flags & SND_RESOURCE == SND_RESOURCE {
        return resource(ctx, memory, module, sound, wide).ok_or(false);
    }
    if flags & SND_MEMORY != 0 {
        let size = memory.read_u32_at(sound + 4).unwrap_or(0).min(256 << 20);
        return memory.read_bytes_at(sound, size as usize + 8).ok_or(false);
    }
    if flags & SND_ALIAS_ID == SND_ALIAS_ID {
        return Err(true);
    }
    let name = if wide {
        String::from_utf16_lossy(&unicode::read_wstr_at(memory, sound))
    } else {
        String::from_utf8_lossy(&crate::win32::crt::read_path_at(ctx, memory, sound)).into_owned()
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
fn resource(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, name: u64, wide: bool) -> Option<Vec<u8>> {
    let kind = ctx.shared.borrow_mut().heap.alloc(16)?;
    if wide {
        unicode::write_wide(memory, kind, &"WAVE".encode_utf16().collect::<Vec<_>>(), true);
    } else {
        let _ = memory.write_bytes(kind, b"WAVE\0");
    }
    let find = if wide { "FindResourceW" } else { "FindResourceA" };
    // (The name whole, as the call's own: a 64-bit program's above 4 GiB.)
    let whole = [u64::from(module), name, u64::from(kind)];
    let found = crate::win32::x64::as_call(ctx, &whole, || super::api(ctx, memory, "KERNEL32.dll", find, &[module, name as u32, kind]));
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
fn play_sound(ctx: &ApiContext, memory: &mut dyn GuestMemory, sound: u64, module: u32, flags: u32, wide: bool) -> u32 {
    if sound == 0 && flags & SND_ALIAS_ID != SND_ALIAS_ID {
        stop(ctx);
        return 1;
    }
    if flags & SND_NOSTOP != 0 {
        let playing = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().play_sound.is_some_and(|s| !mixer::with(|m| m.drained(s)));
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
        super::play_and_wait(ctx, memory, &frames, rate);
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
        // (As a test before may have left them: one output at full volume.)
        mixer::with(|m| {
            m.attach_hardware("test");
            m.outputs = crate::audio::outputs::Outputs::new();
            m.set_master(1.0, false);
        });
        crate::audio::input::with(|r| r.set_level(1.0, false));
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
        read_flags(memory, u64::from(at))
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
            assert!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_outs.is_empty());
        }
    }

    #[test]
    fn the_callback_thread_goes_on_in_each_callback_as_its_own_code() {
        // #245: the callbacks were called from inside OTW_WaveCallbacks, a
        // call into the program from OTW's code, where the thread cannot
        // come off the CPU (a callback that took a lock another thread
        // held, below it on the host stack, waited for good). The thread
        // goes on in each callback instead, returning into
        // OTW_WaveCallbacks, which goes on in the next or waits.
        use crate::win32::own_code::testing::Noting;
        let _mixer = mixer_lock();
        for wide in [true, false] {
            let mut ctx = ApiContext::default();
            ctx.builtin = std::rc::Rc::new([("OTW_WaveCallbacks".to_string(), 0x7000_0400)].into_iter().collect());
            let mut memory = Noting::new(wide);
            format(&mut memory.memory, 48_000, 1);
            let flags = u64::from(CALLBACK_FUNCTION);
            assert_eq!(super::super::call(&ctx, &mut memory, "WINMM.dll", "waveOutOpen", &[0x900, WAVE_MAPPER as u64, 0x1000, 0x40_1000, 0x77, flags]).unwrap().value, 0);
            let device = memory.read_u32(0x900).unwrap();
            assert_eq!(memory.threads, vec![(0x7000_0400, device)]);
            assert_eq!(memory.stacks, [0x10_0000], "what the program's header reserves (#2595)");
            let thread = |memory: &mut Noting, token: u64| super::super::call(&ctx, memory, "KERNEL32.dll", "OTW_WaveCallbacks", &[token]).unwrap();
            // Where the new thread enters the callback: (handle, WOM_OPEN,
            // instance, 0, 0), returning into OTW_WaveCallbacks.
            memory.at_entry(0x6ad0_ff38, 0x7000_0010);
            thread(&mut memory, u64::from(device));
            let (function, args, back) = if wide {
                let full = memory.resumed_full.clone().expect("goes on in the callback");
                let back = memory.read_u64(full.gpr[4] as u32).unwrap();
                (full.rip, vec![full.gpr[1], full.gpr[2], full.gpr[8], full.gpr[9]], back)
            } else {
                let resume = memory.resumed.expect("goes on in the callback");
                let args = (0..4).map(|i| u64::from(memory.read_u32(resume.esp + 4 + 4 * i).unwrap())).collect();
                (u64::from(resume.eip), args, u64::from(memory.read_u32(resume.esp).unwrap()))
            };
            assert_eq!((function, back), (0x40_1000, 0x7000_0400));
            assert_eq!(args, vec![u64::from(device), u64::from(WOM_OPEN), 0x77, 0]);
            // Back with nothing queued: off the CPU, to look again.
            memory.returned(0);
            memory.suspends = true;
            thread(&mut memory, 0xdead);
            assert!(memory.suspended && memory.resumed.is_none() && memory.resumed_full.is_none());
            // Closed: WOM_CLOSE, then the thread ends where it started.
            assert_eq!(super::super::call(&ctx, &mut memory, "WINMM.dll", "waveOutClose", &[u64::from(device)]).unwrap().value, 0);
            thread(&mut memory, 0xdead);
            let message = if wide {
                memory.resumed_full.as_ref().unwrap().gpr[2]
            } else {
                let esp = memory.resumed.unwrap().esp;
                u64::from(memory.read_u32(esp + 8).unwrap())
            };
            assert_eq!(message, u64::from(WOM_CLOSE));
            memory.returned(0);
            thread(&mut memory, 0xdead);
            let end = if wide { memory.resumed_full.as_ref().unwrap().rip } else { u64::from(memory.resumed.unwrap().eip) };
            assert_eq!(end, 0x7000_0010);
            assert!(memory.calls.is_empty(), "no call into the program from OTW's code: {:x?}", memory.calls);
            assert!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().callbacks.is_empty());
            assert_eq!(crate::win32::own_code::running(&ctx, memory.thread), None);
        }
    }

    #[test]
    fn the_callback_thread_calls_the_callbacks_itself_where_the_runner_cannot_say_where_it_is() {
        use crate::win32::own_code::testing::Noting;
        let _mixer = mixer_lock();
        let mut ctx = ApiContext::default();
        ctx.builtin = std::rc::Rc::new([("OTW_WaveCallbacks".to_string(), 0x7000_0400)].into_iter().collect());
        let mut memory = Noting::new(true);
        format(&mut memory.memory, 48_000, 1);
        let flags = u64::from(CALLBACK_FUNCTION);
        assert_eq!(super::super::call(&ctx, &mut memory, "WINMM.dll", "waveOutOpen", &[0x900, WAVE_MAPPER as u64, 0x1000, 0x40_1000, 0x77, flags]).unwrap().value, 0);
        let device = memory.read_u32(0x900).unwrap();
        assert_eq!(super::super::call(&ctx, &mut memory, "WINMM.dll", "waveOutClose", &[u64::from(device)]).unwrap().value, 0);
        super::super::call(&ctx, &mut memory, "KERNEL32.dll", "OTW_WaveCallbacks", &[u64::from(device)]).unwrap();
        let messages: Vec<u64> = memory.calls.iter().map(|(_, args)| args[1]).collect();
        assert_eq!(messages, vec![u64::from(WOM_OPEN), u64::from(WOM_CLOSE)]);
    }

    #[test]
    fn the_callback_chosen_is_told_of_open_done_and_close() {
        let _mixer = mixer_lock();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        format(&mut memory, 48_000, 1);
        // Notices are taken as they are made, to look at them.
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().delivering = true;
        let device = open(&ctx, &mut memory, 0x1234, u64::from(CALLBACK_WINDOW));
        assert_eq!(
            ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices,
            vec![Notice::Window { hwnd: 0x1234, message: WOM_OPEN, wparam: device as u64, lparam: 0 }]
        );
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().notices.clear();
        header(&mut memory, 0x2000, 0x3000, 4);
        call(&ctx, &mut memory, "waveOutPrepareHeader", &[device as u64, 0x2000, 32]);
        call(&ctx, &mut memory, "waveOutWrite", &[device as u64, 0x2000, 32]);
        render(4);
        poll(&ctx, &mut memory);
        call(&ctx, &mut memory, "waveOutClose", &[device as u64]);
        assert_eq!(
            ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices,
            vec![
                Notice::Window { hwnd: 0x1234, message: WOM_DONE, wparam: device as u64, lparam: 0x2000 },
                Notice::Window { hwnd: 0x1234, message: WOM_CLOSE, wparam: device as u64, lparam: 0 },
            ]
        );
        // A function: (handle, message, instance, parameter 1, 2).
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().notices.clear();
        let device = open(&ctx, &mut memory, 0x40_1000, u64::from(CALLBACK_FUNCTION));
        assert_eq!(
            ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices,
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
        assert!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_outs.is_empty());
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
        let stream = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_outs[&device].stream;
        let volume = mixer::with(|m| m.stream(stream).unwrap().volume);
        assert!((volume[0] - 1.0).abs() < 1e-6 && (volume[1] - 0.5).abs() < 1e-4, "{volume:?}");
        call(&ctx, &mut memory, "waveOutClose", &[device as u64]);
        assert_eq!(to_word([1.0, 0.0]), 0xFFFF);
    }

    /// The recorder, taking only what a test pushes.
    fn recorder_lock() -> std::sync::MutexGuard<'static, ()> {
        let guard = mixer_lock();
        crate::audio::input::with(|r| r.attach_hardware("test"));
        guard
    }

    fn record(frames: &[[f32; 2]]) {
        crate::audio::input::with(|r| r.push(frames));
    }

    fn recorded(memory: &mut Sparse, header: u32) -> u32 {
        memory.read_u32(header + recorded_field(memory)).unwrap()
    }

    #[test]
    fn recording_fills_the_buffers_in_turn_and_stop_gives_back_the_one_being_filled() {
        let _recorder = recorder_lock();
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().delivering = true;
            let mut memory = Sparse::new(ptr_size);
            // 16-bit mono at the card's rate.
            format(&mut memory, 48_000, 1);
            assert_eq!(call(&ctx, &mut memory, "waveInGetNumDevs", &[]), 1);
            assert_eq!(call(&ctx, &mut memory, "waveInOpen", &[0x900, WAVE_MAPPER as u64, 0x1000, 0x1234, 0x77, u64::from(CALLBACK_WINDOW)]), 0);
            let device = memory.read_u32(0x900).unwrap();
            let window = |message: u32, lparam: u64| Notice::Window { hwnd: 0x1234, message, wparam: device as u64, lparam };
            assert_eq!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices, vec![window(WIM_OPEN, 0)]);
            ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().notices.clear();
            header(&mut memory, 0x2000, 0x3000, 4);
            header(&mut memory, 0x2100, 0x3100, 4);
            assert_eq!(call(&ctx, &mut memory, "waveInAddBuffer", &[device as u64, 0x2000, 32]), WAVERR_UNPREPARED);
            for at in [0x2000u64, 0x2100] {
                call(&ctx, &mut memory, "waveInPrepareHeader", &[device as u64, at, 32]);
                assert_eq!(call(&ctx, &mut memory, "waveInAddBuffer", &[device as u64, at, 32]), 0);
            }
            assert_eq!(flags(&mut memory, 0x2000), WHDR_PREPARED | WHDR_INQUEUE);
            // Not started: nothing is recorded.
            record(&[[0.9; 2]; 3]);
            poll(&ctx, &mut memory);
            assert_eq!(recorded(&mut memory, 0x2000), 0);
            assert_eq!(call(&ctx, &mut memory, "waveInStart", &[device as u64]), 0);
            let ramp: Vec<[f32; 2]> = (1..=6).map(|i| [i as f32 / 8.0; 2]).collect();
            record(&ramp);
            poll(&ctx, &mut memory);
            // The first buffer full and done, in the program's format.
            assert_eq!(flags(&mut memory, 0x2000), WHDR_PREPARED | WHDR_DONE);
            assert_eq!(recorded(&mut memory, 0x2000), 8);
            assert_eq!(memory.read_bytes(0x3000, 8).unwrap(), crate::audio::format::encode(&ramp[..4], &Format::pcm(48_000, 1, 16)));
            // The second has two frames so far.
            assert_eq!((flags(&mut memory, 0x2100), recorded(&mut memory, 0x2100)), (WHDR_PREPARED | WHDR_INQUEUE, 4));
            assert_eq!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices, vec![window(WIM_DATA, 0x2000)]);
            let _ = memory.write_u32(0x5000, 2);
            call(&ctx, &mut memory, "waveInGetPosition", &[device as u64, 0x5000, 12]);
            assert_eq!(memory.read_u32(0x5004), Some(6), "six samples recorded");
            assert_eq!(call(&ctx, &mut memory, "waveInClose", &[device as u64]), WAVERR_STILLPLAYING);
            // Stop: the buffer being filled comes back with what it has.
            assert_eq!(call(&ctx, &mut memory, "waveInStop", &[device as u64]), 0);
            assert_eq!((flags(&mut memory, 0x2100), recorded(&mut memory, 0x2100)), (WHDR_PREPARED | WHDR_DONE, 4));
            record(&ramp);
            poll(&ctx, &mut memory);
            assert_eq!(call(&ctx, &mut memory, "waveInUnprepareHeader", &[device as u64, 0x2000, 32]), 0);
            assert_eq!(call(&ctx, &mut memory, "waveInClose", &[device as u64]), 0);
            assert_eq!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices.last(), Some(&window(WIM_CLOSE, 0)));
            assert!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().wave_ins.is_empty());
            assert_eq!(call(&ctx, &mut memory, "waveInStart", &[device as u64]), MMSYSERR_INVALHANDLE);
        }
    }

    #[test]
    fn reset_gives_back_every_buffer_and_a_stereo_recording_at_its_own_rate() {
        let _recorder = recorder_lock();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        // 16-bit stereo at 24 kHz: a frame for every two of the card's.
        format(&mut memory, 24_000, 2);
        assert_eq!(call(&ctx, &mut memory, "waveInOpen", &[0x900, 0, 0x1000, 0, 0, 0]), 0);
        let device = memory.read_u32(0x900).unwrap() as u64;
        for at in [0x2000u64, 0x2100] {
            // Four bytes a frame: 8 frames each.
            header(&mut memory, at as u32, 0x3000 + (at as u32 - 0x2000), 16);
            call(&ctx, &mut memory, "waveInPrepareHeader", &[device, at, 32]);
            call(&ctx, &mut memory, "waveInAddBuffer", &[device, at, 32]);
        }
        call(&ctx, &mut memory, "waveInStart", &[device]);
        record(&[[0.5, -0.5]; 8]);
        poll(&ctx, &mut memory);
        assert_eq!(recorded(&mut memory, 0x2000), 16, "four frames of four bytes");
        assert_eq!(memory.read_bytes(0x3004, 4).unwrap(), [0x00, 0x40, 0x00, 0xC0]);
        assert_eq!(call(&ctx, &mut memory, "waveInReset", &[device]), 0);
        for at in [0x2000, 0x2100] {
            assert_eq!(flags(&mut memory, at), WHDR_PREPARED | WHDR_DONE);
        }
        let _ = memory.write_u32(0x5000, 4);
        call(&ctx, &mut memory, "waveInGetPosition", &[device, 0x5000, 12]);
        assert_eq!(memory.read_u32(0x5004), Some(0), "back to the start");
        assert_eq!(call(&ctx, &mut memory, "waveInClose", &[device]), 0);
        // Its capabilities: the line in, every format.
        assert_eq!(call(&ctx, &mut memory, "waveInGetDevCapsA", &[0, 0x6000, 48]), 0);
        assert_eq!(memory.read_bytes(0x6008, 7).unwrap(), b"Line In".to_vec());
        assert_eq!(memory.read_u32(0x6000 + 40), Some(0x000F_FFFF));
        assert_eq!(call(&ctx, &mut memory, "waveInGetDevCapsW", &[0, 0x6000, 80]), 0);
        assert_eq!(memory.read_bytes(0x6008, 4).unwrap(), [b'L', 0, b'i', 0]);
        assert_eq!(call(&ctx, &mut memory, "waveInOpen", &[0x900, 3, 0x1000, 0, 0, 0]), MMSYSERR_BADDEVICEID);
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
        let stream = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().play_sound.expect("playing");
        assert_eq!(mixer::with(|m| m.queued(stream)), 4);
        // At 8 kHz four frames last 24 of the mixer's (and a few more, for
        // the rounding of the resampler's steps).
        render(30);
        poll(&ctx, &mut memory);
        assert!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().play_sound.is_none(), "the stream ends with the sound");
        // A sound that is not there: the default one, unless not wanted.
        let _ = memory.write_bytes(0x6000, b"C:\\no\\such.wav\0");
        assert_eq!(call(&ctx, &mut memory, "PlaySoundA", &[0x6000, 0, u64::from(SND_FILENAME | SND_ASYNC | SND_NODEFAULT)]), 0);
        assert!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().play_sound.is_none());
        let _ = memory.write_bytes(0x6000, b"SystemAsterisk\0");
        assert_eq!(call(&ctx, &mut memory, "PlaySoundA", &[0x6000, 0, u64::from(SND_ASYNC)]), 1);
        assert!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().play_sound.is_some(), "the chime");
        // PlaySound(NULL) stops it.
        assert_eq!(call(&ctx, &mut memory, "PlaySoundA", &[0, 0, 0]), 1);
        assert!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().play_sound.is_none());
    }

    #[test]
    fn a_64_bit_wave_callback_above_4_gib_is_called_at_its_whole_address() {
        // #271: it was called at the low 32 bits of its address, both as a
        // notice and from the device's callback thread.
        use crate::win32::nt6::testing::{Calls, HIGH};
        let ctx = ApiContext::default();
        let mut memory = Calls::new(Sparse::new(8));
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().notices.push(Notice::Function { function: HIGH, args: [0x10, WOM_OPEN as u64, 0x1_0000_0077, 0, 0] });
        crate::win32::audio::deliver(&ctx, &mut memory);
        assert_eq!(memory.calls, vec![(HIGH, vec![0x10, WOM_OPEN as u64, 0x1_0000_0077, 0, 0])]);

        let mut memory = Calls::new(Sparse::new(8));
        let mut queue = VecDeque::new();
        queue.push_back((HIGH + 0x40, vec![0x10, WOM_CLOSE as u64, 0x77, 0, 0]));
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().callbacks.insert(7, Callbacks { function: HIGH + 0x40, queue, open: false });
        callback_thread(&ctx, &mut memory, 7);
        assert_eq!(memory.calls, vec![(HIGH + 0x40, vec![0x10, WOM_CLOSE as u64, 0x77, 0, 0])]);
    }
}

#[cfg(test)]
#[path = "winmm_high_tests.rs"]
mod high_tests;
#[cfg(test)]
#[path = "winmm_arg_count_tests.rs"]
mod arg_count_tests;
#[cfg(test)]
#[path = "winmm_wait_tests.rs"]
mod wait_tests; // (#2254)
