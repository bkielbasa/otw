/* Where a balloon tooltip (TTS_BALLOON) draws its text and title, and
 * the rectangles its NM_CUSTOMDRAW tells its tool's window (#1041).
 *
 * Tracked balloons (TTF_TRACK, with and without TTF_ABSOLUTE) at points
 * near the screen's top, middle and bottom (the stem below or above),
 * with texts of one, two and three lines (TTM_SETMAXTIPWIDTH), with and
 * without a title (TTM_SETTITLE with no icon, TTI_INFO,
 * TTI_INFO_LARGE), and with TTM_SETMARGIN. For each: the window's size,
 * the side its stem is on (the window region's first and last rows),
 * every NM_CUSTOMDRAW the tool's window gets (stage, rc, uDrawFlags) and
 * every DrawText, DrawTextEx, DrawThemeText(Ex) and GetThemeTextExtent
 * comctl32 calls while it measures and paints (its import tables
 * patched, as tips1003.c).
 *
 *   cl /nologo /W3 tip1041.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DTIP_V6 /Fetip1041v6.exe tip1041.c user32.lib gdi32.lib comctl32.lib
 *
 * Without TIP_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <stdio.h>
#include <string.h>

#ifdef TIP_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HINSTANCE inst;
static HWND top, tip;
static int logging;

static void spin(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if ((int)(end - GetTickCount()) <= 0)
            break;
        Sleep(5);
    }
}

/* ---- the hooks ---- */

typedef int(WINAPI *DrawTextW_t)(HDC, LPCWSTR, int, LPRECT, UINT);
typedef int(WINAPI *DrawTextExW_t)(HDC, LPWSTR, int, LPRECT, UINT, LPDRAWTEXTPARAMS);
typedef HRESULT(WINAPI *DrawThemeText_t)(HTHEME, HDC, int, int, LPCWSTR, int, DWORD, DWORD, LPCRECT);
typedef HRESULT(WINAPI *DrawThemeTextEx_t)(HTHEME, HDC, int, int, LPCWSTR, int, DWORD, LPRECT, const DTTOPTS *);
typedef HRESULT(WINAPI *GetThemeTextExtent_t)(HTHEME, HDC, int, int, LPCWSTR, int, DWORD, LPCRECT, LPRECT);
static DrawTextW_t real_DrawTextW;
static DrawTextExW_t real_DrawTextExW;
static DrawThemeText_t real_DrawThemeText;
static DrawThemeTextEx_t real_DrawThemeTextEx;
static GetThemeTextExtent_t real_GetThemeTextExtent;

static void show_text(LPCWSTR text, int n) {
    int i;
    if (n < 0)
        n = (int)wcslen(text);
    printf("\"");
    for (i = 0; i < n && i < 80; i++)
        printf("%c", text[i] < 128 ? (char)text[i] : '?');
    printf("\"");
}

static int WINAPI hook_DrawTextW(HDC dc, LPCWSTR text, int n, LPRECT rc, UINT flags) {
    RECT in = *rc;
    int r = real_DrawTextW(dc, text, n, rc, flags);
    if (logging) {
        printf("      DrawTextW flags %#x rect %ld,%ld..%ld,%ld -> %ld,%ld..%ld,%ld = %d ", flags, in.left, in.top, in.right, in.bottom, rc->left, rc->top, rc->right, rc->bottom, r);
        show_text(text, n);
        printf("\n");
    }
    return r;
}

static int WINAPI hook_DrawTextExW(HDC dc, LPWSTR text, int n, LPRECT rc, UINT flags, LPDRAWTEXTPARAMS p) {
    RECT in = *rc;
    int r = real_DrawTextExW(dc, text, n, rc, flags, p);
    if (logging) {
        printf("      DrawTextExW flags %#x rect %ld,%ld..%ld,%ld -> %ld,%ld..%ld,%ld = %d", flags, in.left, in.top, in.right, in.bottom, rc->left, rc->top, rc->right, rc->bottom, r);
        if (p)
            printf(" params tab %d left %d right %d", p->iTabLength, p->iLeftMargin, p->iRightMargin);
        printf(" ");
        show_text(text, n);
        printf("\n");
    }
    return r;
}

