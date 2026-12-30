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
    win32::{nt6::classobj::Class, ApiContext, ApiOutcome, GuestMemory},
};

pub mod dsound;
pub mod midi;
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
    /// The endpoints' notification clients (`IMMNotificationClient`s
    /// registered, by address), and what they have been told (#501).
    pub listeners: wasapi::Listeners,
    /// Calls into the program under way (a callback that calls the
    /// subsystem is not given more notices meanwhile).
    delivering: bool,
}

impl State {
    /// Whether anything needs looking at.
    fn busy(&self) -> bool {
        !self.wave_outs.is_empty() || !self.wave_ins.is_empty() || self.play_sound.is_some() || self.objects.values().any(wasapi::Object::running) || self.dsound.values().any(dsound::Object::playing) || !self.notices.is_empty() || self.listeners.due()
    }
}

/// Whether the process has sound playing (its waits then look at it often).
pub fn busy(ctx: &ApiContext) -> bool {
    ctx.shared.try_borrow().is_ok_and(|shared| shared.ext.find::<State>().is_some_and(State::busy))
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

/// The function an import names: by its name, or by its ordinal where
/// programs import these DLLs so (DSOUND's).
fn function_of<'a>(dll: &str, name: &'a ImportName) -> Option<&'a str> {
    match name {
        ImportName::Ordinal(ordinal) => dsound::ordinal_name(*ordinal).filter(|_| stem(dll).as_str() == "dsound"),
        named => named.as_str(),
    }
}

/// The functions here, by DLL: their argument counts.
pub fn arg_count(dll: &str, name: &str) -> Option<usize> {
    match stem(dll).as_str() {
        "winmm" | "mmsystem" => winmm::arg_count(name).or_else(|| midi::arg_count(name)),
        "avrt" => wasapi::avrt_arg_count(name),
        "dsound" => dsound::dll_arg_count(name),
        "kernel32" if name == "Beep" => Some(2),
        "kernel32" if name == "OTW_WaveCallbacks" => Some(1),
        _ => None,
    }
}

/// Call one, with its arguments in full width (32-bit callers' widened).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u64]) -> Option<ApiOutcome> {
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
        // MIDI: no devices (#2197).
        _ if midi::arg_count(name).is_some() => midi::call(memory, name, args, count),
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
pub fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let busy = match ctx.shared.try_borrow() {
        Ok(shared) => shared.ext.find::<State>().is_some_and(|state| state.busy() && !state.delivering),
        Err(_) => false,
    };
    if !busy {
        return;
    }
    crate::audio::catch_up();
    winmm::poll(ctx, memory);
    wasapi::poll(ctx, memory);
    wasapi::tell_listeners(ctx, memory);
    dsound::poll(ctx, memory);
    deliver(ctx, memory);
}

/// Give the program the notices queued.
pub fn deliver(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let notices = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(state) = shared.ext.find_mut::<State>() else {
            return;
        };
        if state.delivering || state.notices.is_empty() {
            return;
        }
        state.delivering = true;
        std::mem::take(&mut state.notices)
    };
    for notice in notices {
        match notice {
            Notice::Event(handle) => {
                let _ = api(ctx, memory, "KERNEL32.dll", "SetEvent", &[handle]);
            }
            // (A 64-bit program's WAVEHDR above 4 GiB, WOM_DONE's and
            // WIM_DATA's lParam: in flight, retrieved whole, #2028.)
            Notice::Window { hwnd, message, wparam, lparam } => {
                crate::win32::x64::in_flight(ctx, hwnd, message, wparam, lparam);
                let _ = api(ctx, memory, "USER32.dll", "PostMessageA", &[hwnd, message, wparam as u32, lparam as u32]);
            }
            Notice::Thread { thread, message, wparam, lparam } => {
                crate::win32::x64::in_flight(ctx, 0, message, wparam, lparam);
                let _ = api(ctx, memory, "USER32.dll", "PostThreadMessageA", &[thread, message, wparam as u32, lparam as u32]);
            }
            Notice::Function { function, args } => {
                let _ = memory.call_guest_at(function, &args);
            }
        }
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().delivering = false;
}

/// Call another function of the subsystem.
fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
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
/// played everything, or `limit_ms` passes. What other processes ask of
/// this one meanwhile is answered (a sound lasts seconds, #1545).
fn wait_drained(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u32, limit_ms: u64) {
    let start = crate::audio::now_us();
    loop {
        let changes = crate::win32::kobj::generation();
        crate::audio::catch_up();
        if crate::audio::mixer::with(|m| m.drained(stream)) {
            return;
        }
        if crate::audio::now_us().saturating_sub(start) > limit_ms * 1000 {
            return;
        }
        crate::win32::remote::wait_change(ctx, memory, changes, std::time::Duration::from_millis(5));
    }
}

