/* scroll2252.c: the colours of scroll bars, and DefWindowProc's answer to
 * WM_CTLCOLORSCROLLBAR (#2252, #2245).
 *
 * Built x86 and x64, each with a comctl32 6 manifest (default) and
 * without one (-DNOMANIFEST). Parts (arguments, any order):
 *
 *   colors    GetSysColor of every index 0..30.
 *   ctlcolor  what DefWindowProcW and DefWindowProcA answer
 *             WM_CTLCOLORSCROLLBAR with: the brush, the DC's background
 *             mode, colours and brush origin, and the pixels the brush
 *             fills in that DC (8 x 2); for a scroll bar control, an
 *             edit and no control; then again after SetSysColors changed
 *             COLOR_SCROLLBAR, COLOR_3DFACE, COLOR_3DHILIGHT and
 *             COLOR_WINDOW, one at a time and all (put back after).
 *   pixels    the colours of scroll bars on the screen and by
 *             PrintWindow: a window's own bars (both, only horizontal,
 *             only vertical), the same after SetWindowTheme
 *             "DarkMode_Explorer", after AllowDarkModeForWindow with and
 *             without SetWindowTheme "Explorer", SCROLLBAR controls, list
 *             views (only a horizontal bar, only a vertical one, both,
 *             DarkMode_Explorer), a list box, an edit, a tree view and a
 *             top-level window with DwmSetWindowAttribute(20); which
 *             controls sent WM_CTLCOLORSCROLLBAR; the same with the
 *             parent answering a red brush; and all of it again after
 *             SetPreferredAppMode(ForceDark).
 */
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <dwmapi.h>
#include <stdio.h>
#include <string.h>

#ifndef NOMANIFEST
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static unsigned long rgb(COLORREF c) {
    if (c == CLR_INVALID) return 0xFFFFFFFF;
    return ((unsigned long)GetRValue(c) << 16) | ((unsigned long)GetGValue(c) << 8) | GetBValue(c);
}

static void pump(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if ((int)(end - GetTickCount()) <= 0) break;
        Sleep(10);
    }
}

/* ── colors ── */

static void colors(void) {
    printf("== colors\n");
    for (int i = 0; i <= 30; i++) printf("syscolor %d %06lx\n", i, rgb(GetSysColor(i)));
}

/* ── ctlcolor ── */

static const char *brush_name(HBRUSH b) {
    static char name[32];
    if (b == 0) return "NULL";
    for (int i = 0; i <= 30; i++) {
        if (b == GetSysColorBrush(i)) {
            sprintf(name, "sysbrush(%d)", i);
            return name;
        }
    }
    return "other";
}

static void ask(const char *round, const char *proc, HWND w, int ansi, const char *ctl_name, HWND control) {
    HDC screen = GetDC(0);
    HDC dc = CreateCompatibleDC(screen);
    HBITMAP bmp = CreateCompatibleBitmap(screen, 8, 2);
    HGDIOBJ old = SelectObject(dc, bmp);
    SetBkMode(dc, TRANSPARENT);
    SetBkColor(dc, RGB(1, 2, 3));
    SetTextColor(dc, RGB(4, 5, 6));
    SetBrushOrgEx(dc, 7, 9, 0);
    LRESULT r = ansi ? DefWindowProcA(w, WM_CTLCOLORSCROLLBAR, (WPARAM)dc, (LPARAM)control) : DefWindowProcW(w, WM_CTLCOLORSCROLLBAR, (WPARAM)dc, (LPARAM)control);
    POINT org;
    GetBrushOrgEx(dc, &org);
    LOGBRUSH lb;
    memset(&lb, 0, sizeof lb);
    int n = r ? GetObjectW((HGDIOBJ)r, sizeof lb, &lb) : 0;
    printf("ctlcolor %s %s ctl=%s mode=%d bk=%06lx text=%06lx org=%ld,%ld brush=%s getobject=%d style=%u color=%06lx", round, proc, ctl_name, GetBkMode(dc), rgb(GetBkColor(dc)),
           rgb(GetTextColor(dc)), org.x, org.y, brush_name((HBRUSH)r), n, lb.lbStyle, rgb(lb.lbColor));
    if (r) {
        RECT rc = {0, 0, 8, 2};
        SetBrushOrgEx(dc, 0, 0, 0);
        FillRect(dc, &rc, (HBRUSH)r);
        for (int y = 0; y < 2; y++) {
            printf(" row%d=", y);
            for (int x = 0; x < 8; x++) printf("%s%06lx", x ? "," : "", rgb(GetPixel(dc, x, y)));
        }
    }
    printf("\n");
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    ReleaseDC(0, screen);
}

