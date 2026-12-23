/* What Windows' MDI does (#1057): the MDICLIENT window class, children
 * made by WM_MDICREATE, CreateMDIWindow and CreateWindowEx with
 * WS_EX_MDICHILD, where CW_USEDEFAULT puts them, their ids, which
 * messages each window gets (and in which order, with which parameters)
 * when a child is made, activated, maximized, restored, minimized and
 * destroyed, what tile, cascade and icon arrange do, the frame's title
 * and menu bar while a child is maximized, the Window menu's list of
 * children and TranslateMDISysAccel.
 *
 *   cl /nologo /W3 /MT mdi1057.c user32.lib gdi32.lib
 *   mdi1057.exe > mdi1057.txt
 *
 * No manifest. Each step prints its name, then every message the frame,
 * the MDICLIENT (subclassed) and the children got during it, nested
 * calls indented by depth ("msg D WINDOW MESSAGE wParam lParam"; windows
 * by name, painting, hit tests, cursors, IME and accessibility messages
 * left out), then what it left: each child's rectangle in the MDICLIENT,
 * style, id, WM_MDIGETACTIVE, the focus, the frame's title, the frame's
 * menu bar and the Window menu. */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

static HINSTANCE inst;
static HWND frame, client, other;
static HMENU bar, window_menu;
static WNDPROC client_old;
static int depth, logging;

#define MAX_CHILDREN 16
static HWND children[MAX_CHILDREN];
static HWND edits[MAX_CHILDREN];
static int child_count;
/* Rounds c and d (#1556, #1558): the system menus, top-level windows. */
static HMENU frame_sys, file_menu;
static HMENU sysmenus[MAX_CHILDREN];
#define MAX_TOPS 12
static HWND tops[MAX_TOPS];
static int top_count;
static void round_c(void);
static void round_d(void);

static void spin(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            if (!client || !TranslateMDISysAccel(client, &msg)) {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if ((int)(end - GetTickCount()) <= 0)
            break;
        Sleep(5);
    }
}

static const char *name_of(HWND h, char *buf) {
    if (!h)
        return "0";
    if (h == frame)
        return "frame";
    if (h == client)
        return "client";
    if (h == other)
        return "other";
    for (int i = 0; i < child_count; i++) {
        if (h == children[i]) {
            sprintf(buf, "child%c", 'A' + i);
            return buf;
        }
        if (h == edits[i]) {
            sprintf(buf, "edit%c", 'A' + i);
            return buf;
        }
    }
    for (int i = 0; i < top_count; i++) {
        if (h == tops[i]) {
            sprintf(buf, "T%d", i + 1);
            return buf;
        }
    }
    wchar_t cls[64];
    GetClassNameW(h, cls, 64);
    sprintf(buf, "?%ls", cls);
    return buf;
}

static int noise(UINT m) {
    switch (m) {
    case WM_PAINT: case WM_NCPAINT: case WM_ERASEBKGND: case WM_GETICON: case WM_NCHITTEST:
    case WM_SETCURSOR: case WM_MOUSEMOVE: case WM_NCMOUSEMOVE: case WM_GETOBJECT: case WM_SYNCPAINT:
    case WM_GETTEXT: case WM_GETTEXTLENGTH: case WM_TIMER: case WM_CTLCOLOREDIT: case WM_CTLCOLORSTATIC:
    case WM_NCMOUSELEAVE: case WM_MOUSELEAVE: case WM_ENTERIDLE: case WM_PRINTCLIENT: case 0x0090:
    case 0x0091: case 0x0092: case 0x0093: case 0x0094: case 0x00AE: case 0x00AF: case 0x031E: case 0x031F:
    case 0x0320: case WM_GETDLGCODE: case WM_INPUTLANGCHANGE: case WM_QUERYUISTATE: case WM_UPDATEUISTATE:
    case WM_CHANGEUISTATE:
        return 1;
    }
    return (m >= 0x0281 && m <= 0x0291) || (m >= 0x010D && m <= 0x010F) || m == 0x0118 || m >= 0xC000;
}

static const char *msg_name(UINT m) {
    static char buf[16];
    switch (m) {
#define N(x) case x: return #x;
        N(WM_CREATE) N(WM_DESTROY) N(WM_MOVE) N(WM_SIZE) N(WM_ACTIVATE) N(WM_SETFOCUS) N(WM_KILLFOCUS)
        N(WM_ENABLE) N(WM_SETTEXT) N(WM_CLOSE) N(WM_SHOWWINDOW) N(WM_ACTIVATEAPP) N(WM_CHILDACTIVATE)
        N(WM_GETMINMAXINFO) N(WM_WINDOWPOSCHANGING) N(WM_WINDOWPOSCHANGED) N(WM_NCCREATE) N(WM_NCDESTROY)
        N(WM_NCCALCSIZE) N(WM_NCACTIVATE) N(WM_KEYDOWN) N(WM_KEYUP) N(WM_CHAR) N(WM_SYSKEYDOWN) N(WM_SYSKEYUP)
        N(WM_SYSCHAR) N(WM_INITMENU) N(WM_INITMENUPOPUP) N(WM_MENUSELECT) N(WM_MENUCHAR) N(WM_COMMAND)
        N(WM_SYSCOMMAND) N(WM_PARENTNOTIFY) N(WM_MDICREATE) N(WM_MDIDESTROY) N(WM_MDIACTIVATE)
        N(WM_MDIRESTORE) N(WM_MDINEXT) N(WM_MDIMAXIMIZE) N(WM_MDITILE) N(WM_MDICASCADE) N(WM_MDIICONARRANGE)
        N(WM_MDIGETACTIVE) N(WM_MDISETMENU) N(WM_MDIREFRESHMENU) N(WM_MOUSEACTIVATE) N(WM_LBUTTONDOWN)
        N(WM_LBUTTONUP) N(WM_NCLBUTTONDOWN) N(WM_NCLBUTTONUP) N(WM_STYLECHANGING) N(WM_STYLECHANGED)
        N(WM_QUERYOPEN) N(WM_CAPTURECHANGED) N(WM_ENTERSIZEMOVE) N(WM_EXITSIZEMOVE) N(WM_CANCELMODE)
        N(WM_SETREDRAW) N(WM_SETFONT) N(WM_SETICON) N(WM_QUERYENDSESSION) N(WM_CONTEXTMENU) N(WM_ENTERMENULOOP)
        N(WM_EXITMENULOOP) N(WM_UNINITMENUPOPUP) N(WM_NOTIFYFORMAT) N(WM_NCLBUTTONDBLCLK) N(WM_DWMNCRENDERINGCHANGED)
        N(WM_NEXTMENU)
#undef N
    }
    sprintf(buf, "0x%04X", m);
    return buf;
}

/* A menu by name: the frame's bar, File, Window, the frame's and the
 * children's system menus; others by their item count and first id. */
static const char *menu_name(HMENU m, char *buf) {
    if (!m)
        return "0";
    if (m == bar)
        return "bar";
    if (m == file_menu)
        return "file";
    if (m == window_menu)
        return "window";
    if (frame_sys && m == frame_sys)
        return "framesys";
    for (int i = 0; i < child_count; i++) {
        if (sysmenus[i] && m == sysmenus[i]) {
            sprintf(buf, "sys%c", 'A' + i);
            return buf;
        }
    }
    if (!IsMenu(m))
        return "?notmenu";
    sprintf(buf, "?menu%d/%04X", GetMenuItemCount(m), GetMenuItemID(m, 0));
    return buf;
}

