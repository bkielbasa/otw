//! WASAPI, the audio API of Windows Vista and later (what Firefox and
//! most current programs play sound with): `MMDeviceEnumerator` and its two
//! endpoints, the speakers (render) and the line in (capture), the
//! endpoints' property stores and volumes, and audio clients in shared
//! mode with their render, capture, volume, clock and session services.
//! Also AVRT's thread characteristics, which audio threads ask for.
//!
//! A render client's buffer is guest memory the program fills
//! (`GetBuffer`); what it releases (`ReleaseBuffer`) is copied into the
//! client's stream in the mixer, which plays it. The padding is what the
//! stream still has queued. A capture client's stream is in the recorder
//! (`crate::audio::input`): `IAudioCaptureClient::GetBuffer` hands out a
//! device period of what it recorded, in the client's format, and
//! `ReleaseBuffer` takes it. An event-driven client's event is set every
//! device period while it runs, as Windows' audio engine does.
//!
//! Loopback (#1966, OBS Studio's desktop audio): a client initialised on
//! a render endpoint with `AUDCLNT_STREAMFLAGS_LOOPBACK` records what
//! plays, from a tap of the mixer's (`crate::audio::loopback`), and hands
//! it out through `IAudioCaptureClient` by the device's position, its
//! event set once a packet has played (measured, `loop1966.cpp`).
//!
//! Outputs (#501): each output the sound card offers (speakers,
//! headphones, line out, HDMI, ...; `crate::audio::outputs`) is a render
//! endpoint, active while plugged in and `DEVICE_STATE_UNPLUGGED` while
//! not; the default (every role) is the one playing. With none at all
//! (no card), the one "Speakers" endpoint as before. A program's
//! `IMMNotificationClient` is told what changes as Windows tells it
//! (measured, `scripts/windows-oracle/audio501.cpp`): on a thread of its
//! own, the endpoint's state first, then the new default for console,
//! multimedia and communications. A client on an output that goes away
//! answers `AUDCLNT_E_DEVICE_INVALIDATED` for good, as on Windows.
//! Unlike Windows, there is one mix, played through the output chosen: a
//! client opened on another output that is still plugged in plays on, but
//! through the chosen one (Windows keeps it on its own device).
//! `IPolicyConfig` and `OnPropertyValueChanged` are not offered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    audio::{format::Format, mixer},
    win32::{
        com::guid,
        nt6::typeinfo::{read_ptr, write_ptr},
        unicode, ApiContext, ApiOutcome, GuestMemory,
    },
};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_INVALIDARG: u32 = 0x8007_0057;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const E_NOTFOUND: u32 = 0x8007_0490;
const AUDCLNT_E_NOT_INITIALIZED: u32 = 0x8889_0001;
const AUDCLNT_E_ALREADY_INITIALIZED: u32 = 0x8889_0002;
const AUDCLNT_E_WRONG_ENDPOINT_TYPE: u32 = 0x8889_0003;
const AUDCLNT_E_DEVICE_INVALIDATED: u32 = 0x8889_0004;
const AUDCLNT_S_BUFFER_EMPTY: u32 = 0x0889_0001;
const AUDCLNT_E_NOT_STOPPED: u32 = 0x8889_0005;
const AUDCLNT_E_BUFFER_TOO_LARGE: u32 = 0x8889_0006;
const AUDCLNT_E_OUT_OF_ORDER: u32 = 0x8889_0007;
const AUDCLNT_E_UNSUPPORTED_FORMAT: u32 = 0x8889_0008;
const AUDCLNT_E_INVALID_SIZE: u32 = 0x8889_0009;
const AUDCLNT_E_EVENTHANDLE_NOT_SET: u32 = 0x8889_0014;

const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
const AUDCLNT_STREAMFLAGS_EVENTCALLBACK: u32 = 0x0004_0000;
const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
const AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY: u32 = 0x1;
const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;

/// The device period: 10 ms, and at least 3 ms (in 100 ns units).
const DEFAULT_PERIOD: u64 = 100_000;
const MINIMUM_PERIOD: u64 = 30_000;
/// A loopback client's smallest buffer: 22 ms (Windows gave 1056 frames
/// at 48 kHz for 0 and for 1 ms asked, 9600 for 200 ms; loop1966).
const LOOPBACK_MINIMUM: u64 = 220_000;

/// The endpoints' IDs and names: the speakers, and the line in.
pub const DEVICE_ID: &str = "{0.0.0.00000000}.{6f2b1e4c-0d1a-4e5b-9a7f-0f7a0a0d0001}";
pub const DEVICE_NAME: &str = "Speakers (OTW Audio)";
pub const CAPTURE_ID: &str = "{0.0.1.00000000}.{6f2b1e4c-0d1a-4e5b-9a7f-0f7a0a0d0002}";
pub const CAPTURE_NAME: &str = "Line In (OTW Audio)";

/// An endpoint: the line in, or a render endpoint — one per output the
/// sound drivers offer (`crate::audio::outputs`, #501: the card's
/// speakers, its headphone jack...), or, where no driver offers any (no
/// card, the test runner), the one "Speakers (OTW Audio)" the mixer plays
/// to. There is one mix, and it plays through the output chosen: a
/// stream made on any render endpoint plays there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Ep {
    Capture,
    /// The output's id; None: the mixer's own speakers.
    Render(Option<String>),
    /// (An object that is not an endpoint's.)
    #[default]
    None,
}

impl Ep {
    pub fn is_capture(&self) -> bool {
        matches!(self, Ep::Capture)
    }

    /// Its ID, as programs see it: an output's is made from its stable
    /// id, so it is the same after a restart.
    pub fn id(&self) -> String {
        match self {
            Ep::Capture => CAPTURE_ID.to_owned(),
            Ep::Render(None) | Ep::None => DEVICE_ID.to_owned(),
            Ep::Render(Some(output)) => {
                // FNV-1a, 48 bits of it.
                let hash = output.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
                format!("{{0.0.0.00000000}}.{{6f2b1e4c-0d1a-4e5b-9a7f-{:012x}}}", hash & 0xFFFF_FFFF_FFFF)
            }
        }
    }

    /// The endpoint an ID names, if there is one now.
    pub fn of_id(id: &str) -> Option<Ep> {
        if id.eq_ignore_ascii_case(CAPTURE_ID) {
            return Some(Ep::Capture);
        }
        render_endpoints().into_iter().map(|(ep, _)| ep).find(|ep| ep.id().eq_ignore_ascii_case(id))
    }

    /// Its names: the full one (PKEY_Device_FriendlyName), the
    /// endpoint's own (PKEY_Device_DeviceDesc), the device's
    /// (PKEY_DeviceInterface_FriendlyName); and its form factor.
    fn names(&self) -> (String, String, String, u32) {
        let speakers = || (DEVICE_NAME.into(), "Speakers".into(), "OTW Audio".into(), 1);
        match self {
            Ep::Capture => (CAPTURE_NAME.into(), "Line In".into(), "OTW Audio".into(), 2),
            Ep::Render(None) | Ep::None => speakers(),
            Ep::Render(Some(id)) => mixer::with(|m| match m.outputs.get(id) {
                Some(o) => (o.label(), o.name.clone(), o.device.clone(), o.kind.form_factor()),
                None => speakers(),
            }),
        }
    }

    /// DEVICE_STATE_ACTIVE (1), or DEVICE_STATE_UNPLUGGED (8) for an
    /// output whose jack is empty.
    pub fn state(&self) -> u32 {
        match self {
            Ep::Render(Some(id)) if !mixer::with(|m| m.outputs.get(id).is_some_and(|o| o.present)) => DEVICE_STATE_UNPLUGGED,
            _ => DEVICE_STATE_ACTIVE,
        }
    }
}

const DEVICE_STATE_ACTIVE: u32 = 1;
const DEVICE_STATE_UNPLUGGED: u32 = 8;

/// The render endpoints, each with its state: the outputs, in the order
/// the drivers offered them, or the mixer's own speakers.
pub fn render_endpoints() -> Vec<(Ep, u32)> {
    mixer::with(|m| {
        if m.outputs.list().is_empty() {
            vec![(Ep::Render(None), DEVICE_STATE_ACTIVE)]
        } else {
            m.outputs.list().iter().map(|o| (Ep::Render(Some(o.id.clone())), if o.present { DEVICE_STATE_ACTIVE } else { DEVICE_STATE_UNPLUGGED })).collect()
        }
    })
}

/// The default render endpoint, for every role: the output playing (none
/// while every output is unplugged).
pub fn default_render() -> Option<Ep> {
    mixer::with(|m| {
        if m.outputs.list().is_empty() {
            Some(Ep::Render(None))
        } else {
            m.outputs.current_id().map(|id| Ep::Render(Some(id.to_owned())))
        }
    })
}

/// The endpoint an object (a device, its store, endpoint or volume) is of.
fn endpoint_of(ctx: &ApiContext, object: u32) -> Ep {
    match ctx.shared.borrow().ext.get::<crate::win32::audio::State>().objects.get(&object) {
        Some(Object::Device(ep) | Object::Properties(ep) | Object::Endpoint(ep) | Object::EndpointVolume(ep)) => ep.clone(),
        _ => Ep::None,
    }
}


pub const CLSID_MM_DEVICE_ENUMERATOR: &str = "BCDE0395-E52F-467C-8E3D-C4579291692E";
const IID_IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";
const IID_IAGILE_OBJECT: &str = "94EA2B94-E9CC-49E0-C0FF-EE64CA8F5B90";
const IID_ENUMERATOR: &str = "A95664D2-9614-4F35-A746-DE8DB63617E6";
const IID_DEVICE: &str = "D666063F-1587-4E43-81F1-B948E807363F";
const IID_COLLECTION: &str = "0BD7A1BE-7A1A-44DB-8397-CC5392387B5E";
const IID_PROPERTY_STORE: &str = "886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99";
const IID_AUDIO_CLIENT: &str = "1CB9AD4C-DBFA-4C32-B178-C2F568A703B2";
const IID_AUDIO_CLIENT2: &str = "726778CD-F60A-4EDA-82DE-E47610CD78AA";
const IID_AUDIO_CLIENT3: &str = "7ED4EE07-8E67-4CD4-8C1A-2B7A5987AD42";
const IID_RENDER_CLIENT: &str = "F294ACFC-3146-4483-A7BF-ADDCA7C260E2";
const IID_CAPTURE_CLIENT: &str = "C8ADBD64-E71E-48A0-A4DE-185C395CD317";
const IID_ENDPOINT: &str = "1BE09788-6894-4089-8586-9A2A6C265AC5";
const IID_SIMPLE_VOLUME: &str = "87CE5498-68D6-44E5-9215-6DA47EF883D8";
const IID_CLOCK: &str = "CD63314F-3FBA-4A1B-812C-EF96358728E7";
const IID_STREAM_VOLUME: &str = "93014887-242D-4068-8A15-CF5E93B90FE3";
const IID_SESSION_CONTROL: &str = "F4B1A599-7266-4319-A8CA-E70ACB11E8CD";
const IID_SESSION_CONTROL2: &str = "BFB7FF88-7239-4FC9-8FA2-07C950BE9C6D";
const IID_ENDPOINT_VOLUME: &str = "5CDF2C82-841E-4546-9722-0CF74078229A";
const IID_SESSION_MANAGER: &str = "BFA971F1-4D5E-40BB-935E-967039BFBEE4";
const IID_SESSION_MANAGER2: &str = "77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F";

/// The kinds of object, each with its methods (after IUnknown's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Enumerator,
    Device,
    Collection,
    Properties,
    Client,
    Render,
    SimpleVolume,
    Clock,
    StreamVolume,
    Session,
    EndpointVolume,
    SessionManager,
    Capture,
    Endpoint,
}

const KINDS: [Kind; 14] = [
    Kind::Enumerator,
    Kind::Device,
    Kind::Collection,
    Kind::Properties,
    Kind::Client,
    Kind::Render,
    Kind::SimpleVolume,
    Kind::Clock,
    Kind::StreamVolume,
    Kind::Session,
    Kind::EndpointVolume,
    Kind::SessionManager,
    Kind::Capture,
    Kind::Endpoint,
];

/// Each method and its argument count (with the object; a 64-bit value
/// by value counts twice, as 32-bit code passes it).
fn methods(kind: Kind) -> &'static [(&'static str, usize)] {
    match kind {
        Kind::Enumerator => &[
            ("EnumAudioEndpoints", 4),
            ("GetDefaultAudioEndpoint", 4),
            ("GetDevice", 3),
            ("RegisterEndpointNotificationCallback", 2),
            ("UnregisterEndpointNotificationCallback", 2),
        ],
        Kind::Device => &[("Activate", 5), ("OpenPropertyStore", 3), ("GetId", 2), ("GetState", 2)],
        Kind::Collection => &[("GetCount", 2), ("Item", 3)],
        Kind::Properties => &[("GetCount", 2), ("GetAt", 3), ("GetValue", 3), ("SetValue", 3), ("Commit", 1)],
        Kind::Client => &[
            ("Initialize", 9),
            ("GetBufferSize", 2),
            ("GetStreamLatency", 2),
            ("GetCurrentPadding", 2),
            ("IsFormatSupported", 4),
            ("GetMixFormat", 2),
            ("GetDevicePeriod", 3),
            ("Start", 1),
            ("Stop", 1),
            ("Reset", 1),
            ("SetEventHandle", 2),
            ("GetService", 3),
            // IAudioClient2
            ("IsOffloadCapable", 3),
            ("SetClientProperties", 2),
            ("GetBufferSizeLimits", 5),
            // IAudioClient3
            ("GetSharedModeEnginePeriod", 6),
            ("GetCurrentSharedModeEnginePeriod", 3),
            ("InitializeSharedAudioStream", 5),
        ],
        Kind::Render => &[("GetBuffer", 3), ("ReleaseBuffer", 3)],
        Kind::Capture => &[("GetBuffer", 6), ("ReleaseBuffer", 2), ("GetNextPacketSize", 2)],
        Kind::Endpoint => &[("GetDataFlow", 2)],
        Kind::SimpleVolume => &[("SetMasterVolume", 3), ("GetMasterVolume", 2), ("SetMute", 3), ("GetMute", 2)],
        Kind::Clock => &[("GetFrequency", 2), ("GetPosition", 3), ("GetCharacteristics", 2)],
        Kind::StreamVolume => &[
            ("GetChannelCount", 2),
            ("SetChannelVolume", 3),
            ("GetChannelVolume", 3),
            ("SetAllVolumes", 3),
            ("GetAllVolumes", 3),
        ],
        Kind::Session => &[
            ("GetState", 2),
            ("GetDisplayName", 2),
            ("SetDisplayName", 3),
            ("GetIconPath", 2),
            ("SetIconPath", 3),
            ("GetGroupingParam", 2),
            ("SetGroupingParam", 3),
            ("RegisterAudioSessionNotification", 2),
            ("UnregisterAudioSessionNotification", 2),
            // IAudioSessionControl2
            ("GetSessionIdentifier", 2),
            ("GetSessionInstanceIdentifier", 2),
            ("GetProcessId", 2),
            ("IsSystemSoundsSession", 1),
            ("SetDuckingPreference", 2),
        ],
        Kind::EndpointVolume => &[
            ("RegisterControlChangeNotify", 2),
            ("UnregisterControlChangeNotify", 2),
            ("GetChannelCount", 2),
            ("SetMasterVolumeLevel", 3),
            ("SetMasterVolumeLevelScalar", 3),
            ("GetMasterVolumeLevel", 2),
            ("GetMasterVolumeLevelScalar", 2),
            ("SetChannelVolumeLevel", 4),
            ("SetChannelVolumeLevelScalar", 4),
            ("GetChannelVolumeLevel", 3),
            ("GetChannelVolumeLevelScalar", 3),
            ("SetMute", 3),
            ("GetMute", 2),
            ("GetVolumeStepInfo", 3),
            ("VolumeStepUp", 2),
            ("VolumeStepDown", 2),
            ("QueryHardwareSupport", 2),
            ("GetVolumeRange", 4),
        ],
        Kind::SessionManager => &[
            ("GetAudioSessionControl", 4),
            ("GetSimpleAudioVolume", 4),
            // IAudioSessionManager2
            ("GetSessionEnumerator", 2),
            ("RegisterSessionNotification", 2),
            ("UnregisterSessionNotification", 2),
            ("RegisterDuckNotification", 3),
            ("UnregisterDuckNotification", 2),
        ],
    }
}

