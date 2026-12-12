//! Sound for programs: winmm's `waveOut` and `waveIn` functions and
//! `PlaySound` (`winmm`), WASAPI's endpoints, clients, render and capture
//! objects (`wasapi`), and DirectSound (`dsound`), all over the system's
//! mixer (`crate::audio::mixer`) and recorder (`crate::audio::input`).
//!
//! A program's frames go into the mixer when it hands them over
//! (`waveOutWrite`, `IAudioRenderClient::ReleaseBuffer`); what the program
//! is told afterwards — its buffers done, its event set, its callback
//! called — follows the frames the mixer has played. That is looked at in
//! [`poll`]: at each call the program makes into the subsystem, and while
//! a thread of it waits (`sync`), as a thread blocked on a WASAPI event or
//! a `CALLBACK_EVENT` would otherwise never wake.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::{
    kernel::pe::ImportName,
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

pub mod dsound;
pub mod wasapi;
pub mod winmm;

/// What a program is told, once the mixer has got so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Set an event.
    Event(u32),
    /// Post a message to a window.
    Window { hwnd: u32, message: u32, wparam: u64, lparam: u64 },
    /// Post a message to a thread.
    Thread { thread: u32, message: u32, wparam: u64, lparam: u64 },
    /// Call a function: (handle, message, instance, parameter 1, 2).
    Function { function: u64, args: [u64; 5] },
}

/// A process's sound objects.
#[derive(Debug, Default)]
pub struct State {
    pub wave_outs: HashMap<u32, winmm::WaveOut>,
    /// Open `waveIn` devices.
    pub wave_ins: HashMap<u32, winmm::WaveIn>,
    /// `PlaySound`'s stream, while it plays.
    pub play_sound: Option<u32>,
    /// WASAPI's objects, by guest address.
    pub objects: HashMap<u32, wasapi::Object>,
    /// DirectSound's objects, by guest address.
    pub dsound: HashMap<u32, dsound::Object>,
    /// The volume of `waveOut` devices named by number (low word left,
    /// high word right), once set.
    pub wave_volume: Option<u32>,
    /// The volume of the process's WASAPI session, once set
    /// (`IAudioSessionManager::GetSimpleAudioVolume`).
    pub session_volume: Option<f32>,
    /// The callback threads of `waveOut` devices with a function, by
    /// their token.
    pub callbacks: HashMap<u32, winmm::Callbacks>,
    /// Notices to give the program.
    pub notices: Vec<Notice>,
    /// Calls into the program under way (a callback that calls the
    /// subsystem is not given more notices meanwhile).
    delivering: bool,
}

impl State {
    /// Whether anything needs looking at.
    fn busy(&self) -> bool {
        !self.wave_outs.is_empty() || !self.wave_ins.is_empty() || self.play_sound.is_some() || self.objects.values().any(wasapi::Object::running) || self.dsound.values().any(dsound::Object::playing) || !self.notices.is_empty()
    }
}

/// Whether the process has sound playing (its waits then look at it often).
pub fn busy(ctx: &ApiContext) -> bool {
    ctx.shared.try_borrow().is_ok_and(|shared| shared.audio.busy())
}

/// The DLL's name without its extension, in lower case.
fn stem(dll: &str) -> Stem {
    Stem(crate::win32::AsciiLower::new(dll))
}

/// A DLL's name in lower case, without ".dll" (no heap allocation: it
/// is looked at on every system call, #390).
struct Stem(crate::win32::AsciiLower);

impl Stem {
    fn as_str(&self) -> &str {
        self.0.strip_suffix(".dll").unwrap_or(&self.0)
    }
}

/// The functions here, by DLL: their argument counts.
pub fn arg_count(dll: &str, name: &str) -> Option<usize> {
    match stem(dll).as_str() {
        "winmm" | "mmsystem" => winmm::arg_count(name),
        "avrt" => wasapi::avrt_arg_count(name),
        "dsound" => dsound::dll_arg_count(name),
        "kernel32" if name == "Beep" => Some(2),
        "kernel32" if name == "OTW_WaveCallbacks" => Some(1),
        _ => None,
    }
}

/// Call one, with its arguments in full width (32-bit callers' widened).
pub fn call<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, dll: &str, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(dll, name)?;
    let outcome = match stem(dll).as_str() {
        "avrt" => wasapi::avrt_call(ctx, name, args, count),
        "dsound" => dsound::dll_call(ctx, memory, name, args, count),
        "kernel32" if name == "OTW_WaveCallbacks" => {
            let token = args.first().copied().unwrap_or(0) as u32;
            Some(ApiOutcome::wide(u64::from(winmm::callback_thread(ctx, memory, token)), count))
        }
        "kernel32" => {
            beep(ctx, memory, args.first().copied().unwrap_or(0) as u32, args.get(1).copied().unwrap_or(0) as u32);
            Some(ApiOutcome::wide(1, count))
        }
        _ => winmm::call(ctx, memory, name, args, count),
    };
    if tracing() {
        eprintln!("[audio] {name}{:x?} = {:x?}", &args[..count.min(args.len())], outcome.as_ref().map(|o| o.value));
    }
    deliver(ctx, memory);
    outcome
}

