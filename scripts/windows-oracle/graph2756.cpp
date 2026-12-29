// DirectShow's filter graph manager and the objects its filters are built
// on (#2756), as MPC-HC uses them: it aggregates CLSID_FilterGraph, adds
// its own filters, connects them itself (ConnectDirect) and plays through
// the graph's IMediaControl, IMediaSeeking and IMediaEventEx.
//
// Two filters of the probe's own (a source with one output pin, a
// renderer with one input pin) write down every method the graph calls on
// them, so the order of its calls is measured, not only its answers. A
// call made on another thread than the probe's has a `*`.
//
// Rounds (the first argument):
//   graph    the interfaces, aggregation, and what an empty graph answers
//   play     filters added, connected, paused, run, sought, stopped; the
//            events; the filters removed; the graph released
//   two      two streams of different lengths, and when they are complete
//   alloc    CLSID_MemoryAllocator: properties, buffers, the samples
//   clock    CLSID_SystemClock: the advises
//   mapper   CLSID_FilterMapper2: a media type no filter takes
//   pass     CLSID_SeekingPassThru: what it asks the pin's other side
//
// The interfaces' IIDs and vtable slots are slots2756.py's.
//
//     cl /nologo /EHsc graph2756.cpp ole32.lib oleaut32.lib strmiids.lib uuid.lib user32.lib
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <objbase.h>
#include <cguid.h>
#include <ocidl.h>
#include <servprov.h>
#include <initguid.h>
#include <dshow.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

DEFINE_GUID(TYPE_NOBODY, 0x27560001, 0x1971, 0x4d2e, 0x9a, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07);
DEFINE_GUID(CLSID_ProbeSource, 0x27560002, 0x1971, 0x4d2e, 0x9a, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07);
DEFINE_GUID(CLSID_ProbeRenderer, 0x27560003, 0x1971, 0x4d2e, 0x9a, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07);
DEFINE_GUID(CLSID_Thru, 0x060AF76C, 0x68DD, 0x11D0, 0x8F, 0xC1, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0x9D);
DEFINE_GUID(CLSID_Mapper2, 0xCDA42200, 0xBD88, 0x11D0, 0xBD, 0x4E, 0x00, 0xA0, 0xC9, 0x11, 0xCE, 0x86);

static DWORD g_main;
static CRITICAL_SECTION g_print;

static void put(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    EnterCriticalSection(&g_print);
    vprintf(fmt, ap);
    fflush(stdout);
    LeaveCriticalSection(&g_print);
    va_end(ap);
}

static const char *star() { return GetCurrentThreadId() == g_main ? "" : "*"; }

struct Named {
    const char *name;
    const GUID *iid;
};
#define N(i) {#i, &IID_##i}
static const Named NAMES[] = {
    N(IUnknown), N(IFilterGraph), N(IGraphBuilder), N(IFilterGraph2), N(IFilterGraph3), N(IMediaControl), N(IMediaEvent), N(IMediaEventEx), N(IMediaSeeking), N(IMediaPosition),
    N(IBasicAudio), N(IBasicVideo), N(IBasicVideo2), N(IVideoWindow), N(IMediaFilter), N(IMediaEventSink), N(IGraphConfig), N(IGraphVersion), N(IDispatch), N(IPersist), N(IPersistStream),
    N(IObjectWithSite), N(IServiceProvider), N(IRegisterServiceProvider), N(IAMStats), N(IVideoFrameStep), N(IAMOpenProgress), N(IResourceManager), N(IBaseFilter),
    N(IPin), N(IMemInputPin), N(IReferenceClock), N(IReferenceClock2), N(IAMFilterMiscFlags), N(IMemAllocator), N(IMemAllocatorCallbackTemp), N(IMediaSample), N(IMediaSample2), N(ISeekingPassThru),
    N(IFilterMapper), N(IFilterMapper2), N(IFilterMapper3), N(IQualityControl), N(IAMDeviceRemoval), N(IStreamBuilder), N(IMarshal), N(IGraphConfigCallback), N(IPinConnection), N(IPinFlowControl),
    N(IFileSourceFilter), N(ISpecifyPropertyPages), N(IReferenceClockTimerControl), N(IAMGraphStreams), N(IAMPushSource),
};

static const char *name_of(REFIID iid) {
    for (const Named &n : NAMES)
        if (*n.iid == iid) return n.name;
    static char text[8][48];
    static int at;
    char *t = text[at++ & 7];
    sprintf(t, "{%08lx}", iid.Data1);
    return t;
}

static void qi_all(const char *what, IUnknown *u) {
    for (const Named &n : NAMES) {
        IUnknown *out = (IUnknown *)(ULONG_PTR)0xDEAD;
        HRESULT hr = u->QueryInterface(*n.iid, (void **)&out);
        put("%s qi %s hr=%#lx out=%s\n", what, n.name, hr, !out ? "NULL" : out == (IUnknown *)(ULONG_PTR)0xDEAD ? "kept" : "object");
        if (SUCCEEDED(hr) && out) out->Release();
    }
}

// ── The probe's filters ──

static int g_quiet; // refcounting and queries are not written down
static int g_polled; // nor is GetState, while the graph polls it
#define LOG(...) do { if (!g_quiet) { put("    %s%s ", tag(), star()); put(__VA_ARGS__); put("\n"); } } while (0)

struct Filter;

static HRESULT copy_type(AM_MEDIA_TYPE *to, const AM_MEDIA_TYPE *from) {
    *to = *from;
    if (from->cbFormat) {
        to->pbFormat = (BYTE *)CoTaskMemAlloc(from->cbFormat);
        memcpy(to->pbFormat, from->pbFormat, from->cbFormat);
    }
    if (to->pUnk) to->pUnk->AddRef();
    return S_OK;
}

static void properties(const char *what, IMemAllocator *a, long count, long bytes, long align, long prefix);

static void the_type(AM_MEDIA_TYPE *mt) {
    memset(mt, 0, sizeof *mt);
    mt->majortype = TYPE_NOBODY;
    mt->bFixedSizeSamples = TRUE;
    mt->lSampleSize = 4;
}

