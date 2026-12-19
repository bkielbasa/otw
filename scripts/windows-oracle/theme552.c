/* What a program sees of the light and dark themes (#552): the values
 * under HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize
 * (their names, types and data), whether writing them alone tells any
 * window, and what a Unicode and an ANSI top-level window get when
 * WM_SETTINGCHANGE "ImmersiveColorSet" is broadcast (SendMessageTimeoutW,
 * SendMessageTimeoutA, SendNotifyMessageW). uxtheme's ShouldAppsUseDarkMode
 * (ordinal 132) is asked before and after each write.
 *
 *   cl /nologo /W3 theme552.c user32.lib advapi32.lib
 */
#include <windows.h>
#include <stdio.h>

static const wchar_t *KEY = L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
static const char *phase = "start";

typedef BOOL(WINAPI *ShouldFn)(void);
static ShouldFn should_dark;

static void dump_key(void)
{
    HKEY key;
    LONG r = RegOpenKeyExW(HKEY_CURRENT_USER, KEY, 0, KEY_READ, &key);
    printf("key open=%ld\n", r);
    if (r)
        return;
    for (DWORD i = 0;; i++) {
        wchar_t name[256];
        BYTE data[512];
        DWORD name_len = 256, size = sizeof data, type = 0;
        r = RegEnumValueW(key, i, name, &name_len, NULL, &type, data, &size);
        if (r)
            break;
        printf("value %ls type=%lu size=%lu", name, type, size);
        if (type == REG_DWORD && size == 4)
            printf(" dword=%lu", *(DWORD *)data);
        else if (type == REG_SZ)
            printf(" sz=%ls", (wchar_t *)data);
        printf("\n");
    }
    RegCloseKey(key);
}

static DWORD get(const wchar_t *name, LONG *result)
{
    DWORD data = 0, size = sizeof data, type = 0;
    *result = RegGetValueW(HKEY_CURRENT_USER, KEY, name, RRF_RT_ANY, &type, &data, &size);
    return data;
}

static void set(const wchar_t *name, DWORD value)
{
    HKEY key;
    LONG r = RegCreateKeyExW(HKEY_CURRENT_USER, KEY, 0, NULL, 0, KEY_SET_VALUE, NULL, &key, NULL);
    if (!r) {
        r = RegSetValueExW(key, name, 0, REG_DWORD, (BYTE *)&value, 4);
        RegCloseKey(key);
    }
    printf("set %ls=%lu: %ld\n", name, value, r);
}

static void log_message(const char *who, HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, BOOL wide)
{
    switch (msg) {
    case WM_SETTINGCHANGE:
        if (!lp)
            printf("  [%s] %s WM_SETTINGCHANGE wp=%Iu lp=0\n", phase, who, wp);
        else if (wide)
            printf("  [%s] %s WM_SETTINGCHANGE wp=%Iu lp=\"%ls\"\n", phase, who, wp, (wchar_t *)lp);
        else
            printf("  [%s] %s WM_SETTINGCHANGE wp=%Iu lp=\"%s\"\n", phase, who, wp, (char *)lp);
        break;
    case WM_THEMECHANGED:
    case WM_SYSCOLORCHANGE:
    case 0x0320: /* WM_DWMCOLORIZATIONCOLORCHANGED */
    case 0x031E: /* WM_DWMCOMPOSITIONCHANGED */
        printf("  [%s] %s message %#x wp=%#Ix lp=%#Ix\n", phase, who, msg, wp, lp);
        break;
    }
    (void)hwnd;
}

static LRESULT CALLBACK proc_w(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
    log_message("W", hwnd, msg, wp, lp, TRUE);
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static LRESULT CALLBACK proc_a(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
    log_message("A", hwnd, msg, wp, lp, FALSE);
    return DefWindowProcA(hwnd, msg, wp, lp);
}

static void pump(DWORD ms)
{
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

static void ask(const char *when)
{
    LONG r1, r2;
    DWORD apps = get(L"AppsUseLightTheme", &r1), system = get(L"SystemUsesLightTheme", &r2);
    printf("%s: AppsUseLightTheme=%lu (%ld) SystemUsesLightTheme=%lu (%ld) ShouldAppsUseDarkMode=%d\n", when, apps, r1, system, r2,
           should_dark ? should_dark() : -1);
}

int main(void)
{
    HMODULE ux = LoadLibraryW(L"uxtheme.dll");
    should_dark = ux ? (ShouldFn)GetProcAddress(ux, MAKEINTRESOURCEA(132)) : NULL;
    OSVERSIONINFOW v = {sizeof v};
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    printf("windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
    dump_key();
    ask("before");

    WNDCLASSW cw = {0};
    cw.lpfnWndProc = proc_w;
    cw.lpszClassName = L"Theme552W";
    RegisterClassW(&cw);
    WNDCLASSA ca = {0};
    ca.lpfnWndProc = proc_a;
    ca.lpszClassName = "Theme552A";
    RegisterClassA(&ca);
    HWND w = CreateWindowW(L"Theme552W", L"W", WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, NULL, NULL, NULL, NULL);
    HWND a = CreateWindowA("Theme552A", "A", WS_OVERLAPPEDWINDOW, 300, 0, 200, 100, NULL, NULL, NULL, NULL);
    printf("windows %p (unicode %d) %p (unicode %d)\n", (void *)w, IsWindowUnicode(w), (void *)a, IsWindowUnicode(a));
    pump(500);

    LONG r;
    DWORD apps = get(L"AppsUseLightTheme", &r);
    BOOL apps_there = r == 0;
    DWORD system = get(L"SystemUsesLightTheme", &r);
    BOOL system_there = r == 0;

    phase = "write AppsUseLightTheme";
    printf("%s\n", phase);
    set(L"AppsUseLightTheme", apps_there ? !apps : 0);
    pump(3000);
    ask("after the apps write");

    phase = "write SystemUsesLightTheme";
    printf("%s\n", phase);
    set(L"SystemUsesLightTheme", system_there ? !system : 0);
    pump(3000);
    ask("after the system write");

    phase = "SendMessageTimeoutW";
    printf("%s\n", phase);
    DWORD_PTR result = 0;
    LRESULT sent = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, (LPARAM)L"ImmersiveColorSet", SMTO_ABORTIFHUNG, 5000, &result);
    printf("returned %Id result %Iu\n", sent, result);
    pump(500);

    phase = "SendMessageTimeoutA";
    printf("%s\n", phase);
    sent = SendMessageTimeoutA(HWND_BROADCAST, WM_SETTINGCHANGE, 0, (LPARAM) "ImmersiveColorSet", SMTO_ABORTIFHUNG, 5000, &result);
    printf("returned %Id result %Iu\n", sent, result);
    pump(500);

    phase = "SendNotifyMessageW";
    printf("%s\n", phase);
    printf("returned %d\n", SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, (LPARAM)L"ImmersiveColorSet"));
    pump(1000);

    phase = "restore";
    printf("%s\n", phase);
    if (apps_there)
        set(L"AppsUseLightTheme", apps);
    if (system_there)
        set(L"SystemUsesLightTheme", system);
    pump(3000);
    ask("restored");
    fflush(stdout);
    DestroyWindow(w);
    DestroyWindow(a);
    return 0;
}
