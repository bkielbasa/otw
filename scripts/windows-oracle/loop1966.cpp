// WASAPI loopback capture and the DirectShow system device enumerator
// (#1966, #1971), as OBS Studio uses them: its desktop audio source opens
// the default render endpoint with AUDCLNT_STREAMFLAGS_LOOPBACK, and its
// video and audio capture sources list devices through
// CLSID_SystemDeviceEnum.
//
// Rounds (the first argument):
//   dshow  CoCreateInstance(CLSID_SystemDeviceEnum): its interfaces, and
//          CreateClassEnumerator's answer, out pointer and device count for
//          the video input, audio input and audio renderer categories, a
//          category no one registered and GUID_NULL; a NULL out pointer.
//   loop   On the default render endpoint: GetMixFormat, Initialize with
//          LOOPBACK (several formats, durations, flags; on the capture
//          endpoint too), the services; then, nothing playing, what the
//          capture client hands out for half a second (polled, then
//          event-driven); then, a 1 kHz tone playing on the same endpoint,
//          what it hands out (packet sizes, flags, positions, the tone's
//          peak, at the endpoint's volume 1.0 and 0.5, and muted); then
//          after the tone stopped.
//
// Timing-dependent numbers (how many packets in a given time) are printed
// as summaries: whether there were any, their sizes, their flags.
//
//     cl /nologo /EHsc loop1966.cpp ole32.lib oleaut32.lib strmiids.lib
//     loop1966.exe dshow
//     loop1966.exe loop
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <initguid.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <endpointvolume.h>
#include <audiopolicy.h>
#include <dshow.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

// (The MIDL interfaces' IIDs are not in a library: their uuids.)
#define IID_IMMDeviceEnumerator __uuidof(IMMDeviceEnumerator)
#define IID_IAudioClient __uuidof(IAudioClient)
#define IID_IAudioRenderClient __uuidof(IAudioRenderClient)
#define IID_IAudioCaptureClient __uuidof(IAudioCaptureClient)
#define IID_IAudioClock __uuidof(IAudioClock)
#define IID_IAudioStreamVolume __uuidof(IAudioStreamVolume)
#define IID_IAudioEndpointVolume __uuidof(IAudioEndpointVolume)

static void put(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    fflush(stdout);
}

static void print_format(const char *what, const WAVEFORMATEX *f) {
    if (!f) {
        put("%s NULL\n", what);
        return;
    }
    put("%s tag=%#x channels=%u rate=%lu bytes/s=%lu align=%u bits=%u cb=%u", what, f->wFormatTag, f->nChannels, f->nSamplesPerSec,
        f->nAvgBytesPerSec, f->nBlockAlign, f->wBitsPerSample, f->cbSize);
    if (f->wFormatTag == WAVE_FORMAT_EXTENSIBLE && f->cbSize >= 22) {
        const WAVEFORMATEXTENSIBLE *x = (const WAVEFORMATEXTENSIBLE *)f;
        put(" valid=%u mask=%#lx sub=%08lx-%04x", x->Samples.wValidBitsPerSample, x->dwChannelMask, x->SubFormat.Data1, x->SubFormat.Data2);
    }
    put("\n");
}

// ── dshow ──

DEFINE_GUID(CATEGORY_NOBODY, 0x1966abcd, 0x1971, 0x4d2e, 0x9a, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07);

static void dshow_category(ICreateDevEnum *e, const char *name, REFCLSID category, DWORD flags) {
    IEnumMoniker *list = (IEnumMoniker *)(ULONG_PTR)0xDEADBEEF;
    HRESULT hr = e->CreateClassEnumerator(category, &list, flags);
    int count = -1;
    if (hr == S_OK && list && list != (IEnumMoniker *)(ULONG_PTR)0xDEADBEEF) {
        count = 0;
        IMoniker *m = NULL;
        ULONG got = 0;
        while (list->Next(1, &m, &got) == S_OK) {
            count++;
            m->Release();
        }
        list->Release();
        put("dshow %s flags=%lu hr=%#lx out=object devices=%s\n", name, flags, hr, count ? "some" : "0");
    } else {
        put("dshow %s flags=%lu hr=%#lx out=%s\n", name, flags, hr,
            list == NULL ? "NULL" : list == (IEnumMoniker *)(ULONG_PTR)0xDEADBEEF ? "untouched" : "object");
    }
}