static HRESULT WINAPI hook_DrawThemeText(HTHEME th, HDC dc, int part, int state, LPCWSTR text, int n, DWORD flags, DWORD flags2, LPCRECT rc) {
    HRESULT r = real_DrawThemeText(th, dc, part, state, text, n, flags, flags2, rc);
    if (logging) {
        printf("      DrawThemeText part %d state %d flags %#lx rect %ld,%ld..%ld,%ld = %#lx ", part, state, flags, rc->left, rc->top, rc->right, rc->bottom, r);
        show_text(text, n);
        printf("\n");
    }
    return r;
}

static HRESULT WINAPI hook_DrawThemeTextEx(HTHEME th, HDC dc, int part, int state, LPCWSTR text, int n, DWORD flags, LPRECT rc, const DTTOPTS *o) {
    RECT in = *rc;
    HRESULT r = real_DrawThemeTextEx(th, dc, part, state, text, n, flags, rc, o);
    if (logging) {
        printf("      DrawThemeTextEx part %d state %d flags %#lx rect %ld,%ld..%ld,%ld -> %ld,%ld..%ld,%ld opts %#lx = %#lx ", part, state, flags, in.left, in.top, in.right, in.bottom, rc->left, rc->top, rc->right, rc->bottom, o ? o->dwFlags : 0, r);
        show_text(text, n);
        printf("\n");
    }
    return r;
}

static HRESULT WINAPI hook_GetThemeTextExtent(HTHEME th, HDC dc, int part, int state, LPCWSTR text, int n, DWORD flags, LPCRECT bound, LPRECT out) {
    HRESULT r = real_GetThemeTextExtent(th, dc, part, state, text, n, flags, bound, out);
    if (logging) {
        printf("      GetThemeTextExtent part %d state %d flags %#lx bound ", part, state, flags);
        if (bound)
            printf("%ld,%ld..%ld,%ld", bound->left, bound->top, bound->right, bound->bottom);
        else
            printf("none");
        printf(" -> %ld,%ld..%ld,%ld = %#lx ", out->left, out->top, out->right, out->bottom, r);
        show_text(text, n);
        printf("\n");
    }
    return r;
}

static const struct {
    const char *name;
    void *hook;
} hooks[] = {
    {"DrawTextW", (void *)hook_DrawTextW},
    {"DrawTextExW", (void *)hook_DrawTextExW},
    {"DrawThemeText", (void *)hook_DrawThemeText},
    {"DrawThemeTextEx", (void *)hook_DrawThemeTextEx},
    {"GetThemeTextExtent", (void *)hook_GetThemeTextExtent},
};

static int patch_thunks(BYTE *base, IMAGE_THUNK_DATA *names, IMAGE_THUNK_DATA *slots) {
    int patched = 0;
    for (; names->u1.AddressOfData; names++, slots++) {
        IMAGE_IMPORT_BY_NAME *by;
        int i;
        if (IMAGE_SNAP_BY_ORDINAL(names->u1.Ordinal))
            continue;
        by = (IMAGE_IMPORT_BY_NAME *)(base + names->u1.AddressOfData);
        for (i = 0; i < (int)(sizeof hooks / sizeof hooks[0]); i++) {
            if (!strcmp((const char *)by->Name, hooks[i].name)) {
                DWORD old;
                VirtualProtect(&slots->u1.Function, sizeof slots->u1.Function, PAGE_READWRITE, &old);
                slots->u1.Function = (ULONG_PTR)hooks[i].hook;
                VirtualProtect(&slots->u1.Function, sizeof slots->u1.Function, old, &old);
                patched++;
            }
        }
    }
    return patched;
}

