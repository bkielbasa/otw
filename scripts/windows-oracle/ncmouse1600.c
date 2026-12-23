/* What a window gets for a click on each part of its frame (#1600): a
 * plain top-level WS_OVERLAPPEDWINDOW with a menu bar is clicked (and
 * dragged, and double-clicked) on the menu bar, the system menu icon,
 * the caption, the right edge, the bottom-right corner and the caption
 * buttons, with real mouse input (SendInput, from a helper thread, which
 * also types Escape to end a menu loop); the same with a window
 * procedure that eats WM_SYSCOMMAND (returns 0 without DefWindowProc);
 * WM_SYSCOMMAND sent by the program (SC_MOVE | HTCAPTION from
 * WM_LBUTTONDOWN, the custom title bar trick; SC_MOUSEMENU with each
 * low four bits).
 *
 *   cl /nologo /W3 /MT ncmouse1600.c user32.lib gdi32.lib
 *   ncmouse1600.exe > ncmouse1600.txt
 *
 * No manifest. Each step prints `step NAME`, the window's rectangle,
 * then the window's messages ("msg DEPTH MESSAGE wParam lParam", screen
 * points also as +x,+y from the window's top-left corner; `ret DEPTH
 * WM_SYSCOMMAND result`), then `after: RECT zoomed iconic`.
 *
 *   ncmouse1600.exe r1615 > ncmouse1600-r1615.txt
 *
 * Round r1615 (#1615, #1616, #1617) instead: menus closing (the bar's
 * File popup with a submenu, the system menu, TrackPopupMenu), with
 * WM_MENUSELECT, WM_COMMAND and WM_UNINITMENUPOPUP's lParam logged too;
 * the caption pressed and moved by 1 to 6 pixels, or held; SC_MOUSEMENU
 * sent with the button held (from WM_LBUTTONDOWN) and from
 * WM_NCMOUSEMOVE over the bar, the button up or held. */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

static HWND win;
static HMENU bar, sysm;
static int depth, logging, eat, trick, trick_nc, maxed;
static RECT start;
/* Round r1615: its menus; WM_SYSCOMMAND sent from WM_LBUTTONDOWN
 * (press_wp) or from WM_NCMOUSEMOVE over the bar (hover_wp), once. */
static int r1615;
static HMENU filem, subm, ctxm, ctxsub;
static WPARAM press_wp, hover_wp;
static LPARAM press_lp;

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

static const char *msg_name(UINT m) {
    static char buf[16];
    switch (m) {
#define N(x) case x: return #x;
    N(WM_NCLBUTTONDOWN) N(WM_NCLBUTTONUP) N(WM_NCLBUTTONDBLCLK) N(WM_LBUTTONDOWN) N(WM_LBUTTONUP)
    N(WM_LBUTTONDBLCLK) N(WM_SYSCOMMAND) N(WM_ENTERMENULOOP) N(WM_EXITMENULOOP) N(WM_INITMENU)
    N(WM_INITMENUPOPUP) N(WM_ENTERSIZEMOVE) N(WM_EXITSIZEMOVE) N(WM_CLOSE) N(WM_CAPTURECHANGED)
    N(WM_MOVING) N(WM_SIZING) N(WM_CONTEXTMENU) N(WM_NCRBUTTONDOWN) N(WM_NCRBUTTONUP)
    N(WM_MENUSELECT) N(WM_UNINITMENUPOPUP) N(WM_CANCELMODE) N(WM_COMMAND)
#undef N
    }
    sprintf(buf, "%04X", m);
    return buf;
}

