/* What Windows answers for #897 (a menu bar too narrow for its items wraps
 * into rows), #898 (a list view in list, icon and small-icon view scrolls;
 * the thumb's position while it is dragged), #899 (a tree view's horizontal
 * scroll bar) and #895 (a click into a WS_EX_NOACTIVATE window whose
 * procedure is DefWindowProc).
 *
 *   cl /nologo /W3 wrap897.c user32.lib gdi32.lib comctl32.lib
 *   wrap897.exe > wrap897.txt
 *
 * No manifest: comctl32 version 5, the classic controls. The mouse and the
 * keys are SendInput's, from a second thread where the first one is inside
 * a loop of Windows' own (a menu, a scroll bar's thumb). */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

static DWORD main_thread;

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

/* ── input ────────────────────────────────────────────────────────────── */

static void mouse(int x, int y, DWORD flags) {
    int cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_MOUSE;
    in.mi.dx = (x * 65536 + cx - 1) / cx;
    in.mi.dy = (y * 65536 + cy - 1) / cy;
    in.mi.dwFlags = flags | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_MOVE;
    SendInput(1, &in, sizeof in);
}

static void key(WORD vk, int down) {
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.dwFlags = down ? 0 : KEYEVENTF_KEYUP;
    SendInput(1, &in, sizeof in);
}

/* A script the second thread plays while the first one is in a loop. */
enum { S_END, S_KEY, S_KEYDOWN, S_KEYUP, S_MOVE, S_DOWN, S_UP, S_NOTE };
struct step {
    int kind, a, b;
    const char *text;
};
static HWND script_window;
static volatile LONG script_done;

static BOOL CALLBACK popup_rect(HWND hwnd, LPARAM lp) {
    WCHAR cls[32] = {0};
    GetClassNameW(hwnd, cls, 32);
    if (!wcscmp(cls, L"#32768") && IsWindowVisible(hwnd)) {
        RECT r, wr;
        GetWindowRect(hwnd, &r);
        GetWindowRect(script_window, &wr);
        printf(" popup at %ld,%ld %ld x %ld;", r.left - wr.left, r.top - wr.top, r.right - r.left, r.bottom - r.top);
        (*(int *)lp)++;
    }
    return TRUE;
}

static DWORD WINAPI play(void *param) {
    for (const struct step *s = param; s->kind != S_END; s++) {
        switch (s->kind) {
        case S_KEY:
            printf("   [%s]\n", s->text);
            key((WORD)s->a, 1);
            Sleep(40);
            key((WORD)s->a, 0);
            break;
        case S_KEYDOWN: key((WORD)s->a, 1); break;
        case S_KEYUP: key((WORD)s->a, 0); break;
        case S_MOVE: {
            RECT wr;
            GetWindowRect(script_window, &wr);
            printf("   [the pointer goes to %d,%d%s%s]\n", s->a, s->b, s->text ? ": " : "", s->text ? s->text : "");
            mouse(wr.left + s->a, wr.top + s->b, 0);
            break;
        }
        case S_DOWN: {
            POINT p;
            GetCursorPos(&p);
            printf("   [the left button goes down]\n");
            mouse(p.x, p.y, MOUSEEVENTF_LEFTDOWN);
            break;
        }
        case S_UP: {
            POINT p;
            GetCursorPos(&p);
            printf("   [the left button goes up]\n");
            mouse(p.x, p.y, MOUSEEVENTF_LEFTUP);
            break;
        }
        case S_NOTE: {
            int popups = 0;
            printf("   (now:");
            EnumThreadWindows(main_thread, popup_rect, (LPARAM)&popups);
            if (!popups)
                printf(" no popup");
            printf(")\n");
            break;
        }
        }
        Sleep(150);
    }
    InterlockedExchange(&script_done, 1);
    return 0;
}

static void run_script(HWND window, const struct step *steps) {
    script_window = window;
    InterlockedExchange(&script_done, 0);
    HANDLE thread = CreateThread(0, 0, play, (void *)steps, 0, 0);
    DWORD end = GetTickCount() + 20000;
    while (!script_done && (int)(end - GetTickCount()) > 0)
        spin(20);
    if (!script_done)
        printf("   (the script did not end)\n");
    spin(200);
    CloseHandle(thread);
}

/* ── #897 ─────────────────────────────────────────────────────────────── */

static int menu_log;
static HMENU the_bar;

