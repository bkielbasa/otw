/* What Windows does for #940 (who is told the mouse capture moved:
 * SetCapture, menus, the move/size loop, scroll bars), #939 (a list
 * box's caret), #938 (how high a combo box made no higher than its
 * field drops, without and with comctl32 v6), #941 (the mouse wheel and
 * a dropped list; where the list window hangs), #953 (the styles
 * CreateWindowEx adds) and #954 (WM_GETMINMAXINFO and the sizing drag,
 * the keyboard Size and maximizing). Printed for OTW's unit tests.
 *
 *   cl /nologo /W3 user940.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DV6 user940.c user32.lib gdi32.lib comctl32.lib /Fe:user940v6.exe
 *   user940.exe > user940.txt
 *   user940v6.exe combo > user940-v6.txt
 *   user940.exe 994 > user940-994.txt      (#994-#997, added later)
 *   user940v6.exe 995 > user940-995-v6.txt
 *
 * The v6 build has comctl32 6's manifest, so its COMBOBOX and LISTBOX
 * are comctl32's. Input is typed with SendInput from a second thread
 * while the first is in a modal loop. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef V6
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top, wa, wb, the_combo, the_list, the_edit;
static int log_on;

static void spin(DWORD ms) {
    DWORD start = GetTickCount();
    MSG m;
    for (;;) {
        while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if (GetTickCount() - start >= ms)
            break;
        Sleep(10);
    }
}

static const char *who(HWND h) {
    static char other[64];
    if (!h)
        return "none";
    if (h == top)
        return "the window";
    if (h == wa)
        return "A";
    if (h == wb)
        return "B";
    if (h == the_combo)
        return "the combo box";
    if (h == the_list)
        return "the list";
    if (h == the_edit)
        return "the edit";
    if (h == GetDesktopWindow())
        return "the desktop";
    char cls[32] = {0};
    GetClassNameA(h, cls, sizeof cls);
    snprintf(other, sizeof other, "a %s window", cls);
    return other;
}

/* ── typing from a second thread ─────────────────────────────────────── */

enum { MOVE, DOWN, UP, WHEEL, KEY, PAUSE };
typedef struct {
    int kind, x, y;
} event;
static event script[64];
static int script_len;
static DWORD script_delay;

static void add(int kind, int x, int y) {
    script[script_len].kind = kind;
    script[script_len].x = x;
    script[script_len].y = y;
    script_len++;
}

static void absolute(INPUT *in, int x, int y) {
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    in->mi.dx = (x * 65536 + w - 1) / w;
    in->mi.dy = (y * 65536 + h - 1) / h;
    in->mi.dwFlags |= MOUSEEVENTF_ABSOLUTE;
}

static DWORD WINAPI typist(void *unused) {
    (void)unused;
    Sleep(script_delay);
    for (int i = 0; i < script_len; i++) {
        INPUT in;
        memset(&in, 0, sizeof in);
        event e = script[i];
        switch (e.kind) {
        case PAUSE:
            Sleep(e.x);
            continue;
        case KEY:
            in.type = INPUT_KEYBOARD;
            in.ki.wVk = (WORD)e.x;
            SendInput(1, &in, sizeof in);
            Sleep(30);
            in.ki.dwFlags = KEYEVENTF_KEYUP;
            break;
        default:
            in.type = INPUT_MOUSE;
            in.mi.dwFlags = e.kind == MOVE ? MOUSEEVENTF_MOVE : e.kind == DOWN ? MOUSEEVENTF_LEFTDOWN | MOUSEEVENTF_MOVE : e.kind == UP ? MOUSEEVENTF_LEFTUP | MOUSEEVENTF_MOVE : MOUSEEVENTF_WHEEL | MOUSEEVENTF_MOVE;
            if (e.kind == WHEEL)
                in.mi.mouseData = (DWORD)-120;
            absolute(&in, e.x, e.y);
            break;
        }
        SendInput(1, &in, sizeof in);
        Sleep(60);
    }
    script_len = 0;
    return 0;
}

static HANDLE type_later(DWORD delay) {
    script_delay = delay;
    return CreateThread(0, 0, typist, 0, 0, 0);
}

static void wait_typed(HANDLE t) {
    while (WaitForSingleObject(t, 10) == WAIT_TIMEOUT)
        spin(10);
    CloseHandle(t);
    spin(100);
}

/* ── the windows' procedure ──────────────────────────────────────────── */

/* WM_GETMINMAXINFO: 0 DefWindowProc's; 1 ptMinTrackSize 300 x 250; 2
 * ptMaxSize 500 x 400 at 50,60; 3 ptMaxPosition 10,20 alone; 4
 * ptMaxTrackSize 300 x 200; 5 ptMinTrackSize 1200 x 900; 6 ptMaxSize
 * 2000 x 1500 at -30,-40. */
static int mode;
static int sizing_reported;
/* #994: every WM_SIZING printed; the procedure changes WM_SIZING's and
 * WM_MOVING's rectangle. */
static int all_sizing, edit_rects;
/* #997: the parent answers WM_MEASUREITEM 10 + 6 x the item's number. */
static int vary;

static void print_rect(const char *what, const RECT *r) {
    printf("%s %ld %ld %ld %ld", what, r->left, r->top, r->right, r->bottom);
}