static int logged(UINT m) {
    switch (m) {
    case WM_NCLBUTTONDOWN: case WM_NCLBUTTONUP: case WM_NCLBUTTONDBLCLK: case WM_LBUTTONDOWN:
    case WM_LBUTTONUP: case WM_LBUTTONDBLCLK: case WM_SYSCOMMAND: case WM_ENTERMENULOOP:
    case WM_EXITMENULOOP: case WM_INITMENU: case WM_INITMENUPOPUP: case WM_ENTERSIZEMOVE:
    case WM_EXITSIZEMOVE: case WM_CLOSE: case WM_CAPTURECHANGED: case WM_MOVING: case WM_SIZING:
    case WM_CONTEXTMENU: case WM_UNINITMENUPOPUP: case WM_CANCELMODE:
        return 1;
    case WM_MENUSELECT: case WM_COMMAND:
        return r1615;
    }
    return 0;
}

static const char *menu_name(HMENU m) {
    if (!m)
        return "0";
    if (m == bar)
        return "bar";
    if (m == sysm)
        return "sys";
    if (r1615 && m == filem)
        return "file";
    if (r1615 && m == subm)
        return "sub";
    if (r1615 && m == ctxm)
        return "ctx";
    if (r1615 && m == ctxsub)
        return "ctxsub";
    return "other";
}

static void log_msg(UINT m, WPARAM wp, LPARAM lp) {
    if (!logging || !logged(m))
        return;
    printf("  msg %d %s", depth, msg_name(m));
    switch (m) {
    case WM_UNINITMENUPOPUP:
        printf(" %s", menu_name((HMENU)wp));
        if (r1615)
            printf(" %Ix", (size_t)lp);
        break;
    case WM_INITMENU:
        printf(" %s", menu_name((HMENU)wp));
        break;
    case WM_MENUSELECT:
        printf(" %x %x %s", LOWORD(wp), HIWORD(wp), menu_name((HMENU)lp));
        break;
    case WM_INITMENUPOPUP:
        printf(" %s %d %d", menu_name((HMENU)wp), LOWORD(lp), HIWORD(lp));
        break;
    case WM_MOVING: case WM_SIZING: {
        RECT *r = (RECT *)lp;
        printf(" %Ix %d,%d,%d,%d", (size_t)wp, r->left, r->top, r->right, r->bottom);
        break;
    }
    case WM_CAPTURECHANGED:
        printf(" %s", (HWND)lp == win ? "win" : lp ? "other" : "0");
        break;
    case WM_NCLBUTTONDOWN: case WM_NCLBUTTONUP: case WM_NCLBUTTONDBLCLK: case WM_SYSCOMMAND:
    case WM_CONTEXTMENU:
        printf(" %Ix %Ix (%+d,%+d)", (size_t)wp, (size_t)lp, (short)LOWORD(lp) - start.left,
               (short)HIWORD(lp) - start.top);
        break;
    default:
        printf(" %Ix %Ix", (size_t)wp, (size_t)lp);
    }
    printf("\n");
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    log_msg(msg, wp, lp);
    LRESULT r;
    if (msg == WM_CLOSE)
        return 0; /* the window stays */
    if (msg == WM_SYSCOMMAND && eat) {
        r = 0;
    } else if (msg == WM_LBUTTONDOWN && (trick || trick_nc)) {
        ReleaseCapture();
        depth++;
        if (trick)
            r = SendMessageW(hwnd, WM_SYSCOMMAND, SC_MOVE | HTCAPTION, 0);
        else
            r = SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION, 0);
        depth--;
        r = 0;
    } else if (msg == WM_LBUTTONDOWN && press_wp) {
        WPARAM w = press_wp;
        press_wp = 0;
        depth++;
        SendMessageW(hwnd, WM_SYSCOMMAND, w, press_lp);
        depth--;
        r = 0;
    } else if (msg == WM_NCMOUSEMOVE && hover_wp && wp == HTMENU) {
        WPARAM w = hover_wp;
        hover_wp = 0;
        if (logging)
            printf("  hover %d WM_NCMOUSEMOVE HTMENU, button %s\n", depth, GetKeyState(VK_LBUTTON) < 0 ? "held" : "up");
        depth++;
        SendMessageW(hwnd, WM_SYSCOMMAND, w, lp);
        depth--;
        r = 0;
    } else {
        depth++;
        r = DefWindowProcW(hwnd, msg, wp, lp);
        depth--;
    }
    if (logging && msg == WM_SYSCOMMAND)
        printf("  ret %d WM_SYSCOMMAND %Ix\n", depth, (size_t)r);
    return r;
}