static LRESULT CALLBACK menu_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (menu_log) {
        switch (msg) {
        case WM_MENUSELECT:
            if ((HMENU)lp == the_bar)
                printf("   WM_MENUSELECT of the bar: item %d flags %04x\n", LOWORD(wp), HIWORD(wp));
            else if (!lp && HIWORD(wp) == 0xFFFF)
                printf("   WM_MENUSELECT: the menu closed\n");
            else
                printf("   WM_MENUSELECT of a popup: item %d flags %04x\n", LOWORD(wp), HIWORD(wp));
            break;
        case WM_INITMENUPOPUP: printf("   WM_INITMENUPOPUP index %d system %d\n", LOWORD(lp), HIWORD(lp)); break;
        case WM_ENTERMENULOOP: printf("   WM_ENTERMENULOOP\n"); break;
        case WM_EXITMENULOOP: printf("   WM_EXITMENULOOP\n"); break;
        case WM_COMMAND: printf("   WM_COMMAND %d\n", LOWORD(wp)); break;
        case WM_SYSCOMMAND: printf("   WM_SYSCOMMAND %04x %ld\n", (int)(wp & 0xFFF0), (long)lp); break;
        case WM_SIZE: printf("   WM_SIZE %d x %d\n", LOWORD(lp), HIWORD(lp)); break;
        case WM_NCCALCSIZE: printf("   WM_NCCALCSIZE %d\n", (int)wp); break;
        case WM_WINDOWPOSCHANGED: printf("   WM_WINDOWPOSCHANGED flags %04x\n", ((WINDOWPOS *)lp)->flags & 0xFFFF); break;
        case WM_NCPAINT: printf("   WM_NCPAINT\n"); break;
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void hit_runs(HWND hwnd, int horizontal, int at) {
    RECT wr;
    GetWindowRect(hwnd, &wr);
    int length = horizontal ? wr.right - wr.left : wr.bottom - wr.top;
    int start = 0;
    LRESULT last = -100;
    printf("  WM_NCHITTEST along %s %d:", horizontal ? "y =" : "x =", at);
    for (int i = 0; i <= length; i++) {
        LRESULT hit = -100;
        if (i < length) {
            int x = horizontal ? wr.left + i : wr.left + at, y = horizontal ? wr.top + at : wr.top + i;
            hit = SendMessageW(hwnd, WM_NCHITTEST, 0, MAKELPARAM(x, y));
        }
        if (hit != last) {
            if (last != -100)
                printf(" %d..%d=%d", start, i, (int)last);
            last = hit;
            start = i;
        }
    }
    printf("\n");
}

static void item_runs(HWND hwnd, HMENU menu, int at) {
    RECT wr;
    GetWindowRect(hwnd, &wr);
    int start = 0, last = -100;
    printf("  MenuItemFromPoint along y = %d:", at);
    for (int i = 0; i <= wr.right - wr.left; i++) {
        int hit = -100;
        if (i < wr.right - wr.left) {
            POINT p = {wr.left + i, wr.top + at};
            hit = MenuItemFromPoint(hwnd, menu, p);
        }
        if (hit != last) {
            if (last != -100)
                printf(" %d..%d=%d", start, i, last);
            last = hit;
            start = i;
        }
    }
    printf("\n");
}

static HMENU bar_menu(int items) {
    static const WCHAR *names[] = {L"&File", L"&Edit", L"&View", L"&Window", L"&Help", L"&Tools", L"&Options", L"&Language", L"&Settings"};
    HMENU bar = CreateMenu();
    for (int i = 0; i < items; i++) {
        HMENU popup = CreatePopupMenu();
        AppendMenuW(popup, MF_STRING, 100 + i * 10, L"Item one");
        AppendMenuW(popup, MF_STRING, 101 + i * 10, L"Item two");
        AppendMenuW(bar, MF_POPUP, (UINT_PTR)popup, names[i % 9]);
    }
    return bar;
}

static void bar_facts(const char *what, HWND w) {
    HMENU menu = GetMenu(w);
    RECT wr, cr;
    POINT origin = {0, 0};
    GetWindowRect(w, &wr);
    GetClientRect(w, &cr);
    ClientToScreen(w, &origin);
    printf("  %s: window %ld x %ld, client %ld x %ld at %ld,%ld", what, wr.right - wr.left, wr.bottom - wr.top, cr.right, cr.bottom, origin.x - wr.left, origin.y - wr.top);
    if (menu) {
        MENUBARINFO bar;
        memset(&bar, 0, sizeof bar);
        bar.cbSize = sizeof bar;
        if (GetMenuBarInfo(w, OBJID_MENU, 0, &bar))
            printf("; the bar %ld %ld %ld %ld", bar.rcBar.left - wr.left, bar.rcBar.top - wr.top, bar.rcBar.right - wr.left, bar.rcBar.bottom - wr.top);
        printf("; items");
        for (int i = 0; i < GetMenuItemCount(menu); i++) {
            RECT r = {0};
            if (GetMenuItemRect(w, menu, i, &r))
                printf(" %d: %ld %ld %ld %ld", i, r.left - wr.left, r.top - wr.top, r.right - wr.left, r.bottom - wr.top);
            else
                printf(" %d: none", i);
        }
    }
    printf("\n");
}

static void menu_bars(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    printf("a menu bar that wraps (#897): a WS_OVERLAPPEDWINDOW window 200 x 200 with a menu bar of 9 (File Edit View Window Help Tools Options Language Settings), each a popup of two\n");
    the_bar = bar_menu(9);
    HWND w = CreateWindowExW(0, L"WrapMenu", L"Wrap", WS_OVERLAPPEDWINDOW, 300, 200, 200, 200, 0, the_bar, inst, 0);
    ShowWindow(w, SW_SHOW);
    SetForegroundWindow(w);
    spin(300);
    bar_facts("as made", w);
    hit_runs(w, 1, 30);
    hit_runs(w, 1, 31);
    hit_runs(w, 1, 40);
    hit_runs(w, 1, 59);
    hit_runs(w, 1, 78);
    hit_runs(w, 1, 87);
    hit_runs(w, 1, 88);
    hit_runs(w, 1, 89);
    hit_runs(w, 0, 20);
    hit_runs(w, 0, 180);
    item_runs(w, the_bar, 40);
    item_runs(w, the_bar, 50);
    item_runs(w, the_bar, 59);
    item_runs(w, the_bar, 78);
    item_runs(w, the_bar, 88);
    printf(" its width changes (SetWindowPos, SWP_NOMOVE | SWP_NOZORDER):\n");
    static const int widths[] = {400, 250, 200, 172, 171, 150, 136, 100, 60, 200};
    for (int i = 0; i < (int)(sizeof widths / sizeof *widths); i++) {
        char what[40];
        menu_log = i == 0 || i == 1;
        if (menu_log)
            printf("  (made %d wide)\n", widths[i]);
        SetWindowPos(w, 0, 0, 0, widths[i], 200, SWP_NOMOVE | SWP_NOZORDER);
        spin(50);
        menu_log = 0;
        sprintf(what, "%d wide", widths[i]);
        bar_facts(what, w);
    }
    printf(" its height changes: a window too low for its rows\n");
    SetWindowPos(w, 0, 0, 0, 200, 60, SWP_NOMOVE | SWP_NOZORDER);
    spin(50);
    bar_facts("200 x 60", w);
    hit_runs(w, 0, 20);
    SetWindowPos(w, 0, 0, 0, 200, 200, SWP_NOMOVE | SWP_NOZORDER);
    spin(50);
    printf(" its items change:\n");
    menu_log = 1;
    printf("  (AppendMenu of a tenth item, \"&Wide tenth item\")\n");
    AppendMenuW(the_bar, MF_STRING, 900, L"&Wide tenth item");
    spin(50);
    menu_log = 0;
    bar_facts("after AppendMenu", w);
    menu_log = 1;
    printf("  (DrawMenuBar)\n");
    DrawMenuBar(w);
    spin(50);
    menu_log = 0;
    bar_facts("after DrawMenuBar", w);
    for (int i = 0; i < 7; i++)
        RemoveMenu(the_bar, 3, MF_BYPOSITION);
    bar_facts("7 items removed (three left)", w);
    menu_log = 1;
    printf("  (DrawMenuBar)\n");
    DrawMenuBar(w);
    spin(50);
    menu_log = 0;
    bar_facts("after DrawMenuBar", w);
    menu_log = 1;
    printf("  (SetMenu(0))\n");
    SetMenu(w, 0);
    spin(50);
    menu_log = 0;
    bar_facts("no menu", w);
    DestroyMenu(the_bar);
    the_bar = bar_menu(9);
    menu_log = 1;
    printf("  (SetMenu of a bar of 9 again)\n");
    SetMenu(w, the_bar);
    spin(50);
    menu_log = 0;
    bar_facts("the bar of 9 again", w);

    printf(" the keys, the bar of 9 in the window 200 wide (rows: 0 to 3, 4 to 6, 7 and 8):\n");
    static const struct step keys[] = {
        {S_KEY, VK_F10, 0, "F10"},      {S_NOTE},                        {S_KEY, VK_RIGHT, 0, "Right"}, {S_KEY, VK_RIGHT, 0, "Right"}, {S_KEY, VK_RIGHT, 0, "Right"}, {S_KEY, VK_RIGHT, 0, "Right"},
        {S_KEY, VK_RIGHT, 0, "Right"},  {S_KEY, VK_RIGHT, 0, "Right"},   {S_KEY, VK_RIGHT, 0, "Right"}, {S_KEY, VK_RIGHT, 0, "Right"}, {S_KEY, VK_RIGHT, 0, "Right"}, {S_KEY, VK_RIGHT, 0, "Right"},
        {S_KEY, VK_LEFT, 0, "Left"},    {S_KEY, VK_LEFT, 0, "Left"},     {S_KEY, VK_LEFT, 0, "Left"},   {S_KEY, VK_UP, 0, "Up"},       {S_NOTE},                      {S_KEY, VK_ESCAPE, 0, "Escape"},
        {S_NOTE},                       {S_KEY, VK_RIGHT, 0, "Right"},   {S_KEY, VK_DOWN, 0, "Down"},   {S_NOTE},                      {S_KEY, VK_RIGHT, 0, "Right"}, {S_NOTE},
        {S_KEY, VK_RIGHT, 0, "Right"},  {S_NOTE},                        {S_KEY, VK_RIGHT, 0, "Right"}, {S_NOTE},                      {S_KEY, VK_RIGHT, 0, "Right"}, {S_NOTE},
        {S_KEY, VK_LEFT, 0, "Left"},    {S_NOTE},                        {S_KEY, VK_DOWN, 0, "Down"},   {S_KEY, VK_UP, 0, "Up"},       {S_KEY, VK_UP, 0, "Up"},       {S_NOTE},
        {S_KEY, VK_ESCAPE, 0, "Escape"}, {S_NOTE},                       {S_KEY, VK_HOME, 0, "Home"},   {S_KEY, VK_END, 0, "End"},     {S_KEY, VK_ESCAPE, 0, "Escape"}, {S_NOTE},
        {S_KEYDOWN, VK_MENU},           {S_KEY, 'L', 0, "Alt+L"},        {S_KEYUP, VK_MENU},            {S_NOTE},                      {S_KEY, VK_ESCAPE, 0, "Escape"}, {S_KEY, VK_ESCAPE, 0, "Escape"},
        {S_KEYDOWN, VK_MENU},           {S_KEY, 'S', 0, "Alt+S"},        {S_KEYUP, VK_MENU},            {S_NOTE},                      {S_KEY, VK_RETURN, 0, "Enter"}, {S_NOTE},
        {S_END}};
    menu_log = 1;
    run_script(w, keys);
    menu_log = 0;

    printf(" the mouse, the same bar:\n");
    static const struct step clicks[] = {
        {S_MOVE, 110, 59, "Options, in the second row"}, {S_DOWN}, {S_UP}, {S_NOTE}, {S_MOVE, 100, 78, "Settings, in the third row"}, {S_NOTE}, {S_MOVE, 20, 40, "File"}, {S_NOTE},
        {S_MOVE, 180, 78, "right of the third row's items"}, {S_NOTE}, {S_DOWN}, {S_UP}, {S_NOTE}, {S_KEY, VK_ESCAPE, 0, "Escape"}, {S_KEY, VK_ESCAPE, 0, "Escape"},
        {S_MOVE, 100, 78, "Settings"}, {S_DOWN}, {S_NOTE}, {S_MOVE, 100, 100, "its popup's first item"}, {S_UP}, {S_NOTE}, {S_END}};
    menu_log = 1;
    run_script(w, clicks);
    menu_log = 0;
    DestroyWindow(w);
    spin(100);

    printf(" breaks and a right-justified item, in a window 400 wide and then 200 wide:\n");
    for (int kind = 0; kind < 4; kind++) {
        static const char *what[] = {"the fourth of 6 with MF_MENUBREAK", "the fourth of 6 with MF_MENUBARBREAK", "the last of 6 with MF_HELP (right-justified)", "the fourth of 6 with MF_HELP"};
        static const WCHAR *names[] = {L"&File", L"&Edit", L"&View", L"&Window", L"&Help", L"&Tools"};
        HMENU bar = CreateMenu();
        for (int i = 0; i < 6; i++) {
            UINT flags = MF_POPUP;
            if (kind == 0 && i == 3)
                flags |= MF_MENUBREAK;
            if (kind == 1 && i == 3)
                flags |= MF_MENUBARBREAK;
            if ((kind == 2 && i == 5) || (kind == 3 && i == 3))
                flags |= MF_HELP;
            HMENU popup = CreatePopupMenu();
            AppendMenuW(popup, MF_STRING, 100 + i, L"Item");
            AppendMenuW(bar, flags, (UINT_PTR)popup, names[i]);
        }
        HWND b = CreateWindowExW(0, L"WrapMenu", L"Breaks", WS_OVERLAPPEDWINDOW, 300, 200, 400, 200, 0, bar, inst, 0);
        ShowWindow(b, SW_SHOWNOACTIVATE);
        spin(100);
        printf("  %s\n", what[kind]);
        bar_facts(" 400 wide", b);
        SetWindowPos(b, 0, 0, 0, 200, 200, SWP_NOMOVE | SWP_NOZORDER);
        spin(50);
        bar_facts(" 200 wide", b);
        SetWindowPos(b, 0, 0, 0, 130, 200, SWP_NOMOVE | SWP_NOZORDER);
        spin(50);
        bar_facts(" 130 wide", b);
        DestroyWindow(b);
        spin(50);
    }
    printf(" other frames, each 150 wide with the bar of 9:\n");
    static const struct {
        const char *what;
        DWORD style, ex_style;
    } frames[] = {{"WS_CAPTION | WS_SYSMENU", WS_CAPTION | WS_SYSMENU, 0}, {"WS_POPUP | WS_BORDER", WS_POPUP | WS_BORDER, 0}, {"WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE", WS_OVERLAPPEDWINDOW, WS_EX_CLIENTEDGE},
                  {"WS_OVERLAPPEDWINDOW | WS_VSCROLL | WS_HSCROLL", WS_OVERLAPPEDWINDOW | WS_VSCROLL | WS_HSCROLL, 0}};
    for (int i = 0; i < 4; i++) {
        HWND b = CreateWindowExW(frames[i].ex_style, L"WrapMenu", L"Frames", frames[i].style, 300, 200, 150, 200, 0, bar_menu(9), inst, 0);
        ShowWindow(b, SW_SHOWNOACTIVATE);
        spin(100);
        bar_facts(frames[i].what, b);
        DestroyWindow(b);
        spin(50);
    }
}

/* ── #898, #899 ───────────────────────────────────────────────────────── */

static void place(const char *what, HWND hwnd) {
    RECT wr, cr;
    POINT origin = {0, 0};
    GetWindowRect(hwnd, &wr);
    GetClientRect(hwnd, &cr);
    ClientToScreen(hwnd, &origin);
    printf("  %s: style %08lx, client %ld x %ld at %ld,%ld", what, (DWORD)GetWindowLongW(hwnd, GWL_STYLE), cr.right, cr.bottom, origin.x - wr.left, origin.y - wr.top);
    for (int bar = 0; bar < 2; bar++) {
        SCROLLINFO si;
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_ALL;
        BOOL ok = GetScrollInfo(hwnd, bar ? SB_VERT : SB_HORZ, &si);
        printf("; %s %d: %d..%d page %u pos %d", bar ? "SB_VERT" : "SB_HORZ", ok, si.nMin, si.nMax, si.nPage, si.nPos);
    }
    printf("\n");
}

static int sb_log;
static WNDPROC sb_old;
static int sb_tree;
static LRESULT CALLBACK sb_sub(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (sb_log && (msg == WM_VSCROLL || msg == WM_HSCROLL)) {
        int bar = msg == WM_VSCROLL ? SB_VERT : SB_HORZ;
        SCROLLINFO si;
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_ALL;
        GetScrollInfo(hwnd, bar, &si);
        printf("   %s code %d, the message's position %d; the bar's pos %d, track pos %d", msg == WM_VSCROLL ? "WM_VSCROLL" : "WM_HSCROLL", LOWORD(wp), HIWORD(wp), si.nPos, si.nTrackPos);
        LRESULT result = CallWindowProcW(sb_old, hwnd, msg, wp, lp);
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_ALL;
        GetScrollInfo(hwnd, bar, &si);
        printf("; after it pos %d, track pos %d", si.nPos, si.nTrackPos);
        if (!sb_tree) {
            POINT origin = {0, 0};
            SendMessageW(hwnd, LVM_GETORIGIN, 0, (LPARAM)&origin);
            printf(", top index %d, origin %ld,%ld", (int)SendMessageW(hwnd, LVM_GETTOPINDEX, 0, 0), origin.x, origin.y);
        }
        printf("\n");
        return result;
    }
    return CallWindowProcW(sb_old, hwnd, msg, wp, lp);
}

static void lv_items(HWND lv, int from, int to, const WCHAR *format) {
    for (int i = from; i < to; i++) {
        WCHAR text[64];
        wsprintfW(text, format, i);
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.mask = LVIF_TEXT;
        item.iItem = i;
        item.pszText = text;
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&item);
    }
    spin(30);
}

static void lv_rect(HWND lv, int index, int part, const char *name) {
    RECT r = {0};
    r.left = part;
    if (SendMessageW(lv, LVM_GETITEMRECT, index, (LPARAM)&r))
        printf(" %s %ld %ld %ld %ld", name, r.left, r.top, r.right, r.bottom);
    else
        printf(" %s none", name);
}

static void lv_facts(const char *what, HWND lv) {
    POINT origin = {0, 0};
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    DWORD spacing = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, 0, 0), small_spacing = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, 1, 0);
    RECT view = {0};
    BOOL has_origin = (BOOL)SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&origin), has_view = (BOOL)SendMessageW(lv, LVM_GETVIEWRECT, 0, (LPARAM)&view);
    printf("  %s: count %d, per page %d, top index %d, spacing %d x %d (small %d x %d), origin %d: %ld,%ld, view rect %d: %ld %ld %ld %ld;", what, count, (int)SendMessageW(lv, LVM_GETCOUNTPERPAGE, 0, 0),
           (int)SendMessageW(lv, LVM_GETTOPINDEX, 0, 0), LOWORD(spacing), HIWORD(spacing), LOWORD(small_spacing), HIWORD(small_spacing), has_origin, origin.x, origin.y, has_view, view.left, view.top, view.right, view.bottom);
    printf(" item 0:");
    lv_rect(lv, 0, LVIR_BOUNDS, "bounds");
    lv_rect(lv, 0, LVIR_ICON, "icon");
    lv_rect(lv, 0, LVIR_LABEL, "label");
    if (count > 1) {
        printf("; item 1:");
        lv_rect(lv, 1, LVIR_BOUNDS, "bounds");
    }
    if (count > 4) {
        printf("; item 4:");
        lv_rect(lv, 4, LVIR_BOUNDS, "bounds");
    }
    if (count > 5) {
        printf("; item %d:", count - 1);
        lv_rect(lv, count - 1, LVIR_BOUNDS, "bounds");
    }
    printf("\n");
}