static LRESULT CALLBACK logged(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *me = who(hwnd);
    switch (msg) {
    case WM_CAPTURECHANGED:
        if (log_on)
            printf("    %s: WM_CAPTURECHANGED, lParam %s, GetCapture %s\n", me, who((HWND)lp), who(GetCapture()));
        break;
    case WM_CANCELMODE:
        if (log_on)
            printf("    %s: WM_CANCELMODE\n", me);
        break;
    case WM_ENTERSIZEMOVE:
        if (log_on)
            printf("    %s: WM_ENTERSIZEMOVE, GetCapture %s\n", me, who(GetCapture()));
        break;
    case WM_EXITSIZEMOVE:
        if (log_on)
            printf("    %s: WM_EXITSIZEMOVE, GetCapture %s\n", me, who(GetCapture()));
        break;
    case WM_ENTERMENULOOP:
        if (log_on)
            printf("    %s: WM_ENTERMENULOOP %d, GetCapture %s\n", me, (int)wp, who(GetCapture()));
        break;
    case WM_EXITMENULOOP:
        if (log_on)
            printf("    %s: WM_EXITMENULOOP %d, GetCapture %s\n", me, (int)wp, who(GetCapture()));
        break;
    case WM_INITMENUPOPUP:
        if (log_on)
            printf("    %s: WM_INITMENUPOPUP, GetCapture %s\n", me, who(GetCapture()));
        break;
    case WM_ENTERIDLE:
        if (log_on)
            printf("    %s: WM_ENTERIDLE %d, GetCapture %s; EndMenu\n", me, (int)wp, who(GetCapture()));
        EndMenu();
        return 0;
    case WM_SYSCOMMAND:
        if (log_on)
            printf("    %s: WM_SYSCOMMAND %04x, GetCapture %s\n", me, (unsigned)(wp & 0xFFF0), who(GetCapture()));
        break;
    case WM_NCLBUTTONDOWN:
        if (log_on)
            printf("    %s: WM_NCLBUTTONDOWN hit %d, GetCapture %s\n", me, (int)wp, who(GetCapture()));
        break;
    case WM_VSCROLL:
        if (log_on)
            printf("    %s: WM_VSCROLL %d from %s, GetCapture %s\n", me, (int)LOWORD(wp), lp ? "the control" : "its bar", who(GetCapture()));
        break;
    case WM_SIZING: {
        RECT *r = (RECT *)lp;
        if (log_on && (sizing_reported < 6 || all_sizing)) {
            printf("    %s: WM_SIZING edge %d", me, (int)wp);
            print_rect(",", r);
            printf("\n");
        }
        sizing_reported++;
        /* (#994: the window snaps its left edge to 50s, its bottom to 40s.) */
        if (edit_rects && hwnd == top) {
            r->left = r->left / 50 * 50;
            r->bottom = r->bottom / 40 * 40;
            if (log_on)
                print_rect("     changed to", r), printf("\n");
            return TRUE;
        }
        break;
    }
    case WM_MOVING: {
        RECT *r = (RECT *)lp;
        if (log_on) {
            printf("    %s: WM_MOVING", me);
            print_rect(",", r);
            printf("\n");
        }
        /* (#994: the window keeps its top at 100 or below.) */
        if (edit_rects && hwnd == top && r->top < 150) {
            OffsetRect(r, 0, 150 - r->top);
            if (log_on)
                print_rect("     changed to", r), printf("\n");
            return TRUE;
        }
        break;
    }
    case WM_MOUSEWHEEL:
        if (log_on)
            printf("    %s: WM_MOUSEWHEEL %d, GetCapture %s\n", me, (int)(short)HIWORD(wp), who(GetCapture()));
        break;
    case WM_MOVE:
        if (log_on && all_sizing)
            printf("    %s: WM_MOVE %d,%d\n", me, (int)(short)LOWORD(lp), (int)(short)HIWORD(lp));
        break;
    case WM_GETMINMAXINFO: {
        MINMAXINFO *m = (MINMAXINFO *)lp;
        if (log_on)
            printf("    %s: WM_GETMINMAXINFO given max %ld x %ld at %ld,%ld, track %ld x %ld to %ld x %ld\n", me, m->ptMaxSize.x, m->ptMaxSize.y, m->ptMaxPosition.x, m->ptMaxPosition.y, m->ptMinTrackSize.x, m->ptMinTrackSize.y,
                   m->ptMaxTrackSize.x, m->ptMaxTrackSize.y);
        if (hwnd != top || mode == 0)
            break;
        DefWindowProcW(hwnd, msg, wp, lp);
        switch (mode) {
        case 1:
            m->ptMinTrackSize.x = 300;
            m->ptMinTrackSize.y = 250;
            break;
        case 2:
            m->ptMaxSize.x = 500;
            m->ptMaxSize.y = 400;
            m->ptMaxPosition.x = 50;
            m->ptMaxPosition.y = 60;
            break;
        case 3:
            m->ptMaxPosition.x = 10;
            m->ptMaxPosition.y = 20;
            break;
        case 4:
            m->ptMaxTrackSize.x = 300;
            m->ptMaxTrackSize.y = 200;
            break;
        case 5:
            m->ptMinTrackSize.x = 1200;
            m->ptMinTrackSize.y = 900;
            break;
        case 6:
            m->ptMaxSize.x = 2000;
            m->ptMaxSize.y = 1500;
            m->ptMaxPosition.x = -30;
            m->ptMaxPosition.y = -40;
            break;
        }
        return 0;
    }
    case WM_WINDOWPOSCHANGING: {
        WINDOWPOS *p = (WINDOWPOS *)lp;
        if (log_on && !(p->flags & SWP_NOSIZE && p->flags & SWP_NOMOVE))
            printf("    %s: WM_WINDOWPOSCHANGING %d,%d %d x %d flags %04x\n", me, p->x, p->y, p->cx, p->cy, p->flags);
        LRESULT r = DefWindowProcW(hwnd, msg, wp, lp);
        if (log_on && !(p->flags & SWP_NOSIZE && p->flags & SWP_NOMOVE))
            printf("    %s: after DefWindowProc %d,%d %d x %d\n", me, p->x, p->y, p->cx, p->cy);
        return r;
    }
    case WM_SIZE:
        if (log_on)
            printf("    %s: WM_SIZE %d: %d x %d\n", me, (int)wp, LOWORD(lp), HIWORD(lp));
        break;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void where(const char *what, HWND h) {
    RECT r;
    GetWindowRect(h, &r);
    printf("   %s: ", what);
    print_rect("window", &r);
    WINDOWPLACEMENT p;
    memset(&p, 0, sizeof p);
    p.length = sizeof p;
    GetWindowPlacement(h, &p);
    printf(", zoomed %d, placement show %u max at %ld,%ld", IsZoomed(h), p.showCmd, p.ptMaxPosition.x, p.ptMaxPosition.y);
    print_rect(", normal", &p.rcNormalPosition);
    printf(", GetCapture %s\n", who(GetCapture()));
}

/* ── #940: the capture ───────────────────────────────────────────────── */

static void make_windows(DWORD style) {
    HINSTANCE inst = GetModuleHandleW(0);
    top = CreateWindowExW(0, L"Logged", L"top", style | WS_VISIBLE, 100, 100, 400, 300, 0, 0, inst, 0);
    wa = CreateWindowExW(0, L"Logged", L"A", WS_CHILD | WS_VISIBLE, 10, 10, 100, 100, top, 0, inst, 0);
    wb = CreateWindowExW(0, L"Logged", L"B", WS_CHILD | WS_VISIBLE, 150, 10, 100, 100, top, 0, inst, 0);
    SetForegroundWindow(top);
    spin(100);
}

static void gone(void) {
    log_on = 0;
    DestroyWindow(top);
    top = wa = wb = 0;
    spin(50);
}

static void capture(void) {
    printf("the capture (#940): a WS_OVERLAPPEDWINDOW window at 100,100, 400 x 300, children A at 10,10 and B at 150,10 of its client area, 100 x 100\n");
    make_windows(WS_OVERLAPPEDWINDOW);
    log_on = 1;
    printf("  SetCapture(A):\n");
    printf("   returned %s\n", who(SetCapture(wa)));
    printf("  SetCapture(B):\n");
    printf("   returned %s\n", who(SetCapture(wb)));
    printf("  SetCapture(B) again:\n");
    printf("   returned %s\n", who(SetCapture(wb)));
    printf("  SetCapture(the window):\n");
    printf("   returned %s\n", who(SetCapture(top)));
    printf("  SetCapture(0):\n");
    printf("   returned %s, GetCapture %s\n", who(SetCapture(0)), who(GetCapture()));
    printf("  ReleaseCapture:\n");
    printf("   returned %d, GetCapture %s\n", ReleaseCapture(), who(GetCapture()));
    printf("  ReleaseCapture with no capture:\n");
    printf("   returned %d\n", ReleaseCapture());
    SetCapture(wa);
    printf("  (SetCapture(A)) ShowWindow(A, SW_HIDE):\n");
    ShowWindow(wa, SW_HIDE);
    printf("   GetCapture %s\n", who(GetCapture()));
    ShowWindow(wa, SW_SHOW);
    printf("  EnableWindow(A, FALSE):\n");
    EnableWindow(wa, FALSE);
    printf("   GetCapture %s\n", who(GetCapture()));
    EnableWindow(wa, TRUE);
    printf("  DestroyWindow(A):\n");
    DestroyWindow(wa);
    printf("   GetCapture %s\n", who(GetCapture()));
    wa = CreateWindowExW(0, L"Logged", L"A", WS_CHILD | WS_VISIBLE, 10, 10, 100, 100, top, 0, GetModuleHandleW(0), 0);

    HMENU popup = CreatePopupMenu();
    AppendMenuW(popup, MF_STRING, 1, L"One");
    AppendMenuW(popup, MF_STRING, 2, L"Two");
    printf("  (SetCapture(A)) TrackPopupMenu(owner the window), EndMenu at its first WM_ENTERIDLE:\n");
    SetCapture(wa);
    int cmd = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_NOANIMATION, 300, 300, 0, top, 0);
    printf("   gave %d, GetCapture %s\n", cmd, who(GetCapture()));
    printf("  (SetCapture(A)) TrackPopupMenu(owner A):\n");
    SetCapture(wa);
    cmd = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_NOANIMATION, 300, 300, 0, wa, 0);
    printf("   gave %d, GetCapture %s\n", cmd, who(GetCapture()));
    printf("  (no capture) TrackPopupMenu(owner the window):\n");
    ReleaseCapture();
    cmd = TrackPopupMenu(popup, TPM_RETURNCMD | TPM_NOANIMATION, 300, 300, 0, top, 0);
    printf("   gave %d, GetCapture %s\n", cmd, who(GetCapture()));
    DestroyMenu(popup);

    printf("  (SetCapture(A)) WM_SYSCOMMAND SC_MOVE sent to the window, then typed: Right, Enter:\n");
    SetCapture(wa);
    add(KEY, VK_RIGHT, 0);
    add(KEY, VK_RETURN, 0);
    HANDLE t = type_later(300);
    SendMessageW(top, WM_SYSCOMMAND, SC_MOVE, 0);
    wait_typed(t);
    where("then", top);
    printf("  (no capture) typed: a press on the window's caption at 300,110, moved to 320,130, let go:\n");
    ReleaseCapture();
    add(MOVE, 300, 110);
    add(DOWN, 300, 110);
    add(MOVE, 310, 120);
    add(MOVE, 320, 130);
    add(UP, 320, 130);
    t = type_later(50);
    wait_typed(t);
    where("then", top);
    gone();

    printf(" a WS_OVERLAPPEDWINDOW | WS_VSCROLL window at 100,100, 400 x 300 (scroll range 0..100):\n");
    make_windows(WS_OVERLAPPEDWINDOW | WS_VSCROLL);
    SetScrollRange(top, SB_VERT, 0, 100, TRUE);
    RECT wr, cr;
    GetWindowRect(top, &wr);
    GetClientRect(top, &cr);
    POINT corner = {cr.right, cr.bottom};
    ClientToScreen(top, &corner);
    int bx = corner.x + GetSystemMetrics(SM_CXVSCROLL) / 2, by = corner.y - GetSystemMetrics(SM_CYVSCROLL) / 2;
    printf("  (no capture) typed: a press on the bar's down arrow at %d,%d, held, let go:\n", bx, by);
    log_on = 1;
    add(MOVE, bx, by);
    add(DOWN, bx, by);
    add(PAUSE, 200, 0);
    add(UP, bx, by);
    t = type_later(50);
    wait_typed(t);
    printf("   then GetCapture %s\n", who(GetCapture()));
    log_on = 0;
    HWND bar = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_VERT, 300, 120, 20, 120, top, (HMENU)7, GetModuleHandleW(0), 0);
    SetScrollRange(bar, SB_CTL, 0, 100, TRUE);
    POINT arrow = {310, 120 + 120 - 5};
    ClientToScreen(top, &arrow);
    printf("  (no capture) typed: a press on a scroll bar control's down arrow at %ld,%ld, held, let go:\n", arrow.x, arrow.y);
    log_on = 1;
    add(MOVE, arrow.x, arrow.y);
    add(DOWN, arrow.x, arrow.y);
    add(PAUSE, 200, 0);
    add(UP, arrow.x, arrow.y);
    t = type_later(50);
    wait_typed(t);
    printf("   then GetCapture %s\n", who(GetCapture()));
    gone();
}