static void log_msg(HWND h, UINT m, WPARAM wp, LPARAM lp) {
    if (!logging || noise(m))
        return;
    char a[64], b[64], c[64];
    printf("  msg %d %s %s", depth, name_of(h, a), msg_name(m));
    switch (m) {
    case WM_MENUSELECT:
        printf(" %04X %04X %s", LOWORD(wp), HIWORD(wp), menu_name((HMENU)lp, b));
        break;
    case WM_INITMENU: case WM_UNINITMENUPOPUP:
        printf(" %s", menu_name((HMENU)wp, b));
        break;
    case WM_INITMENUPOPUP:
        printf(" %s %d %d", menu_name((HMENU)wp, b), LOWORD(lp), HIWORD(lp));
        break;
    case WM_MENUCHAR:
        printf(" %04X %04X %s", LOWORD(wp), HIWORD(wp), menu_name((HMENU)lp, b));
        break;
    case WM_NEXTMENU: {
        MDINEXTMENU *n = (MDINEXTMENU *)lp;
        printf(" %Ix in %s", (size_t)wp, menu_name(n->hmenuIn, b));
        break;
    }
    case WM_ENTERMENULOOP: case WM_EXITMENULOOP: case WM_CHAR: case WM_SYSCHAR: case WM_SYSKEYUP:
        printf(" %Ix %Ix", (size_t)wp, (size_t)lp);
        break;
    case WM_MDIACTIVATE:
        if (h == client)
            printf(" %s %Ix", name_of((HWND)wp, b), (size_t)lp);
        else
            printf(" %s %s", name_of((HWND)wp, b), name_of((HWND)lp, c));
        break;
    case WM_SETFOCUS: case WM_KILLFOCUS: case WM_MDIDESTROY: case WM_MDIRESTORE: case WM_MDIMAXIMIZE:
        printf(" %s", name_of((HWND)wp, b));
        break;
    case WM_MDINEXT:
        printf(" %s %Ix", name_of((HWND)wp, b), (size_t)lp);
        break;
    case WM_ACTIVATE:
        printf(" %Ix %s", (size_t)wp, name_of((HWND)lp, b));
        break;
    case WM_NCACTIVATE:
        printf(" %Ix", (size_t)wp);
        break;
    case WM_WINDOWPOSCHANGING: case WM_WINDOWPOSCHANGED: {
        WINDOWPOS *p = (WINDOWPOS *)lp;
        printf(" %d,%d %dx%d flags %04X", p->x, p->y, p->cx, p->cy, p->flags);
        break;
    }
    case WM_SIZE: case WM_MOVE:
        printf(" %Ix %d,%d", (size_t)wp, (short)LOWORD(lp), (short)HIWORD(lp));
        break;
    case WM_SETTEXT:
        printf(" \"%ls\"", lp ? (const wchar_t *)lp : L"(null)");
        break;
    case WM_NCCREATE: case WM_CREATE: {
        CREATESTRUCTW *cs = (CREATESTRUCTW *)lp;
        printf(" %d,%d %dx%d style %08lX ex %08lX", cs->x, cs->y, cs->cx, cs->cy, cs->style, cs->dwExStyle);
        if (cs->dwExStyle & WS_EX_MDICHILD && cs->lpCreateParams) {
            MDICREATESTRUCTW *mc = (MDICREATESTRUCTW *)cs->lpCreateParams;
            printf(" mdics \"%ls\" %d,%d %dx%d style %08lX lparam %Ix", mc->szTitle, mc->x, mc->y, mc->cx, mc->cy, mc->style, (size_t)mc->lParam);
        }
        break;
    }
    case WM_PARENTNOTIFY:
        printf(" %04X %s", LOWORD(wp), LOWORD(wp) == WM_CREATE || LOWORD(wp) == WM_DESTROY ? name_of((HWND)lp, b) : "");
        break;
    case WM_STYLECHANGING: case WM_STYLECHANGED: {
        STYLESTRUCT *s = (STYLESTRUCT *)lp;
        printf(" %Id %08lX %08lX", (ptrdiff_t)wp, s->styleOld, s->styleNew);
        break;
    }
    case WM_SHOWWINDOW: case WM_SYSCOMMAND: case WM_COMMAND: case WM_KEYDOWN: case WM_SYSKEYDOWN:
    case WM_KEYUP: case WM_CHILDACTIVATE: case WM_ACTIVATEAPP: case WM_MDITILE: case WM_MDICASCADE:
        printf(" %Ix %Ix", (size_t)wp, (size_t)(m == WM_ACTIVATEAPP ? 0 : lp));
        break;
    case WM_MOUSEACTIVATE:
        printf(" %s %08Ix", name_of((HWND)wp, b), (size_t)lp);
        break;
    case WM_GETMINMAXINFO: {
        MINMAXINFO *i = (MINMAXINFO *)lp;
        printf(" max %ldx%ld at %ld,%ld track %ldx%ld to %ldx%ld", i->ptMaxSize.x, i->ptMaxSize.y, i->ptMaxPosition.x, i->ptMaxPosition.y,
               i->ptMinTrackSize.x, i->ptMinTrackSize.y, i->ptMaxTrackSize.x, i->ptMaxTrackSize.y);
        break;
    }
    case WM_NCCALCSIZE:
        printf(" %Ix", (size_t)wp);
        break;
    }
    printf("\n");
}

static void log_result(HWND h, UINT m, LRESULT r, LPARAM lp) {
    char a[64];
    if (!logging || noise(m))
        return;
    if (m == WM_NEXTMENU) {
        MDINEXTMENU *n = (MDINEXTMENU *)lp;
        char b[64], c[64];
        printf("  ret %d %s %s %Ix next %s %s\n", depth, name_of(h, a), msg_name(m), (size_t)r, menu_name(n->hmenuNext, b), name_of(n->hwndNext, c));
    } else if (m == WM_GETMINMAXINFO) {
        MINMAXINFO *i = (MINMAXINFO *)lp;
        printf("  ret %d %s %s max %ldx%ld at %ld,%ld track %ldx%ld to %ldx%ld\n", depth, name_of(h, a), msg_name(m), i->ptMaxSize.x, i->ptMaxSize.y,
               i->ptMaxPosition.x, i->ptMaxPosition.y, i->ptMinTrackSize.x, i->ptMinTrackSize.y, i->ptMaxTrackSize.x, i->ptMaxTrackSize.y);
    } else if (m == WM_MDIACTIVATE || m == WM_NCACTIVATE || m == WM_MDIGETACTIVE || m == WM_SYSCOMMAND || m == WM_MENUCHAR
               || m == WM_MOUSEACTIVATE || m == WM_MDISETMENU || m == WM_MDITILE || m == WM_MDICASCADE || m == WM_CHILDACTIVATE
               || m == WM_MDIICONARRANGE || m == WM_MDIREFRESHMENU) {
        printf("  ret %d %s %s %Ix\n", depth, name_of(h, a), msg_name(m), (size_t)r);
    }
}

static LRESULT CALLBACK frame_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    log_msg(hwnd, msg, wp, lp);
    depth++;
    LRESULT r;
    if (msg == WM_CREATE) {
        frame = hwnd;
        CLIENTCREATESTRUCT ccs = {window_menu, 0xFF00};
        client = CreateWindowExW(WS_EX_CLIENTEDGE, L"MDICLIENT", 0, WS_CHILD | WS_CLIPCHILDREN | WS_VISIBLE, 0, 0, 0, 0, hwnd, (HMENU)0xCAC, inst, &ccs);
        r = 0;
    } else {
        r = DefFrameProcW(hwnd, client, msg, wp, lp);
    }
    depth--;
    log_result(hwnd, msg, r, lp);
    return r;
}

