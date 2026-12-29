//! The DirectShow interfaces OTW's objects have: their IIDs and their
//! methods in vtable order, each with its parameters. The IIDs and slots
//! are the SDK headers' (`scripts/windows-oracle/slots2756.py`; replayed
//! by `iface_tests`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::winrt::guid_bytes;

/// A method and its parameters after `this`, as `oleaut::abi` writes them:
/// `p` a pointer or a 32-bit number, `q` a 64-bit one, `d` a double.
pub type Method = (&'static str, &'static str);

/// An interface pointer of an object: one vtable. A derived interface's
/// vtable serves for the ones it derives from (`IFilterGraph3`'s for
/// `IGraphBuilder`), so one face answers for several IIDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Iface {
    /// The object's own IUnknown (what an aggregating object holds).
    Unknown,
    Graph,
    Control,
    Event,
    Position,
    Seeking,
    Audio,
    Video,
    Window,
    MediaFilter,
    Sink,
    Config,
    Version,
    Step,
    EnumFilters,
    Clock,
    Allocator,
    Sample,
    PassThru,
    Mapper,
    EnumMoniker,
}

pub const ALL: [Iface; 21] = [
    Iface::Unknown,
    Iface::Graph,
    Iface::Control,
    Iface::Event,
    Iface::Position,
    Iface::Seeking,
    Iface::Audio,
    Iface::Video,
    Iface::Window,
    Iface::MediaFilter,
    Iface::Sink,
    Iface::Config,
    Iface::Version,
    Iface::Step,
    Iface::EnumFilters,
    Iface::Clock,
    Iface::Allocator,
    Iface::Sample,
    Iface::PassThru,
    Iface::Mapper,
    Iface::EnumMoniker,
];

pub const IID_IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";
pub const IID_IPIN: &str = "56A86891-0AD4-11CE-B03A-0020AF0BA770";
pub const IID_IMEDIA_SEEKING: &str = "36B73880-C2C8-11CF-8B46-00805F6CEF60";
pub const IID_IMEDIA_POSITION: &str = "56A868B2-0AD4-11CE-B03A-0020AF0BA770";
pub const IID_IREFERENCE_CLOCK: &str = "56A86897-0AD4-11CE-B03A-0020AF0BA770";
pub const IID_IBASIC_AUDIO: &str = "56A868B3-0AD4-11CE-B03A-0020AF0BA770";
pub const IID_IBASIC_VIDEO: &str = "56A868B5-0AD4-11CE-B03A-0020AF0BA770";
pub const IID_IBASIC_VIDEO2: &str = "329BB360-F6EA-11D1-9038-00A0C9697298";
pub const IID_IVIDEO_WINDOW: &str = "56A868B4-0AD4-11CE-B03A-0020AF0BA770";
pub const IID_IVIDEO_FRAME_STEP: &str = "E46A9787-2B71-444D-A4B5-1FAB7B708D6A";
pub const IID_IAM_FILTER_MISC_FLAGS: &str = "2DD74950-A890-11D1-ABE8-00A0C905F375";