static void patch(HMODULE module) {
    BYTE *base = (BYTE *)module;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_DATA_DIRECTORY *dir = &nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    IMAGE_DATA_DIRECTORY *delay = &nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT];
    int patched = 0;
    HMODULE ux = LoadLibraryW(L"uxtheme.dll");
    HMODULE user = GetModuleHandleW(L"user32.dll");
    real_DrawTextW = (DrawTextW_t)GetProcAddress(user, "DrawTextW");
    real_DrawTextExW = (DrawTextExW_t)GetProcAddress(user, "DrawTextExW");
    real_DrawThemeText = (DrawThemeText_t)GetProcAddress(ux, "DrawThemeText");
    real_DrawThemeTextEx = (DrawThemeTextEx_t)GetProcAddress(ux, "DrawThemeTextEx");
    real_GetThemeTextExtent = (GetThemeTextExtent_t)GetProcAddress(ux, "GetThemeTextExtent");
    if (dir->VirtualAddress) {
        IMAGE_IMPORT_DESCRIPTOR *d = (IMAGE_IMPORT_DESCRIPTOR *)(base + dir->VirtualAddress);
        for (; d->Name; d++)
            if (d->OriginalFirstThunk)
                patched += patch_thunks(base, (IMAGE_THUNK_DATA *)(base + d->OriginalFirstThunk), (IMAGE_THUNK_DATA *)(base + d->FirstThunk));
    }
    if (delay->VirtualAddress) {
        IMAGE_DELAYLOAD_DESCRIPTOR *d = (IMAGE_DELAYLOAD_DESCRIPTOR *)(base + delay->VirtualAddress);
        for (; d->DllNameRVA; d++)
            if (d->ImportNameTableRVA)
                patched += patch_thunks(base, (IMAGE_THUNK_DATA *)(base + d->ImportNameTableRVA), (IMAGE_THUNK_DATA *)(base + d->ImportAddressTableRVA));
    }
    printf("  comctl32's imports patched: %d\n", patched);
}

/* ---- the balloons ---- */

static const char *stage_name(DWORD s) {
    switch (s) {
    case CDDS_PREPAINT: return "PREPAINT";
    case CDDS_POSTPAINT: return "POSTPAINT";
    case CDDS_PREERASE: return "PREERASE";
    case CDDS_POSTERASE: return "POSTERASE";
    }
    return "?";
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY && logging) {
        NMHDR *h = (NMHDR *)lp;
        if (h->code == NM_CUSTOMDRAW) {
            NMTTCUSTOMDRAW *cd = (NMTTCUSTOMDRAW *)h;
            printf("      NM_CUSTOMDRAW %s rc %ld %ld %ld %ld uDrawFlags %#x\n", stage_name(cd->nmcd.dwDrawStage), cd->nmcd.rc.left, cd->nmcd.rc.top, cd->nmcd.rc.right, cd->nmcd.rc.bottom, cd->uDrawFlags);
            return cd->nmcd.dwDrawStage == CDDS_PREPAINT ? CDRF_NOTIFYPOSTPAINT : 0;
        }
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

/* The window's size and where its region's first and last rows are. */
static void window_of(void) {
    RECT wr, cr, box;
    HRGN rgn = CreateRectRgn(0, 0, 0, 0);
    int kind, h, w, y, x;
    GetWindowRect(tip, &wr);
    GetClientRect(tip, &cr);
    w = wr.right - wr.left;
    h = wr.bottom - wr.top;
    printf("      window %ld,%ld %d x %d, client %ld x %ld", wr.left, wr.top, w, h, cr.right, cr.bottom);
    kind = GetWindowRgn(tip, rgn);
    if (kind == ERROR) {
        printf("; no region\n");
    } else {
        GetRgnBox(rgn, &box);
        printf("; region box %ld %ld %ld %ld; rows:", box.left, box.top, box.right, box.bottom);
        for (y = 0; y < h; y++) {
            int first = -1, last = -1;
            if (y > 2 && y < h - 3 && y != 13 && y != h - 14)
                continue;
            for (x = 0; x < w; x++)
                if (PtInRegion(rgn, x, y)) {
                    if (first < 0)
                        first = x;
                    last = x;
                }
            printf(" %d: %d..%d", y, first, last + 1);
        }
        printf("\n");
    }
    DeleteObject(rgn);
}

static void balloon(const char *what, DWORD flags, int x, int y, const WCHAR *text, int max_width, int icon, const WCHAR *title, const RECT *margin) {
    TTTOOLINFOW ti = {TTTOOLINFOW_V1_SIZE};
    tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, L"", WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX | TTS_BALLOON, 0, 0, 0, 0, top, 0, inst, 0);
    ti.uFlags = TTF_TRACK | flags;
    ti.hwnd = top;
    ti.uId = 1;
    ti.lpszText = (WCHAR *)text;
    SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    if (max_width)
        SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, max_width);
    if (title)
        SendMessageW(tip, TTM_SETTITLEW, icon, (LPARAM)title);
    if (margin)
        SendMessageW(tip, TTM_SETMARGIN, 0, (LPARAM)margin);
    printf("    %s:\n", what);
    SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(x, y));
    logging = 1;
    printf("     shown:\n");
    SendMessageW(tip, TTM_TRACKACTIVATE, TRUE, (LPARAM)&ti);
    UpdateWindow(tip);
    spin(80);
    printf("     repainted:\n");
    InvalidateRect(tip, 0, TRUE);
    UpdateWindow(tip);
    spin(30);
    logging = 0;
    window_of();
    {
        RECT r = {0, 0, 100, 20};
        SendMessageW(tip, TTM_ADJUSTRECT, TRUE, (LPARAM)&r);
        printf("      TTM_ADJUSTRECT TRUE 0 0 100 20 -> %ld %ld %ld %ld\n", r.left, r.top, r.right, r.bottom);
    }
    SendMessageW(tip, TTM_TRACKACTIVATE, FALSE, (LPARAM)&ti);
    spin(30);
    DestroyWindow(tip);
    tip = 0;
}