static LRESULT CALLBACK client_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    log_msg(hwnd, msg, wp, lp);
    depth++;
    LRESULT r = CallWindowProcW(client_old, hwnd, msg, wp, lp);
    depth--;
    log_result(hwnd, msg, r, lp);
    return r;
}

static LRESULT CALLBACK child_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NCCREATE && child_count < MAX_CHILDREN && !(child_count && children[child_count - 1] == hwnd))
        children[child_count++] = hwnd;
    log_msg(hwnd, msg, wp, lp);
    depth++;
    LRESULT r;
    if (msg == WM_CREATE) {
        int i = child_count - 1;
        edits[i] = CreateWindowExW(0, L"EDIT", L"", WS_CHILD | WS_VISIBLE | WS_BORDER, 4, 4, 60, 20, hwnd, (HMENU)7, inst, 0);
        r = 0;
    } else {
        r = DefMDIChildProcW(hwnd, msg, wp, lp);
    }
    depth--;
    log_result(hwnd, msg, r, lp);
    return r;
}

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    log_msg(hwnd, msg, wp, lp);
    depth++;
    LRESULT r = DefWindowProcW(hwnd, msg, wp, lp);
    depth--;
    log_result(hwnd, msg, r, lp);
    return r;
}

static LRESULT CALLBACK other_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void print_menu(const char *what, HMENU m) {
    int n = GetMenuItemCount(m);
    printf("  %s: %d items\n", what, n);
    for (int i = 0; i < n; i++) {
        wchar_t text[128] = {0};
        MENUITEMINFOW mi;
        memset(&mi, 0, sizeof mi);
        mi.cbSize = sizeof mi;
        mi.fMask = MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_STRING | MIIM_BITMAP | MIIM_SUBMENU | MIIM_DATA;
        mi.dwTypeData = text;
        mi.cch = 128;
        GetMenuItemInfoW(m, i, TRUE, &mi);
        char b[64];
        printf("   %d: type %04X state %04X id %04X bitmap %Ix sub %s data %s \"%ls\"\n", i, mi.fType, mi.fState, mi.wID, (size_t)mi.hbmpItem,
               mi.hSubMenu ? (mi.hSubMenu == window_menu ? "window" : "yes") : "no",
               mi.dwItemData ? name_of((HWND)mi.dwItemData, b) : "0", text);
    }
}

static void state(const char *step) {
    char a[64], b[64];
    logging = 0;
    printf(" after %s:\n", step);
    for (int i = 0; i < child_count; i++) {
        HWND c = children[i];
        if (!IsWindow(c))
            continue;
        RECT r, cr;
        GetWindowRect(c, &r);
        MapWindowPoints(0, client, (POINT *)&r, 2);
        GetClientRect(c, &cr);
        wchar_t title[128];
        GetWindowTextW(c, title, 128);
        printf("  %s: %ld,%ld %ldx%ld client %ldx%ld style %08lX ex %08lX id %04IX visible %d \"%ls\"\n", name_of(c, a), r.left, r.top, r.right - r.left, r.bottom - r.top,
               cr.right, cr.bottom, GetWindowLongW(c, GWL_STYLE), GetWindowLongW(c, GWL_EXSTYLE), (size_t)GetWindowLongPtrW(c, GWLP_ID), IsWindowVisible(c), title);
    }
    BOOL maxed = 0;
    HWND active = (HWND)SendMessageW(client, WM_MDIGETACTIVE, 0, (LPARAM)&maxed);
    wchar_t title[256];
    GetWindowTextW(frame, title, 256);
    printf("  active %s maximized %d focus %s foreground %s frame \"%ls\"\n", name_of(active, a), maxed, name_of(GetFocus(), b), GetForegroundWindow() == frame ? "frame" : "not", title);
    RECT cr;
    GetWindowRect(client, &cr);
    MapWindowPoints(0, frame, (POINT *)&cr, 2);
    POINT o = {0, 0};
    ClientToScreen(frame, &o);
    OffsetRect(&cr, 0, 0);
    RECT fc;
    GetClientRect(frame, &fc);
    RECT ccl;
    GetClientRect(client, &ccl);
    RECT wr;
    GetWindowRect(client, &wr);
    POINT tl = {wr.left, wr.top};
    ScreenToClient(frame, &tl);
    printf("  client at %ld,%ld %ldx%ld client area %ldx%ld style %08lX frame client %ldx%ld\n", tl.x, tl.y, wr.right - wr.left, wr.bottom - wr.top, ccl.right, ccl.bottom,
           GetWindowLongW(client, GWL_STYLE), fc.right, fc.bottom);
    print_menu("bar", GetMenu(frame));
    print_menu("window menu", window_menu);
    logging = 1;
}

static void step(const char *what) {
    printf("step %s\n", what);
    logging = 1;
}

static HWND create_by_message(const wchar_t *title, int x, int y, int cx, int cy, DWORD style, LPARAM lp) {
    MDICREATESTRUCTW mc = {L"Mdi1057Child", title, inst, x, y, cx, cy, style, lp};
    return (HWND)SendMessageW(client, WM_MDICREATE, 0, (LPARAM)&mc);
}