static HWND list_view(HWND top, DWORD style, int w, int h) { return CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, w, h, top, 0, GetModuleHandleW(0), 0); }

static void both(const char *what, HWND lv) {
    place(what, lv);
    lv_facts(what, lv);
}

static void wheel(HWND lv, int delta) {
    POINT p = {20, 20};
    ClientToScreen(lv, &p);
    SendMessageW(lv, WM_MOUSEWHEEL, MAKEWPARAM(0, delta), MAKELPARAM(p.x, p.y));
}

/* Drag the thumb of `hwnd`'s own scroll bar by (dx, dy) in two moves. */
static void drag_thumb(HWND top, HWND hwnd, int vertical, int by) {
    SCROLLBARINFO info;
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    if (!GetScrollBarInfo(hwnd, vertical ? OBJID_VSCROLL : OBJID_HSCROLL, &info)) {
        printf("   (no bar)\n");
        return;
    }
    RECT wr;
    GetWindowRect(top, &wr);
    int mid = (info.xyThumbTop + info.xyThumbBottom) / 2;
    int x = vertical ? (info.rcScrollBar.left + info.rcScrollBar.right) / 2 : info.rcScrollBar.left + mid, y = vertical ? info.rcScrollBar.top + mid : (info.rcScrollBar.top + info.rcScrollBar.bottom) / 2;
    x -= wr.left;
    y -= wr.top;
    struct step steps[8] = {{S_MOVE, x, y, "the thumb"}, {S_DOWN}, {S_MOVE, vertical ? x : x + by / 2, vertical ? y + by / 2 : y, 0}, {S_MOVE, vertical ? x : x + by, vertical ? y + by : y, 0}, {S_UP}, {S_END}};
    sb_log = 1;
    run_script(top, steps);
    sb_log = 0;
}