static void ask_all(const char *round, HWND w, HWND bar, HWND edit) {
    ask(round, "DefWindowProcW", w, 0, "scrollbar", bar);
    ask(round, "DefWindowProcW", w, 0, "edit", edit);
    ask(round, "DefWindowProcW", w, 0, "none", 0);
    ask(round, "DefWindowProcA", w, 1, "scrollbar", bar);
}

static void ctlcolor(void) {
    printf("== ctlcolor\n");
    HWND w = CreateWindowExW(0, L"Scroll2252Plain", L"ctlcolor", WS_POPUP, 50, 50, 300, 200, 0, 0, GetModuleHandleW(0), 0);
    HWND bar = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_VERT, 10, 10, 17, 100, w, (HMENU)(INT_PTR)1, GetModuleHandleW(0), 0);
    HWND edit = CreateWindowExW(0, L"EDIT", L"", WS_CHILD | WS_VISIBLE, 40, 10, 100, 24, w, (HMENU)(INT_PTR)2, GetModuleHandleW(0), 0);
    ask_all("default", w, bar, edit);
    static const int index[4] = {COLOR_SCROLLBAR, COLOR_3DFACE, COLOR_3DHILIGHT, COLOR_WINDOW};
    static const char *names[4] = {"scrollbar=112233", "3dface=223344", "3dhilight=334455", "window=445566"};
    static const COLORREF change[4] = {RGB(0x11, 0x22, 0x33), RGB(0x22, 0x33, 0x44), RGB(0x33, 0x44, 0x55), RGB(0x44, 0x55, 0x66)};
    COLORREF saved[4];
    for (int i = 0; i < 4; i++) saved[i] = GetSysColor(index[i]);
    for (int i = 0; i < 4; i++) {
        SetSysColors(1, &index[i], &change[i]);
        ask_all(names[i], w, bar, edit);
        SetSysColors(1, &index[i], &saved[i]);
    }
    SetSysColors(4, index, change);
    ask_all("all-four", w, bar, edit);
    /* (The scroll bar's colour the same as the face's, the highlight the
     * same as the window's: the colours an old program's scheme had.) */
    {
        COLORREF same[4] = {RGB(0xC0, 0xC0, 0xC0), RGB(0xC0, 0xC0, 0xC0), RGB(0xFF, 0xFF, 0xFF), RGB(0xFF, 0xFF, 0xFF)};
        SetSysColors(4, index, same);
        ask_all("classic-c0c0c0", w, bar, edit);
        COLORREF other[4] = {RGB(0xC0, 0xC0, 0xC0), RGB(0xC0, 0xC0, 0xC0), RGB(0xFF, 0xFF, 0xFF), RGB(0xEE, 0xEE, 0xEE)};
        SetSysColors(4, index, other);
        ask_all("classic-window-eeeeee", w, bar, edit);
        COLORREF third[4] = {RGB(0xC0, 0xC0, 0xC0), RGB(0xC0, 0xC0, 0xC0), RGB(0xDD, 0xDD, 0xDD), RGB(0xFF, 0xFF, 0xFF)};
        SetSysColors(4, index, third);
        ask_all("classic-hilight-dddddd", w, bar, edit);
    }
    SetSysColors(4, index, saved);
    ask_all("restored", w, bar, edit);
    DestroyWindow(w);
}

/* ── pixels ── */

static int g_red;
static HBRUSH g_red_brush;
static int g_asked[64];

