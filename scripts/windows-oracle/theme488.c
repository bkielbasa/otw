/* The visual style as programs measure it, and the dark mode a program
 * follows, for #488, #1029 and #1030:
 *
 *   cl /nologo /W3 theme488.c uxtheme.lib user32.lib gdi32.lib advapi32.lib dwmapi.lib
 *   theme488.exe > out\theme488.txt
 *
 * Part "parts" (#488): for each class (the ones OTW's style has and the
 * ones it had not), whether OpenThemeData gives a handle, and for each
 * part IsThemePartDefined says is there: GetThemePartSize (TS_MIN,
 * TS_TRUE, TS_DRAW in a 100x40 rectangle), GetThemeMargins (sizing,
 * content), GetThemeFont, the text, fill, border and glyph colours,
 * TMT_BORDERSIZE and TMT_BGTYPE in state 1, and each other state (up to
 * 20) whose answers differ from state 1's.
 * Part "dark" (#1029): which of uxtheme's ordinals 100-141 there are;
 * SetPreferredAppMode's (135) answers; ShouldAppsUseDarkMode (132),
 * ShouldSystemUseDarkMode (138) and IsDarkModeAllowedForApp (139) for
 * each app mode and each value of AppsUseLightTheme and
 * SystemUsesLightTheme, before and after RefreshImmersiveColorPolicyState
 * (104); AllowDarkModeForWindow (133) and IsDarkModeAllowedForWindow (137)
 * on a window, a child, NULL, the desktop and a destroyed window in each app mode, and the
 * window properties it leaves; FlushMenuThemes (136); the messages a
 * window gets meanwhile.
 * Part "dwm" (#1030): DwmGetColorizationColor, DwmIsCompositionEnabled,
 * the values under HKCU\Software\Microsoft\Windows\DWM and
 * ...\Explorer\Accent, and WM_DWMCOLORIZATIONCOLORCHANGED's parameters
 * when AppsUseLightTheme is written. */
#define UNICODE
#define _UNICODE
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <dwmapi.h>
#include <stdio.h>
#include <string.h>
#include <uxtheme.h>
#include <vssym32.h>

#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static const char *CLASSES[] = {
    /* OTW's style has these. */
    "BUTTON", "EDIT", "SCROLLBAR", "TAB", "PROGRESS", "TOOLBAR", "REBAR", "HEADER", "LISTVIEW", "TREEVIEW", "COMBOBOX",
    "STATUS", "SPIN", "TRACKBAR", "WINDOW", "TOOLTIP", "LISTBOX",
    /* #488's list, and others vssym32.h names. */
    "MENU", "TEXTSTYLE", "TASKDIALOG", "AEROWIZARD", "NAVIGATION", "LINK", "EXPLORERBAR", "FLYOUT", "MONTHCAL",
    "DATEPICKER", "CONTROLPANEL", "PAGE", "GLOBALS", "DRAGDROP", "STARTPANEL", "TASKBAND", "TRAYNOTIFY",
    "COMMUNICATIONS", "EMPTYMARKUP", "CLOCK", "TASKBAR", "STATIC", "MENUBAND", "SEARCHEDITBOX", "ADDRESSBAND",
    "BREADCRUMBBAR", "COMBOBOXEX", "LISTVIEWPOPUP", "ITEMSVIEW", "PREVIEWPANE", "DWMWINDOW", "USERTILE",
    "Explorer::TreeView", "Explorer::ListView", "DarkMode_Explorer::TreeView", "DarkMode_Explorer::Button",
    "DarkMode_CFD::Combobox", "DarkMode_Explorer::ScrollBar",
};

static void color_text(char *out, size_t size, HTHEME theme, int part, int state, int prop) {
    COLORREF c;
    if (GetThemeColor(theme, part, state, prop, &c) == S_OK)
        _snprintf(out, size, "#%02X%02X%02X", GetRValue(c), GetGValue(c), GetBValue(c));
    else
        _snprintf(out, size, "-");
}