static void list_views(HWND top) {
    printf("a list view's other views (#898), each made 150 x 100 with WS_EX_CLIENTEDGE, no image lists, items \"item N\":\n");
    printf(" LVS_LIST, item by item:\n");
    HWND lv = list_view(top, LVS_LIST, 150, 100);
    sb_old = (WNDPROC)SetWindowLongPtrW(lv, GWLP_WNDPROC, (LONG_PTR)sb_sub);
    sb_tree = 0;
    both("empty", lv);
    for (int i = 0; i < 14; i++) {
        char what[32];
        lv_items(lv, i, i + 1, L"item %d");
        sprintf(what, "%d items", i + 1);
        if (i < 2 || i == 4 || i == 5 || i == 6)
            both(what, lv);
        else
            place(what, lv);
    }
    lv_items(lv, 14, 30, L"item %d");
    both("30 items", lv);
    sb_log = 1;
    SendMessageW(lv, WM_HSCROLL, SB_LINERIGHT, 0);
    SendMessageW(lv, WM_HSCROLL, SB_PAGERIGHT, 0);
    SendMessageW(lv, WM_HSCROLL, MAKEWPARAM(SB_THUMBTRACK, 5), 0);
    SendMessageW(lv, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 5), 0);
    SendMessageW(lv, WM_HSCROLL, SB_RIGHT, 0);
    sb_log = 0;
    both("after SB_RIGHT", lv);
    sb_log = 1;
    SendMessageW(lv, WM_HSCROLL, SB_LINERIGHT, 0);
    SendMessageW(lv, WM_HSCROLL, SB_PAGELEFT, 0);
    SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
    SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
    sb_log = 0;
    SendMessageW(lv, LVM_ENSUREVISIBLE, 29, FALSE);
    both("after LVM_ENSUREVISIBLE 29", lv);
    SendMessageW(lv, LVM_ENSUREVISIBLE, 13, FALSE);
    both("after LVM_ENSUREVISIBLE 13", lv);
    SendMessageW(lv, LVM_ENSUREVISIBLE, 0, FALSE);
    place("after LVM_ENSUREVISIBLE 0", lv);
    printf("  LVM_SCROLL 100,0 gives %d\n", (int)SendMessageW(lv, LVM_SCROLL, 100, 0));
    both("after LVM_SCROLL 100,0", lv);
    printf("  LVM_SCROLL 1,0 gives %d\n", (int)SendMessageW(lv, LVM_SCROLL, 1, 0));
    place("after LVM_SCROLL 1,0", lv);
    SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
    wheel(lv, -120);
    both("after a wheel notch down", lv);
    wheel(lv, 120);
    place("after a wheel notch up", lv);
    SCROLLINFO si;
    memset(&si, 0, sizeof si);
    si.cbSize = sizeof si;
    si.fMask = SIF_POS;
    si.nPos = 3;
    SetScrollInfo(lv, SB_HORZ, &si, TRUE);
    both("after SetScrollInfo(SB_HORZ, pos 3) by the program", lv);
    SendMessageW(lv, WM_HSCROLL, SB_LINERIGHT, 0);
    both("then SB_LINERIGHT", lv);
    SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
    place("then SB_LEFT", lv);
    printf("  (its thumb is dragged 40 to the right)\n");
    drag_thumb(top, lv, 0, 40);
    both("after the drag", lv);
    SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
    SetWindowPos(lv, 0, 0, 0, 300, 100, SWP_NOMOVE | SWP_NOZORDER);
    spin(30);
    both("300 x 100", lv);
    SetWindowPos(lv, 0, 0, 0, 150, 200, SWP_NOMOVE | SWP_NOZORDER);
    spin(30);
    both("150 x 200", lv);
    SetWindowPos(lv, 0, 0, 0, 150, 100, SWP_NOMOVE | SWP_NOZORDER);
    SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
    lv_items(lv, 0, 1, L"an item with a label a good deal wider than the others");
    lv_items(lv, 1, 12, L"item %d");
    both("12 items, the first's label wide", lv);
    DestroyWindow(lv);
    lv = list_view(top, LVS_LIST | LVS_NOSCROLL, 150, 100);
    lv_items(lv, 0, 30, L"item %d");
    both("LVS_NOSCROLL, 30 items", lv);
    DestroyWindow(lv);

    printf(" LVS_ICON, item by item:\n");
    lv = list_view(top, LVS_ICON, 150, 100);
    sb_old = (WNDPROC)SetWindowLongPtrW(lv, GWLP_WNDPROC, (LONG_PTR)sb_sub);
    both("empty", lv);
    for (int i = 0; i < 12; i++) {
        char what[32];
        lv_items(lv, i, i + 1, L"item %d");
        sprintf(what, "%d items", i + 1);
        if (i == 0 || i == 3 || i == 6 || i == 7)
            both(what, lv);
        else
            place(what, lv);
    }
    lv_items(lv, 12, 30, L"item %d");
    both("30 items", lv);
    sb_log = 1;
    SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
    SendMessageW(lv, WM_VSCROLL, SB_PAGEDOWN, 0);
    SendMessageW(lv, WM_VSCROLL, MAKEWPARAM(SB_THUMBTRACK, 200), 0);
    SendMessageW(lv, WM_VSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 200), 0);
    SendMessageW(lv, WM_VSCROLL, SB_BOTTOM, 0);
    sb_log = 0;
    both("after SB_BOTTOM", lv);
    sb_log = 1;
    SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
    SendMessageW(lv, WM_VSCROLL, SB_LINEUP, 0);
    SendMessageW(lv, WM_VSCROLL, SB_PAGEUP, 0);
    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    SendMessageW(lv, WM_HSCROLL, SB_LINERIGHT, 0);
    sb_log = 0;
    SendMessageW(lv, LVM_ENSUREVISIBLE, 29, FALSE);
    both("after LVM_ENSUREVISIBLE 29", lv);
    SendMessageW(lv, LVM_ENSUREVISIBLE, 13, FALSE);
    both("after LVM_ENSUREVISIBLE 13", lv);
    SendMessageW(lv, LVM_ENSUREVISIBLE, 0, FALSE);
    place("after LVM_ENSUREVISIBLE 0", lv);
    printf("  LVM_SCROLL 0,40 gives %d\n", (int)SendMessageW(lv, LVM_SCROLL, 0, 40));
    both("after LVM_SCROLL 0,40", lv);
    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    wheel(lv, -120);
    both("after a wheel notch down", lv);
    wheel(lv, 120);
    place("after a wheel notch up", lv);
    si.nPos = 50;
    SetScrollInfo(lv, SB_VERT, &si, TRUE);
    both("after SetScrollInfo(SB_VERT, pos 50) by the program", lv);
    SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
    both("then SB_LINEDOWN", lv);
    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    place("then SB_TOP", lv);
    printf("  (its thumb is dragged 30 down)\n");
    drag_thumb(top, lv, 1, 30);
    both("after the drag", lv);
    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    SetWindowPos(lv, 0, 0, 0, 300, 100, SWP_NOMOVE | SWP_NOZORDER);
    spin(30);
    both("300 x 100", lv);
    SetWindowPos(lv, 0, 0, 0, 150, 100, SWP_NOMOVE | SWP_NOZORDER);
    spin(30);
    both("150 x 100 again", lv);
    SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
    spin(30);
    place("no items", lv);
    DestroyWindow(lv);
    lv = list_view(top, LVS_ICON | LVS_NOSCROLL, 150, 100);
    lv_items(lv, 0, 30, L"item %d");
    both("LVS_NOSCROLL, 30 items", lv);
    DestroyWindow(lv);
    lv = list_view(top, LVS_ICON | LVS_ALIGNLEFT, 150, 100);
    lv_items(lv, 0, 30, L"item %d");
    both("LVS_ALIGNLEFT, 30 items", lv);
    DestroyWindow(lv);

    printf(" LVS_SMALLICON, item by item:\n");
    lv = list_view(top, LVS_SMALLICON, 150, 100);
    sb_old = (WNDPROC)SetWindowLongPtrW(lv, GWLP_WNDPROC, (LONG_PTR)sb_sub);
    for (int i = 0; i < 14; i++) {
        char what[32];
        lv_items(lv, i, i + 1, L"item %d");
        sprintf(what, "%d items", i + 1);
        if (i == 0 || i == 1 || i == 5 || i == 6 || i == 12)
            both(what, lv);
        else
            place(what, lv);
    }
    lv_items(lv, 14, 30, L"item %d");
    both("30 items", lv);
    sb_log = 1;
    SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
    SendMessageW(lv, WM_VSCROLL, SB_PAGEDOWN, 0);
    SendMessageW(lv, WM_VSCROLL, MAKEWPARAM(SB_THUMBTRACK, 200), 0);
    SendMessageW(lv, WM_VSCROLL, SB_BOTTOM, 0);
    sb_log = 0;
    both("after SB_BOTTOM", lv);
    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    wheel(lv, -120);
    both("after a wheel notch down", lv);
    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    SetWindowPos(lv, 0, 0, 0, 300, 100, SWP_NOMOVE | SWP_NOZORDER);
    spin(30);
    both("300 x 100", lv);
    DestroyWindow(lv);

    printf(" a report view, 30 rows, one column 300 wide: its thumbs dragged\n");
    lv = list_view(top, LVS_REPORT, 150, 100);
    sb_old = (WNDPROC)SetWindowLongPtrW(lv, GWLP_WNDPROC, (LONG_PTR)sb_sub);
    LVCOLUMNW col;
    memset(&col, 0, sizeof col);
    col.mask = LVCF_TEXT | LVCF_WIDTH;
    col.cx = 300;
    col.pszText = (WCHAR *)L"name";
    SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
    lv_items(lv, 0, 30, L"row %d");
    place("30 rows", lv);
    printf("  (the vertical thumb is dragged 30 down)\n");
    drag_thumb(top, lv, 1, 30);
    place("after the drag", lv);
    printf("  (the horizontal thumb is dragged 30 to the right)\n");
    drag_thumb(top, lv, 0, 30);
    place("after the drag", lv);
    sb_log = 1;
    SendMessageW(lv, WM_VSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 3), 0);
    SendMessageW(lv, WM_HSCROLL, MAKEWPARAM(SB_THUMBTRACK, 3), 0);
    sb_log = 0;
    wheel(lv, -120);
    place("after a wheel notch down", lv);
    DestroyWindow(lv);
}

