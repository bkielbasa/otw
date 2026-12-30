//! DirectSound (`dsound.dll`), the sound API of DirectX that most games
//! of the late 1990s and 2000s play with: `DirectSoundCreate(8)`, the
//! device object, its primary buffer and secondary buffers with their
//! notifications, on top of the system's mixer.
//!
//! A secondary buffer is guest memory the program writes into (`Lock`
//! hands out pointers into it, `Unlock` has nothing to copy). While it
//! plays, the buffer is read a little ahead of where it is heard (`LEAD`,
//! from the write cursor's place) into its stream in the mixer: what is
//! between the play cursor and the write cursor is already the mixer's,
//! which is exactly what DirectSound tells programs not to touch. The
//! play cursor follows the frames the mixer has played; a looping buffer
//! wraps, a one-shot buffer stops at its end. Volume (hundredths of a
//! decibel), pan and frequency are the stream's left and right gains and
//! rate. Notification positions set their events as the play cursor
//! passes them, and `DSBPN_OFFSETSTOP` ones when the buffer stops.
//!
//! The primary buffer only describes the output (its format can be set
//! and read); programs that ask to write it themselves are refused, as a
//! sound card without hardware buffers does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::com::guid;
use crate::win32::nt6::typeinfo::{read_ptr, write_ptr};
use crate::{
    audio::{format::Format, mixer},
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

const DS_OK: u32 = 0;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_NOTIMPL: u32 = 0x8000_4001;
const DSERR_INVALIDPARAM: u32 = 0x8007_0057;
const DSERR_OUTOFMEMORY: u32 = 0x8007_000E;
const DSERR_NOAGGREGATION: u32 = 0x8004_0110;
const DSERR_INVALIDCALL: u32 = 0x8878_0032;
const DSERR_CONTROLUNAVAIL: u32 = 0x8878_001E;
const DSERR_PRIOLEVELNEEDED: u32 = 0x8878_0046;
const DSERR_BADFORMAT: u32 = 0x8878_0064;
const DSERR_NODRIVER: u32 = 0x8878_0078;
const DSERR_ALREADYINITIALIZED: u32 = 0x8878_0082;

pub const DSBCAPS_PRIMARYBUFFER: u32 = 0x1;
pub const DSBCAPS_CTRLFREQUENCY: u32 = 0x20;
pub const DSBCAPS_CTRLPAN: u32 = 0x40;
pub const DSBCAPS_CTRLVOLUME: u32 = 0x80;
pub const DSBCAPS_CTRLPOSITIONNOTIFY: u32 = 0x100;
pub const DSBCAPS_LOCSOFTWARE: u32 = 0x8;
pub const DSBPLAY_LOOPING: u32 = 0x1;
pub const DSBSTATUS_PLAYING: u32 = 0x1;
pub const DSBSTATUS_LOOPING: u32 = 0x4;
pub const DSBLOCK_FROMWRITECURSOR: u32 = 0x1;
pub const DSBLOCK_ENTIREBUFFER: u32 = 0x2;
pub const DSBPN_OFFSETSTOP: u32 = 0xFFFF_FFFF;
pub const DSSCL_PRIORITY: u32 = 2;
pub const DSSCL_WRITEPRIMARY: u32 = 4;

/// The device's GUID, and the defaults that stand for it.
pub const DEVICE_GUID: &str = "6F2B1E4C-0D1A-4E5B-9A7F-0F7A0A0D0101";
pub const CAPTURE_GUID: &str = "6F2B1E4C-0D1A-4E5B-9A7F-0F7A0A0D0102";
const DEFAULT_PLAYBACK: &str = "DEF00000-9C6D-47ED-AAF1-4DDA8F2B5C03";
const DEFAULT_CAPTURE: &str = "DEF00001-9C6D-47ED-AAF1-4DDA8F2B5C03";
const DEFAULT_VOICE_PLAYBACK: &str = "DEF00002-9C6D-47ED-AAF1-4DDA8F2B5C03";
const DEFAULT_VOICE_CAPTURE: &str = "DEF00003-9C6D-47ED-AAF1-4DDA8F2B5C03";

pub const CLSID_DIRECT_SOUND: &str = "47D4D946-62E8-11CF-93BC-444553540000";
pub const CLSID_DIRECT_SOUND8: &str = "3901CC3F-84B5-4FA4-BA35-AA8172B8A09B";
const IID_IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";
const IID_DIRECT_SOUND: &str = "279AFA83-4981-11CE-A521-0020AF0BE560";
const IID_DIRECT_SOUND8: &str = "C50A7E93-F395-4834-9EF6-7FA99DE50966";
const IID_BUFFER: &str = "279AFA85-4981-11CE-A521-0020AF0BE560";
const IID_BUFFER8: &str = "6825A449-7524-4D82-920F-50E36AB3AB1E";
const IID_NOTIFY: &str = "B0210783-89CD-11D0-AF08-00A0C925CD16";

/// How far ahead of the play cursor the buffer is read (and the write
/// cursor is): 30 ms.
const LEAD_MS: u32 = 30;

/// The kinds of object, each with its methods (after IUnknown's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sound,
    Buffer,
    Notify,
}

const KINDS: [Kind; 3] = [Kind::Sound, Kind::Buffer, Kind::Notify];

/// Each method and its argument count (with the object).
fn methods(kind: Kind) -> &'static [(&'static str, usize)] {
    match kind {
        Kind::Sound => &[
            ("CreateSoundBuffer", 4),
            ("GetCaps", 2),
            ("DuplicateSoundBuffer", 3),
            ("SetCooperativeLevel", 3),
            ("Compact", 1),
            ("GetSpeakerConfig", 2),
            ("SetSpeakerConfig", 2),
            ("Initialize", 2),
            // IDirectSound8
            ("VerifyCertification", 2),
        ],
        Kind::Buffer => &[
            ("GetCaps", 2),
            ("GetCurrentPosition", 3),
            ("GetFormat", 4),
            ("GetVolume", 2),
            ("GetPan", 2),
            ("GetFrequency", 2),
            ("GetStatus", 2),
            ("Initialize", 3),
            ("Lock", 8),
            ("Play", 4),
            ("SetCurrentPosition", 2),
            ("SetFormat", 2),
            ("SetVolume", 2),
            ("SetPan", 2),
            ("SetFrequency", 2),
            ("Stop", 1),
            ("Unlock", 5),
            ("Restore", 1),
            // IDirectSoundBuffer8
            ("SetFX", 4),
            ("AcquireResources", 4),
            ("GetObjectInPath", 5),
        ],
        Kind::Notify => &[("SetNotificationPositions", 3)],
    }
}

fn interfaces(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Sound => &[IID_DIRECT_SOUND, IID_DIRECT_SOUND8],
        Kind::Buffer => &[IID_BUFFER, IID_BUFFER8],
        Kind::Notify => &[IID_NOTIFY],
    }
}

fn prefix(kind: Kind) -> String {
    format!("DSOUND_{kind:?}_")
}

/// Every method's entry-point name (the vtables' thunks, in OLE32).
pub fn entry_names() -> Vec<String> {
    KINDS
        .iter()
        .flat_map(|&kind| {
            ["QueryInterface", "AddRef", "Release"].into_iter().chain(methods(kind).iter().map(|(m, _)| *m)).map(move |m| format!("{}{m}", prefix(kind)))
        })
        .collect()
}

fn split(name: &str) -> Option<(Kind, &str)> {
    let rest = name.strip_prefix("DSOUND_")?;
    let (kind, method) = rest.split_once('_')?;
    let kind = *KINDS.iter().find(|k| format!("{k:?}") == kind)?;
    Some((kind, method))
}

/// A method's argument count, by its entry point's name.
pub fn arg_count(name: &str) -> Option<usize> {
    let (kind, method) = split(name)?;
    match method {
        "QueryInterface" => Some(3),
        "AddRef" | "Release" => Some(1),
        _ => methods(kind).iter().find(|(m, _)| *m == method).map(|(_, n)| *n),
    }
}

