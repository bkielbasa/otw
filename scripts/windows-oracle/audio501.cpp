// What Windows tells programs when the default sound output changes or
// goes away (#501): the endpoints there are (every state), the defaults
// by role, waveOut's devices, and with an IMMNotificationClient
// registered, the callbacks (in order, on which thread) when the default
// render endpoint is set for one role and for all three
// (IPolicyConfig::SetDefaultEndpoint, what the Sound control panel
// calls), and when an endpoint is hidden and shown again
// (SetEndpointVisibility, the nearest to unplugging). Meanwhile a shared
// WASAPI render client opened on the old default plays, and a waveOut
// device opened on WAVE_MAPPER: what each says afterwards.
//
//     cl /nologo /EHsc audio501.cpp ole32.lib winmm.lib advapi32.lib
//     audio501.exe
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <initguid.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <functiondiscoverykeys_devpkey.h>
#include <mmsystem.h>
#include <stdio.h>

static DWORD start_tick;
static DWORD main_thread;

static void put(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    fflush(stdout);
}

// The undocumented interface the Sound control panel sets the default
// through (Windows 7 and later).
interface DECLSPEC_UUID("f8679f50-850a-41cf-9c72-430f290290c8") IPolicyConfig;
DEFINE_GUID(IID_IPolicyConfig, 0xf8679f50, 0x850a, 0x41cf, 0x9c, 0x72, 0x43, 0x0f, 0x29, 0x02, 0x90, 0xc8);
DEFINE_GUID(CLSID_CPolicyConfigClient, 0x870af99c, 0x171d, 0x4f9e, 0xaf, 0x0d, 0xe6, 0x3d, 0xf4, 0x0c, 0x2b, 0xc9);
interface IPolicyConfig : public IUnknown {
    virtual HRESULT STDMETHODCALLTYPE GetMixFormat(PCWSTR, WAVEFORMATEX **) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetDeviceFormat(PCWSTR, INT, WAVEFORMATEX **) = 0;
    virtual HRESULT STDMETHODCALLTYPE ResetDeviceFormat(PCWSTR) = 0;
    virtual HRESULT STDMETHODCALLTYPE SetDeviceFormat(PCWSTR, WAVEFORMATEX *, WAVEFORMATEX *) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetProcessingPeriod(PCWSTR, INT, PINT64, PINT64) = 0;
    virtual HRESULT STDMETHODCALLTYPE SetProcessingPeriod(PCWSTR, PINT64) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetShareMode(PCWSTR, void *) = 0;
    virtual HRESULT STDMETHODCALLTYPE SetShareMode(PCWSTR, void *) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetPropertyValue(PCWSTR, const PROPERTYKEY &, PROPVARIANT *) = 0;
    virtual HRESULT STDMETHODCALLTYPE SetPropertyValue(PCWSTR, const PROPERTYKEY &, PROPVARIANT *) = 0;
    virtual HRESULT STDMETHODCALLTYPE SetDefaultEndpoint(PCWSTR, ERole) = 0;
    virtual HRESULT STDMETHODCALLTYPE SetEndpointVisibility(PCWSTR, INT) = 0;
};

static const char *flow_name(EDataFlow f) { return f == eRender ? "render" : f == eCapture ? "capture" : "all"; }
static const char *role_name(ERole r) { return r == eConsole ? "console" : r == eMultimedia ? "multimedia" : r == eCommunications ? "communications" : "?"; }