const UNKNOWN: &[Method] = &[("QueryInterface", "pp"), ("AddRef", ""), ("Release", "")];
const DISPATCH: &[Method] = &[("GetTypeInfoCount", "p"), ("GetTypeInfo", "ppp"), ("GetIDsOfNames", "ppppp"), ("Invoke", "pppppppp")];
const GRAPH: &[Method] = &[
    ("AddFilter", "pp"),
    ("RemoveFilter", "p"),
    ("EnumFilters", "p"),
    ("FindFilterByName", "pp"),
    ("ConnectDirect", "ppp"),
    ("Reconnect", "p"),
    ("Disconnect", "p"),
    ("SetDefaultSyncSource", ""),
    ("Connect", "pp"),
    ("Render", "p"),
    ("RenderFile", "pp"),
    ("AddSourceFilter", "ppp"),
    ("SetLogFile", "p"),
    ("Abort", ""),
    ("ShouldOperationContinue", ""),
    ("AddSourceFilterForMoniker", "pppp"),
    ("ReconnectEx", "pp"),
    ("RenderEx", "ppp"),
    ("SetSyncSourceEx", "ppp"),
];
const CONTROL: &[Method] = &[
    ("Run", ""),
    ("Pause", ""),
    ("Stop", ""),
    ("GetState", "pp"),
    ("RenderFile", "p"),
    ("AddSourceFilter", "pp"),
    ("get_FilterCollection", "p"),
    ("get_RegFilterCollection", "p"),
    ("StopWhenReady", ""),
];
const EVENT: &[Method] = &[
    ("GetEventHandle", "p"),
    ("GetEvent", "pppp"),
    ("WaitForCompletion", "pp"),
    ("CancelDefaultHandling", "p"),
    ("RestoreDefaultHandling", "p"),
    ("FreeEventParams", "ppp"),
    ("SetNotifyWindow", "ppp"),
    ("SetNotifyFlags", "p"),
    ("GetNotifyFlags", "p"),
];
const POSITION: &[Method] = &[
    ("get_Duration", "p"),
    ("put_CurrentPosition", "d"),
    ("get_CurrentPosition", "p"),
    ("get_StopTime", "p"),
    ("put_StopTime", "d"),
    ("get_PrerollTime", "p"),
    ("put_PrerollTime", "d"),
    ("put_Rate", "d"),
    ("get_Rate", "p"),
    ("CanSeekForward", "p"),
    ("CanSeekBackward", "p"),
];
const SEEKING: &[Method] = &[
    ("GetCapabilities", "p"),
    ("CheckCapabilities", "p"),
    ("IsFormatSupported", "p"),
    ("QueryPreferredFormat", "p"),
    ("GetTimeFormat", "p"),
    ("IsUsingTimeFormat", "p"),
    ("SetTimeFormat", "p"),
    ("GetDuration", "p"),
    ("GetStopPosition", "p"),
    ("GetCurrentPosition", "p"),
    ("ConvertTimeFormat", "ppqp"),
    ("SetPositions", "pppp"),
    ("GetPositions", "pp"),
    ("GetAvailable", "pp"),
    ("SetRate", "d"),
    ("GetRate", "p"),
    ("GetPreroll", "p"),
];
const AUDIO: &[Method] = &[("put_Volume", "p"), ("get_Volume", "p"), ("put_Balance", "p"), ("get_Balance", "p")];
const VIDEO: &[Method] = &[
    ("get_AvgTimePerFrame", "p"),
    ("get_BitRate", "p"),
    ("get_BitErrorRate", "p"),
    ("get_VideoWidth", "p"),
    ("get_VideoHeight", "p"),
    ("put_SourceLeft", "p"),
    ("get_SourceLeft", "p"),
    ("put_SourceWidth", "p"),
    ("get_SourceWidth", "p"),
    ("put_SourceTop", "p"),
    ("get_SourceTop", "p"),
    ("put_SourceHeight", "p"),
    ("get_SourceHeight", "p"),
    ("put_DestinationLeft", "p"),
    ("get_DestinationLeft", "p"),
    ("put_DestinationWidth", "p"),
    ("get_DestinationWidth", "p"),
    ("put_DestinationTop", "p"),
    ("get_DestinationTop", "p"),
    ("put_DestinationHeight", "p"),
    ("get_DestinationHeight", "p"),
    ("SetSourcePosition", "pppp"),
    ("GetSourcePosition", "pppp"),
    ("SetDefaultSourcePosition", ""),
    ("SetDestinationPosition", "pppp"),
    ("GetDestinationPosition", "pppp"),
    ("SetDefaultDestinationPosition", ""),
    ("GetVideoSize", "pp"),
    ("GetVideoPaletteEntries", "pppp"),
    ("GetCurrentImage", "pp"),
    ("IsUsingDefaultSource", ""),
    ("IsUsingDefaultDestination", ""),
    ("GetPreferredAspectRatio", "pp"),
];
const WINDOW: &[Method] = &[
    ("put_Caption", "p"),
    ("get_Caption", "p"),
    ("put_WindowStyle", "p"),
    ("get_WindowStyle", "p"),
    ("put_WindowStyleEx", "p"),
    ("get_WindowStyleEx", "p"),
    ("put_AutoShow", "p"),
    ("get_AutoShow", "p"),
    ("put_WindowState", "p"),
    ("get_WindowState", "p"),
    ("put_BackgroundPalette", "p"),
    ("get_BackgroundPalette", "p"),
    ("put_Visible", "p"),
    ("get_Visible", "p"),
    ("put_Left", "p"),
    ("get_Left", "p"),
    ("put_Width", "p"),
    ("get_Width", "p"),
    ("put_Top", "p"),
    ("get_Top", "p"),
    ("put_Height", "p"),
    ("get_Height", "p"),
    ("put_Owner", "p"),
    ("get_Owner", "p"),
    ("put_MessageDrain", "p"),
    ("get_MessageDrain", "p"),
    ("get_BorderColor", "p"),
    ("put_BorderColor", "p"),
    ("get_FullScreenMode", "p"),
    ("put_FullScreenMode", "p"),
    ("SetWindowForeground", "p"),
    ("NotifyOwnerMessage", "pppp"),
    ("SetWindowPosition", "pppp"),
    ("GetWindowPosition", "pppp"),
    ("GetMinIdealImageSize", "pp"),
    ("GetMaxIdealImageSize", "pp"),
    ("GetRestorePosition", "pppp"),
    ("HideCursor", "p"),
    ("IsCursorHidden", "p"),
];
const MEDIA_FILTER: &[Method] =
    &[("GetClassID", "p"), ("Stop", ""), ("Pause", ""), ("Run", "q"), ("GetState", "pp"), ("SetSyncSource", "p"), ("GetSyncSource", "p")];