static int dshow() {
    CoInitializeEx(NULL, COINIT_MULTITHREADED);
    ICreateDevEnum *e = NULL;
    HRESULT hr = CoCreateInstance(CLSID_SystemDeviceEnum, NULL, CLSCTX_INPROC_SERVER, IID_ICreateDevEnum, (void **)&e);
    put("dshow create hr=%#lx object=%s\n", hr, e ? "yes" : "no");
    if (!e)
        return 1;
    struct {
        const char *name;
        const IID *iid;
    } faces[] = {
        {"IUnknown", &IID_IUnknown},
        {"ICreateDevEnum", &IID_ICreateDevEnum},
        {"IClassFactory", &IID_IClassFactory},
        {"IDispatch", &IID_IDispatch},
        {"IEnumMoniker", &IID_IEnumMoniker},
    };
    for (auto &f : faces) {
        void *p = (void *)(ULONG_PTR)0xDEADBEEF;
        hr = e->QueryInterface(*f.iid, &p);
        put("dshow qi %s hr=%#lx out=%s\n", f.name, hr, p == NULL ? "NULL" : p == (void *)(ULONG_PTR)0xDEADBEEF ? "untouched" : "object");
        if (hr == S_OK && p)
            ((IUnknown *)p)->Release();
    }
    dshow_category(e, "video-input", CLSID_VideoInputDeviceCategory, 0);
    dshow_category(e, "audio-input", CLSID_AudioInputDeviceCategory, 0);
    dshow_category(e, "audio-renderer", CLSID_AudioRendererCategory, 0);
    dshow_category(e, "nobody", CATEGORY_NOBODY, 0);
    dshow_category(e, "null-guid", GUID_NULL, 0);
    dshow_category(e, "video-input", CLSID_VideoInputDeviceCategory, CDEF_DEVMON_PNP_DEVICE);
    hr = e->CreateClassEnumerator(CLSID_VideoInputDeviceCategory, NULL, 0);
    put("dshow video-input null-out hr=%#lx\n", hr);
    // A second object: the same pointer or another one.
    ICreateDevEnum *e2 = NULL;
    CoCreateInstance(CLSID_SystemDeviceEnum, NULL, CLSCTX_INPROC_SERVER, IID_ICreateDevEnum, (void **)&e2);
    put("dshow second-object %s\n", e2 == e ? "same" : e2 ? "another" : "none");
    if (e2)
        e2->Release();
    ULONG left = e->Release();
    put("dshow release left=%lu\n", left);
    return 0;
}

// ── loop ──

static IMMDevice *default_device(IMMDeviceEnumerator *en, EDataFlow flow) {
    IMMDevice *d = NULL;
    HRESULT hr = en->GetDefaultAudioEndpoint(flow, eConsole, &d);
    put("loop default %s hr=%#lx\n", flow == eRender ? "render" : "capture", hr);
    return d;
}

static IAudioClient *client_of(IMMDevice *d) {
    IAudioClient *c = NULL;
    d->Activate(IID_IAudioClient, CLSCTX_ALL, NULL, (void **)&c);
    return c;
}

// (Printed at once: round 1 kept the text in one static buffer and
// printed four in one printf, so all four showed the same answer.)
static void service_result(IAudioClient *c, const char *name, REFIID iid) {
    void *p = (void *)(ULONG_PTR)0xDEADBEEF;
    HRESULT hr = c->GetService(iid, &p);
    put(" %s=%#lx/%s", name, hr, p == NULL ? "NULL" : p == (void *)(ULONG_PTR)0xDEADBEEF ? "untouched" : "object");
    if (hr == S_OK && p)
        ((IUnknown *)p)->Release();
}

