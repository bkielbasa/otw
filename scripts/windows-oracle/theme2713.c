/* theme2713.c: which of a class's themes a program in the dark app mode is
 * given, class by class (#2713; menu2654.c did the menus).
 *
 *   theme2713 APPS_LIGHT MODE
 *
 * APPS_LIGHT is written to the user's AppsUseLightTheme first (0 or 1);
 * MODE is given to SetPreferredAppMode (uxtheme's ordinal 135; "-" does not
 * call it), then RefreshImmersiveColorPolicyState (104) and FlushMenuThemes
 * (136). One line per class list and window (no window, a plain one, one
 * with AllowDarkModeForWindow, ones with SetWindowTheme "Explorer" and
 * "DarkMode_Explorer" and AllowDarkModeForWindow): GetThemeColor of the
 * fill (3802) and text (3803) colours for part 0, state 0 and part 1,
 * state 1, `-` where it answers an error; `none` when no theme opens.
 * Then ItemsView's properties 3815, 1622 and others, and what
 * DwmSetWindowAttribute(20) and (19) answer.
 */
#include <windows.h>
#include <uxtheme.h>
#include <dwmapi.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static const wchar_t *LISTS[] = {
    L"ItemsView", L"ITEMSVIEW", L"Explorer::ItemsView", L"DarkMode::ItemsView", L"DarkMode_Explorer::ItemsView", L"ItemsView;ListView", L"Menu", L"Button", L"Edit", L"Combobox", L"Toolbar", L"Header", L"ListView", L"ListBox",
    L"TreeView", L"Tab", L"Rebar", L"Status", L"Tooltip", L"Window", L"ScrollBar", L"Progress", L"TextStyle", L"Static", L"Spin", L"Trackbar", L"ExplorerBar", L"TaskDialog", L"CommandModule", L"Explorer::ListView", L"Explorer::TreeView", L"DragDrop", L"Navigation", L"Link", L"Flyout", L"ControlPanel",
};

static void colour(HTHEME t, int part, int state, int prop) {
    COLORREF c = 0;
    HRESULT got = GetThemeColor(t, part, state, prop, &c);
    if (got == S_OK) printf(" %02x%02x%02x", GetRValue(c), GetGValue(c), GetBValue(c));
    else printf(" -");
}

/* Most of a drawn part's pixels. */
static void drawn(HTHEME t, int part, int state) {
    HDC screen = GetDC(0), dc = CreateCompatibleDC(screen);
    HBITMAP bmp = CreateCompatibleBitmap(screen, 40, 24);
    HGDIOBJ old = SelectObject(dc, bmp);
    RECT all = {0, 0, 40, 24};
    HBRUSH magenta = CreateSolidBrush(RGB(255, 0, 255));
    COLORREF c;
    HRESULT got;
    FillRect(dc, &all, magenta);
    got = DrawThemeBackground(t, dc, part, state, &all, 0);
    GdiFlush();
    c = GetPixel(dc, 20, 12);
    if (got == S_OK) printf(" %02x%02x%02x", GetRValue(c), GetGValue(c), GetBValue(c));
    else printf(" -");
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteObject(magenta);
    DeleteDC(dc);
    ReleaseDC(0, screen);
}

typedef int (WINAPI *Mode)(int);
typedef void (WINAPI *Plain)(void);
typedef BOOL (WINAPI *Allow)(HWND, BOOL);
typedef BOOL (WINAPI *Asks)(void);

