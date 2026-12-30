/* DirectComposition's first interface (IDCompositionDevice, what Qt Quick's
 * Direct3D 11 backend asks for) and what shows behind a see-through window
 * made the way Qt makes one, for #3020 (Audacity's and MuseScore's menus had
 * a black frame where Windows shows a shadow).
 *
 *   cl /nologo /W3 /EHsc /Tp dcomp3020.c user32.lib gdi32.lib dwmapi.lib
 *      d3d11.lib dxgi.lib dcomp.lib ole32.lib
 *   dcomp3020.exe > dcomp3020.txt
 *
 * C++ (dcomp.h has no C interfaces), kept as .c like the other probes.
 *
 * Part 1, `create`: each DCompositionCreateDevice* with each device
 * interface; what QueryInterface of the device and of a visual answers.
 * Part 2, `look`: behind everything a red topmost popup; over it a topmost
 * popup of 300 x 200 made in different ways. A composition swap chain's
 * picture has three strips of 100: alpha 0, green at half (premultiplied),
 * green opaque. A line gives the screen's colour in the middle of each. */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <initguid.h>
#include <d3d11.h>
#include <dxgi1_3.h>
#include <dcomp.h>
#include <dwmapi.h>
#include <stdio.h>

static HINSTANCE inst;
static ID3D11Device *d3d;
static ID3D11DeviceContext *context;
static IDXGIDevice *dxgi;
static IDXGIFactory2 *factory;

static void spin(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageA(&msg, 0, 0, 0, PM_REMOVE))
            DispatchMessageA(&msg);
        if ((int)(end - GetTickCount()) <= 0)
            break;
        Sleep(5);
    }
}

static void reg(const char *name, HBRUSH brush) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = DefWindowProcA;
    wc.hInstance = inst;
    wc.hbrBackground = brush;
    wc.lpszClassName = name;
    RegisterClassA(&wc);
}

typedef HRESULT(WINAPI *Create)(IUnknown *, REFIID, void **);
static HRESULT WINAPI create1(IUnknown *device, REFIID iid, void **out) { return DCompositionCreateDevice((IDXGIDevice *)device, iid, out); }
static HRESULT WINAPI create2(IUnknown *device, REFIID iid, void **out) { return DCompositionCreateDevice2(device, iid, out); }
static HRESULT WINAPI create3(IUnknown *device, REFIID iid, void **out) { return DCompositionCreateDevice3(device, iid, out); }

static const struct { const char *name; const IID *iid; } ids[] = {
    {"IUnknown", &__uuidof(IUnknown)},
    {"IDCompositionDevice", &__uuidof(IDCompositionDevice)},
    {"IDCompositionDevice2", &__uuidof(IDCompositionDevice2)},
    {"IDCompositionDesktopDevice", &__uuidof(IDCompositionDesktopDevice)},
    {"IDCompositionDevice3", &__uuidof(IDCompositionDevice3)},
};

static void creating(void) {
    static const Create how[] = {create1, create2, create3};
    int f, i, j, with;
    for (f = 0; f < 3; f++)
        for (with = 0; with < 2; with++)
            for (i = 0; i < 5; i++) {
                IUnknown *made = (IUnknown *)(size_t)0x77;
                HRESULT hr = how[f](with ? dxgi : 0, *ids[i].iid, (void **)&made);
                printf("create %d %s %s: %#lx %s\n", f + 1, with ? "dxgi" : "null", ids[i].name, hr,
                       made == (IUnknown *)(size_t)0x77 ? "untouched" : made ? "made" : "null");
                if (FAILED(hr))
                    continue;
                for (j = 0; j < 5; j++) {
                    IUnknown *other = 0;
                    hr = made->QueryInterface(*ids[j].iid, (void **)&other);
                    printf("  query %s: %#lx %s\n", ids[j].name, hr, other == made ? "same" : other ? "other" : "null");
                    if (other)
                        other->Release();
                }
                made->Release();
            }
}

