/* What Windows without a GPU driver reports for its display and render
 * adapters (#1799): the answers programs (Firefox's GfxInfo, Chromium's
 * GPU blocklist) read to pick hardware or software rendering.
 *
 * Prints, as KEY=VALUE lines: every EnumDisplayDevicesW adapter (name,
 * string, flags, DeviceID, DeviceKey); the display class devices
 * SetupDiGetClassDevsW lists (instance ID, description, hardware IDs,
 * driver key and that key's version, date, provider and matching ID);
 * how many devices Firefox's lookup (NULL class, the primary DeviceID,
 * DIGCF_PRESENT|PROFILE|ALLCLASSES) finds; every DXGI adapter's
 * DXGI_ADAPTER_DESC1 and outputs; D3D11CreateDevice's result and feature
 * level for each driver type, the adapter a WARP device names and its
 * threading support.
 *
 *   cl /nologo /W3 /MT gpu1799.c setupapi.lib dxgi.lib d3d11.lib advapi32.lib user32.lib
 */
#define INITGUID
#include <windows.h>
#include <setupapi.h>
#include <devguid.h>
#include <dxgi1_6.h>
#include <d3d11.h>
#include <stdio.h>

static void wline(const char *key, const wchar_t *value)
{
    printf("%s=%ls\n", key, value);
}

static void displays(void)
{
    DISPLAY_DEVICEW d;
    DWORD i;
    for (i = 0; i < 16; i++) {
        ZeroMemory(&d, sizeof d);
        d.cb = sizeof d;
        if (!EnumDisplayDevicesW(NULL, i, &d, 0))
            break;
        printf("display[%lu].name=%ls\n", i, d.DeviceName);
        printf("display[%lu].string=%ls\n", i, d.DeviceString);
        printf("display[%lu].flags=0x%08lx\n", i, d.StateFlags);
        printf("display[%lu].id=%ls\n", i, d.DeviceID);
        printf("display[%lu].key=%ls\n", i, d.DeviceKey);
    }
    printf("displays=%lu\n", i);
}

static void prop(HDEVINFO set, SP_DEVINFO_DATA *data, DWORD p, const char *name, DWORD n)
{
    wchar_t buf[1024];
    DWORD type = 0, size = 0, k;
    ZeroMemory(buf, sizeof buf);
    if (!SetupDiGetDeviceRegistryPropertyW(set, data, p, &type, (BYTE *)buf, sizeof buf - 4, &size)) {
        printf("dev[%lu].%s=(error %lu)\n", n, name, GetLastError());
        return;
    }
    /* multi-strings: show the NULs as '|' */
    for (k = 0; k + 1 < size / 2; k++)
        if (buf[k] == 0)
            buf[k] = L'|';
    printf("dev[%lu].%s(type %lu)=%ls\n", n, name, type, buf);
}

static void class_key(const wchar_t *driver, DWORD n)
{
    wchar_t path[512], buf[512];
    static const wchar_t *names[] = {L"DriverDesc", L"ProviderName", L"DriverVersion", L"DriverDate", L"MatchingDeviceId", L"InfPath"};
    HKEY k;
    int i;
    swprintf(path, 512, L"SYSTEM\\CurrentControlSet\\Control\\Class\\%ls", driver);
    if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, path, 0, KEY_READ, &k) != ERROR_SUCCESS) {
        printf("dev[%lu].classkey=(none)\n", n);
        return;
    }
    for (i = 0; i < 6; i++) {
        DWORD size = sizeof buf - 2, type = 0;
        ZeroMemory(buf, sizeof buf);
        if (RegQueryValueExW(k, names[i], NULL, &type, (BYTE *)buf, &size) == ERROR_SUCCESS)
            printf("dev[%lu].class.%ls=%ls\n", n, names[i], buf);
    }
    RegCloseKey(k);
}

static void devices(void)
{
    HDEVINFO set = SetupDiGetClassDevsW(&GUID_DEVCLASS_DISPLAY, NULL, NULL, 0);
    SP_DEVINFO_DATA data;
    DWORD n;
    wchar_t id[512], driver[512];
    if (set == INVALID_HANDLE_VALUE) {
        printf("devices=(error %lu)\n", GetLastError());
        return;
    }
    for (n = 0;; n++) {
        DWORD type, size;
        ULONG status = 0, problem = 0;
        ZeroMemory(&data, sizeof data);
        data.cbSize = sizeof data;
        if (!SetupDiEnumDeviceInfo(set, n, &data))
            break;
        id[0] = 0;
        SetupDiGetDeviceInstanceIdW(set, &data, id, 512, NULL);
        printf("dev[%lu].instance=%ls\n", n, id);
        prop(set, &data, SPDRP_DEVICEDESC, "desc", n);
        prop(set, &data, SPDRP_HARDWAREID, "hardwareid", n);
        prop(set, &data, SPDRP_MFG, "mfg", n);
        prop(set, &data, SPDRP_DRIVER, "driver", n);
        driver[0] = 0;
        if (SetupDiGetDeviceRegistryPropertyW(set, &data, SPDRP_DRIVER, &type, (BYTE *)driver, sizeof driver, &size))
            class_key(driver, n);
        (void)status;
        (void)problem;
    }
    printf("devices=%lu (all display class, not only present)\n", n);
    SetupDiDestroyDeviceInfoList(set);
    set = SetupDiGetClassDevsW(&GUID_DEVCLASS_DISPLAY, NULL, NULL, DIGCF_PRESENT);
    for (n = 0;; n++) {
        ZeroMemory(&data, sizeof data);
        data.cbSize = sizeof data;
        if (!SetupDiEnumDeviceInfo(set, n, &data))
            break;
        id[0] = 0;
        SetupDiGetDeviceInstanceIdW(set, &data, id, 512, NULL);
        printf("present[%lu]=%ls\n", n, id);
    }
    SetupDiDestroyDeviceInfoList(set);
}