int main(int argc, char **argv) {
    static const char *HOW[] = {"no-window", "plain", "allowed", "set-Explorer", "set-Explorer-allowed", "set-DarkMode_Explorer"};
    HWND w[6] = {0};
    DWORD light;
    HKEY key;
    HMODULE ux;
    Allow allow;
    if (argc < 3) return 2;
    setvbuf(stdout, 0, _IOFBF, 65536);
    light = atoi(argv[1]);
    RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", 0, 0, 0, KEY_SET_VALUE, 0, &key, 0);
    RegSetValueExW(key, L"AppsUseLightTheme", 0, REG_DWORD, (BYTE *)&light, 4);
    RegCloseKey(key);
    ux = LoadLibraryW(L"uxtheme.dll");
    allow = (Allow)GetProcAddress(ux, MAKEINTRESOURCEA(133));
    if (argv[2][0] != '-') {
        ((Mode)GetProcAddress(ux, MAKEINTRESOURCEA(135)))(atoi(argv[2]));
        ((Plain)GetProcAddress(ux, MAKEINTRESOURCEA(104)))();
        ((Plain)GetProcAddress(ux, MAKEINTRESOURCEA(136)))();
    }
    printf("== apps light %lu mode %s: ShouldAppsUseDarkMode %d\n", light, argv[2], ((Asks)GetProcAddress(ux, MAKEINTRESOURCEA(132)))() & 1);
    for (int i = 1; i < 6; i++) w[i] = CreateWindowExW(0, L"STATIC", L"theme2713", WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, 0, 0, GetModuleHandleW(0), 0);
    allow(w[2], TRUE);
    SetWindowTheme(w[3], L"Explorer", 0);
    allow(w[4], TRUE);
    SetWindowTheme(w[4], L"Explorer", 0);
    SetWindowTheme(w[5], L"DarkMode_Explorer", 0);
    for (int l = 0; l < (int)(sizeof LISTS / sizeof *LISTS); l++) {
        for (int i = 0; i < 6; i++) {
            HTHEME t = OpenThemeData(w[i], LISTS[l]);
            printf("%ls %s:", LISTS[l], HOW[i]);
            if (!t) {
                printf(" none\n");
                continue;
            }
            colour(t, 0, 0, 3802);
            colour(t, 0, 0, 3803);
            colour(t, 1, 1, 3802);
            colour(t, 1, 1, 3803);
            drawn(t, 1, 1);
            printf("\n");
            CloseThemeData(t);
        }
    }
    {
        /* What LibreOffice asks of it, and its neighbours. */
        static const int PROPS[] = {3801, 3802, 3803, 3804, 3805, 3815, 3821, 1622, 1603};
        HTHEME t = OpenThemeData(0, L"ItemsView");
        for (int i = 0; i < 9; i++) {
            COLORREF c = 0;
            HRESULT got = GetThemeColor(t, 0, 0, PROPS[i], &c);
            printf("ItemsView 0.0 %d: %08lx %06lx\n", PROPS[i], (unsigned long)got, (unsigned long)c);
        }
        CloseThemeData(t);
    }
    {
        static const DWORD SIZES[] = {4, 1, 8, 0};
        BOOL on[2] = {TRUE, 0};
        for (int attribute = 19; attribute < 21; attribute++) {
            for (int i = 0; i < 4; i++) printf("DwmSetWindowAttribute(%d) size %lu: %08lx\n", attribute, SIZES[i], (unsigned long)DwmSetWindowAttribute(w[1], attribute, on, SIZES[i]));
            printf("DwmSetWindowAttribute(%d) no window: %08lx\n", attribute, (unsigned long)DwmSetWindowAttribute(0, attribute, on, 4));
            printf("DwmSetWindowAttribute(%d) no value: %08lx\n", attribute, (unsigned long)DwmSetWindowAttribute(w[1], attribute, 0, 4));
            on[0] = 0x55;
            printf("DwmGetWindowAttribute(%d): %08lx", attribute, (unsigned long)DwmGetWindowAttribute(w[1], attribute, on, 4));
            printf(" %x\n", on[0]);
            on[0] = TRUE;
        }
        {
            HWND child = CreateWindowExW(0, L"STATIC", L"", WS_CHILD, 0, 0, 10, 10, w[1], 0, 0, 0);
            printf("DwmSetWindowAttribute(20) child: %08lx\n", (unsigned long)DwmSetWindowAttribute(child, 20, on, 4));
        }
    }
    fflush(stdout);
    return 0;
}
