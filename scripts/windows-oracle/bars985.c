/* What the MIRROR guest's "leftovers" left unexplained (#985): the font a
 * toolbar and a status bar take when none is given, a TBSTYLE_LIST
 * toolbar's buttons without images, a status bar's height, RB_HITTEST
 * along rebar bands (gripper, no text), the WM_MEASUREITEM an
 * owner-drawn list box sends, and where SendInput's absolute moves put
 * the pointer.
 *
 *   cl /nologo /W3 bars985.c user32.lib gdi32.lib comctl32.lib
 *   bars985.exe > bars985.txt
 *
 * No manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <stddef.h>
#include <string.h>

static HWND top;
static int answer_height = 18; /* WM_MEASUREITEM's answer; 0: leave it */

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

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_MEASUREITEM) {
        MEASUREITEMSTRUCT *mi = (MEASUREITEMSTRUCT *)lp;
        printf("    WM_MEASUREITEM wParam %u: CtlType %u CtlID %u itemID %d itemWidth %u itemHeight %u itemData %lu\n", (unsigned)wp, mi->CtlType, mi->CtlID, (int)mi->itemID, mi->itemWidth, mi->itemHeight, (unsigned long)mi->itemData);
        if (answer_height)
            mi->itemHeight = answer_height;
        return TRUE;
    }
    if (msg == WM_DRAWITEM) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        FillRect(d->hDC, &d->rcItem, (HBRUSH)GetStockObject(GRAY_BRUSH));
        return TRUE;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void font_of(const char *what, HFONT font) {
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    if (!font) {
        printf("  %s: no font (WM_GETFONT 0)\n", what);
        return;
    }
    GetObjectW(font, sizeof lf, &lf);
    HDC dc = GetDC(0);
    HGDIOBJ old = SelectObject(dc, font);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    printf("  %s: \"%ls\" lfHeight %ld weight %ld; tmHeight %ld ascent %ld descent %ld ext.leading %ld ave %ld;", what, lf.lfFaceName, lf.lfHeight, lf.lfWeight, tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmExternalLeading, tm.tmAveCharWidth);
    static const WCHAR *const words[] = {L"First", L"Second", L"Ready", L"Ab"};
    for (int i = 0; i < 4; i++) {
        SIZE s;
        GetTextExtentPoint32W(dc, words[i], (int)wcslen(words[i]), &s);
        RECT r = {0, 0, 0, 0};
        DrawTextW(dc, words[i], -1, &r, DT_CALCRECT | DT_SINGLELINE);
        printf(" %ls %ldx%ld (DrawText %ld)", words[i], s.cx, s.cy, r.right);
    }
    printf("\n");
    SelectObject(dc, old);
    ReleaseDC(0, dc);
}

static void fonts(void) {
    printf("fonts\n");
    LOGFONTW lf;
    SystemParametersInfoW(SPI_GETICONTITLELOGFONT, sizeof lf, &lf, 0);
    HFONT icon = CreateFontIndirectW(&lf);
    font_of("SPI_GETICONTITLELOGFONT", icon);
    NONCLIENTMETRICSW ncm;
    memset(&ncm, 0, sizeof ncm);
    ncm.cbSize = sizeof ncm;
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
    HFONT status = CreateFontIndirectW(&ncm.lfStatusFont);
    font_of("lfStatusFont", status);
    font_of("DEFAULT_GUI_FONT", (HFONT)GetStockObject(DEFAULT_GUI_FONT));
    font_of("SYSTEM_FONT", (HFONT)GetStockObject(SYSTEM_FONT));
    HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_LIST, 10, 150, 300, 28, top, (HMENU)102, 0, 0);
    font_of("a toolbar's WM_GETFONT", (HFONT)SendMessageW(tb, WM_GETFONT, 0, 0));
    DestroyWindow(tb);
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE | SBARS_SIZEGRIP, 0, 0, 0, 0, top, (HMENU)104, 0, 0);
    font_of("a status bar's WM_GETFONT", (HFONT)SendMessageW(sb, WM_GETFONT, 0, 0));
    DestroyWindow(sb);
    HWND rb = CreateWindowExW(0, REBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE, 10, 190, 380, 26, top, (HMENU)103, 0, 0);
    font_of("a rebar's WM_GETFONT", (HFONT)SendMessageW(rb, WM_GETFONT, 0, 0));
    DestroyWindow(rb);
    printf("  SM_CXSCREEN %d SM_CYSCREEN %d SM_CYBORDER %d SM_CXVSCROLL %d SM_CYHSCROLL %d SM_CYCAPTION %d SM_CYMENU %d\n", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN), GetSystemMetrics(SM_CYBORDER), GetSystemMetrics(SM_CXVSCROLL),
           GetSystemMetrics(SM_CYHSCROLL), GetSystemMetrics(SM_CYCAPTION), GetSystemMetrics(SM_CYMENU));
}