/* ── #954: the sizing drag, the keyboard Size, maximizing ─────────────── */

static void sizes(void) {
    printf("WM_GETMINMAXINFO and sizing (#954): a WS_OVERLAPPEDWINDOW window at 100,100, 400 x 300; SPI_GETDRAGFULLWINDOWS ");
    BOOL full = 0;
    SystemParametersInfoW(SPI_GETDRAGFULLWINDOWS, 0, &full, 0);
    RECT work;
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    printf("%d, work area %ld %ld %ld %ld, SM_CXFRAME %d SM_CXPADDEDBORDER %d\n", full, work.left, work.top, work.right, work.bottom, GetSystemMetrics(SM_CXFRAME), GetSystemMetrics(SM_CXPADDEDBORDER));
    for (mode = 0; mode <= 1; mode++) {
        printf(" mode %d (%s):\n", mode, mode ? "ptMinTrackSize 300 x 250" : "DefWindowProc's");
        make_windows(WS_OVERLAPPEDWINDOW);
        log_on = 1;
        sizing_reported = 0;
        printf("  typed: a press on the left edge at 102,250, moved to 150,250, 250,250, 350,250, let go:\n");
        add(MOVE, 102, 250);
        add(DOWN, 102, 250);
        add(MOVE, 150, 250);
        add(MOVE, 250, 250);
        add(MOVE, 350, 250);
        add(UP, 350, 250);
        HANDLE t = type_later(50);
        wait_typed(t);
        printf("   (%d WM_SIZING)\n", sizing_reported);
        where("then", top);
        log_on = 0;
        SetWindowPos(top, 0, 100, 100, 400, 300, SWP_NOZORDER);
        log_on = 1;
        sizing_reported = 0;
        printf("  typed: a press on the bottom right corner at 497,397, moved to 300,300, 150,150, let go:\n");
        add(MOVE, 497, 397);
        add(DOWN, 497, 397);
        add(MOVE, 300, 300);
        add(MOVE, 150, 150);
        add(UP, 150, 150);
        t = type_later(50);
        wait_typed(t);
        printf("   (%d WM_SIZING)\n", sizing_reported);
        where("then", top);
        log_on = 0;
        SetWindowPos(top, 0, 100, 100, 400, 300, SWP_NOZORDER);
        log_on = 1;
        sizing_reported = 0;
        printf("  WM_SYSCOMMAND SC_SIZE sent, typed: Left, Right x 40, Enter:\n");
        add(KEY, VK_LEFT, 0);
        for (int i = 0; i < 40; i++)
            add(KEY, VK_RIGHT, 0);
        add(KEY, VK_RETURN, 0);
        t = type_later(300);
        SendMessageW(top, WM_SYSCOMMAND, SC_SIZE, 0);
        wait_typed(t);
        printf("   (%d WM_SIZING)\n", sizing_reported);
        where("then", top);
        gone();
    }
    static const struct {
        const char *name;
        DWORD style;
    } styles[] = {
        {"WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW},
        {"WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME", WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME},
        {"WS_POPUP", WS_POPUP},
        {"WS_POPUP | WS_CAPTION", WS_POPUP | WS_CAPTION},
    };
    for (int s = 0; s < 4; s++)
        for (mode = 0; mode <= 6; mode++) {
            if (s > 0 && mode != 0 && mode != 2 && mode != 4)
                continue;
            static const char *modes[] = {"DefWindowProc's", "ptMinTrackSize 300 x 250", "ptMaxSize 500 x 400 at 50,60", "ptMaxPosition 10,20", "ptMaxTrackSize 300 x 200", "ptMinTrackSize 1200 x 900",
                                          "ptMaxSize 2000 x 1500 at -30,-40"};
            printf(" %s, mode %d (%s): ShowWindow SW_MAXIMIZE\n", styles[s].name, mode, modes[mode]);
            make_windows(styles[s].style);
            log_on = 1;
            ShowWindow(top, SW_MAXIMIZE);
            where("then", top);
            printf("  SW_RESTORE:\n");
            ShowWindow(top, SW_RESTORE);
            where("then", top);
            if (mode == 2 && s == 0) {
                printf("  WM_SYSCOMMAND SC_MAXIMIZE:\n");
                SendMessageW(top, WM_SYSCOMMAND, SC_MAXIMIZE, 0);
                where("then", top);
                printf("  maximized, SetWindowPos 300 x 200:\n");
                SetWindowPos(top, 0, 0, 0, 300, 200, SWP_NOMOVE | SWP_NOZORDER);
                where("then", top);
            }
            gone();
        }
    mode = 0;
    printf(" a WS_CHILD | WS_OVERLAPPEDWINDOW child 200 x 150 of a window whose client area is ");
    make_windows(WS_OVERLAPPEDWINDOW);
    RECT cr;
    GetClientRect(top, &cr);
    printf("%ld x %ld: ShowWindow SW_MAXIMIZE\n", cr.right, cr.bottom);
    HWND child = CreateWindowExW(0, L"Logged", L"c", WS_CHILD | WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 20, 200, 150, top, 0, GetModuleHandleW(0), 0);
    log_on = 1;
    ShowWindow(child, SW_MAXIMIZE);
    RECT r;
    GetWindowRect(child, &r);
    POINT p = {r.left, r.top};
    ScreenToClient(top, &p);
    printf("   then at %ld,%ld of the parent's client area, %ld x %ld, zoomed %d\n", p.x, p.y, r.right - r.left, r.bottom - r.top, IsZoomed(child));
    gone();
}

/* ── #953: the styles CreateWindowEx adds ─────────────────────────────── */

static int styles_on;

static LRESULT CALLBACK styled(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (styles_on && (msg == WM_NCCREATE || msg == WM_CREATE)) {
        CREATESTRUCTW *cs = (CREATESTRUCTW *)lp;
        printf("    %s: given %08lx ex %08lx, the window's %08lx ex %08lx\n", msg == WM_NCCREATE ? "WM_NCCREATE" : "WM_CREATE", (unsigned long)cs->style, (unsigned long)cs->dwExStyle,
               (unsigned long)GetWindowLongW(hwnd, GWL_STYLE), (unsigned long)GetWindowLongW(hwnd, GWL_EXSTYLE));
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static LRESULT CALLBACK cbt(int code, WPARAM wp, LPARAM lp) {
    if (code == HCBT_CREATEWND && styles_on) {
        CBT_CREATEWNDW *c = (CBT_CREATEWNDW *)lp;
        printf("    HCBT_CREATEWND: given %08lx ex %08lx, the window's %08lx ex %08lx\n", (unsigned long)c->lpcs->style, (unsigned long)c->lpcs->dwExStyle, (unsigned long)GetWindowLongW((HWND)wp, GWL_STYLE),
               (unsigned long)GetWindowLongW((HWND)wp, GWL_EXSTYLE));
    }
    return CallNextHookEx(0, code, wp, lp);
}

static void styles(void) {
    static const struct {
        const char *name;
        DWORD style;
    } base[] = {
        {"0", 0},
        {"WS_BORDER", WS_BORDER},
        {"WS_DLGFRAME", WS_DLGFRAME},
        {"WS_CAPTION", WS_CAPTION},
        {"WS_THICKFRAME", WS_THICKFRAME},
        {"WS_SYSMENU", WS_SYSMENU},
        {"WS_MINIMIZEBOX", WS_MINIMIZEBOX},
        {"WS_CLIPCHILDREN", WS_CLIPCHILDREN},
        {"WS_VSCROLL", WS_VSCROLL},
        {"WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW},
        {"WS_POPUP", WS_POPUP},
        {"WS_POPUP | WS_BORDER", WS_POPUP | WS_BORDER},
        {"WS_POPUP | WS_DLGFRAME", WS_POPUP | WS_DLGFRAME},
        {"WS_POPUP | WS_CAPTION", WS_POPUP | WS_CAPTION},
        {"WS_POPUP | WS_THICKFRAME", WS_POPUP | WS_THICKFRAME},
        {"WS_POPUP | WS_SYSMENU", WS_POPUP | WS_SYSMENU},
        {"WS_CHILD", WS_CHILD},
        {"WS_CHILD | WS_BORDER", WS_CHILD | WS_BORDER},
        {"WS_CHILD | WS_DLGFRAME", WS_CHILD | WS_DLGFRAME},
        {"WS_CHILD | WS_CAPTION", WS_CHILD | WS_CAPTION},
        {"WS_CHILD | WS_THICKFRAME", WS_CHILD | WS_THICKFRAME},
        {"WS_CHILD | WS_POPUP", WS_CHILD | WS_POPUP},
    };
    static const struct {
        const char *name;
        DWORD ex;
    } exes[] = {
        {"0", 0},
        {"WS_EX_DLGMODALFRAME", WS_EX_DLGMODALFRAME},
        {"WS_EX_TOOLWINDOW", WS_EX_TOOLWINDOW},
        {"WS_EX_CLIENTEDGE", WS_EX_CLIENTEDGE},
        {"WS_EX_STATICEDGE", WS_EX_STATICEDGE},
        {"WS_EX_WINDOWEDGE", WS_EX_WINDOWEDGE},
        {"WS_EX_APPWINDOW", WS_EX_APPWINDOW},
    };
    printf("the styles CreateWindowEx adds (#953): each made 50,50, 200 x 150 (a child's parent a WS_OVERLAPPEDWINDOW window); then SetWindowLong GWL_STYLE and GWL_EXSTYLE to what it was made with\n");
    HWND parent = CreateWindowExW(0, L"Plain", L"parent", WS_OVERLAPPEDWINDOW, 20, 20, 600, 500, 0, 0, GetModuleHandleW(0), 0);
    for (int e = 0; e < (int)(sizeof exes / sizeof *exes); e++)
        for (int s = 0; s < (int)(sizeof base / sizeof *base); s++) {
            DWORD style = base[s].style, ex = exes[e].ex;
            /* (Every style with no ex style; the ex styles with the five plainest.) */
            if (e > 0 && style != 0 && style != WS_POPUP && style != WS_CHILD && style != WS_BORDER && style != (WS_POPUP | WS_BORDER) && style != (WS_CHILD | WS_BORDER))
                continue;
            printf("  %s, %s:\n", base[s].name, exes[e].name);
            styles_on = 1;
            HWND w = CreateWindowExW(ex, L"Styled", L"s", style, 50, 50, 200, 150, style & WS_CHILD ? parent : 0, 0, GetModuleHandleW(0), 0);
            styles_on = 0;
            if (!w) {
                printf("   CreateWindowEx failed %lu\n", GetLastError());
                continue;
            }
            RECT r, c;
            GetWindowRect(w, &r);
            GetClientRect(w, &c);
            printf("   made: %08lx ex %08lx, window %ld x %ld, client %ld x %ld\n", (unsigned long)GetWindowLongW(w, GWL_STYLE), (unsigned long)GetWindowLongW(w, GWL_EXSTYLE), r.right - r.left, r.bottom - r.top, c.right, c.bottom);
            SetWindowLongW(w, GWL_STYLE, (LONG)style);
            DWORD after_style = (DWORD)GetWindowLongW(w, GWL_STYLE);
            SetWindowLongW(w, GWL_EXSTYLE, (LONG)ex);
            printf("   SetWindowLong: %08lx ex %08lx\n", (unsigned long)after_style, (unsigned long)GetWindowLongW(w, GWL_EXSTYLE));
            DestroyWindow(w);
        }
    DestroyWindow(parent);
}

/* ── #938, #941, #939: combo boxes and list boxes ────────────────────── */

static WNDPROC list_proc, edit_proc, combo_proc;
static int combo_on;

static void sub_log(const char *me, UINT msg, WPARAM wp) {
    if (!combo_on)
        return;
    switch (msg) {
    case WM_MOUSEWHEEL:
        printf("    %s: WM_MOUSEWHEEL %d\n", me, (int)(short)HIWORD(wp));
        break;
    case LB_SETTOPINDEX:
        printf("    %s: LB_SETTOPINDEX %d\n", me, (int)wp);
        break;
    case LB_SETCURSEL:
        printf("    %s: LB_SETCURSEL %d\n", me, (int)wp);
        break;
    case LB_SETCARETINDEX:
        printf("    %s: LB_SETCARETINDEX %d\n", me, (int)wp);
        break;
    case WM_VSCROLL:
        printf("    %s: WM_VSCROLL %d\n", me, (int)LOWORD(wp));
        break;
    case WM_KEYDOWN:
        printf("    %s: WM_KEYDOWN %x\n", me, (unsigned)wp);
        break;
    case WM_CAPTURECHANGED:
        printf("    %s: WM_CAPTURECHANGED\n", me);
        break;
    }
}

static LRESULT CALLBACK list_sub(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    sub_log("the list", msg, wp);
    return CallWindowProcW(list_proc, h, msg, wp, lp);
}
static LRESULT CALLBACK edit_sub(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    sub_log("the edit", msg, wp);
    return CallWindowProcW(edit_proc, h, msg, wp, lp);
}
static LRESULT CALLBACK combo_sub(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    sub_log("the combo box", msg, wp);
    return CallWindowProcW(combo_proc, h, msg, wp, lp);
}

static LRESULT CALLBACK owner_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_COMMAND && combo_on)
        printf("  the window: WM_COMMAND code %d\n", HIWORD(wp));
    if (msg == WM_MEASUREITEM && combo_on) {
        MEASUREITEMSTRUCT *mi = (MEASUREITEMSTRUCT *)lp;
        printf("  the window: WM_MEASUREITEM type %u id %u item %d, height %u", mi->CtlType, mi->CtlID, (int)mi->itemID, mi->itemHeight);
        if (vary) {
            mi->itemHeight = (int)mi->itemID == -1 ? 20 : 10 + 6 * mi->itemID;
            printf(", answered %u", mi->itemHeight);
        }
        printf("\n");
        return TRUE;
    }
    if (msg == WM_DRAWITEM)
        return TRUE;
    if (msg == WM_MOUSEWHEEL && combo_on)
        printf("  the window: WM_MOUSEWHEEL %d\n", (int)(short)HIWORD(wp));
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void make_combo(DWORD style, int height) {
    the_combo = CreateWindowExW(0, L"COMBOBOX", L"", WS_CHILD | WS_VISIBLE | style, 10, 150, 150, height, top, (HMENU)40, GetModuleHandleW(0), 0);
    COMBOBOXINFO info;
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    GetComboBoxInfo(the_combo, &info);
    the_list = info.hwndList;
    the_edit = info.hwndItem;
    list_proc = (WNDPROC)SetWindowLongPtrW(the_list, GWLP_WNDPROC, (LONG_PTR)list_sub);
    edit_proc = the_edit ? (WNDPROC)SetWindowLongPtrW(the_edit, GWLP_WNDPROC, (LONG_PTR)edit_sub) : 0;
    combo_proc = (WNDPROC)SetWindowLongPtrW(the_combo, GWLP_WNDPROC, (LONG_PTR)combo_sub);
}

static void fill(int n) {
    for (int i = 0; i < n; i++) {
        WCHAR text[16];
        swprintf(text, 16, L"item %02d", i);
        SendMessageW(the_combo, CB_ADDSTRING, 0, (LPARAM)text);
    }
}

static void combo_state(void) {
    int was = combo_on;
    combo_on = 0;
    RECT lr, cr, dr;
    GetWindowRect(the_list, &lr);
    GetWindowRect(the_combo, &cr);
    GetClientRect(the_list, &dr);
    printf("   so: dropped %d, CB_GETCURSEL %d, LB_GETCARETINDEX %d, LB_GETTOPINDEX %d, the list visible %d at %ld %ld %ld %ld of the combo box, client %ld x %ld, GetCapture %s, focus %s\n", (int)SendMessageW(the_combo, CB_GETDROPPEDSTATE, 0, 0),
           (int)SendMessageW(the_combo, CB_GETCURSEL, 0, 0), (int)SendMessageW(the_list, LB_GETCARETINDEX, 0, 0), (int)SendMessageW(the_list, LB_GETTOPINDEX, 0, 0), IsWindowVisible(the_list), lr.left - cr.left, lr.top - cr.top,
           lr.right - cr.left, lr.bottom - cr.top, dr.right, dr.bottom, who(GetCapture()), who(GetFocus()));
    combo_on = was;
}

static void combos(void) {
    printf("combo boxes (#938, #941)%s: a combo box 150 wide at 10,150 of a WS_POPUP window at 100,100, 400 x 300; SPI_GETWHEELSCROLLLINES ",
#ifdef V6
           " with comctl32 6"
#else
           ""
#endif
    );
    UINT lines = 0;
    SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &lines, 0);
    printf("%u\n", lines);
    top = CreateWindowExW(0, L"Owner", L"top", WS_POPUP | WS_VISIBLE, 100, 100, 400, 300, 0, 0, GetModuleHandleW(0), 0);
    SetForegroundWindow(top);
    spin(100);
    printf(" how high the list drops:\n");
    static const int heights[] = {24, 30, 45, 120};
    static const int counts[] = {0, 3, 40};
    static const DWORD kinds[] = {CBS_DROPDOWNLIST, CBS_DROPDOWN, CBS_DROPDOWNLIST | CBS_NOINTEGRALHEIGHT, CBS_DROPDOWNLIST | WS_VSCROLL};
    static const char *kind_names[] = {"CBS_DROPDOWNLIST", "CBS_DROPDOWN", "CBS_DROPDOWNLIST | CBS_NOINTEGRALHEIGHT", "CBS_DROPDOWNLIST | WS_VSCROLL"};
    for (int k = 0; k < 4; k++)
        for (int h = 0; h < 4; h++)
            for (int c = 0; c < 3; c++) {
                if (k > 0 && heights[h] != 24 && heights[h] != 120)
                    continue;
                make_combo(kinds[k], heights[h]);
                fill(counts[c]);
                int minvis = (int)SendMessageW(the_combo, CB_GETMINVISIBLE, 0, 0);
                RECT dr;
                SendMessageW(the_combo, CB_GETDROPPEDCONTROLRECT, 0, (LPARAM)&dr);
                SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
                RECT lr, cr, cl;
                GetWindowRect(the_list, &lr);
                GetWindowRect(the_combo, &cr);
                GetClientRect(the_list, &cl);
                printf("  %s, made %d high, %d items: CB_GETMINVISIBLE %d, CB_GETDROPPEDCONTROLRECT %ld %ld %ld %ld; the list at %ld %ld %ld %ld of the combo box, client %ld x %ld, rows of %d\n", kind_names[k], heights[h], counts[c], minvis,
                       dr.left - cr.left, dr.top - cr.top, dr.right - cr.left, dr.bottom - cr.top, lr.left - cr.left, lr.top - cr.top, lr.right - cr.left, lr.bottom - cr.top, cl.right, cl.bottom,
                       (int)SendMessageW(the_list, LB_GETITEMHEIGHT, 0, 0));
                SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
                DestroyWindow(the_combo);
            }
    static const int min_heights[] = {24, 120};
    for (int h = 0; h < 2; h++)
        for (int m = 0; m < 3; m++) {
            static const int mins[] = {1, 5, 50};
            make_combo(CBS_DROPDOWNLIST, min_heights[h]);
            fill(40);
            BOOL set = (BOOL)SendMessageW(the_combo, CB_SETMINVISIBLE, mins[m], 0);
            SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
            RECT lr, cr;
            GetWindowRect(the_list, &lr);
            GetWindowRect(the_combo, &cr);
            printf("  CBS_DROPDOWNLIST, made %d high, 40 items, CB_SETMINVISIBLE %d returned %d, CB_GETMINVISIBLE %d: the list at %ld %ld %ld %ld of the combo box\n", min_heights[h], mins[m], set, (int)SendMessageW(the_combo, CB_GETMINVISIBLE, 0, 0),
                   lr.left - cr.left, lr.top - cr.top, lr.right - cr.left, lr.bottom - cr.top);
            SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
            DestroyWindow(the_combo);
        }

    printf(" the list window:\n");
    make_combo(CBS_DROPDOWNLIST, 120);
    printf("  GetParent %s, GetAncestor GA_PARENT %s, GW_OWNER %s, style %08lx ex %08lx\n", who(GetParent(the_list)), who(GetAncestor(the_list, GA_PARENT)), who(GetWindow(the_list, GW_OWNER)),
           (unsigned long)GetWindowLongW(the_list, GWL_STYLE), (unsigned long)GetWindowLongW(the_list, GWL_EXSTYLE));
    DestroyWindow(the_combo);

    printf(" owner-drawn (the parent leaves the height it is given):\n");
    combo_on = 1;
    printf("  CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS made:\n");
    make_combo(CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS, 120);
    printf("   CB_GETITEMHEIGHT -1 %d, 0 %d\n", (int)SendMessageW(the_combo, CB_GETITEMHEIGHT, (WPARAM)-1, 0), (int)SendMessageW(the_combo, CB_GETITEMHEIGHT, 0, 0));
    DestroyWindow(the_combo);
    printf("  CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS made, two items added:\n");
    make_combo(CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS, 120);
    fill(2);
    printf("   CB_GETITEMHEIGHT -1 %d, 0 %d\n", (int)SendMessageW(the_combo, CB_GETITEMHEIGHT, (WPARAM)-1, 0), (int)SendMessageW(the_combo, CB_GETITEMHEIGHT, 0, 0));
    DestroyWindow(the_combo);
    combo_on = 0;

    printf(" the wheel (WM_MOUSEWHEEL -120 sent):\n");
    static const DWORD wheel_kinds[] = {CBS_DROPDOWNLIST, CBS_DROPDOWN};
    for (int k = 0; k < 2; k++) {
        printf("  %s, made 120 high, 40 items, CB_SETCURSEL 0:\n", kind_names[k]);
        make_combo(wheel_kinds[k], 120);
        fill(40);
        SendMessageW(the_combo, CB_SETCURSEL, 0, 0);
        SetFocus(the_combo);
        spin(50);
        HWND focus = GetFocus();
        combo_on = 1;
        printf("   closed, to the focus window (%s):\n", who(focus));
        SendMessageW(focus, WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(150, 270));
        combo_state();
        printf("   closed, to the combo box:\n");
        SendMessageW(the_combo, WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(150, 270));
        combo_state();
        printf("   CB_SHOWDROPDOWN TRUE:\n");
        SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
        combo_state();
        printf("   dropped, to the focus window (%s):\n", who(GetFocus()));
        SendMessageW(GetFocus(), WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(150, 300));
        combo_state();
        printf("   dropped, to the focus window, +120:\n");
        SendMessageW(GetFocus(), WM_MOUSEWHEEL, MAKEWPARAM(0, 120), MAKELPARAM(150, 300));
        combo_state();
        printf("   dropped, to the combo box:\n");
        SendMessageW(the_combo, WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(150, 300));
        combo_state();
        printf("   dropped, to the list:\n");
        SendMessageW(the_list, WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(150, 300));
        combo_state();
        printf("   dropped, to the list, three times -120:\n");
        for (int i = 0; i < 3; i++)
            SendMessageW(the_list, WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(150, 300));
        combo_state();
        RECT lr;
        GetWindowRect(the_list, &lr);
        printf("   dropped, typed: the wheel -120 with the pointer over the list at %ld,%ld:\n", lr.left + 20, lr.top + 20);
        add(WHEEL, lr.left + 20, lr.top + 20);
        HANDLE t = type_later(50);
        wait_typed(t);
        combo_state();
        RECT cr;
        GetWindowRect(the_combo, &cr);
        printf("   dropped, typed: the wheel -120 with the pointer over the field at %ld,%ld:\n", cr.left + 20, cr.top + 10);
        add(WHEEL, cr.left + 20, cr.top + 10);
        t = type_later(50);
        wait_typed(t);
        combo_state();
        printf("   dropped, typed: the wheel -120 with the pointer over the window at 450,120:\n");
        add(WHEEL, 450, 120);
        t = type_later(50);
        wait_typed(t);
        combo_state();
        combo_on = 0;
        SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
        printf("   closed, typed: the wheel -120 with the pointer over the field:\n");
        combo_on = 1;
        add(WHEEL, cr.left + 20, cr.top + 10);
        t = type_later(50);
        wait_typed(t);
        combo_state();
        combo_on = 0;
        DestroyWindow(the_combo);
    }

    printf(" the caret (#939):\n");
    combo_on = 1;
    printf("  CBS_DROPDOWN, 3 items, CB_SETCURSEL 1, WM_CHAR 'z' to the edit:\n");
    make_combo(CBS_DROPDOWN, 120);
    fill(3);
    SendMessageW(the_combo, CB_SETCURSEL, 1, 0);
    SendMessageW(the_edit, WM_CHAR, 'z', 1);
    combo_state();
    printf("   LB_GETCURSEL %d; LB_SETCARETINDEX 2 to the list returns %d:\n", (int)SendMessageW(the_list, LB_GETCURSEL, 0, 0), (int)SendMessageW(the_list, LB_SETCARETINDEX, 2, 0));
    combo_state();
    DestroyWindow(the_combo);
    combo_on = 0;
    static const struct {
        const char *name;
        DWORD style;
    } lists[] = {{"LBS_NOTIFY", LBS_NOTIFY}, {"LBS_NOTIFY | LBS_EXTENDEDSEL", LBS_NOTIFY | LBS_EXTENDEDSEL}, {"LBS_NOTIFY | LBS_MULTIPLESEL", LBS_NOTIFY | LBS_MULTIPLESEL}};
    for (int l = 0; l < 3; l++) {
        HWND lb = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | lists[l].style, 200, 10, 150, 100, top, (HMENU)41, GetModuleHandleW(0), 0);
        for (int i = 0; i < 5; i++)
            SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"x");
        printf("  a list box (%s), 5 items:\n", lists[l].name);
        printf("   at first: LB_GETCURSEL %d, LB_GETCARETINDEX %d\n", (int)SendMessageW(lb, LB_GETCURSEL, 0, 0), (int)SendMessageW(lb, LB_GETCARETINDEX, 0, 0));
        int r = (int)SendMessageW(lb, LB_SETCARETINDEX, 2, 0);
        printf("   LB_SETCARETINDEX 2 returns %d: LB_GETCURSEL %d, LB_GETCARETINDEX %d, LB_GETSEL 2 %d\n", r, (int)SendMessageW(lb, LB_GETCURSEL, 0, 0), (int)SendMessageW(lb, LB_GETCARETINDEX, 0, 0), (int)SendMessageW(lb, LB_GETSEL, 2, 0));
        r = (int)SendMessageW(lb, LB_SETCURSEL, 1, 0);
        printf("   LB_SETCURSEL 1 returns %d: LB_GETCURSEL %d, LB_GETCARETINDEX %d\n", r, (int)SendMessageW(lb, LB_GETCURSEL, 0, 0), (int)SendMessageW(lb, LB_GETCARETINDEX, 0, 0));
        r = (int)SendMessageW(lb, LB_SETSEL, TRUE, 3);
        printf("   LB_SETSEL TRUE 3 returns %d: LB_GETCURSEL %d, LB_GETCARETINDEX %d\n", r, (int)SendMessageW(lb, LB_GETCURSEL, 0, 0), (int)SendMessageW(lb, LB_GETCARETINDEX, 0, 0));
        r = (int)SendMessageW(lb, LB_SETCARETINDEX, 4, 0);
        printf("   LB_SETCARETINDEX 4 returns %d: LB_GETCURSEL %d, LB_GETCARETINDEX %d\n", r, (int)SendMessageW(lb, LB_GETCURSEL, 0, 0), (int)SendMessageW(lb, LB_GETCARETINDEX, 0, 0));
        r = (int)SendMessageW(lb, LB_SETCARETINDEX, 9, 0);
        printf("   LB_SETCARETINDEX 9 returns %d: LB_GETCARETINDEX %d\n", r, (int)SendMessageW(lb, LB_GETCARETINDEX, 0, 0));
        r = (int)SendMessageW(lb, LB_SETCURSEL, (WPARAM)-1, 0);
        printf("   LB_SETCURSEL -1 returns %d: LB_GETCURSEL %d, LB_GETCARETINDEX %d\n", r, (int)SendMessageW(lb, LB_GETCURSEL, 0, 0), (int)SendMessageW(lb, LB_GETCARETINDEX, 0, 0));
        DestroyWindow(lb);
    }
    DestroyWindow(top);
    top = 0;
}