/// The interfaces an object answers QueryInterface for (besides IUnknown).
fn interfaces(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Enumerator => &[IID_ENUMERATOR],
        Kind::Device => &[IID_DEVICE],
        Kind::Collection => &[IID_COLLECTION],
        Kind::Properties => &[IID_PROPERTY_STORE],
        Kind::Client => &[IID_AUDIO_CLIENT, IID_AUDIO_CLIENT2, IID_AUDIO_CLIENT3],
        Kind::Render => &[IID_RENDER_CLIENT],
        Kind::Capture => &[IID_CAPTURE_CLIENT],
        Kind::Endpoint => &[IID_ENDPOINT],
        Kind::SimpleVolume => &[IID_SIMPLE_VOLUME],
        Kind::Clock => &[IID_CLOCK],
        Kind::StreamVolume => &[IID_STREAM_VOLUME],
        Kind::Session => &[IID_SESSION_CONTROL, IID_SESSION_CONTROL2],
        Kind::EndpointVolume => &[IID_ENDPOINT_VOLUME],
        Kind::SessionManager => &[IID_SESSION_MANAGER, IID_SESSION_MANAGER2],
    }
}

fn prefix(kind: Kind) -> String {
    format!("WASAPI_{kind:?}_")
}

/// Every method's entry-point name (the vtables' thunks, in OLE32).
pub fn entry_names() -> Vec<String> {
    KINDS
        .iter()
        .flat_map(|&kind| {
            ["QueryInterface", "AddRef", "Release"]
                .into_iter()
                .chain(methods(kind).iter().map(|(m, _)| *m))
                .map(move |m| format!("{}{m}", prefix(kind)))
        })
        .collect()
}

/// A method's kind and name, from its entry point's.
fn split(name: &str) -> Option<(Kind, &str)> {
    let rest = name.strip_prefix("WASAPI_")?;
    let (kind, method) = rest.split_once('_')?;
    let kind = *KINDS.iter().find(|k| format!("{k:?}") == kind)?;
    Some((kind, method))
}

pub fn arg_count(name: &str) -> Option<usize> {
    let (kind, method) = split(name)?;
    match method {
        "QueryInterface" => Some(3),
        "AddRef" | "Release" => Some(1),
        _ => methods(kind).iter().find(|(m, _)| *m == method).map(|(_, n)| *n),
    }
}

/// An audio client: its format and buffer once initialised, its stream in
/// the mixer.
#[derive(Clone, Debug, Default)]
pub struct Client {
    pub format: Option<Format>,
    pub flags: u32,
    pub buffer_frames: u32,
    /// The guest buffer GetBuffer hands out.
    pub buffer: u32,
    /// The mixer's stream (0 until initialised).
    pub stream: u32,
    pub event: u32,
    pub running: bool,
    /// Frames asked for by GetBuffer and not yet released.
    pub pending: Option<u32>,
    /// When its event was last set (microseconds); a loopback client's:
    /// the packets played that it was told of.
    pub signalled: u64,
    /// Each channel's volume (IAudioStreamVolume).
    pub channels: Vec<f32>,
    /// A client of the line in: its stream is the recorder's.
    pub capture: bool,
    /// A loopback client of a render endpoint (#1966): its stream is a
    /// tap of the mixer's, what plays; it hands out packets as a capture
    /// client.
    pub loopback: bool,
    /// The output of the render endpoint it was made on (None: the
    /// mixer's own speakers).
    pub output: Option<String>,
    /// Its output was unplugged: it answers AUDCLNT_E_DEVICE_INVALIDATED
    /// from then on, even once the output is back (as on Windows).
    pub invalidated: bool,
}

#[derive(Clone, Debug)]
pub enum Object {
    Enumerator,
    /// An endpoint.
    Device(Ep),
    /// Endpoints listed, in order.
    Collection(Vec<Ep>),
    Properties(Ep),
    Client(Client),
    /// The services of a client (its address); 0: the process's session.
    Render(u32),
    SimpleVolume(u32),
    Clock(u32),
    StreamVolume(u32),
    Session(u32),
    /// The master volume of an output, or the line in's level.
    EndpointVolume(Ep),
    SessionManager,
    Capture(u32),
    /// IMMEndpoint of an endpoint.
    Endpoint(Ep),
}

impl Object {
    /// The endpoints a collection lists, in order.
    fn listed(&self) -> Vec<Ep> {
        match self {
            Object::Collection(list) => list.clone(),
            _ => Vec::new(),
        }
    }
}

impl Object {
    fn kind(&self) -> Kind {
        match self {
            Object::Enumerator => Kind::Enumerator,
            Object::Device(_) => Kind::Device,
            Object::Collection(_) => Kind::Collection,
            Object::Properties(_) => Kind::Properties,
            Object::Client(_) => Kind::Client,
            Object::Render(_) => Kind::Render,
            Object::SimpleVolume(_) => Kind::SimpleVolume,
            Object::Clock(_) => Kind::Clock,
            Object::StreamVolume(_) => Kind::StreamVolume,
            Object::Session(_) => Kind::Session,
            Object::EndpointVolume(_) => Kind::EndpointVolume,
            Object::SessionManager => Kind::SessionManager,
            Object::Capture(_) => Kind::Capture,
            Object::Endpoint(_) => Kind::Endpoint,
        }
    }

    /// The client a service object keeps alive.
    fn owner(&self) -> Option<u32> {
        match self {
            Object::Render(c) | Object::SimpleVolume(c) | Object::Clock(c) | Object::StreamVolume(c) | Object::Session(c) | Object::Capture(c) => {
                Some(*c).filter(|&c| c != 0)
            }
            _ => None,
        }
    }

    /// A client that is playing (whose event is set every period).
    pub fn running(&self) -> bool {
        matches!(self, Object::Client(c) if c.running)
    }
}

/// The objects' reference counts, beside the objects (in `State`).
fn refs(memory: &mut dyn GuestMemory, object: u32) -> u32 {
    // Kept in the object's second pointer-sized slot.
    let size = memory.ptr_size();
    memory.read_u32(object + size).unwrap_or(0)
}

fn set_refs(memory: &mut dyn GuestMemory, object: u32, count: u32) {
    let size = memory.ptr_size();
    let _ = memory.write_u32(object + size, count);
}

/// A new object, with one reference.
fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Object) -> u32 {
    let size = memory.ptr_size();
    let Some(address) = ctx.shared.borrow_mut().heap.alloc(2 * size) else { return 0 };
    let kind = object.kind();
    let names: Vec<String> =
        ["QueryInterface", "AddRef", "Release"].into_iter().chain(methods(kind).iter().map(|(m, _)| *m)).map(|m| format!("{}{m}", prefix(kind))).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    crate::win32::set_vtable(ctx, memory, address, &names);
    set_refs(memory, address, 1);
    if let Some(owner) = object.owner() {
        add_ref(memory, owner);
    }
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().objects.insert(address, object);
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
    if count == 0 {
        let gone = ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().objects.remove(&object);
        match gone {
            Some(Object::Client(client)) => {
                if client.stream != 0 && client.capture {
                    crate::audio::input::with(|r| r.close(client.stream));
                } else if client.stream != 0 {
                    mixer::with(|m| m.close(client.stream));
                }
                let shared = ctx.shared.borrow_mut();
                if client.buffer != 0 {
                    shared.heap.free(client.buffer);
                }
                shared.heap.free(object);
            }
            Some(other) => {
                ctx.shared.borrow_mut().heap.free(object);
                if let Some(owner) = other.owner() {
                    release(ctx, memory, owner);
                }
            }
            None => {}
        }
    }
    count
}

/// Hand out an object as `out` (the program's whole address: a 64-bit
/// program's may be above 4 GiB, #1689), or say why not.
fn give(memory: &mut dyn GuestMemory, out: u64, object: u32) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    write_ptr(memory, out, u64::from(object));
    if object == 0 {
        E_OUTOFMEMORY
    } else {
        S_OK
    }
}

/// `CoCreateInstance` of the device enumerator.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8], out: u32) -> u32 {
    let object = new_object(ctx, memory, Object::Enumerator);
    let result = query_interface(ctx, memory, object, iid, u64::from(out));
    release(ctx, memory, object);
    result
}

fn query_interface(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, iid: &[u8], out: u64) -> u32 {
    let Some(kind) = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().objects.get(&object).map(Object::kind) else {
        return E_NOINTERFACE;
    };
    // An endpoint's IMMEndpoint: an object of its own.
    if let (Kind::Device, true) = (kind, guid(IID_ENDPOINT) == iid) {
        let ep = endpoint_of(ctx, object);
        let endpoint = new_object(ctx, memory, Object::Endpoint(ep));
        return give(memory, out, endpoint);
    }
    let known = [IID_IUNKNOWN, IID_IAGILE_OBJECT].iter().chain(interfaces(kind)).any(|text| guid(text) == iid);
    if !known {
        if out != 0 {
            write_ptr(memory, out, 0);
        }
        return E_NOINTERFACE;
    }
    add_ref(memory, object);
    give(memory, out, object)
}

/// A string the caller frees with CoTaskMemFree.
fn task_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let Some(address) = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 2) else { return 0 };
    unicode::write_wide(memory, address, &units, true);
    address
}

/// A format block the caller frees with CoTaskMemFree.
fn task_format(ctx: &ApiContext, memory: &mut dyn GuestMemory, format: &Format) -> u32 {
    let bytes = format.extensible();
    let Some(address) = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32) else { return 0 };
    let _ = memory.write_bytes(address, &bytes);
    address
}

/// The mixer's own format, which GetMixFormat reports: 48 kHz stereo
/// floats.
pub fn mix_format() -> Format {
    Format::float(mixer::RATE, 2)
}

/// A WAVEFORMATEX the program gave, at its whole address.
fn read_format(memory: &mut dyn GuestMemory, at: u64) -> Option<Format> {
    if at == 0 {
        return None;
    }
    let extra = bytes_at(memory, at + 16, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])).min(64);
    let bytes = bytes_at(memory, at, 18 + extra as usize)?;
    Format::parse(&bytes).filter(Format::supported)
}

/// `len` bytes of the program's at its whole address.
fn bytes_at(memory: &mut dyn GuestMemory, at: u64, len: usize) -> Option<Vec<u8>> {
    memory.read_bytes_at(at, len).filter(|b| b.len() == len)
}

/// A method's arguments whole (#1689), as `x64::whole_args` gives them
/// (IAudioClient::Initialize's two REFERENCE_TIMEs as two halves each,
/// there as here, #2094).
fn whole_args(ctx: &ApiContext, args: &[u32]) -> Vec<u64> {
    crate::win32::x64::whole_args(ctx, args)
}

fn client(ctx: &ApiContext, object: u32) -> Option<Client> {
    match ctx.shared.borrow().ext.get::<crate::win32::audio::State>().objects.get(&object) {
        Some(Object::Client(c)) => Some(c.clone()),
        _ => None,
    }
}

fn with_client<R>(ctx: &ApiContext, object: u32, f: impl FnOnce(&mut Client) -> R) -> Option<R> {
    match ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().objects.get_mut(&object) {
        Some(Object::Client(c)) => Some(f(c)),
        _ => None,
    }
}

/// The client a service object serves.
fn served(ctx: &ApiContext, object: u32) -> u32 {
    ctx.shared.borrow().ext.get::<crate::win32::audio::State>().objects.get(&object).and_then(Object::owner).unwrap_or(0)
}

/// A float argument: 32-bit code passes it on the stack, x64 in the XMM
/// register of its position, and ARM64 in `S0` (every WASAPI volume call
/// takes at most one float parameter).
fn float_arg(memory: &mut dyn GuestMemory, args: &[u32], index: usize) -> f32 {
    if memory.ptr_size() == 8 {
        let reg = if memory.is_arm64() { 0 } else { index };
        f32::from_bits(memory.xmm(reg) as u32)
    } else {
        f32::from_bits(args.get(index).copied().unwrap_or(0))
    }
}

/// A float out at the program's whole address.
fn put_f32(memory: &mut dyn GuestMemory, at: u64, value: f32) -> u32 {
    put_u32(memory, at, value.to_bits())
}

/// A DWORD out at the program's whole address.
fn put_u32(memory: &mut dyn GuestMemory, at: u64, value: u32) -> u32 {
    if at == 0 {
        return E_POINTER;
    }
    let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    S_OK
}

/// A 64-bit value out at the program's whole address.
fn put_u64(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    if at != 0 {
        let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    }
}

/// The volume of the streams a volume object controls: one client's, or
/// (0) every client of the process.
fn streams_of(ctx: &ApiContext, client: u32) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    shared
        .ext
        .get::<super::State>()
        .objects
        .iter()
        .filter(|(&address, _)| client == 0 || address == client)
        .filter_map(|(_, o)| match o {
            Object::Client(c) if c.stream != 0 && !c.capture => Some(c.stream),
            _ => None,
        })
        .collect()
}

/// Scalar volume as decibels and back (the endpoint's range: -65.25 to 0).
pub fn to_db(scalar: f32) -> f32 {
    if scalar <= 0.0 {
        -65.25
    } else {
        (20.0 * scalar.log10()).max(-65.25)
    }
}

pub fn from_db(db: f32) -> f32 {
    if db <= -65.25 {
        0.0
    } else {
        10f32.powf(db.min(0.0) / 20.0)
    }
}

