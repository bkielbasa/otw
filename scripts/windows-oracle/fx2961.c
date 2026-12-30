/* "Are effects on?" as programs ask it (#2961):
 *
 * - SPI_GETANIMATION's ANIMATIONINFO: which bytes are written, for a
 *   right, a wrong and a zero cbSize and uiParam, and with no structure;
 * - each effect's SPI_SET* (on, then off) and what the mask kept in
 *   Control Panel\Desktop UserPreferencesMask is then: which bit is
 *   whose (a client's documented mask can then be read as answers);
 * - every effect's GET with SPI_SETUIEFFECTS off;
 * - UISettings.AnimationsEnabled: how many bytes it writes, and its value
 *   with client area animation on and off;
 * - SM_REMOTESESSION, and GetSystemPowerStatus' bytes.
 *
 * Every setting is put back.
 *
 *   cl /nologo /W3 /MT fx2961.c user32.lib advapi32.lib ole32.lib runtimeobject.lib
 */
#define COBJMACROS
#include <windows.h>
#include <roapi.h>
#include <winstring.h>
#include <stdio.h>

static const UINT effects[] = {0x1000, 0x1002, 0x1004, 0x1006, 0x1008, 0x100A, 0x100E, 0x1012, 0x1014,
                               0x1016, 0x1018, 0x101A, 0x1020, 0x1022, 0x1024, 0x103E, 0x1042};
#define EFFECTS (sizeof effects / sizeof effects[0])

static void bytes(const BYTE *b, int n)
{
    for (int i = 0; i < n; i++)
        printf("%02x", b[i]);
}

static DWORD get(UINT action)
{
    DWORD value = 0xCDCDCDCD;
    SystemParametersInfoW(action, 0, &value, 0);
    return value;
}

static void mask(const char *what)
{
    HKEY key;
    BYTE data[16];
    DWORD size = sizeof data;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, L"Control Panel\\Desktop", 0, KEY_READ, &key))
        return;
    LONG r = RegQueryValueExW(key, L"UserPreferencesMask", NULL, NULL, data, &size);
    printf("mask %s r=%ld bin=", what, r);
    if (!r)
        bytes(data, (int)size);
    printf("\n");
    RegCloseKey(key);
}

static void all(const char *what)
{
    printf("gets %s", what);
    for (int i = 0; i < (int)EFFECTS; i++)
        printf(" %#x=%lu", effects[i], get(effects[i]));
    printf("\n");
}

static void animation(int wide, UINT size, UINT param)
{
    BYTE b[16];
    memset(b, 0xCD, sizeof b);
    *(UINT *)b = size;
    SetLastError(0xDEAD);
    BOOL r = wide ? SystemParametersInfoW(SPI_GETANIMATION, param, b, 0) : SystemParametersInfoA(SPI_GETANIMATION, param, b, 0);
    DWORD err = GetLastError();
    printf("animation %s cbSize=%u uiParam=%u r=%d err=%lu bytes=", wide ? "W" : "A", size, param, r, err);
    bytes(b, 12);
    printf("\n");
}

static void set_animation(int on)
{
    ANIMATIONINFO info = {sizeof info, on};
    SetLastError(0xDEAD);
    BOOL r = SystemParametersInfoW(SPI_SETANIMATION, sizeof info, &info, 0);
    printf("setanimation %d r=%d err=%lu\n", on, r, GetLastError());
    animation(1, 8, 8);
    animation(1, 8, 0);
    animation(0, 8, 0);
}

typedef HRESULT(STDMETHODCALLTYPE *Getter)(void *, void *);

