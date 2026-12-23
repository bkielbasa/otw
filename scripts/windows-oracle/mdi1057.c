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

static void log_msg(HWND h, UINT m, WPARAM wp, LPARAM lp) {
    if (!logging || noise(m))
        return;
    char a[64], b[64], c[64];
    printf("  msg %d %s %s", depth, name_of(h, a), msg_name(m));
    switch (m) {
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
    if (m == WM_GETMINMAXINFO) {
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