static void toolbar_case(const char *what, DWORD style, int bitmap0, HFONT font, int with_bitmaps) {
    HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | style, 10, 150, 300, 40, top, (HMENU)102, 0, 0);
    SendMessageW(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    if (font)
        SendMessageW(tb, WM_SETFONT, (WPARAM)font, 0);
    if (bitmap0)
        SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(0, 0));
    if (with_bitmaps) {
        TBADDBITMAP ab = {HINST_COMMCTRL, IDB_STD_SMALL_COLOR};
        SendMessageW(tb, TB_ADDBITMAP, 0, (LPARAM)&ab);
    }
    TBBUTTON buttons[3];
    memset(buttons, 0, sizeof buttons);
    static const WCHAR *const texts[] = {L"First", L"Second", L"Ab"};
    for (int i = 0; i < 3; i++) {
        buttons[i].iBitmap = with_bitmaps ? i : I_IMAGENONE;
        buttons[i].idCommand = 1 + i;
        buttons[i].fsState = TBSTATE_ENABLED;
        buttons[i].fsStyle = BTNS_BUTTON | (i < 2 ? BTNS_AUTOSIZE : 0);
        buttons[i].iString = (INT_PTR)texts[i];
    }
    SendMessageW(tb, TB_ADDBUTTONSW, 3, (LPARAM)buttons);
    UpdateWindow(tb);
    RECT cr, wr;
    GetClientRect(tb, &cr);
    GetWindowRect(tb, &wr);
    MapWindowPoints(0, top, (POINT *)&wr, 2);
    DWORD size = (DWORD)SendMessageW(tb, TB_GETBUTTONSIZE, 0, 0);
    DWORD pad = (DWORD)SendMessageW(tb, TB_GETPADDING, 0, 0);
    printf("  toolbar, %s: window %ld,%ld..%ld,%ld client %ld x %ld; TB_GETBUTTONSIZE %u x %u; TB_GETPADDING %u,%u; TB_GETITEMRECT", what, wr.left, wr.top, wr.right, wr.bottom, cr.right, cr.bottom, LOWORD(size), HIWORD(size), LOWORD(pad), HIWORD(pad));
    for (int i = 0; i < 3; i++) {
        RECT r = {0};
        SendMessageW(tb, TB_GETITEMRECT, i, (LPARAM)&r);
        printf(" %d:%ld,%ld..%ld,%ld", i, r.left, r.top, r.right, r.bottom);
    }
    printf("\n");
    DestroyWindow(tb);
}