static LRESULT CALLBACK top_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_CTLCOLORSCROLLBAR) {
        int id = lp ? GetDlgCtrlID((HWND)lp) : 0;
        if (id >= 0 && id < 64) g_asked[id]++;
        if (g_red) return (LRESULT)g_red_brush;
    }
    return DefWindowProcW(w, msg, wp, lp);
}

static LRESULT CALLBACK plain_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(w, msg, wp, lp);
}

static HDC g_screen_shot, g_print_shot;
static RECT g_top_rect;

static COLORREF at(HDC shot, int sx, int sy) {
    return GetPixel(shot, sx - g_top_rect.left, sy - g_top_rect.top);
}

/* A bar's colours: across its thickness at the middle of its thumb and
 * at the middle of the track after the thumb, the middle of its first
 * arrow's box and that box's corner pixel. */
static void bar(const char *name, HWND w, LONG object, const char *which) {
    SCROLLBARINFO info;
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    if (!GetScrollBarInfo(w, object, &info)) {
        printf("bar %s %s: none (error %lu)\n", name, which, GetLastError());
        return;
    }
    RECT r = info.rcScrollBar;
    int vertical = object == OBJID_VSCROLL || (object == OBJID_CLIENT && (GetWindowLongW(w, GWL_STYLE) & SBS_VERT));
    int length = vertical ? r.bottom - r.top : r.right - r.left;
    int thick = vertical ? r.right - r.left : r.bottom - r.top;
    printf("bar %s %s: state=%lx length=%d thick=%d button=%d thumb=%d..%d\n", name, which, (unsigned long)info.rgstate[0], length, thick, info.dxyLineButton, info.xyThumbTop, info.xyThumbBottom);
    if (info.rgstate[0] & (STATE_SYSTEM_INVISIBLE | STATE_SYSTEM_OFFSCREEN) || length <= 0 || thick <= 0) return;
    int spots[3] = {(info.xyThumbTop + info.xyThumbBottom) / 2, (info.xyThumbBottom + length - info.dxyLineButton) / 2, info.dxyLineButton / 2};
    const char *spot_names[3] = {"thumb", "track", "arrow"};
    for (int shot = 0; shot < 2; shot++) {
        HDC dc = shot ? g_print_shot : g_screen_shot;
        for (int s = 0; s < 3; s++) {
            printf("  %s %s", shot ? "printwindow" : "screen", spot_names[s]);
            for (int t = 0; t < thick && t < 24; t++) {
                int x = vertical ? r.left + t : r.left + spots[s];
                int y = vertical ? r.top + spots[s] : r.top + t;
                printf(" %06lx", rgb(at(dc, x, y)));
            }
            printf("\n");
        }
        printf("  %s corner %06lx\n", shot ? "printwindow" : "screen", rgb(at(dc, r.left, r.top)));
    }
}

/* The box between two bars. */
static void corner(const char *name, HWND w) {
    RECT wr;
    GetWindowRect(w, &wr);
    RECT cr;
    GetClientRect(w, &cr);
    POINT p = {cr.right, cr.bottom};
    ClientToScreen(w, &p);
    if (p.x + 8 < wr.right && p.y + 8 < wr.bottom) printf("bar %s sizebox: screen %06lx printwindow %06lx\n", name, rgb(at(g_screen_shot, p.x + 8, p.y + 8)), rgb(at(g_print_shot, p.x + 8, p.y + 8)));
}

typedef BOOL(WINAPI *AllowDarkModeForWindow_t)(HWND, BOOL);
typedef int(WINAPI *SetPreferredAppMode_t)(int);
typedef BOOL(WINAPI *ShouldAppsUseDarkMode_t)(void);
static AllowDarkModeForWindow_t allow_dark;
static SetPreferredAppMode_t set_app_mode;
static ShouldAppsUseDarkMode_t should_dark;

static HWND plain_child(HWND top, int id, DWORD style, int x, int y) {
    HWND w = CreateWindowExW(0, L"Scroll2252Plain", L"", WS_CHILD | WS_VISIBLE | style, x, y, 150, 90, top, (HMENU)(INT_PTR)id, GetModuleHandleW(0), 0);
    SCROLLINFO si;
    memset(&si, 0, sizeof si);
    si.cbSize = sizeof si;
    si.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
    si.nMax = 100;
    si.nPage = 20;
    if (style & WS_HSCROLL) SetScrollInfo(w, SB_HORZ, &si, TRUE);
    if (style & WS_VSCROLL) SetScrollInfo(w, SB_VERT, &si, TRUE);
    return w;
}