const SINK: &[Method] = &[("Notify", "ppp")];
const CONFIG: &[Method] = &[
    ("Reconnect", "pppppp"),
    ("Reconfigure", "pppp"),
    ("AddFilterToCache", "p"),
    ("EnumCacheFilter", "p"),
    ("RemoveFilterFromCache", "p"),
    ("GetStartTime", "p"),
    ("PushThroughData", "ppp"),
    ("SetFilterFlags", "pp"),
    ("GetFilterFlags", "pp"),
    ("RemoveFilterEx", "pp"),
];
const VERSION: &[Method] = &[("QueryVersion", "p")];
const STEP: &[Method] = &[("Step", "pp"), ("CanStep", "pp"), ("CancelStep", "")];
const ENUM: &[Method] = &[("Next", "ppp"), ("Skip", "p"), ("Reset", ""), ("Clone", "p")];
const CLOCK: &[Method] = &[("GetTime", "p"), ("AdviseTime", "qqpp"), ("AdvisePeriodic", "qqpp"), ("Unadvise", "p")];
const ALLOCATOR: &[Method] = &[
    ("SetProperties", "pp"),
    ("GetProperties", "p"),
    ("Commit", ""),
    ("Decommit", ""),
    ("GetBuffer", "pppp"),
    ("ReleaseBuffer", "p"),
    ("SetNotify", "p"),
    ("GetFreeCount", "p"),
];
const SAMPLE: &[Method] = &[
    ("GetPointer", "p"),
    ("GetSize", ""),
    ("GetTime", "pp"),
    ("SetTime", "pp"),
    ("IsSyncPoint", ""),
    ("SetSyncPoint", "p"),
    ("IsPreroll", ""),
    ("SetPreroll", "p"),
    ("GetActualDataLength", ""),
    ("SetActualDataLength", "p"),
    ("GetMediaType", "p"),
    ("SetMediaType", "p"),
    ("IsDiscontinuity", ""),
    ("SetDiscontinuity", "p"),
    ("GetMediaTime", "pp"),
    ("SetMediaTime", "pp"),
    ("GetProperties", "pp"),
    ("SetProperties", "pp"),
];
const PASS_THRU: &[Method] = &[("Init", "pp")];
const MAPPER: &[Method] = &[
    ("CreateCategory", "ppp"),
    ("UnregisterFilter", "ppp"),
    ("RegisterFilter", "pppppp"),
    ("EnumMatchingFilters", "ppppppppppppppp"),
    ("GetICreateDevEnum", "p"),
];