// One Initialize on a fresh client: its answer and, when it took, what it says.
static void try_initialize(IMMDevice *d, const char *name, DWORD flags, REFERENCE_TIME duration, const WAVEFORMATEX *format) {
    IAudioClient *c = client_of(d);
    if (!c) {
        put("loop init %s activate failed\n", name);
        return;
    }
    HRESULT hr = c->Initialize(AUDCLNT_SHAREMODE_SHARED, flags, duration, 0, format, NULL);
    put("loop init %s flags=%#lx duration=%lld hr=%#lx", name, flags, duration, hr);
    if (hr == S_OK) {
        UINT32 frames = 0;
        REFERENCE_TIME latency = 0;
        c->GetBufferSize(&frames);
        c->GetStreamLatency(&latency);
        put(" buffer=%u latency=%lld", frames, latency);
        service_result(c, "capture", IID_IAudioCaptureClient);
        service_result(c, "render", IID_IAudioRenderClient);
        service_result(c, "clock", IID_IAudioClock);
        service_result(c, "volume", IID_IAudioStreamVolume);
        service_result(c, "simplevolume", __uuidof(ISimpleAudioVolume));
        service_result(c, "session", __uuidof(IAudioSessionControl));
        UINT32 padding = 0xFFFFFFFF;
        hr = c->GetCurrentPadding(&padding);
        put(" padding=%#lx/%u", hr, padding);
        if (flags & AUDCLNT_STREAMFLAGS_EVENTCALLBACK) {
            hr = c->Start();
            put(" start-without-event=%#lx", hr);
            c->Stop();
        }
    }
    put("\n");
    c->Release();
}

// What a running loopback client hands out over `ms` milliseconds: the
// packets (sizes, flags), whether the device positions follow on, and the
// largest sample (float mix format).
struct Seen {
    int packets = 0, empty_answers = 0, silent = 0, discontinuity = 0, timestamp_error = 0;
    UINT32 min_frames = 0xFFFFFFFF, max_frames = 0;
    UINT64 first_position = 0, next_position = 0;
    int gaps = 0;
    float peak = 0;
    int sizes_differ_from_next = 0;
    UINT32 first_flags = 0xFFFFFFFF;
    int events = 0, event_timeouts = 0;
};

static void drain(IAudioCaptureClient *cap, const WAVEFORMATEX *f, Seen &s) {
    for (;;) {
        UINT32 next = 0;
        HRESULT hr = cap->GetNextPacketSize(&next);
        BYTE *data = NULL;
        UINT32 frames = 0;
        DWORD flags = 0;
        UINT64 position = 0, qpc = 0;
        hr = cap->GetBuffer(&data, &frames, &flags, &position, &qpc);
        if (hr == AUDCLNT_S_BUFFER_EMPTY) {
            s.empty_answers++;
            if (next != 0)
                s.sizes_differ_from_next++;
            return;
        }
        if (FAILED(hr)) {
            put("loop getbuffer hr=%#lx\n", hr);
            return;
        }
        if (next != frames)
            s.sizes_differ_from_next++;
        if (s.packets == 0) {
            s.first_position = position;
            s.first_flags = flags;
        } else if (position != s.next_position) {
            s.gaps++;
        }
        s.next_position = position + frames;
        s.packets++;
        if (frames < s.min_frames)
            s.min_frames = frames;
        if (frames > s.max_frames)
            s.max_frames = frames;
        if (flags & AUDCLNT_BUFFERFLAGS_SILENT)
            s.silent++;
        if (flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY)
            s.discontinuity++;
        if (flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR)
            s.timestamp_error++;
        if (!(flags & AUDCLNT_BUFFERFLAGS_SILENT) && f->wBitsPerSample == 32) {
            const float *x = (const float *)data;
            for (UINT32 i = 0; i < frames * f->nChannels; i++)
                if (fabsf(x[i]) > s.peak)
                    s.peak = fabsf(x[i]);
        }
        cap->ReleaseBuffer(frames);
    }
}

static void report(const char *what, const Seen &s, UINT32 period_frames) {
    put("loop %s packets=%s", what, s.packets ? "some" : "none");
    if (s.packets) {
        put(" min=%u max=%u period=%u all-period=%s silent=%s discontinuity=%s(first=%s) timestamp-error=%d gaps=%d first-position=%s first-flags=%#x",
            s.min_frames, s.max_frames, period_frames, s.min_frames == period_frames && s.max_frames == period_frames ? "yes" : "no",
            s.silent == 0 ? "none" : s.silent == s.packets ? "all" : "some", s.discontinuity ? "some" : "none",
            (s.first_flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY) ? "yes" : "no", s.timestamp_error, s.gaps,
            s.first_position == 0 ? "0" : "not-0", s.first_flags);
        put(" peak=%.2f", s.peak);
    }
    put(" next-size-mismatch=%d empty-answers=%s", s.sizes_differ_from_next, s.empty_answers ? "some" : "none");
    if (s.events || s.event_timeouts)
        put(" events=%s timeouts=%s", s.events ? "some" : "none", s.event_timeouts ? "some" : "none");
    put("\n");
}