class Client : public IMMNotificationClient {
    LONG refs = 1;
public:
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&refs); }
    ULONG STDMETHODCALLTYPE Release() override { return InterlockedDecrement(&refs); }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (iid == __uuidof(IUnknown) || iid == __uuidof(IMMNotificationClient)) { *out = this; AddRef(); return S_OK; }
        *out = NULL;
        return E_NOINTERFACE;
    }
    void stamp() { put("  [+%lums %s] ", GetTickCount() - start_tick, GetCurrentThreadId() == main_thread ? "main thread" : "other thread"); }
    HRESULT STDMETHODCALLTYPE OnDeviceStateChanged(LPCWSTR id, DWORD state) override { stamp(); put("OnDeviceStateChanged %ls state %lu\n", id, state); return S_OK; }
    HRESULT STDMETHODCALLTYPE OnDeviceAdded(LPCWSTR id) override { stamp(); put("OnDeviceAdded %ls\n", id); return S_OK; }
    HRESULT STDMETHODCALLTYPE OnDeviceRemoved(LPCWSTR id) override { stamp(); put("OnDeviceRemoved %ls\n", id); return S_OK; }
    HRESULT STDMETHODCALLTYPE OnDefaultDeviceChanged(EDataFlow flow, ERole role, LPCWSTR id) override {
        stamp();
        put("OnDefaultDeviceChanged %s %s %ls\n", flow_name(flow), role_name(role), id ? id : L"(null)");
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnPropertyValueChanged(LPCWSTR id, const PROPERTYKEY key) override {
        stamp();
        put("OnPropertyValueChanged %ls {%08lx-...} %lu\n", id, key.fmtid.Data1, key.pid);
        return S_OK;
    }
};

static IMMDeviceEnumerator *en;

static void services() {
    SC_HANDLE scm = OpenSCManagerW(NULL, NULL, SC_MANAGER_CONNECT);
    const wchar_t *names[] = {L"AudioSrv", L"AudioEndpointBuilder"};
    for (auto name : names) {
        SC_HANDLE s = scm ? OpenServiceW(scm, name, SERVICE_QUERY_STATUS) : NULL;
        SERVICE_STATUS st = {};
        if (s && QueryServiceStatus(s, &st)) put("service %ls state %lu\n", name, st.dwCurrentState);
        else put("service %ls: error %lu\n", name, GetLastError());
        if (s) CloseServiceHandle(s);
    }
    if (scm) CloseServiceHandle(scm);
}

static void list(wchar_t ids[][256], int *count) {
    IMMDeviceCollection *all = NULL;
    HRESULT hr = en->EnumAudioEndpoints(eAll, DEVICE_STATEMASK_ALL, &all);
    UINT n = 0;
    if (FAILED(hr)) { put("EnumAudioEndpoints: %08lx\n", hr); return; }
    all->GetCount(&n);
    put("endpoints (every state): %u\n", n);
    *count = 0;
    for (UINT i = 0; i < n; i++) {
        IMMDevice *d = NULL;
        if (FAILED(all->Item(i, &d))) continue;
        LPWSTR id = NULL;
        DWORD state = 0;
        d->GetId(&id);
        d->GetState(&state);
        IMMEndpoint *ep = NULL;
        EDataFlow flow = eAll;
        if (SUCCEEDED(d->QueryInterface(__uuidof(IMMEndpoint), (void **)&ep))) { ep->GetDataFlow(&flow); ep->Release(); }
        IPropertyStore *ps = NULL;
        PROPVARIANT name, form;
        PropVariantInit(&name);
        PropVariantInit(&form);
        if (SUCCEEDED(d->OpenPropertyStore(STGM_READ, &ps))) {
            ps->GetValue(PKEY_Device_FriendlyName, &name);
            ps->GetValue(PKEY_AudioEndpoint_FormFactor, &form);
            ps->Release();
        }
        put("  %s state %lu form %lu %ls  %ls\n", flow_name(flow), state, form.vt == VT_UI4 ? form.ulVal : 999, name.vt == VT_LPWSTR ? name.pwszVal : L"?", id);
        if (flow == eRender && state == DEVICE_STATE_ACTIVE && *count < 8) wcsncpy_s(ids[(*count)++], 256, id, _TRUNCATE);
        PropVariantClear(&name);
        CoTaskMemFree(id);
        d->Release();
    }
    all->Release();
}