/// A method of one of the objects (`args[0]` is the object).
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let (kind, method) = split(name)?;
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    // The program's IIDs, strings, formats, objects and out pointers
    // whole: a 64-bit program's may be above 4 GiB (#1689). `arg` stays
    // for values and OTW's own objects.
    let w = whole_args(ctx, &args[..count.min(args.len())]);
    let at = |i: usize| w.get(i).copied().unwrap_or(0);
    let this = arg(0);
    // A client whose endpoint went away, and its services (#501).
    let methods_that_fail = matches!(
        (kind, method),
        (Kind::Client, "GetBufferSize" | "GetStreamLatency" | "GetCurrentPadding" | "Start" | "Stop" | "Reset" | "GetService")
            | (Kind::Render, "GetBuffer" | "ReleaseBuffer")
            | (Kind::Capture, "GetBuffer" | "ReleaseBuffer" | "GetNextPacketSize")
    );
    if methods_that_fail {
        let owner = if kind == Kind::Client { this } else { served(ctx, this) };
        if invalidated(ctx, owner) {
            if super::tracing() {
                eprintln!("[audio] {name}: the device was invalidated");
            }
            return Some(ApiOutcome::new(AUDCLNT_E_DEVICE_INVALIDATED, count));
        }
    }
    let value = match (kind, method) {
        (_, "QueryInterface") => {
            let iid = bytes_at(memory, at(1), 16).unwrap_or_default();
            query_interface(ctx, memory, this, &iid, at(2))
        }
        (_, "AddRef") => add_ref(memory, this),
        (_, "Release") => release(ctx, memory, this),

        // ── IMMDeviceEnumerator ──
        (Kind::Enumerator, "EnumAudioEndpoints") => {
            // (flow: eRender, eCapture or eAll, state mask, &collection):
            // the render endpoints in the states asked for, then the line
            // in (active).
            let mask = arg(2);
            let mut list: Vec<Ep> = Vec::new();
            if matches!(arg(1), 0 | 2) {
                list.extend(render_endpoints().into_iter().filter(|(_, state)| mask & state != 0).map(|(ep, _)| ep));
            }
            if matches!(arg(1), 1 | 2) && mask & DEVICE_STATE_ACTIVE != 0 {
                list.push(Ep::Capture);
            }
            let object = new_object(ctx, memory, Object::Collection(list));
            give(memory, at(3), object)
        }
        (Kind::Enumerator, "GetDefaultAudioEndpoint") => {
            // (flow, role, &device): the output playing; none while every
            // output is unplugged (E_NOTFOUND, as Windows without one).
            let ep = match arg(1) {
                0 => default_render(),
                1 => Some(Ep::Capture),
                _ => None,
            };
            match ep {
                Some(ep) => {
                    let object = new_object(ctx, memory, Object::Device(ep));
                    give(memory, at(3), object)
                }
                None => {
                    if at(3) != 0 {
                        write_ptr(memory, at(3), 0);
                    }
                    if arg(1) > 1 {
                        E_INVALIDARG
                    } else {
                        E_NOTFOUND
                    }
                }
            }
        }
        (Kind::Enumerator, "GetDevice") => {
            let id = match u32::try_from(at(1)) {
                Ok(low) => String::from_utf16_lossy(&unicode::read_wstr(memory, low)),
                Err(_) => crate::win32::nt6::typeinfo::wide_at(memory, at(1)),
            };
            if super::tracing() {
                eprintln!("[audio] GetDevice {id:?}");
            }
            match Ep::of_id(&id) {
                Some(ep) => {
                    let object = new_object(ctx, memory, Object::Device(ep));
                    give(memory, at(2), object)
                }
                None => E_NOTFOUND,
            }
        }
        // (The program's IMMNotificationClient kept whole, #1689.)
        (Kind::Enumerator, "RegisterEndpointNotificationCallback") => listen(ctx, at(1)),
        (Kind::Enumerator, "UnregisterEndpointNotificationCallback") => unlisten(ctx, at(1)),
        (Kind::Enumerator, _) => S_OK,

        // ── IMMDeviceCollection ──
        (Kind::Collection, "GetCount") => {
            let listed = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().objects.get(&this).map(Object::listed).unwrap_or_default();
            put_u32(memory, at(1), listed.len() as u32)
        }
        (Kind::Collection, "Item") => {
            let listed = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().objects.get(&this).map(Object::listed).unwrap_or_default();
            match listed.get(arg(1) as usize) {
                Some(ep) => {
                    let object = new_object(ctx, memory, Object::Device(ep.clone()));
                    give(memory, at(2), object)
                }
                None => E_INVALIDARG,
            }
        }

        // ── IMMDevice ──
        (Kind::Device, "Activate") => {
            // (iid, context, parameters, &interface)
            let iid = bytes_at(memory, at(1), 16).unwrap_or_default();
            let is = |text: &str| guid(text) == iid.as_slice();
            let ep = endpoint_of(ctx, this);
            let output = match &ep {
                Ep::Render(output) => output.clone(),
                Ep::Capture | Ep::None => None,
            };
            let object = if is(IID_AUDIO_CLIENT) || is(IID_AUDIO_CLIENT2) || is(IID_AUDIO_CLIENT3) {
                Some(Object::Client(Client { capture: ep.is_capture(), output, ..Client::default() }))
            } else if is(IID_ENDPOINT_VOLUME) {
                Some(Object::EndpointVolume(ep))
            } else if is(IID_SESSION_MANAGER) || is(IID_SESSION_MANAGER2) {
                Some(Object::SessionManager)
            } else {
                None
            };
            match object {
                Some(object) => {
                    let object = new_object(ctx, memory, object);
                    give(memory, at(4), object)
                }
                None => {
                    if at(4) != 0 {
                        write_ptr(memory, at(4), 0);
                    }
                    E_NOINTERFACE
                }
            }
        }
        (Kind::Device, "OpenPropertyStore") => {
            let ep = endpoint_of(ctx, this);
            let object = new_object(ctx, memory, Object::Properties(ep));
            give(memory, at(2), object)
        }
        (Kind::Device, "GetId") => {
            let text = task_string(ctx, memory, &endpoint_of(ctx, this).id());
            give(memory, at(1), text)
        }

        // ── IMMEndpoint ──
        (Kind::Endpoint, "GetDataFlow") => put_u32(memory, at(1), u32::from(endpoint_of(ctx, this).is_capture())),
        (Kind::Device, "GetState") => put_u32(memory, at(1), endpoint_of(ctx, this).state()),

        // ── IPropertyStore ──
        (Kind::Properties, "GetCount") => put_u32(memory, at(1), 3),
        (Kind::Properties, "GetAt") => {
            let keys = [(FRIENDLY_NAME, 14), (FRIENDLY_NAME, 2), (INTERFACE_NAME, 2)];
            match keys.get(arg(1) as usize) {
                Some((fmtid, pid)) => {
                    let _ = memory.write_bytes_at(at(2), &guid(fmtid));
                    put_u32(memory, at(2) + 16, *pid)
                }
                None => E_INVALIDARG,
            }
        }
        (Kind::Properties, "GetValue") => {
            let ep = endpoint_of(ctx, this);
            get_property(ctx, memory, &ep, at(1), at(2))
        }
        (Kind::Properties, "SetValue") => 0x8003_0005, // STG_E_ACCESSDENIED
        (Kind::Properties, _) => S_OK,

        // ── IAudioClient ──
        (Kind::Client, "Initialize") => {
            // (share mode, flags, duration, period, format, session): the
            // two REFERENCE_TIMEs come in two halves each, from 32-bit code
            // (two stack slots) and from 64-bit code alike (`x64` splits
            // them), so the format is the eighth argument either way.
            let duration = u64::from(arg(3)) | u64::from(arg(4)) << 32;
            initialize(ctx, memory, this, arg(2), duration, at(7))
        }
        (Kind::Client, "InitializeSharedAudioStream") => {
            // (flags, period in frames, format, session)
            let rate = read_format(memory, at(3)).map_or(mixer::RATE, |f| f.rate);
            let period = u64::from(arg(2).max(1)) * 10_000_000 / u64::from(rate.max(1));
            initialize(ctx, memory, this, arg(1), 2 * period, at(3))
        }
        (Kind::Client, "GetBufferSize") => match client(ctx, this) {
            Some(c) if c.format.is_some() => put_u32(memory, at(1), c.buffer_frames),
            _ => AUDCLNT_E_NOT_INITIALIZED,
        },
        (Kind::Client, "GetStreamLatency") => match client(ctx, this) {
            Some(c) if c.format.is_some() => {
                put_u64(memory, at(1), DEFAULT_PERIOD);
                S_OK
            }
            _ => AUDCLNT_E_NOT_INITIALIZED,
        },
        (Kind::Client, "GetCurrentPadding") => match client(ctx, this) {
            Some(c) if c.format.is_some() => {
                super::poll(ctx, memory);
                // Render: what is still to play; capture: what is there to
                // read.
                let queued = if c.capture {
                    crate::audio::input::with(|r| r.available(c.stream)) as u32
                } else if c.loopback {
                    mixer::with(|m| m.tap(c.stream).map_or(0, |t| t.queued())) as u32
                } else {
                    mixer::with(|m| m.queued(c.stream)) as u32
                };
                put_u32(memory, at(1), queued.min(c.buffer_frames))
            }
            _ => AUDCLNT_E_NOT_INITIALIZED,
        },
        (Kind::Client, "IsFormatSupported") => {
            // (share mode, format, &closest): any PCM or float format the
            // mixer takes (it converts as Windows does for clients asking
            // AUTOCONVERTPCM).
            if at(3) != 0 {
                write_ptr(memory, at(3), 0);
            }
            match read_format(memory, at(2)) {
                Some(_) => S_OK,
                None if at(2) == 0 => E_POINTER,
                None => AUDCLNT_E_UNSUPPORTED_FORMAT,
            }
        }
        (Kind::Client, "GetMixFormat") => {
            let format = task_format(ctx, memory, &mix_format());
            give(memory, at(1), format)
        }
        (Kind::Client, "GetDevicePeriod") => {
            put_u64(memory, at(1), DEFAULT_PERIOD);
            put_u64(memory, at(2), MINIMUM_PERIOD);
            S_OK
        }
        (Kind::Client, "Start") => match client(ctx, this) {
            None => E_INVALIDARG,
            Some(c) if c.format.is_none() => AUDCLNT_E_NOT_INITIALIZED,
            Some(c) if c.running => AUDCLNT_E_NOT_STOPPED,
            Some(c) if c.flags & AUDCLNT_STREAMFLAGS_EVENTCALLBACK != 0 && c.event == 0 => AUDCLNT_E_EVENTHANDLE_NOT_SET,
            Some(c) => {
                set_running(&c, true);
                // (A loopback client's event counts packets played from
                // here.)
                let packets = if c.loopback {
                    let packet = u64::from(c.format.as_ref().map_or(1, packet_frames).min(c.buffer_frames.max(1)));
                    mixer::with(|m| m.played(c.stream)) / packet
                } else {
                    0
                };
                with_client(ctx, this, |c| {
                    c.running = true;
                    c.signalled = packets;
                });
                // Its event is set at once: the buffer wants filling (a
                // loopback client's once a packet has played).
                poll(ctx, memory);
                S_OK
            }
        },
        (Kind::Client, "Stop") => match client(ctx, this) {
            Some(c) if c.format.is_none() => AUDCLNT_E_NOT_INITIALIZED,
            Some(c) if !c.running => S_FALSE,
            Some(c) => {
                set_running(&c, false);
                with_client(ctx, this, |c| c.running = false);
                S_OK
            }
            None => E_INVALIDARG,
        },
        (Kind::Client, "Reset") => match client(ctx, this) {
            Some(c) if c.format.is_none() => AUDCLNT_E_NOT_INITIALIZED,
            Some(c) if c.running => AUDCLNT_E_NOT_STOPPED,
            Some(c) => {
                if c.capture {
                    crate::audio::input::with(|r| r.reset(c.stream));
                } else {
                    mixer::with(|m| m.reset(c.stream));
                }
                S_OK
            }
            None => E_INVALIDARG,
        },
        (Kind::Client, "SetEventHandle") => match client(ctx, this) {
            Some(c) if c.format.is_none() => AUDCLNT_E_NOT_INITIALIZED,
            Some(_) if arg(1) == 0 => E_INVALIDARG,
            Some(_) => {
                with_client(ctx, this, |c| c.event = arg(1));
                S_OK
            }
            None => E_INVALIDARG,
        },
        (Kind::Client, "GetService") => {
            let iid = bytes_at(memory, at(1), 16).unwrap_or_default();
            let is = |text: &str| guid(text) == iid.as_slice();
            if at(2) != 0 {
                write_ptr(memory, at(2), 0);
            }
            let capture = client(ctx, this).is_some_and(|c| c.capture || c.loopback);
            if client(ctx, this).is_none_or(|c| c.format.is_none()) {
                AUDCLNT_E_NOT_INITIALIZED
            } else if (is(IID_RENDER_CLIENT) && capture) || (is(IID_CAPTURE_CLIENT) && !capture) {
                AUDCLNT_E_WRONG_ENDPOINT_TYPE
            } else {
                let object = if is(IID_RENDER_CLIENT) {
                    Some(Object::Render(this))
                } else if is(IID_CAPTURE_CLIENT) {
                    Some(Object::Capture(this))
                } else if is(IID_SIMPLE_VOLUME) {
                    Some(Object::SimpleVolume(this))
                } else if is(IID_CLOCK) {
                    Some(Object::Clock(this))
                } else if is(IID_STREAM_VOLUME) {
                    Some(Object::StreamVolume(this))
                } else if is(IID_SESSION_CONTROL) || is(IID_SESSION_CONTROL2) {
                    Some(Object::Session(this))
                } else {
                    None
                };
                match object {
                    Some(object) => {
                        let object = new_object(ctx, memory, object);
                        give(memory, at(2), object)
                    }
                    None => E_NOINTERFACE,
                }
            }
        }
        (Kind::Client, "IsOffloadCapable") => put_u32(memory, at(2), 0),
        (Kind::Client, "SetClientProperties") => S_OK,
        (Kind::Client, "GetBufferSizeLimits") => {
            put_u64(memory, at(3), MINIMUM_PERIOD);
            put_u64(memory, at(4), 20_000_000);
            S_OK
        }
        (Kind::Client, "GetSharedModeEnginePeriod") => {
            // (format, &default, &fundamental, &minimum, &maximum), frames.
            let rate = read_format(memory, at(1)).map_or(mixer::RATE, |f| f.rate);
            let period = rate / 100;
            for out in [at(2), at(3), at(4), at(5)] {
                put_u32(memory, out, period);
            }
            S_OK
        }
        (Kind::Client, "GetCurrentSharedModeEnginePeriod") => {
            let format = task_format(ctx, memory, &mix_format());
            let result = give(memory, at(1), format);
            put_u32(memory, at(2), mixer::RATE / 100);
            result
        }

        // ── IAudioRenderClient ──
        (Kind::Render, "GetBuffer") => {
            // (frames, &data)
            let owner = served(ctx, this);
            match client(ctx, owner) {
                Some(c) if c.format.is_some() => {
                    super::poll(ctx, memory);
                    let queued = mixer::with(|m| m.queued(c.stream)) as u32;
                    if c.pending.is_some() {
                        AUDCLNT_E_OUT_OF_ORDER
                    } else if arg(1) == 0 {
                        // Asking for no frames succeeds, leaves the pointer
                        // alone and holds no buffer, so no ReleaseBuffer
                        // has to follow. cubeb's render loop asks for 0 when
                        // its event comes with the buffer still full, and
                        // goes on without releasing (#61).
                        S_OK
                    } else if arg(1) > c.buffer_frames.saturating_sub(queued) {
                        AUDCLNT_E_BUFFER_TOO_LARGE
                    } else {
                        with_client(ctx, owner, |c| c.pending = Some(arg(1)));
                        give(memory, at(2), c.buffer)
                    }
                }
                _ => AUDCLNT_E_NOT_INITIALIZED,
            }
        }
        (Kind::Render, "ReleaseBuffer") => {
            // (frames written, flags)
            let owner = served(ctx, this);
            match client(ctx, owner) {
                Some(c) if c.pending.is_none() && arg(1) != 0 => AUDCLNT_E_OUT_OF_ORDER,
                Some(c) if arg(1) > c.pending.unwrap_or(0) => AUDCLNT_E_INVALID_SIZE,
                Some(c) => {
                    let Some(format) = c.format else { return Some(ApiOutcome::new(AUDCLNT_E_NOT_INITIALIZED, count)) };
                    let bytes = arg(1) as usize * format.block_align();
                    let frames = if arg(2) & AUDCLNT_BUFFERFLAGS_SILENT != 0 {
                        vec![[0.0f32; 2]; arg(1) as usize]
                    } else {
                        let data = memory.read_bytes(c.buffer, bytes).unwrap_or_default();
                        crate::audio::format::decode(&data, &format)
                    };
                    mixer::with(|m| m.write(c.stream, &frames));
                    if c.event != 0 && arg(1) != 0 {
                        note_write(u64::from(arg(1)), format.rate);
                    }
                    with_client(ctx, owner, |c| c.pending = None);
                    S_OK
                }
                None => AUDCLNT_E_NOT_INITIALIZED,
            }
        }

        // ── IAudioCaptureClient ──
        (Kind::Capture, method) => capture_call(ctx, memory, method, served(ctx, this), args, &w),

        // ── ISimpleAudioVolume (a client's, or the session's) ──
        (Kind::SimpleVolume, "SetMasterVolume") => {
            let level = float_arg(memory, args, 1);
            if !(0.0..=1.0).contains(&level) {
                E_INVALIDARG
            } else {
                let streams = streams_of(ctx, served(ctx, this));
                mixer::with(|m| streams.iter().for_each(|&s| if let Some(s) = m.stream_mut(s) { s.volume = [level; 2] }));
                if served(ctx, this) == 0 {
                    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().session_volume = Some(level);
                }
                S_OK
            }
        }
        (Kind::SimpleVolume, "GetMasterVolume") => {
            let streams = streams_of(ctx, served(ctx, this));
            let fallback = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().session_volume.unwrap_or(1.0);
            let level = mixer::with(|m| streams.first().and_then(|&s| m.stream(s)).map_or(fallback, |s| s.volume[0].max(s.volume[1])));
            put_f32(memory, at(1), level)
        }
        (Kind::SimpleVolume, "SetMute") => {
            let streams = streams_of(ctx, served(ctx, this));
            mixer::with(|m| streams.iter().for_each(|&s| if let Some(s) = m.stream_mut(s) { s.muted = arg(1) != 0 }));
            S_OK
        }
        (Kind::SimpleVolume, "GetMute") => {
            let streams = streams_of(ctx, served(ctx, this));
            let muted = mixer::with(|m| streams.first().and_then(|&s| m.stream(s)).is_some_and(|s| s.muted));
            put_u32(memory, at(1), u32::from(muted))
        }

        // ── IAudioClock ──
        (Kind::Clock, "GetFrequency") => {
            let block = client(ctx, served(ctx, this)).and_then(|c| c.format).map_or(8, |f| f.block_align() as u64);
            let rate = client(ctx, served(ctx, this)).and_then(|c| c.format).map_or(mixer::RATE, |f| f.rate) as u64;
            put_u64(memory, at(1), rate * block);
            S_OK
        }
        (Kind::Clock, "GetPosition") => match client(ctx, served(ctx, this)) {
            Some(Client { format: Some(format), stream, capture, .. }) => {
                super::poll(ctx, memory);
                let played = if capture { crate::audio::input::with(|r| r.recorded(stream)) } else { mixer::with(|m| m.played(stream)) };
                put_u64(memory, at(1), played * format.block_align() as u64);
                put_u64(memory, at(2), qpc_position());
                S_OK
            }
            _ => AUDCLNT_E_NOT_INITIALIZED,
        },
        (Kind::Clock, "GetCharacteristics") => put_u32(memory, at(1), 0),

        // ── IAudioStreamVolume ──
        (Kind::StreamVolume, _) => stream_volume(ctx, memory, method, served(ctx, this), args, &w),

        // ── IAudioSessionControl(2) ──
        (Kind::Session, "GetState") => {
            let running = client(ctx, served(ctx, this)).is_some_and(|c| c.running);
            put_u32(memory, at(1), u32::from(running))
        }
        (Kind::Session, "GetDisplayName" | "GetIconPath") => {
            let text = task_string(ctx, memory, "");
            give(memory, at(1), text)
        }
        (Kind::Session, "GetGroupingParam") => {
            let _ = memory.write_bytes_at(at(1), &[0u8; 16]);
            S_OK
        }
        (Kind::Session, "GetSessionIdentifier" | "GetSessionInstanceIdentifier") => {
            let ep = client(ctx, served(ctx, this)).map_or(Ep::Render(None), |c| if c.capture { Ep::Capture } else { Ep::Render(c.output) });
            let id = format!("{}|{}", ep.id(), super::stream_name(ctx));
            let text = task_string(ctx, memory, &id);
            give(memory, at(1), text)
        }
        (Kind::Session, "GetProcessId") => put_u32(memory, at(1), super::pid(ctx)),
        (Kind::Session, "IsSystemSoundsSession") => S_FALSE,
        (Kind::Session, _) => S_OK,

        // ── IAudioEndpointVolume: the master volume ──
        (Kind::EndpointVolume, method) => {
            let ep = endpoint_of(ctx, this);
            endpoint_volume(memory, &ep, method, args, &w)
        }

        // ── IAudioSessionManager(2) ──
        (Kind::SessionManager, "GetAudioSessionControl") => {
            let object = new_object(ctx, memory, Object::Session(0));
            give(memory, at(3), object)
        }
        (Kind::SessionManager, "GetSimpleAudioVolume") => {
            let object = new_object(ctx, memory, Object::SimpleVolume(0));
            give(memory, at(3), object)
        }
        (Kind::SessionManager, "GetSessionEnumerator") => E_NOTIMPL,
        (Kind::SessionManager, _) => S_OK,

        _ => E_NOTIMPL,
    };
    if super::tracing() {
        eprintln!("[audio] {name}{:x?} = {value:#x}", &args[..count.min(args.len())]);
    }
    Some(ApiOutcome::new(value, count))
}

