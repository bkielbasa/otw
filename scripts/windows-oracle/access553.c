/* The accessibility settings as programs see them (#553): what
 * SystemParametersInfo answers for high contrast, client-area animation,
 * sticky keys and the message duration (by default, with a short or zero
 * uiParam), what a Unicode and an ANSI top-level window get when each is
 * set with SPIF_UPDATEINIFILE | SPIF_SENDCHANGE, where each is kept
 * (the values under HKCU\Control Panel\Accessibility and
 * HKCU\Control Panel\Desktop), whether a program's write of the registry
 * alone is followed, the text scale factor's value and what writing it
 * does, the system colours with high contrast on, and how sticky keys
 * latch and lock modifiers typed with SendInput (they do not: injected
 * keys pass sticky keys by, see the README).
 *
 *   cl /nologo /W3 access553.c user32.lib advapi32.lib
 */
#include <windows.h>
#include <stdio.h>

static const char *phase = "start";
static HWND win_w, win_a;

static void dump_key(const wchar_t *path)
{
    HKEY key;
    LONG r = RegOpenKeyExW(HKEY_CURRENT_USER, path, 0, KEY_READ, &key);
    printf("key %ls open=%ld\n", path, r);
    if (r)
        return;
    for (DWORD i = 0;; i++) {
        wchar_t name[256];
        BYTE data[1024];
        DWORD name_len = 256, size = sizeof data, type = 0;
        r = RegEnumValueW(key, i, name, &name_len, NULL, &type, data, &size);
        if (r)
            break;
        printf("  value %ls type=%lu size=%lu", name, type, size);
        if ((type == REG_DWORD) && size == 4)
            printf(" dword=%lu", *(DWORD *)data);
        else if (type == REG_SZ || type == REG_EXPAND_SZ)
            printf(" sz=\"%ls\"", (wchar_t *)data);
        else if (type == REG_BINARY) {
            printf(" bin=");
            for (DWORD b = 0; b < size; b++)
                printf("%02x", data[b]);
        }
        printf("\n");
    }
    RegCloseKey(key);
}

static void dump_all(const char *when)
{
    printf("-- registry %s\n", when);
    dump_key(L"Control Panel\\Accessibility");
    dump_key(L"Control Panel\\Accessibility\\HighContrast");
    dump_key(L"Control Panel\\Accessibility\\StickyKeys");
    dump_key(L"Control Panel\\Accessibility\\Keyboard Response");
    dump_key(L"Software\\Microsoft\\Accessibility");
    HKEY key;
    if (!RegOpenKeyExW(HKEY_CURRENT_USER, L"Control Panel\\Desktop", 0, KEY_READ, &key)) {
        BYTE data[64];
        DWORD size = sizeof data, type = 0;
        LONG r = RegQueryValueExW(key, L"UserPreferencesMask", NULL, &type, data, &size);
        printf("key Control Panel\\Desktop UserPreferencesMask r=%ld type=%lu bin=", r, type);
        for (DWORD b = 0; !r && b < size; b++)
            printf("%02x", data[b]);
        printf("\n");
        RegCloseKey(key);
    }
}

static void print_lparam(LPARAM lp, BOOL wide)
{
    if (!lp) {
        printf("lp=0");
        return;
    }
    __try {
        if (wide)
            printf("lp=\"%ls\"", (wchar_t *)lp);
        else
            printf("lp=\"%s\"", (char *)lp);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("lp=%#Ix (not text)", lp);
    }
}