impl Iface {
    /// The methods' prefix in the thunk table.
    pub fn tag(self) -> &'static str {
        match self {
            Iface::Unknown => "Unknown",
            Iface::Graph => "FilterGraph",
            Iface::Control => "MediaControl",
            Iface::Event => "MediaEvent",
            Iface::Position => "MediaPosition",
            Iface::Seeking => "MediaSeeking",
            Iface::Audio => "BasicAudio",
            Iface::Video => "BasicVideo",
            Iface::Window => "VideoWindow",
            Iface::MediaFilter => "MediaFilter",
            Iface::Sink => "MediaEventSink",
            Iface::Config => "GraphConfig",
            Iface::Version => "GraphVersion",
            Iface::Step => "VideoFrameStep",
            Iface::EnumFilters => "EnumFilters",
            Iface::Clock => "ReferenceClock",
            Iface::Allocator => "MemAllocator",
            Iface::Sample => "MediaSample",
            Iface::PassThru => "SeekingPassThru",
            Iface::Mapper => "FilterMapper",
            Iface::EnumMoniker => "EnumMoniker",
        }
    }

    /// The vtable, IUnknown's three methods first.
    fn parts(self) -> [&'static [Method]; 3] {
        match self {
            Iface::Unknown => [UNKNOWN, &[], &[]],
            Iface::Graph => [UNKNOWN, GRAPH, &[]],
            Iface::Control => [UNKNOWN, DISPATCH, CONTROL],
            Iface::Event => [UNKNOWN, DISPATCH, EVENT],
            Iface::Position => [UNKNOWN, DISPATCH, POSITION],
            Iface::Seeking => [UNKNOWN, SEEKING, &[]],
            Iface::Audio => [UNKNOWN, DISPATCH, AUDIO],
            Iface::Video => [UNKNOWN, DISPATCH, VIDEO],
            Iface::Window => [UNKNOWN, DISPATCH, WINDOW],
            Iface::MediaFilter => [UNKNOWN, MEDIA_FILTER, &[]],
            Iface::Sink => [UNKNOWN, SINK, &[]],
            Iface::Config => [UNKNOWN, CONFIG, &[]],
            Iface::Version => [UNKNOWN, VERSION, &[]],
            Iface::Step => [UNKNOWN, STEP, &[]],
            Iface::EnumFilters | Iface::EnumMoniker => [UNKNOWN, ENUM, &[]],
            Iface::Clock => [UNKNOWN, CLOCK, &[]],
            Iface::Allocator => [UNKNOWN, ALLOCATOR, &[]],
            Iface::Sample => [UNKNOWN, SAMPLE, &[]],
            Iface::PassThru => [UNKNOWN, PASS_THRU, &[]],
            Iface::Mapper => [UNKNOWN, MAPPER, &[]],
        }
    }

    pub fn methods(self) -> impl Iterator<Item = Method> {
        self.parts().into_iter().flatten().copied()
    }

    /// The IIDs this face answers for.
    pub fn iids(self) -> &'static [&'static str] {
        match self {
            Iface::Unknown => &[IID_IUNKNOWN],
            Iface::Graph => &[
                "56A8689F-0AD4-11CE-B03A-0020AF0BA770", // IFilterGraph
                "56A868A9-0AD4-11CE-B03A-0020AF0BA770", // IGraphBuilder
                "36B73882-C2C8-11CF-8B46-00805F6CEF60", // IFilterGraph2
                "AAF38154-B80B-422F-91E6-B66467509A07", // IFilterGraph3
            ],
            Iface::Control => &["56A868B1-0AD4-11CE-B03A-0020AF0BA770"],
            Iface::Event => &[
                "56A868B6-0AD4-11CE-B03A-0020AF0BA770", // IMediaEvent
                "56A868C0-0AD4-11CE-B03A-0020AF0BA770", // IMediaEventEx
            ],
            Iface::Position => &[IID_IMEDIA_POSITION],
            Iface::Seeking => &[IID_IMEDIA_SEEKING],
            Iface::Audio => &[IID_IBASIC_AUDIO],
            Iface::Video => &[IID_IBASIC_VIDEO, IID_IBASIC_VIDEO2],
            Iface::Window => &[IID_IVIDEO_WINDOW],
            Iface::MediaFilter => &[
                "0000010C-0000-0000-C000-000000000046", // IPersist
                "56A86899-0AD4-11CE-B03A-0020AF0BA770", // IMediaFilter
            ],
            Iface::Sink => &["56A868A2-0AD4-11CE-B03A-0020AF0BA770"],
            Iface::Config => &["03A1EB8E-32BF-4245-8502-114D08A9CB88"],
            Iface::Version => &["56A868AB-0AD4-11CE-B03A-0020AF0BA770"],
            Iface::Step => &[IID_IVIDEO_FRAME_STEP],
            Iface::EnumFilters => &["56A86893-0AD4-11CE-B03A-0020AF0BA770"],
            Iface::Clock => &[IID_IREFERENCE_CLOCK],
            Iface::Allocator => &[
                "56A8689C-0AD4-11CE-B03A-0020AF0BA770", // IMemAllocator
                "379A0CF0-C1DE-11D2-ABF5-00A0C905F375", // IMemAllocatorCallbackTemp
            ],
            Iface::Sample => &[
                "56A8689A-0AD4-11CE-B03A-0020AF0BA770", // IMediaSample
                "36B73884-C2C8-11CF-8B46-00805F6CEF60", // IMediaSample2
            ],
            Iface::PassThru => &["36B73883-C2C8-11CF-8B46-00805F6CEF60"],
            Iface::Mapper => &[
                "B79BB0B0-33C1-11D1-ABE1-00A0C905F375", // IFilterMapper2
                "B79BB0B1-33C1-11D1-ABE1-00A0C905F375", // IFilterMapper3
            ],
            Iface::EnumMoniker => &["00000102-0000-0000-C000-000000000046"],
        }
    }

    pub fn answers(self, iid: &[u8]) -> bool {
        self.iids().iter().any(|text| guid_bytes(text) == iid)
    }
}

pub fn entry_name(iface: Iface, method: &str) -> String {
    format!("QZ_{}_{method}", iface.tag())
}

/// The method an entry point's name stands for.
pub fn parse(name: &str) -> Option<(Iface, &'static str, &'static str)> {
    if !name.starts_with("QZ_") {
        return None;
    }
    // (Looked up at every call of every sample: a table, made once.)
    static TABLE: std::sync::OnceLock<HashMap<String, (Iface, Method)>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| ALL.into_iter().flat_map(|iface| iface.methods().map(move |method| (entry_name(iface, method.0), (iface, method)))).collect());
    table.get(name).map(|&(iface, (method, spec))| (iface, method, spec))
}

#[cfg(test)]
#[path = "iface_tests.rs"]
mod tests;