static void tv_items(HWND tv, HTREEITEM parent, int count, const WCHAR *text) {
    for (int i = 0; i < count; i++) {
        TVINSERTSTRUCTW ins;
        memset(&ins, 0, sizeof ins);
        ins.hParent = parent;
        ins.hInsertAfter = TVI_LAST;
        ins.item.mask = TVIF_TEXT;
        ins.item.pszText = (WCHAR *)text;
        SendMessageW(tv, TVM_INSERTITEMW, 0, (LPARAM)&ins);
    }
    spin(30);
}

static HTREEITEM tv_nth(HWND tv, int n) {
    HTREEITEM item = (HTREEITEM)SendMessageW(tv, TVM_GETNEXTITEM, TVGN_ROOT, 0);
    while (item && n-- > 0)
        item = (HTREEITEM)SendMessageW(tv, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE, (LPARAM)item);
    return item;
}

static void tv_facts(const char *what, HWND tv, int nth) {
    HTREEITEM first = (HTREEITEM)SendMessageW(tv, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE, 0), root = (HTREEITEM)SendMessageW(tv, TVM_GETNEXTITEM, TVGN_ROOT, 0), item = tv_nth(tv, nth);
    RECT r = {0}, rt = {0}, nr = {0};
    int index = 0;
    for (HTREEITEM i = root; i && i != first; i = (HTREEITEM)SendMessageW(tv, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE, (LPARAM)i))
        index++;
    BOOL has = FALSE, has_n = FALSE;
    if (root) {
        *(HTREEITEM *)&r = root;
        has = (BOOL)SendMessageW(tv, TVM_GETITEMRECT, FALSE, (LPARAM)&r);
        *(HTREEITEM *)&rt = root;
        SendMessageW(tv, TVM_GETITEMRECT, TRUE, (LPARAM)&rt);
    }
    if (item) {
        *(HTREEITEM *)&nr = item;
        has_n = (BOOL)SendMessageW(tv, TVM_GETITEMRECT, TRUE, (LPARAM)&nr);
    }
    printf("  %s: count %d, visible count %d, first visible is row %d, the root (%d) at %ld %ld %ld %ld (its text %ld..%ld), row %d's text (%d) at %ld %ld %ld %ld\n", what, (int)SendMessageW(tv, TVM_GETCOUNT, 0, 0),
           (int)SendMessageW(tv, TVM_GETVISIBLECOUNT, 0, 0), index, has, r.left, r.top, r.right, r.bottom, rt.left, rt.right, nth, has_n, nr.left, nr.top, nr.right, nr.bottom);
}