static void toolbars(void) {
    printf("toolbars (300 x 40, CCS_NOPARENTALIGN | CCS_NORESIZE; buttons \"First\" and \"Second\" BTNS_AUTOSIZE, \"Ab\" not)\n");
    HFONT gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    toolbar_case("TBSTYLE_LIST | CCS_NODIVIDER, bitmaps 0 x 0, no images", TBSTYLE_LIST | CCS_NODIVIDER, 1, 0, 0);
    toolbar_case("TBSTYLE_LIST, bitmaps 0 x 0, no images", TBSTYLE_LIST, 1, 0, 0);
    toolbar_case("TBSTYLE_LIST | TBSTYLE_FLAT | CCS_NODIVIDER, bitmaps 0 x 0, no images", TBSTYLE_LIST | TBSTYLE_FLAT | CCS_NODIVIDER, 1, 0, 0);
    toolbar_case("TBSTYLE_LIST | TBSTYLE_FLAT, bitmaps 0 x 0, no images", TBSTYLE_LIST | TBSTYLE_FLAT, 1, 0, 0);
    toolbar_case("TBSTYLE_LIST | CCS_NODIVIDER, no images", TBSTYLE_LIST | CCS_NODIVIDER, 0, 0, 0);
    toolbar_case("CCS_NODIVIDER, no images", CCS_NODIVIDER, 0, 0, 0);
    toolbar_case("TBSTYLE_LIST | CCS_NODIVIDER, standard images", TBSTYLE_LIST | CCS_NODIVIDER, 0, 0, 1);
    toolbar_case("CCS_NODIVIDER, standard images", CCS_NODIVIDER, 0, 0, 1);
    toolbar_case("TBSTYLE_LIST | CCS_NODIVIDER, bitmaps 0 x 0, no images, DEFAULT_GUI_FONT", TBSTYLE_LIST | CCS_NODIVIDER, 1, gui, 0);
    toolbar_case("TBSTYLE_LIST | CCS_NODIVIDER, standard images, DEFAULT_GUI_FONT", TBSTYLE_LIST | CCS_NODIVIDER, 0, gui, 1);
    toolbar_case("CCS_NODIVIDER, standard images, DEFAULT_GUI_FONT", CCS_NODIVIDER, 0, gui, 1);
}

static void status_case(const char *what, HWND parent, DWORD style, HFONT font) {
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE | style, 0, 0, 0, 0, parent, (HMENU)104, 0, 0);
    RECT wr, cr, pr;
    GetWindowRect(sb, &wr);
    if (font) {
        SendMessageW(sb, WM_SETFONT, (WPARAM)font, 0);
        SendMessageW(sb, WM_SIZE, 0, 0);
        GetWindowRect(sb, &wr);
    }
    GetClientRect(sb, &cr);
    GetClientRect(parent, &pr);
    int borders[3] = {0};
    SendMessageW(sb, SB_GETBORDERS, 0, (LPARAM)borders);
    RECT part = {0};
    SendMessageW(sb, SB_GETRECT, 0, (LPARAM)&part);
    printf("  status bar, %s: %ld high, client %ld x %ld (parent's client %ld x %ld); SB_GETBORDERS %d %d %d; SB_GETRECT 0 %ld %ld %ld %ld\n", what, wr.bottom - wr.top, cr.right, cr.bottom, pr.right, pr.bottom, borders[0], borders[1], borders[2], part.left, part.top, part.right, part.bottom);
    {
        /* SB_SETMINHEIGHT 30 */
        SendMessageW(sb, SB_SETMINHEIGHT, 30, 0);
        SendMessageW(sb, WM_SIZE, 0, 0);
        GetWindowRect(sb, &wr);
        printf("    after SB_SETMINHEIGHT 30: %ld high\n", wr.bottom - wr.top);
    }
    DestroyWindow(sb);
}

static void statuses(void) {
    printf("status bars\n");
    HFONT gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    HWND popup = CreateWindowExW(0, L"Bars985", L"popup", WS_POPUP | WS_VISIBLE, 150, 150, 300, 200, 0, 0, 0, 0);
    status_case("SBARS_SIZEGRIP in a WS_OVERLAPPEDWINDOW", top, SBARS_SIZEGRIP, 0);
    status_case("no grip in a WS_OVERLAPPEDWINDOW", top, 0, 0);
    status_case("SBARS_SIZEGRIP in a WS_POPUP", popup, SBARS_SIZEGRIP, 0);
    status_case("no grip in a WS_POPUP", popup, 0, 0);
    status_case("SBARS_SIZEGRIP, DEFAULT_GUI_FONT", top, SBARS_SIZEGRIP, gui);
    status_case("no grip, DEFAULT_GUI_FONT", top, 0, gui);
    status_case("no grip, SYSTEM_FONT", top, 0, (HFONT)GetStockObject(SYSTEM_FONT));
    status_case("CCS_TOP", top, CCS_TOP, 0);
    DestroyWindow(popup);
}