/* ── #994, #996: the move/size loop's messages, a child maximized ────── */

static void drag(const char *what, int x0, int y0, const int *to, int n, int escape) {
    printf("  typed: %s", what);
    add(MOVE, x0, y0);
    add(DOWN, x0, y0);
    for (int i = 0; i < n; i++) {
        add(MOVE, to[2 * i], to[2 * i + 1]);
        printf("%s%d,%d", i ? ", " : " moved to ", to[2 * i], to[2 * i + 1]);
    }
    if (escape) {
        add(KEY, VK_ESCAPE, 0);
        printf(", Escape");
    }
    add(UP, to[2 * (n - 1)], to[2 * (n - 1) + 1]);
    printf(", let go:\n");
    sizing_reported = 0;
    HANDLE t = type_later(50);
    wait_typed(t);
    where("then", top);
}

static void keyed(const char *what, WPARAM command, const WORD *keys, int n) {
    printf("  WM_SYSCOMMAND %s sent, typed:", what);
    for (int i = 0; i < n; i++) {
        add(KEY, keys[i], 0);
        printf(" %s", keys[i] == VK_LEFT ? "Left" : keys[i] == VK_RIGHT ? "Right" : keys[i] == VK_UP ? "Up" : keys[i] == VK_DOWN ? "Down" : keys[i] == VK_RETURN ? "Enter" : "Escape");
    }
    printf(":\n");
    sizing_reported = 0;
    HANDLE t = type_later(300);
    SendMessageW(top, WM_SYSCOMMAND, command, 0);
    wait_typed(t);
    where("then", top);
}