static void log_message(const char *who, UINT msg, WPARAM wp, LPARAM lp, BOOL wide)
{
    switch (msg) {
    case WM_SETTINGCHANGE:
        printf("  [%s] %s WM_SETTINGCHANGE wp=%#Ix ", phase, who, wp);
        print_lparam(lp, wide);
        printf("\n");
        break;
    case WM_SYSCOLORCHANGE:
    case WM_THEMECHANGED:
    case WM_DISPLAYCHANGE:
    case WM_FONTCHANGE:
    case 0x0320: /* WM_DWMCOLORIZATIONCOLORCHANGED */
    case 0x031E: /* WM_DWMCOMPOSITIONCHANGED */
        printf("  [%s] %s message %#x wp=%#Ix lp=%#Ix\n", phase, who, msg, wp, lp);
        break;
    case WM_KEYDOWN:
    case WM_KEYUP:
    case WM_SYSKEYDOWN:
    case WM_SYSKEYUP:
        if (wide)
            printf("  [%s] %s key %s vk=%#Ix lp=%#Ix shift=%#x ctrl=%#x alt=%#x\n", phase, who,
                   msg == WM_KEYDOWN ? "down" : msg == WM_KEYUP ? "up" : msg == WM_SYSKEYDOWN ? "sysdown" : "sysup", wp, lp,
                   (unsigned)(USHORT)GetKeyState(VK_SHIFT), (unsigned)(USHORT)GetKeyState(VK_CONTROL), (unsigned)(USHORT)GetKeyState(VK_MENU));
        break;
    case WM_CHAR:
    case WM_SYSCHAR:
        if (wide)
            printf("  [%s] %s %s %#Ix shift=%#x ctrl=%#x\n", phase, who, msg == WM_CHAR ? "char" : "syschar", wp,
                   (unsigned)(USHORT)GetKeyState(VK_SHIFT), (unsigned)(USHORT)GetKeyState(VK_CONTROL));
        break;
    }
}