static void rebar_case(const char *what, DWORD rstyle, DWORD bstyle, const WCHAR *text) {
    HWND rebar = CreateWindowExW(0, REBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE | rstyle, 10, 190, 380, 26, top, (HMENU)103, 0, 0);
    HWND kids[2];
    for (int i = 0; i < 2; i++) {
        kids[i] = CreateWindowExW(0, L"BUTTON", i ? L"B" : L"A", WS_CHILD | WS_VISIBLE, 0, 0, 60, 20, rebar, (HMENU)(INT_PTR)(110 + i), 0, 0);
        REBARBANDINFOW band;
        memset(&band, 0, sizeof band);
        band.cbSize = offsetof(REBARBANDINFOW, rcChevronLocation);
        band.fMask = RBBIM_CHILD | RBBIM_CHILDSIZE | RBBIM_SIZE | RBBIM_STYLE | RBBIM_IDEALSIZE | RBBIM_LPARAM | (text ? RBBIM_TEXT : 0);
        band.fStyle = bstyle | (i ? 0 : RBBS_USECHEVRON);
        band.hwndChild = kids[i];
        band.lpText = (WCHAR *)text;
        band.cxMinChild = 40;
        band.cyMinChild = 20;
        band.cx = 150;
        band.cxIdeal = i ? 0 : 300;
        band.lParam = 7 + i;
        SendMessageW(rebar, RB_INSERTBANDW, (WPARAM)-1, (LPARAM)&band);
    }
    UpdateWindow(top);
    printf("  rebar, %s:", what);
    for (int i = 0; i < 2; i++) {
        RECT r = {0}, b = {0}, k;
        SendMessageW(rebar, RB_GETRECT, i, (LPARAM)&r);
        SendMessageW(rebar, RB_GETBANDBORDERS, i, (LPARAM)&b);
        GetWindowRect(kids[i], &k);
        MapWindowPoints(0, rebar, (POINT *)&k, 2);
        printf(" band %d rect %ld %ld %ld %ld borders %ld %ld %ld %ld child %ld %ld %ld %ld;", i, r.left, r.top, r.right, r.bottom, b.left, b.top, b.right, b.bottom, k.left, k.top, k.right, k.bottom);
    }
    RECT cr;
    GetClientRect(rebar, &cr);
    printf(" client %ld x %ld\n", cr.right, cr.bottom);
    static const int ys[] = {-1, 0, 1, 2, 3, 12, 21, 22, 23, 24, 25};
    for (int k = 0; k < (int)(sizeof ys / sizeof ys[0]); k++) {
        printf("    RB_HITTEST along x at y %d (x:flags,band):", ys[k]);
        UINT last_flags = 0xFFFF;
        int last_band = -9;
        for (int x = -2; x < 382; x++) {
            RBHITTESTINFO ht = {{x, ys[k]}, 0, 0};
            SendMessageW(rebar, RB_HITTEST, 0, (LPARAM)&ht);
            if (ht.flags != last_flags || ht.iBand != last_band) {
                printf(" %d:%x,%d", x, ht.flags, ht.iBand);
                last_flags = ht.flags, last_band = ht.iBand;
            }
        }
        printf("\n");
    }
    DestroyWindow(rebar);
}

static void rebars(void) {
    printf("rebars (380 x 26 at 10,190, CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE; two bands 150 wide, children 40 x 20 at least, the first RBBS_USECHEVRON with cxIdeal 300)\n");
    rebar_case("RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE", RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, 0);
    rebar_case("RBS_BANDBORDERS, RBBS_GRIPPERALWAYS", RBS_BANDBORDERS, RBBS_GRIPPERALWAYS, 0);
    rebar_case("RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE", 0, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, 0);
    rebar_case("RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, text \"Ab\"", RBS_BANDBORDERS, RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE, L"Ab");
    rebar_case("RBS_BANDBORDERS, RBBS_NOGRIPPER | RBBS_CHILDEDGE, text \"Ab\"", RBS_BANDBORDERS, RBBS_NOGRIPPER | RBBS_CHILDEDGE, L"Ab");
    rebar_case("RBS_BANDBORDERS, RBBS_NOGRIPPER", RBS_BANDBORDERS, RBBS_NOGRIPPER, 0);
}