/// The function `dsound.dll` exports as `ordinal`, of those here (as
/// Windows Server 2025's x64 and x86 DLLs have them: run 51298802261,
/// `scripts/api-inventory/exports/x64/dsound.dll.txt`). Microsoft's import
/// library names them by ordinal alone: JavaFX's media library asks for
/// #1 when PDFsam plays its sound at the end of a merge (#2976).
pub fn ordinal_name(ordinal: u16) -> Option<&'static str> {
    Some(match ordinal {
        1 => "DirectSoundCreate",
        2 => "DirectSoundEnumerateA",
        3 => "DirectSoundEnumerateW",
        6 => "DirectSoundCaptureCreate",
        7 => "DirectSoundCaptureEnumerateA",
        8 => "DirectSoundCaptureEnumerateW",
        9 => "GetDeviceID",
        11 => "DirectSoundCreate8",
        12 => "DirectSoundCaptureCreate8",
        _ => return None,
    })
}

/// `dsound.dll`'s own functions.
pub fn dll_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DirectSoundCreate" | "DirectSoundCreate8" | "DirectSoundCaptureCreate" | "DirectSoundCaptureCreate8" => 3,
        "DirectSoundEnumerateA" | "DirectSoundEnumerateW" | "DirectSoundCaptureEnumerateA" | "DirectSoundCaptureEnumerateW" | "GetDeviceID" => 2,
        _ => return None,
    })
}

/// A secondary (or the primary) buffer.
#[derive(Clone, Debug)]
pub struct Buffer {
    pub primary: bool,
    pub flags: u32,
    pub format: Format,
    /// Bytes.
    pub size: u32,
    /// Its memory (guest).
    pub data: u32,
    /// Its stream in the mixer (none for the primary buffer).
    pub stream: u32,
    pub playing: bool,
    pub looping: bool,
    /// Where the next bytes for the mixer are read from.
    fed: u32,
    /// Where the play cursor was when the stream had played `base_played`
    /// frames, and that position counted from the start of everything
    /// played since `SetCurrentPosition` (for notifications).
    base: u32,
    base_played: u64,
    base_absolute: u64,
    /// How far the play cursor had got (counted the same way) when the
    /// notifications were last looked at.
    notified: u64,
    /// Hundredths of a decibel (-10000..0), and -10000 (left) to 10000.
    pub volume: i32,
    pub pan: i32,
    /// Frames a second it plays at.
    pub frequency: u32,
    /// (offset, event).
    pub notifications: Vec<(u32, u32)>,
    /// The device object (its cooperative level).
    device: u32,
}

impl Buffer {
    /// Its play cursor now, given what its stream has played.
    fn play_position(&self, played: u64) -> u32 {
        let block = self.format.block_align().max(1) as u64;
        let advanced = played.saturating_sub(self.base_played) * block;
        if self.looping {
            ((self.base as u64 + advanced) % self.size.max(1) as u64) as u32
        } else {
            (self.base as u64 + advanced).min(self.size as u64) as u32
        }
    }

    fn absolute(&self, played: u64) -> u64 {
        let block = self.format.block_align().max(1) as u64;
        self.base_absolute + played.saturating_sub(self.base_played) * block
    }

    /// Frames the write cursor stays ahead of the play cursor.
    fn lead_frames(&self) -> usize {
        (self.frequency.max(1) as usize * LEAD_MS as usize).div_ceil(1000)
    }
}

#[derive(Clone, Debug)]
pub enum Object {
    /// The device: its cooperative level, whether initialised.
    Sound { level: u32, initialised: bool },
    Buffer(Buffer),
    /// A buffer's notification interface (the buffer's address).
    Notify(u32),
}

impl Object {
    fn kind(&self) -> Kind {
        match self {
            Object::Sound { .. } => Kind::Sound,
            Object::Buffer(_) => Kind::Buffer,
            Object::Notify(_) => Kind::Notify,
        }
    }

    /// A buffer that plays (its stream is fed while it does).
    pub fn playing(&self) -> bool {
        matches!(self, Object::Buffer(b) if b.playing)
    }
}

fn refs(memory: &mut dyn GuestMemory, object: u32) -> u32 {
    let size = memory.ptr_size();
    memory.read_u32(object + size).unwrap_or(0)
}

fn set_refs(memory: &mut dyn GuestMemory, object: u32, count: u32) {
    let size = memory.ptr_size();
    let _ = memory.write_u32(object + size, count);
}

fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Object) -> u32 {
    let size = memory.ptr_size();
    let Some(address) = ctx.shared.borrow_mut().heap.alloc(2 * size) else { return 0 };
    let kind = object.kind();
    let names: Vec<String> =
        ["QueryInterface", "AddRef", "Release"].into_iter().chain(methods(kind).iter().map(|(m, _)| *m)).map(|m| format!("{}{m}", prefix(kind))).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    crate::win32::set_vtable(ctx, memory, address, &names);
    set_refs(memory, address, 1);
    if let Object::Notify(buffer) = object {
        add_ref(memory, buffer);
    }
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().dsound.insert(address, object);
    address
}

fn add_ref(memory: &mut dyn GuestMemory, object: u32) -> u32 {
    let count = refs(memory, object) + 1;
    set_refs(memory, object, count);
    count
}

fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32) -> u32 {
    let count = refs(memory, object).saturating_sub(1);
    set_refs(memory, object, count);
    if count > 0 {
        return count;
    }
    let gone = ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().dsound.remove(&object);
    match gone {
        Some(Object::Buffer(buffer)) => {
            if buffer.stream != 0 {
                mixer::with(|m| m.close(buffer.stream));
            }
            let shared = ctx.shared.borrow_mut();
            // Its memory, once no duplicate shares it.
            let shared_data = shared.ext.get::<crate::win32::audio::State>().dsound.values().any(|o| matches!(o, Object::Buffer(b) if b.data == buffer.data));
            if buffer.data != 0 && !shared_data {
                shared.heap.free(buffer.data);
            }
            shared.heap.free(object);
        }
        Some(Object::Notify(buffer)) => {
            ctx.shared.borrow_mut().heap.free(object);
            release(ctx, memory, buffer);
        }
        Some(_) => {
            ctx.shared.borrow_mut().heap.free(object);
        }
        None => {}
    }
    0
}

/// `object` handed out at the program's whole out pointer (a 64-bit
/// program's may be above 4 GiB, #1689).
fn give(memory: &mut dyn GuestMemory, out: u64, object: u32) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    write_ptr(memory, out, u64::from(object));
    if object == 0 {
        DSERR_OUTOFMEMORY
    } else {
        DS_OK
    }
}

fn query_interface(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, iid: &[u8], out: u64) -> u32 {
    let Some(kind) = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().dsound.get(&object).map(Object::kind) else { return E_NOINTERFACE };
    if kind == Kind::Buffer && guid(IID_NOTIFY) == iid {
        let notify_ok = matches!(ctx.shared.borrow().ext.get::<crate::win32::audio::State>().dsound.get(&object), Some(Object::Buffer(b)) if !b.primary);
        if !notify_ok {
            return E_NOINTERFACE;
        }
        let notify = new_object(ctx, memory, Object::Notify(object));
        return give(memory, out, notify);
    }
    let known = [IID_IUNKNOWN].iter().chain(interfaces(kind)).any(|text| guid(text) == iid);
    if !known {
        if out != 0 {
            write_ptr(memory, out, 0);
        }
        return E_NOINTERFACE;
    }
    add_ref(memory, object);
    give(memory, out, object)
}

fn buffer(ctx: &ApiContext, object: u32) -> Option<Buffer> {
    match ctx.shared.borrow().ext.get::<crate::win32::audio::State>().dsound.get(&object) {
        Some(Object::Buffer(b)) => Some(b.clone()),
        _ => None,
    }
}

fn with_buffer<R>(ctx: &ApiContext, object: u32, f: impl FnOnce(&mut Buffer) -> R) -> Option<R> {
    match ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().dsound.get_mut(&object) {
        Some(Object::Buffer(b)) => Some(f(b)),
        _ => None,
    }
}

fn level(ctx: &ApiContext, device: u32) -> u32 {
    match ctx.shared.borrow().ext.get::<crate::win32::audio::State>().dsound.get(&device) {
        Some(Object::Sound { level, .. }) => *level,
        _ => 0,
    }
}