static void click(HWND h, int x, int y) {
    POINT p = {x, y};
    ClientToScreen(h, &p);
    SetCursorPos(p.x, p.y);
    INPUT in[2];
    memset(in, 0, sizeof in);
    in[0].type = in[1].type = INPUT_MOUSE;
    in[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(2, in, sizeof in[0]);
    spin(200);
}

static void accel(const char *what, UINT msg, UINT vk, int ctrl, int shift) {
    BYTE keys[256];
    GetKeyboardState(keys);
    keys[VK_CONTROL] = ctrl ? 0x80 : 0;
    keys[VK_SHIFT] = shift ? 0x80 : 0;
    SetKeyboardState(keys);
    char s[128];
    sprintf(s, "TranslateMDISysAccel %s", what);
    step(s);
    HWND active = (HWND)SendMessageW(client, WM_MDIGETACTIVE, 0, 0);
    MSG m = {GetFocus() ? GetFocus() : active, msg, vk, 0x00010001};
    BOOL r = TranslateMDISysAccel(client, &m);
    printf("  returned %d\n", r);
    spin(150);
    keys[VK_CONTROL] = keys[VK_SHIFT] = 0;
    SetKeyboardState(keys);
    state(s);
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(120000);
    printf("watchdog\n");
    ExitProcess(3);
}

/* Round b (`mdi1057.exe b`): clicks on inactive children, a maximized
 * child's titles, commands to the frame, WM_MDISETMENU and
 * WM_MDIREFRESHMENU, the frame resized, activation while the frame is
 * inactive, a child destroyed by DestroyWindow. */
static void round_b(void) {
    HWND a = create_by_message(L"A", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    HWND b = create_by_message(L"B", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    HWND c = create_by_message(L"C", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    spin(100);
    state("three children");

    step("click A's client area (5,100), C active");
    click(a, 5, 100);
    state("click A's client area");

    step("click B's client area at 200,240 of the MDICLIENT, under A");
    click(client, 200, 240);
    state("click B's client area");

    step("click C's edit");
    click(edits[2], 5, 5);
    state("click C's edit");

    step("WM_MDIMAXIMIZE B");
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)b, 0);
    spin(100);
    state("WM_MDIMAXIMIZE B");

    step("SetWindowText B \"B2\" while maximized");
    SetWindowTextW(b, L"B2");
    spin(50);
    state("SetWindowText B maximized");

    step("SetWindowText frame \"New\" while maximized");
    SetWindowTextW(frame, L"New");
    spin(50);
    state("SetWindowText frame maximized");

    step("WM_COMMAND SC_NEXTWINDOW to the frame");
    SendMessageW(frame, WM_COMMAND, SC_NEXTWINDOW, 0);
    spin(100);
    state("WM_COMMAND SC_NEXTWINDOW");

    step("WM_COMMAND SC_RESTORE to the frame");
    SendMessageW(frame, WM_COMMAND, SC_RESTORE, 0);
    spin(100);
    state("WM_COMMAND SC_RESTORE");

    step("SetWindowText frame \"Frame\"");
    SetWindowTextW(frame, L"Frame");
    spin(50);

    step("WM_COMMAND 100 to the frame");
    SendMessageW(frame, WM_COMMAND, 100, 0);
    spin(50);

    step("WM_SYSCOMMAND SC_MAXIMIZE to the frame");
    SendMessageW(frame, WM_SYSCOMMAND, SC_MAXIMIZE, 0);
    spin(150);
    state("frame maximized");
    SendMessageW(frame, WM_SYSCOMMAND, SC_RESTORE, 0);
    spin(150);

    step("SetWindowPos frame 500x300");
    SetWindowPos(frame, 0, 0, 0, 500, 300, SWP_NOMOVE | SWP_NOZORDER);
    spin(100);
    state("frame 500x300");

    step("SetFocus client");
    SetFocus(client);
    spin(50);
    state("SetFocus client");

    step("another window, then WM_MDIACTIVATE A");
    other = CreateWindowExW(0, L"Mdi1057Other", L"Other", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 750, 100, 200, 200, 0, 0, inst, 0);
    SetForegroundWindow(other);
    spin(200);
    SendMessageW(client, WM_MDIACTIVATE, (WPARAM)a, 0);
    spin(100);
    state("WM_MDIACTIVATE A, frame inactive");
    step("the frame again");
    SetForegroundWindow(frame);
    spin(200);
    state("the frame again");

    HMENU bar2 = CreateMenu();
    HMENU win2 = CreatePopupMenu();
    AppendMenuW(win2, MF_STRING, 200, L"&Arrange");
    AppendMenuW(bar2, MF_POPUP, (UINT_PTR)win2, L"&Windows");
    step("WM_MDISETMENU bar2 win2");
    HMENU old = (HMENU)SendMessageW(client, WM_MDISETMENU, (WPARAM)bar2, (LPARAM)win2);
    printf("  returned %s, GetMenu %s\n", old == bar ? "bar" : old ? "other" : "0", GetMenu(frame) == bar2 ? "bar2" : GetMenu(frame) == bar ? "bar" : "other");
    DrawMenuBar(frame);
    spin(100);
    state("WM_MDISETMENU");
    print_menu("new window menu", win2);

    step("WM_MDIREFRESHMENU");
    old = (HMENU)SendMessageW(client, WM_MDIREFRESHMENU, 0, 0);
    printf("  returned %s\n", old == bar2 ? "bar2" : old == bar ? "bar" : old ? "other" : "0");
    print_menu("new window menu", win2);

    step("WM_MDISETMENU 0 window_menu");
    old = (HMENU)SendMessageW(client, WM_MDISETMENU, 0, (LPARAM)window_menu);
    printf("  returned %s, GetMenu %s\n", old == bar2 ? "bar2" : old == bar ? "bar" : old ? "other" : "0", GetMenu(frame) == bar2 ? "bar2" : GetMenu(frame) == bar ? "bar" : "other");
    print_menu("old window menu", window_menu);
    print_menu("win2", win2);

    step("WM_MDIMAXIMIZE C, then WM_MDISETMENU bar win2");
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)c, 0);
    spin(100);
    old = (HMENU)SendMessageW(client, WM_MDISETMENU, (WPARAM)bar, (LPARAM)win2);
    printf("  returned %s, GetMenu %s\n", old == bar2 ? "bar2" : old == bar ? "bar" : old ? "other" : "0", GetMenu(frame) == bar2 ? "bar2" : GetMenu(frame) == bar ? "bar" : "other");
    spin(100);
    state("WM_MDISETMENU while maximized");
    print_menu("bar2", bar2);

    step("DestroyWindow C (maximized, active)");
    DestroyWindow(c);
    spin(100);
    state("DestroyWindow C");

    step("DestroyWindow frame");
    DestroyWindow(frame);
    spin(100);
    logging = 0;
    DestroyWindow(other);
    printf("done\n");
}