/// PKEY_Device_FriendlyName's (14) and PKEY_Device_DeviceDesc's (2) set.
const FRIENDLY_NAME: &str = "a45c254e-df1c-4efd-8020-67d146a850e0";
/// PKEY_DeviceInterface_FriendlyName's (2).
const INTERFACE_NAME: &str = "026e516e-b814-414b-83cd-856d6fef4822";
/// PKEY_AudioEndpoint_FormFactor (0), PKEY_AudioEndpoint_GUID (4).
const ENDPOINT: &str = "1da5d803-d492-4edd-8c23-e0c0ffee7f0e";
/// PKEY_AudioEngine_DeviceFormat (0).
const ENGINE_FORMAT: &str = "f19f064d-082c-4e27-bc73-6882a1bb8e4c";

/// IPropertyStore::GetValue(key, &PROPVARIANT) of the speakers' or the
/// line in's store; the key and the PROPVARIANT at the program's whole
/// addresses (#1689).
fn get_property(ctx: &ApiContext, memory: &mut dyn GuestMemory, ep: &Ep, key: u64, out: u64) -> u32 {
    if out == 0 || key == 0 {
        return E_POINTER;
    }
    let fmtid = bytes_at(memory, key, 16).unwrap_or_default();
    let pid = bytes_at(memory, key + 16, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let is = |text: &str, id: u32| guid(text) == fmtid.as_slice() && pid == id;
    let _ = memory.write_bytes_at(out, &[0u8; 24]);
    let (full, own, device, form) = ep.names();
    let id = ep.id();
    let text = if is(FRIENDLY_NAME, 14) {
        Some(full.as_str())
    } else if is(FRIENDLY_NAME, 2) {
        Some(own.as_str())
    } else if is(INTERFACE_NAME, 2) {
        Some(device.as_str())
    } else if is(ENDPOINT, 4) {
        Some(id.split('.').nth(4).unwrap_or(""))
    } else {
        None
    };
    if let Some(text) = text {
        let string = task_string(ctx, memory, text);
        let _ = memory.write_bytes_at(out, &31u16.to_le_bytes()); // VT_LPWSTR
        write_ptr(memory, out + 8, u64::from(string));
    } else if is(ENDPOINT, 0) {
        // VT_UI4: the form factor (Speakers 1, LineLevel 2, Headphones 3,
        // DigitalAudioDisplayDevice 9).
        let _ = memory.write_bytes_at(out, &19u16.to_le_bytes());
        put_u32(memory, out + 8, form);
    } else if is(ENGINE_FORMAT, 0) {
        // VT_BLOB: the size, then the pointer.
        let bytes = mix_format().extensible();
        let Some(blob) = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32) else { return E_OUTOFMEMORY };
        let _ = memory.write_bytes(blob, &bytes);
        let _ = memory.write_bytes_at(out, &65u16.to_le_bytes());
        put_u32(memory, out + 8, bytes.len() as u32);
        let data_at = out + 8 + u64::from(memory.ptr_size());
        write_ptr(memory, data_at, u64::from(blob));
    }
    S_OK
}

/// IAudioClient::Initialize for `object`: (flags, buffer duration in 100
/// ns units, format at the program's whole address).
fn initialize(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, flags: u32, duration: u64, format: u64) -> u32 {
    let Some(existing) = client(ctx, object) else { return E_INVALIDARG };
    if existing.format.is_some() {
        return AUDCLNT_E_ALREADY_INITIALIZED;
    }
    if format == 0 {
        return E_POINTER;
    }
    let Some(format) = read_format(memory, format) else { return AUDCLNT_E_UNSUPPORTED_FORMAT };
    let loopback = flags & AUDCLNT_STREAMFLAGS_LOOPBACK != 0;
    if loopback {
        // Windows (loop1966): loopback on the capture endpoint is the
        // wrong endpoint type; another rate than the mix's needs
        // AUTOCONVERTPCM (16-bit PCM at 48 kHz was taken, at 44.1 kHz
        // not).
        if existing.capture {
            return AUDCLNT_E_WRONG_ENDPOINT_TYPE;
        }
        if format.rate != mixer::RATE && flags & AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM == 0 {
            return AUDCLNT_E_UNSUPPORTED_FORMAT;
        }
    }
    // At least two device periods; a loopback client's 22 ms.
    let least = if loopback { LOOPBACK_MINIMUM } else { 2 * DEFAULT_PERIOD };
    let duration = duration.max(least).min(20_000_000);
    let frames = (duration * u64::from(format.rate)).div_ceil(10_000_000) as u32;
    let bytes = frames * format.block_align() as u32;
    let buffer = ctx
        .shared
        .borrow_mut()
        .heap
        .alloc(bytes)
        .or_else(|| memory.map_region(crate::kernel::memory::POOL_BASE, bytes))
        .unwrap_or(0);
    if buffer == 0 {
        return E_OUTOFMEMORY;
    }
    let (owner, name) = (super::pid(ctx), super::stream_name(ctx));
    let session = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().session_volume;
    let stream = if existing.capture {
        crate::audio::input::with(|r| r.open(owner, format.rate, &name))
    } else if loopback {
        mixer::with(|m| m.open_tap(owner, format.rate, frames as usize))
    } else {
        mixer::with(|m| {
            let id = m.open(owner, format.rate, &name);
            if let (Some(level), Some(s)) = (session, m.stream_mut(id)) {
                s.volume = [level; 2];
            }
            id
        })
    };
    with_client(ctx, object, |c| {
        c.format = Some(format);
        c.flags = flags;
        c.buffer_frames = frames;
        c.buffer = buffer;
        c.stream = stream;
        c.loopback = loopback;
        c.channels = vec![1.0; format.channels as usize];
    });
    S_OK
}

/// Whether a client's endpoint went away: the output it was made on was
/// unplugged (once so, so for good; its stream stops). Windows' answer
/// to a client on an endpoint that is gone, measured (`audio501.cpp`):
/// GetCurrentPadding and GetBuffer AUDCLNT_E_DEVICE_INVALIDATED, also
/// after the endpoint came back. A client on an output that is still
/// there plays on (where OTW's one mix goes).
fn invalidated(ctx: &ApiContext, object: u32) -> bool {
    let Some(c) = client(ctx, object) else { return false };
    if c.invalidated {
        return true;
    }
    let Some(output) = &c.output else { return false };
    if mixer::with(|m| m.outputs.get(output).is_none_or(|o| o.present)) {
        return false;
    }
    if c.stream != 0 {
        set_running(&c, false);
    }
    with_client(ctx, object, |c| {
        c.invalidated = true;
        c.running = false;
    });
    true
}