/// A DWORD out at the program's whole address.
fn put_u32(memory: &mut dyn GuestMemory, at: u64, value: u32) -> u32 {
    if at == 0 {
        return DSERR_INVALIDPARAM;
    }
    let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    DS_OK
}

/// A DWORD of the program's at its whole address.
fn u32_at(memory: &mut dyn GuestMemory, at: u64) -> Option<u32> {
    memory.read_bytes_at(at, 4).filter(|b| b.len() == 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A WAVEFORMATEX a program gave (at its whole address), if the mixer
/// takes it.
fn read_format(memory: &mut dyn GuestMemory, at: u64) -> Option<Format> {
    if at == 0 {
        return None;
    }
    let extra = u32_at(memory, at + 16).map_or(0, |v| v & 0xFFFF).min(64);
    let bytes = memory.read_bytes_at(at, 18 + extra as usize).filter(|b| b.len() == 18 + extra as usize)?;
    Format::parse(&bytes).filter(Format::supported)
}

/// The gains of a volume (hundredths of a decibel) and pan, as the
/// mixer's left and right.
pub fn gains(volume: i32, pan: i32) -> [f32; 2] {
    let db = |hundredths: i32| if hundredths <= -10000 { 0.0 } else { 10f32.powf(hundredths.min(0) as f32 / 2000.0) };
    let gain = db(volume);
    let left = if pan > 0 { db(-pan) } else { 1.0 };
    let right = if pan < 0 { db(pan) } else { 1.0 };
    [gain * left, gain * right]
}

/// The primary buffer's format until a program sets one (Windows'
/// default: 22.05 kHz, 8-bit, stereo).
const PRIMARY_FORMAT: Format = Format::pcm(22_050, 2, 8);

/// `DirectSoundCreate(8)` and `CoCreateInstance(CLSID_DirectSound(8))`: a
/// device object (initialised when made by the function). The device's
/// GUID and the out pointer at the program's whole addresses (#1689).
pub fn create_device(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u64, out: u64, outer: u64, initialised: bool) -> u32 {
    if out == 0 {
        return DSERR_INVALIDPARAM;
    }
    write_ptr(memory, out, 0);
    if outer != 0 {
        return DSERR_NOAGGREGATION;
    }
    if device != 0 && !is_playback(memory, device) {
        return DSERR_NODRIVER;
    }
    let object = new_object(ctx, memory, Object::Sound { level: 0, initialised });
    give(memory, out, object)
}

/// A GUID naming the output: ours, or a default playback one.
fn is_playback(memory: &mut dyn GuestMemory, at: u64) -> bool {
    let id = memory.read_bytes_at(at, 16).unwrap_or_default();
    [DEVICE_GUID, DEFAULT_PLAYBACK, DEFAULT_VOICE_PLAYBACK].iter().any(|g| guid(g) == id.as_slice())
}

/// `CoCreateInstance` of the DirectSound classes.
pub fn is_class(clsid: &[u8]) -> bool {
    guid(CLSID_DIRECT_SOUND) == clsid || guid(CLSID_DIRECT_SOUND8) == clsid
}

pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8], out: u32) -> u32 {
    let object = new_object(ctx, memory, Object::Sound { level: 0, initialised: false });
    let result = query_interface(ctx, memory, object, iid, u64::from(out));
    release(ctx, memory, object);
    result
}

/// A string in the process's memory, for a callback (ANSI or wide).
fn string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str, wide: bool) -> u32 {
    let bytes: Vec<u8> = if wide { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { text.bytes().chain([0]).collect() };
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32) else { return 0 };
    let _ = memory.write_bytes(at, &bytes);
    at
}

/// `DirectSound(Capture)Enumerate(callback, context)`: the primary driver
/// (no GUID), then the device.
fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, callback: u64, context: u64, capture: bool, wide: bool) -> u32 {
    if callback == 0 {
        return DSERR_INVALIDPARAM;
    }
    let (primary, name, id) = if capture {
        ("Primary Sound Capture Driver", super::winmm::INPUT_NAME, CAPTURE_GUID)
    } else {
        ("Primary Sound Driver", super::wasapi::DEVICE_NAME, DEVICE_GUID)
    };
    let Some(device) = ctx.shared.borrow_mut().heap.alloc(16) else { return DSERR_OUTOFMEMORY };
    let _ = memory.write_bytes(device, &guid(id));
    let module = string(ctx, memory, "", wide);
    for (guid_at, text) in [(0, primary), (device, name)] {
        let description = string(ctx, memory, text, wide);
        let more = memory.call_guest_at(callback, &[u64::from(guid_at), u64::from(description), u64::from(module), context]);
        ctx.shared.borrow_mut().heap.free(description);
        if more.is_some_and(|v| v as u32 == 0) {
            break;
        }
    }
    let shared = ctx.shared.borrow_mut();
    shared.heap.free(module);
    shared.heap.free(device);
    DS_OK
}

/// A function of `dsound.dll`.
pub fn dll_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64], count: usize) -> Option<ApiOutcome> {
    // (The arguments whole: a 64-bit program's GUIDs and out pointers may
    // be above 4 GiB, #1689.)
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let value = match name {
        "DirectSoundCreate" | "DirectSoundCreate8" => create_device(ctx, memory, arg(0), arg(1), arg(2), true),
        "DirectSoundEnumerateA" | "DirectSoundEnumerateW" => enumerate(ctx, memory, arg(0), arg(1), false, name.ends_with('W')),
        "DirectSoundCaptureEnumerateA" | "DirectSoundCaptureEnumerateW" => enumerate(ctx, memory, arg(0), arg(1), true, name.ends_with('W')),
        // Programs record with waveIn or WASAPI here.
        "DirectSoundCaptureCreate" | "DirectSoundCaptureCreate8" => {
            if arg(1) != 0 {
                write_ptr(memory, arg(1), 0);
            }
            DSERR_NODRIVER
        }
        "GetDeviceID" => {
            // (source, &destination): a default stands for the device.
            if arg(0) == 0 || arg(1) == 0 {
                DSERR_INVALIDPARAM
            } else {
                let source = memory.read_bytes_at(arg(0), 16).unwrap_or_default();
                let is = |text: &str| guid(text) == source.as_slice();
                let found = if is(DEFAULT_PLAYBACK) || is(DEFAULT_VOICE_PLAYBACK) || is(DEVICE_GUID) {
                    Some(DEVICE_GUID)
                } else if is(DEFAULT_CAPTURE) || is(DEFAULT_VOICE_CAPTURE) || is(CAPTURE_GUID) {
                    Some(CAPTURE_GUID)
                } else {
                    None
                };
                match found {
                    Some(id) => {
                        let _ = memory.write_bytes_at(arg(1), &guid(id));
                        DS_OK
                    }
                    None => DSERR_INVALIDPARAM,
                }
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(u64::from(value), count))
}

/// A method of one of the objects (`args[0]` is the object).
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let (kind, method) = split(name)?;
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    // The program's IIDs, descriptions, formats and out pointers whole: a
    // 64-bit program's may be above 4 GiB (#1689). `arg` stays for values
    // and OTW's own objects.
    let w = crate::win32::x64::whole_args(ctx, &args[..count.min(args.len())]);
    let at = |i: usize| w.get(i).copied().unwrap_or(0);
    let this = arg(0);
    poll(ctx, memory);
    let value = match (kind, method) {
        (_, "QueryInterface") => {
            let iid = memory.read_bytes_at(at(1), 16).unwrap_or_default();
            query_interface(ctx, memory, this, &iid, at(2))
        }
        (_, "AddRef") => add_ref(memory, this),
        (_, "Release") => release(ctx, memory, this),

        // ── IDirectSound(8) ──
        (Kind::Sound, "CreateSoundBuffer") => create_buffer(ctx, memory, this, at(1), at(2), at(3)),
        (Kind::Sound, "GetCaps") => device_caps(memory, at(1)),
        // (The original one of OTW's: none above 4 GiB.)
        (Kind::Sound, "DuplicateSoundBuffer") => duplicate(ctx, memory, u32::try_from(at(1)).unwrap_or(0), at(2)),
        (Kind::Sound, "SetCooperativeLevel") => {
            if !(1..=4).contains(&arg(2)) {
                DSERR_INVALIDPARAM
            } else {
                if let Some(Object::Sound { level, .. }) = ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().dsound.get_mut(&this) {
                    *level = arg(2);
                }
                DS_OK
            }
        }
        (Kind::Sound, "Compact") => DS_OK,
        // Stereo speakers (DSSPEAKER_STEREO, wide geometry).
        (Kind::Sound, "GetSpeakerConfig") => put_u32(memory, at(1), 0x0014_0004),
        (Kind::Sound, "SetSpeakerConfig") => DS_OK,
        (Kind::Sound, "Initialize") => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.ext.get_mut::<crate::win32::audio::State>().dsound.get_mut(&this) {
                Some(Object::Sound { initialised: true, .. }) => DSERR_ALREADYINITIALIZED,
                Some(Object::Sound { initialised, .. }) => {
                    *initialised = true;
                    DS_OK
                }
                _ => DSERR_INVALIDPARAM,
            }
        }
        // DS_UNCERTIFIED: no driver is WHQL's.
        (Kind::Sound, "VerifyCertification") => put_u32(memory, at(1), 1),

        // ── IDirectSoundBuffer(8) ──
        (Kind::Buffer, method) => buffer_call(ctx, memory, this, method, args, &w),

        // ── IDirectSoundNotify ──
        (Kind::Notify, "SetNotificationPositions") => {
            let target = match ctx.shared.borrow().ext.get::<crate::win32::audio::State>().dsound.get(&this) {
                Some(Object::Notify(b)) => *b,
                _ => 0,
            };
            set_notifications(ctx, memory, target, arg(1), at(2))
        }
        _ => E_NOTIMPL,
    };
    if super::tracing() {
        eprintln!("[audio] {name}{:x?} = {value:#x}", &args[..count.min(args.len())]);
    }
    Some(ApiOutcome::new(value, count))
}