struct Tone {
    IAudioClient *client = NULL;
    IAudioRenderClient *render = NULL;
    WAVEFORMATEX *format = NULL;
    UINT32 buffer = 0;
    double phase = 0;
    void fill() {
        UINT32 padding = 0;
        client->GetCurrentPadding(&padding);
        UINT32 n = buffer - padding;
        if (!n)
            return;
        BYTE *data = NULL;
        if (render->GetBuffer(n, &data) != S_OK)
            return;
        float *x = (float *)data;
        for (UINT32 i = 0; i < n; i++) {
            float v = (float)(0.5 * sin(phase));
            phase += 2 * 3.14159265358979 * 1000.0 / format->nSamplesPerSec;
            for (UINT32 ch = 0; ch < format->nChannels; ch++)
                x[i * format->nChannels + ch] = v;
        }
        render->ReleaseBuffer(n, 0);
    }
};

static void capture_for(IAudioCaptureClient *cap, const WAVEFORMATEX *f, Seen &s, int ms, Tone *tone, HANDLE event) {
    DWORD end = GetTickCount() + ms;
    while ((int)(end - GetTickCount()) > 0) {
        if (tone)
            tone->fill();
        if (event) {
            if (WaitForSingleObject(event, 100) == WAIT_OBJECT_0)
                s.events++;
            else
                s.event_timeouts++;
        } else {
            Sleep(10);
        }
        drain(cap, f, s);
    }
}