int main(int argc, char **argv) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    inst = GetModuleHandleW(0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.hInstance = inst;
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    wc.lpfnWndProc = frame_proc;
    wc.lpszClassName = L"Mdi1057Frame";
    wc.hbrBackground = (HBRUSH)(COLOR_APPWORKSPACE + 1);
    RegisterClassW(&wc);
    wc.lpfnWndProc = child_proc;
    wc.lpszClassName = L"Mdi1057Child";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.hIcon = LoadIcon(0, IDI_APPLICATION);
    RegisterClassW(&wc);
    wc.lpfnWndProc = other_proc;
    wc.lpszClassName = L"Mdi1057Other";
    RegisterClassW(&wc);
    wc.lpfnWndProc = top_proc;
    wc.lpszClassName = L"Mdi1057Top";
    RegisterClassW(&wc);

    WNDCLASSW mc;
    BOOL got = GetClassInfoW(0, L"MDICLIENT", &mc);
    printf("MDICLIENT class: found %d style %08X background %Ix cbWndExtra %d icon %Ix cursor %s\n", got, mc.style, (size_t)mc.hbrBackground, mc.cbWndExtra,
           (size_t)mc.hIcon, mc.hCursor == LoadCursor(0, IDC_ARROW) ? "arrow" : "other");
    printf("COLOR_APPWORKSPACE+1 = %d, sysmetrics cxframe %d cyframe %d cycaption %d cxsize %d cysize %d cxmenusize %d cymenusize %d cymenu %d cxicon %d cxminimized %d cyminimized %d cxminspacing %d cyminspacing %d arrange %d padded %d\n",
           COLOR_APPWORKSPACE + 1, GetSystemMetrics(SM_CXFRAME), GetSystemMetrics(SM_CYFRAME), GetSystemMetrics(SM_CYCAPTION), GetSystemMetrics(SM_CXSIZE),
           GetSystemMetrics(SM_CYSIZE), GetSystemMetrics(SM_CXMENUSIZE), GetSystemMetrics(SM_CYMENUSIZE), GetSystemMetrics(SM_CYMENU), GetSystemMetrics(SM_CXICON),
           GetSystemMetrics(SM_CXMINIMIZED), GetSystemMetrics(SM_CYMINIMIZED), GetSystemMetrics(SM_CXMINSPACING), GetSystemMetrics(SM_CYMINSPACING),
           GetSystemMetrics(SM_ARRANGE), GetSystemMetrics(SM_CXPADDEDBORDER));

    bar = CreateMenu();
    HMENU file = CreatePopupMenu();
    AppendMenuW(file, MF_STRING, 10, L"&New");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)file, L"&File");
    file_menu = file;
    window_menu = CreatePopupMenu();
    AppendMenuW(window_menu, MF_STRING, 100, L"&Tile");
    AppendMenuW(window_menu, MF_STRING, 101, L"&Cascade");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)window_menu, L"&Window");

    logging = 1;
    step("create the frame");
    HWND f = CreateWindowExW(0, L"Mdi1057Frame", L"Frame", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 100, 100, 600, 400, 0, bar, inst, 0);
    logging = 0;
    client_old = (WNDPROC)SetWindowLongPtrW(client, GWLP_WNDPROC, (LONG_PTR)client_proc);
    printf("  frame %d client %d, the client's id %04IX ex %08lX\n", f == frame, client != 0, (size_t)GetWindowLongPtrW(client, GWLP_ID), GetWindowLongW(client, GWL_EXSTYLE));
    step("show the frame");
    ShowWindow(frame, SW_SHOW);
    SetForegroundWindow(frame);
    spin(300);
    state("show the frame");
    if (argc > 1 && !strcmp(argv[1], "b")) {
        round_b();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "c")) {
        round_c();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "d")) {
        round_d();
        return 0;
    }

    step("WM_MDICREATE A, CW_USEDEFAULT, style 0, lParam 1234");
    HWND a = create_by_message(L"A", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0x1234);
    printf("  returned %s\n", a == children[0] ? "childA" : "?");
    spin(150);
    state("WM_MDICREATE A");

    step("CreateMDIWindow B, CW_USEDEFAULT, style 0, lParam 5678");
    HWND b = CreateMDIWindowW(L"Mdi1057Child", L"B", 0, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, client, inst, 0x5678);
    printf("  returned %s\n", b == children[1] ? "childB" : "?");
    spin(150);
    state("CreateMDIWindow B");

    step("CreateWindowEx WS_EX_MDICHILD C, CW_USEDEFAULT, lpParam 9abc");
    HWND c = CreateWindowExW(WS_EX_MDICHILD, L"Mdi1057Child", L"C", WS_CHILD | WS_VISIBLE | WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, client, 0, inst, (void *)0x9abc);
    printf("  returned %s\n", c == children[2] ? "childC" : "?");
    spin(150);
    state("CreateWindowEx C");

    step("WM_MDIACTIVATE A");
    SendMessageW(client, WM_MDIACTIVATE, (WPARAM)a, 0);
    spin(100);
    state("WM_MDIACTIVATE A");

    step("SetFocus editA");
    SetFocus(edits[0]);
    spin(50);
    state("SetFocus editA");

    step("WM_MDINEXT 0 0");
    SendMessageW(client, WM_MDINEXT, 0, 0);
    spin(100);
    state("WM_MDINEXT 0 0");

    step("WM_MDINEXT 0 1");
    SendMessageW(client, WM_MDINEXT, 0, 1);
    spin(100);
    state("WM_MDINEXT 0 1");

    step("WM_MDINEXT B 0");
    SendMessageW(client, WM_MDINEXT, (WPARAM)b, 0);
    spin(100);
    state("WM_MDINEXT B 0");

    step("click B's client area");
    click(b, 100, 40);
    state("click B");

    step("another top-level window is activated");
    other = CreateWindowExW(0, L"Mdi1057Other", L"Other", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 750, 100, 200, 200, 0, 0, inst, 0);
    SetForegroundWindow(other);
    spin(200);
    state("another window active");

    step("the frame is activated again");
    SetForegroundWindow(frame);
    spin(200);
    state("the frame again");

    step("SetFocus frame");
    SetFocus(frame);
    spin(50);
    state("SetFocus frame");

    accel("Ctrl+F6 WM_KEYDOWN", WM_KEYDOWN, VK_F6, 1, 0);
    accel("Ctrl+Shift+F6 WM_KEYDOWN", WM_KEYDOWN, VK_F6, 1, 1);
    accel("Ctrl+Tab WM_KEYDOWN", WM_KEYDOWN, VK_TAB, 1, 0);
    accel("F6 without Ctrl", WM_KEYDOWN, VK_F6, 0, 0);
    accel("Ctrl+F6 WM_KEYUP", WM_KEYUP, VK_F6, 1, 0);
    accel("Ctrl+F6 WM_SYSKEYDOWN", WM_SYSKEYDOWN, VK_F6, 1, 0);

    step("WM_MDIMAXIMIZE B");
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)b, 0);
    spin(150);
    state("WM_MDIMAXIMIZE B");

    step("WM_MDINEXT 0 0 while maximized");
    SendMessageW(client, WM_MDINEXT, 0, 0);
    spin(150);
    state("WM_MDINEXT while maximized");

    step("WM_MDICREATE D while maximized");
    HWND d = create_by_message(L"D", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    spin(150);
    state("WM_MDICREATE D while maximized");

    step("SetWindowText D \"D2\"");
    SetWindowTextW(d, L"D2");
    spin(50);
    state("SetWindowText D");

    step("SetWindowText frame \"New frame\"");
    SetWindowTextW(frame, L"New frame");
    spin(50);
    state("SetWindowText frame");

    step("WM_MDIRESTORE D");
    SendMessageW(client, WM_MDIRESTORE, (WPARAM)d, 0);
    spin(150);
    state("WM_MDIRESTORE D");

    step("SetWindowText frame \"Frame\"");
    SetWindowTextW(frame, L"Frame");
    spin(50);
    state("SetWindowText frame back");

    step("WM_SYSCOMMAND SC_MAXIMIZE A");
    SendMessageW(a, WM_SYSCOMMAND, SC_MAXIMIZE, 0);
    spin(150);
    state("SC_MAXIMIZE A");

    step("WM_SYSCOMMAND SC_RESTORE A");
    SendMessageW(a, WM_SYSCOMMAND, SC_RESTORE, 0);
    spin(150);
    state("SC_RESTORE A");

    step("ShowWindow A SW_MAXIMIZE");
    ShowWindow(a, SW_MAXIMIZE);
    spin(150);
    state("ShowWindow A SW_MAXIMIZE");

    step("ShowWindow A SW_RESTORE");
    ShowWindow(a, SW_RESTORE);
    spin(150);
    state("ShowWindow A SW_RESTORE");

    step("WM_MDITILE MDITILE_VERTICAL");
    printf("  returned %Id\n", (ptrdiff_t)SendMessageW(client, WM_MDITILE, MDITILE_VERTICAL, 0));
    spin(150);
    state("WM_MDITILE MDITILE_VERTICAL");

    step("WM_MDITILE MDITILE_HORIZONTAL");
    printf("  returned %Id\n", (ptrdiff_t)SendMessageW(client, WM_MDITILE, MDITILE_HORIZONTAL, 0));
    spin(150);
    state("WM_MDITILE MDITILE_HORIZONTAL");

    step("WM_MDICASCADE 0");
    printf("  returned %Id\n", (ptrdiff_t)SendMessageW(client, WM_MDICASCADE, 0, 0));
    spin(150);
    state("WM_MDICASCADE 0");

    EnableWindow(c, FALSE);
    step("WM_MDITILE MDITILE_VERTICAL | MDITILE_SKIPDISABLED, C disabled");
    printf("  returned %Id\n", (ptrdiff_t)SendMessageW(client, WM_MDITILE, MDITILE_VERTICAL | MDITILE_SKIPDISABLED, 0));
    spin(150);
    state("WM_MDITILE SKIPDISABLED");

    step("WM_MDICASCADE MDITILE_SKIPDISABLED, C disabled");
    printf("  returned %Id\n", (ptrdiff_t)SendMessageW(client, WM_MDICASCADE, MDITILE_SKIPDISABLED, 0));
    spin(150);
    state("WM_MDICASCADE SKIPDISABLED");
    EnableWindow(c, TRUE);

    step("WM_SYSCOMMAND SC_MINIMIZE C");
    SendMessageW(c, WM_SYSCOMMAND, SC_MINIMIZE, 0);
    spin(150);
    state("SC_MINIMIZE C");

    step("ShowWindow A SW_MINIMIZE");
    ShowWindow(a, SW_MINIMIZE);
    spin(150);
    state("ShowWindow A SW_MINIMIZE");

    step("SetWindowPos C 300,200");
    SetWindowPos(c, 0, 300, 200, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    spin(50);
    step("WM_MDIICONARRANGE");
    SendMessageW(client, WM_MDIICONARRANGE, 0, 0);
    spin(150);
    state("WM_MDIICONARRANGE");

    step("WM_MDITILE MDITILE_VERTICAL with two minimized");
    printf("  returned %Id\n", (ptrdiff_t)SendMessageW(client, WM_MDITILE, MDITILE_VERTICAL, 0));
    spin(150);
    state("WM_MDITILE with two minimized");

    step("WM_MDIRESTORE C");
    SendMessageW(client, WM_MDIRESTORE, (WPARAM)c, 0);
    spin(150);
    state("WM_MDIRESTORE C");

    step("WM_MDIMAXIMIZE C then WM_MDIACTIVATE A");
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)c, 0);
    spin(100);
    SendMessageW(client, WM_MDIACTIVATE, (WPARAM)a, 0);
    spin(150);
    state("WM_MDIACTIVATE A while C maximized");

    step("WM_MDIDESTROY the maximized active one");
    SendMessageW(client, WM_MDIDESTROY, (WPARAM)SendMessageW(client, WM_MDIGETACTIVE, 0, 0), 0);
    spin(150);
    state("WM_MDIDESTROY the maximized");

    step("WM_MDIRESTORE the active");
    SendMessageW(client, WM_MDIRESTORE, (WPARAM)SendMessageW(client, WM_MDIGETACTIVE, 0, 0), 0);
    spin(150);
    state("WM_MDIRESTORE the active");

    step("WM_CLOSE to the active");
    SendMessageW((HWND)SendMessageW(client, WM_MDIGETACTIVE, 0, 0), WM_CLOSE, 0, 0);
    spin(150);
    state("WM_CLOSE");

    accel("Ctrl+F4 WM_KEYDOWN", WM_KEYDOWN, VK_F4, 1, 0);

    step("WM_COMMAND idFirstChild to the frame");
    SendMessageW(frame, WM_COMMAND, 0xFF00, 0);
    spin(100);
    state("WM_COMMAND FF00");

    step("WM_MDICREATE E..O at 10,10 200x100");
    for (int i = 0; i < 11; i++) {
        wchar_t t[8];
        swprintf(t, 8, L"%c", 'E' + i);
        create_by_message(t, 10 + 5 * i, 10, 200, 100, 0, 0);
    }
    logging = 0;
    spin(150);
    state("eleven more");

    /* (idFirstChild + 9, "More Windows...", opens a modal dialog.) */
    step("WM_COMMAND idFirstChild+3 to the frame");
    SendMessageW(frame, WM_COMMAND, 0xFF03, 0);
    spin(100);
    state("WM_COMMAND FF03");


    step("DestroyWindow frame");
    DestroyWindow(frame);
    spin(100);
    logging = 0;
    DestroyWindow(other);
    printf("done\n");
    return 0;
}