/// DSCAPS: the device mixes in software, any rate from 100 Hz to 200 kHz,
/// 8 and 16-bit, mono and stereo.
fn device_caps(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    if at == 0 {
        return DSERR_INVALIDPARAM;
    }
    let mut caps = [0u32; 24];
    caps[0] = 96;
    // PRIMARYMONO, PRIMARYSTEREO, PRIMARY8BIT, PRIMARY16BIT,
    // CONTINUOUSRATE, SECONDARYMONO, SECONDARYSTEREO, SECONDARY8BIT,
    // SECONDARY16BIT.
    caps[1] = 0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x100 | 0x200 | 0x400 | 0x800;
    caps[2] = 100;
    caps[3] = 200_000;
    caps[4] = 1;
    let bytes: Vec<u8> = caps.iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(at, &bytes);
    DS_OK
}

/// `CreateSoundBuffer(&DSBUFFERDESC, &buffer, outer)`: the description,
/// its format and the out pointer at the program's whole addresses
/// (#1689).
fn create_buffer(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, desc: u64, out: u64, outer: u64) -> u32 {
    if desc == 0 || out == 0 {
        return DSERR_INVALIDPARAM;
    }
    write_ptr(memory, out, 0);
    if outer != 0 {
        return DSERR_NOAGGREGATION;
    }
    let size_field = u32_at(memory, desc).unwrap_or(0);
    if size_field < 20 {
        return DSERR_INVALIDPARAM;
    }
    let flags = u32_at(memory, desc + 4).unwrap_or(0);
    let bytes = u32_at(memory, desc + 8).unwrap_or(0);
    let format_at = read_ptr(memory, desc + 16);
    let object = if flags & DSBCAPS_PRIMARYBUFFER != 0 {
        if bytes != 0 || format_at != 0 {
            return DSERR_INVALIDPARAM;
        }
        let format = PRIMARY_FORMAT;
        Buffer {
            primary: true,
            flags: flags | DSBCAPS_LOCSOFTWARE,
            format,
            size: format.rate / 4 * format.block_align() as u32,
            data: 0,
            stream: 0,
            playing: false,
            looping: false,
            fed: 0,
            base: 0,
            base_played: 0,
            base_absolute: 0,
            notified: 0,
            volume: 0,
            pan: 0,
            frequency: format.rate,
            notifications: Vec::new(),
            device,
        }
    } else {
        let Some(format) = read_format(memory, format_at) else {
            return if format_at == 0 { DSERR_INVALIDPARAM } else { DSERR_BADFORMAT };
        };
        let block = format.block_align() as u32;
        if !(4..=0x0FFF_FFFF).contains(&bytes) || bytes < block {
            return DSERR_INVALIDPARAM;
        }
        let size = bytes / block * block;
        let data = ctx.shared.borrow_mut().heap.alloc(size).or_else(|| memory.map_region(crate::kernel::memory::POOL_BASE, size)).unwrap_or(0);
        if data == 0 {
            return DSERR_OUTOFMEMORY;
        }
        // A new buffer holds silence.
        let silence = if !format.float && format.bits == 8 { 0x80 } else { 0 };
        // (In place, a piece at a time: up to 256 MiB, #348.)
        let _ = memory.fill_bytes(data, silence, size as usize);
        let (owner, name) = (super::pid(ctx), super::stream_name(ctx));
        let stream = mixer::with(|m| m.open(owner, format.rate, &name));
        Buffer {
            primary: false,
            flags: flags | DSBCAPS_LOCSOFTWARE,
            format,
            size,
            data,
            stream,
            playing: false,
            looping: false,
            fed: 0,
            base: 0,
            base_played: 0,
            base_absolute: 0,
            notified: 0,
            volume: 0,
            pan: 0,
            frequency: format.rate,
            notifications: Vec::new(),
            device,
        }
    };
    let object = new_object(ctx, memory, Object::Buffer(object));
    give(memory, out, object)
}

/// `DuplicateSoundBuffer(original, &duplicate)`: the same memory, a
/// position, volume and stream of its own.
fn duplicate(ctx: &ApiContext, memory: &mut dyn GuestMemory, original: u32, out: u64) -> u32 {
    if out == 0 {
        return DSERR_INVALIDPARAM;
    }
    write_ptr(memory, out, 0);
    let Some(source) = buffer(ctx, original) else { return DSERR_INVALIDPARAM };
    if source.primary {
        return DSERR_INVALIDCALL;
    }
    let (owner, name) = (super::pid(ctx), super::stream_name(ctx));
    let stream = mixer::with(|m| {
        let id = m.open(owner, source.frequency, &name);
        if let Some(s) = m.stream_mut(id) {
            s.volume = gains(source.volume, source.pan);
        }
        id
    });
    let copy = Buffer {
        stream,
        playing: false,
        looping: false,
        fed: 0,
        base: 0,
        base_played: 0,
        base_absolute: 0,
        notified: 0,
        notifications: Vec::new(),
        ..source
    };
    let object = new_object(ctx, memory, Object::Buffer(copy));
    give(memory, out, object)
}