static void loops994(void) {
    BOOL was = 0;
    SystemParametersInfoW(SPI_GETDRAGFULLWINDOWS, 0, &was, 0);
    all_sizing = 1;
    for (int full = 0; full <= 1; full++) {
        SystemParametersInfoW(SPI_SETDRAGFULLWINDOWS, full, 0, 0);
        BOOL now = 0;
        SystemParametersInfoW(SPI_GETDRAGFULLWINDOWS, 0, &now, 0);
        for (edit_rects = 0; edit_rects <= 1; edit_rects++) {
            printf("994 the move/size loop: a WS_OVERLAPPEDWINDOW window at 100,100, 400 x 300; SPI_GETDRAGFULLWINDOWS %d%s\n", now, edit_rects ? "; the procedure snaps WM_SIZING's left edge to 50s and bottom to 40s, and keeps WM_MOVING's top at 150 or below" : "");
            make_windows(WS_OVERLAPPEDWINDOW);
            log_on = 1;
            static const int caption[] = {310, 120, 320, 130, 330, 60};
            drag("a press on the caption at 300,110,", 300, 110, caption, 3, 0);
            log_on = 0;
            SetWindowPos(top, 0, 100, 100, 400, 300, SWP_NOZORDER);
            log_on = 1;
            static const int left[] = {150, 250, 230, 250};
            drag("a press on the left edge at 102,250,", 102, 250, left, 2, 0);
            log_on = 0;
            SetWindowPos(top, 0, 100, 100, 400, 300, SWP_NOZORDER);
            log_on = 1;
            static const int corner[] = {530, 430, 560, 455};
            drag("a press on the bottom right corner at 497,397,", 497, 397, corner, 2, 0);
            if (!edit_rects && !full) {
                log_on = 0;
                SetWindowPos(top, 0, 100, 100, 400, 300, SWP_NOZORDER);
                log_on = 1;
                static const int esc[] = {150, 250};
                drag("a press on the left edge at 102,250,", 102, 250, esc, 1, 1);
                log_on = 0;
                SetWindowPos(top, 0, 100, 100, 400, 300, SWP_NOZORDER);
                log_on = 1;
                static const int top_edge[] = {250, 150, 250, 50};
                drag("a press on the top edge at 250,102,", 250, 102, top_edge, 2, 0);
            }
            log_on = 0;
            SetWindowPos(top, 0, 100, 100, 400, 300, SWP_NOZORDER);
            log_on = 1;
            static const WORD move_keys[] = {VK_RIGHT, VK_RIGHT, VK_UP, VK_RETURN};
            keyed("SC_MOVE", SC_MOVE, move_keys, 4);
            log_on = 0;
            SetWindowPos(top, 0, 100, 100, 400, 300, SWP_NOZORDER);
            log_on = 1;
            static const WORD size_keys[] = {VK_LEFT, VK_RIGHT, VK_RIGHT, VK_RIGHT, VK_DOWN, VK_DOWN, VK_RETURN};
            keyed("SC_SIZE", SC_SIZE, size_keys, 7);
            if (!edit_rects && !full) {
                log_on = 0;
                SetWindowPos(top, 0, 100, 100, 400, 300, SWP_NOZORDER);
                log_on = 1;
                static const WORD esc_keys[] = {VK_RIGHT, VK_RIGHT, VK_ESCAPE};
                keyed("SC_SIZE", SC_SIZE, esc_keys, 3);
            }
            gone();
        }
    }
    edit_rects = 0;
    all_sizing = 0;
    SystemParametersInfoW(SPI_SETDRAGFULLWINDOWS, was, 0, 0);

    printf("998 the wheel typed while a window has the capture: a WS_OVERLAPPEDWINDOW window at 100,100, 400 x 300, children A at 10,10 and B at 150,10 of its client area, 100 x 100 (their procedures pass it on to DefWindowProc)\n");
    make_windows(WS_OVERLAPPEDWINDOW);
    SetFocus(top);
    static const struct {
        const char *what;
        int x, y;
    } spots[] = {{"over A", 150, 170}, {"over B", 290, 170}, {"over the window's client area", 400, 300}, {"over the desktop", 700, 600}};
    for (int c = 0; c < 3; c++) {
        HWND holder = c == 0 ? wa : c == 1 ? top : 0;
        for (int i = 0; i < 4; i++) {
            if (holder)
                SetCapture(holder);
            else
                ReleaseCapture();
            printf("  GetCapture %s, focus %s, typed: the wheel -120 %s at %d,%d:\n", who(GetCapture()), who(GetFocus()), spots[i].what, spots[i].x, spots[i].y);
            log_on = 1;
            add(WHEEL, spots[i].x, spots[i].y);
            HANDLE t = type_later(50);
            wait_typed(t);
            log_on = 0;
        }
    }
    ReleaseCapture();
    gone();

    static const struct {
        const char *name;
        DWORD style;
    } kids[] = {
        {"WS_CHILD", WS_CHILD},
        {"WS_CHILD | WS_BORDER", WS_CHILD | WS_BORDER},
        {"WS_CHILD | WS_CAPTION", WS_CHILD | WS_CAPTION},
        {"WS_CHILD | WS_THICKFRAME", WS_CHILD | WS_THICKFRAME},
        {"WS_CHILD | WS_OVERLAPPEDWINDOW", WS_CHILD | WS_OVERLAPPEDWINDOW},
        {"WS_CHILD | WS_OVERLAPPEDWINDOW, ex WS_EX_CLIENTEDGE", WS_CHILD | WS_OVERLAPPEDWINDOW},
    };
    for (int k = 0; k < 6; k++) {
        printf("996 a %s child 200 x 150 at 20,20 of a WS_OVERLAPPEDWINDOW window", kids[k].name);
        make_windows(WS_OVERLAPPEDWINDOW);
        RECT cr;
        GetClientRect(top, &cr);
        printf(" whose client area is %ld x %ld: ShowWindow SW_MAXIMIZE\n", cr.right, cr.bottom);
        HWND child = CreateWindowExW(k == 5 ? WS_EX_CLIENTEDGE : 0, L"Logged", L"c", kids[k].style | WS_VISIBLE, 20, 20, 200, 150, top, 0, GetModuleHandleW(0), 0);
        log_on = 1;
        for (int step = 0; step < 4; step++) {
            static const char *steps[] = {"SW_MAXIMIZE", "the parent made 500 x 400", "SW_RESTORE", "SW_MAXIMIZE again, then SetWindowPos 100 x 80"};
            if (step > 0)
                printf("  %s:\n", steps[step]);
            if (step == 0 || step == 3)
                ShowWindow(child, SW_MAXIMIZE);
            if (step == 1)
                SetWindowPos(top, 0, 0, 0, 500, 400, SWP_NOMOVE | SWP_NOZORDER);
            if (step == 2)
                ShowWindow(child, SW_RESTORE);
            if (step == 3)
                SetWindowPos(child, 0, 0, 0, 100, 80, SWP_NOMOVE | SWP_NOZORDER);
            RECT r;
            GetWindowRect(child, &r);
            POINT p = {r.left, r.top};
            ScreenToClient(top, &p);
            WINDOWPLACEMENT pl;
            memset(&pl, 0, sizeof pl);
            pl.length = sizeof pl;
            GetWindowPlacement(child, &pl);
            RECT cc;
            GetClientRect(child, &cc);
            printf("   then at %ld,%ld of the parent's client area, %ld x %ld, client %ld x %ld, zoomed %d, style has WS_MAXIMIZE %d, placement show %u", p.x, p.y, r.right - r.left, r.bottom - r.top, cc.right, cc.bottom, IsZoomed(child),
                   (GetWindowLongW(child, GWL_STYLE) & WS_MAXIMIZE) != 0, pl.showCmd);
            print_rect(", normal", &pl.rcNormalPosition);
            printf("\n");
        }
        gone();
    }
}

