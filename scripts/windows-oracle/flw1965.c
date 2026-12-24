/* What IDXGISwapChain2's frame latency waitable object is on Windows
 * (#1965): OBS Studio's D3D11 preview asks for it
 * (DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT) and gives up on
 * its swap chain without one.
 *
 * Prints, as KEY=VALUE lines, for a WARP device and a flip-model swap
 * chain made with and without the flag: GetFrameLatencyWaitableObject's
 * handle (whether there is one, whether a second call gives the same),
 * its object type, granted access and semaphore counts
 * (NtQuerySemaphore), what waits on it give before and after Present,
 * Get/SetMaximumFrameLatency's answers, and IDXGIDevice1's frame latency.
 *
 *   cl /nologo /W3 /MT flw1965.c dxgi.lib d3d11.lib user32.lib
 */
#define INITGUID
#include <windows.h>
#include <winternl.h>
#include <dxgi1_3.h>
#include <d3d11.h>
#include <stdio.h>

typedef LONG (WINAPI *QuerySemaphore)(HANDLE, int, void *, ULONG, ULONG *);
typedef LONG (WINAPI *QueryObject)(HANDLE, int, void *, ULONG, ULONG *);

static QuerySemaphore query_semaphore;
static QueryObject query_object;

static void describe(const char *key, HANDLE h)
{
    BYTE buf[512];
    ULONG got = 0;
    LONG st;
    LONG counts[2] = {0, 0};
    ZeroMemory(buf, sizeof buf);
    st = query_object(h, 2, buf, sizeof buf, &got);
    if (st == 0) {
        UNICODE_STRING *name = (UNICODE_STRING *)buf;
        printf("%s.type=%.*ls\n", key, name->Length / 2, name->Buffer);
    } else {
        printf("%s.type_status=0x%08lx\n", key, st);
    }
    ZeroMemory(buf, sizeof buf);
    st = query_object(h, 0, buf, sizeof buf, &got);
    if (st == 0)
        printf("%s.access=0x%08lx\n", key, ((ULONG *)buf)[1]);
    else
        printf("%s.access_status=0x%08lx\n", key, st);
    st = query_semaphore(h, 0, counts, sizeof counts, &got);
    if (st == 0)
        printf("%s.count=%ld max=%ld\n", key, counts[0], counts[1]);
    else
        printf("%s.count_status=0x%08lx\n", key, st);
}

/* How many waits succeed at once: the semaphore's count (the handle
 * has no SEMAPHORE_QUERY_STATE access). */
