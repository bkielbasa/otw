/* menu2654.c: which menu colours a program is answered in the light and in
 * the dark app mode (#2654).
 *
 *   menu2654 APPS_LIGHT MODE
 *
 * APPS_LIGHT is written to the user's AppsUseLightTheme first (0 or 1);
 * MODE is given to SetPreferredAppMode (uxtheme's ordinal 135; 0 default,
 * 1 allow dark, 2 force dark, 3 force light; "-" does not call it), then
 * RefreshImmersiveColorPolicyState (104) and FlushMenuThemes (136).
 * Printed:
 *
 *   sys     GetSysColor of the menu colours and what goes with them, and
 *           GetThemeSysColor of the MENU theme; SPI_GETFLATMENU.
 *   theme   the MENU theme opened with no window, a plain window, one
 *           with AllowDarkModeForWindow, ones with SetWindowTheme, and by
 *           name: per part and state GetThemeColor(TMT_TEXTCOLOR) and what
 *           DrawThemeBackground leaves of a magenta ground: the colour most
 *           pixels have, the darkest and the lightest.
 *   popup   a real popup menu (TrackPopupMenu): per row the colour most
 *           pixels have, the darkest and the lightest; what an owner-drawn
 *           item's DC has as its colours and its ground.
 */
#include <windows.h>
#include <uxtheme.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static unsigned long rgb(COLORREF c) {
    if (c == CLR_INVALID) return 0xFFFFFFFF;
    return ((unsigned long)GetRValue(c) << 16) | ((unsigned long)GetGValue(c) << 8) | GetBValue(c);
}

static int level(COLORREF c) { return GetRValue(c) * 299 + GetGValue(c) * 587 + GetBValue(c) * 114; }

/* The colour most of the rectangle's pixels have, the darkest, the lightest. */
static void colours(HDC from, RECT r) {
    /* (Copied first: GetPixel of the screen itself takes a frame each.) */
    HDC dc = CreateCompatibleDC(from);
    HBITMAP bmp = CreateCompatibleBitmap(from, r.right - r.left, r.bottom - r.top);
    HGDIOBJ old = SelectObject(dc, bmp);
    BitBlt(dc, 0, 0, r.right - r.left, r.bottom - r.top, from, r.left, r.top, SRCCOPY);
    OffsetRect(&r, -r.left, -r.top);
    static struct { COLORREF c; int n; } seen[4096];
    int count = 0, best = 0;
    COLORREF dark = 0, light = 0;
    for (int y = r.top; y < r.bottom; y++) {
        for (int x = r.left; x < r.right; x++) {
            COLORREF c = GetPixel(dc, x, y);
            int i = 0;
            while (i < count && seen[i].c != c) i++;
            if (i == count) {
                if (count == 4096) continue;
                seen[count].c = c;
                seen[count++].n = 0;
            }
            seen[i].n++;
        }
    }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    if (!count) {
        printf(" none");
        return;
    }
    dark = light = seen[0].c;
    for (int i = 0; i < count; i++) {
        if (seen[i].n > seen[best].n) best = i;
        if (level(seen[i].c) < level(dark)) dark = seen[i].c;
        if (level(seen[i].c) > level(light)) light = seen[i].c;
    }
    printf(" most %06lx dark %06lx light %06lx", rgb(seen[best].c), rgb(dark), rgb(light));
}

static const int SYS[] = {4, 5, 7, 8, 13, 14, 15, 17, 18, 29, 30};

static void sys(void) {
    HTHEME theme = OpenThemeData(0, L"MENU");
    BOOL flat = -1;
    for (int i = 0; i < (int)(sizeof SYS / sizeof *SYS); i++)
        printf("sys %d %06lx theme %06lx\n", SYS[i], rgb(GetSysColor(SYS[i])), rgb(GetThemeSysColor(theme, SYS[i])));
    SystemParametersInfoW(SPI_GETFLATMENU, 0, &flat, 0);
    printf("flat menu %d\n", flat);
    if (theme) CloseThemeData(theme);
}

/* part, states */
static const int PARTS[][2] = {{7, 2}, {8, 6}, {9, 1}, {10, 1}, {11, 4}, {12, 3}, {13, 1}, {14, 4}, {15, 1}, {16, 2}, {26, 4}, {27, 4}};

static void theme(const char *how, HWND w, const wchar_t *list) {
    HTHEME t = OpenThemeData(w, list);
    printf("theme %s: %s\n", how, t ? "open" : "none");
    if (!t) return;
    HDC screen = GetDC(0);
    HDC dc = CreateCompatibleDC(screen);
    HBITMAP bmp = CreateCompatibleBitmap(screen, 40, 24);
    HGDIOBJ old = SelectObject(dc, bmp);
    HBRUSH magenta = CreateSolidBrush(RGB(255, 0, 255));
    for (int p = 0; p < (int)(sizeof PARTS / sizeof *PARTS); p++) {
        for (int state = 1; state <= PARTS[p][1]; state++) {
            RECT all = {0, 0, 40, 24};
            COLORREF text = 0;
            FillRect(dc, &all, magenta);
            HRESULT got = GetThemeColor(t, PARTS[p][0], state, 3803, &text);
            HRESULT drew = DrawThemeBackground(t, dc, PARTS[p][0], state, &all, 0);
            GdiFlush();
            printf("  %s part %d.%d text", how, PARTS[p][0], state);
            if (got == S_OK) printf(" %06lx", rgb(text));
            else printf(" -");
            if (drew != S_OK) printf(" draw %08lx", (unsigned long)drew);
            else colours(dc, all);
            printf("\n");
        }
    }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteObject(magenta);
    DeleteDC(dc);
    ReleaseDC(0, screen);
    CloseThemeData(t);
}