static void balloons(void) {
    const WCHAR *one = L"A tip";
    const WCHAR *wide = L"A wider tip of one line";
    const WCHAR *lines = L"A longer tip that breaks into lines";
    const WCHAR *more = L"A long tip that the maximum width breaks into lines between its words";
    int bottom = GetSystemMetrics(SM_CYSCREEN) - 10;
    RECT m = {5, 6, 7, 8};
    char name[200];
    static const struct {
        const char *name;
        DWORD flags;
        int y; /* 0: top, 1: middle, 2: bottom */
    } places[] = {
        {"TTF_ABSOLUTE at 300,250", TTF_ABSOLUTE, 1},
        {"at 300,250", 0, 1},
        {"at 300,10", 0, 0},
        {"at 300, the bottom", 0, 2},
        {"TTF_ABSOLUTE at 300,10", TTF_ABSOLUTE, 0},
    };
    int p;
    printf("balloons (#1041): the screen %d x %d\n", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    for (p = 0; p < 5; p++) {
        int y = places[p].y == 0 ? 10 : places[p].y == 1 ? 250 : bottom;
        printf("  %s\n", places[p].name);
        balloon("\"A tip\"", places[p].flags, 300, y, one, 0, 0, 0, 0);
        balloon("one wider line", places[p].flags, 300, y, wide, 0, 0, 0, 0);
        balloon("two lines, TTM_SETMAXTIPWIDTH 150", places[p].flags, 300, y, lines, 150, 0, 0, 0);
        balloon("three lines, TTM_SETMAXTIPWIDTH 100", places[p].flags, 300, y, lines, 100, 0, 0, 0);
        balloon("lines, TTM_SETMAXTIPWIDTH 96", places[p].flags, 300, y, more, 96, 0, 0, 0);
        balloon("a title, no icon", places[p].flags, 300, y, one, 0, TTI_NONE, L"Title", 0);
        balloon("a long title, no icon", places[p].flags, 300, y, one, 0, TTI_NONE, L"A much longer title", 0);
        balloon("a title, TTI_INFO", places[p].flags, 300, y, one, 0, TTI_INFO, L"Title", 0);
        balloon("a title, TTI_INFO_LARGE", places[p].flags, 300, y, one, 0, TTI_INFO_LARGE, L"Title", 0);
        balloon("TTM_SETMARGIN 5 6 7 8", places[p].flags, 300, y, one, 0, 0, 0, &m);
        sprintf(name, "TTM_SETMARGIN 5 6 7 8, a title, TTI_INFO, two lines");
        balloon(name, places[p].flags, 300, y, lines, 150, TTI_INFO, L"Title", &m);
    }
}

int main(void) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES};
    OSVERSIONINFOW ver = {sizeof ver};
    setvbuf(stdout, 0, _IONBF, 0);
    inst = GetModuleHandleW(0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = proc;
    wc.hInstance = inst;
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.lpszClassName = L"Tip1041";
    RegisterClassW(&wc);
#pragma warning(suppress : 4996)
    GetVersionExW(&ver);
#ifdef TIP_V6
    printf("tip1041 (comctl32 version 6): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#else
    printf("tip1041 (comctl32 version 5): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#endif
    top = CreateWindowExW(0, L"Tip1041", L"tip1041", WS_POPUP | WS_VISIBLE, 100, 100, 500, 400, 0, 0, inst, 0);
    SetForegroundWindow(top);
    UpdateWindow(top);
    spin(100);
    patch(GetModuleHandleW(L"comctl32.dll"));
    balloons();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