/* The helper's script: pointer moves, button presses, keys. */
enum { OP_MOVE, OP_DOWN, OP_UP, OP_KEY, OP_WAIT };
typedef struct {
    int op, x, y;
} Op;
static Op ops[32];
static int nops;

static void add(int op, int x, int y) {
    ops[nops].op = op;
    ops[nops].x = x;
    ops[nops].y = y;
    nops++;
}

static DWORD WINAPI helper(void *unused) {
    (void)unused;
    Sleep(200);
    for (int i = 0; i < nops; i++) {
        INPUT in;
        memset(&in, 0, sizeof in);
        switch (ops[i].op) {
        case OP_MOVE:
            SetCursorPos(ops[i].x, ops[i].y);
            in.type = INPUT_MOUSE;
            in.mi.dwFlags = MOUSEEVENTF_MOVE;
            SendInput(1, &in, sizeof in);
            break;
        case OP_DOWN: case OP_UP:
            in.type = INPUT_MOUSE;
            in.mi.dwFlags = ops[i].op == OP_DOWN ? MOUSEEVENTF_LEFTDOWN : MOUSEEVENTF_LEFTUP;
            SendInput(1, &in, sizeof in);
            break;
        case OP_KEY:
            in.type = INPUT_KEYBOARD;
            in.ki.wVk = (WORD)ops[i].x;
            SendInput(1, &in, sizeof in);
            in.ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(1, &in, sizeof in);
            break;
        }
        Sleep(ops[i].op == OP_WAIT ? ops[i].x : ops[i].y == -1 ? 20 : 150);
    }
    return 0;
}

static void begin(const char *name) {
    printf("step %s\n", name);
    if (IsZoomed(win))
        ShowWindow(win, SW_RESTORE);
    SetWindowPos(win, 0, 100, 100, 400, 300, SWP_NOZORDER | SWP_NOACTIVATE);
    if (maxed)
        ShowWindow(win, SW_MAXIMIZE);
    SetForegroundWindow(win);
    spin(200);
    GetWindowRect(win, &start);
    printf("  rect %d,%d,%d,%d\n", start.left, start.top, start.right, start.bottom);
    nops = 0;
}

static void run(void) {
    logging = 1;
    HANDLE t = CreateThread(0, 0, helper, 0, 0, 0);
    while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
        spin(20);
    CloseHandle(t);
    spin(400);
    logging = 0;
    RECT r;
    GetWindowRect(win, &r);
    printf("  after: %d,%d,%d,%d zoomed %d iconic %d\n", r.left, r.top, r.right, r.bottom, IsZoomed(win),
           IsIconic(win));
    if (IsZoomed(win) || IsIconic(win))
        ShowWindow(win, SW_RESTORE);
    spin(200);
}