static int loop() {
    CoInitializeEx(NULL, COINIT_MULTITHREADED);
    IMMDeviceEnumerator *en = NULL;
    HRESULT hr = CoCreateInstance(__uuidof(MMDeviceEnumerator), NULL, CLSCTX_ALL, IID_IMMDeviceEnumerator, (void **)&en);
    put("loop enumerator hr=%#lx\n", hr);
    if (!en)
        return 1;
    IMMDevice *render = default_device(en, eRender);
    IMMDevice *capture = default_device(en, eCapture);
    if (!render) {
        put("loop no render endpoint: nothing more measured\n");
        return 0;
    }
    IAudioClient *probe = client_of(render);
    WAVEFORMATEX *mix = NULL;
    hr = probe->GetMixFormat(&mix);
    put("loop mixformat hr=%#lx\n", hr);
    print_format("loop mix", mix);
    REFERENCE_TIME period = 0, minimum = 0;
    probe->GetDevicePeriod(&period, &minimum);
    put("loop period default=%lld minimum=%lld\n", period, minimum);
    probe->Release();
    UINT32 period_frames = (UINT32)(period * mix->nSamplesPerSec / 10000000);

    // Initialize's answers.
    try_initialize(render, "mix", AUDCLNT_STREAMFLAGS_LOOPBACK, 0, mix);
    try_initialize(render, "mix-200ms", AUDCLNT_STREAMFLAGS_LOOPBACK, 2000000, mix);
    try_initialize(render, "mix-1ms", AUDCLNT_STREAMFLAGS_LOOPBACK, 10000, mix);
    try_initialize(render, "mix-event", AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0, mix);
    try_initialize(render, "mix-nopersist", AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_NOPERSIST, 0, mix);
    WAVEFORMATEX pcm = {WAVE_FORMAT_PCM, 2, 44100, 44100 * 4, 4, 16, 0};
    try_initialize(render, "pcm16-44k", AUDCLNT_STREAMFLAGS_LOOPBACK, 0, &pcm);
    try_initialize(render, "pcm16-44k-autoconvert",
                   AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 0, &pcm);
    WAVEFORMATEX pcm48 = {WAVE_FORMAT_PCM, 2, 48000, 48000 * 4, 4, 16, 0};
    try_initialize(render, "pcm16-48k", AUDCLNT_STREAMFLAGS_LOOPBACK, 0, &pcm48);
    try_initialize(render, "render-plain", 0, 0, mix);
    if (capture)
        try_initialize(capture, "on-capture", AUDCLNT_STREAMFLAGS_LOOPBACK, 0, mix);
    // IsFormatSupported on the render endpoint for the 16-bit format.
    {
        IAudioClient *c = client_of(render);
        WAVEFORMATEX *closest = NULL;
        hr = c->IsFormatSupported(AUDCLNT_SHAREMODE_SHARED, &pcm, &closest);
        put("loop isformatsupported pcm16-44k hr=%#lx closest=%s\n", hr, closest ? "given" : "NULL");
        if (closest)
            CoTaskMemFree(closest);
        c->Release();
    }

    // Nothing playing: polled.
    IAudioClient *lc = client_of(render);
    hr = lc->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 0, 0, mix, NULL);
    IAudioCaptureClient *cap = NULL;
    lc->GetService(IID_IAudioCaptureClient, (void **)&cap);
    UINT32 next = 0xFFFFFFFF;
    hr = cap->GetNextPacketSize(&next);
    put("loop before-start next hr=%#lx size=%u\n", hr, next);
    {
        BYTE *data = (BYTE *)1;
        UINT32 frames = 77;
        DWORD flags = 77;
        hr = cap->GetBuffer(&data, &frames, &flags, NULL, NULL);
        put("loop before-start getbuffer hr=%#lx data=%s frames=%u flags=%lu\n", hr, data ? "set" : "NULL", frames, flags);
        if (hr == S_OK)
            cap->ReleaseBuffer(frames);
    }
    hr = lc->Start();
    put("loop start hr=%#lx\n", hr);
    Seen quiet;
    capture_for(cap, mix, quiet, 600, NULL, NULL);
    report("silence-polled", quiet, period_frames);
    UINT32 padding = 0;
    hr = lc->GetCurrentPadding(&padding);
    put("loop silence padding hr=%#lx zero=%s\n", hr, padding == 0 ? "yes" : "no");
    lc->Stop();
    cap->Release();
    lc->Release();

    // Nothing playing: event-driven.
    lc = client_of(render);
    hr = lc->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0, 0, mix, NULL);
    HANDLE event = CreateEventW(NULL, FALSE, FALSE, NULL);
    hr = lc->SetEventHandle(event);
    put("loop event seteventhandle hr=%#lx\n", hr);
    lc->GetService(IID_IAudioCaptureClient, (void **)&cap);
    lc->Start();
    Seen quiet_event;
    capture_for(cap, mix, quiet_event, 600, NULL, event);
    report("silence-event", quiet_event, period_frames);

    // A tone on the same endpoint, while the event-driven client runs.
    Tone tone;
    tone.client = client_of(render);
    tone.format = mix;
    hr = tone.client->Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 2000000, 0, mix, NULL);
    tone.client->GetBufferSize(&tone.buffer);
    tone.client->GetService(IID_IAudioRenderClient, (void **)&tone.render);
    tone.fill();
    tone.client->Start();
    Seen playing_event;
    capture_for(cap, mix, playing_event, 800, &tone, event);
    report("tone-event", playing_event, period_frames);
    lc->Stop();
    cap->Release();
    lc->Release();

    // The tone, polled, at the endpoint's volume 1.0, 0.5 and muted.
    IAudioEndpointVolume *volume = NULL;
    render->Activate(IID_IAudioEndpointVolume, CLSCTX_ALL, NULL, (void **)&volume);
    float before = 1;
    BOOL was_muted = FALSE;
    if (volume) {
        volume->GetMasterVolumeLevelScalar(&before);
        volume->GetMute(&was_muted);
    }
    struct {
        const char *name;
        float level;
        BOOL mute;
    } levels[] = {{"tone-volume-1.0", 1.0f, FALSE}, {"tone-volume-0.5", 0.5f, FALSE}, {"tone-muted", 1.0f, TRUE}};
    for (auto &l : levels) {
        if (volume) {
            volume->SetMasterVolumeLevelScalar(l.level, NULL);
            volume->SetMute(l.mute, NULL);
        }
        lc = client_of(render);
        lc->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 0, 0, mix, NULL);
        lc->GetService(IID_IAudioCaptureClient, (void **)&cap);
        lc->Start();
        Seen seen;
        capture_for(cap, mix, seen, 600, &tone, NULL);
        report(l.name, seen, period_frames);
        lc->Stop();
        cap->Release();
        lc->Release();
    }
    if (volume) {
        volume->SetMasterVolumeLevelScalar(before, NULL);
        volume->SetMute(was_muted, NULL);
        volume->Release();
    }

    // A loopback client that started while the tone played, after the tone stopped.
    lc = client_of(render);
    lc->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 0, 0, mix, NULL);
    lc->GetService(IID_IAudioCaptureClient, (void **)&cap);
    lc->Start();
    Seen during;
    capture_for(cap, mix, during, 400, &tone, NULL);
    report("tone-before-stop", during, period_frames);
    tone.client->Stop();
    Seen after;
    capture_for(cap, mix, after, 400, NULL, NULL);
    report("after-tone-stopped", after, period_frames);
    Sleep(500);
    Seen later;
    capture_for(cap, mix, later, 400, NULL, NULL);
    report("later-after-tone", later, period_frames);
    lc->Stop();
    cap->Release();
    lc->Release();

    // Round 2: what waits, Stop and Start again, Reset.
    lc = client_of(render);
    lc->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 0, 0, mix, NULL);
    lc->GetService(IID_IAudioCaptureClient, (void **)&cap);
    lc->Start();
    Sleep(15);
    {
        // Wait until two packets or more are held, then compare.
        UINT32 pad = 0, next2 = 0;
        for (int i = 0; i < 50; i++) {
            lc->GetCurrentPadding(&pad);
            if (pad >= 2 * period_frames)
                break;
            Sleep(5);
        }
        cap->GetNextPacketSize(&next2);
        put("loop waiting padding=%s next=%u period=%u\n", pad >= 2 * period_frames ? "two-periods-or-more" : "less", next2, period_frames);
        BYTE *data = NULL;
        UINT32 frames = 0;
        DWORD flags = 0;
        UINT64 pos = 0, qpc = 0;
        hr = cap->GetBuffer(&data, &frames, &flags, &pos, &qpc);
        HRESULT again = cap->GetBuffer(&data, &frames, &flags, &pos, &qpc);
        put("loop getbuffer-twice first=%#lx second=%#lx\n", hr, again);
        hr = cap->ReleaseBuffer(1);
        put("loop release-part hr=%#lx\n", hr);
        if (FAILED(hr))
            cap->ReleaseBuffer(frames);
        hr = cap->ReleaseBuffer(0);
        put("loop release-none-held hr=%#lx\n", hr);
        hr = cap->GetBuffer(&data, &frames, &flags, &pos, &qpc);
        if (hr == S_OK) {
            hr = cap->ReleaseBuffer(0);
            put("loop release-zero-held hr=%#lx\n", hr);
            hr = cap->GetBuffer(&data, &frames, &flags, &pos, &qpc);
            put("loop after-release-zero getbuffer hr=%#lx\n", hr);
            if (hr == S_OK)
                cap->ReleaseBuffer(frames);
        }
    }
    Seen before_stop;
    capture_for(cap, mix, before_stop, 200, NULL, NULL);
    lc->Stop();
    UINT64 stopped_at = before_stop.next_position;
    Sleep(200);
    Seen while_stopped;
    drain(cap, mix, while_stopped);
    report("while-stopped", while_stopped, period_frames);
    lc->Start();
    Seen restarted;
    capture_for(cap, mix, restarted, 200, NULL, NULL);
    put("loop restarted first-position=%s first-flags=%#x\n",
        restarted.packets == 0 ? "none" : restarted.first_position == stopped_at ? "where-it-stopped" : restarted.first_position > stopped_at ? "later" : "earlier",
        restarted.first_flags);
    lc->Stop();
    hr = lc->Reset();
    put("loop reset hr=%#lx\n", hr);
    lc->Start();
    Seen after_reset;
    capture_for(cap, mix, after_reset, 200, NULL, NULL);
    report("after-reset", after_reset, period_frames);
    lc->Stop();
    cap->Release();
    lc->Release();

    tone.render->Release();
    tone.client->Release();
    CoTaskMemFree(mix);
    put("loop done\n");
    return 0;
}

int main(int argc, char **argv) {
    const char *round = argc > 1 ? argv[1] : "";
    if (!strcmp(round, "dshow"))
        return dshow();
    if (!strcmp(round, "loop"))
        return loop();
    put("usage: loop1966 dshow|loop\n");
    return 2;
}