static LRESULT CALLBACK proc_w(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
    log_message("W", msg, wp, lp, TRUE);
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static LRESULT CALLBACK proc_a(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
    log_message("A", msg, wp, lp, FALSE);
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static void pump(DWORD ms)
{
    DWORD end = GetTickCount() + ms;
    while ((LONG)(end - GetTickCount()) > 0) {
        MsgWaitForMultipleObjects(0, NULL, FALSE, 20, QS_ALLINPUT);
        MSG m;
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

static void set_phase(const char *name)
{
    phase = name;
    printf("== %s\n", name);
}

static void show_hc(const char *when)
{
    HIGHCONTRASTW hc = {sizeof hc};
    SetLastError(0);
    BOOL r = SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof hc, &hc, 0);
    printf("%s: SPI_GETHIGHCONTRAST r=%d err=%lu cbSize=%u flags=%#lx scheme=%s%ls%s\n", when, r, GetLastError(), hc.cbSize,
           hc.dwFlags, hc.lpszDefaultScheme ? "\"" : "", hc.lpszDefaultScheme ? hc.lpszDefaultScheme : L"(null)",
           hc.lpszDefaultScheme ? "\"" : "");
    HIGHCONTRASTA hca = {sizeof hca};
    r = SystemParametersInfoA(SPI_GETHIGHCONTRAST, sizeof hca, &hca, 0);
    printf("%s: SPI_GETHIGHCONTRAST A r=%d flags=%#lx scheme=%s\n", when, r, hca.dwFlags, hca.lpszDefaultScheme ? hca.lpszDefaultScheme : "(null)");
}

static void show_others(const char *when)
{
    BOOL anim = 7;
    SetLastError(0);
    BOOL r = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &anim, 0);
    printf("%s: SPI_GETCLIENTAREAANIMATION r=%d err=%lu value=%d\n", when, r, GetLastError(), anim);
    STICKYKEYS sk = {sizeof sk};
    SetLastError(0);
    r = SystemParametersInfoW(SPI_GETSTICKYKEYS, sizeof sk, &sk, 0);
    printf("%s: SPI_GETSTICKYKEYS r=%d err=%lu cbSize=%u flags=%#lx\n", when, r, GetLastError(), sk.cbSize, sk.dwFlags);
    ULONG secs = 777;
    SetLastError(0);
    r = SystemParametersInfoW(SPI_GETMESSAGEDURATION, 0, &secs, 0);
    printf("%s: SPI_GETMESSAGEDURATION r=%d err=%lu value=%lu\n", when, r, GetLastError(), secs);
}

static void colours(const char *when)
{
    printf("%s: colours", when);
    for (int i = 0; i <= 30; i++)
        printf(" %d=%06lx", i, GetSysColor(i));
    printf("\n");
}

static void ncm(const char *when)
{
    NONCLIENTMETRICSW m = {sizeof m};
    BOOL r = SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof m, &m, 0);
    printf("%s: SPI_GETNONCLIENTMETRICS r=%d caption=%d menu=%d message %ls %ld status %ld caption font %ld\n", when, r,
           m.iCaptionHeight, m.iMenuHeight, m.lfMessageFont.lfFaceName, m.lfMessageFont.lfHeight, m.lfStatusFont.lfHeight,
           m.lfCaptionFont.lfHeight);
}

static void key(WORD vk, BOOL up)
{
    INPUT in = {0};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = (WORD)MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
    in.ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
    UINT sent = SendInput(1, &in, sizeof in);
    if (sent != 1)
        printf("  SendInput failed %lu\n", GetLastError());
    pump(120);
}

static void tap(WORD vk)
{
    key(vk, FALSE);
    key(vk, TRUE);
}

static void edge_cases(void)
{
    set_phase("argument checks");
    HIGHCONTRASTW hc = {0};
    SetLastError(0);
    BOOL r = SystemParametersInfoW(SPI_GETHIGHCONTRAST, 0, &hc, 0);
    printf("SPI_GETHIGHCONTRAST uiParam=0 cbSize=0: r=%d err=%lu flags=%#lx\n", r, GetLastError(), hc.dwFlags);
    hc.cbSize = sizeof hc;
    SetLastError(0);
    r = SystemParametersInfoW(SPI_GETHIGHCONTRAST, 0, &hc, 0);
    printf("SPI_GETHIGHCONTRAST uiParam=0 cbSize=ok: r=%d err=%lu flags=%#lx\n", r, GetLastError(), hc.dwFlags);
    hc.cbSize = 0;
    SetLastError(0);
    r = SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof hc, &hc, 0);
    printf("SPI_GETHIGHCONTRAST uiParam=ok cbSize=0: r=%d err=%lu flags=%#lx\n", r, GetLastError(), hc.dwFlags);
    STICKYKEYS sk = {0};
    SetLastError(0);
    r = SystemParametersInfoW(SPI_GETSTICKYKEYS, 0, &sk, 0);
    printf("SPI_GETSTICKYKEYS uiParam=0 cbSize=0: r=%d err=%lu flags=%#lx\n", r, GetLastError(), sk.dwFlags);
    sk.cbSize = sizeof sk;
    SetLastError(0);
    r = SystemParametersInfoW(SPI_GETSTICKYKEYS, 0, &sk, 0);
    printf("SPI_GETSTICKYKEYS uiParam=0 cbSize=ok: r=%d err=%lu flags=%#lx\n", r, GetLastError(), sk.dwFlags);
    sk.cbSize = 0;
    SetLastError(0);
    r = SystemParametersInfoW(SPI_GETSTICKYKEYS, sizeof sk, &sk, 0);
    printf("SPI_GETSTICKYKEYS uiParam=ok cbSize=0: r=%d err=%lu flags=%#lx\n", r, GetLastError(), sk.dwFlags);
    SetLastError(0);
    r = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, NULL, 0);
    printf("SPI_GETCLIENTAREAANIMATION null: r=%d err=%lu\n", r, GetLastError());
    SetLastError(0);
    r = SystemParametersInfoW(SPI_GETMESSAGEDURATION, 0, NULL, 0);
    printf("SPI_GETMESSAGEDURATION null: r=%d err=%lu\n", r, GetLastError());
    SetLastError(0);
    r = SystemParametersInfoW(SPI_SETMESSAGEDURATION, 0, (PVOID)0, 0);
    printf("SPI_SETMESSAGEDURATION 0: r=%d err=%lu\n", r, GetLastError());
    SetLastError(0);
    r = SystemParametersInfoW(SPI_SETMESSAGEDURATION, 0, (PVOID)100000, 0);
    printf("SPI_SETMESSAGEDURATION 100000: r=%d err=%lu\n", r, GetLastError());
    show_others("after the argument checks");
}