static int drain(HANDLE h)
{
    int n = 0;
    while (n < 40 && WaitForSingleObject(h, 0) == WAIT_OBJECT_0)
        n++;
    return n;
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static HWND window(void)
{
    WNDCLASSW wc;
    HWND hwnd;
    ZeroMemory(&wc, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"flw1965";
    RegisterClassW(&wc);
    hwnd = CreateWindowExW(0, L"flw1965", L"flw1965", WS_OVERLAPPEDWINDOW, 0, 0, 320, 240, NULL, NULL, wc.hInstance, NULL);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    return hwnd;
}

static IDXGISwapChain2 *chain(IDXGIFactory2 *factory, ID3D11Device *device, HWND hwnd, UINT flags, const char *key)
{
    DXGI_SWAP_CHAIN_DESC1 d;
    IDXGISwapChain1 *one = NULL;
    IDXGISwapChain2 *two = NULL;
    HRESULT hr;
    ZeroMemory(&d, sizeof d);
    d.Width = 256;
    d.Height = 128;
    d.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    d.SampleDesc.Count = 1;
    d.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    d.BufferCount = 2;
    d.Scaling = DXGI_SCALING_STRETCH;
    d.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
    d.Flags = flags;
    hr = factory->lpVtbl->CreateSwapChainForHwnd(factory, (IUnknown *)device, hwnd, &d, NULL, NULL, &one);
    printf("%s.create=0x%08lx\n", key, hr);
    if (FAILED(hr))
        return NULL;
    hr = one->lpVtbl->QueryInterface(one, &IID_IDXGISwapChain2, (void **)&two);
    printf("%s.qi2=0x%08lx\n", key, hr);
    one->lpVtbl->Release(one);
    return two;
}

static void latency(IDXGISwapChain2 *sc, const char *key)
{
    UINT v = 0xdead;
    HRESULT hr = sc->lpVtbl->GetMaximumFrameLatency(sc, &v);
    printf("%s.get=0x%08lx value=%u\n", key, hr, v);
}

static void sets(IDXGISwapChain2 *sc, const char *key)
{
    UINT values[] = {0, 1, 2, 16, 17, 3};
    int i;
    char name[64];
    for (i = 0; i < 6; i++) {
        HRESULT hr = sc->lpVtbl->SetMaximumFrameLatency(sc, values[i]);
        printf("%s.set(%u)=0x%08lx\n", key, values[i], hr);
        _snprintf_s(name, sizeof name, _TRUNCATE, "%s.after_set(%u)", key, values[i]);
        latency(sc, name);
    }
}

int main(void)
{
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    ID3D11Device *device = NULL;
    ID3D11DeviceContext *context = NULL;
    IDXGIDevice1 *dxgi = NULL;
    IDXGIAdapter *adapter = NULL;
    IDXGIFactory2 *factory = NULL;
    IDXGISwapChain2 *sc;
    HWND hwnd;
    HRESULT hr;
    HANDLE h, h2;
    UINT v;
    int i;

    query_semaphore = (QuerySemaphore)GetProcAddress(ntdll, "NtQuerySemaphore");
    query_object = (QueryObject)GetProcAddress(ntdll, "NtQueryObject");
    hwnd = window();
    hr = D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_WARP, NULL, D3D11_CREATE_DEVICE_BGRA_SUPPORT, NULL, 0, D3D11_SDK_VERSION, &device, NULL, &context);
    printf("device=0x%08lx\n", hr);
    if (FAILED(hr))
        return 1;
    device->lpVtbl->QueryInterface(device, &IID_IDXGIDevice1, (void **)&dxgi);
    v = 0xdead;
    hr = dxgi->lpVtbl->GetMaximumFrameLatency(dxgi, &v);
    printf("device1.get=0x%08lx value=%u\n", hr, v);
    dxgi->lpVtbl->GetAdapter(dxgi, &adapter);
    adapter->lpVtbl->GetParent(adapter, &IID_IDXGIFactory2, (void **)&factory);

    /* With the flag. */
    sc = chain(factory, device, hwnd, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, "waitable");
    if (sc) {
        latency(sc, "waitable.initial");
        h = sc->lpVtbl->GetFrameLatencyWaitableObject(sc);
        h2 = sc->lpVtbl->GetFrameLatencyWaitableObject(sc);
        printf("waitable.handle=%s again=%s\n", h ? "nonzero" : "null", h2 == h ? "same" : (h2 ? "other" : "null"));
        if (h) {
            describe("waitable.fresh", h);
            for (i = 0; i < 3; i++)
                printf("waitable.wait0[%d]=0x%lx\n", i, WaitForSingleObject(h, 0));
            describe("waitable.drained", h);
            hr = sc->lpVtbl->Present(sc, 0, 0);
            printf("waitable.present=0x%08lx\n", hr);
            printf("waitable.wait_after_present=0x%lx\n", WaitForSingleObject(h, 2000));
            printf("waitable.wait0_after=0x%lx\n", WaitForSingleObject(h, 0));
            for (i = 0; i < 3; i++)
                sc->lpVtbl->Present(sc, 0, 0);
            Sleep(500);
            printf("waitable.three_presents.drained=%d\n", drain(h));
            sets(sc, "waitable");
            Sleep(200);
            printf("waitable.after_sets.drained=%d\n", drain(h));
            for (i = 0; i < 5; i++)
                sc->lpVtbl->Present(sc, 0, 0);
            Sleep(500);
            printf("waitable.five_presents_at_3.drained=%d\n", drain(h));
            printf("waitable.close=%d\n", CloseHandle(h));
            printf("waitable.close_again=%d\n", h2 && h2 != h ? CloseHandle(h2) : -1);
            h = sc->lpVtbl->GetFrameLatencyWaitableObject(sc);
            printf("waitable.after_close=%s\n", h ? "nonzero" : "null");
            if (h) {
                describe("waitable.reopened", h);
                CloseHandle(h);
            }
        }
        sc->lpVtbl->Release(sc);
    }

    /* Without it. */
    sc = chain(factory, device, hwnd, 0, "plain");
    if (sc) {
        latency(sc, "plain.initial");
        h = sc->lpVtbl->GetFrameLatencyWaitableObject(sc);
        printf("plain.handle=%s\n", h ? "nonzero" : "null");
        sets(sc, "plain");
        sc->lpVtbl->Release(sc);
    }
    v = 0xdead;
    hr = dxgi->lpVtbl->GetMaximumFrameLatency(dxgi, &v);
    printf("device1.get_end=0x%08lx value=%u\n", hr, v);
    printf("done\n");
    return 0;
}