static void tv_both(const char *what, HWND tv, int nth) {
    place(what, tv);
    tv_facts(what, tv, nth);
}

static void tree_views(HWND top) {
    HINSTANCE inst = GetModuleHandleW(0);
    static const WCHAR *wide = L"an item whose text is much wider than the tree view is";
    printf("a tree view's horizontal scroll bar (#899), each made 150 x 100 with WS_EX_CLIENTEDGE:\n");
    printf(" 30 items \"node\", the 21st (row 20) wide, no TVS_ styles:\n");
    HWND tv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE, 10, 10, 150, 100, top, 0, inst, 0);
    sb_old = (WNDPROC)SetWindowLongPtrW(tv, GWLP_WNDPROC, (LONG_PTR)sb_sub);
    sb_tree = 1;
    tv_items(tv, TVI_ROOT, 20, L"node");
    tv_items(tv, TVI_ROOT, 1, wide);
    tv_items(tv, TVI_ROOT, 9, L"node");
    tv_both("as made", tv, 20);
    static const int tops[] = {14, 15, 16, 17, 19, 20, 21, 25};
    for (int i = 0; i < 8; i++) {
        char what[48];
        SendMessageW(tv, WM_VSCROLL, MAKEWPARAM(SB_THUMBPOSITION, tops[i]), 0);
        sprintf(what, "scrolled to row %d", tops[i]);
        tv_both(what, tv, 20);
    }
    SendMessageW(tv, WM_VSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 18), 0);
    tv_both("scrolled to row 18", tv, 20);
    sb_log = 1;
    SendMessageW(tv, WM_HSCROLL, SB_LINERIGHT, 0);
    SendMessageW(tv, WM_HSCROLL, SB_PAGERIGHT, 0);
    SendMessageW(tv, WM_HSCROLL, MAKEWPARAM(SB_THUMBTRACK, 50), 0);
    SendMessageW(tv, WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 60), 0);
    sb_log = 0;
    tv_both("after SB_THUMBPOSITION 60", tv, 20);
    sb_log = 1;
    SendMessageW(tv, WM_HSCROLL, SB_RIGHT, 0);
    sb_log = 0;
    tv_both("after SB_RIGHT", tv, 20);
    sb_log = 1;
    SendMessageW(tv, WM_HSCROLL, SB_LINERIGHT, 0);
    SendMessageW(tv, WM_HSCROLL, SB_LINELEFT, 0);
    SendMessageW(tv, WM_HSCROLL, SB_PAGELEFT, 0);
    sb_log = 0;
    tv_both("after SB_PAGELEFT", tv, 20);
    SendMessageW(tv, WM_VSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 0), 0);
    tv_both("scrolled up to row 0 (the wide item out of sight), the horizontal position kept?", tv, 20);
    SendMessageW(tv, TVM_ENSUREVISIBLE, 0, (LPARAM)tv_nth(tv, 20));
    tv_both("after TVM_ENSUREVISIBLE of the wide item", tv, 20);
    SendMessageW(tv, WM_HSCROLL, SB_RIGHT, 0);
    SendMessageW(tv, TVM_ENSUREVISIBLE, 0, (LPARAM)tv_nth(tv, 20));
    tv_both("scrolled right, then TVM_ENSUREVISIBLE of the wide item", tv, 20);
    SendMessageW(tv, TVM_SELECTITEM, TVGN_CARET, (LPARAM)tv_nth(tv, 19));
    tv_both("the item above it selected", tv, 20);
    SendMessageW(tv, WM_HSCROLL, SB_LEFT, 0);
    SCROLLINFO si;
    memset(&si, 0, sizeof si);
    si.cbSize = sizeof si;
    si.fMask = SIF_POS;
    si.nPos = 40;
    SetScrollInfo(tv, SB_HORZ, &si, TRUE);
    tv_both("after SetScrollInfo(SB_HORZ, pos 40) by the program", tv, 20);
    SendMessageW(tv, WM_HSCROLL, SB_LINERIGHT, 0);
    tv_both("then SB_LINERIGHT", tv, 20);
    SendMessageW(tv, WM_HSCROLL, SB_LEFT, 0);
    printf("  (the horizontal thumb is dragged 30 to the right)\n");
    drag_thumb(top, tv, 0, 30);
    tv_both("after the drag", tv, 20);
    printf("  (the vertical thumb is dragged 20 up)\n");
    drag_thumb(top, tv, 1, -20);
    tv_both("after the drag", tv, 20);
    SetWindowPos(tv, 0, 0, 0, 400, 100, SWP_NOMOVE | SWP_NOZORDER);
    spin(30);
    tv_both("400 x 100", tv, 20);
    SetWindowPos(tv, 0, 0, 0, 150, 100, SWP_NOMOVE | SWP_NOZORDER);
    spin(30);
    tv_both("150 x 100 again", tv, 20);
    DestroyWindow(tv);

    static const struct {
        const char *what;
        DWORD style;
    } kinds[] = {{"TVS_NOHSCROLL", 0x8000}, {"TVS_NOSCROLL", 0x2000}, {"TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT", 7}, {"TVS_FULLROWSELECT", 0x1000}, {"TVS_NOHSCROLL, made with WS_HSCROLL", 0x8000 | WS_HSCROLL}};
    for (int k = 0; k < 5; k++) {
        printf(" %s, 3 wide items and 3 \"node\":\n", kinds[k].what);
        tv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | kinds[k].style, 10, 10, 150, 100, top, 0, inst, 0);
        tv_items(tv, TVI_ROOT, 3, wide);
        tv_items(tv, TVI_ROOT, 3, L"node");
        tv_both("as made", tv, 3);
        SendMessageW(tv, WM_HSCROLL, SB_LINERIGHT, 0);
        tv_both("after SB_LINERIGHT", tv, 3);
        tv_items(tv, TVI_ROOT, 24, L"node");
        tv_both("30 items", tv, 3);
        DestroyWindow(tv);
    }
    printf(" 3 \"node\" items in a tree view 150 x 100, its width changing to where the widest no longer fits:\n");
    tv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | 7, 10, 10, 150, 100, top, 0, inst, 0);
    tv_items(tv, TVI_ROOT, 3, L"node");
    tv_facts("150 wide", tv, 1);
    static const int widths[] = {75, 74, 73, 72, 71, 70, 69, 68, 60};
    for (int i = 0; i < 9; i++) {
        char what[32];
        SetWindowPos(tv, 0, 0, 0, widths[i], 100, SWP_NOMOVE | SWP_NOZORDER);
        spin(20);
        sprintf(what, "%d wide", widths[i]);
        place(what, tv);
    }
    DestroyWindow(tv);
}