static void old_device(void) {
    IDCompositionDevice *device = 0;
    IDCompositionVisual *visual = 0, *visual2 = 0;
    IDCompositionTarget *target = 0, *again = 0, *below = 0;
    IUnknown *unknown = 0;
    BOOL valid = 0x77;
    HWND hwnd = CreateWindowExA(0, "Blue3020", "", WS_POPUP, 0, 0, 50, 50, 0, 0, inst, 0);
    HRESULT hr = DCompositionCreateDevice(0, __uuidof(IDCompositionDevice), (void **)&device);
    printf("old device: %#lx\n", hr);
    if (FAILED(hr))
        return;
    hr = device->CheckDeviceState(&valid);
    printf("CheckDeviceState: %#lx valid %d\n", hr, valid);
    hr = device->CreateVisual(&visual);
    printf("CreateVisual: %#lx\n", hr);
    hr = visual->QueryInterface(__uuidof(IDCompositionVisual), (void **)&unknown);
    printf("visual query IDCompositionVisual: %#lx\n", hr);
    unknown = 0;
    hr = visual->QueryInterface(__uuidof(IDCompositionVisual2), (void **)&visual2);
    printf("visual query IDCompositionVisual2: %#lx\n", hr);
    printf("CreateTargetForHwnd topmost: %#lx\n", device->CreateTargetForHwnd(hwnd, TRUE, &target));
    printf("CreateTargetForHwnd topmost again: %#lx %s\n", device->CreateTargetForHwnd(hwnd, TRUE, &again), again ? "made" : "null");
    printf("CreateTargetForHwnd not topmost: %#lx %s\n", device->CreateTargetForHwnd(hwnd, FALSE, &below), below ? "made" : "null");
    if (target)
        target->Release();
    again = 0;
    printf("CreateTargetForHwnd after release: %#lx %s\n", device->CreateTargetForHwnd(hwnd, TRUE, &again), again ? "made" : "null");
    again = (IDCompositionTarget *)(size_t)0x77;
    hr = device->CreateTargetForHwnd(0, TRUE, &again);
    printf("CreateTargetForHwnd no window: %#lx %s\n", hr, again == (IDCompositionTarget *)(size_t)0x77 ? "untouched" : again ? "made" : "null");
    printf("Commit: %#lx\n", device->Commit());
    printf("WaitForCommitCompletion: %#lx\n", device->WaitForCommitCompletion());
    DestroyWindow(hwnd);
}

static DWORD pixels[300 * 200];

static IDXGISwapChain1 *chain(BOOL premultiplied) {
    DXGI_SWAP_CHAIN_DESC1 d = {0};
    IDXGISwapChain1 *made = 0;
    ID3D11Texture2D *back = 0;
    d.Width = 300;
    d.Height = 200;
    d.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    d.SampleDesc.Count = 1;
    d.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    d.BufferCount = 2;
    d.Scaling = DXGI_SCALING_STRETCH;
    d.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
    d.AlphaMode = premultiplied ? DXGI_ALPHA_MODE_PREMULTIPLIED : DXGI_ALPHA_MODE_IGNORE;
    HRESULT hr = factory->CreateSwapChainForComposition(d3d, &d, 0, &made);
    if (FAILED(hr)) {
        printf("CreateSwapChainForComposition: %#lx\n", hr);
        return 0;
    }
    made->GetBuffer(0, __uuidof(ID3D11Texture2D), (void **)&back);
    context->UpdateSubresource(back, 0, 0, pixels, 300 * 4, 0);
    back->Release();
    made->Present(0, 0);
    return made;
}

static void screen(const char *what) {
    HDC dc = GetDC(0), mem = CreateCompatibleDC(dc);
    HBITMAP bitmap = CreateCompatibleBitmap(dc, 300, 200), old = (HBITMAP)SelectObject(mem, bitmap);
    int i;
    BitBlt(mem, 0, 0, 300, 200, dc, 100, 100, SRCCOPY);
    printf("  %-24s", what);
    for (i = 0; i < 3; i++) {
        COLORREF c = GetPixel(mem, 50 + 100 * i, 100);
        printf(" %02x%02x%02x", GetRValue(c), GetGValue(c), GetBValue(c));
    }
    printf("\n");
    SelectObject(mem, old);
    DeleteObject(bitmap);
    DeleteDC(mem);
    ReleaseDC(0, dc);
}

enum { NONE, EMPTY, WHOLE_NULL, PART, OFF };
static const char *blurs[] = {"none", "empty-region", "no-region", "left-half", "on-then-off"};

static HRESULT blur(HWND hwnd, int kind) {
    DWM_BLURBEHIND b = {0};
    HRESULT hr;
    b.dwFlags = DWM_BB_ENABLE;
    b.fEnable = TRUE;
    if (kind == NONE)
        return 0;
    if (kind == EMPTY || kind == OFF) {
        b.dwFlags |= DWM_BB_BLURREGION;
        b.hRgnBlur = CreateRectRgn(0, 0, -1, -1);
    } else if (kind == PART) {
        b.dwFlags |= DWM_BB_BLURREGION;
        b.hRgnBlur = CreateRectRgn(0, 0, 150, 200);
    }
    hr = DwmEnableBlurBehindWindow(hwnd, &b);
    if (b.hRgnBlur)
        DeleteObject(b.hRgnBlur);
    if (kind == OFF) {
        DWM_BLURBEHIND off = {0};
        off.dwFlags = DWM_BB_ENABLE;
        hr = DwmEnableBlurBehindWindow(hwnd, &off);
    }
    return hr;
}