static const char *ROWS[] = {"plain", "grayed", "separator", "checked", "submenu", "ownerdrawn", "hot"};
static HMENU popup;
static int drawn, looked;

static void CALLBACK look(HWND w, UINT msg, UINT_PTR id, DWORD time) {
    (void)msg;
    (void)time;
    KillTimer(w, id);
    if (looked++) return;
    HDC screen = GetDC(0);
    for (int i = 0; i < 7; i++) {
        RECT r;
        if (!GetMenuItemRect(0, popup, i, &r)) {
            printf("  popup row %s: no rectangle\n", ROWS[i]);
            continue;
        }
        printf("  popup row %s", ROWS[i]);
        colours(screen, r);
        printf("\n");
    }
    ReleaseDC(0, screen);
    EndMenu();
}

static LRESULT CALLBACK proc(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_MEASUREITEM) {
        MEASUREITEMSTRUCT *m = (MEASUREITEMSTRUCT *)lp;
        m->itemWidth = 60;
        m->itemHeight = 20;
        return TRUE;
    }
    if (msg == WM_DRAWITEM) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        if (!drawn++) {
            printf("  popup ownerdrawn dc text %06lx back %06lx mode %d ground", rgb(GetTextColor(d->hDC)), rgb(GetBkColor(d->hDC)), GetBkMode(d->hDC));
            colours(d->hDC, d->rcItem);
            printf("\n");
        }
        return TRUE;
    }
    if (msg == WM_ENTERIDLE && !looked) {
        /* The last row highlighted, then a look once it is drawn. */
        static int asked;
        if (!asked++) {
            keybd_event(VK_UP, 0, 0, 0);
            keybd_event(VK_UP, 0, KEYEVENTF_KEYUP, 0);
            SetTimer(w, 1, 1500, look);
        }
    }
    return DefWindowProcW(w, msg, wp, lp);
}

static void real_popup(HWND w) {
    HMENU sub = CreatePopupMenu();
    AppendMenuW(sub, MF_STRING, 20, L"Inside");
    popup = CreatePopupMenu();
    AppendMenuW(popup, MF_STRING, 10, L"Plain item");
    AppendMenuW(popup, MF_STRING | MF_GRAYED, 11, L"Grayed item");
    AppendMenuW(popup, MF_SEPARATOR, 0, 0);
    AppendMenuW(popup, MF_STRING | MF_CHECKED, 12, L"Checked item");
    AppendMenuW(popup, MF_POPUP, (UINT_PTR)sub, L"Submenu item");
    AppendMenuW(popup, MF_OWNERDRAW, 13, L"own");
    AppendMenuW(popup, MF_STRING, 14, L"Highlighted item");
    SetForegroundWindow(w);
    SetTimer(w, 2, 8000, look); /* (In case nothing says the menu is idle.) */
    printf("popup\n");
    TrackPopupMenu(popup, TPM_RETURNCMD, 200, 200, 0, w, 0);
    if (!looked) printf("  popup never looked at\n");
    DestroyMenu(popup);
}

typedef int (WINAPI *Mode)(int);
typedef void (WINAPI *Plain)(void);
typedef BOOL (WINAPI *Allow)(HWND, BOOL);
typedef BOOL (WINAPI *Asks)(void);

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    setvbuf(stdout, 0, _IONBF, 0);
    DWORD light = atoi(argv[1]);
    HKEY key;
    RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", 0, 0, 0, KEY_SET_VALUE, 0, &key, 0);
    RegSetValueExW(key, L"AppsUseLightTheme", 0, REG_DWORD, (BYTE *)&light, 4);
    RegCloseKey(key);

    HMODULE ux = LoadLibraryW(L"uxtheme.dll");
    Mode set_mode = (Mode)GetProcAddress(ux, MAKEINTRESOURCEA(135));
    Plain refresh = (Plain)GetProcAddress(ux, MAKEINTRESOURCEA(104));
    Plain flush = (Plain)GetProcAddress(ux, MAKEINTRESOURCEA(136));
    Allow allow = (Allow)GetProcAddress(ux, MAKEINTRESOURCEA(133));
    Asks asks = (Asks)GetProcAddress(ux, MAKEINTRESOURCEA(132));
    if (argv[2][0] != '-') {
        set_mode(atoi(argv[2]));
        refresh();
        flush();
    }
    printf("== apps light %lu mode %s: ShouldAppsUseDarkMode %d\n", light, argv[2], asks() & 1);

    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"menu2654";
    RegisterClassW(&wc);
    HWND w[4];
    for (int i = 0; i < 4; i++)
        w[i] = CreateWindowExW(0, L"menu2654", L"menu2654", WS_OVERLAPPEDWINDOW, 100, 100, 400, 300, 0, 0, wc.hInstance, 0);
    ShowWindow(w[0], SW_SHOWNORMAL);
    UpdateWindow(w[0]);

    sys();
    allow(w[1], TRUE);
    SetWindowTheme(w[2], L"DarkMode_Explorer", 0);
    SetWindowTheme(w[3], L"DarkMode", 0);
    theme("no-window", 0, L"MENU");
    theme("plain", w[0], L"MENU");
    theme("allowed", w[1], L"MENU");
    theme("set-DarkMode_Explorer", w[2], L"MENU");
    theme("set-DarkMode", w[3], L"MENU");
    theme("named-DarkMode", 0, L"DarkMode::MENU");
    real_popup(w[0]);
    return 0;
}