/* ── #995, #997: the list window; a variable owner-drawn combo ─────── */


static BOOL CALLBACK find_top(HWND h, LPARAM lp) {
    if (h == (HWND)lp) {
        printf(" EnumWindows finds it");
        return FALSE;
    }
    return TRUE;
}

static BOOL CALLBACK find_child(HWND h, LPARAM lp) {
    if (h == the_list) {
        printf(" EnumChildWindows(the window) finds it");
        return FALSE;
    }
    (void)lp;
    return TRUE;
}

static void list_window(const char *when) {
    printf("   %s: GetParent %s, GetAncestor GA_PARENT %s, GA_ROOT %s, GA_ROOTOWNER %s, GW_OWNER %s, GWLP_HWNDPARENT %s, IsChild(the window) %d, IsChild(the combo box) %d, style %08lx ex %08lx, visible %d;", when, who(GetParent(the_list)),
           who(GetAncestor(the_list, GA_PARENT)), who(GetAncestor(the_list, GA_ROOT)), who(GetAncestor(the_list, GA_ROOTOWNER)), who(GetWindow(the_list, GW_OWNER)), who((HWND)GetWindowLongPtrW(the_list, GWLP_HWNDPARENT)), IsChild(top, the_list),
           IsChild(the_combo, the_list), (unsigned long)GetWindowLongW(the_list, GWL_STYLE), (unsigned long)GetWindowLongW(the_list, GWL_EXSTYLE), IsWindowVisible(the_list));
    EnumWindows(find_top, (LPARAM)the_list);
    EnumChildWindows(top, find_child, 0);
    RECT lr;
    GetWindowRect(the_list, &lr);
    POINT inside = {lr.left + 10, lr.top + 10};
    printf("; WindowFromPoint inside it %s", who(WindowFromPoint(inside)));
    POINT local = inside;
    ScreenToClient(top, &local);
    printf(", ChildWindowFromPoint(the window) %s", who(ChildWindowFromPoint(top, local)));
    HWND above = GetWindow(the_list, GW_HWNDPREV);
    printf(", the window above it %s\n", who(above));
}