/* One window: its class, WS_EX_LAYERED (with one alpha of 255, as Qt), the
 * blur, and whether a target is topmost. */
static void look(const char *cls, BOOL layered, BOOL caption, int kind, BOOL topmost, BOOL premultiplied) {
    IDCompositionDevice *device = 0;
    IDCompositionTarget *target = 0;
    IDCompositionVisual *visual = 0;
    IDXGISwapChain1 *swap;
    HRESULT hr = 0;
    HWND hwnd = CreateWindowExA(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | (layered ? WS_EX_LAYERED : 0), cls, "", caption ? WS_OVERLAPPEDWINDOW : WS_POPUP, 100, 100, 300, 200, 0, 0, inst, 0);
    printf("look %s%s%s blur %s target %s picture %s\n", cls, layered ? " layered" : "", caption ? " framed" : "", blurs[kind],
           topmost ? "topmost" : "below", premultiplied ? "premultiplied" : "opaque");
    if (layered)
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
    hr = blur(hwnd, kind);
    if (hr)
        printf("  DwmEnableBlurBehindWindow %#lx\n", hr);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    spin(400);
    screen("shown");
    hr = DCompositionCreateDevice(0, __uuidof(IDCompositionDevice), (void **)&device);
    if (SUCCEEDED(hr))
        hr = device->CreateTargetForHwnd(hwnd, topmost, &target);
    if (SUCCEEDED(hr))
        hr = device->CreateVisual(&visual);
    swap = chain(premultiplied);
    if (SUCCEEDED(hr) && swap) {
        visual->SetContent(swap);
        target->SetRoot(visual);
        device->Commit();
        device->WaitForCommitCompletion();
    } else {
        printf("  dcomp %#lx\n", hr);
    }
    spin(400);
    screen("with picture");
    if (target)
        target->Release();
    if (visual)
        visual->Release();
    if (swap)
        swap->Release();
    if (device) {
        device->Commit();
        device->Release();
    }
    DestroyWindow(hwnd);
    spin(100);
}

int main(void) {
    HWND behind;
    IDXGIAdapter *adapter = 0;
    int x, y, kind;
    HRESULT hr;

    setvbuf(stdout, 0, _IONBF, 0);
    inst = GetModuleHandleA(0);
    CoInitialize(0);
    hr = D3D11CreateDevice(0, D3D_DRIVER_TYPE_WARP, 0, D3D11_CREATE_DEVICE_BGRA_SUPPORT, 0, 0, D3D11_SDK_VERSION, &d3d, 0, &context);
    if (FAILED(hr)) {
        printf("D3D11CreateDevice %#lx\n", hr);
        return 1;
    }
    d3d->QueryInterface(__uuidof(IDXGIDevice), (void **)&dxgi);
    dxgi->GetAdapter(&adapter);
    adapter->GetParent(__uuidof(IDXGIFactory2), (void **)&factory);
    reg("Red3020", CreateSolidBrush(RGB(255, 0, 0)));
    reg("Blue3020", CreateSolidBrush(RGB(0, 0, 255)));
    reg("Black3020", CreateSolidBrush(RGB(0, 0, 0)));
    reg("Unpainted3020", 0);
    creating();
    old_device();
    for (y = 0; y < 200; y++)
        for (x = 0; x < 300; x++)
            pixels[y * 300 + x] = x < 100 ? 0 : x < 200 ? 0x80008000 : 0xFF00FF00;
    behind = CreateWindowExA(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, "Red3020", "", WS_POPUP, 50, 50, 500, 400, 0, 0, inst, 0);
    ShowWindow(behind, SW_SHOWNOACTIVATE);
    spin(500);
    for (kind = NONE; kind <= OFF; kind++) {
        look("Unpainted3020", TRUE, FALSE, kind, TRUE, TRUE);
        look("Unpainted3020", FALSE, FALSE, kind, TRUE, TRUE);
        look("Blue3020", TRUE, FALSE, kind, TRUE, TRUE);
        look("Blue3020", FALSE, FALSE, kind, TRUE, TRUE);
        look("Black3020", FALSE, FALSE, kind, TRUE, TRUE);
    }
    look("Unpainted3020", FALSE, TRUE, EMPTY, TRUE, TRUE);
    look("Unpainted3020", FALSE, FALSE, EMPTY, FALSE, TRUE);
    look("Unpainted3020", FALSE, FALSE, EMPTY, TRUE, FALSE);
    return 0;
}