struct EnumTypes : IEnumMediaTypes {
    LONG refs = 1;
    int at = 0;
    STDMETHODIMP QueryInterface(REFIID iid, void **out) {
        if (iid == IID_IUnknown || iid == IID_IEnumMediaTypes) { AddRef(); *out = this; return S_OK; }
        *out = NULL;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() { return InterlockedIncrement(&refs); }
    STDMETHODIMP_(ULONG) Release() { LONG r = InterlockedDecrement(&refs); if (!r) delete this; return r; }
    STDMETHODIMP Next(ULONG n, AM_MEDIA_TYPE **out, ULONG *got) {
        ULONG k = 0;
        if (n && !at) { out[0] = (AM_MEDIA_TYPE *)CoTaskMemAlloc(sizeof(AM_MEDIA_TYPE)); the_type(out[0]); at = 1; k = 1; }
        if (got) *got = k;
        return k == n ? S_OK : S_FALSE;
    }
    STDMETHODIMP Skip(ULONG n) { at += n; return at > 1 ? S_FALSE : S_OK; }
    STDMETHODIMP Reset() { at = 0; return S_OK; }
    STDMETHODIMP Clone(IEnumMediaTypes **out) { EnumTypes *e = new EnumTypes; e->at = at; *out = e; return S_OK; }
};

struct Pin : IPin {
    Filter *f;
    IPin *peer = NULL;
    HRESULT receive = S_OK; // what ReceiveConnection answers
    const char *tag();
    STDMETHODIMP QueryInterface(REFIID iid, void **out);
    STDMETHODIMP_(ULONG) AddRef();
    STDMETHODIMP_(ULONG) Release();
    STDMETHODIMP Connect(IPin *to, const AM_MEDIA_TYPE *mt);
    STDMETHODIMP ReceiveConnection(IPin *from, const AM_MEDIA_TYPE *mt);
    STDMETHODIMP Disconnect();
    STDMETHODIMP ConnectedTo(IPin **out);
    STDMETHODIMP ConnectionMediaType(AM_MEDIA_TYPE *mt);
    STDMETHODIMP QueryPinInfo(PIN_INFO *info);
    STDMETHODIMP QueryDirection(PIN_DIRECTION *dir);
    STDMETHODIMP QueryId(LPWSTR *id);
    STDMETHODIMP QueryAccept(const AM_MEDIA_TYPE *) { LOG("QueryAccept"); return S_OK; }
    STDMETHODIMP EnumMediaTypes(IEnumMediaTypes **out) { LOG("EnumMediaTypes"); *out = new EnumTypes; return S_OK; }
    STDMETHODIMP QueryInternalConnections(IPin **, ULONG *) { LOG("QueryInternalConnections"); return E_NOTIMPL; }
    STDMETHODIMP EndOfStream() { LOG("EndOfStream"); return S_OK; }
    STDMETHODIMP BeginFlush() { LOG("BeginFlush"); return S_OK; }
    STDMETHODIMP EndFlush() { LOG("EndFlush"); return S_OK; }
    STDMETHODIMP NewSegment(REFERENCE_TIME a, REFERENCE_TIME b, double r) { LOG("NewSegment %lld %lld %g", a, b, r); return S_OK; }
};

struct EnumPins : IEnumPins {
    LONG refs = 1;
    int at = 0;
    Pin *pin;
    EnumPins(Pin *p) : pin(p) {}
    STDMETHODIMP QueryInterface(REFIID iid, void **out) {
        if (iid == IID_IUnknown || iid == IID_IEnumPins) { AddRef(); *out = this; return S_OK; }
        *out = NULL;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() { return InterlockedIncrement(&refs); }
    STDMETHODIMP_(ULONG) Release() { LONG r = InterlockedDecrement(&refs); if (!r) delete this; return r; }
    STDMETHODIMP Next(ULONG n, IPin **out, ULONG *got) {
        ULONG k = 0;
        if (n && !at) { out[0] = pin; pin->AddRef(); at = 1; k = 1; }
        if (got) *got = k;
        return k == n ? S_OK : S_FALSE;
    }
    STDMETHODIMP Skip(ULONG n) { at += n; return at > 1 ? S_FALSE : S_OK; }
    STDMETHODIMP Reset() { at = 0; return S_OK; }
    STDMETHODIMP Clone(IEnumPins **out) { EnumPins *e = new EnumPins(pin); e->at = at; *out = e; return S_OK; }
};

struct Seek : IMediaSeeking {
    Filter *f;
    LONGLONG duration = 50000000, now = 0, stop = 50000000;
    const char *tag();
    STDMETHODIMP QueryInterface(REFIID iid, void **out);
    STDMETHODIMP_(ULONG) AddRef();
    STDMETHODIMP_(ULONG) Release();
    STDMETHODIMP GetCapabilities(DWORD *c) { LOG("seek GetCapabilities"); *c = 0x17f; return S_OK; }
    STDMETHODIMP CheckCapabilities(DWORD *c) { LOG("seek CheckCapabilities %#lx", *c); return S_OK; }
    STDMETHODIMP IsFormatSupported(const GUID *g) { LOG("seek IsFormatSupported"); return *g == TIME_FORMAT_MEDIA_TIME ? S_OK : S_FALSE; }
    STDMETHODIMP QueryPreferredFormat(GUID *g) { LOG("seek QueryPreferredFormat"); *g = TIME_FORMAT_MEDIA_TIME; return S_OK; }
    STDMETHODIMP GetTimeFormat(GUID *g) { LOG("seek GetTimeFormat"); *g = TIME_FORMAT_MEDIA_TIME; return S_OK; }
    STDMETHODIMP IsUsingTimeFormat(const GUID *g) { LOG("seek IsUsingTimeFormat"); return *g == TIME_FORMAT_MEDIA_TIME ? S_OK : S_FALSE; }
    STDMETHODIMP SetTimeFormat(const GUID *) { LOG("seek SetTimeFormat"); return S_OK; }
    STDMETHODIMP GetDuration(LONGLONG *d) { LOG("seek GetDuration"); *d = duration; return S_OK; }
    STDMETHODIMP GetStopPosition(LONGLONG *d) { LOG("seek GetStopPosition"); *d = stop; return S_OK; }
    STDMETHODIMP GetCurrentPosition(LONGLONG *d) { LOG("seek GetCurrentPosition"); *d = now; return S_OK; }
    STDMETHODIMP ConvertTimeFormat(LONGLONG *, const GUID *, LONGLONG, const GUID *) { LOG("seek ConvertTimeFormat"); return E_NOTIMPL; }
    STDMETHODIMP SetPositions(LONGLONG *c, DWORD cf, LONGLONG *s, DWORD sf) {
        LOG("seek SetPositions %lld %#lx %lld %#lx", c ? *c : -1, cf, s ? *s : -1, sf);
        if (c && (cf & 3)) now = *c;
        if (s && (sf & 3)) stop = *s;
        return S_OK;
    }
    STDMETHODIMP GetPositions(LONGLONG *c, LONGLONG *s) { LOG("seek GetPositions"); if (c) *c = now; if (s) *s = stop; return S_OK; }
    STDMETHODIMP GetAvailable(LONGLONG *a, LONGLONG *b) { LOG("seek GetAvailable"); if (a) *a = 0; if (b) *b = duration; return S_OK; }
    STDMETHODIMP SetRate(double r) { LOG("seek SetRate %g", r); return S_OK; }
    STDMETHODIMP GetRate(double *r) { LOG("seek GetRate"); *r = 1; return S_OK; }
    STDMETHODIMP GetPreroll(LONGLONG *p) { LOG("seek GetPreroll"); *p = 0; return S_OK; }
};

struct Clock : IReferenceClock {
    Filter *f;
    const char *tag();
    STDMETHODIMP QueryInterface(REFIID iid, void **out);
    STDMETHODIMP_(ULONG) AddRef();
    STDMETHODIMP_(ULONG) Release();
    STDMETHODIMP GetTime(REFERENCE_TIME *t) { *t = (REFERENCE_TIME)GetTickCount64() * 10000; return S_OK; }
    STDMETHODIMP AdviseTime(REFERENCE_TIME, REFERENCE_TIME, HEVENT, DWORD_PTR *) { LOG("clock AdviseTime"); return E_NOTIMPL; }
    STDMETHODIMP AdvisePeriodic(REFERENCE_TIME, REFERENCE_TIME, HSEMAPHORE, DWORD_PTR *) { LOG("clock AdvisePeriodic"); return E_NOTIMPL; }
    STDMETHODIMP Unadvise(DWORD_PTR) { LOG("clock Unadvise"); return S_OK; }
};

struct Filter : IBaseFilter, IAMFilterMiscFlags {
    LONG refs = 1;
    const char *label;
    bool renderer, has_seek = false, has_clock = false, has_misc = true;
    Pin pin;
    Seek seek;
    Clock clock;
    IFilterGraph *graph = NULL;
    IReferenceClock *sync = NULL;
    FILTER_STATE state = State_Stopped;
    HRESULT pause_answer = S_OK, state_answer = S_OK;
    WCHAR name[128] = L"";
    const char *tag() { return label; }
    Filter(const char *l, bool r) : label(l), renderer(r) { pin.f = this; seek.f = this; clock.f = this; }
    STDMETHODIMP QueryInterface(REFIID iid, void **out) {
        *out = NULL;
        if (iid == IID_IUnknown || iid == IID_IPersist || iid == IID_IMediaFilter || iid == IID_IBaseFilter) *out = static_cast<IBaseFilter *>(this);
        else if (iid == IID_IAMFilterMiscFlags && has_misc) *out = static_cast<IAMFilterMiscFlags *>(this);
        else if (iid == IID_IMediaSeeking && has_seek) *out = &seek;
        else if (iid == IID_IReferenceClock && has_clock) *out = &clock;
        if (iid != IID_IUnknown) LOG("QueryInterface %s%s", name_of(iid), *out ? "" : " no");
        if (!*out) return E_NOINTERFACE;
        AddRef();
        return S_OK;
    }
    STDMETHODIMP_(ULONG) AddRef() { return InterlockedIncrement(&refs); }
    STDMETHODIMP_(ULONG) Release() { return InterlockedDecrement(&refs); }
    STDMETHODIMP GetClassID(CLSID *c) { LOG("GetClassID"); *c = renderer ? CLSID_ProbeRenderer : CLSID_ProbeSource; return S_OK; }
    STDMETHODIMP Stop() { LOG("Stop"); state = State_Stopped; return S_OK; }
    STDMETHODIMP Pause() { LOG("Pause"); state = State_Paused; return pause_answer; }
    STDMETHODIMP Run(REFERENCE_TIME t) {
        REFERENCE_TIME now = 0;
        if (sync) sync->GetTime(&now);
        LOG("Run start-now=%lldms", sync ? (t - now + 5000) / 10000 : t);
        state = State_Running;
        return S_OK;
    }
    STDMETHODIMP GetState(DWORD ms, FILTER_STATE *s) { if (!g_polled) LOG("GetState %lu", ms); *s = state; return state_answer; }
    STDMETHODIMP SetSyncSource(IReferenceClock *c) {
        LOG("SetSyncSource %s", !c ? "NULL" : c == &clock ? "own" : "other");
        if (c) c->AddRef();
        if (sync) sync->Release();
        sync = c;
        return S_OK;
    }
    STDMETHODIMP GetSyncSource(IReferenceClock **c) { LOG("GetSyncSource"); *c = sync; if (sync) sync->AddRef(); return S_OK; }
    STDMETHODIMP EnumPins(IEnumPins **out) { LOG("EnumPins"); *out = new struct EnumPins(&pin); return S_OK; }
    STDMETHODIMP FindPin(LPCWSTR, IPin **out) { LOG("FindPin"); *out = &pin; AddRef(); return S_OK; }
    STDMETHODIMP QueryFilterInfo(FILTER_INFO *i) { LOG("QueryFilterInfo"); wcscpy(i->achName, name); i->pGraph = graph; if (graph) graph->AddRef(); return S_OK; }
    STDMETHODIMP JoinFilterGraph(IFilterGraph *g, LPCWSTR n) {
        LOG("JoinFilterGraph %s %ls", g ? "graph" : "NULL", n ? n : L"(null)");
        graph = g;
        wcscpy(name, n ? n : L"");
        return S_OK;
    }
    STDMETHODIMP QueryVendorInfo(LPWSTR *) { LOG("QueryVendorInfo"); return E_NOTIMPL; }
    STDMETHODIMP_(ULONG) GetMiscFlags() { LOG("GetMiscFlags"); return renderer ? AM_FILTER_MISC_FLAGS_IS_RENDERER : AM_FILTER_MISC_FLAGS_IS_SOURCE; }
};

const char *Pin::tag() { return f->renderer ? "ren.pin" : "src.pin"; }
const char *Seek::tag() { return f->label; }
const char *Clock::tag() { return f->label; }
STDMETHODIMP Pin::QueryInterface(REFIID iid, void **out) {
    *out = NULL;
    if (iid == IID_IUnknown || iid == IID_IPin) *out = this;
    else if (iid == IID_IMediaSeeking && f->has_seek && !f->renderer) *out = &f->seek;
    if (iid != IID_IUnknown) LOG("QueryInterface %s%s", name_of(iid), *out ? "" : " no");
    if (!*out) return E_NOINTERFACE;
    AddRef();
    return S_OK;
}
STDMETHODIMP_(ULONG) Pin::AddRef() { return f->AddRef(); }
STDMETHODIMP_(ULONG) Pin::Release() { return f->Release(); }
STDMETHODIMP Pin::Connect(IPin *to, const AM_MEDIA_TYPE *mt) {
    LOG("Connect type=%s", mt ? "given" : "NULL");
    AM_MEDIA_TYPE own;
    the_type(&own);
    HRESULT hr = to->ReceiveConnection(this, mt ? mt : &own);
    if (FAILED(hr)) return hr;
    peer = to;
    peer->AddRef();
    return S_OK;
}
STDMETHODIMP Pin::ReceiveConnection(IPin *from, const AM_MEDIA_TYPE *) {
    LOG("ReceiveConnection");
    if (peer) return VFW_E_ALREADY_CONNECTED;
    if (FAILED(receive)) return receive;
    peer = from;
    peer->AddRef();
    return S_OK;
}
STDMETHODIMP Pin::Disconnect() {
    LOG("Disconnect");
    if (!peer) return S_FALSE;
    peer->Release();
    peer = NULL;
    return S_OK;
}
STDMETHODIMP Pin::ConnectedTo(IPin **out) {
    LOG("ConnectedTo");
    *out = peer;
    if (!peer) return VFW_E_NOT_CONNECTED;
    peer->AddRef();
    return S_OK;
}
STDMETHODIMP Pin::ConnectionMediaType(AM_MEDIA_TYPE *mt) { LOG("ConnectionMediaType"); if (!peer) { memset(mt, 0, sizeof *mt); return VFW_E_NOT_CONNECTED; } the_type(mt); return S_OK; }
STDMETHODIMP Pin::QueryPinInfo(PIN_INFO *i) { LOG("QueryPinInfo"); i->pFilter = f; f->AddRef(); i->dir = f->renderer ? PINDIR_INPUT : PINDIR_OUTPUT; wcscpy(i->achName, f->renderer ? L"In" : L"Out"); return S_OK; }
STDMETHODIMP Pin::QueryDirection(PIN_DIRECTION *d) { LOG("QueryDirection"); *d = f->renderer ? PINDIR_INPUT : PINDIR_OUTPUT; return S_OK; }
STDMETHODIMP Pin::QueryId(LPWSTR *id) { LOG("QueryId"); *id = (LPWSTR)CoTaskMemAlloc(8); wcscpy(*id, L"1"); return S_OK; }
STDMETHODIMP Seek::QueryInterface(REFIID iid, void **out) { return f->QueryInterface(iid, out); }
STDMETHODIMP_(ULONG) Seek::AddRef() { return f->AddRef(); }
STDMETHODIMP_(ULONG) Seek::Release() { return f->Release(); }
STDMETHODIMP Clock::QueryInterface(REFIID iid, void **out) { return f->QueryInterface(iid, out); }
STDMETHODIMP_(ULONG) Clock::AddRef() { return f->AddRef(); }
STDMETHODIMP_(ULONG) Clock::Release() { return f->Release(); }

// ── graph ──

struct Outer : IUnknown {
    LONG refs = 1;
    IUnknown *inner = NULL;
    STDMETHODIMP QueryInterface(REFIID iid, void **out) {
        if (iid == IID_IUnknown) { AddRef(); *out = this; return S_OK; }
        return inner ? inner->QueryInterface(iid, out) : E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() { return InterlockedIncrement(&refs); }
    STDMETHODIMP_(ULONG) Release() { return InterlockedDecrement(&refs); }
};

static void aggregated(const char *what, REFCLSID clsid, REFIID inside) {
    Outer outer;
    IUnknown *inner = (IUnknown *)(ULONG_PTR)0xDEAD;
    HRESULT hr = CoCreateInstance(clsid, &outer, CLSCTX_INPROC_SERVER, inside, (void **)&inner);
    put("%s aggregated as %s hr=%#lx out=%s\n", what, name_of(inside), hr, FAILED(hr) ? (inner ? "kept" : "NULL") : "object");
    hr = CoCreateInstance(clsid, &outer, CLSCTX_INPROC_SERVER, IID_IUnknown, (void **)&inner);
    put("%s aggregated as IUnknown hr=%#lx outer refs=%ld\n", what, hr, outer.refs);
    if (FAILED(hr)) return;
    outer.inner = inner;
    IUnknown *got = NULL, *back = NULL;
    hr = inner->QueryInterface(IID_IUnknown, (void **)&got);
    put("%s inner IUnknown hr=%#lx %s outer refs=%ld\n", what, hr, got == inner ? "inner" : got == &outer ? "outer" : "another", outer.refs);
    if (got) got->Release();
    hr = inner->QueryInterface(inside, (void **)&got);
    put("%s inner %s hr=%#lx outer refs=%ld\n", what, name_of(inside), hr, outer.refs);
    if (SUCCEEDED(hr)) {
        got->QueryInterface(IID_IUnknown, (void **)&back);
        put("%s its IUnknown is %s\n", what, back == &outer ? "outer" : back == inner ? "inner" : "another");
        if (back) back->Release();
        got->Release();
    }
    put("%s inner release=%lu outer refs=%ld\n", what, inner->Release(), outer.refs);
}

static void video_and_audio(const char *when, IUnknown *g) {
    IBasicAudio *ba = NULL;
    IBasicVideo *bv = NULL;
    IVideoWindow *vw = NULL;
    long v = 77;
    g->QueryInterface(IID_IBasicAudio, (void **)&ba);
    g->QueryInterface(IID_IBasicVideo, (void **)&bv);
    g->QueryInterface(IID_IVideoWindow, (void **)&vw);
    HRESULT hr = ba->get_Volume(&v);
    put("%s get_Volume hr=%#lx %ld\n", when, hr, v);
    v = 77;
    put("%s put_Volume hr=%#lx\n", when, ba->put_Volume(-100));
    hr = ba->get_Balance(&v);
    put("%s get_Balance hr=%#lx %ld\n", when, hr, v);
    put("%s put_Balance hr=%#lx\n", when, ba->put_Balance(0));
    v = 77;
    hr = bv->get_VideoWidth(&v);
    put("%s get_VideoWidth hr=%#lx %ld\n", when, hr, v);
    long w = 77, h = 77;
    hr = bv->GetVideoSize(&w, &h);
    put("%s GetVideoSize hr=%#lx %ld %ld\n", when, hr, w, h);
    REFTIME rt = 7;
    hr = bv->get_AvgTimePerFrame(&rt);
    put("%s get_AvgTimePerFrame hr=%#lx %g\n", when, hr, rt);
    put("%s SetDefaultSourcePosition hr=%#lx\n", when, bv->SetDefaultSourcePosition());
    put("%s SetDestinationPosition hr=%#lx\n", when, bv->SetDestinationPosition(0, 0, 10, 10));
    v = 77;
    hr = vw->get_Visible(&v);
    put("%s get_Visible hr=%#lx %ld\n", when, hr, v);
    put("%s put_Visible hr=%#lx\n", when, vw->put_Visible(OAFALSE));
    put("%s put_Owner hr=%#lx\n", when, vw->put_Owner(0));
    put("%s put_WindowStyle hr=%#lx\n", when, vw->put_WindowStyle(WS_CHILD));
    put("%s put_MessageDrain hr=%#lx\n", when, vw->put_MessageDrain(0));
    put("%s SetWindowPosition hr=%#lx\n", when, vw->SetWindowPosition(0, 0, 10, 10));
    put("%s NotifyOwnerMessage hr=%#lx\n", when, vw->NotifyOwnerMessage(0, 0, 0, 0));
    ba->Release();
    bv->Release();
    vw->Release();
}

static void seeking(const char *when, IMediaSeeking *ms) {
    DWORD caps = 0x77;
    HRESULT hr = ms->GetCapabilities(&caps);
    put("%s GetCapabilities hr=%#lx %#lx\n", when, hr, caps);
    caps = AM_SEEKING_CanSeekAbsolute | AM_SEEKING_CanGetDuration;
    hr = ms->CheckCapabilities(&caps);
    put("%s CheckCapabilities hr=%#lx %#lx\n", when, hr, caps);
    put("%s IsFormatSupported media hr=%#lx\n", when, ms->IsFormatSupported(&TIME_FORMAT_MEDIA_TIME));
    put("%s IsFormatSupported frame hr=%#lx\n", when, ms->IsFormatSupported(&TIME_FORMAT_FRAME));
    GUID g = GUID_NULL;
    hr = ms->QueryPreferredFormat(&g);
    put("%s QueryPreferredFormat hr=%#lx %s\n", when, hr, g == TIME_FORMAT_MEDIA_TIME ? "media" : "other");
    g = GUID_NULL;
    hr = ms->GetTimeFormat(&g);
    put("%s GetTimeFormat hr=%#lx %s\n", when, hr, g == TIME_FORMAT_MEDIA_TIME ? "media" : "other");
    put("%s IsUsingTimeFormat media hr=%#lx frame hr=%#lx\n", when, ms->IsUsingTimeFormat(&TIME_FORMAT_MEDIA_TIME), ms->IsUsingTimeFormat(&TIME_FORMAT_FRAME));
    put("%s SetTimeFormat media hr=%#lx\n", when, ms->SetTimeFormat(&TIME_FORMAT_MEDIA_TIME));
    LONGLONG a = 77, b = 77;
    hr = ms->GetDuration(&a);
    put("%s GetDuration hr=%#lx %lld\n", when, hr, a);
    a = 77;
    hr = ms->GetStopPosition(&a);
    put("%s GetStopPosition hr=%#lx %lld\n", when, hr, a);
    a = 77;
    hr = ms->GetCurrentPosition(&a);
    put("%s GetCurrentPosition hr=%#lx %lld\n", when, hr, a);
    a = b = 77;
    hr = ms->GetPositions(&a, &b);
    put("%s GetPositions hr=%#lx %lld %lld\n", when, hr, a, b);
    a = b = 77;
    hr = ms->GetAvailable(&a, &b);
    put("%s GetAvailable hr=%#lx %lld %lld\n", when, hr, a, b);
    double r = 77;
    hr = ms->GetRate(&r);
    put("%s GetRate hr=%#lx %g\n", when, hr, r);
    a = 77;
    hr = ms->GetPreroll(&a);
    put("%s GetPreroll hr=%#lx %lld\n", when, hr, a);
    // (Then the graph works in frames: back to media time.)
    put("%s SetTimeFormat frame hr=%#lx\n", when, ms->SetTimeFormat(&TIME_FORMAT_FRAME));
    put("%s SetTimeFormat back hr=%#lx\n", when, ms->SetTimeFormat(&TIME_FORMAT_MEDIA_TIME));
}

static void state_of(const char *when, IMediaControl *mc, LONG ms) {
    OAFilterState s = 77;
    HRESULT hr = mc->GetState(ms, &s);
    put("%s GetState(%ld) hr=%#lx %ld\n", when, ms, hr, s);
}

static void next_event(const char *when, IMediaEventEx *me, long ms) {
    long code = 77;
    LONG_PTR a = 77, b = 77;
    HRESULT hr = me->GetEvent(&code, &a, &b, ms);
    // (A pointer or a clock's address is not printed.)
    put("%s GetEvent hr=%#lx code=%#lx a=%s b=%s\n", when, hr, code, a == 0 ? "0" : a == 77 ? "77" : a == 5 ? "5" : a == 10 ? "10" : "some", b == 0 ? "0" : b == 77 ? "77" : b == 6 ? "6" : b == 11 ? "11" : "some");
    if (SUCCEEDED(hr)) me->FreeEventParams(code, a, b);
}

static void events(const char *when, IMediaEventEx *me) {
    for (int i = 0; i < 12; i++) {
        long code;
        LONG_PTR a, b;
        HRESULT hr = me->GetEvent(&code, &a, &b, 100);
        if (FAILED(hr)) {
            put("%s no more events hr=%#lx\n", when, hr);
            return;
        }
        put("%s event %#lx a=%s b=%s\n", when, code, a == 0 ? "0" : a == 5 ? "5" : a == 10 ? "10" : "some", b == 0 ? "0" : b == 6 ? "6" : b == 11 ? "11" : "some");
        me->FreeEventParams(code, a, b);
    }
}

static void round_graph() {
    IGraphBuilder *g = NULL;
    HRESULT hr = CoCreateInstance(CLSID_FilterGraph, NULL, CLSCTX_INPROC_SERVER, IID_IGraphBuilder, (void **)&g);
    put("create hr=%#lx\n", hr);
    if (FAILED(hr)) return;
    qi_all("graph", g);
    aggregated("graph", CLSID_FilterGraph, IID_IFilterGraph2);
    IMediaControl *mc = NULL;
    IMediaEventEx *me = NULL;
    IMediaSeeking *ms = NULL;
    IMediaPosition *mp = NULL;
    IMediaFilter *mf = NULL;
    g->QueryInterface(IID_IMediaControl, (void **)&mc);
    g->QueryInterface(IID_IMediaEventEx, (void **)&me);
    g->QueryInterface(IID_IMediaSeeking, (void **)&ms);
    g->QueryInterface(IID_IMediaPosition, (void **)&mp);
    g->QueryInterface(IID_IMediaFilter, (void **)&mf);
    seeking("empty", ms);
    video_and_audio("empty", g);
    double d = 77;
    hr = mp->get_Duration(&d);
    put("empty get_Duration hr=%#lx %g\n", hr, d);
    d = 77;
    hr = mp->get_CurrentPosition(&d);
    put("empty get_CurrentPosition hr=%#lx %g\n", hr, d);
    d = 77;
    hr = mp->get_Rate(&d);
    put("empty get_Rate hr=%#lx %g\n", hr, d);
    LONG can = 77;
    hr = mp->CanSeekForward(&can);
    put("empty CanSeekForward hr=%#lx %ld\n", hr, can);
    IReferenceClock *c = (IReferenceClock *)(ULONG_PTR)0xDEAD;
    hr = mf->GetSyncSource(&c);
    put("empty GetSyncSource hr=%#lx %s\n", hr, c ? "object" : "NULL");
    state_of("empty", mc, 0);
    put("empty Pause hr=%#lx\n", mc->Pause());
    state_of("empty paused", mc, 100);
    put("empty Run hr=%#lx\n", mc->Run());
    state_of("empty running", mc, 100);
    hr = mf->GetSyncSource(&c);
    put("empty running GetSyncSource hr=%#lx %s\n", hr, c ? "object" : "NULL");
    if (c) c->Release();
    next_event("empty running", me, 0);
    next_event("empty running", me, 0);
    put("empty Stop hr=%#lx\n", mc->Stop());
    put("empty StopWhenReady hr=%#lx\n", mc->StopWhenReady());
    state_of("empty stopped", mc, 0);
    long code = 77;
    hr = me->WaitForCompletion(10, &code);
    put("empty stopped WaitForCompletion hr=%#lx %#lx\n", hr, code);
    put("empty Run hr=%#lx\n", mc->Run());
    hr = me->WaitForCompletion(10, &code);
    put("empty running WaitForCompletion hr=%#lx %#lx\n", hr, code);
    mc->Stop();
    events("empty", me);
    long flags = 77;
    hr = me->GetNotifyFlags(&flags);
    put("GetNotifyFlags hr=%#lx %ld\n", hr, flags);
    put("SetNotifyFlags(2) hr=%#lx\n", me->SetNotifyFlags(2));
    put("SetNotifyFlags(1) hr=%#lx\n", me->SetNotifyFlags(1));
    put("SetNotifyFlags(0) hr=%#lx\n", me->SetNotifyFlags(0));
    put("SetNotifyWindow(bad) hr=%#lx\n", me->SetNotifyWindow(0x12345678, WM_USER, 0));
    put("SetNotifyWindow(0) hr=%#lx\n", me->SetNotifyWindow(0, WM_USER, 0));
    put("CancelDefaultHandling(COMPLETE) hr=%#lx\n", me->CancelDefaultHandling(EC_COMPLETE));
    put("CancelDefaultHandling(COMPLETE) again hr=%#lx\n", me->CancelDefaultHandling(EC_COMPLETE));
    put("CancelDefaultHandling(USER) hr=%#lx\n", me->CancelDefaultHandling(EC_USER));
    put("RestoreDefaultHandling(COMPLETE) hr=%#lx\n", me->RestoreDefaultHandling(EC_COMPLETE));
    put("RestoreDefaultHandling(COMPLETE) again hr=%#lx\n", me->RestoreDefaultHandling(EC_COMPLETE));
    IBaseFilter *f = (IBaseFilter *)(ULONG_PTR)0xDEAD;
    hr = g->FindFilterByName(L"nobody", &f);
    put("FindFilterByName nobody hr=%#lx %s\n", hr, !f ? "NULL" : f == (IBaseFilter *)(ULONG_PTR)0xDEAD ? "kept" : "object");
    put("AddFilter(NULL) hr=%#lx\n", g->AddFilter(NULL, L"x"));
    put("RemoveFilter(NULL) hr=%#lx\n", g->RemoveFilter(NULL));
    put("SetDefaultSyncSource hr=%#lx\n", g->SetDefaultSyncSource());
    hr = mf->GetSyncSource(&c);
    put("then GetSyncSource hr=%#lx %s\n", hr, c ? "object" : "NULL");
    if (c) c->Release();
    IEnumFilters *e = NULL;
    hr = g->EnumFilters(&e);
    put("EnumFilters hr=%#lx\n", hr);
    ULONG n = 77;
    f = NULL;
    put("Next hr=%#lx", e->Next(1, &f, &n));
    put(" %lu\n", n);
    e->Release();
    put("Abort hr=%#lx ShouldOperationContinue hr=%#lx\n", g->Abort(), g->ShouldOperationContinue());
    IGraphVersion *gv = NULL;
    if (SUCCEEDED(g->QueryInterface(IID_IGraphVersion, (void **)&gv))) {
        LONG v = 77;
        hr = gv->QueryVersion(&v);
        put("QueryVersion hr=%#lx %ld\n", hr, v);
        gv->Release();
    }
    mf->Release();
    mp->Release();
    ms->Release();
    me->Release();
    mc->Release();
    put("release left=%lu\n", g->Release());
}

// ── play ──

static int g_posted;
static LRESULT CALLBACK notified(HWND w, UINT m, WPARAM a, LPARAM b) {
    if (m == WM_APP) {
        put("  window told wparam=%lld lparam=%lld\n", (long long)a, (long long)b);
        g_posted++;
        return 0;
    }
    return DefWindowProcW(w, m, a, b);
}

static void pump() {
    MSG m;
    for (int i = 0; i < 10; i++) {
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
        Sleep(10);
    }
}

static void list_filters(const char *when, IFilterGraph *g) {
    IEnumFilters *e = NULL;
    g->EnumFilters(&e);
    IBaseFilter *f;
    g_quiet++;
    put("%s filters:", when);
    while (e->Next(1, &f, NULL) == S_OK) {
        FILTER_INFO i;
        f->QueryFilterInfo(&i);
        put(" [%ls]", i.achName);
        if (i.pGraph) i.pGraph->Release();
        f->Release();
    }
    put("\n");
    g_quiet--;
    e->Release();
}

static LONGLONG rounded(LONGLONG t) { return (t + 500000) / 1000000; } // tenths of a second

static void round_play(bool own_clock) {
    IFilterGraph2 *g = NULL;
    HRESULT hr = CoCreateInstance(CLSID_FilterGraph, NULL, CLSCTX_INPROC_SERVER, IID_IFilterGraph2, (void **)&g);
    put("create hr=%#lx\n", hr);
    if (FAILED(hr)) return;
    IMediaControl *mc = NULL;
    IMediaEventEx *me = NULL;
    IMediaSeeking *ms = NULL;
    IMediaEventSink *sink = NULL;
    g->QueryInterface(IID_IMediaControl, (void **)&mc);
    g->QueryInterface(IID_IMediaEventEx, (void **)&me);
    g->QueryInterface(IID_IMediaSeeking, (void **)&ms);
    g->QueryInterface(IID_IMediaEventSink, (void **)&sink);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = notified;
    wc.lpszClassName = L"graph2756";
    RegisterClassW(&wc);
    HWND w = CreateWindowW(L"graph2756", L"", 0, 0, 0, 10, 10, HWND_MESSAGE, NULL, NULL, NULL);
    put("SetNotifyWindow hr=%#lx\n", me->SetNotifyWindow((OAHWND)w, WM_APP, 2756));

    Filter src("src", false), ren("ren", true), other("other", true);
    ren.has_seek = true;
    ren.has_clock = own_clock;
    put("AddFilter src hr=%#lx\n", g->AddFilter(&src, L"Source"));
    put("AddFilter ren hr=%#lx\n", g->AddFilter(&ren, L"Renderer"));
    put("AddFilter same name hr=%#lx\n", g->AddFilter(&other, L"Source"));
    list_filters("three", g);
    put("RemoveFilter other hr=%#lx\n", g->RemoveFilter(&other));
    put("RemoveFilter other again hr=%#lx\n", g->RemoveFilter(&other));
    put("AddFilter no name hr=%#lx\n", g->AddFilter(&other, NULL));
    list_filters("no name", g);
    put("RemoveFilter other hr=%#lx\n", g->RemoveFilter(&other));
    put("AddFilter empty name hr=%#lx\n", g->AddFilter(&other, L""));
    list_filters("empty name", g);
    put("RemoveFilter other hr=%#lx\n", g->RemoveFilter(&other));
    IBaseFilter *found = NULL;
    hr = g->FindFilterByName(L"Renderer", &found);
    put("FindFilterByName hr=%#lx %s\n", hr, found == &ren ? "ren" : "?");
    if (found) found->Release();
    pump();
    events("added", me);

    put("ConnectDirect in out hr=%#lx\n", g->ConnectDirect(&ren.pin, &src.pin, NULL));
    ren.pin.receive = VFW_E_TYPE_NOT_ACCEPTED;
    put("ConnectDirect refused hr=%#lx\n", g->ConnectDirect(&src.pin, &ren.pin, NULL));
    ren.pin.receive = S_OK;
    put("ConnectDirect not in the graph hr=%#lx\n", g->ConnectDirect(&src.pin, &other.pin, NULL));
    if (src.pin.peer) src.pin.Disconnect(), other.pin.Disconnect();
    put("ConnectDirect hr=%#lx\n", g->ConnectDirect(&src.pin, &ren.pin, NULL));
    list_filters("connected", g);
    put("ConnectDirect again hr=%#lx\n", g->ConnectDirect(&src.pin, &ren.pin, NULL));
    put("Reconnect hr=%#lx\n", g->Reconnect(&src.pin));
    pump();
    put("Disconnect src hr=%#lx\n", g->Disconnect(&src.pin));
    put("Disconnect ren hr=%#lx\n", g->Disconnect(&ren.pin));
    put("Disconnect ren again hr=%#lx\n", g->Disconnect(&ren.pin));
    put("Connect hr=%#lx\n", g->Connect(&src.pin, &ren.pin));
    put("Connect again hr=%#lx\n", g->Connect(&src.pin, &ren.pin));
    pump();
    events("connected", me);

    seeking("stopped", ms);
    video_and_audio("stopped", g);
    put("Pause hr=%#lx\n", mc->Pause());
    state_of("paused", mc, 1000);
    put("Pause again hr=%#lx\n", mc->Pause());
    pump();
    events("paused", me);
    put("Run hr=%#lx\n", mc->Run());
    state_of("running", mc, 1000);
    put("Run again hr=%#lx\n", mc->Run());
    Sleep(1000);
    LONGLONG t = 0;
    hr = ms->GetCurrentPosition(&t);
    put("after 1 s GetCurrentPosition hr=%#lx tenths=%lld\n", hr, rounded(t) >= 10 && rounded(t) <= 13 ? 10 : rounded(t));
    LONGLONG to = 20000000;
    put("SetPositions running hr=%#lx\n", ms->SetPositions(&to, AM_SEEKING_AbsolutePositioning, NULL, AM_SEEKING_NoPositioning));
    hr = ms->GetCurrentPosition(&t);
    put("then GetCurrentPosition hr=%#lx tenths=%lld\n", hr, rounded(t));
    put("Pause hr=%#lx\n", mc->Pause());
    hr = ms->GetCurrentPosition(&t);
    put("paused GetCurrentPosition hr=%#lx tenths=%lld\n", hr, rounded(t));
    to = 30000000;
    put("SetPositions paused hr=%#lx\n", ms->SetPositions(&to, AM_SEEKING_AbsolutePositioning, NULL, AM_SEEKING_NoPositioning));
    hr = ms->GetCurrentPosition(&t);
    put("then GetCurrentPosition hr=%#lx %lld\n", hr, t);
    to = 10000000;
    put("SetPositions relative hr=%#lx\n", ms->SetPositions(&to, AM_SEEKING_RelativePositioning, NULL, AM_SEEKING_NoPositioning));
    to = 10000000;
    put("SetPositions returning time hr=%#lx\n", ms->SetPositions(&to, AM_SEEKING_AbsolutePositioning | AM_SEEKING_ReturnTime | AM_SEEKING_SeekToKeyFrame, &to, AM_SEEKING_NoPositioning));
    put("SetRate(2) hr=%#lx\n", ms->SetRate(2.0));
    double r = 0;
    hr = ms->GetRate(&r);
    put("GetRate hr=%#lx %g\n", hr, r);
    put("SetRate(0) hr=%#lx\n", ms->SetRate(0.0));
    put("SetRate(1) hr=%#lx\n", ms->SetRate(1.0));
    put("Run hr=%#lx\n", mc->Run());
    pump();
    events("run", me);

    put("Notify(USER) hr=%#lx\n", sink->Notify(EC_USER, 5, 6));
    pump();
    next_event("user", me, 0);
    put("Notify(COMPLETE) hr=%#lx\n", sink->Notify(EC_COMPLETE, S_OK, (LONG_PTR) static_cast<IBaseFilter *>(&ren)));
    pump();
    long code = 77;
    events("complete", me);
    put("Notify(COMPLETE) twice hr=%#lx\n", sink->Notify(EC_COMPLETE, S_OK, (LONG_PTR) static_cast<IBaseFilter *>(&ren)));
    pump();
    hr = me->WaitForCompletion(100, &code);
    put("WaitForCompletion hr=%#lx %#lx\n", hr, code);
    events("complete twice", me);
    state_of("completed", mc, 0);
    hr = ms->GetCurrentPosition(&t);
    put("completed GetCurrentPosition hr=%#lx tenths=%lld\n", hr, rounded(t));
    put("Stop hr=%#lx\n", mc->Stop());
    state_of("stopped", mc, 1000);
    hr = ms->GetCurrentPosition(&t);
    put("stopped GetCurrentPosition hr=%#lx %lld\n", hr, t);
    to = 0;
    put("SetPositions stopped hr=%#lx\n", ms->SetPositions(&to, AM_SEEKING_AbsolutePositioning, NULL, AM_SEEKING_NoPositioning));
    put("Stop again hr=%#lx\n", mc->Stop());
    put("Run from stopped hr=%#lx\n", mc->Run());
    put("Stop from running hr=%#lx\n", mc->Stop());

    // A renderer that is not ready: Pause S_FALSE, GetState in between.
    ren.pause_answer = S_FALSE;
    ren.state_answer = VFW_S_STATE_INTERMEDIATE;
    put("Pause not ready hr=%#lx\n", mc->Pause());
    g_polled++;
    state_of("not ready", mc, 0);
    state_of("not ready", mc, 100);
    put("Run not ready hr=%#lx\n", mc->Run());
    state_of("run not ready", mc, 100);
    pump();
    put("made ready\n");
    ren.state_answer = S_OK;
    pump();
    state_of("run ready", mc, 1000);
    g_polled--;
    ren.pause_answer = S_OK;
    put("Stop hr=%#lx\n", mc->Stop());

    put("StopWhenReady hr=%#lx\n", mc->StopWhenReady());
    pump();
    state_of("stop when ready", mc, 1000);
    put("CancelDefaultHandling hr=%#lx\n", me->CancelDefaultHandling(EC_COMPLETE));
    mc->Run();
    put("Notify(COMPLETE) not handled hr=%#lx\n", sink->Notify(EC_COMPLETE, S_OK, (LONG_PTR) static_cast<IBaseFilter *>(&ren)));
    pump();
    events("not handled", me);
    put("Notify(PAUSED) hr=%#lx\n", sink->Notify(EC_PAUSED, 0, 0));
    put("Notify(REPAINT) hr=%#lx\n", sink->Notify(EC_REPAINT, 0, 0));
    put("Notify(ACTIVATE) hr=%#lx\n", sink->Notify(EC_ACTIVATE, 5, 6));
    put("Notify(VIDEO_SIZE_CHANGED) hr=%#lx\n", sink->Notify(EC_VIDEO_SIZE_CHANGED, 5, 6));
    put("Notify(WINDOW_DESTROYED) hr=%#lx\n", sink->Notify(EC_WINDOW_DESTROYED, 5, 6));
    put("Notify(NEED_RESTART) hr=%#lx\n", sink->Notify(EC_NEED_RESTART, 0, 0));
    put("Notify(STREAM_ERROR_STOPPED) hr=%#lx\n", sink->Notify(EC_STREAM_ERROR_STOPPED, 5, 6));
    put("Notify(ERRORABORT) hr=%#lx\n", sink->Notify(EC_ERRORABORT, 5, 0));
    pump();
    events("others", me);
    state_of("others", mc, 0);

    put("RemoveFilter ren running hr=%#lx\n", g->RemoveFilter(&ren));
    pump();
    mc->Stop();
    put("AddFilter ren hr=%#lx\n", g->AddFilter(&ren, L"Renderer"));
    put("connected still src=%d ren=%d\n", src.pin.peer != NULL, ren.pin.peer != NULL);
    if (!src.pin.peer) put("ConnectDirect hr=%#lx\n", g->ConnectDirect(&src.pin, &ren.pin, NULL));
    events("removed", me);
    DestroyWindow(w);
    sink->Release();
    ms->Release();
    me->Release();
    mc->Release();
    put("releasing the graph\n");
    put("release left=%lu\n", g->Release());
    put("refs src=%ld ren=%ld other=%ld\n", src.refs, ren.refs, other.refs);
}

// ── two ──

// Two streams of different lengths: what the graph says of both, and when
// it is complete.
static void round_two() {
    IFilterGraph2 *g = NULL;
    HRESULT hr = CoCreateInstance(CLSID_FilterGraph, NULL, CLSCTX_INPROC_SERVER, IID_IFilterGraph2, (void **)&g);
    if (FAILED(hr)) return;
    IMediaControl *mc = NULL;
    IMediaEventEx *me = NULL;
    IMediaSeeking *ms = NULL;
    IMediaPosition *mp = NULL;
    IMediaEventSink *sink = NULL;
    g->QueryInterface(IID_IMediaControl, (void **)&mc);
    g->QueryInterface(IID_IMediaEventEx, (void **)&me);
    g->QueryInterface(IID_IMediaSeeking, (void **)&ms);
    g->QueryInterface(IID_IMediaPosition, (void **)&mp);
    g->QueryInterface(IID_IMediaEventSink, (void **)&sink);
    Filter src("src", false), ren("ren", true), src2("src2", false), ren2("ren2", true);
    ren.has_seek = ren2.has_seek = true;
    ren2.seek.duration = ren2.seek.stop = 70000000;
    g->AddFilter(&src, L"Source");
    g->AddFilter(&ren, L"Renderer");
    g->AddFilter(&src2, L"Source 2");
    g->AddFilter(&ren2, L"Renderer 2");
    g->ConnectDirect(&src.pin, &ren.pin, NULL);
    g->ConnectDirect(&src2.pin, &ren2.pin, NULL);
    list_filters("two", g);
    put("-- two streams\n");
    LONGLONG a = 77, b = 77;
    hr = ms->GetDuration(&a);
    put("GetDuration hr=%#lx %lld\n", hr, a);
    hr = ms->GetPositions(&a, &b);
    put("GetPositions hr=%#lx %lld %lld\n", hr, a, b);
    hr = ms->GetAvailable(&a, &b);
    put("GetAvailable hr=%#lx %lld %lld\n", hr, a, b);
    double d = 0;
    hr = mp->get_Duration(&d);
    put("get_Duration hr=%#lx %g\n", hr, d);
    put("put_CurrentPosition hr=%#lx\n", mp->put_CurrentPosition(1.5));
    hr = mp->get_CurrentPosition(&d);
    put("get_CurrentPosition hr=%#lx %g\n", hr, d);
    hr = mp->get_StopTime(&d);
    put("get_StopTime hr=%#lx %g\n", hr, d);
    LONG can = 77;
    hr = mp->CanSeekForward(&can);
    put("CanSeekForward hr=%#lx %ld\n", hr, can);
    a = 0;
    put("SetPositions hr=%#lx\n", ms->SetPositions(&a, AM_SEEKING_AbsolutePositioning, NULL, 0));
    put("Run hr=%#lx\n", mc->Run());
    put("Notify(COMPLETE) ren hr=%#lx\n", sink->Notify(EC_COMPLETE, S_OK, (LONG_PTR) static_cast<IBaseFilter *>(&ren)));
    pump();
    events("one of two", me);
    long code = 77;
    hr = me->WaitForCompletion(100, &code);
    put("one of two WaitForCompletion hr=%#lx %#lx\n", hr, code);
    put("Notify(COMPLETE) ren2 hr=%#lx\n", sink->Notify(EC_COMPLETE, S_OK, (LONG_PTR) static_cast<IBaseFilter *>(&ren2)));
    hr = me->WaitForCompletion(100, &code);
    put("both WaitForCompletion hr=%#lx %#lx\n", hr, code);
    events("both", me);
    put("-- sought after the end\n");
    a = 10000000;
    put("SetPositions hr=%#lx\n", ms->SetPositions(&a, AM_SEEKING_AbsolutePositioning, NULL, 0));
    put("Notify(COMPLETE) ren hr=%#lx\n", sink->Notify(EC_COMPLETE, S_OK, (LONG_PTR) static_cast<IBaseFilter *>(&ren)));
    put("Notify(COMPLETE) ren2 hr=%#lx\n", sink->Notify(EC_COMPLETE, S_OK, (LONG_PTR) static_cast<IBaseFilter *>(&ren2)));
    events("sought", me);
    put("-- paused and run after the end\n");
    mc->Pause();
    mc->Run();
    put("Notify(COMPLETE) ren hr=%#lx\n", sink->Notify(EC_COMPLETE, S_OK, (LONG_PTR) static_cast<IBaseFilter *>(&ren)));
    put("Notify(COMPLETE) ren2 hr=%#lx\n", sink->Notify(EC_COMPLETE, S_OK, (LONG_PTR) static_cast<IBaseFilter *>(&ren2)));
    events("paused and run", me);
    HANDLE h = NULL;
    hr = me->GetEventHandle((OAEVENT *)&h);
    put("GetEventHandle hr=%#lx signalled=%d", hr, WaitForSingleObject(h, 0) == 0);
    sink->Notify(EC_USER, 5, 6);
    put(" with an event=%d", WaitForSingleObject(h, 0) == 0);
    next_event("\nuser", me, 0);
    put("after it=%d\n", WaitForSingleObject(h, 0) == 0);
    mc->Stop();
    sink->Release();
    mp->Release();
    ms->Release();
    me->Release();
    mc->Release();
    put("release left=%lu\n", g->Release());
    // An allocator with no buffers or no size, committed.
    IMemAllocator *m = NULL;
    CoCreateInstance(CLSID_MemoryAllocator, NULL, CLSCTX_INPROC_SERVER, IID_IMemAllocator, (void **)&m);
    properties("allocator", m, 0, 100, 1, 0);
    put("Commit no buffers hr=%#lx\n", m->Commit());
    m->Decommit();
    properties("allocator", m, 2, 0, 1, 0);
    put("Commit no size hr=%#lx\n", m->Commit());
    m->Decommit();
    m->Release();
}

// ── alloc ──

static void properties(const char *what, IMemAllocator *a, long count, long bytes, long align, long prefix) {
    ALLOCATOR_PROPERTIES want = {count, bytes, align, prefix}, got = {77, 77, 77, 77};
    HRESULT hr = a->SetProperties(&want, &got);
    put("%s SetProperties(%ld %ld %ld %ld) hr=%#lx %ld %ld %ld %ld\n", what, count, bytes, align, prefix, hr, got.cBuffers, got.cbBuffer, got.cbAlign, got.cbPrefix);
}

static DWORD WINAPI releases(void *p) {
    Sleep(200);
    ((IMediaSample *)p)->Release();
    return 0;
}

static DWORD WINAPI decommits(void *p) {
    Sleep(200);
    ((IMemAllocator *)p)->Decommit();
    return 0;
}

static void round_alloc() {
    IMemAllocator *a = NULL;
    HRESULT hr = CoCreateInstance(CLSID_MemoryAllocator, NULL, CLSCTX_INPROC_SERVER, IID_IMemAllocator, (void **)&a);
    put("create hr=%#lx\n", hr);
    if (FAILED(hr)) return;
    qi_all("allocator", a);
    aggregated("allocator", CLSID_MemoryAllocator, IID_IMemAllocator);
    ALLOCATOR_PROPERTIES p = {77, 77, 77, 77};
    hr = a->GetProperties(&p);
    put("new GetProperties hr=%#lx %ld %ld %ld %ld\n", hr, p.cBuffers, p.cbBuffer, p.cbAlign, p.cbPrefix);
    IMediaSample *s = NULL, *s2 = NULL, *s3 = NULL;
    put("new GetBuffer hr=%#lx\n", a->GetBuffer(&s, NULL, NULL, 0));
    put("new Commit hr=%#lx\n", a->Commit());
    put("new Decommit hr=%#lx\n", a->Decommit());
    properties("new", a, 2, 100, 0, 0);
    properties("new", a, 2, 100, 3, 0);
    properties("new", a, 0, 100, 1, 0);
    properties("new", a, 2, 0, 1, 0);
    properties("new", a, -1, 100, 1, 0);
    properties("new", a, 2, 100, 1, 8);
    properties("new", a, 2, 100, 16, 8);
    properties("new", a, 2, 100, 1, 0);
    put("Commit hr=%#lx\n", a->Commit());
    put("Commit again hr=%#lx\n", a->Commit());
    properties("committed", a, 3, 100, 1, 0);
    put("GetBuffer hr=%#lx\n", a->GetBuffer(&s, NULL, NULL, 0));
    properties("buffers out", a, 3, 100, 1, 0);
    qi_all("sample", s);
    BYTE *b = NULL, *b2 = NULL;
    hr = s->GetPointer(&b);
    put("GetPointer hr=%#lx %s\n", hr, b ? "some" : "NULL");
    put("GetSize %ld\n", s->GetSize());
    REFERENCE_TIME t1 = 77, t2 = 77;
    hr = s->GetTime(&t1, &t2);
    put("GetTime hr=%#lx %lld %lld\n", hr, t1, t2);
    hr = s->GetMediaTime(&t1, &t2);
    put("GetMediaTime hr=%#lx %lld %lld\n", hr, t1, t2);
    put("IsSyncPoint hr=%#lx IsPreroll hr=%#lx IsDiscontinuity hr=%#lx\n", s->IsSyncPoint(), s->IsPreroll(), s->IsDiscontinuity());
    put("GetActualDataLength %ld\n", s->GetActualDataLength());
    put("SetActualDataLength(101) hr=%#lx\n", s->SetActualDataLength(101));
    put("SetActualDataLength(10) hr=%#lx\n", s->SetActualDataLength(10));
    put("GetActualDataLength %ld\n", s->GetActualDataLength());
    AM_MEDIA_TYPE *mt = (AM_MEDIA_TYPE *)(ULONG_PTR)0xDEAD;
    hr = s->GetMediaType(&mt);
    put("GetMediaType hr=%#lx %s\n", hr, !mt ? "NULL" : "some");
    t1 = 1000, t2 = 2000;
    put("SetTime start only hr=%#lx\n", s->SetTime(&t1, NULL));
    hr = s->GetTime(&t1, &t2);
    put("GetTime hr=%#lx %lld %lld\n", hr, t1, t2);
    t1 = 1000, t2 = 2000;
    put("SetTime hr=%#lx SetMediaTime hr=%#lx\n", s->SetTime(&t1, &t2), s->SetMediaTime(&t1, &t2));
    put("SetSyncPoint hr=%#lx SetDiscontinuity hr=%#lx SetPreroll hr=%#lx\n", s->SetSyncPoint(TRUE), s->SetDiscontinuity(TRUE), s->SetPreroll(TRUE));
    AM_MEDIA_TYPE type;
    the_type(&type);
    put("SetMediaType hr=%#lx\n", s->SetMediaType(&type));
    IMediaSample2 *m2 = NULL;
    if (SUCCEEDED(s->QueryInterface(IID_IMediaSample2, (void **)&m2))) {
        AM_SAMPLE2_PROPERTIES q;
        memset(&q, 0xCC, sizeof q);
        hr = m2->GetProperties(sizeof q, (BYTE *)&q);
        put("sample GetProperties hr=%#lx cbData=%lu(of %u) type=%lu flags=%#lx actual=%ld start=%lld stop=%lld stream=%lu media=%s buffer=%s cb=%ld\n", hr, q.cbData, (unsigned)sizeof q, q.dwTypeSpecificFlags, q.dwSampleFlags, q.lActual, q.tStart, q.tStop, q.dwStreamId, q.pMediaType ? "some" : "NULL", q.pbBuffer == b ? "same" : "other", q.cbBuffer);
        memset(&q, 0xCC, sizeof q);
        hr = m2->GetProperties(16, (BYTE *)&q);
        put("sample GetProperties(16) hr=%#lx cbData=%lu actual=%ld start=%s\n", hr, q.cbData, q.lActual, q.tStart == 1000 ? "written" : "kept");
        put("sample GetProperties(0) hr=%#lx\n", m2->GetProperties(0, (BYTE *)&q));
        m2->GetProperties(sizeof q, (BYTE *)&q);
        q.dwSampleFlags = AM_SAMPLE_SPLICEPOINT;
        q.lActual = 20;
        q.pMediaType = NULL;
        hr = m2->SetProperties(sizeof q, (const BYTE *)&q);
        put("sample SetProperties hr=%#lx\n", hr);
        put("then IsSyncPoint hr=%#lx IsPreroll hr=%#lx actual=%ld GetTime hr=%#lx\n", s->IsSyncPoint(), s->IsPreroll(), s->GetActualDataLength(), s->GetTime(&t1, &t2));
        q.lActual = 2000;
        put("sample SetProperties(actual 2000) hr=%#lx\n", m2->SetProperties(sizeof q, (const BYTE *)&q));
        q.lActual = 20;
        q.cbBuffer = 50;
        put("sample SetProperties(buffer 50) hr=%#lx\n", m2->SetProperties(sizeof q, (const BYTE *)&q));
        m2->Release();
    }
    put("GetBuffer second hr=%#lx\n", a->GetBuffer(&s2, NULL, NULL, 0));
    s2->GetPointer(&b2);
    put("the second's buffer is %s bytes off, aligned 16: %d\n", b2 - b == 100 ? "100" : b2 - b == 112 ? "112" : b2 - b == 128 ? "128" : "other", ((ULONG_PTR)b & 15) == 0);
    s3 = (IMediaSample *)(ULONG_PTR)0xDEAD;
    hr = a->GetBuffer(&s3, NULL, NULL, AM_GBF_NOWAIT);
    put("GetBuffer third no wait hr=%#lx %s\n", hr, !s3 ? "NULL" : "kept");
    HANDLE th = CreateThread(NULL, 0, releases, s2, 0, NULL);
    DWORD at = GetTickCount();
    hr = a->GetBuffer(&s3, NULL, NULL, 0);
    put("GetBuffer waited hr=%#lx waited=%d the same sample=%d\n", hr, GetTickCount() - at >= 100, s3 == s2);
    WaitForSingleObject(th, INFINITE);
    CloseHandle(th);
    th = CreateThread(NULL, 0, decommits, a, 0, NULL);
    at = GetTickCount();
    s2 = (IMediaSample *)(ULONG_PTR)0xDEAD;
    hr = a->GetBuffer(&s2, NULL, NULL, 0);
    put("GetBuffer decommitted hr=%#lx waited=%d %s\n", hr, GetTickCount() - at >= 100, !s2 ? "NULL" : "kept");
    WaitForSingleObject(th, INFINITE);
    CloseHandle(th);
    properties("decommitted, buffers out", a, 3, 100, 1, 0);
    put("release sample=%lu\n", s->Release());
    put("release sample=%lu\n", s3->Release());
    properties("decommitted", a, 3, 100, 1, 0);
    put("Commit hr=%#lx\n", a->Commit());
    hr = a->GetBuffer(&s, NULL, NULL, 0);
    put("GetBuffer hr=%#lx actual=%ld GetTime hr=%#lx IsSyncPoint hr=%#lx IsDiscontinuity hr=%#lx\n", hr, s->GetActualDataLength(), s->GetTime(&t1, &t2), s->IsSyncPoint(), s->IsDiscontinuity());
    IMemAllocatorCallbackTemp *cb = NULL;
    if (SUCCEEDED(a->QueryInterface(IID_IMemAllocatorCallbackTemp, (void **)&cb))) {
        LONG free_count = 77;
        hr = cb->GetFreeCount(&free_count);
        put("GetFreeCount hr=%#lx %ld\n", hr, free_count);
        cb->Release();
    }
    put("allocator release=%lu\n", a->Release());
    put("sample release=%lu\n", s->Release());
}

// ── clock ──

static void round_clock() {
    IReferenceClock *c = NULL;
    HRESULT hr = CoCreateInstance(CLSID_SystemClock, NULL, CLSCTX_INPROC_SERVER, IID_IReferenceClock, (void **)&c);
    put("create hr=%#lx\n", hr);
    if (FAILED(hr)) return;
    qi_all("clock", c);
    aggregated("clock", CLSID_SystemClock, IID_IReferenceClock);
    REFERENCE_TIME t = 0, t2 = 0;
    hr = c->GetTime(&t);
    put("GetTime hr=%#lx\n", hr);
    // (Is it the performance counter's, timeGetTime's or the system time?)
    LARGE_INTEGER q, f;
    QueryPerformanceCounter(&q);
    QueryPerformanceFrequency(&f);
    c->GetTime(&t);
    LONGLONG perf = (LONGLONG)((double)q.QuadPart * 1e7 / (double)f.QuadPart);
    LONGLONG ticks = (LONGLONG)GetTickCount64() * 10000;
    FILETIME ft;
    GetSystemTimeAsFileTime(&ft);
    LONGLONG file = ((LONGLONG)ft.dwHighDateTime << 32) | ft.dwLowDateTime;
    put("GetTime is within 50 ms of: performance counter=%d tick count=%d file time=%d\n", llabs(t - perf) < 500000, llabs(t - ticks) < 500000, llabs(t - file) < 500000);
    Sleep(500);
    c->GetTime(&t2);
    put("after 500 ms tenths=%lld\n", rounded(t2 - t));
    hr = c->GetTime(&t);
    put("GetTime twice at once: %s\n", hr == S_OK || hr == S_FALSE ? "S_OK or S_FALSE" : "failed");
    HANDLE e = CreateEventW(NULL, FALSE, FALSE, NULL);
    DWORD_PTR id = 0;
    c->GetTime(&t);
    DWORD at = GetTickCount();
    hr = c->AdviseTime(t, 3000000, (HEVENT)e, &id);
    put("AdviseTime +300 ms hr=%#lx id=%s\n", hr, id ? "some" : "0");
    DWORD r = WaitForSingleObject(e, 2000);
    DWORD took = GetTickCount() - at;
    put("signalled=%d in 270..400 ms=%d\n", r == 0, took >= 270 && took <= 400);
    put("Unadvise after hr=%#lx\n", c->Unadvise(id));
    hr = c->AdviseTime(t, 0, (HEVENT)e, &id);
    put("AdviseTime past hr=%#lx\n", hr);
    put("signalled=%d\n", WaitForSingleObject(e, 500) == 0);
    hr = c->AdviseTime(0, 0, (HEVENT)e, &id);
    put("AdviseTime 0 hr=%#lx signalled=%d\n", hr, WaitForSingleObject(e, 100) == 0);
    hr = c->AdviseTime(-1, 0, (HEVENT)e, &id);
    put("AdviseTime -1 hr=%#lx signalled=%d\n", hr, WaitForSingleObject(e, 100) == 0);
    hr = c->AdviseTime(MAXLONGLONG, 0, (HEVENT)e, &id);
    put("AdviseTime most hr=%#lx signalled=%d\n", hr, WaitForSingleObject(e, 100) == 0);
    put("AdviseTime no id hr=%#lx\n", c->AdviseTime(t, 0, (HEVENT)e, NULL));
    c->GetTime(&t);
    hr = c->AdviseTime(t, 3000000, (HEVENT)e, &id);
    put("AdviseTime hr=%#lx Unadvise hr=%#lx", hr, c->Unadvise(id));
    put(" signalled=%d\n", WaitForSingleObject(e, 600) == 0);
    put("Unadvise again hr=%#lx Unadvise(0) hr=%#lx\n", c->Unadvise(id), c->Unadvise(0));
    HANDLE s = CreateSemaphoreW(NULL, 0, 100, NULL);
    c->GetTime(&t);
    hr = c->AdvisePeriodic(t + 1000000, 1000000, (HSEMAPHORE)s, &id);
    put("AdvisePeriodic hr=%#lx\n", hr);
    int n = 0;
    at = GetTickCount();
    while (GetTickCount() - at < 1050)
        if (WaitForSingleObject(s, 20) == 0) n++;
    put("in 1050 ms about ten=%d\n", n >= 8 && n <= 11);
    put("Unadvise hr=%#lx\n", c->Unadvise(id));
    put("AdvisePeriodic start 0 hr=%#lx\n", c->AdvisePeriodic(0, 1000000, (HSEMAPHORE)s, &id));
    put("AdvisePeriodic period 0 hr=%#lx\n", c->AdvisePeriodic(t, 0, (HSEMAPHORE)s, &id));
    put("release=%lu\n", c->Release());
}

// ── mapper ──

static void round_mapper() {
    IFilterMapper2 *m = NULL;
    HRESULT hr = CoCreateInstance(CLSID_Mapper2, NULL, CLSCTX_INPROC_SERVER, IID_IFilterMapper2, (void **)&m);
    put("create hr=%#lx\n", hr);
    if (FAILED(hr)) return;
    qi_all("mapper", m);
    aggregated("mapper", CLSID_Mapper2, IID_IFilterMapper2);
    GUID types[2] = {TYPE_NOBODY, TYPE_NOBODY};
    IEnumMoniker *e = (IEnumMoniker *)(ULONG_PTR)0xDEAD;
    hr = m->EnumMatchingFilters(&e, 0, TRUE, MERIT_DO_NOT_USE + 1, TRUE, 1, types, NULL, NULL, FALSE, FALSE, 0, NULL, NULL, NULL);
    put("EnumMatchingFilters nobody exact hr=%#lx %s\n", hr, !e ? "NULL" : e == (IEnumMoniker *)(ULONG_PTR)0xDEAD ? "kept" : "object");
    if (SUCCEEDED(hr) && e) {
        IMoniker *k = (IMoniker *)(ULONG_PTR)0xDEAD;
        ULONG n = 77;
        hr = e->Next(1, &k, &n);
        put("Next hr=%#lx %s %lu\n", hr, !k ? "NULL" : k == (IMoniker *)(ULONG_PTR)0xDEAD ? "kept" : "object", n);
        put("Reset hr=%#lx Skip hr=%#lx\n", e->Reset(), e->Skip(1));
        IEnumMoniker *c = NULL;
        hr = e->Clone(&c);
        put("Clone hr=%#lx %s\n", hr, c ? "object" : "NULL");
        if (c) c->Release();
        e->Release();
    }
    put("EnumMatchingFilters no out hr=%#lx\n", m->EnumMatchingFilters(NULL, 0, TRUE, MERIT_DO_NOT_USE + 1, TRUE, 1, types, NULL, NULL, FALSE, FALSE, 0, NULL, NULL, NULL));
    put("UnregisterFilter nobody hr=%#lx\n", m->UnregisterFilter(NULL, NULL, TYPE_NOBODY));
    put("release=%lu\n", m->Release());
}

// ── pass ──

static void round_pass() {
    IUnknown *u = NULL;
    HRESULT hr = CoCreateInstance(CLSID_Thru, NULL, CLSCTX_INPROC_SERVER, IID_IUnknown, (void **)&u);
    put("create hr=%#lx\n", hr);
    if (FAILED(hr)) return;
    qi_all("pass", u);
    aggregated("pass", CLSID_Thru, IID_ISeekingPassThru);
    ISeekingPassThru *p = NULL;
    u->QueryInterface(IID_ISeekingPassThru, (void **)&p);
    Filter src("src", false), ren("ren", true);
    src.has_seek = true;
    put("Init hr=%#lx\n", p->Init(FALSE, &ren.pin));
    qi_all("pass init", u);
    put("Init again hr=%#lx\n", p->Init(FALSE, &ren.pin));
    IMediaSeeking *ms = NULL;
    u->QueryInterface(IID_IMediaSeeking, (void **)&ms);
    if (!ms) return;
    seeking("not connected", ms);
    LONGLONG to = 10000000;
    put("not connected SetPositions hr=%#lx\n", ms->SetPositions(&to, 1, NULL, 0));
    g_quiet++;
    src.pin.Connect(&ren.pin, NULL);
    g_quiet--;
    seeking("connected", ms);
    put("connected SetPositions hr=%#lx\n", ms->SetPositions(&to, 1, NULL, 0));
    put("connected SetRate hr=%#lx\n", ms->SetRate(1.0));
    src.has_seek = false;
    seeking("no seeking there", ms);
    ms->Release();
    p->Release();
    put("release=%lu\n", u->Release());
    put("refs src=%ld ren=%ld\n", src.refs, ren.refs);
}

int main(int argc, char **argv) {
    g_main = GetCurrentThreadId();
    InitializeCriticalSection(&g_print);
    const char *round = argc > 1 ? argv[1] : "graph";
    CoInitializeEx(NULL, argc > 2 && !strcmp(argv[2], "mta") ? COINIT_MULTITHREADED : COINIT_APARTMENTTHREADED);
    if (!strcmp(round, "graph")) round_graph();
    if (!strcmp(round, "play")) round_play(false);
    if (!strcmp(round, "playclock")) round_play(true);
    if (!strcmp(round, "two")) round_two();
    if (!strcmp(round, "alloc")) round_alloc();
    if (!strcmp(round, "clock")) round_clock();
    if (!strcmp(round, "mapper")) round_mapper();
    if (!strcmp(round, "pass")) round_pass();
    put("done\n");
    return 0;
}