static void firefox_lookup(void)
{
    DISPLAY_DEVICEW d;
    DWORD i = 0, n;
    HDEVINFO set;
    SP_DEVINFO_DATA data;
    ZeroMemory(&d, sizeof d);
    d.cb = sizeof d;
    while (EnumDisplayDevicesW(NULL, i, &d, 0)) {
        if (d.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE)
            break;
        i++;
    }
    wline("primary.id", d.DeviceID);
    set = SetupDiGetClassDevsW(NULL, d.DeviceID, NULL, DIGCF_PRESENT | DIGCF_PROFILE | DIGCF_ALLCLASSES);
    if (set == INVALID_HANDLE_VALUE) {
        printf("primary.set=(error %lu)\n", GetLastError());
        return;
    }
    for (n = 0;; n++) {
        wchar_t id[512];
        ZeroMemory(&data, sizeof data);
        data.cbSize = sizeof data;
        if (!SetupDiEnumDeviceInfo(set, n, &data))
            break;
        id[0] = 0;
        SetupDiGetDeviceInstanceIdW(set, &data, id, 512, NULL);
        printf("primary.set[%lu]=%ls\n", n, id);
    }
    printf("primary.set=%lu\n", n);
    SetupDiDestroyDeviceInfoList(set);
}

/* The root-enumerated Basic Display and Basic Render devices: what a
 * DISPLAY_DEVICE of theirs would carry (hardware IDs, description,
 * driver key and its DriverDesc). */
static void root_device(const wchar_t *enumerator, DWORD base)
{
    HDEVINFO set = SetupDiGetClassDevsW(NULL, enumerator, NULL, DIGCF_ALLCLASSES | DIGCF_PRESENT | DIGCF_PROFILE);
    SP_DEVINFO_DATA data;
    DWORD n, type, size;
    wchar_t id[512], driver[512];
    printf("root(%ls)\n", enumerator);
    if (set == INVALID_HANDLE_VALUE) {
        printf("root.set=(error %lu)\n", GetLastError());
        return;
    }
    for (n = 0;; n++) {
        ZeroMemory(&data, sizeof data);
        data.cbSize = sizeof data;
        if (!SetupDiEnumDeviceInfo(set, n, &data))
            break;
        id[0] = 0;
        SetupDiGetDeviceInstanceIdW(set, &data, id, 512, NULL);
        printf("dev[%lu].instance=%ls\n", base + n, id);
        prop(set, &data, SPDRP_DEVICEDESC, "desc", base + n);
        prop(set, &data, SPDRP_HARDWAREID, "hardwareid", base + n);
        prop(set, &data, SPDRP_COMPATIBLEIDS, "compatibleids", base + n);
        prop(set, &data, SPDRP_CLASS, "class", base + n);
        prop(set, &data, SPDRP_MFG, "mfg", base + n);
        prop(set, &data, SPDRP_SERVICE, "service", base + n);
        prop(set, &data, SPDRP_DRIVER, "driver", base + n);
        driver[0] = 0;
        if (SetupDiGetDeviceRegistryPropertyW(set, &data, SPDRP_DRIVER, &type, (BYTE *)driver, sizeof driver, &size))
            class_key(driver, base + n);
    }
    printf("root.set=%lu\n", n);
    SetupDiDestroyDeviceInfoList(set);
}