/// IDirectSoundBuffer's methods.
/// `w`: the arguments whole, for the program's pointers (#1689).
fn buffer_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, method: &str, args: &[u32], w: &[u64]) -> u32 {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let at = |i: usize| w.get(i).copied().unwrap_or(0);
    let Some(b) = buffer(ctx, this) else { return DSERR_INVALIDPARAM };
    let played = if b.stream != 0 { mixer::with(|m| m.played(b.stream)) } else { mixer::with(|m| m.rendered) };
    // Volume, pan and frequency only for a buffer made with their control.
    let needed = match method {
        "GetVolume" | "SetVolume" => DSBCAPS_CTRLVOLUME,
        "GetPan" | "SetPan" => DSBCAPS_CTRLPAN,
        "GetFrequency" | "SetFrequency" => DSBCAPS_CTRLFREQUENCY,
        _ => 0,
    };
    if needed != 0 && !b.primary && b.flags & needed == 0 {
        return DSERR_CONTROLUNAVAIL;
    }
    match method {
        "GetCaps" => {
            // DSBCAPS: size, flags, bytes, transfer rate, CPU overhead.
            if at(1) == 0 {
                return DSERR_INVALIDPARAM;
            }
            put_u32(memory, at(1) + 4, b.flags);
            put_u32(memory, at(1) + 8, b.size);
            put_u32(memory, at(1) + 12, 0);
            put_u32(memory, at(1) + 16, 0)
        }
        "GetCurrentPosition" => {
            let (play, write) = if b.primary {
                // Where the card is, in a ring the primary buffer's size.
                let block = b.format.block_align() as u64;
                let at = (played * u64::from(b.format.rate) / u64::from(mixer::RATE) * block % u64::from(b.size)) as u32;
                (at, (at + (b.lead_frames() as u32 * block as u32)) % b.size)
            } else if b.playing {
                (b.play_position(played), b.fed % b.size)
            } else {
                let at = b.play_position(played) % b.size;
                (at, at)
            };
            if at(1) != 0 {
                put_u32(memory, at(1), play);
            }
            if at(2) != 0 {
                put_u32(memory, at(2), write);
            }
            DS_OK
        }
        "GetFormat" => {
            // (format, size, &written): with no format, the size wanted.
            let bytes = waveformatex(&b.format);
            if at(1) == 0 {
                return put_u32(memory, at(3), bytes.len() as u32);
            }
            let n = (arg(2) as usize).min(bytes.len());
            let _ = memory.write_bytes_at(at(1), &bytes[..n]);
            if at(3) != 0 {
                put_u32(memory, at(3), n as u32);
            }
            DS_OK
        }
        "GetVolume" => put_u32(memory, at(1), b.volume as u32),
        "GetPan" => put_u32(memory, at(1), b.pan as u32),
        "GetFrequency" => put_u32(memory, at(1), b.frequency),
        "GetStatus" => {
            let status = if b.playing { DSBSTATUS_PLAYING | if b.looping { DSBSTATUS_LOOPING } else { 0 } } else { 0 };
            put_u32(memory, at(1), status)
        }
        "Initialize" => DSERR_ALREADYINITIALIZED,
        "Lock" => lock(ctx, memory, this, &b, played, args, w),
        "Unlock" | "Restore" => DS_OK,
        "Play" => {
            if b.primary {
                with_buffer(ctx, this, |b| b.playing = true);
                return DS_OK;
            }
            let looping = arg(3) & DSBPLAY_LOOPING != 0;
            let already = b.playing;
            with_buffer(ctx, this, |b| {
                b.playing = true;
                b.looping = looping;
            });
            if !already {
                // From the position it stopped at: rebase on the stream's
                // count.
                with_buffer(ctx, this, |b| {
                    b.base_played = played;
                    b.fed = b.base;
                });
            }
            feed(ctx, memory, this);
            mixer::with(|m| m.set_running(b.stream, true));
            DS_OK
        }
        "Stop" => {
            if b.primary {
                with_buffer(ctx, this, |b| b.playing = false);
                return DS_OK;
            }
            if b.playing {
                stop(ctx, this, played, true);
            }
            DS_OK
        }
        "SetCurrentPosition" => {
            if b.primary {
                return DSERR_INVALIDCALL;
            }
            let block = b.format.block_align() as u32;
            let at = (arg(1) % b.size) / block * block;
            mixer::with(|m| m.flush(b.stream));
            with_buffer(ctx, this, |b| {
                b.base = at;
                b.base_played = played;
                b.base_absolute = u64::from(at);
                b.notified = u64::from(at);
                b.fed = at;
            });
            if b.playing {
                feed(ctx, memory, this);
            }
            DS_OK
        }
        "SetFormat" => {
            if !b.primary {
                return DSERR_INVALIDCALL;
            }
            if level(ctx, b.device) < DSSCL_PRIORITY {
                return DSERR_PRIOLEVELNEEDED;
            }
            match read_format(memory, at(1)) {
                Some(format) => {
                    with_buffer(ctx, this, |b| {
                        b.format = format;
                        b.frequency = format.rate;
                        b.size = (format.rate / 4).max(1) * format.block_align() as u32;
                    });
                    DS_OK
                }
                None if at(1) == 0 => DSERR_INVALIDPARAM,
                None => DSERR_BADFORMAT,
            }
        }
        "SetVolume" => {
            let volume = arg(1) as i32;
            if !(-10000..=0).contains(&volume) {
                return DSERR_INVALIDPARAM;
            }
            with_buffer(ctx, this, |b| b.volume = volume);
            apply_gains(ctx, this);
            DS_OK
        }
        "SetPan" => {
            let pan = arg(1) as i32;
            if !(-10000..=10000).contains(&pan) {
                return DSERR_INVALIDPARAM;
            }
            with_buffer(ctx, this, |b| b.pan = pan);
            apply_gains(ctx, this);
            DS_OK
        }
        "SetFrequency" => {
            if b.primary {
                return DSERR_CONTROLUNAVAIL;
            }
            // 0: the buffer's own rate.
            let frequency = if arg(1) == 0 { b.format.rate } else { arg(1) };
            if !(100..=200_000).contains(&frequency) {
                return DSERR_INVALIDPARAM;
            }
            with_buffer(ctx, this, |b| b.frequency = frequency);
            mixer::with(|m| m.set_rate(b.stream, frequency));
            DS_OK
        }
        _ => E_NOTIMPL,
    }
}

/// The 18 bytes of a WAVEFORMATEX for `format` (PCM or float).
fn waveformatex(format: &Format) -> Vec<u8> {
    let tag: u16 = if format.float { 3 } else { 1 };
    let block = format.block_align() as u32;
    let mut bytes = Vec::with_capacity(18);
    bytes.extend_from_slice(&tag.to_le_bytes());
    bytes.extend_from_slice(&format.channels.to_le_bytes());
    bytes.extend_from_slice(&format.rate.to_le_bytes());
    bytes.extend_from_slice(&(format.rate * block).to_le_bytes());
    bytes.extend_from_slice(&(block as u16).to_le_bytes());
    bytes.extend_from_slice(&format.bits.to_le_bytes());
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes
}

fn apply_gains(ctx: &ApiContext, this: u32) {
    let Some(b) = buffer(ctx, this) else { return };
    mixer::with(|m| {
        if let Some(s) = m.stream_mut(b.stream) {
            s.volume = gains(b.volume, b.pan);
        }
    });
}

/// `Lock(offset, bytes, &first, &first bytes, &second, &second bytes,
/// flags)`: one or two pieces of the buffer (the second where it wraps).
/// The four out pointers whole (`w`): a 64-bit program's may be above
/// 4 GiB (#1689).
fn lock(ctx: &ApiContext, memory: &mut dyn GuestMemory, _this: u32, b: &Buffer, played: u64, args: &[u32], w: &[u64]) -> u32 {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let at = |i: usize| w.get(i).copied().unwrap_or(0);
    if b.primary {
        // No hardware buffer to write: as Windows with software mixing.
        return if level(ctx, b.device) == DSSCL_WRITEPRIMARY { DSERR_INVALIDCALL } else { DSERR_PRIOLEVELNEEDED };
    }
    if at(3) == 0 || at(4) == 0 {
        return DSERR_INVALIDPARAM;
    }
    let flags = arg(7);
    let offset = if flags & DSBLOCK_FROMWRITECURSOR != 0 {
        if b.playing {
            b.fed % b.size
        } else {
            b.play_position(played) % b.size
        }
    } else {
        arg(1)
    };
    let bytes = if flags & DSBLOCK_ENTIREBUFFER != 0 { b.size } else { arg(2) };
    if offset >= b.size || bytes == 0 || bytes > b.size {
        return DSERR_INVALIDPARAM;
    }
    let first = bytes.min(b.size - offset);
    write_ptr(memory, at(3), u64::from(b.data + offset));
    put_u32(memory, at(4), first);
    let rest = bytes - first;
    if at(5) != 0 {
        write_ptr(memory, at(5), if rest > 0 { u64::from(b.data) } else { 0 });
    }
    if at(6) != 0 {
        put_u32(memory, at(6), rest);
    }
    DS_OK
}