/// IAudioStreamVolume's methods for a client: its channels' volumes (the
/// mixer's left takes the first channel's, its right the second's).
/// `args` the call's arguments as they are, `w` the same whole.
fn stream_volume(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, owner: u32, args: &[u32], w: &[u64]) -> u32 {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let at = |i: usize| w.get(i).copied().unwrap_or(0);
    let Some(c) = client(ctx, owner) else { return AUDCLNT_E_NOT_INITIALIZED };
    let count = c.channels.len() as u32;
    let apply = |channels: &[f32]| {
        let left = channels.first().copied().unwrap_or(1.0);
        let right = channels.get(1).copied().unwrap_or(left);
        if c.capture {
            return;
        }
        mixer::with(|m| {
            if let Some(s) = m.stream_mut(c.stream) {
                s.volume = [left, right];
            }
        });
    };
    match method {
        "GetChannelCount" => put_u32(memory, at(1), count),
        "SetChannelVolume" => {
            let level = float_arg(memory, args, 2);
            if arg(1) >= count || !(0.0..=1.0).contains(&level) {
                return E_INVALIDARG;
            }
            let channels = with_client(ctx, owner, |c| {
                c.channels[arg(1) as usize] = level;
                c.channels.clone()
            })
            .unwrap_or_default();
            apply(&channels);
            S_OK
        }
        "GetChannelVolume" => match c.channels.get(arg(1) as usize) {
            Some(&level) => put_f32(memory, at(2), level),
            None => E_INVALIDARG,
        },
        "SetAllVolumes" => {
            if arg(1) != count {
                return E_INVALIDARG;
            }
            let level = |memory: &mut dyn GuestMemory, i: u32| bytes_at(memory, at(2) + 4 * u64::from(i), 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            let levels: Vec<f32> = (0..count).map(|i| f32::from_bits(level(memory, i)).clamp(0.0, 1.0)).collect();
            with_client(ctx, owner, |c| c.channels = levels.clone());
            apply(&levels);
            S_OK
        }
        "GetAllVolumes" => {
            if arg(1) != count {
                return E_INVALIDARG;
            }
            for (i, level) in c.channels.iter().enumerate() {
                put_f32(memory, at(2) + 4 * i as u64, *level);
            }
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

/// Start or stop a client's stream: in the mixer, or the recorder.
fn set_running(c: &Client, running: bool) {
    if c.capture {
        crate::audio::input::with(|r| r.set_running(c.stream, running));
    } else {
        mixer::with(|m| m.set_running(c.stream, running));
    }
}

/// The level and mute of an output (the master volume, for the one
/// playing) or the line in.
fn endpoint_level(ep: &Ep) -> (f32, bool) {
    match ep {
        Ep::Capture => crate::audio::input::with(|r| (r.volume, r.muted)),
        Ep::Render(Some(id)) => mixer::with(|m| if m.outputs.current_id() == Some(id.as_str()) { (m.volume, m.muted) } else { m.outputs.level(id) }),
        Ep::Render(None) | Ep::None => mixer::with(|m| (m.volume, m.muted)),
    }
}

fn set_endpoint_level(ep: &Ep, volume: f32, muted: bool) {
    match ep {
        Ep::Capture => crate::audio::input::with(|r| r.set_level(volume, muted)),
        Ep::Render(Some(id)) => mixer::with(|m| {
            if m.outputs.current_id() == Some(id.as_str()) {
                m.set_master(volume, muted);
            } else {
                m.outputs.set_level(id, volume, muted);
            }
        }),
        Ep::Render(None) | Ep::None => mixer::with(|m| m.set_master(volume, muted)),
    }
}

/// IAudioEndpointVolume's methods: the system's master volume, or the
/// line in's level. `args` the call's arguments as they are, `w` the
/// same whole.
fn endpoint_volume(memory: &mut dyn GuestMemory, ep: &Ep, method: &str, args: &[u32], w: &[u64]) -> u32 {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let at = |i: usize| w.get(i).copied().unwrap_or(0);
    let (volume, muted) = endpoint_level(ep);
    let set = |volume: f32| set_endpoint_level(ep, volume, muted);
    match method {
        "RegisterControlChangeNotify" | "UnregisterControlChangeNotify" => S_OK,
        "GetChannelCount" => put_u32(memory, at(1), 2),
        "SetMasterVolumeLevel" => {
            set(from_db(float_arg(memory, args, 1)));
            S_OK
        }
        "SetMasterVolumeLevelScalar" => {
            let level = float_arg(memory, args, 1);
            if !(0.0..=1.0).contains(&level) {
                return E_INVALIDARG;
            }
            set(level);
            S_OK
        }
        "GetMasterVolumeLevel" => put_f32(memory, at(1), to_db(volume)),
        "GetMasterVolumeLevelScalar" => put_f32(memory, at(1), volume),
        "SetChannelVolumeLevel" | "SetChannelVolumeLevelScalar" => {
            if arg(1) >= 2 {
                return E_INVALIDARG;
            }
            let level = float_arg(memory, args, 2);
            set(if method.ends_with("Scalar") { level.clamp(0.0, 1.0) } else { from_db(level) });
            S_OK
        }
        "GetChannelVolumeLevel" => {
            if arg(1) >= 2 {
                return E_INVALIDARG;
            }
            put_f32(memory, at(2), to_db(volume))
        }
        "GetChannelVolumeLevelScalar" => {
            if arg(1) >= 2 {
                return E_INVALIDARG;
            }
            put_f32(memory, at(2), volume)
        }
        "SetMute" => {
            set_endpoint_level(ep, volume, arg(1) != 0);
            S_OK
        }
        "GetMute" => put_u32(memory, at(1), u32::from(muted)),
        "GetVolumeStepInfo" => {
            put_u32(memory, at(1), (volume * 100.0 + 0.5) as u32);
            put_u32(memory, at(2), 101);
            S_OK
        }
        "VolumeStepUp" => {
            set((volume + 0.01).min(1.0));
            S_OK
        }
        "VolumeStepDown" => {
            set((volume - 0.01).max(0.0));
            S_OK
        }
        "QueryHardwareSupport" => put_u32(memory, at(1), 0),
        "GetVolumeRange" => {
            put_f32(memory, at(1), -65.25);
            put_f32(memory, at(2), 0.0);
            put_f32(memory, at(3), 0.75)
        }
        _ => E_NOTIMPL,
    }
}

/// A capture client's frames a packet: a device period's.
fn packet_frames(format: &Format) -> u32 {
    (format.rate / 100).max(1)
}

/// IAudioCaptureClient's methods for the client `owner`: packets of a
/// device period each, from the recorder. `args` the call's arguments as
/// they are, `w` the same whole.
fn capture_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, owner: u32, args: &[u32], w: &[u64]) -> u32 {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let at = |i: usize| w.get(i).copied().unwrap_or(0);
    let Some(c) = client(ctx, owner) else { return AUDCLNT_E_NOT_INITIALIZED };
    let Some(format) = c.format else { return AUDCLNT_E_NOT_INITIALIZED };
    super::poll(ctx, memory);
    let packet = packet_frames(&format).min(c.buffer_frames.max(1));
    if c.loopback {
        return loopback_call(ctx, memory, method, owner, &c, &format, packet, args, w);
    }
    let available = crate::audio::input::with(|r| r.available(c.stream)) as u32;
    match method {
        "GetNextPacketSize" => put_u32(memory, at(1), if available >= packet { packet } else { 0 }),
        "GetBuffer" => {
            // (&data, &frames, &flags, &device position, &QPC position)
            if at(1) == 0 || at(2) == 0 || at(3) == 0 {
                return E_POINTER;
            }
            if c.pending.is_some() {
                return AUDCLNT_E_OUT_OF_ORDER;
            }
            if available < packet {
                write_ptr(memory, at(1), 0);
                put_u32(memory, at(2), 0);
                put_u32(memory, at(3), 0);
                return AUDCLNT_S_BUFFER_EMPTY;
            }
            let (frames, recorded) = crate::audio::input::with(|r| (r.peek(c.stream, packet as usize), r.recorded(c.stream)));
            let bytes = crate::audio::format::encode(&frames, &format);
            let _ = memory.write_bytes(c.buffer, &bytes);
            write_ptr(memory, at(1), u64::from(c.buffer));
            put_u32(memory, at(2), packet);
            put_u32(memory, at(3), 0);
            // The packet's first frame, counted from the stream's start.
            put_u64(memory, at(4), recorded - u64::from(available));
            put_u64(memory, at(5), qpc_position());
            with_client(ctx, owner, |c| c.pending = Some(packet));
            S_OK
        }
        "ReleaseBuffer" => match c.pending {
            None => AUDCLNT_E_OUT_OF_ORDER,
            Some(given) if arg(1) != 0 && arg(1) != given => AUDCLNT_E_INVALID_SIZE,
            Some(_) => {
                crate::audio::input::with(|r| r.read(c.stream, arg(1) as usize));
                with_client(ctx, owner, |c| c.pending = None);
                S_OK
            }
        },
        _ => E_NOTIMPL,
    }
}

/// IAudioCaptureClient's methods for a loopback client (#1966): packets
/// of what played, from its tap, as Windows hands them out (loop1966):
/// a device period each (or what is left before a gap), the first after
/// the first start and the first after a gap with DATA_DISCONTINUITY, never SILENT
/// (silence is zeros); before any, AUDCLNT_S_BUFFER_EMPTY with the data
/// NULL, no frames and the flags left as they were.
#[allow(clippy::too_many_arguments)]
fn loopback_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, owner: u32, c: &Client, format: &Format, packet: u32, args: &[u32], w: &[u64]) -> u32 {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let at = |i: usize| w.get(i).copied().unwrap_or(0);
    let next = mixer::with(|m| m.tap(c.stream).and_then(|t| t.next_packet(packet as usize)));
    match method {
        "GetNextPacketSize" => put_u32(memory, at(1), next.map_or(0, |p| p.frames as u32)),
        "GetBuffer" => {
            // (&data, &frames, &flags, &device position, &QPC position)
            if at(1) == 0 || at(2) == 0 || at(3) == 0 {
                return E_POINTER;
            }
            if c.pending.is_some() {
                return AUDCLNT_E_OUT_OF_ORDER;
            }
            let Some(next) = next else {
                write_ptr(memory, at(1), 0);
                put_u32(memory, at(2), 0);
                return AUDCLNT_S_BUFFER_EMPTY;
            };
            let frames = mixer::with(|m| m.tap(c.stream).map(|t| t.peek(next.frames)).unwrap_or_default());
            let bytes = crate::audio::format::encode(&frames, format);
            let _ = memory.write_bytes(c.buffer, &bytes);
            write_ptr(memory, at(1), u64::from(c.buffer));
            put_u32(memory, at(2), next.frames as u32);
            put_u32(memory, at(3), if next.discontinuity { AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY } else { 0 });
            if at(4) != 0 {
                put_u64(memory, at(4), next.position);
            }
            if at(5) != 0 {
                put_u64(memory, at(5), qpc_position());
            }
            with_client(ctx, owner, |c| c.pending = Some(next.frames as u32));
            S_OK
        }
        // (Releasing none with none held is S_OK; loop1966 round 2.)
        "ReleaseBuffer" => match c.pending {
            None if arg(1) == 0 => S_OK,
            None => AUDCLNT_E_OUT_OF_ORDER,
            Some(given) if arg(1) != 0 && arg(1) != given => AUDCLNT_E_INVALID_SIZE,
            Some(_) => {
                mixer::with(|m| {
                    if let Some(tap) = m.tap_mut(c.stream) {
                        tap.release(arg(1) as usize);
                    }
                });
                with_client(ctx, owner, |c| c.pending = None);
                S_OK
            }
        },
        _ => E_NOTIMPL,
    }
}

/// A QPC position (IAudioClock::GetPosition, IAudioCaptureClient::GetBuffer):
/// the performance counter now, in 100 ns units, on the clock
/// QueryPerformanceCounter reads (`clock::uptime_us`, from the machine's
/// start). Programs subtract it from their own reading of the counter:
/// VLC's WASAPI output takes the delay of what it wrote as written -
/// played - (QPC now - this). The mixer's clock (`audio::now_us`) counts
/// from the first sound instead, seconds later in the headless runner, and
/// VLC's delay came out seconds below zero: every buffer was "too late"
/// and dropped, the video with it, and its drain at the end slept
/// Sleep(delay + 1 ms) with the negative delay as a DWORD, 49 days (#181).
fn qpc_position() -> u64 {
    crate::win32::clock::uptime_us() * 10
}

/// Whether a client's event is due again: never set (0) since it
/// started, or a device period (in microseconds) ago.
fn due(signalled: u64, now: u64) -> bool {
    signalled == 0 || now.saturating_sub(signalled) >= DEFAULT_PERIOD / 10
}

/// The moment an event found due at `now` counts as set at: the last
/// device period's begin, on the periods counted from its first setting,
/// not `now`. The look that finds it due comes a little after the period
/// ended, and counting the next period from the look made every period
/// that much longer: SDL's WASAPI output (Shotcut) writes one period per
/// event, so its sound, and the picture that follows it, ran that much
/// slow, with a gap in every period (#2929). Periods nobody looked in
/// are lost, as an event set twice wakes once.
fn set_at(signalled: u64, now: u64) -> u64 {
    let period = DEFAULT_PERIOD / 10;
    if signalled == 0 {
        return now.max(1);
    }
    signalled + now.saturating_sub(signalled) / period * period
}

/// For the profiler (#2929): events set for event-driven clients, the
/// sum and the most of how late after the period's end the look that set
/// one came (microseconds), and the periods lost (nobody looked); then
/// what the event-driven clients wrote: the writes and the sound's
/// length (microseconds). A program that writes a period per event
/// (SDL's) plays in real time only if that is as long as the time gone.
pub static EVENTS: [core::sync::atomic::AtomicU64; 6] = [const { core::sync::atomic::AtomicU64::new(0) }; 6];

/// How long `frames` at `rate` a second play (microseconds).
fn length_us(frames: u64, rate: u32) -> u64 {
    frames * 1_000_000 / u64::from(rate.max(1))
}

/// An event-driven client wrote `frames` at `rate` (ReleaseBuffer).
fn note_write(frames: u64, rate: u32) {
    use core::sync::atomic::Ordering::Relaxed;
    EVENTS[4].fetch_add(1, Relaxed);
    EVENTS[5].fetch_add(length_us(frames, rate), Relaxed);
}

/// How late the look at `now` that sets an event last set at `signalled`
/// comes: microseconds after the end of the period it is set for, and
/// the periods lost before that one. (None: its first setting.)
fn lateness(signalled: u64, now: u64) -> Option<(u64, u64)> {
    let period = DEFAULT_PERIOD / 10;
    let late = now.checked_sub(signalled + period).filter(|_| signalled != 0)?;
    Some((late % period, late / period))
}

fn note_event(signalled: u64, now: u64) {
    use core::sync::atomic::Ordering::Relaxed;
    EVENTS[0].fetch_add(1, Relaxed);
    if let Some((late, lost)) = lateness(signalled, now) {
        EVENTS[1].fetch_add(late, Relaxed);
        EVENTS[2].fetch_max(late, Relaxed);
        EVENTS[3].fetch_add(lost, Relaxed);
    }
}

#[cfg(test)]
#[path = "wasapi_event_tests.rs"]
mod event_tests;

// ── IMMNotificationClient: telling programs what changed (#501) ──

/// The notification clients a process registered, and how far into the
/// outputs' events (`crate::audio::outputs`) they have been told.
#[derive(Debug, Default)]
pub struct Listeners {
    /// The program's IMMNotificationClients, whole: a 64-bit program's
    /// may be above 4 GiB (#1689).
    pub clients: Vec<u64>,
    /// The next event of the mixer's outputs to tell.
    pub heard: u64,
    /// `outputs::changes()` when last looked.
    pub seen: u64,
    /// Endpoint IDs handed to the callbacks, by ID: made once, kept for
    /// the process (a callback may keep the pointer while it runs).
    pub strings: Vec<(String, u32)>,
}

impl Listeners {
    /// Whether there may be something to tell.
    pub fn due(&self) -> bool {
        !self.clients.is_empty() && crate::audio::outputs::changes() != self.seen
    }
}

/// The callback thread (`winmm`'s `OTW_WaveCallbacks`) that calls the
/// notification clients: a token of its own.
pub const NOTIFY_TOKEN: u32 = 0xFFFF_F501;

/// IMMNotificationClient's methods, in its vtable after IUnknown's.
const ON_DEVICE_STATE_CHANGED: u32 = 3;
const ON_DEVICE_ADDED: u32 = 4;
const ON_DEFAULT_DEVICE_CHANGED: u32 = 6;

/// The roles told of a new default render endpoint, in the order
/// Windows tells them: eConsole, eMultimedia, eCommunications. (OTW has
/// one default for all three.)
pub const ROLES: [u32; 3] = [0, 1, 2];

/// What the program is told of an event, by method: (method, arguments
/// after `this`), the endpoint IDs given as `id`'s pointers.
pub fn calls_for(event: &crate::audio::outputs::Event, mut id: impl FnMut(&str) -> u64) -> Vec<(u32, Vec<u64>)> {
    use crate::audio::outputs::Event;
    let endpoint = |output: &str| Ep::Render(Some(output.to_owned())).id();
    match event {
        Event::Added(output) => vec![(ON_DEVICE_ADDED, vec![id(&endpoint(output))])],
        Event::State(output, present) => {
            let state = if *present { DEVICE_STATE_ACTIVE } else { DEVICE_STATE_UNPLUGGED };
            vec![(ON_DEVICE_STATE_CHANGED, vec![id(&endpoint(output)), u64::from(state)])]
        }
        Event::Default(output) => {
            let pointer = output.as_deref().map_or(0, |o| id(&endpoint(o)));
            // (flow: eRender, role, the endpoint's ID or NULL)
            ROLES.iter().map(|&role| (ON_DEFAULT_DEVICE_CHANGED, vec![0, u64::from(role), pointer])).collect()
        }
    }
}

/// `RegisterEndpointNotificationCallback(client)`: told of what changes
/// from now on.
fn listen(ctx: &ApiContext, client: u64) -> u32 {
    if client == 0 {
        return E_POINTER;
    }
    let heard = mixer::with(|m| m.outputs.next_event());
    let mut shared = ctx.shared.borrow_mut();
    let listeners = &mut shared.ext.get_mut::<crate::win32::audio::State>().listeners;
    if listeners.clients.is_empty() {
        listeners.heard = heard;
        listeners.seen = crate::audio::outputs::changes();
    }
    if !listeners.clients.contains(&client) {
        listeners.clients.push(client);
    }
    S_OK
}

fn unlisten(ctx: &ApiContext, client: u64) -> u32 {
    if client == 0 {
        return E_POINTER;
    }
    let mut shared = ctx.shared.borrow_mut();
    let listeners = &mut shared.ext.get_mut::<crate::win32::audio::State>().listeners;
    match listeners.clients.iter().position(|&c| c == client) {
        Some(at) => {
            listeners.clients.remove(at);
            S_OK
        }
        None => E_NOTFOUND,
    }
}

/// Tell the notification clients what changed since they were last told:
/// each call queued on a callback thread of their own, which starts when
/// there is something to tell and ends when it is told (as Windows calls
/// them on a thread of its own, not the program's).
pub fn tell_listeners(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let (clients, heard) = {
        let mut shared = ctx.shared.borrow_mut();
        let listeners = &mut shared.ext.get_mut::<crate::win32::audio::State>().listeners;
        if !listeners.due() {
            return;
        }
        listeners.seen = crate::audio::outputs::changes();
        (listeners.clients.clone(), listeners.heard)
    };
    let (events, next) = mixer::with(|m| m.outputs.events_since(heard));
    let mut calls: Vec<(u64, Vec<u64>)> = Vec::new();
    for event in &events {
        let made = calls_for(event, |text| u64::from(id_string(ctx, memory, text)));
        for &client in &clients {
            // (Its vtable and methods read whole: the client, its vtable
            // and its code may be above 4 GiB, #1689.)
            let vtable = read_ptr(memory, client);
            let width = u64::from(memory.ptr_size());
            for (method, args) in &made {
                let function = if vtable == 0 { 0 } else { read_ptr(memory, vtable + u64::from(*method) * width) };
                if vtable == 0 || function == 0 {
                    continue;
                }
                let mut args = args.clone();
                args.insert(0, client);
                calls.push((function, args));
            }
        }
    }
    let start_thread = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<crate::win32::audio::State>();
        state.listeners.heard = next;
        if calls.is_empty() {
            return;
        }
        match state.callbacks.get_mut(&NOTIFY_TOKEN) {
            Some(thread) => {
                thread.queue.extend(calls.drain(..));
                false
            }
            None => true,
        }
    };
    if !start_thread {
        return;
    }
    let start = ctx.builtin_proc("OTW_WaveCallbacks");
    let queue: std::collections::VecDeque<(u64, Vec<u64>)> = calls.iter().cloned().collect();
    // In before the thread runs: it ends once it has called them all.
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().callbacks.insert(NOTIFY_TOKEN, super::winmm::Callbacks { function: 0, queue, open: false });
    if start == 0 || crate::win32::callback_stacks::thread(ctx, memory, start, NOTIFY_TOKEN).is_none() {
        // No thread to be had: called as the program's next notices.
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<crate::win32::audio::State>();
        state.callbacks.remove(&NOTIFY_TOKEN);
        for (function, args) in calls {
            let mut five = [0u64; 5];
            for (slot, arg) in five.iter_mut().zip(args) {
                *slot = arg;
            }
            state.notices.push(super::Notice::Function { function, args: five });
        }
    }
}

/// An endpoint ID in the process's memory, made once.
fn id_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let known = ctx.shared.borrow().ext.get::<crate::win32::audio::State>().listeners.strings.iter().find(|(t, _)| t == text).map(|(_, at)| *at);
    if let Some(at) = known {
        return at;
    }
    let at = task_string(ctx, memory, text);
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().listeners.strings.push((text.to_owned(), at));
    at
}

/// Set the events of running event-driven clients, once a device period.
pub fn poll(ctx: &ApiContext, _memory: &mut dyn GuestMemory) {
    let now = crate::audio::now_us();
    let mut shared = ctx.shared.borrow_mut();
    let super::State { objects, notices, .. } = shared.ext.get_mut::<crate::win32::audio::State>();
    for object in objects.values_mut() {
        let Object::Client(c) = object else { continue };
        if !c.running || c.event == 0 {
            continue;
        }
        if c.loopback {
            // By the device's position: once a packet more has played
            // (its `signalled` counts the packets told of).
            let packet = u64::from(c.format.as_ref().map_or(1, packet_frames).min(c.buffer_frames.max(1)));
            let played = mixer::with(|m| m.tap(c.stream).map_or(0, |t| t.position())) / packet;
            if played > c.signalled {
                c.signalled = played;
                notices.push(super::Notice::Event(c.event));
            }
            continue;
        }
        if due(c.signalled, now) {
            note_event(c.signalled, now);
            if super::tracing() {
                let (late, lost) = lateness(c.signalled, now).unwrap_or_default();
                eprintln!("[audio] event {:#x} set t={now} late={late} lost={lost}", c.event);
            }
            c.signalled = set_at(c.signalled, now);
            notices.push(super::Notice::Event(c.event));
        }
    }
}

// ── AVRT: the audio threads' scheduling class ──

pub fn avrt_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "AvSetMmThreadCharacteristicsA" | "AvSetMmThreadCharacteristicsW" | "AvSetMmThreadPriority" => 2,
        "AvRevertMmThreadCharacteristics" => 1,
        "AvSetMmMaxThreadCharacteristicsA" | "AvSetMmMaxThreadCharacteristicsW" => 3,
        _ => return None,
    })
}