/// OTW_TRACE_AUDIO: log the calls here.
pub fn tracing() -> bool {
    std::env::var_os("OTW_TRACE_AUDIO").is_some()
}

/// Look at what has played: complete buffers, set events, queue the
/// notices; then give them. Cheap when the process plays nothing.
pub fn poll<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M) {
    let busy = match ctx.shared.try_borrow() {
        Ok(shared) => shared.audio.busy() && !shared.audio.delivering,
        Err(_) => false,
    };
    if !busy {
        return;
    }
    crate::audio::catch_up();
    winmm::poll(ctx, memory);
    wasapi::poll(ctx, memory);
    dsound::poll(ctx, memory);
    deliver(ctx, memory);
}

/// Give the program the notices queued.
pub fn deliver<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M) {
    let notices = {
        let mut shared = ctx.shared.borrow_mut();
        if shared.audio.delivering || shared.audio.notices.is_empty() {
            return;
        }
        shared.audio.delivering = true;
        std::mem::take(&mut shared.audio.notices)
    };
    for notice in notices {
        match notice {
            Notice::Event(handle) => {
                let _ = api(ctx, memory, "KERNEL32.dll", "SetEvent", &[handle]);
            }
            Notice::Window { hwnd, message, wparam, lparam } => {
                let _ = api(ctx, memory, "USER32.dll", "PostMessageA", &[hwnd, message, wparam as u32, lparam as u32]);
            }
            Notice::Thread { thread, message, wparam, lparam } => {
                let _ = api(ctx, memory, "USER32.dll", "PostThreadMessageA", &[thread, message, wparam as u32, lparam as u32]);
            }
            Notice::Function { function, args } => {
                let _ = memory.call_guest_at(function, &args);
            }
        }
    }
    ctx.shared.borrow_mut().audio.delivering = false;
}

/// Call another function of the subsystem.
fn api<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// What the volume control calls the process's streams: its program's
/// file name.
fn stream_name(ctx: &ApiContext) -> String {
    let shared = ctx.shared.borrow();
    let path = String::from_utf8_lossy(&shared.program_path).into_owned();
    let name = path.rsplit(['\\', '/']).next().unwrap_or("").to_owned();
    if name.is_empty() { "Program".to_owned() } else { name }
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

/// Wait (letting the clock or the card take frames) until `stream` has
/// played everything, or `limit_ms` passes.
fn wait_drained(stream: u32, limit_ms: u64) {
    let start = crate::audio::now_us();
    loop {
        crate::audio::catch_up();
        if crate::audio::mixer::with(|m| m.drained(stream)) {
            return;
        }
        if crate::audio::now_us().saturating_sub(start) > limit_ms * 1000 {
            return;
        }
        crate::kernel::lock::unlocked(|| std::thread::sleep(std::time::Duration::from_millis(5)));
    }
}

/// Play frames on a stream of their own, to the end (`Beep`,
/// `PlaySound` without SND_ASYNC).
fn play_and_wait(ctx: &ApiContext, frames: &[[f32; 2]], rate: u32) {
    let (owner, name) = (pid(ctx), stream_name(ctx));
    let stream = crate::audio::mixer::with(|m| {
        let id = m.open(owner, rate, &name);
        m.write(id, frames);
        m.set_running(id, true);
        id
    });
    let ms = frames.len() as u64 * 1000 / rate.max(1) as u64;
    wait_drained(stream, ms + 2000);
    crate::audio::mixer::with(|m| m.close(stream));
}

/// `Beep(frequency, duration)`: a tone, played to its end.
fn beep<M: GuestMemory + ?Sized>(ctx: &ApiContext, _memory: &mut M, frequency: u32, ms: u32) {
    if !(37..=32767).contains(&frequency) {
        return;
    }
    play_and_wait(ctx, &crate::audio::wav::tone(frequency, ms.min(10_000)), crate::audio::mixer::RATE);
}

/// `MessageBeep`: the default sound, while the program goes on.
pub fn message_beep(ctx: &ApiContext) {
    winmm::play_frames(ctx, crate::audio::wav::chime(), crate::audio::mixer::RATE, false);
}

/// Serialises the tests that use the system's mixer (which they share).
#[cfg(test)]
pub(crate) static TEST_MIXER: std::sync::Mutex<()> = std::sync::Mutex::new(());