/// Stop a playing buffer where its play cursor is (`keep`), or at its
/// start once a one-shot buffer has played to its end; its stop
/// notifications are set.
fn stop(ctx: &ApiContext, this: u32, played: u64, keep: bool) {
    let mut events = Vec::new();
    let stream = with_buffer(ctx, this, |b| {
        let at = if keep { b.play_position(played) % b.size } else { 0 };
        b.playing = false;
        b.base = at;
        b.base_played = played;
        b.base_absolute = u64::from(at);
        b.notified = u64::from(at);
        b.fed = at;
        events.extend(b.notifications.iter().filter(|(offset, _)| *offset == DSBPN_OFFSETSTOP).map(|(_, event)| *event));
        b.stream
    });
    if let Some(stream) = stream {
        mixer::with(|m| {
            m.set_running(stream, false);
            m.flush(stream);
        });
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<crate::win32::audio::State>().notices.extend(events.into_iter().map(super::Notice::Event));
}

/// Read the buffer into its stream up to the lead past the play cursor.
fn feed(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32) {
    let Some(b) = buffer(ctx, this) else { return };
    if !b.playing || b.primary {
        return;
    }
    let block = b.format.block_align() as u32;
    let queued = mixer::with(|m| m.queued(b.stream));
    let mut want = b.lead_frames().saturating_sub(queued) as u32 * block;
    let mut fed = b.fed;
    let mut bytes = Vec::new();
    while want > 0 {
        if fed >= b.size {
            if !b.looping {
                break;
            }
            fed = 0;
        }
        let n = want.min(b.size - fed);
        bytes.extend(memory.read_bytes(b.data + fed, n as usize).unwrap_or_else(|| vec![0; n as usize]));
        fed += n;
        want -= n;
    }
    if bytes.is_empty() {
        return;
    }
    let frames = crate::audio::format::decode(&bytes, &b.format);
    mixer::with(|m| m.write(b.stream, &frames));
    with_buffer(ctx, this, |b| b.fed = if b.looping { fed % b.size } else { fed });
}

/// `SetNotificationPositions(count, positions)`: only while stopped.
/// The DSBPOSITIONNOTIFY array at the program's whole address (#1689).
fn set_notifications(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, count: u32, at: u64) -> u32 {
    let Some(b) = buffer(ctx, target) else { return DSERR_INVALIDPARAM };
    if b.playing {
        return DSERR_INVALIDCALL;
    }
    if count > 0 && at == 0 {
        return DSERR_INVALIDPARAM;
    }
    // DSBPOSITIONNOTIFY: an offset and an event handle (8-aligned on x64).
    let stride = if memory.ptr_size() == 8 { 16 } else { 8 };
    let handle_at: u64 = if memory.ptr_size() == 8 { 8 } else { 4 };
    let mut list = Vec::new();
    for i in 0..count.min(4096) {
        let entry = at + u64::from(i * stride);
        let offset = u32_at(memory, entry).unwrap_or(0);
        let event = u32_at(memory, entry + handle_at).unwrap_or(0);
        if offset != DSBPN_OFFSETSTOP && offset >= b.size {
            return DSERR_INVALIDPARAM;
        }
        list.push((offset, event));
    }
    with_buffer(ctx, target, |b| b.notifications = list);
    DS_OK
}

/// Keep the playing buffers' streams fed, set the events of the
/// notification positions their play cursors passed, and stop one-shot
/// buffers that played to their end.
pub fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let playing: Vec<u32> = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().dsound.iter().filter(|(_, o)| o.playing()).map(|(&a, _)| a).collect();
    for this in playing {
        let Some(b) = buffer(ctx, this) else { continue };
        if b.primary {
            continue;
        }
        let played = mixer::with(|m| m.played(b.stream));
        // Notifications between where the cursor was and where it is.
        let now = b.absolute(played);
        let size = u64::from(b.size.max(1));
        let mut events = Vec::new();
        for &(offset, event) in &b.notifications {
            if offset == DSBPN_OFFSETSTOP {
                continue;
            }
            let offset = u64::from(offset);
            // The first time after `notified` the cursor is at `offset`.
            let from = b.notified + 1;
            let next = if from <= offset { offset } else { offset + (from - offset).div_ceil(size) * size };
            if next <= now && (b.looping || next < size + 1) {
                events.push(event);
            }
        }
        with_buffer(ctx, this, |b| b.notified = now);
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().notices.extend(events.into_iter().map(super::Notice::Event));
        // A one-shot buffer played to its end stops, at its start.
        if !b.looping && b.fed >= b.size && mixer::with(|m| m.drained(b.stream)) {
            stop(ctx, this, played, false);
            continue;
        }
        feed(ctx, memory, this);
    }
}