/// The class is noted, and nothing changes: every thread is scheduled
/// alike.
pub fn avrt_call(_ctx: &ApiContext, name: &str, args: &[u64], count: usize) -> Option<ApiOutcome> {
    let value = match name {
        "AvSetMmThreadCharacteristicsA" | "AvSetMmThreadCharacteristicsW" | "AvSetMmMaxThreadCharacteristicsA"
        | "AvSetMmMaxThreadCharacteristicsW" => {
            let _ = args;
            0xA7A0_0001
        }
        _ => 1,
    };
    Some(ApiOutcome::wide(value, count))
}

#[cfg(test)]
#[path = "wasapi_high_tests.rs"]
mod high_tests;

#[cfg(test)]
#[path = "wasapi_loopback_tests.rs"]
mod loopback_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    fn mixer_lock() -> std::sync::MutexGuard<'static, ()> {
        let guard = crate::win32::audio::TEST_MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // (As a test before may have left them: full and not muted.)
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
        /// Where the next GUID goes.
        scratch: u32,
    }

    impl Test {
        fn new(ptr_size: u32) -> Self {
            let ctx = ApiContext::default();
            // The tests take the notices themselves.
            ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().delivering = true;
            Self { ctx, memory: Sparse::new(ptr_size), scratch: 0x8000 }
        }

        fn iid(&mut self, text: &str) -> u32 {
            let at = self.scratch;
            self.scratch += 16;
            let _ = self.memory.write_bytes(at, &guid(text));
            at
        }

        /// Call a method of `object`'s kind.
        fn call(&mut self, kind: Kind, method: &str, args: &[u32]) -> u32 {
            let name = format!("{}{method}", prefix(kind));
            dispatch(&self.ctx, &mut self.memory, &name, args).unwrap_or_else(|| panic!("{name}")).value
        }

        /// IAudioClient::Initialize(shared, flags, duration, 0, format,
        /// no session) as the subsystem gets it from either bitness: each
        /// REFERENCE_TIME in two halves.
        fn initialize(&mut self, client: u32, flags: u32, duration: u32, format: u32) -> u32 {
            self.call(Kind::Client, "Initialize", &[client, 0, flags, duration, 0, 0, 0, format, 0])
        }

        fn out(&mut self) -> u32 {
            self.memory.read_ptr(0x7000).unwrap() as u32
        }

        /// The default render endpoint's audio client.
        fn client(&mut self) -> u32 {
            let iid = self.iid(IID_ENUMERATOR);
            let iid = self.memory.read_bytes(iid, 16).unwrap();
            assert_eq!(create(&self.ctx, &mut self.memory, &iid, 0x7000), S_OK);
            let enumerator = self.out();
            assert_eq!(self.call(Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, 0, 0, 0x7000]), S_OK);
            let device = self.out();
            let iid = self.iid(IID_AUDIO_CLIENT);
            assert_eq!(self.call(Kind::Device, "Activate", &[device, iid, 1, 0, 0x7000]), S_OK);
            let client = self.out();
            self.call(Kind::Device, "Release", &[device]);
            self.call(Kind::Enumerator, "Release", &[enumerator]);
            client
        }

        /// The mix format, at 0x6000.
        fn mix_format(&mut self, client: u32) -> u32 {
            assert_eq!(self.call(Kind::Client, "GetMixFormat", &[client, 0x7000]), S_OK);
            self.out()
        }
    }

    /// Firefox's cubeb server (64-bit) initialises its client with the
    /// arguments in registers and on the stack, one each: the call comes
    /// here through `x64`, which hands over each REFERENCE_TIME in two
    /// halves, so the format is where 32-bit code has it. Reading it from
    /// the sixth argument for 64-bit callers saw the period's high half (0)
    /// and answered E_POINTER (#61).
    #[test]
    fn a_64_bit_program_initializes_its_client_through_the_x64_calls() {
        let _mixer = mixer_lock();
        let mut t = Test::new(8);
        t.ctx.shared.borrow_mut().x64 = true;
        let client = t.client();
        let format = t.mix_format(client);
        let args = crate::kernel::syscall::Args::new(vec![client as u64, 0, AUDCLNT_STREAMFLAGS_EVENTCALLBACK as u64, 1_000_000, 0, format as u64, 0], true);
        let name = crate::kernel::pe::ImportName::ByName("WASAPI_Client_Initialize".into());
        let outcome = crate::win32::x64::call(&t.ctx, &mut t.memory, "OLE32.dll", &name, &args, 0).expect("Initialize");
        assert_eq!(outcome.value, S_OK);
        assert_eq!(t.call(Kind::Client, "GetBufferSize", &[client, 0x7100]), S_OK);
        assert_eq!(t.memory.read_u32(0x7100), Some(4800));
        t.call(Kind::Client, "Release", &[client]);
    }

    #[test]
    fn the_enumerator_finds_one_render_endpoint() {
        let _mixer = mixer_lock();
        for ptr_size in [4, 8] {
            let mut t = Test::new(ptr_size);
            let iid = guid(IID_ENUMERATOR);
            assert_eq!(create(&t.ctx, &mut t.memory, &iid, 0x7000), S_OK);
            let enumerator = t.out();
            // Render endpoints: one; capture: one; all: both.
            assert_eq!(t.call(Kind::Enumerator, "EnumAudioEndpoints", &[enumerator, 0, 1, 0x7000]), S_OK);
            let collection = t.out();
            t.call(Kind::Collection, "GetCount", &[collection, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(1));
            assert_eq!(t.call(Kind::Collection, "Item", &[collection, 0, 0x7000]), S_OK);
            let device = t.out();
            assert_eq!(t.call(Kind::Collection, "Item", &[collection, 1, 0x7000]), E_INVALIDARG);
            assert_eq!(t.call(Kind::Enumerator, "EnumAudioEndpoints", &[enumerator, 1, 1, 0x7000]), S_OK);
            let captures = t.out();
            t.call(Kind::Collection, "GetCount", &[captures, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(1));
            assert_eq!(t.call(Kind::Enumerator, "EnumAudioEndpoints", &[enumerator, 2, 1, 0x7000]), S_OK);
            let all = t.out();
            t.call(Kind::Collection, "GetCount", &[all, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(2));
            // The second of all is the line in.
            t.call(Kind::Collection, "Item", &[all, 1, 0x7000]);
            let line_in = t.out();
            t.call(Kind::Device, "GetId", &[line_in, 0x7000]);
            let id = t.out();
            assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut t.memory, id)), CAPTURE_ID);
            // Disabled or unplugged endpoints only: none.
            t.call(Kind::Enumerator, "EnumAudioEndpoints", &[enumerator, 2, 2, 0x7000]);
            let none = t.out();
            t.call(Kind::Collection, "GetCount", &[none, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(0));
            // The default capture endpoint is the line in; its IMMEndpoint
            // says so, and its name.
            assert_eq!(t.call(Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, 1, 0, 0x7000]), S_OK);
            let capture = t.out();
            let iid = t.iid(IID_ENDPOINT);
            assert_eq!(t.call(Kind::Device, "QueryInterface", &[capture, iid, 0x7000]), S_OK);
            let endpoint = t.out();
            t.call(Kind::Endpoint, "GetDataFlow", &[endpoint, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(1), "eCapture");
            assert_eq!(t.call(Kind::Device, "OpenPropertyStore", &[capture, 0, 0x7000]), S_OK);
            let store = t.out();
            let key = t.iid(FRIENDLY_NAME);
            let _ = t.memory.write_u32(key + 16, 14);
            t.call(Kind::Properties, "GetValue", &[store, key, 0x7200]);
            let name = t.memory.read_ptr(0x7208).unwrap() as u32;
            assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut t.memory, name)), CAPTURE_NAME);
            assert_eq!(t.call(Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, 2, 0, 0x7000]), E_INVALIDARG);
            let id_text = t.iid("00000000-0000-0000-0000-000000000000");
            let _ = t.memory.write_bytes(id_text, &[b'x', 0, 0, 0]);
            assert_eq!(t.call(Kind::Enumerator, "GetDevice", &[enumerator, id_text, 0x7000]), E_NOTFOUND);
            // The device's ID finds it again; its name is in its properties.
            assert_eq!(t.call(Kind::Device, "GetId", &[device, 0x7000]), S_OK);
            let id = t.out();
            assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut t.memory, id)), DEVICE_ID);
            assert_eq!(t.call(Kind::Enumerator, "GetDevice", &[enumerator, id, 0x7000]), S_OK);
            assert_eq!(t.call(Kind::Device, "OpenPropertyStore", &[device, 0, 0x7000]), S_OK);
            let store = t.out();
            let key = t.iid(FRIENDLY_NAME);
            let _ = t.memory.write_u32(key + 16, 14);
            assert_eq!(t.call(Kind::Properties, "GetValue", &[store, key, 0x7200]), S_OK);
            assert_eq!(t.memory.read_bytes(0x7200, 2), Some(vec![31, 0]));
            let name = t.memory.read_ptr(0x7208).unwrap() as u32;
            assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut t.memory, name)), DEVICE_NAME);
            // QueryInterface: what it is, and nothing else.
            let iid = t.iid(IID_DEVICE);
            assert_eq!(t.call(Kind::Device, "QueryInterface", &[device, iid, 0x7000]), S_OK);
            assert_eq!(t.out(), device);
            let iid = t.iid(IID_AUDIO_CLIENT);
            assert_eq!(t.call(Kind::Device, "QueryInterface", &[device, iid, 0x7000]), E_NOINTERFACE);
            assert_eq!(t.call(Kind::Device, "Release", &[device]), 1);
            assert_eq!(t.call(Kind::Device, "Release", &[device]), 0);
            assert!(!t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().objects.contains_key(&device));
        }
    }

    /// GetBuffer for no frames holds no buffer: cubeb's render loop asks
    /// for 0 when the event comes with the buffer full and does not
    /// release it. Answering the next GetBuffer with OUT_OF_ORDER ended
    /// Firefox's stream after a while of playing (#61).
    #[test]
    fn asking_for_no_frames_holds_no_buffer() {
        let _mixer = mixer_lock();
        for ptr_size in [4, 8] {
            let mut t = Test::new(ptr_size);
            let client = t.client();
            let format = t.mix_format(client);
            assert_eq!(t.initialize(client, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 1_000_000, format), S_OK);
            assert_eq!(t.call(Kind::Client, "SetEventHandle", &[client, 0x5150]), S_OK);
            let iid = t.iid(IID_RENDER_CLIENT);
            assert_eq!(t.call(Kind::Client, "GetService", &[client, iid, 0x7000]), S_OK);
            let render = t.out();
            // Fill the whole buffer: nothing is left to ask for.
            assert_eq!(t.call(Kind::Render, "GetBuffer", &[render, 4800, 0x7000]), S_OK);
            assert_eq!(t.call(Kind::Render, "ReleaseBuffer", &[render, 4800, 0]), S_OK);
            let _ = t.memory.write_u32(0x7000, 0xdead_beef);
            assert_eq!(t.call(Kind::Render, "GetBuffer", &[render, 0, 0x7000]), S_OK);
            assert_eq!(t.memory.read_u32(0x7000), Some(0xdead_beef), "the pointer is left alone");
            // No ReleaseBuffer: the next period's GetBuffer still works.
            assert_eq!(t.call(Kind::Client, "Start", &[client]), S_OK);
            let mut out = vec![[0.0f32; 2]; 480];
            mixer::with(|m| m.render(&mut out));
            assert_eq!(t.call(Kind::Render, "GetBuffer", &[render, 0, 0x7000]), S_OK);
            assert_eq!(t.call(Kind::Render, "GetBuffer", &[render, 480, 0x7000]), S_OK);
            assert_eq!(t.call(Kind::Render, "ReleaseBuffer", &[render, 480, 0]), S_OK);
            // Releasing 0 with nothing held is fine too.
            assert_eq!(t.call(Kind::Render, "ReleaseBuffer", &[render, 0, 0]), S_OK);
            assert_eq!(t.call(Kind::Client, "Stop", &[client]), S_OK);
        }
    }

    #[test]
    fn a_client_plays_what_it_releases_and_its_padding_follows_the_mixer() {
        let _mixer = mixer_lock();
        for ptr_size in [4, 8] {
            let mut t = Test::new(ptr_size);
            let client = t.client();
            let format = t.mix_format(client);
            assert_eq!(Format::parse(&t.memory.read_bytes(format, 40).unwrap()), Some(mix_format()));
            assert_eq!(t.call(Kind::Client, "GetBufferSize", &[client, 0x7100]), AUDCLNT_E_NOT_INITIALIZED);
            // Shared mode, event driven, 100 ms (two halves: 1_000_000).
            let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
            assert_eq!(t.initialize(client, flags, 1_000_000, format), S_OK);
            assert_eq!(t.initialize(client, flags, 1_000_000, format), AUDCLNT_E_ALREADY_INITIALIZED);
            t.call(Kind::Client, "GetBufferSize", &[client, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(4800));
            assert_eq!(t.call(Kind::Client, "Start", &[client]), AUDCLNT_E_EVENTHANDLE_NOT_SET);
            assert_eq!(t.call(Kind::Client, "SetEventHandle", &[client, 0x5150]), S_OK);
            let iid = t.iid(IID_RENDER_CLIENT);
            assert_eq!(t.call(Kind::Client, "GetService", &[client, iid, 0x7000]), S_OK);
            let render = t.out();
            // Fill 1000 frames of 0.25 and -0.25.
            assert_eq!(t.call(Kind::Render, "GetBuffer", &[render, 4801, 0x7000]), AUDCLNT_E_BUFFER_TOO_LARGE);
            assert_eq!(t.call(Kind::Render, "GetBuffer", &[render, 1000, 0x7000]), S_OK);
            assert_eq!(t.call(Kind::Render, "GetBuffer", &[render, 1000, 0x7000]), AUDCLNT_E_OUT_OF_ORDER);
            let data = t.out();
            let frames: Vec<u8> = (0..1000).flat_map(|_| [0.25f32.to_le_bytes(), (-0.25f32).to_le_bytes()]).flatten().collect();
            let _ = t.memory.write_bytes(data, &frames);
            assert_eq!(t.call(Kind::Render, "ReleaseBuffer", &[render, 1001, 0]), AUDCLNT_E_INVALID_SIZE);
            assert_eq!(t.call(Kind::Render, "ReleaseBuffer", &[render, 1000, 0]), S_OK);
            t.call(Kind::Client, "GetCurrentPadding", &[client, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(1000));
            // Stopped, nothing plays.
            let mut out = vec![[0.0f32; 2]; 100];
            mixer::with(|m| m.render(&mut out));
            assert_eq!(out[0], [0.0, 0.0]);
            assert_eq!(t.call(Kind::Client, "Start", &[client]), S_OK);
            assert_eq!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices, vec![super::super::Notice::Event(0x5150)], "the event, at once");
            mixer::with(|m| m.render(&mut out));
            assert_eq!(out[99], [0.25, -0.25]);
            t.call(Kind::Client, "GetCurrentPadding", &[client, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(900));
            // The clock: bytes of 8-byte frames, 48000 frames a second.
            let iid = t.iid(IID_CLOCK);
            t.call(Kind::Client, "GetService", &[client, iid, 0x7000]);
            let clock = t.out();
            t.call(Kind::Clock, "GetFrequency", &[clock, 0x7100]);
            assert_eq!(t.memory.read_u64(0x7100), Some(384_000));
            t.call(Kind::Clock, "GetPosition", &[clock, 0x7100, 0]);
            assert_eq!(t.memory.read_u64(0x7100), Some(800));
            // Reset only once stopped.
            assert_eq!(t.call(Kind::Client, "Reset", &[client]), AUDCLNT_E_NOT_STOPPED);
            assert_eq!(t.call(Kind::Client, "Stop", &[client]), S_OK);
            assert_eq!(t.call(Kind::Client, "Stop", &[client]), S_FALSE);
            assert_eq!(t.call(Kind::Client, "Reset", &[client]), S_OK);
            t.call(Kind::Client, "GetCurrentPadding", &[client, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(0));
            // The services keep the client: its stream goes with the last.
            let stream = client_stream(&t, client);
            assert_eq!(t.call(Kind::Client, "Release", &[client]), 2);
            t.call(Kind::Render, "Release", &[render]);
            assert!(mixer::with(|m| m.stream(stream).is_some()));
            t.call(Kind::Clock, "Release", &[clock]);
            assert!(mixer::with(|m| m.stream(stream).is_none()));
            assert!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().objects.is_empty());
        }
    }

    /// #181: the QPC position IAudioClock::GetPosition gives is the
    /// performance counter now, as QueryPerformanceCounter reads it (100 ns
    /// units): VLC subtracts it from its own reading. It was the mixer's
    /// clock, which counts from the first sound: VLC's delay came out
    /// seconds below zero, it dropped every buffer, and its drain at the
    /// clip's end slept for 49 days.
    #[test]
    fn the_clock_s_qpc_position_is_the_performance_counter_now() {
        let _mixer = mixer_lock();
        // The counter's origin set, and some time on it, before any sound.
        let _ = crate::win32::clock::uptime_us();
        std::thread::sleep(std::time::Duration::from_millis(20));
        for ptr_size in [4, 8] {
            let mut t = Test::new(ptr_size);
            let client = t.client();
            let format = t.mix_format(client);
            assert_eq!(t.initialize(client, 0, 1_000_000, format), S_OK);
            let iid = t.iid(IID_CLOCK);
            assert_eq!(t.call(Kind::Client, "GetService", &[client, iid, 0x7000]), S_OK);
            let clock = t.out();
            let before = crate::win32::clock::uptime_us() * 10;
            assert_eq!(t.call(Kind::Clock, "GetPosition", &[clock, 0x7100, 0x7200]), S_OK);
            let after = crate::win32::clock::uptime_us() * 10;
            let qpc = t.memory.read_u64(0x7200).unwrap();
            assert!((before..=after).contains(&qpc), "QPC position {qpc}, the counter {before}..{after} (100 ns)");
            t.call(Kind::Clock, "Release", &[clock]);
            t.call(Kind::Client, "Release", &[client]);
        }
    }

    fn client_stream(t: &Test, client: u32) -> u32 {
        match t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().objects.get(&client) {
            Some(Object::Client(c)) => c.stream,
            _ => 0,
        }
    }

    #[test]
    fn a_64_bit_programs_initialize_comes_through_the_x64_layer_whole() {
        // VLC 3.0.24 (64-bit) calls Initialize(client, shared, 0, 2 s, 0,
        // format, session): one register or stack slot each. The x64 layer
        // splits the two REFERENCE_TIMEs into halves, as for a 32-bit
        // caller, so Initialize must read the format from that same slot
        // for both: reading it elsewhere answered E_POINTER to every
        // 64-bit program (#158, #61).
        let _mixer = mixer_lock();
        let mut t = Test::new(8);
        let client = t.client();
        let format = Format::pcm(48_000, 2, 16).extensible();
        let _ = t.memory.write_bytes(0x6000, &format);
        let name = crate::win32::ImportName::ByName(format!("{}Initialize", prefix(Kind::Client)));
        let count = crate::win32::x64::arg_count(&t.ctx, "OLE32.dll", &name).expect("an x64 argument count");
        assert!(count >= 7, "this, mode, flags, duration, period, format, session: {count}");
        let mut args = vec![u64::from(client), 0, 0, 20_000_000, 0, 0x6000, 0x7700];
        args.resize(count, 0xDEAD_BEEF);
        let args = crate::kernel::syscall::Args::new(args, true);
        let outcome = crate::win32::x64::call(&t.ctx, &mut t.memory, "OLE32.dll", &name, &args, 0).expect("Initialize is handled");
        assert_eq!(outcome.value, S_OK);
        assert_eq!(t.initialize(client, 0, 0, 0x6000), AUDCLNT_E_ALREADY_INITIALIZED);
    }

    #[test]
    fn a_client_in_its_own_format_is_converted() {
        let _mixer = mixer_lock();
        let mut t = Test::new(8);
        let client = t.client();
        // 16-bit stereo at 48 kHz.
        let format = Format::pcm(48_000, 2, 16).extensible();
        let _ = t.memory.write_bytes(0x6000, &format);
        assert_eq!(t.call(Kind::Client, "IsFormatSupported", &[client, 0, 0x6000, 0x7000]), S_OK);
        assert_eq!(t.initialize(client, 0, 0, 0x6000), S_OK);
        let iid = t.iid(IID_RENDER_CLIENT);
        t.call(Kind::Client, "GetService", &[client, iid, 0x7000]);
        let render = t.out();
        t.call(Kind::Render, "GetBuffer", &[render, 2, 0x7000]);
        let data = t.out();
        let _ = t.memory.write_bytes(data, &[0, 0x40, 0, 0xC0, 0, 0x20, 0, 0xE0]);
        t.call(Kind::Render, "ReleaseBuffer", &[render, 2, 0]);
        // Silence asked for: zeros, whatever is in the buffer.
        t.call(Kind::Render, "GetBuffer", &[render, 1, 0x7000]);
        t.call(Kind::Render, "ReleaseBuffer", &[render, 1, AUDCLNT_BUFFERFLAGS_SILENT]);
        t.call(Kind::Client, "Start", &[client]);
        let mut out = vec![[1.0f32; 2]; 3];
        mixer::with(|m| m.render(&mut out));
        assert_eq!(out, vec![[0.5, -0.5], [0.25, -0.25], [0.0, 0.0]]);
        t.call(Kind::Client, "Stop", &[client]);
        t.call(Kind::Render, "Release", &[render]);
        t.call(Kind::Client, "Release", &[client]);
    }

    #[test]
    fn the_volumes_go_to_the_mixer() {
        let _mixer = mixer_lock();
        let mut t = Test::new(4);
        let client = t.client();
        let format = t.mix_format(client);
        t.initialize(client, 0, 0, format);
        let stream = client_stream(&t, client);
        let iid = t.iid(IID_SIMPLE_VOLUME);
        t.call(Kind::Client, "GetService", &[client, iid, 0x7000]);
        let volume = t.out();
        // 32-bit code passes the float on the stack.
        assert_eq!(t.call(Kind::SimpleVolume, "SetMasterVolume", &[volume, 0.5f32.to_bits(), 0]), S_OK);
        assert_eq!(mixer::with(|m| m.stream(stream).unwrap().volume), [0.5; 2]);
        t.call(Kind::SimpleVolume, "GetMasterVolume", &[volume, 0x7100]);
        assert_eq!(t.memory.read_u32(0x7100), Some(0.5f32.to_bits()));
        assert_eq!(t.call(Kind::SimpleVolume, "SetMasterVolume", &[volume, 1.5f32.to_bits(), 0]), E_INVALIDARG);
        t.call(Kind::SimpleVolume, "SetMute", &[volume, 1, 0]);
        assert!(mixer::with(|m| m.stream(stream).unwrap().muted));
        // Per channel.
        let iid = t.iid(IID_STREAM_VOLUME);
        t.call(Kind::Client, "GetService", &[client, iid, 0x7000]);
        let channels = t.out();
        t.call(Kind::StreamVolume, "GetChannelCount", &[channels, 0x7100]);
        assert_eq!(t.memory.read_u32(0x7100), Some(2));
        t.call(Kind::StreamVolume, "SetChannelVolume", &[channels, 1, 0.25f32.to_bits()]);
        assert_eq!(mixer::with(|m| m.stream(stream).unwrap().volume), [1.0, 0.25]);
        // The endpoint's volume is the master volume.
        let enumerator_iid = guid(IID_ENUMERATOR);
        create(&t.ctx, &mut t.memory, &enumerator_iid, 0x7000);
        let enumerator = t.out();
        t.call(Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, 0, 0, 0x7000]);
        let device = t.out();
        let iid = t.iid(IID_ENDPOINT_VOLUME);
        t.call(Kind::Device, "Activate", &[device, iid, 1, 0, 0x7000]);
        let endpoint = t.out();
        let before = mixer::with(|m| (m.volume, m.muted));
        t.call(Kind::EndpointVolume, "SetMasterVolumeLevelScalar", &[endpoint, 0.75f32.to_bits(), 0]);
        assert_eq!(mixer::with(|m| m.volume), 0.75);
        t.call(Kind::EndpointVolume, "GetMasterVolumeLevel", &[endpoint, 0x7100]);
        let db = f32::from_bits(t.memory.read_u32(0x7100).unwrap());
        assert!((db - 20.0 * 0.75f32.log10()).abs() < 1e-4, "{db}");
        mixer::with(|m| m.set_master(before.0, before.1));
    }

    /// The default line in's audio client.
    fn capture_client(t: &mut Test) -> u32 {
        let iid = guid(IID_ENUMERATOR);
        create(&t.ctx, &mut t.memory, &iid, 0x7000);
        let enumerator = t.out();
        assert_eq!(t.call(Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, 1, 0, 0x7000]), S_OK);
        let device = t.out();
        let iid = t.iid(IID_AUDIO_CLIENT);
        assert_eq!(t.call(Kind::Device, "Activate", &[device, iid, 1, 0, 0x7000]), S_OK);
        let client = t.out();
        t.call(Kind::Device, "Release", &[device]);
        t.call(Kind::Enumerator, "Release", &[enumerator]);
        client
    }

    #[test]
    fn a_capture_client_reads_what_the_line_in_recorded_a_period_at_a_time() {
        let _mixer = mixer_lock();
        crate::audio::input::with(|r| r.attach_hardware("test"));
        for ptr_size in [4, 8] {
            let mut t = Test::new(ptr_size);
            let client = capture_client(&mut t);
            // 16-bit stereo at 48 kHz, event driven.
            let format = Format::pcm(48_000, 2, 16).extensible();
            let _ = t.memory.write_bytes(0x6000, &format);
            assert_eq!(t.initialize(client, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 1_000_000, 0x6000), S_OK);
            t.call(Kind::Client, "SetEventHandle", &[client, 0x77]);
            // A render client it is not.
            let iid = t.iid(IID_RENDER_CLIENT);
            assert_eq!(t.call(Kind::Client, "GetService", &[client, iid, 0x7000]), AUDCLNT_E_WRONG_ENDPOINT_TYPE);
            let iid = t.iid(IID_CAPTURE_CLIENT);
            assert_eq!(t.call(Kind::Client, "GetService", &[client, iid, 0x7000]), S_OK);
            let capture = t.out();
            let stream = client_stream(&t, client);
            // Before it starts, nothing is recorded.
            crate::audio::input::with(|r| r.push(&[[0.5; 2]; 960]));
            t.call(Kind::Capture, "GetNextPacketSize", &[capture, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(0));
            assert_eq!(t.call(Kind::Client, "Start", &[client]), S_OK);
            assert_eq!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices, vec![super::super::Notice::Event(0x77)]);
            // 1.5 periods: one packet (480 frames), the rest waits.
            let frames: Vec<[f32; 2]> = (0..720).map(|i| [i as f32 / 1024.0, -0.25]).collect();
            crate::audio::input::with(|r| r.push(&frames));
            t.call(Kind::Client, "GetCurrentPadding", &[client, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(720));
            t.call(Kind::Capture, "GetNextPacketSize", &[capture, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(480));
            assert_eq!(t.call(Kind::Capture, "GetBuffer", &[capture, 0x7200, 0x7210, 0x7214, 0x7218, 0x7220]), S_OK);
            assert_eq!(t.memory.read_u32(0x7210), Some(480));
            assert_eq!(t.memory.read_u64(0x7218), Some(0), "the stream's first frame");
            let data = t.memory.read_ptr(0x7200).unwrap() as u32;
            let bytes = t.memory.read_bytes(data, 8).unwrap();
            assert_eq!(bytes, crate::audio::format::encode(&frames[..2], &Format::pcm(48_000, 2, 16)));
            assert_eq!(t.call(Kind::Capture, "GetBuffer", &[capture, 0x7200, 0x7210, 0x7214, 0x7218, 0x7220]), AUDCLNT_E_OUT_OF_ORDER);
            assert_eq!(t.call(Kind::Capture, "ReleaseBuffer", &[capture, 100]), AUDCLNT_E_INVALID_SIZE);
            assert_eq!(t.call(Kind::Capture, "ReleaseBuffer", &[capture, 480]), S_OK);
            assert_eq!(t.call(Kind::Capture, "ReleaseBuffer", &[capture, 480]), AUDCLNT_E_OUT_OF_ORDER);
            // 240 frames left: not a whole packet.
            assert_eq!(t.call(Kind::Capture, "GetBuffer", &[capture, 0x7200, 0x7210, 0x7214, 0x7218, 0x7220]), AUDCLNT_S_BUFFER_EMPTY);
            assert_eq!(t.memory.read_u32(0x7210), Some(0));
            crate::audio::input::with(|r| r.push(&frames[..240]));
            assert_eq!(t.call(Kind::Capture, "GetBuffer", &[capture, 0x7200, 0x7210, 0x7214, 0x7218, 0x7220]), S_OK);
            assert_eq!(t.memory.read_u64(0x7218), Some(480), "the second packet's first frame");
            t.call(Kind::Capture, "ReleaseBuffer", &[capture, 480]);
            // The clock counts what was recorded.
            let iid = t.iid(IID_CLOCK);
            t.call(Kind::Client, "GetService", &[client, iid, 0x7000]);
            let clock = t.out();
            t.call(Kind::Clock, "GetPosition", &[clock, 0x7100, 0]);
            assert_eq!(t.memory.read_u64(0x7100), Some(960 * 4));
            assert_eq!(t.call(Kind::Client, "Stop", &[client]), S_OK);
            assert_eq!(t.call(Kind::Client, "Reset", &[client]), S_OK);
            assert_eq!(crate::audio::input::with(|r| r.recorded(stream)), 0);
            // The mixer's streams are not the recorder's: the volume of a
            // capture client leaves the mixer alone.
            assert!(streams_of(&t.ctx, client).is_empty());
            t.call(Kind::Clock, "Release", &[clock]);
            t.call(Kind::Capture, "Release", &[capture]);
            assert!(crate::audio::input::with(|r| r.stream(stream).is_some()));
            t.call(Kind::Client, "Release", &[client]);
            assert!(crate::audio::input::with(|r| r.stream(stream).is_none()), "the stream goes with the client");
        }
    }

    #[test]
    fn the_line_ins_level_is_its_endpoint_volume() {
        let _mixer = mixer_lock();
        let mut t = Test::new(8);
        let iid = guid(IID_ENUMERATOR);
        create(&t.ctx, &mut t.memory, &iid, 0x7000);
        let enumerator = t.out();
        t.call(Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, 1, 0, 0x7000]);
        let device = t.out();
        let iid = t.iid(IID_ENDPOINT_VOLUME);
        t.call(Kind::Device, "Activate", &[device, iid, 1, 0, 0x7000]);
        let endpoint = t.out();
        let master = mixer::with(|m| m.volume);
        // x64: the float in XMM1 (Sparse keeps none: 0.0).
        t.call(Kind::EndpointVolume, "SetMute", &[endpoint, 1, 0]);
        assert!(crate::audio::input::with(|r| r.muted));
        assert!(!mixer::with(|m| m.muted), "the speakers stay as they were");
        t.call(Kind::EndpointVolume, "SetMute", &[endpoint, 0, 0]);
        assert!(!crate::audio::input::with(|r| r.muted));
        assert_eq!(mixer::with(|m| m.volume), master);
    }

    #[test]
    fn decibels_and_scalars() {
        assert_eq!(to_db(1.0), 0.0);
        assert_eq!(to_db(0.0), -65.25);
        assert!((from_db(to_db(0.3)) - 0.3).abs() < 1e-5);
        assert_eq!(from_db(-100.0), 0.0);
    }

    #[test]
    fn events_are_set_once_a_period_while_running() {
        let _mixer = mixer_lock();
        let mut t = Test::new(8);
        let client = t.client();
        let format = t.mix_format(client);
        t.initialize(client, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0, format);
        t.call(Kind::Client, "SetEventHandle", &[client, 0x99]);
        t.call(Kind::Client, "Start", &[client]);
        poll(&t.ctx, &mut t.memory);
        // (Not again within the period, unless the clock is so slow that
        // a period passed.)
        let notices = t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices.len();
        assert!(notices >= 1);
        with_client(&t.ctx, client, |c| c.signalled = 0);
        poll(&t.ctx, &mut t.memory);
        assert_eq!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices.len(), notices + 1);
        t.call(Kind::Client, "Stop", &[client]);
        with_client(&t.ctx, client, |c| c.signalled = 0);
        poll(&t.ctx, &mut t.memory);
        assert_eq!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices.len(), notices + 1, "stopped: no more");
        // A period is 10 ms.
        assert!(!due(5_000, 14_999) && due(5_000, 15_000));
        t.call(Kind::Client, "Release", &[client]);
    }

    #[test]
    fn every_method_has_an_entry_point_and_a_count() {
        for name in entry_names() {
            assert!(arg_count(&name).is_some(), "{name}");
        }
        assert_eq!(arg_count("WASAPI_Client_Initialize"), Some(9));
        assert_eq!(arg_count("WASAPI_Render_Release"), Some(1));
        assert_eq!(arg_count("WASAPI_Nothing_Release"), None);
    }

    #[test]
    fn arm64_float_arg_reads_s0_regardless_of_integer_position() {
        struct Arm64Mem(u64);
        impl GuestMemory for Arm64Mem {
            fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> { None }
            fn write_bytes(&mut self, _va: u32, _data: &[u8]) -> Option<()> { None }
            fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> { None }
            fn ptr_size(&self) -> u32 { 8 }
            fn is_arm64(&self) -> bool { true }
            fn xmm(&mut self, index: usize) -> u64 { if index == 0 { self.0 } else { 0 } }
        }
        let mut mem = Arm64Mem(0.625f32.to_bits() as u64);
        assert_eq!(float_arg(&mut mem, &[0, 1, 0], 2), 0.625);
    }

    // ── Outputs as endpoints (#501) ──

    /// A card's three outputs: speakers, the headphone jack (empty) and a
    /// line out.
    fn three_outputs() {
        use crate::audio::outputs::{Kind as Out, Output};
        mixer::with(|m| {
            m.outputs = crate::audio::outputs::Outputs::new();
            m.add_output(Output::new("hda:0:14", "Speakers", "HD Audio", Out::Speakers, true));
            m.add_output(Output::new("hda:0:21", "Headphones", "HD Audio", Out::Headphones, false));
            m.add_output(Output::new("hda:0:1b", "Line out", "HD Audio", Out::LineOut, true));
        });
    }

    fn no_outputs() {
        mixer::with(|m| m.outputs = crate::audio::outputs::Outputs::new());
    }

    fn enumerator(t: &mut Test) -> u32 {
        let iid = guid(IID_ENUMERATOR);
        assert_eq!(create(&t.ctx, &mut t.memory, &iid, 0x7000), S_OK);
        t.out()
    }

    fn text_at(t: &mut Test, at: u32) -> String {
        String::from_utf16_lossy(&unicode::read_wstr(&mut t.memory, at))
    }

    #[test]
    fn each_output_is_a_render_endpoint_and_the_default_is_the_one_playing() {
        let _mixer = mixer_lock();
        three_outputs();
        let speakers = Ep::Render(Some("hda:0:14".into()));
        let headphones = Ep::Render(Some("hda:0:21".into()));
        assert_ne!(speakers.id(), headphones.id());
        assert!(speakers.id().starts_with("{0.0.0.00000000}.{6f2b1e4c-0d1a-4e5b-9a7f-"), "{}", speakers.id());
        assert_eq!(speakers.id(), Ep::Render(Some("hda:0:14".into())).id(), "the same after a restart");
        for ptr_size in [4, 8] {
            let mut t = Test::new(ptr_size);
            let enumerator = enumerator(&mut t);
            // Active: the two plugged in; active or unplugged: all three.
            for (mask, count) in [(DEVICE_STATE_ACTIVE, 2), (DEVICE_STATE_ACTIVE | DEVICE_STATE_UNPLUGGED, 3), (DEVICE_STATE_UNPLUGGED, 1)] {
                assert_eq!(t.call(Kind::Enumerator, "EnumAudioEndpoints", &[enumerator, 0, mask, 0x7000]), S_OK);
                let collection = t.out();
                t.call(Kind::Collection, "GetCount", &[collection, 0x7100]);
                assert_eq!(t.memory.read_u32(0x7100), Some(count), "mask {mask}");
            }
            // The default: the speakers, named and shaped as such.
            assert_eq!(t.call(Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, 0, 1, 0x7000]), S_OK);
            let device = t.out();
            t.call(Kind::Device, "GetId", &[device, 0x7100]);
            let id = t.memory.read_ptr(0x7100).unwrap() as u32;
            assert_eq!(text_at(&mut t, id), speakers.id());
            assert_eq!(t.call(Kind::Device, "OpenPropertyStore", &[device, 0, 0x7000]), S_OK);
            let store = t.out();
            let key = t.iid(FRIENDLY_NAME);
            let _ = t.memory.write_u32(key + 16, 14);
            t.call(Kind::Properties, "GetValue", &[store, key, 0x7200]);
            let name = t.memory.read_ptr(0x7208).unwrap() as u32;
            assert_eq!(text_at(&mut t, name), "Speakers (HD Audio)");
            // The headphones, by their ID: unplugged, headphones.
            let text = 0x7400;
            unicode::write_wide(&mut t.memory, text, &headphones.id().encode_utf16().collect::<Vec<_>>(), true);
            assert_eq!(t.call(Kind::Enumerator, "GetDevice", &[enumerator, text, 0x7000]), S_OK);
            let device = t.out();
            t.call(Kind::Device, "GetState", &[device, 0x7100]);
            assert_eq!(t.memory.read_u32(0x7100), Some(DEVICE_STATE_UNPLUGGED));
            t.call(Kind::Device, "OpenPropertyStore", &[device, 0, 0x7000]);
            let store = t.out();
            let key = t.iid(ENDPOINT);
            t.call(Kind::Properties, "GetValue", &[store, key, 0x7200]);
            assert_eq!(t.memory.read_u32(0x7208), Some(3), "Headphones");
        }
        // Every output unplugged: no default (as Windows without a device,
        // measured).
        mixer::with(|m| {
            m.plug("hda:0:14", false);
            m.plug("hda:0:1b", false);
        });
        let mut t = Test::new(4);
        let enumerator = enumerator(&mut t);
        let _ = t.memory.write_u32(0x7000, 0x1234);
        assert_eq!(t.call(Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, 0, 0, 0x7000]), E_NOTFOUND);
        assert_eq!(t.memory.read_u32(0x7000), Some(0));
        assert_eq!(t.call(Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, 1, 0, 0x7000]), S_OK, "the line in stays");
        no_outputs();
    }

    #[test]
    fn an_endpoint_volume_is_its_outputs_own() {
        let _mixer = mixer_lock();
        three_outputs();
        let mut t = Test::new(4);
        mixer::with(|m| m.set_master(0.5, false));
        let line_out = Ep::Render(Some("hda:0:1b".into()));
        set_endpoint_level(&line_out, 0.2, true);
        assert_eq!(endpoint_level(&line_out), (0.2, true));
        assert_eq!(mixer::with(|m| (m.volume, m.muted)), (0.5, false), "the speakers' master volume untouched");
        mixer::with(|m| m.choose_output("hda:0:1b"));
        assert_eq!(mixer::with(|m| (m.volume, m.muted)), (0.2, true));
        let _ = &mut t;
        no_outputs();
    }

    /// The calls queued for the program (on the callback thread, or as
    /// notices where there is none).
    fn told(t: &mut Test) -> Vec<(u64, Vec<u64>)> {
        let mut shared = t.ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<crate::win32::audio::State>();
        let mut calls: Vec<(u64, Vec<u64>)> = state.callbacks.remove(&NOTIFY_TOKEN).map(|c| c.queue.into_iter().collect()).unwrap_or_default();
        for notice in state.notices.drain(..) {
            if let crate::win32::audio::Notice::Function { function, args } = notice {
                calls.push((function, args.to_vec()));
            }
        }
        calls
    }

    #[test]
    fn notification_clients_are_told_of_plugs_and_the_new_default_in_windows_order() {
        let _mixer = mixer_lock();
        three_outputs();
        let mut t = Test::new(4);
        // The program's IMMNotificationClient: its methods at 0x6000 + 16n.
        let _ = t.memory.write_ptr(0x5000, 0x5100);
        for n in 0..8 {
            let _ = t.memory.write_ptr(0x5100 + 4 * n, u64::from(0x6000 + 16 * n));
        }
        let enumerator = enumerator(&mut t);
        assert_eq!(t.call(Kind::Enumerator, "RegisterEndpointNotificationCallback", &[enumerator, 0x5000]), S_OK);
        assert_eq!(t.call(Kind::Enumerator, "RegisterEndpointNotificationCallback", &[enumerator, 0]), E_POINTER);
        assert!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().listeners.clients == [0x5000], "once");
        tell_listeners(&t.ctx, &mut t.memory);
        assert!(told(&mut t).is_empty(), "nothing changed since it listened");
        // Headphones in: their state, then the new default for the three
        // roles (console, multimedia, communications), each with the
        // endpoint's ID — Windows' order when every role changes at once
        // (audio501.cpp, an endpoint hidden and shown again).
        mixer::with(|m| m.plug("hda:0:21", true));
        assert!(t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().listeners.due());
        tell_listeners(&t.ctx, &mut t.memory);
        let calls = told(&mut t);
        let headphones = Ep::Render(Some("hda:0:21".into())).id();
        assert_eq!(calls.len(), 4, "{calls:x?}");
        assert_eq!(calls[0].0, 0x6000 + 16 * 3, "OnDeviceStateChanged");
        assert_eq!((calls[0].1[0], calls[0].1[2]), (0x5000, 1));
        let at = calls[0].1[1] as u32;
        assert_eq!(text_at(&mut t, at), headphones);
        for (call, role) in calls[1..].iter().zip([0, 1, 2]) {
            assert_eq!(call.0, 0x6000 + 16 * 6, "OnDefaultDeviceChanged");
            assert_eq!(call.1[..4], [0x5000, 0, role, u64::from(at)], "eRender, the role, the same string");
        }
        // Out again: back to the speakers.
        mixer::with(|m| m.plug("hda:0:21", false));
        tell_listeners(&t.ctx, &mut t.memory);
        let calls = told(&mut t);
        assert_eq!(calls[0].1[2], u64::from(DEVICE_STATE_UNPLUGGED));
        let at = calls[1].1[3] as u32;
        assert_eq!(text_at(&mut t, at), Ep::Render(Some("hda:0:14".into())).id());
        // The speakers out too: the line out, the one left, at once.
        mixer::with(|m| m.plug("hda:0:14", false));
        tell_listeners(&t.ctx, &mut t.memory);
        let calls = told(&mut t);
        assert_eq!(calls.len(), 4, "{calls:x?}");
        let at = calls[3].1[3] as u32;
        assert_eq!(text_at(&mut t, at), Ep::Render(Some("hda:0:1b".into())).id());
        // The last output gone: the default is NULL.
        mixer::with(|m| m.plug("hda:0:1b", false));
        tell_listeners(&t.ctx, &mut t.memory);
        let calls = told(&mut t);
        assert_eq!(calls.iter().filter(|c| c.0 == 0x6000 + 16 * 6).map(|c| c.1[3]).collect::<Vec<_>>(), [0, 0, 0]);
        // Unregistered: told nothing more.
        assert_eq!(t.call(Kind::Enumerator, "UnregisterEndpointNotificationCallback", &[enumerator, 0x5000]), S_OK);
        assert_eq!(t.call(Kind::Enumerator, "UnregisterEndpointNotificationCallback", &[enumerator, 0x5000]), E_NOTFOUND);
        mixer::with(|m| m.plug("hda:0:14", true));
        tell_listeners(&t.ctx, &mut t.memory);
        assert!(told(&mut t).is_empty());
        no_outputs();
    }

    #[test]
    fn a_client_on_an_unplugged_output_is_invalidated_for_good_and_one_on_another_plays_on() {
        let _mixer = mixer_lock();
        three_outputs();
        mixer::with(|m| m.plug("hda:0:21", true));
        let mut t = Test::new(4);
        // On the headphones (the default now).
        let client = t.client();
        let format = t.mix_format(client);
        assert_eq!(t.initialize(client, 0, 1_000_000, format), S_OK);
        assert_eq!(t.call(Kind::Client, "Start", &[client]), S_OK);
        assert_eq!(t.call(Kind::Client, "GetCurrentPadding", &[client, 0x7100]), S_OK);
        // The user picks the line out: the client plays on (there).
        mixer::with(|m| m.choose_output("hda:0:1b"));
        assert_eq!(t.call(Kind::Client, "GetCurrentPadding", &[client, 0x7100]), S_OK);
        // The headphones come out: the client is gone, its stream stopped,
        // and it stays so when they are back (measured).
        mixer::with(|m| m.plug("hda:0:21", false));
        assert_eq!(t.call(Kind::Client, "GetCurrentPadding", &[client, 0x7100]), AUDCLNT_E_DEVICE_INVALIDATED);
        let iid = t.iid(IID_RENDER_CLIENT);
        assert_eq!(t.call(Kind::Client, "GetService", &[client, iid, 0x7000]), AUDCLNT_E_DEVICE_INVALIDATED);
        let stream = client_of(&t, client).stream;
        assert!(!mixer::with(|m| m.stream(stream).unwrap().running));
        mixer::with(|m| m.plug("hda:0:21", true));
        assert_eq!(t.call(Kind::Client, "GetCurrentPadding", &[client, 0x7100]), AUDCLNT_E_DEVICE_INVALIDATED);
        assert_eq!(t.call(Kind::Client, "Start", &[client]), AUDCLNT_E_DEVICE_INVALIDATED);
        // A new client on the default plays.
        let again = t.client();
        let format = t.mix_format(again);
        assert_eq!(t.initialize(again, 0, 1_000_000, format), S_OK);
        assert_eq!(t.call(Kind::Client, "Start", &[again]), S_OK);
        t.call(Kind::Client, "Release", &[client]);
        t.call(Kind::Client, "Release", &[again]);
        no_outputs();
    }

    fn client_of(t: &Test, object: u32) -> Client {
        client(&t.ctx, object).expect("a client")
    }


    /// What Windows told a program (`scripts/windows-oracle/audio501.cpp`
    /// on Windows Server 2025 with VB-CABLE's two render endpoints; Server
    /// 2022 the same): when the default render endpoint went away and came
    /// back (every role changing at once, as OTW's one default does), the
    /// endpoint's state first, then the new default for console,
    /// multimedia and communications; a client on the endpoint that went
    /// away answers AUDCLNT_E_DEVICE_INVALIDATED, also once it is back; a
    /// client on the old default when the default only moved plays on; no
    /// endpoint at all: E_NOTFOUND (0x80070490).
    #[test]
    fn windows_order_and_answers_replayed() {
        let text = include_str!("testdata/audio501-windows.txt");
        let section = |start: &str| -> Vec<&str> { text.lines().skip_while(|l| !l.starts_with(start)).skip(1).take_while(|l| !l.starts_with("--")).collect() };
        let role = |name: &str| match name {
            "console" => 0u32,
            "multimedia" => 1,
            "communications" => 2,
            other => panic!("{other}"),
        };
        for start in ["-- SetEndpointVisibility(default, 0)", "-- SetEndpointVisibility(default, 1)"] {
            let calls: Vec<String> = section(start)
                .iter()
                .filter_map(|l| l.split("] ").nth(1))
                .filter(|l| !l.starts_with("OnPropertyValueChanged"))
                .map(|l| l.split(' ').take(3).collect::<Vec<_>>().join(" "))
                .collect();
            assert!(calls[0].starts_with("OnDeviceStateChanged"), "{start}: {calls:?}");
            let roles: Vec<u32> = calls[1..].iter().map(|c| role(c.rsplit(' ').next().unwrap())).collect();
            assert_eq!(roles, ROLES, "{start}");
            // OTW tells the same, in the same order.
            let made = calls_for(&crate::audio::outputs::Event::Default(Some("x".into())), |_| 1);
            assert_eq!(made.iter().map(|(_, a)| a[1] as u32).collect::<Vec<_>>(), roles);
        }
        let line = |needle: &str| text.lines().find(|l| l.contains(needle)).unwrap_or_else(|| panic!("{needle}")).to_owned();
        assert!(line("stream after hidden").contains(&format!("GetCurrentPadding {AUDCLNT_E_DEVICE_INVALIDATED:08x}")));
        assert!(line("stream after shown").contains(&format!("GetCurrentPadding {AUDCLNT_E_DEVICE_INVALIDATED:08x}")));
        assert!(line("stream after console").contains("GetCurrentPadding 00000000"));
        assert!(line("default render console:").ends_with(&format!("{E_NOTFOUND:08x}")));
        assert!(line("OnDefaultDeviceChanged").contains("other thread"), "called on a thread of Windows' own");
    }

}