static void defaults() {
    for (int f = 0; f < 2; f++)
        for (int r = 0; r < 3; r++) {
            IMMDevice *d = NULL;
            HRESULT hr = en->GetDefaultAudioEndpoint((EDataFlow)f, (ERole)r, &d);
            if (FAILED(hr)) { put("default %s %s: %08lx\n", flow_name((EDataFlow)f), role_name((ERole)r), hr); continue; }
            LPWSTR id = NULL;
            d->GetId(&id);
            put("default %s %s: %ls\n", flow_name((EDataFlow)f), role_name((ERole)r), id);
            CoTaskMemFree(id);
            d->Release();
        }
}

static void waveout() {
    UINT n = waveOutGetNumDevs();
    put("waveOutGetNumDevs %u\n", n);
    for (UINT i = 0; i <= n; i++) {
        UINT id = i == n ? WAVE_MAPPER : i;
        WAVEOUTCAPSW caps = {};
        MMRESULT r = waveOutGetDevCapsW(id, &caps, sizeof caps);
        put("  waveOut %d: %u %ls\n", (int)id, r, caps.szPname);
    }
    put("waveInGetNumDevs %u\n", waveInGetNumDevs());
}

// Pump messages (and let callbacks arrive) for `ms`.
static void pump(DWORD ms) {
    DWORD until = GetTickCount() + ms;
    while ((int)(until - GetTickCount()) > 0) {
        MSG m;
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
        Sleep(10);
    }
}

struct Stream {
    IAudioClient *client = NULL;
    IAudioRenderClient *render = NULL;
    UINT32 frames = 0;
    HWAVEOUT wave = NULL;
};

static void open_streams(Stream &s) {
    IMMDevice *d = NULL;
    HRESULT hr = en->GetDefaultAudioEndpoint(eRender, eConsole, &d);
    if (FAILED(hr)) { put("stream: no default %08lx\n", hr); return; }
    hr = d->Activate(__uuidof(IAudioClient), CLSCTX_ALL, NULL, (void **)&s.client);
    d->Release();
    if (FAILED(hr)) { put("Activate %08lx\n", hr); return; }
    WAVEFORMATEX *mix = NULL;
    s.client->GetMixFormat(&mix);
    hr = s.client->Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 2000000, 0, mix, NULL);
    put("Initialize %08lx (%lu Hz %u ch)\n", hr, mix->nSamplesPerSec, mix->nChannels);
    s.client->GetBufferSize(&s.frames);
    s.client->GetService(__uuidof(IAudioRenderClient), (void **)&s.render);
    BYTE *data = NULL;
    if (s.render && SUCCEEDED(s.render->GetBuffer(s.frames, &data))) s.render->ReleaseBuffer(s.frames, AUDCLNT_BUFFERFLAGS_SILENT);
    put("Start %08lx\n", s.client->Start());
    WAVEFORMATEX pcm = {WAVE_FORMAT_PCM, 2, 48000, 192000, 4, 16, 0};
    MMRESULT r = waveOutOpen(&s.wave, WAVE_MAPPER, &pcm, 0, 0, CALLBACK_NULL);
    UINT id = 999;
    if (r == 0) waveOutGetID(s.wave, &id);
    put("waveOutOpen(WAVE_MAPPER) %u, its id %u\n", r, id);
    CoTaskMemFree(mix);
}