#[cfg(test)]
#[path = "dsound_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::nt6::testing::Sparse;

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

    struct Test {
        ctx: ApiContext,
        memory: Sparse,
    }

    impl Test {
        fn new(ptr_size: u32) -> Self {
            let ctx = ApiContext::default();
            // The tests take the notices themselves.
            ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().delivering = true;
            Self { ctx, memory: Sparse::new(ptr_size) }
        }

        fn call(&mut self, kind: Kind, method: &str, args: &[u32]) -> u32 {
            let name = format!("{}{method}", prefix(kind));
            dispatch(&self.ctx, &mut self.memory, &name, args).unwrap_or_else(|| panic!("{name}")).value
        }

        fn dll(&mut self, name: &str, args: &[u64]) -> u32 {
            let count = dll_arg_count(name).unwrap();
            dll_call(&self.ctx, &mut self.memory, name, args, count).unwrap().value as u32
        }

        fn out(&mut self) -> u32 {
            self.memory.read_ptr(0x7000).unwrap() as u32
        }

        fn device(&mut self) -> u32 {
            assert_eq!(self.dll("DirectSoundCreate8", &[0, 0x7000, 0]), DS_OK);
            let device = self.out();
            assert_eq!(self.call(Kind::Sound, "SetCooperativeLevel", &[device, 0x1234, DSSCL_PRIORITY]), DS_OK);
            device
        }

        /// A secondary buffer of `bytes` bytes of 16-bit mono at `rate`
        /// with `flags`.
        fn buffer(&mut self, device: u32, rate: u32, bytes: u32, flags: u32) -> u32 {
            let mut format = vec![1u8, 0, 1, 0];
            format.extend_from_slice(&rate.to_le_bytes());
            format.extend_from_slice(&(rate * 2).to_le_bytes());
            format.extend_from_slice(&[2, 0, 16, 0, 0, 0]);
            let _ = self.memory.write_bytes(0x6100, &format);
            let desc = 0x6000;
            let _ = self.memory.write_bytes(desc, &[0u8; 40]);
            let _ = self.memory.write_u32(desc, if self.memory.ptr_size() == 8 { 40 } else { 36 });
            let _ = self.memory.write_u32(desc + 4, flags);
            let _ = self.memory.write_u32(desc + 8, bytes);
            let _ = self.memory.write_ptr(desc + 16, 0x6100);
            assert_eq!(self.call(Kind::Sound, "CreateSoundBuffer", &[device, desc, 0x7000, 0]), DS_OK);
            self.out()
        }

        /// Write 16-bit samples at `offset` through Lock and Unlock.
        fn write(&mut self, buffer: u32, offset: u32, samples: &[i16]) {
            let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            assert_eq!(self.call(Kind::Buffer, "Lock", &[buffer, offset, bytes.len() as u32, 0x7100, 0x7110, 0x7120, 0x7130, 0]), DS_OK);
            let (first, first_len) = (self.memory.read_ptr(0x7100).unwrap() as u32, self.memory.read_u32(0x7110).unwrap());
            let (second, second_len) = (self.memory.read_ptr(0x7120).unwrap() as u32, self.memory.read_u32(0x7130).unwrap());
            let _ = self.memory.write_bytes(first, &bytes[..first_len as usize]);
            if second_len > 0 {
                let _ = self.memory.write_bytes(second, &bytes[first_len as usize..]);
            }
            assert_eq!(self.call(Kind::Buffer, "Unlock", &[buffer, first, first_len, second, second_len]), DS_OK);
        }

        fn position(&mut self, buffer: u32) -> (u32, u32) {
            assert_eq!(self.call(Kind::Buffer, "GetCurrentPosition", &[buffer, 0x7200, 0x7204]), DS_OK);
            (self.memory.read_u32(0x7200).unwrap(), self.memory.read_u32(0x7204).unwrap())
        }
    }

    fn render(frames: usize) -> Vec<[f32; 2]> {
        let mut out = vec![[0.0f32; 2]; frames];
        mixer::with(|m| m.render(&mut out));
        out
    }

    #[test]
    fn a_looping_buffer_plays_through_the_mixer_with_its_cursors() {
        let _mixer = mixer_lock();
        for ptr_size in [4, 8] {
            let mut t = Test::new(ptr_size);
            let device = t.device();
            // 4800 frames (0.1 s) at 48 kHz.
            let buffer = t.buffer(device, 48_000, 9600, DSBCAPS_CTRLVOLUME | DSBCAPS_CTRLPAN | DSBCAPS_CTRLFREQUENCY);
            let ramp: Vec<i16> = (0..4800).map(|i| (i * 4) as i16).collect();
            t.write(buffer, 0, &ramp);
            assert_eq!(t.position(buffer), (0, 0));
            assert_eq!(t.call(Kind::Buffer, "Play", &[buffer, 0, 0, DSBPLAY_LOOPING]), DS_OK);
            t.call(Kind::Buffer, "GetStatus", &[buffer, 0x7300]);
            assert_eq!(t.memory.read_u32(0x7300), Some(DSBSTATUS_PLAYING | DSBSTATUS_LOOPING));
            // The write cursor is 30 ms (1440 frames) ahead.
            assert_eq!(t.position(buffer), (0, 2880));
            let out = render(100);
            assert_eq!(out[10][0], 40.0 / 32768.0, "the buffer's samples");
            assert_eq!(t.position(buffer), (200, 3080));
            // Round the end: it wraps.
            for _ in 0..50 {
                render(100);
                poll(&t.ctx, &mut t.memory);
            }
            assert_eq!(t.position(buffer).0, (5100 % 4800) * 2);
            // Lock wraps too: from the write cursor.
            assert_eq!(t.call(Kind::Buffer, "Lock", &[buffer, 0, 9000, 0x7100, 0x7110, 0x7120, 0x7130, DSBLOCK_FROMWRITECURSOR]), DS_OK);
            let write = t.position(buffer).1;
            assert_eq!(t.memory.read_ptr(0x7100).unwrap() as u32 - t.memory.read_ptr(0x7120).unwrap() as u32, write);
            assert_eq!(t.memory.read_u32(0x7110), Some(9600 - write));
            assert_eq!(t.memory.read_u32(0x7130), Some(9000 - (9600 - write)));
            // Stop keeps the position; Play goes on from there.
            assert_eq!(t.call(Kind::Buffer, "Stop", &[buffer]), DS_OK);
            let stopped = t.position(buffer);
            assert_eq!(stopped.0, stopped.1);
            render(100);
            assert_eq!(t.position(buffer), stopped);
            t.call(Kind::Buffer, "Play", &[buffer, 0, 0, DSBPLAY_LOOPING]);
            render(10);
            assert_eq!(t.position(buffer).0, stopped.0 + 20);
            // SetCurrentPosition moves both.
            t.call(Kind::Buffer, "SetCurrentPosition", &[buffer, 1001]);
            assert_eq!(t.position(buffer), (1000, 1000 + 2880));
            t.call(Kind::Buffer, "Stop", &[buffer]);
            t.call(Kind::Buffer, "Release", &[buffer]);
            assert_eq!(t.call(Kind::Sound, "Release", &[device]), 0);
            assert!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().dsound.is_empty());
        }
    }

    #[test]
    fn a_one_shot_buffer_stops_at_its_end_and_tells_its_notifications() {
        let _mixer = mixer_lock();
        let mut t = Test::new(4);
        let device = t.device();
        let buffer = t.buffer(device, 48_000, 2000, DSBCAPS_CTRLPOSITIONNOTIFY);
        t.write(buffer, 0, &[1000; 1000]);
        let iid_at = 0x6800;
        let _ = t.memory.write_bytes(iid_at, &guid(IID_NOTIFY));
        assert_eq!(t.call(Kind::Buffer, "QueryInterface", &[buffer, iid_at, 0x7000]), DS_OK);
        let notify = t.out();
        // Half way, and when it stops.
        let _ = t.memory.write_u32(0x6900, 1000);
        let _ = t.memory.write_u32(0x6904, 0x51);
        let _ = t.memory.write_u32(0x6908, DSBPN_OFFSETSTOP);
        let _ = t.memory.write_u32(0x690C, 0x52);
        assert_eq!(t.call(Kind::Notify, "SetNotificationPositions", &[notify, 2, 0x6900]), DS_OK);
        t.call(Kind::Buffer, "Play", &[buffer, 0, 0, 0]);
        assert_eq!(t.call(Kind::Notify, "SetNotificationPositions", &[notify, 2, 0x6900]), DSERR_INVALIDCALL, "not while playing");
        render(400);
        poll(&t.ctx, &mut t.memory);
        assert!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices.is_empty());
        render(200);
        poll(&t.ctx, &mut t.memory);
        assert_eq!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices, vec![super::super::Notice::Event(0x51)], "past the middle");
        let out = render(500);
        assert_eq!(out[300][0], 1000.0 / 32768.0);
        assert_eq!(out[450][0], 0.0, "silence after its end");
        poll(&t.ctx, &mut t.memory);
        assert_eq!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices.last(), Some(&super::super::Notice::Event(0x52)), "it stopped");
        t.call(Kind::Buffer, "GetStatus", &[buffer, 0x7300]);
        assert_eq!(t.memory.read_u32(0x7300), Some(0));
        assert_eq!(t.position(buffer), (0, 0), "back at its start");
        t.call(Kind::Notify, "Release", &[notify]);
        t.call(Kind::Buffer, "Release", &[buffer]);
        t.call(Kind::Sound, "Release", &[device]);
    }

    #[test]
    fn volume_pan_and_frequency_go_to_the_stream() {
        let _mixer = mixer_lock();
        let mut t = Test::new(8);
        let device = t.device();
        let plain = t.buffer(device, 22_050, 4410, 0);
        assert_eq!(t.call(Kind::Buffer, "SetVolume", &[plain, (-600i32) as u32]), DSERR_CONTROLUNAVAIL);
        let buffer = t.buffer(device, 22_050, 4410, DSBCAPS_CTRLVOLUME | DSBCAPS_CTRLPAN | DSBCAPS_CTRLFREQUENCY);
        let stream = buffer_stream(&t, buffer);
        // -6 dB, panned right by 6 dB.
        assert_eq!(t.call(Kind::Buffer, "SetVolume", &[buffer, (-600i32) as u32]), DS_OK);
        assert_eq!(t.call(Kind::Buffer, "SetPan", &[buffer, 600]), DS_OK);
        let volume = mixer::with(|m| m.stream(stream).unwrap().volume);
        assert!((volume[0] - 0.501 * 0.501).abs() < 0.002 && (volume[1] - 0.501).abs() < 0.002, "{volume:?}");
        t.call(Kind::Buffer, "GetVolume", &[buffer, 0x7300]);
        assert_eq!(t.memory.read_u32(0x7300), Some((-600i32) as u32));
        assert_eq!(t.call(Kind::Buffer, "SetVolume", &[buffer, 1]), DSERR_INVALIDPARAM);
        assert_eq!(t.call(Kind::Buffer, "SetFrequency", &[buffer, 44_100]), DS_OK);
        t.call(Kind::Buffer, "GetFrequency", &[buffer, 0x7300]);
        assert_eq!(t.memory.read_u32(0x7300), Some(44_100));
        // At 44.1 kHz its 4410 bytes (2205 frames) last 50 ms.
        t.call(Kind::Buffer, "Play", &[buffer, 0, 0, 0]);
        for _ in 0..30 {
            render(100);
            poll(&t.ctx, &mut t.memory);
        }
        t.call(Kind::Buffer, "GetStatus", &[buffer, 0x7300]);
        assert_eq!(t.memory.read_u32(0x7300), Some(0), "played through in 50 ms");
        t.call(Kind::Buffer, "SetFrequency", &[buffer, 0]);
        t.call(Kind::Buffer, "GetFrequency", &[buffer, 0x7300]);
        assert_eq!(t.memory.read_u32(0x7300), Some(22_050), "0: its own rate");
        assert!((gains(-10000, 0)[0]).abs() < 1e-6);
        assert_eq!(gains(0, -10000), [1.0, 0.0]);
        for b in [plain, buffer] {
            t.call(Kind::Buffer, "Release", &[b]);
        }
        t.call(Kind::Sound, "Release", &[device]);
    }

    fn buffer_stream(t: &Test, buffer: u32) -> u32 {
        match t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().dsound.get(&buffer) {
            Some(Object::Buffer(b)) => b.stream,
            _ => 0,
        }
    }

    #[test]
    fn the_primary_buffer_describes_the_output() {
        let _mixer = mixer_lock();
        let mut t = Test::new(4);
        assert_eq!(t.dll("DirectSoundCreate", &[0, 0x7000, 0]), DS_OK);
        let device = t.out();
        let desc = 0x6000;
        let _ = t.memory.write_bytes(desc, &[0u8; 36]);
        let _ = t.memory.write_u32(desc, 36);
        let _ = t.memory.write_u32(desc + 4, DSBCAPS_PRIMARYBUFFER | DSBCAPS_CTRLVOLUME);
        assert_eq!(t.call(Kind::Sound, "CreateSoundBuffer", &[device, desc, 0x7000, 0]), DS_OK);
        let primary = t.out();
        // Its format only with the priority level.
        let format = Format::pcm(44_100, 2, 16).extensible();
        let _ = t.memory.write_bytes(0x6100, &format);
        assert_eq!(t.call(Kind::Buffer, "SetFormat", &[primary, 0x6100]), DSERR_PRIOLEVELNEEDED);
        t.call(Kind::Sound, "SetCooperativeLevel", &[device, 0x1234, DSSCL_PRIORITY]);
        assert_eq!(t.call(Kind::Buffer, "SetFormat", &[primary, 0x6100]), DS_OK);
        assert_eq!(t.call(Kind::Buffer, "GetFormat", &[primary, 0x6200, 18, 0x7300]), DS_OK);
        assert_eq!(Format::parse(&t.memory.read_bytes(0x6200, 18).unwrap()), Some(Format::pcm(44_100, 2, 16)));
        assert_eq!(t.call(Kind::Buffer, "Lock", &[primary, 0, 4, 0x7100, 0x7110, 0, 0, 0]), DSERR_PRIOLEVELNEEDED);
        assert_eq!(t.call(Kind::Buffer, "Play", &[primary, 0, 0, DSBPLAY_LOOPING]), DS_OK);
        // No notifications on it.
        let _ = t.memory.write_bytes(0x6800, &guid(IID_NOTIFY));
        assert_eq!(t.call(Kind::Buffer, "QueryInterface", &[primary, 0x6800, 0x7000]), E_NOINTERFACE);
        // The device's capabilities.
        assert_eq!(t.call(Kind::Sound, "GetCaps", &[device, 0x6400]), DS_OK);
        assert_eq!((t.memory.read_u32(0x6400 + 8), t.memory.read_u32(0x6400 + 12)), (Some(100), Some(200_000)));
        // A secondary buffer without a format, or a bad one, is refused.
        let _ = t.memory.write_u32(desc + 4, 0);
        let _ = t.memory.write_u32(desc + 8, 1000);
        assert_eq!(t.call(Kind::Sound, "CreateSoundBuffer", &[device, desc, 0x7000, 0]), DSERR_INVALIDPARAM);
        let _ = t.memory.write_u32(0x6100, 2 | 1 << 16);
        let _ = t.memory.write_u32(desc + 16, 0x6100);
        assert_eq!(t.call(Kind::Sound, "CreateSoundBuffer", &[device, desc, 0x7000, 0]), DSERR_BADFORMAT);
        t.call(Kind::Buffer, "Release", &[primary]);
        t.call(Kind::Sound, "Release", &[device]);
    }

    #[test]
    fn a_duplicate_shares_the_memory_and_plays_on_its_own() {
        let _mixer = mixer_lock();
        let mut t = Test::new(4);
        let device = t.device();
        let buffer = t.buffer(device, 48_000, 200, 0);
        t.write(buffer, 0, &[500; 100]);
        assert_eq!(t.call(Kind::Sound, "DuplicateSoundBuffer", &[device, buffer, 0x7000]), DS_OK);
        let copy = t.out();
        assert_ne!(buffer_stream(&t, copy), buffer_stream(&t, buffer));
        t.call(Kind::Buffer, "Release", &[buffer]);
        // The memory stays for the duplicate.
        t.call(Kind::Buffer, "Play", &[copy, 0, 0, 0]);
        let out = render(50);
        assert_eq!(out[49][0], 500.0 / 32768.0);
        t.call(Kind::Buffer, "Release", &[copy]);
        t.call(Kind::Sound, "Release", &[device]);
    }

    #[test]
    fn the_device_is_found_by_its_guid_and_by_the_defaults() {
        let _mixer = mixer_lock();
        let mut t = Test::new(4);
        let _ = t.memory.write_bytes(0x6000, &guid(DEFAULT_PLAYBACK));
        assert_eq!(t.dll("GetDeviceID", &[0x6000, 0x6100]), DS_OK);
        assert_eq!(t.memory.read_bytes(0x6100, 16).unwrap(), guid(DEVICE_GUID));
        assert_eq!(t.dll("DirectSoundCreate8", &[0x6100, 0x7000, 0]), DS_OK);
        let device = t.out();
        t.call(Kind::Sound, "Release", &[device]);
        let _ = t.memory.write_bytes(0x6000, &guid(DEFAULT_CAPTURE));
        assert_eq!(t.dll("GetDeviceID", &[0x6000, 0x6100]), DS_OK);
        assert_eq!(t.dll("DirectSoundCreate8", &[0x6100, 0x7000, 0]), DSERR_NODRIVER, "a capture device does not play");
        assert_eq!(t.dll("DirectSoundCreate8", &[0, 0x7000, 0x1]), DSERR_NOAGGREGATION);
        // CoCreateInstance then Initialize.
        let iid = guid(IID_DIRECT_SOUND8);
        assert_eq!(create(&t.ctx, &mut t.memory, &iid, 0x7000), DS_OK);
        let made = t.out();
        assert_eq!(t.call(Kind::Sound, "Initialize", &[made, 0]), DS_OK);
        assert_eq!(t.call(Kind::Sound, "Initialize", &[made, 0]), DSERR_ALREADYINITIALIZED);
        t.call(Kind::Sound, "Release", &[made]);
        assert!(is_class(&guid(CLSID_DIRECT_SOUND)) && !is_class(&guid(IID_BUFFER)));
    }

    #[test]
    fn every_method_has_an_entry_point_and_a_count() {
        for name in entry_names() {
            assert!(arg_count(&name).is_some(), "{name}");
        }
        assert_eq!(arg_count("DSOUND_Buffer_Lock"), Some(8));
        assert_eq!(dll_arg_count("DirectSoundCreate8"), Some(3));
    }

    #[test]
    fn a_64_bit_enumeration_callback_above_4_gib_is_called_at_its_whole_address() {
        // #271: it was called at the low 32 bits of its address.
        use crate::win32::nt6::testing::{Calls, HIGH};
        let ctx = ApiContext::default();
        let mut memory = Calls::new(Sparse::new(8));
        memory.result = 1;
        enumerate(&ctx, &mut memory, HIGH, 0x1_0000_0042, false, true);
        assert_eq!(memory.calls.len(), 2, "the primary driver, then the device");
        assert!(memory.calls.iter().all(|(function, args)| *function == HIGH && args[3] == 0x1_0000_0042));
    }
}
