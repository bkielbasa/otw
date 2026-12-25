/* What a status bar shows after it is made, given parts and text, moved,
 * shown and uncovered (#2134: 7-Zip File Manager's left panel's status
 * bar was blank right after View > 2 Panels).
 *
 * A main window (client 780 x 460, COLOR_BTNFACE) holds "panels": child
 * windows of a class with no class style and a COLOR_WINDOW background,
 * as 7-Zip's are, each with a status bar (WS_CHILD | WS_VISIBLE, made
 * with the name "Status", SB_SETPARTS 220, 320, 420, -1, four texts).
 * Each case does what it says, the messages are dispatched, and for each
 * bar its rectangle in the main window's client area is printed and, for
 * each part, how many of its pixels differ from its own top right inner
 * corner (its text's ink; GetPixel of the bar's DC, nothing is redrawn
 * for the measurement), and SB_GETTEXTLENGTH of each part.
 *
 * Cases:
 *  f9: 7-Zip's View > 2 Panels. Panel A is made at 0, 0, 780 x 260 and
 *    its bar given parts and texts, then A is moved to 0, 30, 780 x 430
 *    (its WM_SIZE moves its bar along its bottom, as 7-Zip's does); then
 *    panel B is made the same way at 0, 0, 780 x 260 over A, and A is
 *    moved to 0, 30, 388 x 430 and B to 392, 30, 388 x 430.
 *  text first: SB_SETTEXT of part 0 before SB_SETPARTS.
 *  hidden bar: the bar made without WS_VISIBLE, given parts and texts,
 *    then ShowWindow(SW_SHOW).
 *  hidden panel: the panel made without WS_VISIBLE, its bar given parts
 *    and texts, then the panel shown.
 *  simple: SB_SIMPLE on and off after the texts.
 *  size: the panel made narrower with SetWindowPos and the bar sent
 *    WM_SIZE (no move of its own).
 *
 *   cl /nologo /W3 sb2134.c user32.lib gdi32.lib comctl32.lib
 *   sb2134.exe > sb2134.txt
 *
 * With /DV6, comctl32 version 6 (a manifest dependency, as 7-Zip has).
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#ifdef V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND g_main;
/* The panels' class: no class style (7-Zip's), or CS_HREDRAW | CS_VREDRAW. */
static const wchar_t *g_panel_class = L"sb2134panel";
static const wchar_t *g_texts[4] = {L"0 / 3 object(s) selected", L"70 012", L"9 999", L"2026-12-25 05:39"};

static void pump(void) {
    MSG msg;
    for (int i = 0; i < 6; i++) {
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Sleep(40);
    }
}

/* The bar of a panel (its only child). */
static HWND bar_of(HWND panel) {
    return FindWindowExW(panel, NULL, STATUSCLASSNAMEW, NULL);
}

/* As 7-Zip's ChangeWindowSize: the bar along the panel's bottom, its own
 * height kept. */