static void settings(const char *what)
{
    static const IID ui = {0x85361600, 0x1c63, 0x4627, {0xbc, 0xb1, 0x3a, 0x89, 0xe0, 0xbc, 0x9c, 0x55}};
    static const WCHAR name[] = L"Windows.UI.ViewManagement.UISettings";
    HSTRING class;
    IInspectable *object = NULL;
    void **own = NULL;
    WindowsCreateString(name, (UINT32)wcslen(name), &class);
    HRESULT hr = RoActivateInstance(class, &object);
    WindowsDeleteString(class);
    if (hr == S_OK)
        hr = IInspectable_QueryInterface(object, &ui, (void **)&own);
    if (hr != S_OK) {
        printf("uisettings %s hr=%#lx\n", what, hr);
        return;
    }
    /* IInspectable's six, HandPreference, CursorSize, ScrollBarSize,
     * ScrollBarArrowSize, ScrollBarThumbBoxSize, MessageDuration,
     * AnimationsEnabled, CaretBrowsingEnabled. */
    for (int slot = 12; slot <= 13; slot++) {
        BYTE b[8];
        memset(b, 0xCD, sizeof b);
        hr = ((Getter)(*(void ***)own)[slot])(own, b);
        printf("uisettings %s %s hr=%#lx bytes=", what, slot == 12 ? "AnimationsEnabled" : "CaretBrowsingEnabled", hr);
        bytes(b, 8);
        printf("\n");
    }
    ((IUnknown *)own)->lpVtbl->Release((IUnknown *)own);
    IInspectable_Release(object);
}

int main(void)
{
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    printf("remote=%d\n", GetSystemMetrics(SM_REMOTESESSION));
    BYTE power[12];
    memset(power, 0xCD, sizeof power);
    BOOL r = GetSystemPowerStatus((SYSTEM_POWER_STATUS *)power);
    printf("power r=%d bytes=", r);
    bytes(power, 12);
    printf("\n");

    for (int wide = 1; wide >= 0; wide--) {
        animation(wide, 8, 8);
        animation(wide, 8, 0);
        animation(wide, 0, 8);
        animation(wide, 0, 0);
        animation(wide, 12, 12);
    }
    SetLastError(0xDEAD);
    r = SystemParametersInfoW(SPI_GETANIMATION, 8, NULL, 0);
    printf("animation null r=%d err=%lu\n", r, GetLastError());
    ANIMATIONINFO before = {sizeof before, 0};
    SystemParametersInfoW(SPI_GETANIMATION, sizeof before, &before, 0);
    set_animation(1);
    set_animation(0);
    set_animation(7);
    SystemParametersInfoW(SPI_SETANIMATION, sizeof before, &before, 0);

    all("default");
    mask("default");
    DWORD old[EFFECTS];
    for (int i = 0; i < (int)EFFECTS; i++)
        old[i] = get(effects[i]);
    for (int i = 0; i < (int)EFFECTS; i++) {
        for (int on = 1; on >= 0; on--) {
            char what[32];
            SetLastError(0xDEAD);
            r = SystemParametersInfoW(effects[i] + 1, 0, (void *)(ULONG_PTR)on, SPIF_UPDATEINIFILE);
            DWORD err = GetLastError();
            sprintf(what, "%#x=%d r=%d err=%lu get=%lu", effects[i], on, r, err, get(effects[i]));
            mask(what);
        }
        SystemParametersInfoW(effects[i] + 1, 0, (void *)(ULONG_PTR)old[i], SPIF_UPDATEINIFILE);
    }
    /* All on, then the master switch off, then on. */
    for (int i = 0; i < (int)EFFECTS; i++)
        SystemParametersInfoW(effects[i] + 1, 0, (void *)(ULONG_PTR)1, 0);
    all("on");
    SystemParametersInfoW(0x103F, 0, (void *)(ULONG_PTR)0, 0);
    all("uieffects off");
    SystemParametersInfoW(0x103F, 0, (void *)(ULONG_PTR)1, 0);
    all("uieffects on");

    RoInitialize(RO_INIT_MULTITHREADED);
    SystemParametersInfoW(0x1043, 0, (void *)(ULONG_PTR)1, 0);
    settings("on");
    SystemParametersInfoW(0x1043, 0, (void *)(ULONG_PTR)0, 0);
    settings("off");
    for (int i = 0; i < (int)EFFECTS; i++)
        SystemParametersInfoW(effects[i] + 1, 0, (void *)(ULONG_PTR)old[i], SPIF_UPDATEINIFILE);
    all("restored");
    mask("restored");
    return 0;
}