/// Play frames on a stream of their own, to the end (`Beep`,
/// `PlaySound` without SND_ASYNC).
fn play_and_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, frames: &[[f32; 2]], rate: u32) {
    let (owner, name) = (pid(ctx), stream_name(ctx));
    let stream = crate::audio::mixer::with(|m| {
        let id = m.open(owner, rate, &name);
        m.write(id, frames);
        m.set_running(id, true);
        id
    });
    let ms = frames.len() as u64 * 1000 / rate.max(1) as u64;
    wait_drained(ctx, memory, stream, ms + 2000);
    crate::audio::mixer::with(|m| m.close(stream));
}

/// `Beep(frequency, duration)`: a tone, played to its end.
fn beep(ctx: &ApiContext, memory: &mut dyn GuestMemory, frequency: u32, ms: u32) {
    if !(37..=32767).contains(&frequency) {
        return;
    }
    play_and_wait(ctx, memory, &crate::audio::wav::tone(frequency, ms.min(10_000)), crate::audio::mixer::RATE);
}

/// `MessageBeep`: the default sound, while the program goes on.
pub fn message_beep(ctx: &ApiContext) {
    winmm::play_frames(ctx, crate::audio::wav::chime(), crate::audio::mixer::RATE, false);
}

/// Sound (WinMM, DirectSound, WASAPI, AVRT, KERNEL32's Beep) in the DLL
/// registry (#401): a 32-bit program's calls run the 64-bit code, its COM
/// objects' methods go through OLE32's table, its devices are polled while
/// threads call, wait and look for messages.
pub struct Audio;

/// What `leaves` registers.
pub static DLL: Audio = Audio;

fn is_ole32(dll: &str) -> bool {
    dll == "ole32.dll"
}

impl crate::win32::dlls::Dll for Audio {
    fn name(&self) -> &'static str {
        "audio"
    }

    fn order(&self) -> u8 {
        30
    }

    fn wide32_arg_count(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        Some(Some(arg_count(dll, function_of(dll, name)?)?))
    }

    fn wide32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = function_of(dll, name).filter(|text| arg_count(dll, text).is_some())?;
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        Some(call(ctx, memory, dll, text, &wide))
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        Some(Some(arg_count(dll, function_of(dll, name)?)?))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = function_of(dll, name).filter(|text| arg_count(dll, text).is_some())?;
        Some(call(ctx, memory, dll, text, args))
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        entries.extend(wasapi::entry_names().into_iter().map(|name| ("OLE32.dll".to_owned(), name)));
        entries.extend(dsound::entry_names().into_iter().map(|name| ("OLE32.dll".to_owned(), name)));
    }

    fn ole_arg_count(&self, dll: &str, name: &str) -> Option<usize> {
        is_ole32(dll).then(|| wasapi::arg_count(name).or_else(|| dsound::arg_count(name))).flatten()
    }

    fn ole_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], _count: usize) -> crate::win32::dlls::Answer<ApiOutcome> {
        if !is_ole32(dll) {
            return None;
        }
        if wasapi::arg_count(name).is_some() {
            return Some(wasapi::dispatch(ctx, memory, name, args));
        }
        dsound::arg_count(name).is_some().then(|| dsound::dispatch(ctx, memory, name, args))
    }

    fn classes(&self) -> Vec<Class> {
        use crate::win32::com::guid;
        vec![
            Class::new(guid(wasapi::CLSID_MM_DEVICE_ENUMERATOR), "mmdevapi.dll"),
            Class::new(guid(dsound::CLSID_DIRECT_SOUND), "dsound.dll"),
            Class::new(guid(dsound::CLSID_DIRECT_SOUND8), "dsound.dll"),
        ]
    }

    /// (DirectSoundCreate's objects too.)
    fn has_objects(&self, ctx: &ApiContext, dll: &str) -> bool {
        ctx.shared.borrow().ext.find::<State>().is_some_and(|state| match dll {
            "dsound.dll" => !state.dsound.is_empty(),
            "mmdevapi.dll" => !state.objects.is_empty(),
            _ => false,
        })
    }

    fn create_instance(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], outer: u64, iid: u32, out: u32) -> Option<u32> {
        let is_wasapi = clsid == crate::win32::com::guid(wasapi::CLSID_MM_DEVICE_ENUMERATOR);
        if !is_wasapi && !dsound::is_class(clsid) {
            return None;
        }
        if outer != 0 {
            if out != 0 {
                let _ = memory.write_ptr(out, 0);
            }
            return Some(0x8004_0110); // CLASS_E_NOAGGREGATION
        }
        let iid = memory.read_bytes(iid, 16).unwrap_or_default();
        Some(if is_wasapi { wasapi::create(ctx, memory, &iid, out) } else { dsound::create(ctx, memory, &iid, out) })
    }

    fn poll(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        poll(ctx, memory);
    }

    fn busy(&self, ctx: &ApiContext) -> bool {
        busy(ctx)
    }

    // A callback thread with nothing to call (#2254).
    fn wait_ready(&self, shared: &mut crate::win32::SharedState, thread: u32) -> Option<bool> {
        winmm::callback_ready(shared, thread)
    }

    fn wait_due(&self, shared: &mut crate::win32::SharedState, thread: u32) -> Option<Option<u64>> {
        winmm::callback_ready(shared, thread).map(|_| None)
    }

    fn message_beep(&self, ctx: &ApiContext) -> bool {
        message_beep(ctx);
        true
    }
}