static void look(Stream &s, const char *when) {
    if (s.client) {
        UINT32 pad = 0;
        HRESULT a = s.client->GetCurrentPadding(&pad);
        BYTE *data = NULL;
        HRESULT b = s.render ? s.render->GetBuffer(0, &data) : 0;
        if (s.render && SUCCEEDED(b)) s.render->ReleaseBuffer(0, 0);
        put("  stream %s: GetCurrentPadding %08lx (%u), GetBuffer(0) %08lx\n", when, a, pad, b);
    }
    if (s.wave) {
        UINT id = 999;
        MMRESULT r = waveOutGetID(s.wave, &id);
        WAVEHDR h = {};
        static short silence[4800];
        h.lpData = (LPSTR)silence;
        h.dwBufferLength = sizeof silence;
        MMRESULT p = waveOutPrepareHeader(s.wave, &h, sizeof h);
        MMRESULT w = waveOutWrite(s.wave, &h, sizeof h);
        Sleep(150);
        waveOutReset(s.wave);
        waveOutUnprepareHeader(s.wave, &h, sizeof h);
        put("  waveOut %s: GetID %u (%u), Prepare %u, Write %u\n", when, r, id, p, w);
    }
}

int main(int argc, char **argv) {
    start_tick = GetTickCount();
    main_thread = GetCurrentThreadId();
    OSVERSIONINFOW v = {sizeof v};
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    put("audio501 %s\n", argc > 1 ? argv[1] : "");
    services();
    HRESULT hr = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    hr = CoCreateInstance(__uuidof(MMDeviceEnumerator), NULL, CLSCTX_ALL, __uuidof(IMMDeviceEnumerator), (void **)&en);
    if (FAILED(hr)) { put("MMDeviceEnumerator %08lx\n", hr); return 0; }
    wchar_t ids[8][256];
    int count = 0;
    list(ids, &count);
    defaults();
    waveout();
    Client client;
    put("Register %08lx\n", en->RegisterEndpointNotificationCallback(&client));
    IPolicyConfig *policy = NULL;
    hr = CoCreateInstance(CLSID_CPolicyConfigClient, NULL, CLSCTX_ALL, IID_IPolicyConfig, (void **)&policy);
    put("PolicyConfig %08lx, active render endpoints %d\n", hr, count);
    if (!policy || count == 0) { pump(500); return 0; }
    Stream s;
    open_streams(s);
    look(s, "before");
    IMMDevice *d = NULL;
    LPWSTR first = NULL;
    if (SUCCEEDED(en->GetDefaultAudioEndpoint(eRender, eConsole, &d))) { d->GetId(&first); d->Release(); }
    const wchar_t *other = NULL;
    for (int i = 0; i < count; i++) if (first && wcscmp(ids[i], first) != 0) other = ids[i];
    if (other) {
        put("-- SetDefaultEndpoint(other, console)\n");
        put("   = %08lx\n", policy->SetDefaultEndpoint(other, eConsole));
        pump(600);
        defaults();
        look(s, "after console");
        put("-- SetDefaultEndpoint(other, multimedia) then (other, communications)\n");
        put("   = %08lx\n", policy->SetDefaultEndpoint(other, eMultimedia));
        put("   = %08lx\n", policy->SetDefaultEndpoint(other, eCommunications));
        pump(600);
        look(s, "after all three");
        waveout();
        put("-- back: SetDefaultEndpoint(first) for the three roles\n");
        for (int r = 0; r < 3; r++) put("   = %08lx\n", policy->SetDefaultEndpoint(first, (ERole)r));
        pump(600);
        look(s, "after back");
        put("-- SetDefaultEndpoint(first, console) again (already the default)\n");
        put("   = %08lx\n", policy->SetDefaultEndpoint(first, eConsole));
        pump(400);
    } else {
        put("-- one active render endpoint: no default to change to\n");
    }
    if (first) {
        put("-- SetEndpointVisibility(default, 0): the default goes away\n");
        put("   = %08lx\n", policy->SetEndpointVisibility(first, 0));
        pump(1500);
        defaults();
        look(s, "after hidden");
        waveout();
        put("-- SetEndpointVisibility(default, 1): back\n");
        put("   = %08lx\n", policy->SetEndpointVisibility(first, 1));
        pump(1500);
        defaults();
        look(s, "after shown");
    }
    put("Unregister %08lx\n", en->UnregisterEndpointNotificationCallback(&client));
    put("done\n");
    return 0;
}