static void typing(const char *name, const WORD *keys, int n)
{
    /* Each entry: a VK; high bit set = key down only, 0x4000 = key up only. */
    set_phase(name);
    SetForegroundWindow(win_w);
    SetFocus(win_w);
    pump(200);
    for (int i = 0; i < n; i++) {
        WORD k = keys[i];
        if (k & 0x8000)
            key(k & 0xFF, FALSE);
        else if (k & 0x4000)
            key(k & 0xFF, TRUE);
        else
            tap(k);
    }
    pump(300);
    show_others(name);
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    OSVERSIONINFOW v = {sizeof v};
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    printf("windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
    WNDCLASSW cw = {0};
    cw.lpfnWndProc = proc_w;
    cw.lpszClassName = L"Access553W";
    RegisterClassW(&cw);
    WNDCLASSA ca = {0};
    ca.lpfnWndProc = proc_a;
    ca.lpszClassName = "Access553A";
    RegisterClassA(&ca);
    win_w = CreateWindowW(L"Access553W", L"W", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 300, 200, NULL, NULL, NULL, NULL);
    win_a = CreateWindowA("Access553A", "A", WS_OVERLAPPEDWINDOW, 400, 0, 200, 100, NULL, NULL, NULL, NULL);
    pump(500);

    dump_all("at the start");
    show_hc("default");
    show_others("default");
    ncm("default");
    colours("default");
    ULONG secs = 5;
    SystemParametersInfoW(SPI_GETMESSAGEDURATION, 0, &secs, 0);
    edge_cases();

    /* Client-area animation off and on again. */
    BOOL anim = TRUE;
    SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &anim, 0);
    set_phase("SPI_SETCLIENTAREAANIMATION flip");
    printf("r=%d\n", SystemParametersInfoW(SPI_SETCLIENTAREAANIMATION, 0, (PVOID)(INT_PTR)!anim, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE));
    pump(1500);
    show_others("after the flip");
    dump_all("after the animation flip");
    set_phase("SPI_SETCLIENTAREAANIMATION restore");
    printf("r=%d\n", SystemParametersInfoW(SPI_SETCLIENTAREAANIMATION, 0, (PVOID)(INT_PTR)anim, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE));
    pump(1500);

    /* The message duration: set, set without saving or telling, written
     * to the registry alone. */
    set_phase("SPI_SETMESSAGEDURATION 30");
    printf("r=%d\n", SystemParametersInfoW(SPI_SETMESSAGEDURATION, 0, (PVOID)30, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE));
    pump(1500);
    show_others("after 30");
    dump_all("after the duration of 30");
    set_phase("SPI_SETMESSAGEDURATION 7 flags 0");
    printf("r=%d\n", SystemParametersInfoW(SPI_SETMESSAGEDURATION, 0, (PVOID)7, 0));
    pump(1000);
    show_others("after 7 unsaved");
    dump_key(L"Control Panel\\Accessibility");
    set_phase("registry MessageDuration 12");
    {
        HKEY k;
        DWORD twelve = 12;
        if (!RegOpenKeyExW(HKEY_CURRENT_USER, L"Control Panel\\Accessibility", 0, KEY_SET_VALUE, &k)) {
            printf("write r=%ld\n", RegSetValueExW(k, L"MessageDuration", 0, REG_DWORD, (BYTE *)&twelve, 4));
            RegCloseKey(k);
        }
    }
    pump(2000);
    show_others("after the registry write");
    set_phase("SPI_SETMESSAGEDURATION restore");
    printf("r=%d\n", SystemParametersInfoW(SPI_SETMESSAGEDURATION, 0, (PVOID)(ULONG_PTR)secs, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE));
    pump(1000);

    /* High contrast on, then off. */
    HIGHCONTRASTW hc = {sizeof hc};
    SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof hc, &hc, 0);
    DWORD hc_flags = hc.dwFlags;
    set_phase("SPI_SETHIGHCONTRAST on");
    hc.dwFlags = hc_flags | HCF_HIGHCONTRASTON;
    hc.lpszDefaultScheme = NULL;
    printf("r=%d err=%lu\n", SystemParametersInfoW(SPI_SETHIGHCONTRAST, sizeof hc, &hc, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE), GetLastError());
    pump(8000);
    show_hc("high contrast on");
    colours("high contrast on");
    ncm("high contrast on");
    dump_all("with high contrast on");
    set_phase("SPI_SETHIGHCONTRAST off");
    hc.cbSize = sizeof hc;
    hc.dwFlags = hc_flags & ~HCF_HIGHCONTRASTON;
    hc.lpszDefaultScheme = NULL;
    printf("r=%d err=%lu\n", SystemParametersInfoW(SPI_SETHIGHCONTRAST, sizeof hc, &hc, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE), GetLastError());
    pump(8000);
    show_hc("high contrast off");
    colours("high contrast off");
    /* Sticky keys on, typing, off. */
    STICKYKEYS sk = {sizeof sk};
    SystemParametersInfoW(SPI_GETSTICKYKEYS, sizeof sk, &sk, 0);
    DWORD sk_flags = sk.dwFlags;
    set_phase("SPI_SETSTICKYKEYS on");
    sk.dwFlags = sk_flags | SKF_STICKYKEYSON;
    printf("r=%d\n", SystemParametersInfoW(SPI_SETSTICKYKEYS, sizeof sk, &sk, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE));
    pump(1500);
    show_others("sticky on");
    dump_all("with sticky keys on");
    {
        static const WORD latch[] = {VK_SHIFT, 'A', 'A'};
        typing("typing: shift tapped, a, a", latch, 3);
        static const WORD lock[] = {VK_SHIFT, VK_SHIFT, 'A', 'A', VK_SHIFT, 'A'};
        typing("typing: shift twice, a, a, shift, a", lock, 6);
        static const WORD ctrl[] = {VK_CONTROL, 'C', 'C'};
        typing("typing: ctrl tapped, c, c", ctrl, 3);
        static const WORD two[] = {VK_CONTROL, VK_SHIFT, 'A', 'A'};
        typing("typing: ctrl, shift, a, a", two, 4);
        static const WORD held[] = {0x8000 | VK_SHIFT, 'B', 0x4000 | VK_SHIFT, 'B'};
        typing("typing: shift held with b, b", held, 4);
    }
    SystemParametersInfoW(SPI_GETSTICKYKEYS, sizeof sk, &sk, 0);
    printf("after typing sticky flags=%#lx\n", sk.dwFlags);
    set_phase("SPI_SETSTICKYKEYS restore");
    sk.dwFlags = sk_flags;
    printf("r=%d\n", SystemParametersInfoW(SPI_SETSTICKYKEYS, sizeof sk, &sk, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE));
    pump(1500);
    show_others("sticky restored");
    {
        static const WORD plain[] = {VK_SHIFT, 'A'};
        typing("typing with sticky keys off: shift tapped, a", plain, 2);
    }

    /* The text scale factor, written as Settings keeps it. */
    {
        HKEY k;
        DWORD old = 0, size = 4, type = 0;
        LONG had = RegGetValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Accessibility", L"TextScaleFactor", RRF_RT_REG_DWORD, &type, &old, &size);
        printf("TextScaleFactor had=%ld value=%lu\n", had, old);
        set_phase("registry TextScaleFactor 150");
        if (!RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Accessibility", 0, NULL, 0, KEY_SET_VALUE, NULL, &k, NULL)) {
            DWORD v150 = 150;
            printf("write r=%ld\n", RegSetValueExW(k, L"TextScaleFactor", 0, REG_DWORD, (BYTE *)&v150, 4));
            pump(3000);
            ncm("after TextScaleFactor 150");
            if (had == 0)
                RegSetValueExW(k, L"TextScaleFactor", 0, REG_DWORD, (BYTE *)&old, 4);
            else
                RegDeleteValueW(k, L"TextScaleFactor");
            RegCloseKey(k);
        }
        pump(1000);
    }

    dump_all("at the end");
    fflush(stdout);
    DestroyWindow(win_w);
    DestroyWindow(win_a);
    return 0;
}