static HWND list_view(HWND top, int id, int x, int y, int column, int rows) {
    HWND w = CreateWindowExW(0, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | WS_BORDER | LVS_REPORT, x, y, 150, 90, top, (HMENU)(INT_PTR)id, GetModuleHandleW(0), 0);
    LVCOLUMNW c;
    memset(&c, 0, sizeof c);
    c.mask = LVCF_TEXT | LVCF_WIDTH;
    c.cx = column;
    c.pszText = L"Name";
    SendMessageW(w, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
    for (int i = 0; i < rows; i++) {
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT;
        it.iItem = i;
        it.pszText = L"item";
        SendMessageW(w, LVM_INSERTITEMW, 0, (LPARAM)&it);
    }
    return w;
}

static void both_bars(const char *name, HWND w) {
    DWORD style = GetWindowLongW(w, GWL_STYLE);
    printf("window %s style h=%d v=%d\n", name, (style & WS_HSCROLL) != 0, (style & WS_VSCROLL) != 0);
    if (style & WS_HSCROLL) bar(name, w, OBJID_HSCROLL, "horizontal");
    if (style & WS_VSCROLL) bar(name, w, OBJID_VSCROLL, "vertical");
    if ((style & WS_HSCROLL) && (style & WS_VSCROLL)) corner(name, w);
}

static void shoot(HWND top) {
    HDC screen = GetDC(0);
    GetWindowRect(top, &g_top_rect);
    int w = g_top_rect.right - g_top_rect.left, h = g_top_rect.bottom - g_top_rect.top;
    g_screen_shot = CreateCompatibleDC(screen);
    SelectObject(g_screen_shot, CreateCompatibleBitmap(screen, w, h));
    BitBlt(g_screen_shot, 0, 0, w, h, screen, g_top_rect.left, g_top_rect.top, SRCCOPY);
    g_print_shot = CreateCompatibleDC(screen);
    SelectObject(g_print_shot, CreateCompatibleBitmap(screen, w, h));
    BOOL ok = PrintWindow(top, g_print_shot, 0);
    printf("shot %dx%d printwindow=%d\n", w, h, ok);
    ReleaseDC(0, screen);
}

static void unshoot(void) {
    DeleteDC(g_screen_shot);
    DeleteDC(g_print_shot);
}

static void round_of(const char *tag) {
    printf("== pixels %s (ShouldAppsUseDarkMode=%d)\n", tag, should_dark ? should_dark() : -1);
    memset(g_asked, 0, sizeof g_asked);
    HINSTANCE inst = GetModuleHandleW(0);
    HWND top = CreateWindowExW(WS_EX_TOPMOST, L"Scroll2252Top", L"scroll2252", WS_POPUP | WS_CLIPCHILDREN, 60, 60, 820, 520, 0, 0, inst, 0);
    HWND plain = plain_child(top, 1, WS_HSCROLL | WS_VSCROLL, 10, 10);
    HWND honly = plain_child(top, 2, WS_HSCROLL, 170, 10);
    HWND vonly = plain_child(top, 3, WS_VSCROLL, 330, 10);
    HWND dark = plain_child(top, 4, WS_HSCROLL | WS_VSCROLL, 490, 10);
    HRESULT hr_dark = SetWindowTheme(dark, L"DarkMode_Explorer", 0);
    HWND allowed = plain_child(top, 5, WS_HSCROLL | WS_VSCROLL, 650, 10);
    BOOL was = allow_dark ? allow_dark(allowed, TRUE) : -1;
    HRESULT hr_explorer = SetWindowTheme(allowed, L"Explorer", 0);
    HWND allowed_only = plain_child(top, 6, WS_HSCROLL | WS_VSCROLL, 10, 110);
    if (allow_dark) allow_dark(allowed_only, TRUE);
    SendMessageW(allowed_only, WM_THEMECHANGED, 0, 0);
    HWND explorer = plain_child(top, 7, WS_HSCROLL | WS_VSCROLL, 170, 110);
    SetWindowTheme(explorer, L"Explorer", 0);
    printf("SetWindowTheme DarkMode_Explorer=%08lx Explorer=%08lx AllowDarkModeForWindow was=%d\n", (unsigned long)hr_dark, (unsigned long)hr_explorer, was);
    HWND sbh = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_HORZ, 330, 110, 150, 17, top, (HMENU)(INT_PTR)8, inst, 0);
    HWND sbv = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_VERT, 490, 110, 17, 90, top, (HMENU)(INT_PTR)9, inst, 0);
    HWND sbd = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_VERT, 520, 110, 17, 90, top, (HMENU)(INT_PTR)10, inst, 0);
    SetWindowTheme(sbd, L"DarkMode_Explorer", 0);
    HWND sbs[3] = {sbh, sbv, sbd};
    for (int i = 0; i < 3; i++) {
        SCROLLINFO si;
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
        si.nMax = 100;
        si.nPage = 20;
        SetScrollInfo(sbs[i], SB_CTL, &si, TRUE);
    }
    HWND lvh = list_view(top, 11, 10, 210, 400, 2);
    HWND lvv = list_view(top, 12, 170, 210, 60, 40);
    HWND lvb = list_view(top, 13, 330, 210, 400, 40);
    HWND lvd = list_view(top, 14, 490, 210, 400, 40);
    SetWindowTheme(lvd, L"DarkMode_Explorer", 0);
    HWND lve = list_view(top, 15, 650, 210, 400, 40);
    SetWindowTheme(lve, L"Explorer", 0);
    HWND lb = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | WS_BORDER | WS_VSCROLL | LBS_NOINTEGRALHEIGHT, 10, 310, 150, 90, top, (HMENU)(INT_PTR)16, inst, 0);
    for (int i = 0; i < 40; i++) SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"item");
    HWND ed = CreateWindowExW(0, L"EDIT", L"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9\r\n10\r\n11\r\n12 a long line that does not fit the control at all, not at all", WS_CHILD | WS_VISIBLE | WS_BORDER | WS_VSCROLL | WS_HSCROLL | ES_MULTILINE | ES_AUTOHSCROLL | ES_AUTOVSCROLL, 170, 310, 150, 90, top,
                              (HMENU)(INT_PTR)17, inst, 0);
    HWND tv = CreateWindowExW(0, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | WS_BORDER | TVS_HASLINES, 330, 310, 150, 90, top, (HMENU)(INT_PTR)18, inst, 0);
    for (int i = 0; i < 40; i++) {
        TVINSERTSTRUCTW in;
        memset(&in, 0, sizeof in);
        in.hParent = TVI_ROOT;
        in.hInsertAfter = TVI_LAST;
        in.item.mask = TVIF_TEXT;
        in.item.pszText = L"a tree item whose label is wider than the control";
        SendMessageW(tv, TVM_INSERTITEMW, 0, (LPARAM)&in);
    }
    SetCursorPos(5, 5);
    ShowWindow(top, SW_SHOWNOACTIVATE);
    UpdateWindow(top);
    pump(700);
    shoot(top);
    both_bars("plain", plain);
    both_bars("only-horizontal", honly);
    both_bars("only-vertical", vonly);
    both_bars("DarkMode_Explorer", dark);
    both_bars("allowed+Explorer", allowed);
    both_bars("allowed", allowed_only);
    both_bars("Explorer", explorer);
    bar("scrollbar-control", sbh, OBJID_CLIENT, "horizontal");
    bar("scrollbar-control", sbv, OBJID_CLIENT, "vertical");
    bar("scrollbar-control-DarkMode_Explorer", sbd, OBJID_CLIENT, "vertical");
    both_bars("listview-wide", lvh);
    both_bars("listview-long", lvv);
    both_bars("listview-wide-long", lvb);
    both_bars("listview-DarkMode_Explorer", lvd);
    both_bars("listview-Explorer", lve);
    both_bars("listbox", lb);
    both_bars("edit", ed);
    both_bars("treeview", tv);
    printf("WM_CTLCOLORSCROLLBAR sent by:");
    for (int i = 0; i < 64; i++) {
        if (g_asked[i]) printf(" id%d=%d", i, g_asked[i]);
    }
    printf("\n");
    unshoot();
    /* The parent answers WM_CTLCOLORSCROLLBAR with a red brush. */
    g_red = 1;
    memset(g_asked, 0, sizeof g_asked);
    RedrawWindow(top, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW);
    pump(400);
    shoot(top);
    bar("red scrollbar-control", sbh, OBJID_CLIENT, "horizontal");
    bar("red scrollbar-control", sbv, OBJID_CLIENT, "vertical");
    both_bars("red plain", plain);
    both_bars("red listview-wide-long", lvb);
    printf("red WM_CTLCOLORSCROLLBAR sent by:");
    for (int i = 0; i < 64; i++) {
        if (g_asked[i]) printf(" id%d=%d", i, g_asked[i]);
    }
    printf("\n");
    unshoot();
    g_red = 0;
    DestroyWindow(top);
    /* A top-level window with bars of its own, plain and with
     * DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE). */
    for (int dwm = 0; dwm < 2; dwm++) {
        HWND t = CreateWindowExW(WS_EX_TOPMOST, L"Scroll2252Plain", L"scroll2252", WS_OVERLAPPEDWINDOW | WS_HSCROLL | WS_VSCROLL, 100, 100, 400, 300, 0, 0, inst, 0);
        HRESULT hr = 0;
        if (dwm) {
            BOOL on = TRUE;
            hr = DwmSetWindowAttribute(t, 20, &on, sizeof on);
        }
        SCROLLINFO si;
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
        si.nMax = 100;
        si.nPage = 20;
        SetScrollInfo(t, SB_HORZ, &si, TRUE);
        SetScrollInfo(t, SB_VERT, &si, TRUE);
        ShowWindow(t, SW_SHOWNOACTIVATE);
        UpdateWindow(t);
        pump(700);
        shoot(t);
        printf("top-level dwm20=%d hr=%08lx\n", dwm, (unsigned long)hr);
        both_bars(dwm ? "top-level-dwm20" : "top-level", t);
        unshoot();
        DestroyWindow(t);
    }
}