/* ── #895 ─────────────────────────────────────────────────────────────── */

static int act_log;

static LRESULT CALLBACK act_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (act_log && msg != WM_GETTEXT && msg != WM_GETTEXTLENGTH) {
        WCHAR n[32] = {0};
        act_log = 0;
        GetWindowTextW(hwnd, n, 32);
        act_log = 1;
        switch (msg) {
        case WM_WINDOWPOSCHANGING: printf("  %ls: WM_WINDOWPOSCHANGING flags %04x\n", n, ((WINDOWPOS *)lp)->flags & 0xFFFF); break;
        case WM_WINDOWPOSCHANGED: printf("  %ls: WM_WINDOWPOSCHANGED flags %04x\n", n, ((WINDOWPOS *)lp)->flags & 0xFFFF); break;
        case WM_ACTIVATEAPP: printf("  %ls: WM_ACTIVATEAPP %d\n", n, (int)wp); break;
        case WM_NCACTIVATE: printf("  %ls: WM_NCACTIVATE %d\n", n, (int)wp); break;
        case WM_ACTIVATE: {
            WCHAR other[32] = {0};
            act_log = 0;
            if (lp)
                GetWindowTextW((HWND)lp, other, 32);
            act_log = 1;
            printf("  %ls: WM_ACTIVATE %d (minimized %d) other \"%ls\"\n", n, LOWORD(wp), HIWORD(wp), other);
            break;
        }
        case WM_SETFOCUS: printf("  %ls: WM_SETFOCUS\n", n); break;
        case WM_KILLFOCUS: printf("  %ls: WM_KILLFOCUS\n", n); break;
        case WM_MOUSEACTIVATE: {
            LRESULT result = DefWindowProcW(hwnd, msg, wp, lp);
            printf("  %ls: WM_MOUSEACTIVATE hit %d message %04x, DefWindowProc answers %d\n", n, LOWORD(lp), HIWORD(lp), (int)result);
            return result;
        }
        case WM_CHILDACTIVATE: printf("  %ls: WM_CHILDACTIVATE\n", n); break;
        case WM_LBUTTONDOWN: printf("  %ls: WM_LBUTTONDOWN\n", n); break;
        case WM_LBUTTONUP: printf("  %ls: WM_LBUTTONUP\n", n); break;
        case WM_RBUTTONDOWN: printf("  %ls: WM_RBUTTONDOWN\n", n); break;
        case WM_RBUTTONUP: printf("  %ls: WM_RBUTTONUP\n", n); break;
        case WM_NCLBUTTONDOWN: printf("  %ls: WM_NCLBUTTONDOWN hit %d\n", n, (int)wp); break;
        case WM_PARENTNOTIFY: printf("  %ls: WM_PARENTNOTIFY %04x\n", n, LOWORD(wp)); break;
        case WM_KEYDOWN: printf("  %ls: WM_KEYDOWN %02x\n", n, (int)wp); break;
        case WM_KEYUP: printf("  %ls: WM_KEYUP %02x\n", n, (int)wp); break;
        case WM_CHAR: printf("  %ls: WM_CHAR %02x\n", n, (int)wp); break;
        case WM_CAPTURECHANGED: printf("  %ls: WM_CAPTURECHANGED\n", n); break;
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void who(void) {
    WCHAR a[32] = {0}, f[32] = {0}, g[32] = {0};
    int was = act_log;
    act_log = 0;
    if (GetActiveWindow())
        GetWindowTextW(GetActiveWindow(), a, 32);
    if (GetFocus())
        GetWindowTextW(GetFocus(), f, 32);
    if (GetForegroundWindow())
        GetWindowTextW(GetForegroundWindow(), g, 32);
    act_log = was;
    printf("  (active \"%ls\", focus \"%ls\", foreground \"%ls\")\n", a, f, g);
}

static void click(int x, int y, int right) {
    mouse(x, y, 0);
    spin(100);
    mouse(x, y, right ? MOUSEEVENTF_RIGHTDOWN : MOUSEEVENTF_LEFTDOWN);
    spin(100);
    mouse(x, y, right ? MOUSEEVENTF_RIGHTUP : MOUSEEVENTF_LEFTUP);
    spin(200);
}

static void type_x(void) {
    key('X', 1);
    spin(50);
    key('X', 0);
    spin(150);
}

static void no_activate(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    printf("a click into a window that does not activate (#895): the owner \"A\" WS_OVERLAPPEDWINDOW 250 x 150 at 100,100, active, with the focus; each popup \"P\" 120 x 80 at 400,120, its procedure DefWindowProc, shown with SW_SHOWNA\n");
    static const struct {
        const char *what;
        DWORD style, ex_style;
        int owned, child, show;
    } kinds[] = {
        {"WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, owned by A", WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, 1, 0, SW_SHOWNA},
        {"WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE, owned by A", WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE, 1, 0, SW_SHOWNA},
        {"WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, not owned", WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, 0, 0, SW_SHOWNA},
        {"WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, not owned", WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, 0, 0, SW_SHOWNA},
        {"WS_POPUP | WS_BORDER, WS_EX_TOOLWINDOW (no WS_EX_NOACTIVATE), owned by A", WS_POPUP | WS_BORDER, WS_EX_TOOLWINDOW, 1, 0, SW_SHOWNA},
        {"WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, owned by A, the click on a child of it", WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, 1, 1, SW_SHOWNA},
        {"WS_OVERLAPPEDWINDOW, WS_EX_NOACTIVATE, not owned", WS_OVERLAPPEDWINDOW, WS_EX_NOACTIVATE, 0, 0, SW_SHOWNA},
        {"WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, owned by A, shown with SW_SHOW", WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, 1, 0, SW_SHOW},
    };
    for (int k = 0; k < (int)(sizeof kinds / sizeof *kinds); k++) {
        HWND a = CreateWindowExW(0, L"WrapAct", L"A", WS_OVERLAPPEDWINDOW, 100, 100, 250, 150, 0, 0, inst, 0);
        ShowWindow(a, SW_SHOW);
        SetForegroundWindow(a);
        SetFocus(a);
        spin(200);
        HWND p = CreateWindowExW(kinds[k].ex_style, L"WrapAct", L"P", kinds[k].style, 400, 120, 120, 80, kinds[k].owned ? a : 0, 0, inst, 0);
        if (kinds[k].child)
            CreateWindowExW(0, L"WrapAct", L"P's child", WS_CHILD | WS_VISIBLE, 0, 0, 100, 60, p, 0, inst, 0);
        printf(" %s (style %08lx, ex style %08lx):\n", kinds[k].what, (DWORD)GetWindowLongW(p, GWL_STYLE), (DWORD)GetWindowLongW(p, GWL_EXSTYLE));
        act_log = 1;
        printf("  (it is shown)\n");
        ShowWindow(p, kinds[k].show);
        spin(200);
        who();
        printf("  (a left click in it)\n");
        click(450, 160, 0);
        who();
        printf("  (the key X)\n");
        type_x();
        printf("  (a right click in it)\n");
        click(450, 160, 1);
        who();
        printf("  (a left click in A's client area)\n");
        click(200, 200, 0);
        who();
        HWND before = SetActiveWindow(p);
        printf("  (SetActiveWindow(P) gives %s)\n", before == a ? "A" : before == p ? "P" : before ? "another window" : "none");
        spin(100);
        who();
        printf("  (SetFocus(P))\n");
        SetFocus(p);
        spin(100);
        who();
        printf("  (SetForegroundWindow(A), then SetForegroundWindow(P) gives %d)\n", (SetForegroundWindow(a), spin(100), SetForegroundWindow(p)));
        spin(100);
        who();
        act_log = 0;
        DestroyWindow(p);
        DestroyWindow(a);
        spin(100);
    }
    printf(" the same popup (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, owned by A) whose procedure answers WM_MOUSEACTIVATE itself:\n");
}

static int ma_answer;
static LRESULT CALLBACK ma_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_MOUSEACTIVATE) {
        printf("  P: WM_MOUSEACTIVATE hit %d message %04x, answered %d\n", LOWORD(lp), HIWORD(lp), ma_answer);
        return ma_answer;
    }
    return act_proc(hwnd, msg, wp, lp);
}