/* A click at a point (screen), then two Escapes. */
static void click_at(const char *name, int x, int y, int dbl) {
    begin(name);
    add(OP_MOVE, x, y);
    add(OP_DOWN, 0, dbl ? -1 : 0);
    add(OP_UP, 0, dbl ? -1 : 0);
    if (dbl) {
        add(OP_DOWN, 0, -1);
        add(OP_UP, 0, 0);
    }
    add(OP_WAIT, 300, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    run();
}

/* A press at a point, a move by dx,dy, a release. */
static void drag(const char *name, int x, int y, int dx, int dy) {
    begin(name);
    add(OP_MOVE, x, y);
    add(OP_DOWN, 0, 0);
    add(OP_MOVE, x + dx / 2, y + dy / 2);
    add(OP_MOVE, x + dx, y + dy);
    add(OP_UP, 0, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    run();
}

/* WM_SYSCOMMAND sent by the program with the given wParam and lParam
 * (from a timer of the helper: the Escapes end a menu loop). */
static WPARAM sent_wp;
static LPARAM sent_lp;
static void sent(const char *name, WPARAM wp, int x, int y) {
    begin(name);
    sent_wp = wp;
    sent_lp = x || y ? MAKELPARAM(x, y) : 0;
    add(OP_WAIT, 300, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    logging = 1;
    HANDLE t = CreateThread(0, 0, helper, 0, 0, 0);
    depth++;
    LRESULT r = SendMessageW(win, WM_SYSCOMMAND, sent_wp, sent_lp);
    depth--;
    printf("  SendMessage returned %Ix\n", (size_t)r);
    while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
        spin(20);
    CloseHandle(t);
    spin(300);
    logging = 0;
    RECT rr;
    GetWindowRect(win, &rr);
    printf("  after: %d,%d,%d,%d zoomed %d iconic %d\n", rr.left, rr.top, rr.right, rr.bottom, IsZoomed(win),
           IsIconic(win));
    if (IsZoomed(win) || IsIconic(win))
        ShowWindow(win, SW_RESTORE);
    spin(200);
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(300000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

static void parts(const char *pass) {
    char s[96];
    SetWindowPos(win, 0, 100, 100, 400, 300, SWP_NOZORDER | SWP_NOACTIVATE);
    spin(100);
    TITLEBARINFOEX tb = {sizeof tb};
    SendMessageW(win, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
    RECT item, wr;
    GetMenuItemRect(win, bar, 0, &item);
    GetWindowRect(win, &wr);
    int cy = (tb.rcTitleBar.top + tb.rcTitleBar.bottom) / 2;
    int icon_x = tb.rcTitleBar.left - 8;
    int cap_x = (tb.rcTitleBar.left + tb.rcTitleBar.right) / 2 - 40;
#define BTN(i) (tb.rgrect[i].left + tb.rgrect[i].right) / 2, (tb.rgrect[i].top + tb.rgrect[i].bottom) / 2
    printf("parts %s: title %d,%d,%d,%d min %d,%d,%d,%d max %d,%d,%d,%d close %d,%d,%d,%d item0 %d,%d,%d,%d\n",
           pass, tb.rcTitleBar.left, tb.rcTitleBar.top, tb.rcTitleBar.right, tb.rcTitleBar.bottom,
           tb.rgrect[2].left, tb.rgrect[2].top, tb.rgrect[2].right, tb.rgrect[2].bottom, tb.rgrect[3].left,
           tb.rgrect[3].top, tb.rgrect[3].right, tb.rgrect[3].bottom, tb.rgrect[5].left, tb.rgrect[5].top,
           tb.rgrect[5].right, tb.rgrect[5].bottom, item.left, item.top, item.right, item.bottom);
    sprintf(s, "%s: menu bar item 0", pass);
    click_at(s, (item.left + item.right) / 2, (item.top + item.bottom) / 2, 0);
    sprintf(s, "%s: system menu icon", pass);
    click_at(s, icon_x, cy, 0);
    sprintf(s, "%s: system menu icon double-clicked", pass);
    click_at(s, icon_x, cy, 1);
    sprintf(s, "%s: caption dragged +30,+20", pass);
    drag(s, cap_x, cy, 30, 20);
    sprintf(s, "%s: caption clicked", pass);
    click_at(s, cap_x, cy, 0);
    sprintf(s, "%s: caption double-clicked", pass);
    click_at(s, cap_x, cy, 1);
    sprintf(s, "%s: right edge dragged +30", pass);
    drag(s, wr.right - 2, (wr.top + wr.bottom) / 2, 30, 0);
    sprintf(s, "%s: bottom-right corner dragged +30,+20", pass);
    drag(s, wr.right - 2, wr.bottom - 2, 30, 20);
    sprintf(s, "%s: minimize button", pass);
    click_at(s, BTN(2), 0);
    sprintf(s, "%s: maximize button", pass);
    click_at(s, BTN(3), 0);
    sprintf(s, "%s: close button", pass);
    click_at(s, BTN(5), 0);
    /* Maximized: the caption double-clicked, the restore button. */
    maxed = 1;
    ShowWindow(win, SW_MAXIMIZE);
    spin(200);
    SendMessageW(win, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
    cy = (tb.rcTitleBar.top + tb.rcTitleBar.bottom) / 2;
    sprintf(s, "%s: maximized, caption double-clicked", pass);
    click_at(s, (tb.rcTitleBar.left + tb.rcTitleBar.right) / 2 - 40, cy, 1);
    sprintf(s, "%s: maximized, restore button", pass);
    click_at(s, BTN(3), 0);
    sprintf(s, "%s: maximized, system menu icon", pass);
    click_at(s, tb.rcTitleBar.left - 8, cy, 0);
    maxed = 0;
    ShowWindow(win, SW_RESTORE);
    spin(200);
#undef BTN
}

/* Round r1615: TrackPopupMenu(ctx) at a point while the helper's script
 * runs (the steps begin() and add() first). */
static void tracked(UINT flags, int x, int y) {
    logging = 1;
    HANDLE t = CreateThread(0, 0, helper, 0, 0, 0);
    depth++;
    BOOL r = TrackPopupMenu(ctxm, flags, x, y, 0, win, 0);
    depth--;
    printf("  TrackPopupMenu returned %d\n", r);
    while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
        spin(20);
    CloseHandle(t);
    spin(300);
    logging = 0;
}

/* Round r1615: the File popup clicked open, then keys. */
static void file_then(const char *name, const int *keys, int n) {
    RECT item;
    begin(name);
    GetMenuItemRect(win, bar, 0, &item);
    add(OP_MOVE, (item.left + item.right) / 2, (item.top + item.bottom) / 2);
    add(OP_DOWN, 0, 0);
    add(OP_UP, 0, 0);
    for (int i = 0; i < n; i++)
        add(OP_KEY, keys[i], 0);
    run();
}

/* Round r1615: a press on the caption, moves by (dx, dy) each (none:
 * held `hold` ms), a release. */
static void caption_moves(const char *name, int x, int y, const int *d, int n, int hold) {
    begin(name);
    add(OP_MOVE, x, y);
    add(OP_DOWN, 0, 0);
    if (hold)
        add(OP_WAIT, hold, 0);
    for (int i = 0; i < n; i++)
        add(OP_MOVE, x + d[2 * i], y + d[2 * i + 1]);
    add(OP_UP, 0, 0);
    run();
}

static void round1615(void) {
    char s[96];
    r1615 = 1;
    printf("SM_CXDRAG %d SM_CYDRAG %d\n", GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG));
    /* File: Open, More > (Deep). */
    subm = CreatePopupMenu();
    AppendMenuW(subm, MF_STRING, 103, L"&Deep");
    AppendMenuW(filem, MF_POPUP, (UINT_PTR)subm, L"&More");
    DrawMenuBar(win);
    ctxm = CreatePopupMenu();
    ctxsub = CreatePopupMenu();
    AppendMenuW(ctxsub, MF_STRING, 203, L"&Gamma");
    AppendMenuW(ctxm, MF_STRING, 201, L"&Alpha");
    AppendMenuW(ctxm, MF_POPUP, (UINT_PTR)ctxsub, L"&Beta");

    /* #1615: menus closing. */
    {
        int k[] = {VK_ESCAPE, VK_ESCAPE};
        file_then("1615: File clicked, Escape twice", k, 2);
    }
    {
        RECT open;
        begin("1615: File clicked, Open clicked");
        RECT item;
        GetMenuItemRect(win, bar, 0, &item);
        add(OP_MOVE, (item.left + item.right) / 2, (item.top + item.bottom) / 2);
        add(OP_DOWN, 0, 0);
        add(OP_UP, 0, 0);
        /* Open is the popup's first item, just under the bar item. */
        open.left = item.left + 20;
        open.top = item.bottom + 10;
        add(OP_MOVE, open.left, open.top);
        add(OP_DOWN, 0, 0);
        add(OP_UP, 0, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        run();
    }
    {
        int k[] = {VK_DOWN, VK_DOWN, VK_RIGHT, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE};
        file_then("1615: File clicked, More opened by keys, Escape three times", k, 6);
    }
    {
        int k[] = {VK_DOWN, VK_DOWN, VK_RIGHT, VK_LEFT, VK_ESCAPE, VK_ESCAPE};
        file_then("1615: File clicked, More opened by keys, Left, Escape twice", k, 6);
    }
    {
        int k[] = {VK_DOWN, VK_DOWN, VK_RIGHT, VK_MENU};
        file_then("1615: File clicked, More opened by keys, Alt", k, 4);
    }
    {
        int k[] = {VK_DOWN, VK_DOWN, VK_RIGHT, VK_RETURN};
        file_then("1615: File clicked, More opened by keys, Deep chosen by Enter", k, 4);
    }
    {
        int k[] = {VK_RIGHT, VK_RIGHT, VK_RIGHT, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE};
        file_then("1615: File clicked, Right three times, Escape three times", k, 6);
    }
    {
        RECT cr;
        GetClientRect(win, &cr);
        POINT p = {cr.right / 2, cr.bottom / 2};
        ClientToScreen(win, &p);
        RECT wr;
        GetWindowRect(win, &wr);
        begin("1615: File clicked, then the client area clicked");
        RECT item;
        GetMenuItemRect(win, bar, 0, &item);
        add(OP_MOVE, (item.left + item.right) / 2, (item.top + item.bottom) / 2);
        add(OP_DOWN, 0, 0);
        add(OP_UP, 0, 0);
        add(OP_MOVE, wr.right - 40, wr.bottom - 40);
        add(OP_DOWN, 0, 0);
        add(OP_UP, 0, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        run();

        begin("1615: TrackPopupMenu, Escape");
        add(OP_WAIT, 300, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        tracked(0, p.x, p.y);
        begin("1615: TrackPopupMenu, Beta opened by keys, Escape twice");
        add(OP_WAIT, 300, 0);
        add(OP_KEY, VK_DOWN, 0);
        add(OP_KEY, VK_DOWN, 0);
        add(OP_KEY, VK_RIGHT, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        tracked(0, p.x, p.y);
        begin("1615: TrackPopupMenu, Beta opened by keys, Gamma chosen by Enter");
        add(OP_WAIT, 300, 0);
        add(OP_KEY, VK_DOWN, 0);
        add(OP_KEY, VK_DOWN, 0);
        add(OP_KEY, VK_RIGHT, 0);
        add(OP_KEY, VK_RETURN, 0);
        tracked(0, p.x, p.y);
        begin("1615: TrackPopupMenu TPM_RETURNCMD, Alpha chosen by Enter");
        add(OP_WAIT, 300, 0);
        add(OP_KEY, VK_DOWN, 0);
        add(OP_KEY, VK_RETURN, 0);
        tracked(TPM_RETURNCMD, p.x, p.y);
        begin("1615: TrackPopupMenu TPM_NONOTIFY, Escape");
        add(OP_WAIT, 300, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        tracked(TPM_NONOTIFY, p.x, p.y);
        begin("1615: TrackPopupMenu, the caption clicked");
        add(OP_WAIT, 300, 0);
        add(OP_MOVE, wr.left + 60, wr.top + 15);
        add(OP_DOWN, 0, 0);
        add(OP_UP, 0, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        tracked(0, p.x, p.y);
    }

    /* #1616: the caption pressed and moved a little, or held. */
    TITLEBARINFOEX tb = {sizeof tb};
    SendMessageW(win, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
    int cy = (tb.rcTitleBar.top + tb.rcTitleBar.bottom) / 2;
    int cap_x = (tb.rcTitleBar.left + tb.rcTitleBar.right) / 2 - 40;
    for (int i = 1; i <= 6; i++) {
        int d[2] = {i, 0};
        sprintf(s, "1616: caption moved +%d,+0", i);
        caption_moves(s, cap_x, cy, d, 1, 0);
    }
    for (int i = 1; i <= 6; i++) {
        int d[2] = {0, i};
        sprintf(s, "1616: caption moved +0,+%d", i);
        caption_moves(s, cap_x, cy, d, 1, 0);
    }
    {
        int d[2] = {-3, -3};
        caption_moves("1616: caption moved -3,-3", cap_x, cy, d, 1, 0);
    }
    {
        int d[2] = {2, 2};
        caption_moves("1616: caption moved +2,+2", cap_x, cy, d, 1, 0);
    }
    {
        int d[] = {1, 0, 2, 0, 3, 0, 30, 20};
        caption_moves("1616: caption moved +1,+0, +2,+0, +3,+0, +30,+20", cap_x, cy, d, 4, 0);
    }
    caption_moves("1616: caption held 1500 ms", cap_x, cy, 0, 0, 1500);
    {
        int d[2] = {30, 20};
        caption_moves("1616: caption held 1500 ms, moved +30,+20", cap_x, cy, d, 1, 1500);
    }

    /* The time a still press on the caption takes to begin the loop (the
     * press is 150 ms longer: the helper's pause after it). */
    for (int ms = 200; ms <= 1400; ms += 100) {
        sprintf(s, "1616: caption held %d ms", ms);
        caption_moves(s, cap_x, cy, 0, 0, ms);
    }

    /* #1617: SC_MOUSEMENU sent with the button held. (The points of the
     * window where each step begins: the caption steps moved it.) */
    SetWindowPos(win, 0, 100, 100, 400, 300, SWP_NOZORDER | SWP_NOACTIVATE);
    spin(200);
    RECT cr, item;
    GetClientRect(win, &cr);
    POINT p = {cr.right / 2, cr.bottom / 2};
    ClientToScreen(win, &p);
    GetMenuItemRect(win, bar, 0, &item);
    int ix = (item.left + item.right) / 2, iy = (item.top + item.bottom) / 2;
    static const struct {
        const char *name;
        WPARAM wp;
        int item;
    } held[] = {
        {"1617: client pressed: F090 sent, lParam 0", 0xF090, 0},
        {"1617: client pressed: F093 sent, lParam 0", 0xF093, 0},
        {"1617: client pressed: F095 sent, lParam item 0", 0xF095, 1},
        {"1617: client pressed: F095 sent, lParam 0", 0xF095, 0},
        {"1617: client pressed: F090 sent, lParam item 0", 0xF090, 1},
    };
    for (int i = 0; i < (int)(sizeof held / sizeof held[0]); i++) {
        begin(held[i].name);
        press_wp = held[i].wp;
        press_lp = held[i].item ? MAKELPARAM(ix, iy) : 0;
        add(OP_MOVE, p.x, p.y);
        add(OP_DOWN, 0, 0);
        add(OP_WAIT, 300, 0);
        add(OP_UP, 0, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        run();
        press_wp = 0;
    }
    static const struct {
        const char *name;
        WPARAM wp;
        int down;
    } hover[] = {
        {"1617: bar hovered, button up: F095 sent, lParam the point", 0xF095, 0},
        {"1617: bar hovered, button held from the client: F095 sent, lParam the point", 0xF095, 1},
        {"1617: bar hovered, button up: F090 sent, lParam the point", 0xF090, 0},
        {"1617: bar hovered, button held from the client: F090 sent, lParam the point", 0xF090, 1},
    };
    for (int i = 0; i < (int)(sizeof hover / sizeof hover[0]); i++) {
        begin(hover[i].name);
        hover_wp = hover[i].wp;
        add(OP_MOVE, p.x, p.y);
        if (hover[i].down)
            add(OP_DOWN, 0, 0);
        add(OP_MOVE, ix, iy);
        add(OP_WAIT, 300, 0);
        if (hover[i].down)
            add(OP_UP, 0, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        run();
        hover_wp = 0;
    }
    /* Sent with the button up, the pointer in the client area or on the
     * bar's item 0 or the caption's icon. */
    SendMessageW(win, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
    int icon_x = tb.rcTitleBar.left - 8;
    cy = (tb.rcTitleBar.top + tb.rcTitleBar.bottom) / 2;
    SetCursorPos(p.x, p.y);
    sent("1617: button up, pointer in the client: F095 sent, lParam item 0", 0xF095, ix, iy);
    sent("1617: button up, pointer in the client: F090 sent, lParam 0", 0xF090, 0, 0);
    SetCursorPos(ix, iy);
    sent("1617: button up, pointer on item 0: F095 sent, lParam item 0", 0xF095, ix, iy);
    sent("1617: button up, pointer on item 0: F095 sent, lParam 0", 0xF095, 0, 0);
    sent("1617: button up, pointer on item 0: F090 sent, lParam 0", 0xF090, 0, 0);
    SetCursorPos(icon_x, cy);
    sent("1617: button up, pointer on the icon: F093 sent, lParam 0", 0xF093, 0, 0);
    printf("done\n");
}

int main(int argc, char **argv) {
    CreateThread(0, 0, watchdog, 0, 0, 0);
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = inst;
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"ncmouse1600";
    RegisterClassW(&wc);
    bar = CreateMenu();
    filem = CreatePopupMenu();
    AppendMenuW(filem, MF_STRING, 101, L"&Open");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)filem, L"&File");
    AppendMenuW(bar, MF_STRING, 102, L"&Go");
    win = CreateWindowExW(0, L"ncmouse1600", L"N", WS_OVERLAPPEDWINDOW, 100, 100, 400, 300, 0, bar, inst, 0);
    sysm = GetSystemMenu(win, FALSE);
    ShowWindow(win, SW_SHOW);
    SetForegroundWindow(win);
    spin(300);
    printf("SM_CXDOUBLECLK %d GetDoubleClickTime %u\n", GetSystemMetrics(SM_CXDOUBLECLK), GetDoubleClickTime());
    if (argc > 1 && !strcmp(argv[1], "r1615")) {
        round1615();
        return 0;
    }

    parts("passed");
    eat = 1;
    parts("eaten");
    eat = 0;

    /* The custom title bar tricks: from WM_LBUTTONDOWN in the client area. */
    RECT cr;
    GetClientRect(win, &cr);
    POINT p = {cr.right / 2, cr.bottom / 2};
    ClientToScreen(win, &p);
    trick = 1;
    drag("client pressed: SC_MOVE | HTCAPTION sent, lParam 0, dragged +30,+20", p.x, p.y, 30, 20);
    trick = 0;
    trick_nc = 1;
    drag("client pressed: WM_NCLBUTTONDOWN HTCAPTION sent, lParam 0, dragged +30,+20", p.x, p.y, 30, 20);
    trick_nc = 0;

    /* Sent by the program, the pointer in the client area. */
    SetCursorPos(p.x, p.y);
    spin(100);
    RECT item;
    GetMenuItemRect(win, bar, 0, &item);
    int ix = (item.left + item.right) / 2, iy = (item.top + item.bottom) / 2;
    sent("sent SC_MOUSEMENU (F090), lParam 0", 0xF090, 0, 0);
    sent("sent SC_MOUSEMENU | HTSYSMENU (F093), lParam 0", 0xF093, 0, 0);
    sent("sent SC_MOUSEMENU | HTMENU (F095), lParam item 0", 0xF095, ix, iy);
    sent("sent SC_MOUSEMENU | HTMENU (F095), lParam 0", 0xF095, 0, 0);
    sent("sent SC_MOUSEMENU (F090), lParam item 0", 0xF090, ix, iy);
    sent("sent SC_KEYMENU (F100), lParam 0", 0xF100, 0, 0);
    sent("sent SC_CLOSE | 3 (F063)", 0xF063, 0, 0);
    sent("sent SC_MAXIMIZE | 2 (F032)", 0xF032, 0, 0);
    printf("done\n");
    return 0;
}