static void combos995(void) {
    top = CreateWindowExW(0, L"Owner", L"top", WS_POPUP | WS_VISIBLE, 100, 100, 400, 300, 0, 0, GetModuleHandleW(0), 0);
    SetForegroundWindow(top);
    spin(100);
    printf("995 the list window%s: a combo box 150 wide, made 120 high at 10,150 of a WS_POPUP window at 100,100, 400 x 300\n",
#ifdef V6
           " with comctl32 6"
#else
           ""
#endif
    );
    static const DWORD kinds[] = {CBS_DROPDOWNLIST, CBS_DROPDOWN, CBS_SIMPLE};
    static const char *names[] = {"CBS_DROPDOWNLIST", "CBS_DROPDOWN", "CBS_SIMPLE"};
    for (int k = 0; k < 3; k++) {
        printf("  %s:\n", names[k]);
        make_combo(kinds[k], 120);
        fill(5);
        list_window("closed");
        if (kinds[k] != CBS_SIMPLE) {
            SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
            list_window("dropped");
            SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
        }
        DestroyWindow(the_combo);
    }

    printf("997 CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS, made 120 high; the parent answers each item 10 + 6 x its number high (the field 20):\n");
    vary = 1;
    combo_on = 1;
    make_combo(CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS, 120);
    fill(4);
    printf("  CB_INSERTSTRING 1:\n");
    SendMessageW(the_combo, CB_INSERTSTRING, 1, (LPARAM)L"inserted");
    combo_on = 0;
    printf("   CB_GETITEMHEIGHT -1 %d", (int)SendMessageW(the_combo, CB_GETITEMHEIGHT, (WPARAM)-1, 0));
    for (int i = 0; i < 6; i++)
        printf(", %d %d", i, (int)SendMessageW(the_combo, CB_GETITEMHEIGHT, i, 0));
    printf("\n   LB_GETITEMHEIGHT of the list");
    for (int i = 0; i < 6; i++)
        printf(", %d %d", i, (int)SendMessageW(the_list, LB_GETITEMHEIGHT, i, 0));
    printf("\n");
    for (int pass = 0; pass < 2; pass++) {
        if (pass == 1) {
            printf("  CB_SETITEMHEIGHT 2 to 30 returned %d, then CB_GETITEMHEIGHT 2 %d, 3 %d\n", (int)SendMessageW(the_combo, CB_SETITEMHEIGHT, 2, 30), (int)SendMessageW(the_combo, CB_GETITEMHEIGHT, 2, 0),
                   (int)SendMessageW(the_combo, CB_GETITEMHEIGHT, 3, 0));
        }
        SendMessageW(the_combo, CB_SHOWDROPDOWN, TRUE, 0);
        RECT lr, cr, cl;
        GetWindowRect(the_list, &lr);
        GetWindowRect(the_combo, &cr);
        GetClientRect(the_list, &cl);
        printf("   dropped: the list at %ld %ld %ld %ld of the combo box, client %ld x %ld, LB_GETTOPINDEX %d; LB_GETITEMRECT", lr.left - cr.left, lr.top - cr.top, lr.right - cr.left, lr.bottom - cr.top, cl.right, cl.bottom,
               (int)SendMessageW(the_list, LB_GETTOPINDEX, 0, 0));
        for (int i = 0; i < 6; i++) {
            RECT ir;
            LRESULT got = SendMessageW(the_list, LB_GETITEMRECT, i, (LPARAM)&ir);
            printf(" %d:%s%ld %ld %ld %ld", i, got == LB_ERR ? " (LB_ERR) " : " ", ir.left, ir.top, ir.right, ir.bottom);
        }
        printf("\n   LB_ITEMFROMPOINT");
        static const int ys[] = {5, 15, 25, 40, 60, 75, 90};
        for (int i = 0; i < 7; i++)
            printf(" y %d: %08lx", ys[i], (unsigned long)SendMessageW(the_list, LB_ITEMFROMPOINT, 0, MAKELPARAM(10, ys[i])));
        printf("\n");
        SendMessageW(the_list, LB_SETTOPINDEX, 3, 0);
        printf("   LB_SETTOPINDEX 3: LB_GETTOPINDEX %d, LB_GETITEMRECT 3", (int)SendMessageW(the_list, LB_GETTOPINDEX, 0, 0));
        RECT ir;
        SendMessageW(the_list, LB_GETITEMRECT, 3, (LPARAM)&ir);
        printf(" %ld %ld %ld %ld, 1", ir.left, ir.top, ir.right, ir.bottom);
        SendMessageW(the_list, LB_GETITEMRECT, 1, (LPARAM)&ir);
        printf(" %ld %ld %ld %ld\n", ir.left, ir.top, ir.right, ir.bottom);
        SendMessageW(the_combo, CB_SHOWDROPDOWN, FALSE, 0);
    }
    DestroyWindow(the_combo);
    printf("  a LISTBOX, LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT, 150 x 100, four items:\n");
    combo_on = 1;
    HWND lb = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT, 200, 10, 150, 100, top, (HMENU)41, GetModuleHandleW(0), 0);
    for (int i = 0; i < 4; i++)
        SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"x");
    combo_on = 0;
    printf("   LB_GETITEMHEIGHT");
    for (int i = 0; i < 4; i++)
        printf(" %d %d", i, (int)SendMessageW(lb, LB_GETITEMHEIGHT, i, 0));
    printf("; LB_GETITEMRECT");
    for (int i = 0; i < 4; i++) {
        RECT ir;
        SendMessageW(lb, LB_GETITEMRECT, i, (LPARAM)&ir);
        printf(" %d: %ld %ld %ld %ld", i, ir.left, ir.top, ir.right, ir.bottom);
    }
    printf("\n");
    DestroyWindow(lb);
    vary = 0;
    DestroyWindow(top);
    top = 0;
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(400000);
    printf("(stopped by the watchdog after 400 s)\n");
    ExitProcess(3);
}