/* One state's answers as text. */
static void describe(char *out, size_t size, HTHEME theme, HDC dc, int part, int state) {
    char text[16], fill[16], border[16], glyph[16], font[96], sz[3][32], marg[2][48], misc[48];
    SIZE s;
    RECT r = {0, 0, 100, 40};
    for (int k = 0; k < 3; k++) {
        HRESULT hr = GetThemePartSize(theme, dc, part, state, k == 2 ? &r : NULL, (enum THEMESIZE)k, &s);
        if (hr == S_OK)
            _snprintf(sz[k], sizeof sz[k], "%ldx%ld", s.cx, s.cy);
        else
            _snprintf(sz[k], sizeof sz[k], "%08lX", (unsigned long)hr);
    }
    int props[2] = {TMT_SIZINGMARGINS, TMT_CONTENTMARGINS};
    for (int k = 0; k < 2; k++) {
        MARGINS m = {0};
        HRESULT hr = GetThemeMargins(theme, dc, part, state, props[k], &r, &m);
        if (hr == S_OK)
            _snprintf(marg[k], sizeof marg[k], "%d,%d,%d,%d", m.cxLeftWidth, m.cxRightWidth, m.cyTopHeight, m.cyBottomHeight);
        else
            _snprintf(marg[k], sizeof marg[k], "-");
    }
    LOGFONTW lf;
    if (GetThemeFont(theme, dc, part, state, TMT_FONT, &lf) == S_OK)
        _snprintf(font, sizeof font, "%ls/%ld/%ld/%d", lf.lfFaceName, lf.lfHeight, lf.lfWeight, lf.lfItalic);
    else
        _snprintf(font, sizeof font, "-");
    color_text(text, sizeof text, theme, part, state, TMT_TEXTCOLOR);
    color_text(fill, sizeof fill, theme, part, state, TMT_FILLCOLOR);
    color_text(border, sizeof border, theme, part, state, TMT_BORDERCOLOR);
    color_text(glyph, sizeof glyph, theme, part, state, TMT_GLYPHTEXTCOLOR);
    int bsize = -1, bg = -1;
    if (GetThemeInt(theme, part, state, TMT_BORDERSIZE, &bsize) != S_OK)
        bsize = -1;
    if (GetThemeEnumValue(theme, part, state, TMT_BGTYPE, &bg) != S_OK)
        bg = -1;
    _snprintf(misc, sizeof misc, "bsize=%d bg=%d", bsize, bg);
    _snprintf(out, size, "min=%s true=%s draw=%s sizing=%s content=%s font=%s text=%s fill=%s border=%s glyph=%s %s", sz[0], sz[1], sz[2],
              marg[0], marg[1], font, text, fill, border, glyph, misc);
}

static void parts(void) {
    printf("== parts\n");
    HDC dc = GetDC(NULL);
    printf("dpi %d themeactive %d appthemed %d\n", GetDeviceCaps(dc, LOGPIXELSY), IsThemeActive(), IsAppThemed());
    for (size_t c = 0; c < sizeof CLASSES / sizeof *CLASSES; c++) {
        wchar_t name[64];
        MultiByteToWideChar(CP_ACP, 0, CLASSES[c], -1, name, 64);
        HTHEME theme = OpenThemeData(NULL, name);
        printf("class %s open=%d\n", CLASSES[c], theme != NULL);
        if (!theme)
            continue;
        for (int part = 0; part <= 40; part++) {
            int defined = IsThemePartDefined(theme, part, 0);
            if (!defined && part != 0)
                continue;
            char first[512], other[512];
            describe(first, sizeof first, theme, dc, part, 1);
            printf("part %s %d def=%d %s\n", CLASSES[c], part, defined, first);
            for (int state = 2; state <= 20; state++) {
                describe(other, sizeof other, theme, dc, part, state);
                if (strcmp(first, other))
                    printf("  state %d %s\n", state, other);
            }
        }
        CloseThemeData(theme);
    }
    ReleaseDC(NULL, dc);
}

/* ── dark mode ── */

static const wchar_t *PERSONALIZE = L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
static const char *phase = "start";