static void list_case(const char *what, DWORD style, int answer, HFONT font) {
    answer_height = answer;
    printf("  list box, %s, the parent answering %d:\n", what, answer);
    HWND lb = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | WS_BORDER | LBS_HASSTRINGS | style, 10, 10, 150, 60, top, (HMENU)90, 0, 0);
    printf("    (made)\n");
    if (font) {
        SendMessageW(lb, WM_SETFONT, (WPARAM)font, 0);
        printf("    (WM_SETFONT)\n");
    }
    SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"one");
    SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"two");
    printf("    (two added)\n");
    RECT r = {0};
    SendMessageW(lb, LB_GETITEMRECT, 1, (LPARAM)&r);
    printf("    LB_GETITEMHEIGHT 0: %d; LB_GETITEMRECT 1: %ld %ld %ld %ld\n", (int)SendMessageW(lb, LB_GETITEMHEIGHT, 0, 0), r.left, r.top, r.right, r.bottom);
    DestroyWindow(lb);
}

static void lists(void) {
    printf("owner-drawn list boxes (150 x 60, WS_BORDER)\n");
    list_case("LBS_OWNERDRAWFIXED", LBS_OWNERDRAWFIXED, 18, 0);
    list_case("LBS_OWNERDRAWFIXED", LBS_OWNERDRAWFIXED, 0, 0);
    list_case("LBS_OWNERDRAWFIXED | WS_VSCROLL", LBS_OWNERDRAWFIXED | WS_VSCROLL, 18, 0);
    list_case("LBS_OWNERDRAWFIXED, DEFAULT_GUI_FONT given after", LBS_OWNERDRAWFIXED, 18, (HFONT)GetStockObject(DEFAULT_GUI_FONT));
    list_case("LBS_OWNERDRAWVARIABLE", LBS_OWNERDRAWVARIABLE, 18, 0);
    list_case("not owner-drawn", 0, 18, 0);
}

static void pointer(void) {
    printf("SendInput, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, dx = (x * 65536 + cx - 1) / cx (cx, cy: SM_CXSCREEN, SM_CYSCREEN)\n");
    int cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
    static const int points[][2] = {{348, 381}, {350, 381}, {0, 0}, {1, 1}, {100, 200}, {1023, 767}};
    for (int i = 0; i < 6; i++) {
        INPUT in;
        memset(&in, 0, sizeof in);
        in.type = INPUT_MOUSE;
        in.mi.dx = (points[i][0] * 65536 + cx - 1) / cx;
        in.mi.dy = (points[i][1] * 65536 + cy - 1) / cy;
        in.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
        SendInput(1, &in, sizeof in);
        spin(60);
        POINT cur;
        GetCursorPos(&cur);
        printf("  to %d,%d (dx %ld dy %ld): GetCursorPos %ld,%ld\n", points[i][0], points[i][1], in.mi.dx, in.mi.dy, cur.x, cur.y);
    }
    static const int raw[][2] = {{32768, 32768}, {65535, 65535}, {65536, 65536}, {16384, 49152}};
    for (int i = 0; i < 4; i++) {
        INPUT in;
        memset(&in, 0, sizeof in);
        in.type = INPUT_MOUSE;
        in.mi.dx = raw[i][0];
        in.mi.dy = raw[i][1];
        in.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
        SendInput(1, &in, sizeof in);
        spin(60);
        POINT cur;
        GetCursorPos(&cur);
        printf("  dx %d dy %d: GetCursorPos %ld,%ld\n", raw[i][0], raw[i][1], cur.x, cur.y);
    }
}

int main(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_COOL_CLASSES | ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Bars985";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Bars985", L"Bars985", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 420, 340, 0, 0, 0, 0);
    SetForegroundWindow(top);
    RECT r;
    GetClientRect(top, &r);
    printf("bars985: comctl32 %s; a WS_OVERLAPPEDWINDOW 420 x 340, client %ld x %ld\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", r.right, r.bottom);
    spin(200);
    fonts();
    toolbars();
    statuses();
    rebars();
    lists();
    pointer();
    DestroyWindow(top);
    return 0;
}