/// Serialises the tests that use the system's mixer (which they share):
/// this crate's, and those in `otw-vm` that change it (the `testing`
/// feature). The shell's tests each have a mixer of their own instead
/// (`mixer::own_for_test`, #1055).
#[cfg(any(test, feature = "testing"))]
pub static TEST_MIXER: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
#[path = "drain_tests.rs"]
mod drain_tests;

/// DSOUND's functions imported by ordinal (#2976).
#[cfg(test)]
#[path = "dsound_ordinal_tests.rs"]
mod dsound_ordinal_tests;

#[cfg(test)]
mod tests {
    use crate::kernel::pe::ImportName;
    use crate::win32::dlls::registry;
    use crate::win32::GuestMemory;
    use crate::win32::nt6::testing::{call32, x64, x86};

    #[test]
    fn sound_reaches_it_through_the_dll_registry() {
        // Sound registers with the core (#401): a 32-bit program's WinMM
        // and AVRT calls run the 64-bit code, a 64-bit one's go with the
        // other leaves, its COM objects' methods go through OLE32's table,
        // its device enumerator is a class of CoCreateInstance, and the
        // core's waits ask it whether sound is playing.
        let (ctx, mut m) = x86();
        assert_eq!(call32(&ctx, &mut m, "WINMM.dll", "waveOutGetNumDevs", &[]), 1);
        assert_eq!(crate::win32::arg_count("avrt.dll", &ImportName::ByName("AvSetMmThreadCharacteristicsW".into())), Some(2));
        assert_eq!(crate::win32::arg_count("KERNEL32.dll", &ImportName::ByName("Beep".into())), Some(2));
        assert!(!registry::busy(&ctx), "nothing plays");

        let (ctx, mut m) = x64();
        let import = ImportName::ByName("waveOutGetNumDevs".into());
        assert_eq!(crate::win32::x64::arg_count(&ctx, "winmm.dll", &import), Some(0));
        let outcome = crate::kernel::syscall::SystemCalls::call(&ctx, &mut m, "winmm.dll", &import, &crate::kernel::syscall::Args::from_wide(&[], true), 0);
        assert_eq!(outcome.map(|outcome| outcome.value), Some(1));

        // CoCreateInstance(CLSID_MMDeviceEnumerator, IUnknown).
        let (ctx, mut m) = x86();
        let _ = m.write_bytes(0x200, &crate::win32::com::guid("00000000-0000-0000-C000-000000000046"));
        let enumerator = crate::win32::com::guid(super::wasapi::CLSID_MM_DEVICE_ENUMERATOR);
        let mut memory = crate::kernel::memory::AsDyn(&mut m);
        assert_eq!(registry::create_instance(&ctx, &mut memory, &enumerator, 0, 0x200, 0x300), Some(0));
        // CLASS_E_NOAGGREGATION, and no object (#2580).
        memory.write_u32(0x310, 0xBEEF).unwrap();
        assert_eq!(registry::create_instance(&ctx, &mut memory, &enumerator, 0x10, 0x200, 0x310), Some(0x8004_0110), "not aggregated");
        assert_eq!(m.read_u32(0x310), Some(0));
        assert_ne!(m.read_u32(0x300), Some(0));
        assert_eq!(ctx.shared.borrow().ext.get::<super::State>().objects.len(), 1, "the enumerator, in the leaf's state");

        let method = super::wasapi::entry_names().remove(0);
        assert!(registry::ole_arg_count("ole32.dll", &method).is_some());
        assert!(registry::ole_arg_count("kernel32.dll", &method).is_none());
        assert!(crate::win32::entry_points().contains(&("OLE32.dll".to_owned(), method)));
    }
}