static void adapter_desc(const char *who, IDXGIAdapter1 *a)
{
    DXGI_ADAPTER_DESC1 d;
    IDXGIAdapter4 *a4 = NULL;
    ZeroMemory(&d, sizeof d);
    if (FAILED(a->lpVtbl->GetDesc1(a, &d))) {
        printf("%s.desc=(failed)\n", who);
        return;
    }
    printf("%s.description=%ls\n", who, d.Description);
    printf("%s.vendor=0x%04x device=0x%04x subsys=0x%08x revision=0x%x\n", who, d.VendorId, d.DeviceId, d.SubSysId, d.Revision);
    printf("%s.dedicatedvideo=%llu dedicatedsystem=%llu sharedsystem=%llu\n", who, (unsigned long long)d.DedicatedVideoMemory,
           (unsigned long long)d.DedicatedSystemMemory, (unsigned long long)d.SharedSystemMemory);
    printf("%s.luid=%08lx:%08lx flags=0x%x\n", who, d.AdapterLuid.HighPart, d.AdapterLuid.LowPart, d.Flags);
    if (SUCCEEDED(a->lpVtbl->QueryInterface(a, &IID_IDXGIAdapter4, (void **)&a4))) {
        DXGI_ADAPTER_DESC3 d3;
        ZeroMemory(&d3, sizeof d3);
        if (SUCCEEDED(a4->lpVtbl->GetDesc3(a4, &d3)))
            printf("%s.desc3.flags=0x%x graphicspreemption=%d computepreemption=%d\n", who, d3.Flags, d3.GraphicsPreemptionGranularity,
                   d3.ComputePreemptionGranularity);
        a4->lpVtbl->Release(a4);
    }
}

static void dxgi(void)
{
    IDXGIFactory1 *f = NULL;
    IDXGIAdapter1 *a = NULL;
    UINT i, o;
    char who[64];
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&f))) {
        printf("factory=(failed)\n");
        return;
    }
    for (i = 0; f->lpVtbl->EnumAdapters1(f, i, &a) == S_OK; i++) {
        IDXGIOutput *out = NULL;
        sprintf(who, "adapter[%u]", i);
        adapter_desc(who, a);
        for (o = 0; a->lpVtbl->EnumOutputs(a, o, &out) == S_OK; o++) {
            DXGI_OUTPUT_DESC od;
            out->lpVtbl->GetDesc(out, &od);
            printf("%s.output[%u]=%ls attached=%d rect=%ld,%ld,%ld,%ld rotation=%d\n", who, o, od.DeviceName, od.AttachedToDesktop,
                   od.DesktopCoordinates.left, od.DesktopCoordinates.top, od.DesktopCoordinates.right, od.DesktopCoordinates.bottom, od.Rotation);
            out->lpVtbl->Release(out);
        }
        printf("%s.outputs=%u\n", who, o);
        a->lpVtbl->Release(a);
    }
    printf("adapters=%u\n", i);
    f->lpVtbl->Release(f);
}

static void device(const char *name, BOOL first_adapter, D3D_DRIVER_TYPE type, UINT flags)
{
    IDXGIFactory1 *f = NULL;
    IDXGIAdapter1 *a = NULL;
    ID3D11Device *dev = NULL;
    D3D_FEATURE_LEVEL level = 0;
    HRESULT hr;
    char who[96];
    if (first_adapter) {
        CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&f);
        f->lpVtbl->EnumAdapters1(f, 0, &a);
    }
    hr = D3D11CreateDevice((IDXGIAdapter *)a, type, NULL, flags, NULL, 0, D3D11_SDK_VERSION, &dev, &level, NULL);
    printf("device.%s=0x%08lx level=0x%x\n", name, hr, level);
    if (SUCCEEDED(hr)) {
        IDXGIDevice *dd = NULL;
        IDXGIAdapter *da = NULL;
        IDXGIAdapter1 *da1 = NULL;
        D3D11_FEATURE_DATA_THREADING th;
        if (SUCCEEDED(dev->lpVtbl->QueryInterface(dev, &IID_IDXGIDevice, (void **)&dd)) && SUCCEEDED(dd->lpVtbl->GetAdapter(dd, &da)) &&
            SUCCEEDED(da->lpVtbl->QueryInterface(da, &IID_IDXGIAdapter1, (void **)&da1))) {
            sprintf(who, "device.%s.adapter", name);
            adapter_desc(who, da1);
        }
        ZeroMemory(&th, sizeof th);
        hr = dev->lpVtbl->CheckFeatureSupport(dev, D3D11_FEATURE_THREADING, &th, sizeof th);
        printf("device.%s.threading=0x%08lx creates=%d commandlists=%d\n", name, hr, th.DriverConcurrentCreates, th.DriverCommandLists);
        if (da1)
            da1->lpVtbl->Release(da1);
        if (da)
            da->lpVtbl->Release(da);
        if (dd)
            dd->lpVtbl->Release(dd);
        dev->lpVtbl->Release(dev);
    }
    if (a)
        a->lpVtbl->Release(a);
    if (f)
        f->lpVtbl->Release(f);
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    displays();
    devices();
    firefox_lookup();
    dxgi();
    device("adapter0_unknown_bgra", TRUE, D3D_DRIVER_TYPE_UNKNOWN, D3D11_CREATE_DEVICE_BGRA_SUPPORT);
    device("adapter0_unknown_bgra_video", TRUE, D3D_DRIVER_TYPE_UNKNOWN, D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT);
    device("hardware_bgra", FALSE, D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_BGRA_SUPPORT);
    device("warp_bgra", FALSE, D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT);
    device("warp_bgra_video", FALSE, D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT);
    root_device(L"ROOT\\BASICDISPLAY", 100);
    root_device(L"ROOT\\BASICRENDER", 200);
    return 0;
}