static LRESULT CALLBACK panel_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_SIZE) {
        HWND bar = bar_of(hwnd);
        if (bar && GetPropW(hwnd, L"move")) {
            RECT r;
            GetWindowRect(bar, &r);
            int h = r.bottom - r.top;
            MoveWindow(bar, 0, HIWORD(lparam) - h, LOWORD(lparam), h, TRUE);
        }
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static LRESULT CALLBACK main_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static void set_parts(HWND bar) {
    int sizes[4] = {220, 320, 420, -1};
    SendMessageW(bar, SB_SETPARTS, 4, (LPARAM)sizes);
}

static void set_texts(HWND bar) {
    for (int i = 0; i < 4; i++)
        SendMessageW(bar, SB_SETTEXTW, i, (LPARAM)g_texts[i]);
}

/* A panel at x, y, w x h with its bar; parts and texts given unless
 * `bare`. */
static HWND make_panel(int x, int y, int w, int h, DWORD panel_style, DWORD bar_style, BOOL bare) {
    HWND panel = CreateWindowExW(0, g_panel_class, NULL, WS_CHILD | panel_style, x, y, w, h, g_main, NULL, GetModuleHandleW(NULL), NULL);
    SetPropW(panel, L"move", (HANDLE)1);
    HWND bar = CreateWindowExW(0, STATUSCLASSNAMEW, L"Status", WS_CHILD | bar_style, 0, 0, 0, 0, panel, (HMENU)100, GetModuleHandleW(NULL), NULL);
    if (!bare) {
        set_parts(bar);
        set_texts(bar);
    }
    return panel;
}

static void report(const char *name, HWND panel) {
    HWND bar = bar_of(panel);
    RECT r;
    GetWindowRect(bar, &r);
    MapWindowPoints(NULL, g_main, (POINT *)&r, 2);
    printf("  %s bar %ld %ld %ld %ld visible %d:", name, r.left, r.top, r.right, r.bottom, IsWindowVisible(bar) ? 1 : 0);
    HDC dc = GetDC(bar);
    int parts = (int)SendMessageW(bar, SB_GETPARTS, 0, 0);
    for (int i = 0; i < parts; i++) {
        RECT p;
        if (!SendMessageW(bar, SB_GETRECT, i, (LPARAM)&p))
            continue;
        COLORREF back = GetPixel(dc, p.right - 3, p.top + 2);
        int ink = 0;
        for (int yy = p.top + 1; yy < p.bottom - 1; yy++)
            for (int xx = p.left + 1; xx < p.right - 1; xx++)
                if (GetPixel(dc, xx, yy) != back)
                    ink++;
        printf(" part %d ink %d length %d;", i, ink, LOWORD(SendMessageW(bar, SB_GETTEXTLENGTHW, i, 0)));
    }
    printf("\n");
    ReleaseDC(bar, dc);
}

/* A window's update region: its rectangles (client coordinates). */
static void print_update(const char *name, HWND hwnd) {
    HRGN rgn = CreateRectRgn(0, 0, 0, 0);
    int kind = GetUpdateRgn(hwnd, rgn, FALSE);
    printf("  update %s:", name);
    if (kind == NULLREGION || kind == ERROR) {
        printf(" none\n");
        DeleteObject(rgn);
        return;
    }
    DWORD size = GetRegionData(rgn, 0, NULL);
    RGNDATA *data = (RGNDATA *)HeapAlloc(GetProcessHeap(), 0, size);
    GetRegionData(rgn, size, data);
    RECT *r = (RECT *)data->Buffer;
    for (DWORD i = 0; i < data->rdh.nCount; i++)
        printf(" %ld %ld %ld %ld;", r[i].left, r[i].top, r[i].right, r[i].bottom);
    printf("\n");
    HeapFree(GetProcessHeap(), 0, data);
    DeleteObject(rgn);
}

static void destroy_panels(void) {
    HWND child;
    while ((child = GetWindow(g_main, GW_CHILD)) != NULL)
        DestroyWindow(child);
    pump();
}

int main(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = main_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"sb2134main";
    wc.hCursor = LoadCursorW(NULL, (LPCWSTR)IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    RegisterClassW(&wc);
    wc.lpfnWndProc = panel_proc;
    wc.lpszClassName = L"sb2134panel";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);
    wc.lpszClassName = L"sb2134redraw";
    wc.style = CS_HREDRAW | CS_VREDRAW;
    RegisterClassW(&wc);
    RECT want = {0, 0, 780, 460};
    AdjustWindowRect(&want, WS_OVERLAPPEDWINDOW, FALSE);
    g_main = CreateWindowExW(0, L"sb2134main", L"sb2134", WS_OVERLAPPEDWINDOW, 20, 20, want.right - want.left, want.bottom - want.top, NULL, NULL, GetModuleHandleW(NULL), NULL);
    ShowWindow(g_main, SW_SHOWNORMAL);
    SetForegroundWindow(g_main);
    pump();

    printf("case f9:\n");
    HWND a = make_panel(0, 0, 780, 260, WS_VISIBLE, WS_VISIBLE, FALSE);
    MoveWindow(a, 0, 30, 780, 430, TRUE);
    pump();
    report("one panel, A", a);
    HWND b = make_panel(0, 0, 780, 260, WS_VISIBLE, WS_VISIBLE, FALSE);
    report("B made over A, A", a);
    report("B made over A, B", b);
    MoveWindow(a, 0, 30, 388, 430, TRUE);
    MoveWindow(b, 392, 30, 388, 430, TRUE);
    report("moved, before messages, A", a);
    pump();
    report("two panels, A", a);
    report("two panels, B", b);
    destroy_panels();

    /* Round 2: as f9, but A's bar given its texts again right after the
     * moves, before any WM_PAINT (7-Zip refreshes a bar from a posted
     * message), and the update rectangles printed. */
    for (int redraw = 0; redraw < 2; redraw++) {
    g_panel_class = redraw ? L"sb2134redraw" : L"sb2134panel";
    printf("case f9 then texts%s:\n", redraw ? ", panels CS_HREDRAW | CS_VREDRAW" : "");
    a = make_panel(0, 0, 780, 260, WS_VISIBLE, WS_VISIBLE, FALSE);
    MoveWindow(a, 0, 30, 780, 430, TRUE);
    pump();
    b = make_panel(0, 0, 780, 260, WS_VISIBLE, WS_VISIBLE, FALSE);
    pump();
    print_update("after B, A", a);
    MoveWindow(a, 0, 30, 388, 430, TRUE);
    print_update("A moved, A", a);
    print_update("A moved, A's bar", bar_of(a));
    print_update("A moved, main", g_main);
    MoveWindow(b, 392, 30, 388, 430, TRUE);
    print_update("B moved, A", a);
    print_update("B moved, A's bar", bar_of(a));
    print_update("B moved, B", b);
    print_update("B moved, main", g_main);
    set_texts(bar_of(a));
    print_update("texts, A", a);
    print_update("texts, A's bar", bar_of(a));
    pump();
    report("two panels, A", a);
    report("two panels, B", b);
    destroy_panels();

    printf("case grow then texts%s:\n", redraw ? ", panels CS_HREDRAW | CS_VREDRAW" : "");
    a = make_panel(0, 30, 388, 300, WS_VISIBLE, WS_VISIBLE, FALSE);
    pump();
    MoveWindow(a, 0, 30, 780, 430, TRUE);
    print_update("A grown, A", a);
    print_update("A grown, A's bar", bar_of(a));
    set_texts(bar_of(a));
    pump();
    report("A", a);
    destroy_panels();
    }
    g_panel_class = L"sb2134panel";

    printf("case text first:\n");
    a = make_panel(0, 30, 780, 430, WS_VISIBLE, WS_VISIBLE, TRUE);
    SendMessageW(bar_of(a), SB_SETTEXTW, 0, (LPARAM)g_texts[0]);
    set_parts(bar_of(a));
    SendMessageW(bar_of(a), SB_SETTEXTW, 1, (LPARAM)g_texts[1]);
    pump();
    report("A", a);
    destroy_panels();

    printf("case hidden bar:\n");
    a = make_panel(0, 30, 780, 430, WS_VISIBLE, 0, FALSE);
    pump();
    ShowWindow(bar_of(a), SW_SHOW);
    pump();
    report("A", a);
    destroy_panels();

    printf("case hidden panel:\n");
    a = make_panel(0, 30, 780, 430, 0, WS_VISIBLE, FALSE);
    pump();
    ShowWindow(a, SW_SHOWNORMAL);
    pump();
    report("A", a);
    destroy_panels();

    printf("case simple:\n");
    a = make_panel(0, 30, 780, 430, WS_VISIBLE, WS_VISIBLE, FALSE);
    SendMessageW(bar_of(a), SB_SIMPLE, TRUE, 0);
    pump();
    report("simple on, A", a);
    SendMessageW(bar_of(a), SB_SIMPLE, FALSE, 0);
    pump();
    report("simple off, A", a);
    destroy_panels();

    printf("case size:\n");
    a = make_panel(0, 30, 780, 430, WS_VISIBLE, WS_VISIBLE, FALSE);
    RemovePropW(a, L"move");
    pump();
    SetWindowPos(a, NULL, 0, 30, 388, 300, SWP_NOZORDER | SWP_NOACTIVATE);
    SendMessageW(bar_of(a), WM_SIZE, 0, 0);
    pump();
    report("A", a);
    destroy_panels();
    DestroyWindow(g_main);
    return 0;
}