/* ── Round c (`mdi1057.exe c`, #1556): the keyboard and the system
 * menus. Keys are typed by another thread (SendInput, 250 ms apart, each
 * printed as "key NAME" before it goes), while this one runs its
 * messages, menu loops included: Alt+- (Alt and the minus key), Alt+Space
 * and F10, then arrow keys along the menu bar, for a child that is not
 * maximized and one that is; WM_MENUCHAR and WM_NEXTMENU sent straight to
 * the frame and the child; a click on a maximized child's button in the
 * frame's bar. */

#define K_ALTDASH 0x1000
#define K_ALTSPACE 0x1001

typedef struct {
    const WORD *keys;
    int n;
} Script;

static const char *key_name(WORD k) {
    static char buf[16];
    switch (k) {
    case K_ALTDASH: return "Alt+-";
    case K_ALTSPACE: return "Alt+Space";
    case VK_LEFT: return "Left";
    case VK_RIGHT: return "Right";
    case VK_UP: return "Up";
    case VK_DOWN: return "Down";
    case VK_ESCAPE: return "Escape";
    case VK_RETURN: return "Enter";
    case VK_F10: return "F10";
    }
    sprintf(buf, "%c", (char)k);
    return buf;
}

static void send_key(WORD vk, int up) {
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
    SendInput(1, &in, sizeof in);
}

static DWORD WINAPI key_thread(void *p) {
    Script *s = (Script *)p;
    Sleep(250);
    for (int i = 0; i < s->n; i++) {
        WORD k = s->keys[i];
        printf("  key %s\n", key_name(k));
        if (k == K_ALTDASH || k == K_ALTSPACE) {
            WORD vk = k == K_ALTDASH ? VK_OEM_MINUS : VK_SPACE;
            send_key(VK_MENU, 0);
            send_key(vk, 0);
            send_key(vk, 1);
            send_key(VK_MENU, 1);
        } else {
            send_key(k, 0);
            send_key(k, 1);
        }
        Sleep(250);
    }
    return 0;
}

static void keys(const char *what, const WORD *k, int n) {
    step(what);
    Script s = {k, n};
    HANDLE t = CreateThread(0, 0, key_thread, &s, 0, 0);
    while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
        spin(20);
    CloseHandle(t);
    spin(300);
    state(what);
}

static void menuchar(const char *to, HWND h, WORD ch, WORD flags, HMENU m) {
    char b[64];
    LRESULT r = SendMessageW(h, WM_MENUCHAR, MAKEWPARAM(ch, flags), (LPARAM)m);
    logging = 0;
    printf("  WM_MENUCHAR to %s '%c' %04X %s: %08Ix\n", to, (char)ch, flags, menu_name(m, b), (size_t)r);
    logging = 1;
}

static void nextmenu(const char *to, HWND h, WPARAM vk, HMENU in) {
    char b[64], c[64], d[64];
    MDINEXTMENU n = {in, 0, 0};
    LRESULT r = SendMessageW(h, WM_NEXTMENU, vk, (LPARAM)&n);
    logging = 0;
    printf("  WM_NEXTMENU to %s %s in %s: %Ix next %s %s\n", to, vk == VK_LEFT ? "Left" : "Right", menu_name(in, b), (size_t)r, menu_name(n.hmenuNext, c), name_of(n.hwndNext, d));
    logging = 1;
}

static void direct(const char *what) {
    HWND active = (HWND)SendMessageW(client, WM_MDIGETACTIVE, 0, 0);
    char s[128];
    sprintf(s, "WM_MENUCHAR and WM_NEXTMENU %s", what);
    step(s);
    menuchar("frame", frame, '-', 0, bar);
    menuchar("frame", frame, '-', MF_POPUP, file_menu);
    menuchar("frame", frame, 'x', 0, bar);
    menuchar("frame", frame, ' ', 0, bar);
    menuchar("child", active, '-', 0, bar);
    menuchar("child", active, '-', MF_POPUP | MF_SYSMENU, sysmenus[2]);
    HMENU ins[] = {bar, frame_sys, sysmenus[2], file_menu, window_menu};
    for (int i = 0; i < 5; i++) {
        nextmenu("frame", frame, VK_LEFT, ins[i]);
        nextmenu("frame", frame, VK_RIGHT, ins[i]);
        nextmenu("child", active, VK_LEFT, ins[i]);
        nextmenu("child", active, VK_RIGHT, ins[i]);
    }
    logging = 0;
}