typedef UINT64(WINAPI *Fn0)(void);
typedef UINT64(WINAPI *Fn1)(UINT64);
typedef UINT64(WINAPI *Fn2)(UINT64, UINT64);
static FARPROC ord[200];

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_SETTINGCHANGE:
        printf("  [%s] %p WM_SETTINGCHANGE wp=%Iu lp=\"%ls\"\n", phase, (void *)hwnd, wp, lp ? (wchar_t *)lp : L"(null)");
        break;
    case WM_THEMECHANGED:
    case WM_SYSCOLORCHANGE:
    case 0x0320:
    case 0x031E:
    case 0x02E0: /* WM_DPICHANGED */
    case WM_NCPAINT:
        printf("  [%s] %p message %#x wp=%#Ix lp=%#Ix\n", phase, (void *)hwnd, msg, wp, lp);
        break;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void pump(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    while ((LONG)(end - GetTickCount()) > 0) {
        MsgWaitForMultipleObjects(0, NULL, FALSE, 50, QS_ALLINPUT);
        MSG m;
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

static DWORD get_value(const wchar_t *key, const wchar_t *name, LONG *result) {
    DWORD data = 0, size = sizeof data, type = 0;
    *result = RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_ANY, &type, &data, &size);
    return data;
}

static void set_value(const wchar_t *name, DWORD value) {
    HKEY key;
    LONG r = RegCreateKeyExW(HKEY_CURRENT_USER, PERSONALIZE, 0, NULL, 0, KEY_SET_VALUE, NULL, &key, NULL);
    if (!r) {
        r = RegSetValueExW(key, name, 0, REG_DWORD, (BYTE *)&value, 4);
        RegCloseKey(key);
    }
    printf("set %ls=%lu: %ld\n", name, value, r);
}

static void dump_key(const wchar_t *path) {
    HKEY key;
    LONG r = RegOpenKeyExW(HKEY_CURRENT_USER, path, 0, KEY_READ, &key);
    printf("key %ls open=%ld\n", path, r);
    if (r)
        return;
    for (DWORD i = 0;; i++) {
        wchar_t name[256];
        BYTE data[512];
        DWORD name_len = 256, size = sizeof data, type = 0;
        if (RegEnumValueW(key, i, name, &name_len, NULL, &type, data, &size))
            break;
        printf("value %ls type=%lu size=%lu", name, type, size);
        if (type == REG_DWORD && size == 4)
            printf(" dword=%#lx", *(DWORD *)data);
        else if (type == REG_SZ)
            printf(" sz=%ls", (wchar_t *)data);
        else if (type == REG_BINARY)
            for (DWORD k = 0; k < size && k < 64; k++)
                printf("%s%02x", k ? "" : " bin=", data[k]);
        printf("\n");
    }
    RegCloseKey(key);
}

static INT64 call0(int n) { return ord[n] ? (INT64)((Fn0)ord[n])() : -1; }

static void ask(const char *when) {
    LONG r;
    DWORD apps = get_value(PERSONALIZE, L"AppsUseLightTheme", &r);
    DWORD sys = get_value(PERSONALIZE, L"SystemUsesLightTheme", &r);
    printf("%s: apps=%lu system=%lu 132=%#llx 138=%#llx 139=%#llx\n", when, apps, sys, (unsigned long long)call0(132),
           (unsigned long long)call0(138), (unsigned long long)call0(139));
}

static BOOL CALLBACK prop_enum(HWND hwnd, LPWSTR name, HANDLE data, ULONG_PTR param) {
    (void)hwnd;
    (void)param;
    if ((ULONG_PTR)name < 0x10000)
        printf("    prop #%Iu = %p\n", (ULONG_PTR)name, data);
    else
        printf("    prop %ls = %p\n", name, data);
    return TRUE;
}

static void window_props(const char *what, HWND hwnd) {
    printf("  props of %s:\n", what);
    EnumPropsExW(hwnd, prop_enum, 0);
}

static void dark(void) {
    printf("== dark\n");
    HMODULE ux = LoadLibraryW(L"uxtheme.dll");
    printf("uxtheme %p\n", (void *)ux);
    printf("ordinals:");
    for (int n = 1; n < 200; n++) {
        ord[n] = GetProcAddress(ux, MAKEINTRESOURCEA(n));
        if (ord[n])
            printf(" %d", n);
    }
    printf("\n");
    /* The named ones they might be. */
    const char *names[] = {"ShouldAppsUseDarkMode", "AllowDarkModeForWindow", "SetPreferredAppMode", "AllowDarkModeForApp",
                           "RefreshImmersiveColorPolicyState", "FlushMenuThemes", "IsDarkModeAllowedForWindow",
                           "ShouldSystemUseDarkMode", "IsDarkModeAllowedForApp", "SetWindowThemeAttribute",
                           "GetImmersiveColorFromColorSetEx"};
    for (int k = 0; k < (int)(sizeof names / sizeof *names); k++)
        printf("by name %s %d\n", names[k], GetProcAddress(ux, names[k]) != NULL);

    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.lpszClassName = L"Theme488";
    RegisterClassW(&wc);
    HWND top = CreateWindowW(L"Theme488", L"top", WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, NULL, NULL, NULL, NULL);
    HWND child = CreateWindowW(L"Theme488", L"child", WS_CHILD | WS_VISIBLE, 0, 0, 50, 50, top, NULL, NULL, NULL);
    HWND gone = CreateWindowW(L"Theme488", L"gone", WS_OVERLAPPEDWINDOW, 0, 0, 30, 20, NULL, NULL, NULL, NULL);
    DestroyWindow(gone);
    pump(300);

    LONG r1, r2;
    DWORD apps = get_value(PERSONALIZE, L"AppsUseLightTheme", &r1);
    DWORD sys = get_value(PERSONALIZE, L"SystemUsesLightTheme", &r2);
    printf("saved apps=%lu (%ld) system=%lu (%ld)\n", apps, r1, sys, r2);
    ask("start");

    phase = "app modes";
    if (ord[135]) {
        UINT64 modes[] = {1, 1, 2, 3, 0, 4, 5, 0xFFFFFFFF, 2, 0};
        for (int k = 0; k < 10; k++) {
            UINT64 before = ((Fn1)ord[135])(modes[k]);
            printf("SetPreferredAppMode(%llu) = %#llx\n", (unsigned long long)modes[k], (unsigned long long)before);
        }
    }
    for (int mode = 0; mode <= 3; mode++) {
        for (int light = 0; light <= 1; light++) {
            phase = "modes";
            UINT64 prev = ord[135] ? ((Fn1)ord[135])(mode) : 0;
            set_value(L"AppsUseLightTheme", light);
            set_value(L"SystemUsesLightTheme", !light);
            pump(200);
            char when[64];
            _snprintf(when, sizeof when, "mode %d (was %llu) light %d", mode, (unsigned long long)prev, light);
            ask(when);
            call0(104);
            _snprintf(when, sizeof when, "mode %d light %d refreshed", mode, light);
            ask(when);
        }
    }
    if (ord[135])
        ((Fn1)ord[135])(0);

    phase = "windows";
    if (ord[133] && ord[137]) {
        HWND hwnds[] = {top, child, NULL, GetDesktopWindow(), gone};
        const char *what[] = {"top", "child", "null", "desktop", "destroyed"};
        /* In each app mode: Default, AllowDark, ForceDark, ForceLight. */
        for (int mode = 0; mode <= 3; mode++) {
            ((Fn1)ord[135])(mode);
            printf("app mode %d\n", mode);
            for (int k = 0; k < 5; k++) {
                UINT64 before = ((Fn1)ord[137])((UINT64)hwnds[k]);
                SetLastError(0);
                UINT64 on = ((Fn2)ord[133])((UINT64)hwnds[k], 1);
                DWORD e1 = GetLastError();
                UINT64 now = ((Fn1)ord[137])((UINT64)hwnds[k]);
                UINT64 on2 = ((Fn2)ord[133])((UINT64)hwnds[k], 1);
                if (k == 0 && mode == 0)
                    window_props("top after allow", top);
                SetLastError(0);
                UINT64 off = ((Fn2)ord[133])((UINT64)hwnds[k], 0);
                DWORD e2 = GetLastError();
                UINT64 after = ((Fn1)ord[137])((UINT64)hwnds[k]);
                UINT64 two = ((Fn2)ord[133])((UINT64)hwnds[k], 2);
                UINT64 after2 = ((Fn1)ord[137])((UINT64)hwnds[k]);
                UINT64 back = ((Fn2)ord[133])((UINT64)hwnds[k], 0);
                UINT64 after3 = ((Fn1)ord[137])((UINT64)hwnds[k]);
                printf("%s: allowed=%#llx allow(1)=%#llx err=%lu allowed=%#llx again=%#llx allow(0)=%#llx err=%lu allowed=%#llx allow(2)=%#llx allowed=%#llx allow(0)=%#llx allowed=%#llx\n",
                       what[k], (unsigned long long)before, (unsigned long long)on, e1, (unsigned long long)now, (unsigned long long)on2,
                       (unsigned long long)off, e2, (unsigned long long)after, (unsigned long long)two, (unsigned long long)after2,
                       (unsigned long long)back, (unsigned long long)after3);
                if (k == 0 && mode == 0)
                    window_props("top after disallow", top);
            }
        }
        ((Fn1)ord[135])(0);
        /* With dark mode allowed for the app and the window, and the apps dark. */
        ((Fn1)ord[135])(1);
        set_value(L"AppsUseLightTheme", 0);
        ((Fn2)ord[133])((UINT64)top, 1);
        pump(300);
        phase = "after allow, dark";
        call0(104);
        printf("SetWindowTheme DarkMode_Explorer: %#lx\n", (unsigned long)SetWindowTheme(top, L"DarkMode_Explorer", NULL));
        pump(300);
        ask("allowed dark");
        ((Fn1)ord[135])(0);
    }
    phase = "flush menu themes";
    printf("136 = %#llx\n", (unsigned long long)call0(136));
    pump(300);
    phase = "refresh";
    printf("104 = %#llx\n", (unsigned long long)call0(104));
    pump(300);

    phase = "restore";
    if (!r1)
        set_value(L"AppsUseLightTheme", apps);
    if (!r2)
        set_value(L"SystemUsesLightTheme", sys);
    pump(2000);
    ask("restored");

    /* ── dwm ── */
    printf("== dwm\n");
    phase = "dwm";
    DWORD color = 0;
    BOOL opaque = 7, comp = 7;
    HRESULT hr = DwmGetColorizationColor(&color, &opaque);
    printf("DwmGetColorizationColor hr=%#lx color=%#lx opaque=%d\n", (unsigned long)hr, color, opaque);
    hr = DwmIsCompositionEnabled(&comp);
    printf("DwmIsCompositionEnabled hr=%#lx %d\n", (unsigned long)hr, comp);
    dump_key(L"Software\\Microsoft\\Windows\\DWM");
    dump_key(L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent");
    dump_key(PERSONALIZE);
    printf("COLOR_HIGHLIGHT %#lx COLOR_HOTLIGHT %#lx COLOR_ACTIVECAPTION %#lx\n", GetSysColor(COLOR_HIGHLIGHT), GetSysColor(COLOR_HOTLIGHT),
           GetSysColor(COLOR_ACTIVECAPTION));
    phase = "dwm write AppsUseLightTheme";
    set_value(L"AppsUseLightTheme", apps ? 0 : 1);
    pump(2000);
    hr = DwmGetColorizationColor(&color, &opaque);
    printf("after: DwmGetColorizationColor hr=%#lx color=%#lx opaque=%d\n", (unsigned long)hr, color, opaque);
    phase = "dwm restore";
    set_value(L"AppsUseLightTheme", apps);
    pump(2000);
    fflush(stdout);
    DestroyWindow(top);
}

int main(void) {
    typedef LONG(WINAPI * RtlGetVersionFn)(OSVERSIONINFOW *);
    OSVERSIONINFOW v = {sizeof v};
    RtlGetVersionFn get = (RtlGetVersionFn)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "RtlGetVersion");
    if (get)
        get(&v);
    printf("windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
    parts();
    dark();
    return 0;
}