static void no_activate_answers(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    for (ma_answer = MA_ACTIVATE; ma_answer <= MA_NOACTIVATEANDEAT; ma_answer++) {
        for (int ex = 0; ex < 2; ex++) {
            HWND a = CreateWindowExW(0, L"WrapAct", L"A", WS_OVERLAPPEDWINDOW, 100, 100, 250, 150, 0, 0, inst, 0);
            ShowWindow(a, SW_SHOW);
            SetForegroundWindow(a);
            SetFocus(a);
            spin(200);
            HWND p = CreateWindowExW(WS_EX_TOOLWINDOW | (ex ? 0 : WS_EX_NOACTIVATE), L"WrapMa", L"P", WS_POPUP | WS_BORDER, 400, 120, 120, 80, a, 0, inst, 0);
            ShowWindow(p, SW_SHOWNA);
            spin(200);
            printf(" answer %d, %s:\n", ma_answer, ex ? "without WS_EX_NOACTIVATE" : "WS_EX_NOACTIVATE");
            act_log = 1;
            click(450, 160, 0);
            who();
            type_x();
            act_log = 0;
            DestroyWindow(p);
            DestroyWindow(a);
            spin(100);
        }
    }
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(240000);
    printf("(stopped by the watchdog after 240 s)\n");
    ExitProcess(3);
}

int main(int argc, char **argv) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    main_thread = GetCurrentThreadId();
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = inst;
    wc.lpszClassName = L"WrapPlain";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    wc.lpfnWndProc = menu_proc;
    wc.lpszClassName = L"WrapMenu";
    RegisterClassW(&wc);
    wc.lpfnWndProc = act_proc;
    wc.lpszClassName = L"WrapAct";
    RegisterClassW(&wc);
    wc.lpfnWndProc = ma_proc;
    wc.lpszClassName = L"WrapMa";
    RegisterClassW(&wc);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    printf("pointer size %d, screen %d x %d, SM_CYMENU %d, SM_CYMENUSIZE %d\n", (int)sizeof(void *), GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN), GetSystemMetrics(SM_CYMENU), GetSystemMetrics(SM_CYMENUSIZE));
    const char *only = argc > 1 ? argv[1] : "";
    if (!*only || !strcmp(only, "menu"))
        menu_bars();
    if (!*only || !strcmp(only, "lists") || !strcmp(only, "trees")) {
        HWND top = CreateWindowExW(0, L"WrapPlain", L"the window", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 500, 350, 0, 0, inst, 0);
        SetForegroundWindow(top);
        spin(200);
        if (strcmp(only, "trees"))
            list_views(top);
        if (strcmp(only, "lists"))
            tree_views(top);
        DestroyWindow(top);
        spin(100);
    }
    if (!*only || !strcmp(only, "activate")) {
        no_activate();
        no_activate_answers();
    }
    printf("done\n");
    return 0;
}