int main(int argc, char **argv) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    InitCommonControls();
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.hInstance = inst;
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    wc.lpfnWndProc = DefWindowProcW;
    wc.lpszClassName = L"Plain";
    RegisterClassW(&wc);
    wc.lpfnWndProc = logged;
    wc.lpszClassName = L"Logged";
    RegisterClassW(&wc);
    wc.lpfnWndProc = styled;
    wc.lpszClassName = L"Styled";
    RegisterClassW(&wc);
    wc.lpfnWndProc = owner_proc;
    wc.lpszClassName = L"Owner";
    RegisterClassW(&wc);
    SetWindowsHookExW(WH_CBT, cbt, 0, GetCurrentThreadId());
    printf("user940: pointer size %d, screen %d x %d\n", (int)sizeof(void *), GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    const char *only = argc > 1 ? argv[1] : 0;
    if (!only || !strcmp(only, "capture"))
        capture();
    if (!only || !strcmp(only, "sizes"))
        sizes();
    if (!only || !strcmp(only, "styles"))
        styles();
    if (!only || !strcmp(only, "combo"))
        combos();
    if (only && !strcmp(only, "994"))
        loops994();
    if (only && (!strcmp(only, "994") || !strcmp(only, "995")))
        combos995();
    printf("done\n");
    return 0;
}