static void pixels(void) {
    HMODULE ux = LoadLibraryW(L"uxtheme.dll");
    allow_dark = (AllowDarkModeForWindow_t)GetProcAddress(ux, MAKEINTRESOURCEA(133));
    set_app_mode = (SetPreferredAppMode_t)GetProcAddress(ux, MAKEINTRESOURCEA(135));
    should_dark = (ShouldAppsUseDarkMode_t)GetProcAddress(ux, MAKEINTRESOURCEA(132));
    g_red_brush = CreateSolidBrush(RGB(255, 0, 0));
    printf("IsThemeActive=%d IsAppThemed=%d\n", IsThemeActive(), IsAppThemed());
    round_of("default");
    if (set_app_mode) {
        int was = set_app_mode(2);
        printf("SetPreferredAppMode(ForceDark) was=%d\n", was);
        round_of("force-dark");
        set_app_mode(was);
    }
}

int main(int argc, char **argv) {
    setvbuf(stdout, 0, _IONBF, 0);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.hCursor = LoadCursorW(0, (LPCWSTR)IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_3DFACE + 1);
    wc.lpszClassName = L"Scroll2252Top";
    RegisterClassW(&wc);
    wc.lpfnWndProc = plain_proc;
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"Scroll2252Plain";
    RegisterClassW(&wc);
    printf("scroll2252 %d-bit %s\n", (int)sizeof(void *) * 8,
#ifdef NOMANIFEST
           "no manifest"
#else
           "comctl32 6"
#endif
    );
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "colors")) colors();
        else if (!strcmp(argv[i], "ctlcolor")) ctlcolor();
        else if (!strcmp(argv[i], "pixels")) pixels();
    }
    return 0;
}