static void click_screen(int x, int y) {
    SetCursorPos(x, y);
    INPUT in[2];
    memset(in, 0, sizeof in);
    in[0].type = in[1].type = INPUT_MOUSE;
    in[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(2, in, sizeof in[0]);
    spin(300);
}

static void round_c(void) {
    create_by_message(L"A", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    create_by_message(L"B", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    HWND c = create_by_message(L"C", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    frame_sys = GetSystemMenu(frame, FALSE);
    for (int i = 0; i < child_count; i++)
        sysmenus[i] = GetSystemMenu(children[i], FALSE);
    spin(100);
    state("three children");
    print_menu("framesys", frame_sys);
    print_menu("sysC", sysmenus[2]);

    static const WORD k1[] = {K_ALTDASH, VK_RIGHT, VK_RIGHT, VK_LEFT, VK_LEFT, VK_LEFT, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE};
    keys("not maximized: Alt+-, Right, Right, Left, Left, Left, Escape x3", k1, 9);
    static const WORD k2[] = {K_ALTSPACE, VK_RIGHT, VK_LEFT, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE};
    keys("not maximized: Alt+Space, Right, Left, Escape x3", k2, 6);
    static const WORD k3[] = {VK_F10, VK_LEFT, VK_LEFT, VK_LEFT, VK_RIGHT, VK_RIGHT, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE};
    keys("not maximized: F10, Left, Left, Left, Right, Right, Escape x3", k3, 9);
    direct("not maximized");

    static const WORD k4[] = {K_ALTDASH, 'X'};
    keys("not maximized: Alt+-, x (Maximize)", k4, 2);

    static const WORD k5[] = {K_ALTDASH, VK_RIGHT, VK_RIGHT, VK_RIGHT, VK_LEFT, VK_LEFT, VK_LEFT, VK_LEFT, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE};
    keys("maximized: Alt+-, Right x3, Left x4, Escape x3", k5, 11);
    static const WORD k6[] = {K_ALTSPACE, VK_RIGHT, VK_LEFT, VK_LEFT, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE};
    keys("maximized: Alt+Space, Right, Left, Left, Escape x3", k6, 7);
    static const WORD k7[] = {VK_F10, VK_LEFT, VK_LEFT, VK_LEFT, VK_RIGHT, VK_RIGHT, VK_RIGHT, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE};
    keys("maximized: F10, Left x3, Right x3, Escape x3", k7, 10);
    static const WORD k8[] = {K_ALTDASH, VK_DOWN, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE};
    keys("maximized: Alt+-, Down, Escape x3", k8, 5);
    direct("maximized");

    static const WORD k9[] = {K_ALTDASH, 'R'};
    keys("maximized: Alt+-, r (Restore)", k9, 2);

    step("SetFocus editC, then Alt+-");
    SetFocus(edits[2]);
    spin(50);
    static const WORD k10[] = {K_ALTDASH, VK_ESCAPE, VK_ESCAPE};
    keys("editC focused: Alt+-, Escape x2", k10, 3);

    step("WM_MDIMAXIMIZE C");
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)c, 0);
    spin(150);
    state("WM_MDIMAXIMIZE C");
    int n = GetMenuItemCount(bar);
    RECT r;
    GetMenuItemRect(frame, bar, n - 2, &r);
    printf("  bar item %d at %ld,%ld %ldx%ld (screen)\n", n - 2, r.left, r.top, r.right - r.left, r.bottom - r.top);
    step("click the maximized child's restore button in the frame's bar");
    click_screen((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    state("click the restore button");

    step("WM_MDIMAXIMIZE C, click its system menu in the bar, Escape x2");
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)c, 0);
    spin(150);
    GetMenuItemRect(frame, bar, 0, &r);
    printf("  bar item 0 at %ld,%ld %ldx%ld (screen)\n", r.left, r.top, r.right - r.left, r.bottom - r.top);
    {
        static const WORD esc[] = {VK_ESCAPE, VK_ESCAPE};
        Script s = {esc, 2};
        HANDLE t = CreateThread(0, 0, key_thread, &s, 0, 0);
        click_screen((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
            spin(20);
        CloseHandle(t);
        spin(300);
    }
    state("click the system menu");

    step("DestroyWindow frame");
    DestroyWindow(frame);
    spin(100);
    logging = 0;
    printf("done\n");
}

/* ── Round d (`mdi1057.exe d`, #1558): TileWindows, CascadeWindows and
 * ArrangeIconicWindows (and TileChildWindows, CascadeChildWindows) for
 * the MDICLIENT and for top-level windows: what each returns, where each
 * window goes and what it is told. */

static void tops_state(const char *what) {
    logging = 0;
    char a[64];
    printf(" after %s:\n", what);
    for (int i = 0; i < top_count; i++) {
        HWND h = tops[i];
        RECT r;
        GetWindowRect(h, &r);
        printf("  %s: %ld,%ld %ldx%ld style %08lX ex %08lX visible %d iconic %d zoomed %d\n", name_of(h, a), r.left, r.top, r.right - r.left, r.bottom - r.top, GetWindowLongW(h, GWL_STYLE),
               GetWindowLongW(h, GWL_EXSTYLE), IsWindowVisible(h), IsIconic(h), IsZoomed(h));
    }
    printf("  z-order:");
    for (HWND h = GetTopWindow(0); h; h = GetWindow(h, GW_HWNDNEXT)) {
        for (int i = 0; i < top_count; i++)
            if (h == tops[i])
                printf(" %s", name_of(h, a));
        if (h == frame)
            printf(" frame");
    }
    printf("\n");
    logging = 1;
}

static HWND make_top(const wchar_t *title, DWORD style, DWORD ex, HWND owner, int x, int y) {
    HWND h = CreateWindowExW(ex, L"Mdi1057Top", title, style, x, y, 300, 200, owner, 0, inst, 0);
    tops[top_count++] = h;
    return h;
}

typedef WORD(WINAPI *ChildArrange)(HWND, UINT);

static void round_d(void) {
    HWND a = create_by_message(L"A", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    HWND b = create_by_message(L"B", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    HWND c = create_by_message(L"C", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    HWND d = create_by_message(L"D", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    spin(100);
    state("four children");
    RECT rc = {10, 20, 310, 220};
    HWND two[] = {d, b};

    step("TileWindows client MDITILE_VERTICAL");
    printf("  returned %u\n", TileWindows(client, MDITILE_VERTICAL, 0, 0, 0));
    spin(100);
    state("TileWindows client vertical");
    step("TileWindows client MDITILE_HORIZONTAL");
    printf("  returned %u\n", TileWindows(client, MDITILE_HORIZONTAL, 0, 0, 0));
    spin(100);
    state("TileWindows client horizontal");
    step("TileWindows client MDITILE_VERTICAL rect 10,20,310,220");
    printf("  returned %u\n", TileWindows(client, MDITILE_VERTICAL, &rc, 0, 0));
    spin(100);
    state("TileWindows client rect");
    step("TileWindows client MDITILE_VERTICAL kids D B");
    printf("  returned %u\n", TileWindows(client, MDITILE_VERTICAL, 0, 2, two));
    spin(100);
    state("TileWindows client kids");
    step("CascadeWindows client 0");
    printf("  returned %u\n", CascadeWindows(client, 0, 0, 0, 0));
    spin(100);
    state("CascadeWindows client");
    step("CascadeWindows client MDITILE_ZORDER");
    printf("  returned %u\n", CascadeWindows(client, MDITILE_ZORDER, 0, 0, 0));
    spin(100);
    state("CascadeWindows client zorder");
    step("CascadeWindows client 0 rect 10,20,310,220 kids D B");
    printf("  returned %u\n", CascadeWindows(client, 0, &rc, 2, two));
    spin(100);
    state("CascadeWindows client rect kids");

    step("WM_MDIMAXIMIZE B, then TileWindows client MDITILE_VERTICAL");
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)b, 0);
    spin(100);
    printf("  returned %u\n", TileWindows(client, MDITILE_VERTICAL, 0, 0, 0));
    spin(100);
    state("TileWindows client with B maximized");
    step("WM_MDIMAXIMIZE B, then CascadeWindows client 0");
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)b, 0);
    spin(100);
    printf("  returned %u\n", CascadeWindows(client, 0, 0, 0, 0));
    spin(100);
    state("CascadeWindows client with B maximized");

    step("ShowWindow A SW_MINIMIZE, C disabled, TileWindows client VERTICAL|SKIPDISABLED");
    ShowWindow(a, SW_MINIMIZE);
    EnableWindow(c, FALSE);
    spin(100);
    printf("  returned %u\n", TileWindows(client, MDITILE_VERTICAL | MDITILE_SKIPDISABLED, 0, 0, 0));
    spin(100);
    state("TileWindows client skipdisabled");
    step("CascadeWindows client SKIPDISABLED");
    printf("  returned %u\n", CascadeWindows(client, MDITILE_SKIPDISABLED, 0, 0, 0));
    spin(100);
    state("CascadeWindows client skipdisabled");
    EnableWindow(c, TRUE);
    step("SetWindowPos A 300,100, ArrangeIconicWindows client");
    SetWindowPos(a, 0, 300, 100, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    spin(50);
    printf("  returned %u\n", ArrangeIconicWindows(client));
    spin(100);
    state("ArrangeIconicWindows client");
    step("ArrangeIconicWindows client, no icon moved");
    printf("  returned %u\n", ArrangeIconicWindows(client));
    spin(100);

    HMODULE u = GetModuleHandleW(L"user32.dll");
    ChildArrange tile_child = (ChildArrange)GetProcAddress(u, "TileChildWindows");
    ChildArrange cascade_child = (ChildArrange)GetProcAddress(u, "CascadeChildWindows");
    printf("TileChildWindows %s CascadeChildWindows %s\n", tile_child ? "found" : "missing", cascade_child ? "found" : "missing");
    if (tile_child) {
        step("TileChildWindows client MDITILE_HORIZONTAL");
        printf("  returned %u\n", tile_child(client, MDITILE_HORIZONTAL));
        spin(100);
        state("TileChildWindows client");
    }
    if (cascade_child) {
        step("CascadeChildWindows client 0");
        printf("  returned %u\n", cascade_child(client, 0));
        spin(100);
        state("CascadeChildWindows client");
    }
    step("ShowWindow A SW_RESTORE");
    ShowWindow(a, SW_RESTORE);
    spin(100);
    logging = 0;

    /* Top-level windows. */
    RECT work;
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    printf("work area %ld,%ld %ldx%ld screen %dx%d\n", work.left, work.top, work.right - work.left, work.bottom - work.top, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    HWND t1 = make_top(L"T1", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 40, 40);
    make_top(L"T2", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 60, 60);
    make_top(L"T3 fixed", WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE, 0, 0, 80, 80);
    make_top(L"T4 hidden", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100);
    HWND t5 = make_top(L"T5 minimized", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 120, 120);
    ShowWindow(t5, SW_MINIMIZE);
    make_top(L"T6 owned", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, t1, 140, 140);
    make_top(L"T7 topmost", WS_OVERLAPPEDWINDOW | WS_VISIBLE, WS_EX_TOPMOST, 0, 160, 160);
    HWND t8 = make_top(L"T8 disabled", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 180, 180);
    EnableWindow(t8, FALSE);
    make_top(L"T9 tool", WS_OVERLAPPEDWINDOW | WS_VISIBLE, WS_EX_TOOLWINDOW, 0, 200, 200);
    make_top(L"T10 popup", WS_POPUP | WS_BORDER | WS_VISIBLE, 0, 0, 220, 220);
    HWND t11 = make_top(L"T11 maximized", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 240, 240);
    ShowWindow(t11, SW_MAXIMIZE);
    SetForegroundWindow(t1);
    spin(300);
    tops_state("eleven top-level windows");
    RECT box = {0, 0, 600, 400};

    step("TileWindows 0 MDITILE_VERTICAL kids all, no rect");
    printf("  returned %u\n", TileWindows(0, MDITILE_VERTICAL, 0, top_count, tops));
    spin(200);
    tops_state("TileWindows 0 vertical");
    step("TileWindows 0 MDITILE_HORIZONTAL rect 0,0,600,400 kids all");
    printf("  returned %u\n", TileWindows(0, MDITILE_HORIZONTAL, &box, top_count, tops));
    spin(200);
    tops_state("TileWindows 0 horizontal rect");
    step("TileWindows desktop MDITILE_VERTICAL|SKIPDISABLED rect kids all");
    printf("  returned %u\n", TileWindows(GetDesktopWindow(), MDITILE_VERTICAL | MDITILE_SKIPDISABLED, &box, top_count, tops));
    spin(200);
    tops_state("TileWindows desktop skipdisabled");
    step("CascadeWindows 0 0 rect kids all");
    printf("  returned %u\n", CascadeWindows(0, 0, &box, top_count, tops));
    spin(200);
    tops_state("CascadeWindows 0");
    step("CascadeWindows 0 MDITILE_ZORDER rect kids all");
    printf("  returned %u\n", CascadeWindows(0, MDITILE_ZORDER, &box, top_count, tops));
    spin(200);
    tops_state("CascadeWindows 0 zorder");
    step("CascadeWindows 0 MDITILE_SKIPDISABLED no rect kids all");
    printf("  returned %u\n", CascadeWindows(0, MDITILE_SKIPDISABLED, 0, top_count, tops));
    spin(200);
    tops_state("CascadeWindows 0 skipdisabled");
    step("ArrangeIconicWindows desktop");
    printf("  returned %u\n", ArrangeIconicWindows(GetDesktopWindow()));
    spin(200);
    tops_state("ArrangeIconicWindows desktop");
    step("TileWindows 0 MDITILE_VERTICAL rect, every window");
    printf("  returned %u\n", TileWindows(0, MDITILE_VERTICAL, &box, 0, 0));
    spin(200);
    tops_state("TileWindows 0 every window");
    step("CascadeWindows 0 0 rect, every window");
    printf("  returned %u\n", CascadeWindows(0, 0, &box, 0, 0));
    spin(200);
    tops_state("CascadeWindows 0 every window");

    logging = 0;
    for (int i = 0; i < top_count; i++)
        DestroyWindow(tops[i]);
    DestroyWindow(frame);
    spin(100);
    printf("done\n");
}
