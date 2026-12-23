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
 * WM_NCMOUSEMOVE over the bar, the button up or held.
 *
 *   ncmouse1600.exe r1639 > ncmouse1600-r1639.txt
 *
 * Round r1639 (#1639, #1640, after main): TrackPopupMenu's and
 * TrackPopupMenuEx's answer and last error for every way a popup ends;
 * the menu WM_MENUSELECT names for the system menu's place in the bar.
 *
 *   ncmouse1600.exe r1651 > ncmouse1600-r1651.txt
 *
 * Round r1651 (#1651, after round r1639): a menu's owner destroyed while
 * the menu is up (a popup, a bar's, the system menu; from a posted
 * message, a timer, WM_ENTERIDLE, WM_INITMENUPOPUP, WM_MENUSELECT,
 * WM_COMMAND; the owner's parent or owner window destroyed; the owner's
 * thread ending), each message with the window it went to and the
 * destroy's own (hiding, activation, WM_DESTROY, WM_NCDESTROY) logged;
 * TrackPopupMenuEx with TPMPARAMS cbSize other than 0 and 20.
 *
 *   ncmouse1600.exe r1664 > ncmouse1600-r1664.txt
 *
 * Round r1664 (#1664, #1663, after round r1651): what the menu loop
 * (popup, bar, system menu), the move loop (keyboard, caption drag), a
 * scroll bar's loop and DragDetect do with the thread's posted messages,
 * thread messages, timers, paints, sent messages from another thread,
 * posted keys and WM_QUIT; what the thread's WH_MSGFILTER hook is shown.
 *
 *   cl /nologo /W3 /MT ncmouse1600.c user32.lib gdi32.lib ole32.lib uuid.lib comctl32.lib
 *   ncmouse1600.exe r1696 > ncmouse1600-r1696.txt
 *
 * Round r1696 (#1696, #1687, after round r1664): the same for the loops
 * r1664 left out (a scroll bar's thumb dragged, a scroll bar control's
 * thumb and arrow, the caption pressed and held still, maximized too, a
 * caption button held, OLE's DoDragDrop, comctl32's list view marquee
 * and drag detection, a tree view's, a trackbar's thumb, a header's
 * divider); whether the hook is shown the WM_MENUSELECT of a menu whose
 * owner is destroyed and of SC_MOUSEMENU with nothing to track; the
 * order GetMessage and PeekMessage give the thread's messages in
 * (posted to its windows and to the thread, filters, PM_QS_*, sent,
 * input, WM_QUIT, paints, timers). */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <ole2.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>
#include <stdarg.h>

static HWND win;
static HMENU bar, sysm;
/* (depth per thread: round r1651's menu runs on a thread of its own.) */
static __declspec(thread) int depth;
static int logging, eat, trick, trick_nc, maxed;
static RECT start;
/* Round r1615: its menus; WM_SYSCOMMAND sent from WM_LBUTTONDOWN
 * (press_wp) or from WM_NCMOUSEMOVE over the bar (hover_wp), once. */
static int r1615;
static HMENU filem, subm, ctxm, ctxsub;
/* Round r1639 (after main): its menus and windows, the helper's posts. */
static int r1639;
static HMENU dism, emptym, sys3, last_other;
static HWND w2, w3, post_to;
static void round1639(void);
static void app_message(HWND hwnd, WPARAM code);
static void other_menu(HMENU m);
/* Round r1651 (at the end): the window destroyed, the other windows of
 * its steps, the message that destroys it, the thread's window. */
static int r1651, destroy_at;
static HWND doomed, w2c, wo, wt;
static HMENU bar2, file2, more2, sys2;
static void round1651(void);
static const char *win_name(HWND h);
static void destroy_now(const char *why);
static WPARAM press_wp, hover_wp;
static LPARAM press_lp;
/* Round r1664 (at the end): its own window procedure and log, the
 * helper's posts and sends, the main thread's id. */
static int r1664;
static DWORD main_tid;
static void round1664(void);
static LRESULT proc1664(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp);
static void do1664(int x);
static const char *name1664(UINT m);
static void line1664(const char *fmt, ...);
/* Round r1696 (at the end): DoDragDrop from WM_LBUTTONDOWN, the
 * controls' presses marked in the program's own loop. */
static int r1696, dodrag_at;
static void round1696(void);
static LRESULT drag1696(void);
static const char *notify1696(int code);

static void spin(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            /* (Round r1664: a thread message left for the program's own
             * loop.) */
            if (r1664 && logging && !msg.hwnd && name1664(msg.message))
                line1664("  thread %d %s %Ix", depth, name1664(msg.message), (size_t)msg.wParam);
            /* (Round r1696: a press dispatched to a control, and when its
             * procedure returned: what came between came from its loop.) */
            int mark = r1696 && logging && (msg.message == WM_LBUTTONDOWN || msg.message == WM_RBUTTONDOWN) &&
                       msg.hwnd != win && msg.hwnd != w2;
            if (mark)
                line1664("  press %s dispatched", msg.message == WM_LBUTTONDOWN ? "left" : "right");
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if (mark)
                line1664("  press returned");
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
    N(WM_DESTROY) N(WM_NCDESTROY) N(WM_SHOWWINDOW) N(WM_WINDOWPOSCHANGING) N(WM_WINDOWPOSCHANGED)
    N(WM_ACTIVATE) N(WM_NCACTIVATE) N(WM_PARENTNOTIFY) N(WM_TIMER) N(WM_SETFOCUS) N(WM_KILLFOCUS)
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
    case WM_DESTROY: case WM_NCDESTROY: case WM_SHOWWINDOW: case WM_WINDOWPOSCHANGING:
    case WM_WINDOWPOSCHANGED: case WM_ACTIVATE: case WM_NCACTIVATE: case WM_PARENTNOTIFY: case WM_TIMER:
    case WM_SETFOCUS: case WM_KILLFOCUS:
        return r1651;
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
    if (r1639 && m == dism)
        return "dis";
    if (r1639 && m == emptym)
        return "empty";
    if (r1639 && m == sys3)
        return "sys3";
    if (r1651 && m == bar2)
        return "bar2";
    if (r1651 && m == file2)
        return "file2";
    if (r1651 && m == more2)
        return "more2";
    if (r1651 && m == sys2)
        return "sys2";
    return "other";
}

static void log_msg(HWND h, UINT m, WPARAM wp, LPARAM lp) {
    if (!logging || !logged(m))
        return;
    if (r1651)
        printf("  msg %d %s %s", depth, win_name(h), msg_name(m));
    else
        printf("  msg %d %s", depth, msg_name(m));
    if (r1651) {
        switch (m) {
        case WM_DESTROY: case WM_NCDESTROY:
            printf("\n");
            return;
        case WM_WINDOWPOSCHANGING: case WM_WINDOWPOSCHANGED:
            printf(" %x\n", ((WINDOWPOS *)lp)->flags);
            return;
        case WM_ACTIVATE:
            printf(" %Ix %s\n", (size_t)wp, win_name((HWND)lp));
            return;
        case WM_NCACTIVATE: case WM_TIMER:
            printf(" %Ix\n", (size_t)wp);
            return;
        case WM_SETFOCUS: case WM_KILLFOCUS:
            printf(" %s\n", win_name((HWND)wp));
            return;
        case WM_PARENTNOTIFY:
            printf(" %Ix %s\n", (size_t)wp, win_name((HWND)lp));
            return;
        case WM_CAPTURECHANGED:
            printf(" %s\n", win_name((HWND)lp));
            return;
        }
    }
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
        if (r1639 && lp && !strcmp(menu_name((HMENU)lp), "other"))
            other_menu((HMENU)lp);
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
    if (r1664)
        return proc1664(hwnd, msg, wp, lp);
    log_msg(hwnd, msg, wp, lp);
    LRESULT r;
    if (r1651) {
        /* What destroys `doomed`: a posted WM_APP 1 or WM_COMMAND 1651,
         * the timer 1651, or the message `destroy_at` names; WM_APP 5
         * ends the thread. */
        if (msg == WM_APP && wp == 5) {
            printf("  app %d exit thread\n", depth);
            fflush(stdout);
            ExitThread(7);
        }
        if ((msg == WM_APP && wp == 1) || (msg == WM_COMMAND && wp == 1651)) {
            destroy_now(msg == WM_APP ? "app" : "command");
            return 0;
        }
        if (msg == WM_TIMER && wp == 1651) {
            KillTimer(hwnd, 1651);
            destroy_now("timer");
            return 0;
        }
        if ((msg == WM_ENTERIDLE && destroy_at == 1) || (msg == WM_INITMENUPOPUP && destroy_at == 2) ||
            (msg == WM_MENUSELECT && destroy_at == 3 && LOWORD(wp) == 201)) {
            destroy_at = 0;
            destroy_now(msg == WM_ENTERIDLE ? "idle" : msg == WM_INITMENUPOPUP ? "initpopup" : "select");
            return 0;
        }
    }
    if (r1639 && msg == WM_APP) {
        app_message(hwnd, wp);
        return 0;
    }
    if (r1639 && !r1651 && msg == WM_DESTROY && logging)
        printf("  msg %d WM_DESTROY %s\n", depth, hwnd == w2 ? "w2" : "other");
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
enum { OP_MOVE, OP_DOWN, OP_UP, OP_KEY, OP_WAIT, OP_POST, OP_ALTKEY, OP_POSTCMD, OP_DO, OP_RDOWN, OP_RUP };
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
        case OP_RDOWN: case OP_RUP: /* round r1696 */
            in.type = INPUT_MOUSE;
            in.mi.dwFlags = ops[i].op == OP_RDOWN ? MOUSEEVENTF_RIGHTDOWN : MOUSEEVENTF_RIGHTUP;
            SendInput(1, &in, sizeof in);
            break;
        case OP_KEY:
            in.type = INPUT_KEYBOARD;
            in.ki.wVk = (WORD)ops[i].x;
            SendInput(1, &in, sizeof in);
            in.ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(1, &in, sizeof in);
            break;
        case OP_POST: /* round r1639: WM_APP with the code in x */
            PostMessageW(post_to, WM_APP, ops[i].x, 0);
            break;
        case OP_POSTCMD: /* round r1651: WM_COMMAND with the id in x */
            PostMessageW(post_to, WM_COMMAND, ops[i].x, 0);
            break;
        case OP_DO: /* round r1664: a post, a send or a paint (do1664) */
            do1664(ops[i].x);
            break;
        case OP_ALTKEY: { /* round r1639: Alt held, the key in x typed */
            INPUT k[4];
            memset(k, 0, sizeof k);
            for (int j = 0; j < 4; j++)
                k[j].type = INPUT_KEYBOARD;
            k[0].ki.wVk = VK_MENU;
            k[1].ki.wVk = (WORD)ops[i].x;
            k[2].ki.wVk = (WORD)ops[i].x;
            k[2].ki.dwFlags = KEYEVENTF_KEYUP;
            k[3].ki.wVk = VK_MENU;
            k[3].ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(4, k, sizeof k[0]);
            break;
        }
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
    if (argc > 1 && !strcmp(argv[1], "r1639")) {
        round1639();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "r1651")) {
        round1651();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "r1664")) {
        round1664();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "r1696")) {
        round1696();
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

/* Round r1639 (#1639, #1640): what TrackPopupMenu and TrackPopupMenuEx
 * return (and GetLastError, set to 42 before) for each way a popup ends:
 * Escape, an item chosen by keys or the mouse, a click elsewhere, a
 * grayed item, the menu bar clicked, EndMenu, a second TrackPopupMenu
 * meanwhile, the owner destroyed meanwhile, TPM_RETURNCMD and
 * TPM_NONOTIFY, bad arguments; and the menu WM_MENUSELECT names for the
 * system menu's place in the bar ("other": its item count, item 0's
 * submenu, id and state, whether it is the last one again). */
static POINT cpt;

static void other_menu(HMENU m) {
    printf(" [count %d sub0 %s id0 %x state %x %s]", GetMenuItemCount(m), menu_name(GetSubMenu(m, 0)),
           GetMenuItemID(m, 0), GetMenuState(m, 0, MF_BYPOSITION),
           !last_other ? "first" : m == last_other ? "same" : "new");
    last_other = m;
}

static void app_message(HWND hwnd, WPARAM code) {
    switch (code) {
    case 1:
        printf("  app %d destroy\n", depth);
        depth++;
        DestroyWindow(hwnd);
        depth--;
        printf("  app destroyed %d\n", !IsWindow(hwnd));
        break;
    case 2: case 4: {
        SetLastError(42);
        depth++;
        BOOL r = TrackPopupMenu(ctxm, code == 2 ? TPM_RETURNCMD : 0, cpt.x + 30, cpt.y + 30, 0, win, 0);
        depth--;
        printf("  app nested returned %d error %lu\n", r, GetLastError());
        break;
    }
    case 3:
        SetLastError(42);
        printf("  app EndMenu %d error %lu\n", EndMenu(), GetLastError());
        break;
    }
}

/* how: 0 TrackPopupMenu, 1 TrackPopupMenuEx with no TPMPARAMS, 2 with
 * cbSize 0, 3 with cbSize right and an empty rcExclude, 4 (round r1651)
 * with cbSize `cb_size` (the rest of a 1 KB block zero). */
static UINT cb_size;
static union {
    TPMPARAMS tp;
    char pad[1024];
} tpb;
static void tracked_how(HMENU menu, UINT flags, HWND owner, int how) {
    logging = 1;
    post_to = owner;
    HANDLE t = CreateThread(0, 0, helper, 0, 0, 0);
    depth++;
    SetLastError(42);
    BOOL r;
    memset(&tpb, 0, sizeof tpb);
    tpb.tp.cbSize = how == 3 ? sizeof(TPMPARAMS) : how == 4 ? cb_size : 0;
    if (how == 0)
        r = TrackPopupMenu(menu, flags, cpt.x, cpt.y, 0, owner, 0);
    else
        r = TrackPopupMenuEx(menu, flags, cpt.x, cpt.y, owner, how == 1 ? 0 : &tpb.tp);
    DWORD e = GetLastError();
    depth--;
    printf("  %s returned %d error %lu\n", how ? "TrackPopupMenuEx" : "TrackPopupMenu", r, e);
    while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
        spin(20);
    CloseHandle(t);
    spin(300);
    printf("  owner alive %d sys same %d\n", IsWindow(owner), GetSystemMenu(win, FALSE) == sysm);
    logging = 0;
}

static void keys2(const int *k, int n) {
    add(OP_WAIT, 300, 0);
    for (int i = 0; i < n; i++)
        add(OP_KEY, k[i], 0);
}

static void round1639(void) {
    r1615 = r1639 = 1;
    RECT cr, wr, item;
    GetClientRect(win, &cr);
    cpt.x = cr.right / 2;
    cpt.y = cr.bottom / 2;
    ClientToScreen(win, &cpt);
    GetWindowRect(win, &wr);
    GetMenuItemRect(win, bar, 0, &item);
    int ix = (item.left + item.right) / 2, iy = (item.top + item.bottom) / 2;
    ctxm = CreatePopupMenu();
    ctxsub = CreatePopupMenu();
    AppendMenuW(ctxsub, MF_STRING, 203, L"&Gamma");
    AppendMenuW(ctxm, MF_STRING, 201, L"&Alpha");
    AppendMenuW(ctxm, MF_POPUP, (UINT_PTR)ctxsub, L"&Beta");
    dism = CreatePopupMenu();
    AppendMenuW(dism, MF_STRING | MF_GRAYED, 204, L"&Delta");
    AppendMenuW(dism, MF_STRING, 205, L"&Epsilon");
    emptym = CreatePopupMenu();
    static const int esc[] = {VK_ESCAPE}, esc2[] = {VK_ESCAPE, VK_ESCAPE};
    static const int alpha[] = {VK_DOWN, VK_RETURN}, delta[] = {VK_DOWN, VK_RETURN, VK_ESCAPE};
    static const struct {
        const char *name;
        UINT flags;
        int how;
        const int *k;
        int n;
    } by_keys[] = {
        {"1639: flags 0, Escape", 0, 0, esc, 1},
        {"1639: TPM_RETURNCMD, Escape", TPM_RETURNCMD, 0, esc, 1},
        {"1639: TPM_RETURNCMD | TPM_NONOTIFY, Escape", TPM_RETURNCMD | TPM_NONOTIFY, 0, esc, 1},
        {"1639: TPM_RETURNCMD | TPM_NONOTIFY, Alpha chosen by Enter", TPM_RETURNCMD | TPM_NONOTIFY, 0, alpha, 2},
        {"1639: TPM_NONOTIFY, Alpha chosen by Enter", TPM_NONOTIFY, 0, alpha, 2},
        {"1639: flags 0, Alpha chosen by Enter", 0, 0, alpha, 2},
        {"1639: Ex no params, Escape", 0, 1, esc, 1},
        {"1639: Ex no params, TPM_RETURNCMD, Alpha chosen by Enter", TPM_RETURNCMD, 1, alpha, 2},
        {"1639: Ex no params, TPM_RETURNCMD, Escape", TPM_RETURNCMD, 1, esc, 1},
        {"1639: Ex cbSize 0, Escape", 0, 2, esc, 1},
        {"1639: Ex cbSize 0, TPM_RETURNCMD, Alpha chosen by Enter", TPM_RETURNCMD, 2, alpha, 2},
        {"1639: Ex params, Escape", 0, 3, esc, 1},
        {"1639: Ex params, TPM_RETURNCMD, Alpha chosen by Enter", TPM_RETURNCMD, 3, alpha, 2},
    };
    for (int i = 0; i < (int)(sizeof by_keys / sizeof by_keys[0]); i++) {
        begin(by_keys[i].name);
        keys2(by_keys[i].k, by_keys[i].n);
        tracked_how(ctxm, by_keys[i].flags, win, by_keys[i].how);
    }
    /* The mouse: Alpha clicked; a click in the client area away from it;
     * the bar's File clicked. */
    static const struct {
        const char *name;
        UINT flags;
        int x, y;
    } clicks[] = {
        {"1639: flags 0, Alpha clicked", 0, 20, 10},
        {"1639: TPM_RETURNCMD, Alpha clicked", TPM_RETURNCMD, 20, 10},
        {"1639: flags 0, the client area clicked", 0, -1, 0},
        {"1639: TPM_RETURNCMD, the client area clicked", TPM_RETURNCMD, -1, 0},
        {"1639: flags 0, the bar's File clicked", 0, -2, 0},
        {"1639: TPM_RETURNCMD, the bar's File clicked", TPM_RETURNCMD, -2, 0},
    };
    for (int i = 0; i < (int)(sizeof clicks / sizeof clicks[0]); i++) {
        begin(clicks[i].name);
        add(OP_WAIT, 300, 0);
        int x = clicks[i].x, y = clicks[i].y;
        if (x == -1)
            x = wr.right - 40, y = wr.bottom - 40;
        else if (x == -2)
            x = ix, y = iy;
        else
            x += cpt.x, y += cpt.y;
        add(OP_MOVE, x, y);
        add(OP_DOWN, 0, 0);
        add(OP_UP, 0, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        tracked_how(ctxm, clicks[i].flags, win, 0);
    }
    /* A grayed item: Enter on it, then Escape; clicked, then Escape. */
    begin("1639: flags 0, grayed Delta chosen by Enter, Escape");
    keys2(delta, 3);
    tracked_how(dism, 0, win, 0);
    begin("1639: TPM_RETURNCMD, grayed Delta chosen by Enter, Escape");
    keys2(delta, 3);
    tracked_how(dism, TPM_RETURNCMD, win, 0);
    begin("1639: flags 0, grayed Delta clicked, Escape");
    add(OP_WAIT, 300, 0);
    add(OP_MOVE, cpt.x + 20, cpt.y + 10);
    add(OP_DOWN, 0, 0);
    add(OP_UP, 0, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    tracked_how(dism, 0, win, 0);
    /* Posted to the owner while the menu is up: EndMenu, a second
     * TrackPopupMenu (Escape ends whichever is up). */
    static const struct {
        const char *name;
        UINT flags;
        int code;
    } posted[] = {
        {"1639: flags 0, EndMenu meanwhile", 0, 3},
        {"1639: TPM_RETURNCMD, EndMenu meanwhile", TPM_RETURNCMD, 3},
        {"1639: flags 0, TrackPopupMenu TPM_RETURNCMD meanwhile, Escape twice", 0, 2},
        {"1639: TPM_RETURNCMD, TrackPopupMenu 0 meanwhile, Escape twice", TPM_RETURNCMD, 4},
    };
    for (int i = 0; i < (int)(sizeof posted / sizeof posted[0]); i++) {
        begin(posted[i].name);
        add(OP_WAIT, 300, 0);
        add(OP_POST, posted[i].code, 0);
        add(OP_WAIT, 300, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        tracked_how(ctxm, posted[i].flags, win, 0);
    }
    /* The owner (another window of the thread) destroyed meanwhile. */
    HINSTANCE inst = GetModuleHandleW(0);
    static const struct {
        const char *name;
        UINT flags;
    } gone[] = {
        {"1639: flags 0, the owner destroyed meanwhile, Escape", 0},
        {"1639: TPM_RETURNCMD, the owner destroyed meanwhile, Escape", TPM_RETURNCMD},
    };
    for (int i = 0; i < 2; i++) {
        w2 = CreateWindowExW(0, L"ncmouse1600", L"W2", WS_OVERLAPPEDWINDOW, 560, 100, 300, 200, 0, 0, inst, 0);
        ShowWindow(w2, SW_SHOW);
        begin(gone[i].name);
        add(OP_WAIT, 300, 0);
        add(OP_POST, 1, 0);
        add(OP_WAIT, 300, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        tracked_how(ctxm, gone[i].flags, w2, 0);
        w2 = 0;
    }
    /* Bad arguments and odd menus (an Escape ends whatever opened). */
    static const struct {
        const char *name;
        int menu, owner;
        UINT flags;
    } bad[] = {
        {"1639: menu 0", 1, 0, 0},
        {"1639: menu 0x1234", 2, 0, 0},
        {"1639: owner 0", 0, 1, 0},
        {"1639: owner 0x1234", 0, 2, 0},
        {"1639: owner 0, TPM_RETURNCMD", 0, 1, TPM_RETURNCMD},
        {"1639: the bar tracked, Escape", 3, 0, 0},
        {"1639: an empty menu, Escape", 4, 0, 0},
        {"1639: an empty menu, TPM_RETURNCMD, Escape", 4, 0, TPM_RETURNCMD},
    };
    for (int i = 0; i < (int)(sizeof bad / sizeof bad[0]); i++) {
        begin(bad[i].name);
        keys2(esc, 1);
        HMENU m = bad[i].menu == 1 ? 0 : bad[i].menu == 2 ? (HMENU)0x1234 : bad[i].menu == 3 ? bar : bad[i].menu == 4 ? emptym : ctxm;
        HWND o = bad[i].owner == 1 ? 0 : bad[i].owner == 2 ? (HWND)0x1234 : win;
        logging = 1;
        HANDLE t = CreateThread(0, 0, helper, 0, 0, 0);
        depth++;
        SetLastError(42);
        BOOL r = TrackPopupMenu(m, bad[i].flags, cpt.x, cpt.y, 0, o, 0);
        DWORD e = GetLastError();
        depth--;
        printf("  TrackPopupMenu returned %d error %lu\n", r, e);
        while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
            spin(20);
        CloseHandle(t);
        spin(300);
        logging = 0;
    }

    /* #1640: the system menu's place in the bar, by keys and the icon. */
    printf("sys same %d\n", GetSystemMenu(win, FALSE) == sysm);
    {
        int k[] = {VK_RIGHT, VK_RIGHT, VK_ESCAPE, VK_ESCAPE};
        file_then("1640: File clicked, Right twice, Escape twice", k, 4);
        int l[] = {VK_LEFT, VK_ESCAPE, VK_ESCAPE};
        file_then("1640: File clicked, Left, Escape twice", l, 3);
    }
    begin("1640: F10, Left, Right, Escape");
    add(OP_KEY, VK_F10, 0);
    add(OP_KEY, VK_LEFT, 0);
    add(OP_KEY, VK_RIGHT, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    run();
    begin("1640: Alt+Space, Escape twice");
    add(OP_ALTKEY, VK_SPACE, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    run();
    TITLEBARINFOEX tb = {sizeof tb};
    SendMessageW(win, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
    begin("1640: the icon clicked, Escape twice");
    add(OP_MOVE, tb.rcTitleBar.left - 8, (tb.rcTitleBar.top + tb.rcTitleBar.bottom) / 2);
    add(OP_DOWN, 0, 0);
    add(OP_UP, 0, 0);
    add(OP_WAIT, 300, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    run();
    printf("sys same %d other alive %d\n", GetSystemMenu(win, FALSE) == sysm, last_other ? IsMenu(last_other) : -1);
    /* A window without a bar: Alt+Space, the icon. */
    w3 = CreateWindowExW(0, L"ncmouse1600", L"W3", WS_OVERLAPPEDWINDOW, 560, 100, 300, 200, 0, 0, inst, 0);
    sys3 = GetSystemMenu(w3, FALSE);
    ShowWindow(w3, SW_SHOW);
    static const char *w3steps[] = {"1640: no bar, Alt+Space, Escape twice", "1640: no bar, the icon clicked, Escape twice"};
    for (int i = 0; i < 2; i++) {
        printf("step %s\n", w3steps[i]);
        SetForegroundWindow(w3);
        spin(200);
        nops = 0;
        if (i == 0) {
            add(OP_ALTKEY, VK_SPACE, 0);
        } else {
            SendMessageW(w3, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
            add(OP_MOVE, tb.rcTitleBar.left - 8, (tb.rcTitleBar.top + tb.rcTitleBar.bottom) / 2);
            add(OP_DOWN, 0, 0);
            add(OP_UP, 0, 0);
            add(OP_WAIT, 300, 0);
        }
        add(OP_KEY, VK_ESCAPE, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        run();
    }
    printf("sys3 same %d other alive %d\n", GetSystemMenu(w3, FALSE) == sys3, last_other ? IsMenu(last_other) : -1);
    printf("done\n");
}

/* Round r1651 (#1651): a menu's owner destroyed while the menu is up.
 * Each message is logged with the window it went to (win, w2, w2c a
 * child of w2, wo a window owned by w2, wt the thread's window); the
 * destroy's own messages too. `doomed` is what DestroyWindow is called
 * on, by the message the step names ("app": a posted WM_APP 1). */
static const char *win_name(HWND h) {
    if (!h)
        return "0";
    if (h == win)
        return "win";
    if (h == w2)
        return "w2";
    if (h == w2c)
        return "w2c";
    if (h == wo)
        return "wo";
    if (h == wt)
        return "wt";
    return "other";
}

static void destroy_now(const char *why) {
    HWND d = doomed;
    printf("  %s %d destroy %s\n", why, depth, win_name(d));
    depth++;
    BOOL ok = DestroyWindow(d);
    depth--;
    printf("  %s destroyed %d %d\n", why, ok, !IsWindow(d));
}

/* w2 (with the bar File: Open, More > Deep; Go when `with_bar`), shown. */
static void make_w2(int with_bar) {
    HINSTANCE inst = GetModuleHandleW(0);
    bar2 = file2 = more2 = 0;
    if (with_bar) {
        bar2 = CreateMenu();
        file2 = CreatePopupMenu();
        more2 = CreatePopupMenu();
        AppendMenuW(more2, MF_STRING, 303, L"&Deep");
        AppendMenuW(file2, MF_STRING, 301, L"&Open");
        AppendMenuW(file2, MF_POPUP, (UINT_PTR)more2, L"&More");
        AppendMenuW(bar2, MF_POPUP, (UINT_PTR)file2, L"&File");
        AppendMenuW(bar2, MF_STRING, 302, L"&Go");
    }
    w2 = CreateWindowExW(0, L"ncmouse1600", L"W2", WS_OVERLAPPEDWINDOW, 560, 100, 300, 200, 0, bar2, inst, 0);
    sys2 = GetSystemMenu(w2, FALSE);
    ShowWindow(w2, SW_SHOW);
}

static void step_done(void) {
    logging = 0;
    destroy_at = 0;
    HWND ws[3] = {wo, w2c, w2};
    for (int i = 0; i < 3; i++)
        if (ws[i] && IsWindow(ws[i]))
            DestroyWindow(ws[i]);
    spin(100);
    w2 = w2c = wo = doomed = 0;
}

static HANDLE ready;
static DWORD WINAPI menu_thread(void *unused) {
    (void)unused;
    wt = CreateWindowExW(0, L"ncmouse1600", L"WT", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 560, 100, 300, 200, 0, 0,
                         GetModuleHandleW(0), 0);
    SetForegroundWindow(wt);
    SetEvent(ready);
    depth++;
    BOOL r = TrackPopupMenu(ctxm, 0, cpt.x, cpt.y, 0, wt, 0);
    depth--;
    printf("  thread TrackPopupMenu returned %d\n", r);
    return 0;
}

/* The thread's popup up, then the thread ends: `terminate` 0 by
 * ExitThread in its WM_APP 5, 1 by TerminateThread from here. */
static void thread_step(const char *name, int terminate) {
    begin(name);
    ready = CreateEventW(0, TRUE, FALSE, 0);
    logging = 1;
    HANDLE th = CreateThread(0, 0, menu_thread, 0, 0, 0);
    while (WaitForSingleObject(ready, 0) != WAIT_OBJECT_0)
        spin(10);
    post_to = wt;
    add(OP_WAIT, 300, 0);
    if (!terminate)
        add(OP_POST, 5, 0);
    add(OP_WAIT, 600, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    HANDLE t = CreateThread(0, 0, helper, 0, 0, 0);
    if (terminate) {
        spin(600);
        printf("  terminate\n");
        TerminateThread(th, 9);
    }
    while (WaitForSingleObject(th, 0) != WAIT_OBJECT_0)
        spin(20);
    while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
        spin(20);
    CloseHandle(t);
    spin(300);
    DWORD code = 0;
    GetExitCodeThread(th, &code);
    CloseHandle(th);
    CloseHandle(ready);
    printf("  thread ended %lu wt alive %d\n", code, IsWindow(wt));
    logging = 0;
    wt = 0;
}

static void round1651(void) {
    char s[128];
    r1615 = r1639 = r1651 = 1;
    RECT cr;
    GetClientRect(win, &cr);
    cpt.x = cr.right / 2;
    cpt.y = cr.bottom / 2;
    ClientToScreen(win, &cpt);
    ctxm = CreatePopupMenu();
    ctxsub = CreatePopupMenu();
    AppendMenuW(ctxsub, MF_STRING, 203, L"&Gamma");
    AppendMenuW(ctxm, MF_STRING, 201, L"&Alpha");
    AppendMenuW(ctxm, MF_POPUP, (UINT_PTR)ctxsub, L"&Beta");
    HINSTANCE inst = GetModuleHandleW(0);

    /* A popup tracked: owner 0 w2, 1 win, 2 w2c, 3 wo; doomed 0 w2, 1
     * w2c; trigger 0 WM_APP posted, 1 a timer, 2 WM_ENTERIDLE, 3
     * WM_INITMENUPOPUP, 4 WM_MENUSELECT of Alpha (Down), 5 WM_COMMAND
     * posted, 6 Beta's submenu opened then WM_APP posted; sys: w2's
     * system menu tracked. */
    static const struct {
        const char *name;
        int owner, doom, active, trigger, sys;
        UINT flags;
    } pops[] = {
        {"1651: popup, w2 inactive, posted", 0, 0, 0, 0, 0, 0},
        {"1651: popup, w2 active, posted", 0, 0, 1, 0, 0, 0},
        {"1651: popup, w2 active, timer", 0, 0, 1, 1, 0, 0},
        {"1651: popup, w2 active, WM_ENTERIDLE", 0, 0, 1, 2, 0, 0},
        {"1651: popup, w2 active, WM_INITMENUPOPUP", 0, 0, 1, 3, 0, 0},
        {"1651: popup, w2 active, WM_MENUSELECT of Alpha", 0, 0, 1, 4, 0, 0},
        {"1651: popup, w2 active, WM_COMMAND posted", 0, 0, 1, 5, 0, 0},
        {"1651: popup, w2 active, Beta's submenu open, posted", 0, 0, 1, 6, 0, 0},
        {"1651: popup TPM_NONOTIFY, w2 active, posted", 0, 0, 1, 0, 0, TPM_NONOTIFY},
        {"1651: popup TPM_RETURNCMD, w2 active, Beta's submenu open, posted", 0, 0, 1, 6, 0, TPM_RETURNCMD},
        {"1651: popup owned by win, w2 destroyed, Escape", 1, 0, 0, 0, 0, 0},
        {"1651: popup owned by w2c (w2's child), w2 destroyed", 2, 0, 1, 0, 0, 0},
        {"1651: popup owned by w2c (w2's child), w2c destroyed", 2, 1, 1, 0, 0, 0},
        {"1651: popup owned by wo (owned by w2), w2 destroyed", 3, 0, 1, 0, 0, 0},
        {"1651: w2's system menu tracked, w2 active, posted", 0, 0, 1, 0, 1, 0},
    };
    for (int i = 0; i < (int)(sizeof pops / sizeof pops[0]); i++) {
        make_w2(0);
        if (pops[i].owner == 2) {
            w2c = CreateWindowExW(0, L"ncmouse1600", L"C", WS_CHILD | WS_VISIBLE, 10, 10, 100, 80, w2, (HMENU)7, inst, 0);
        } else if (pops[i].owner == 3) {
            wo = CreateWindowExW(0, L"ncmouse1600", L"WO", WS_OVERLAPPEDWINDOW, 600, 150, 200, 150, w2, 0, inst, 0);
            ShowWindow(wo, SW_SHOW);
        }
        HWND owner = pops[i].owner == 1 ? win : pops[i].owner == 2 ? w2c : pops[i].owner == 3 ? wo : w2;
        doomed = pops[i].doom ? w2c : w2;
        begin(pops[i].name);
        if (pops[i].active) {
            SetForegroundWindow(owner);
            if (owner == w2c)
                SetForegroundWindow(w2);
            spin(200);
        }
        add(OP_WAIT, 300, 0);
        switch (pops[i].trigger) {
        case 0:
            add(OP_POST, 1, 0);
            break;
        case 1:
            SetTimer(owner, 1651, 300, 0);
            add(OP_WAIT, 300, 0);
            break;
        case 2:
            destroy_at = 1;
            break;
        case 3:
            destroy_at = 2;
            break;
        case 4:
            destroy_at = 3;
            add(OP_KEY, VK_DOWN, 0);
            break;
        case 5:
            add(OP_POSTCMD, 1651, 0);
            break;
        case 6:
            add(OP_KEY, VK_DOWN, 0);
            add(OP_KEY, VK_DOWN, 0);
            add(OP_KEY, VK_RIGHT, 0);
            add(OP_POST, 1, 0);
            break;
        }
        add(OP_WAIT, 300, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        tracked_how(pops[i].sys ? sys2 : ctxm, pops[i].flags, owner, 0);
        step_done();
    }

    /* w2's menu bar (or its system menu) up: by F10, File clicked (then
     * Down, Down, Right: More's submenu), Alt+Space, the icon clicked;
     * destroyed by a posted WM_APP, a timer or WM_ENTERIDLE. */
    static const struct {
        const char *name;
        int with_bar, how, trigger;
    } bars[] = {
        {"1651: bar, F10, posted", 1, 0, 0},
        {"1651: bar, File clicked, posted", 1, 1, 0},
        {"1651: bar, File clicked, More's submenu open, posted", 1, 2, 0},
        {"1651: bar, File clicked, timer", 1, 1, 1},
        {"1651: bar, File clicked, WM_ENTERIDLE", 1, 1, 2},
        {"1651: bar, Alt+Space, posted", 1, 3, 0},
        {"1651: bar, the icon clicked, posted", 1, 4, 0},
        {"1651: no bar, Alt+Space, posted", 0, 3, 0},
        {"1651: no bar, the icon clicked, posted", 0, 4, 0},
    };
    for (int i = 0; i < (int)(sizeof bars / sizeof bars[0]); i++) {
        make_w2(bars[i].with_bar);
        doomed = w2;
        post_to = w2;
        begin(bars[i].name);
        SetForegroundWindow(w2);
        spin(200);
        RECT item;
        TITLEBARINFOEX tb = {sizeof tb};
        switch (bars[i].how) {
        case 0:
            add(OP_KEY, VK_F10, 0);
            break;
        case 1: case 2:
            GetMenuItemRect(w2, bar2, 0, &item);
            add(OP_MOVE, (item.left + item.right) / 2, (item.top + item.bottom) / 2);
            add(OP_DOWN, 0, 0);
            add(OP_UP, 0, 0);
            if (bars[i].how == 2) {
                add(OP_KEY, VK_DOWN, 0);
                add(OP_KEY, VK_DOWN, 0);
                add(OP_KEY, VK_RIGHT, 0);
            }
            break;
        case 3:
            add(OP_ALTKEY, VK_SPACE, 0);
            break;
        case 4:
            SendMessageW(w2, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
            add(OP_MOVE, tb.rcTitleBar.left - 8, (tb.rcTitleBar.top + tb.rcTitleBar.bottom) / 2);
            add(OP_DOWN, 0, 0);
            add(OP_UP, 0, 0);
            break;
        }
        add(OP_WAIT, 300, 0);
        if (bars[i].trigger == 0)
            add(OP_POST, 1, 0);
        else if (bars[i].trigger == 1)
            SetTimer(w2, 1651, 900, 0);
        else
            destroy_at = 1;
        add(OP_WAIT, 600, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        run();
        step_done();
    }

    /* The owner's thread ends with its popup up. */
    thread_step("1651: the thread's popup, the thread ends (ExitThread)", 0);
    begin("1651: after the thread's end, TrackPopupMenu, Escape");
    {
        static const int esc[] = {VK_ESCAPE};
        keys2(esc, 1);
    }
    tracked_how(ctxm, 0, win, 0);
    thread_step("1651: the thread's popup, TerminateThread", 1);
    begin("1651: after TerminateThread, TrackPopupMenu, Escape");
    {
        static const int esc[] = {VK_ESCAPE};
        keys2(esc, 1);
    }
    tracked_how(ctxm, 0, win, 0);

    /* TrackPopupMenuEx's TPMPARAMS cbSize other than 0 and 20. */
    static const UINT sizes[] = {1, 4, 16, 19, 21, 24, 40, 0x7fffffff, 0xffffffff};
    for (int i = 0; i < (int)(sizeof sizes / sizeof sizes[0]); i++) {
        static const int esc[] = {VK_ESCAPE};
        sprintf(s, "1651: Ex cbSize %u, Escape", sizes[i]);
        begin(s);
        keys2(esc, 1);
        cb_size = sizes[i];
        tracked_how(ctxm, 0, win, 4);
    }
    printf("done\n");
}

/* Round r1664 (#1664, #1663, at the end): what a modal loop of the
 * system's does with the thread's other messages while it is up: a popup
 * tracked, the menu bar (F10, File clicked), the system menu
 * (Alt+Space), the keyboard move loop (SC_MOVE sent), the caption
 * dragged, a scroll bar's arrow held, DragDetect. Messages posted to the
 * owner (WM_APP+1, +2), to another window of the thread (w2, WM_APP+5),
 * to the thread (WM_APP+3), sent from the helper thread (WM_APP+4,
 * answered 44), the windows' timers (1664 on the owner, 1665 on w2) and
 * a thread timer with a TIMERPROC, each killed when it first comes;
 * windows invalidated (WM_PAINT); WM_KEYDOWN (Down, Escape) and WM_QUIT
 * posted. Every line once, a line that repeats the one before left out
 * (WM_ENTERIDLE, a scroll bar's repeats); `filter CODE WINDOW MESSAGE
 * wParam` is what the thread's WH_MSGFILTER hook was shown; `thread`
 * a thread message the program's own loop (`spin`) got afterwards. */
static char last1664[256];
static const int esc1664[] = {VK_ESCAPE};
static HHOOK filter_hook;
static int dd_at, hook_takes;

static const char *name1664(UINT m) {
    static char buf[16];
    if (m >= WM_APP && m < WM_APP + 16) {
        sprintf(buf, "WM_APP+%u", m - WM_APP);
        return buf;
    }
    if (r1696 && m == WM_HSCROLL)
        return "WM_HSCROLL";
    switch (m) {
#define N(x) case x: return #x;
    N(WM_ENTERIDLE) N(WM_TIMER) N(WM_PAINT) N(WM_NULL) N(WM_QUIT) N(WM_KEYDOWN) N(WM_KEYUP) N(WM_CHAR)
    N(WM_SYSKEYDOWN) N(WM_SYSKEYUP) N(WM_SYSCHAR) N(WM_LBUTTONDOWN) N(WM_LBUTTONUP) N(WM_VSCROLL)
    N(WM_ENTERMENULOOP) N(WM_EXITMENULOOP) N(WM_INITMENU) N(WM_INITMENUPOPUP) N(WM_UNINITMENUPOPUP)
    N(WM_MENUSELECT) N(WM_CAPTURECHANGED) N(WM_COMMAND) N(WM_SYSCOMMAND) N(WM_ENTERSIZEMOVE)
    N(WM_EXITSIZEMOVE) N(WM_CANCELMODE) N(WM_DESTROY) N(WM_NCLBUTTONDOWN)
#undef N
    }
    return 0;
}

static void line1664(const char *fmt, ...) {
    char b[256];
    va_list a;
    va_start(a, fmt);
    vsnprintf(b, sizeof b, fmt, a);
    va_end(a);
    if (!strcmp(b, last1664))
        return;
    strcpy(last1664, b);
    printf("%s\n", b);
}

/* A window's name, or "popup" for a menu's window. */
static const char *wname1664(HWND h) {
    WCHAR cls[16] = {0};
    const char *n = win_name(h);
    if (strcmp(n, "other"))
        return n;
    GetClassNameW(h, cls, 16);
    return !lstrcmpW(cls, L"#32768") ? "popup" : "other";
}

/* The message's words after its name. */
static void args1664(char *b, UINT m, WPARAM wp, LPARAM lp) {
    switch (m) {
    case WM_INITMENU: case WM_UNINITMENUPOPUP:
        sprintf(b, " %s", menu_name((HMENU)wp));
        break;
    case WM_INITMENUPOPUP:
        sprintf(b, " %s %d", menu_name((HMENU)wp), HIWORD(lp));
        break;
    case WM_MENUSELECT:
        sprintf(b, " %x %x %s", LOWORD(wp), HIWORD(wp), menu_name((HMENU)lp));
        break;
    case WM_ENTERIDLE:
        sprintf(b, " %Ix %s", (size_t)wp, wname1664((HWND)lp));
        break;
    case WM_CAPTURECHANGED:
        sprintf(b, " %s", wname1664((HWND)lp));
        break;
    case WM_SYSCOMMAND:
        sprintf(b, " %Ix", (size_t)(wp & 0xFFF0));
        break;
    case WM_VSCROLL: case WM_HSCROLL:
        sprintf(b, " %d", LOWORD(wp));
        break;
    case WM_PAINT: case WM_DESTROY: case WM_CANCELMODE: case WM_ENTERSIZEMOVE: case WM_EXITSIZEMOVE:
        b[0] = 0;
        break;
    default:
        sprintf(b, " %Ix", (size_t)wp);
    }
}

static LRESULT CALLBACK filter1664(int code, WPARAM wp, LPARAM lp) {
    MSG *m = (MSG *)lp;
    if (code >= 0 && logging && name1664(m->message)) {
        char b[96];
        args1664(b, m->message, m->wParam, m->lParam);
        line1664("  filter %d %s %s%s", code, wname1664(m->hwnd), name1664(m->message), b);
        /* (`hook_takes`: the hook answers 1 for WM_APP+n, WM_TIMER and
         * WM_MENUSELECT, and for WM_KEYDOWN Down.) */
        if (hook_takes && ((m->message >= WM_APP && m->message < WM_APP + 16) || m->message == WM_TIMER ||
                           m->message == WM_MENUSELECT || (m->message == WM_KEYDOWN && m->wParam == VK_DOWN))) {
            line1664("  filter took it");
            if (m->message == WM_TIMER)
                KillTimer(m->hwnd, m->wParam);
            return 1;
        }
    }
    return CallNextHookEx(filter_hook, code, wp, lp);
}

static void CALLBACK timerproc1664(HWND h, UINT m, UINT_PTR id, DWORD t) {
    (void)m;
    (void)t;
    KillTimer(h, id);
    line1664("  timerproc %d %s", depth, wname1664(h));
}

static LRESULT proc1664(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *n = name1664(msg);
    if (logging && n) {
        char b[96];
        args1664(b, msg, wp, lp);
        line1664("  msg %d %s %s%s", depth, wname1664(hwnd), n, b);
    }
    switch (msg) {
    case WM_TIMER:
        if (wp == 1664 || wp == 1665) {
            KillTimer(hwnd, wp);
            return 0;
        }
        break;
    case WM_PAINT: {
        PAINTSTRUCT ps;
        BeginPaint(hwnd, &ps);
        EndPaint(hwnd, &ps);
        return 0;
    }
    case WM_CLOSE:
        return 0;
    case WM_NOTIFY: /* round r1696: the controls' notifications */
        if (r1696 && logging && notify1696(((NMHDR *)lp)->code))
            line1664("  notify %d %s", depth, notify1696(((NMHDR *)lp)->code));
        break;
    case WM_LBUTTONDOWN:
        if (dodrag_at)
            return drag1696();
        if (dd_at) {
            POINT pt = {(short)LOWORD(lp), (short)HIWORD(lp)};
            dd_at = 0;
            ClientToScreen(hwnd, &pt);
            depth++;
            BOOL r = DragDetect(hwnd, pt);
            depth--;
            line1664("  dragdetect %d returned %d", depth, r);
            return 0;
        }
        break;
    }
    /* (Round r1696: WM_APP+9 destroys the window it is posted to.) */
    if (r1696 && msg == WM_APP + 9) {
        DestroyWindow(hwnd);
        return 0;
    }
    if (msg >= WM_APP && msg < WM_APP + 16)
        return msg == WM_APP + 4 ? 44 : 0;
    depth++;
    LRESULT r = DefWindowProcW(hwnd, msg, wp, lp);
    depth--;
    return r;
}

/* The helper's OP_DO: x's low four bits what, the rest a number. */
static void do1664(int x) {
    int arg = x >> 4;
    switch (x & 15) {
    case 0: /* posted to the owner (post_to) */
        PostMessageW(post_to, WM_APP + arg, arg, 0);
        break;
    case 1: /* posted to w2 */
        PostMessageW(w2, WM_APP + arg, arg, 0);
        break;
    case 2: /* posted to the main thread */
        PostThreadMessageW(main_tid, WM_APP + arg, arg, 0);
        break;
    case 3: { /* sent to the owner from here */
        LRESULT r = SendMessageW(post_to, WM_APP + arg, arg, 0);
        printf("  helper sent returned %Id\n", (size_t)r);
        break;
    }
    case 4: /* the owner, then w2, invalidated */
        InvalidateRect(post_to, 0, TRUE);
        if (w2)
            InvalidateRect(w2, 0, TRUE);
        break;
    case 5: /* WM_KEYDOWN posted to the owner: Down (arg 0) or Escape */
        PostMessageW(post_to, WM_KEYDOWN, arg ? VK_ESCAPE : VK_DOWN, arg ? 0x00010001 : 0x01500001);
        break;
    case 6: /* WM_QUIT posted to the main thread */
        PostThreadMessageW(main_tid, WM_QUIT, 7, 0);
        break;
    case 7: { /* round r1696: sent to the owner, given up after 3 s */
        DWORD_PTR r = 0;
        LRESULT ok = SendMessageTimeoutW(post_to, WM_APP + arg, arg, 0, SMTO_NORMAL, 3000, &r);
        printf("  helper sent returned %Id ok %d\n", (size_t)r, ok != 0);
        break;
    }
    }
}

/* The usual posts while a loop is up: WM_APP+1 to the owner, WM_APP+3
 * to the thread, WM_APP+5 to w2 (when there is one), WM_APP+2 to the
 * owner. */
static void posts1664(void) {
    add(OP_DO, 1 << 4 | 0, 0);
    add(OP_DO, 3 << 4 | 2, 0);
    if (w2)
        add(OP_DO, 5 << 4 | 1, 0);
    add(OP_DO, 2 << 4 | 0, 0);
}

/* The window timers (the owner's 1664 at `ms`, w2's 1665 a little
 * later) and the thread timer with a TIMERPROC. */
static void timers1664(HWND owner, int ms) {
    SetTimer(owner, 1664, ms, 0);
    if (w2)
        SetTimer(w2, 1665, ms + 100, 0);
    SetTimer(0, 0, ms + 200, timerproc1664);
}

static void begin1664(const char *name) {
    begin(name);
    last1664[0] = 0;
}

/* TrackPopupMenu(ctx) owned by `owner` with the helper's script; then
 * whether a WM_QUIT waits, then the program's own loop a while. */
static void tracked1664(HWND owner) {
    logging = 1;
    post_to = owner;
    HANDLE t = CreateThread(0, 0, helper, 0, 0, 0);
    depth++;
    BOOL r = TrackPopupMenu(ctxm, 0, cpt.x, cpt.y, 0, owner, 0);
    depth--;
    MSG m;
    BOOL quit = PeekMessageW(&m, 0, WM_QUIT, WM_QUIT, PM_REMOVE);
    line1664("  TrackPopupMenu returned %d quit %d %Ix", r, quit, quit ? (size_t)m.wParam : 0);
    while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
        spin(20);
    CloseHandle(t);
    spin(300);
    logging = 0;
}

/* w2, a plain window of the thread (WS_VSCROLL with `scroll`), shown
 * without activating. */
static void make_w2_1664(int scroll) {
    w2 = CreateWindowExW(0, L"ncmouse1600", L"W2", WS_OVERLAPPEDWINDOW | (scroll ? WS_VSCROLL : 0), 560, 100, 300,
                         200, 0, 0, GetModuleHandleW(0), 0);
    if (scroll)
        SetScrollRange(w2, SB_VERT, 0, 100, FALSE);
    ShowWindow(w2, SW_SHOWNOACTIVATE);
}

static void done1664(void) {
    logging = 0;
    if (w2 && IsWindow(w2))
        DestroyWindow(w2);
    w2 = 0;
    KillTimer(win, 1664);
    spin(100);
}

static void round1664(void) {
    r1615 = 1; /* (its menus' names) */
    r1664 = 1;
    main_tid = GetCurrentThreadId();
    RECT cr;
    GetClientRect(win, &cr);
    cpt.x = cr.right / 2;
    cpt.y = cr.bottom / 2;
    ClientToScreen(win, &cpt);
    ctxm = CreatePopupMenu();
    ctxsub = CreatePopupMenu();
    AppendMenuW(ctxsub, MF_STRING, 203, L"&Gamma");
    AppendMenuW(ctxm, MF_STRING, 201, L"&Alpha");
    AppendMenuW(ctxm, MF_POPUP, (UINT_PTR)ctxsub, L"&Beta");
    filter_hook = SetWindowsHookExW(WH_MSGFILTER, filter1664, 0, main_tid);
    printf("filter hook %d\n", filter_hook != 0);

    /* A popup tracked by win, w2 a window of the thread too. */
    make_w2_1664(0);
    begin1664("1664: popup, posted before TrackPopupMenu");
    PostMessageW(win, WM_APP + 1, 1, 0);
    PostThreadMessageW(main_tid, WM_APP + 3, 3, 0);
    PostMessageW(w2, WM_APP + 5, 5, 0);
    PostMessageW(win, WM_APP + 2, 2, 0);
    keys2(esc1664, 1);
    tracked1664(win);
    done1664();

    make_w2_1664(0);
    begin1664("1664: popup, posted meanwhile");
    add(OP_WAIT, 300, 0);
    posts1664();
    keys2(esc1664, 1);
    tracked1664(win);
    done1664();

    make_w2_1664(0);
    begin1664("1664: popup, timers");
    timers1664(win, 300);
    add(OP_WAIT, 900, 0);
    keys2(esc1664, 1);
    tracked1664(win);
    done1664();

    make_w2_1664(0);
    begin1664("1664: popup, sent from another thread");
    add(OP_WAIT, 300, 0);
    add(OP_DO, 4 << 4 | 3, 0);
    keys2(esc1664, 1);
    tracked1664(win);
    done1664();

    make_w2_1664(0);
    begin1664("1664: popup, windows invalidated");
    add(OP_WAIT, 300, 0);
    add(OP_DO, 4, 0);
    keys2(esc1664, 1);
    tracked1664(win);
    done1664();

    make_w2_1664(0);
    begin1664("1664: popup, WM_KEYDOWN Down then Escape posted");
    add(OP_WAIT, 300, 0);
    add(OP_DO, 0 << 4 | 5, 0);
    add(OP_WAIT, 300, 0);
    add(OP_DO, 1 << 4 | 5, 0);
    keys2(esc1664, 1);
    tracked1664(win);
    done1664();

    make_w2_1664(0);
    begin1664("1664: popup, WM_QUIT posted");
    add(OP_WAIT, 300, 0);
    add(OP_DO, 6, 0);
    keys2(esc1664, 1);
    tracked1664(win);
    done1664();

    /* win's bar and system menu: by F10, File clicked, Alt+Space. */
    for (int how = 0; how < 3; how++) {
        static const char *names[] = {"1664: bar, F10, posted and timers", "1664: bar, File clicked, posted and timers",
                                      "1664: system menu, Alt+Space, posted and timers"};
        make_w2_1664(0);
        begin1664(names[how]);
        post_to = win;
        RECT item;
        if (how == 0) {
            add(OP_KEY, VK_F10, 0);
        } else if (how == 1) {
            GetMenuItemRect(win, bar, 0, &item);
            add(OP_MOVE, (item.left + item.right) / 2, (item.top + item.bottom) / 2);
            add(OP_DOWN, 0, 0);
            add(OP_UP, 0, 0);
        } else {
            add(OP_ALTKEY, VK_SPACE, 0);
        }
        add(OP_WAIT, 300, 0);
        posts1664();
        add(OP_WAIT, 900, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        /* (the helper starts 200 ms in, its first steps 450 ms) */
        timers1664(win, 1300);
        run();
        done1664();
    }

    /* The keyboard move loop: SC_MOVE sent, Escape at the end. */
    make_w2_1664(0);
    begin1664("1664: SC_MOVE sent (keyboard move), posted and timers");
    post_to = win;
    add(OP_WAIT, 300, 0);
    posts1664();
    add(OP_WAIT, 900, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    timers1664(win, 1000);
    logging = 1;
    {
        HANDLE t = CreateThread(0, 0, helper, 0, 0, 0);
        depth++;
        LRESULT r = SendMessageW(win, WM_SYSCOMMAND, SC_MOVE, 0);
        depth--;
        line1664("  SendMessage returned %Id", (size_t)r);
        while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
            spin(20);
        CloseHandle(t);
        spin(300);
    }
    done1664();

    /* The caption pressed and dragged, held meanwhile. */
    {
        TITLEBARINFOEX tb = {sizeof tb};
        make_w2_1664(0);
        begin1664("1664: caption dragged, posted and timers");
        post_to = win;
        SendMessageW(win, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
        int x = (tb.rcTitleBar.left + tb.rcTitleBar.right) / 2 - 40, y = (tb.rcTitleBar.top + tb.rcTitleBar.bottom) / 2;
        add(OP_MOVE, x, y);
        add(OP_DOWN, 0, 0);
        add(OP_MOVE, x + 10, y);
        add(OP_WAIT, 200, 0);
        posts1664();
        add(OP_WAIT, 900, 0);
        add(OP_MOVE, x + 20, y);
        add(OP_UP, 0, 0);
        timers1664(win, 1500);
        run();
        done1664();
    }

    /* w2's scroll bar's down arrow held. */
    {
        make_w2_1664(1);
        SCROLLBARINFO sbi = {sizeof sbi};
        GetScrollBarInfo(w2, OBJID_VSCROLL, &sbi);
        begin1664("1664: scroll bar arrow held, posted and timers");
        SetForegroundWindow(w2);
        spin(200);
        post_to = w2;
        int x = (sbi.rcScrollBar.left + sbi.rcScrollBar.right) / 2, y = sbi.rcScrollBar.bottom - sbi.dxyLineButton / 2;
        add(OP_MOVE, x, y);
        add(OP_DOWN, 0, 0);
        add(OP_WAIT, 200, 0);
        add(OP_DO, 1 << 4 | 0, 0);
        add(OP_DO, 3 << 4 | 2, 0);
        add(OP_DO, 2 << 4 | 0, 0);
        add(OP_WAIT, 900, 0);
        add(OP_UP, 0, 0);
        timers1664(w2, 1400);
        run();
        done1664();
    }

    /* DragDetect from win's WM_LBUTTONDOWN: held, then moved away. */
    make_w2_1664(0);
    begin1664("1664: DragDetect, posted and timers");
    post_to = win;
    add(OP_MOVE, cpt.x, cpt.y);
    add(OP_DOWN, 0, 0);
    add(OP_WAIT, 200, 0);
    posts1664();
    add(OP_WAIT, 900, 0);
    add(OP_MOVE, cpt.x + 20, cpt.y + 20);
    add(OP_UP, 0, 0);
    dd_at = 1;
    timers1664(win, 1500);
    run();
    dd_at = 0;
    done1664();

    /* The right edge pressed and dragged (a size loop), held meanwhile. */
    make_w2_1664(0);
    begin1664("1664: right edge dragged, posted and timers");
    post_to = win;
    {
        int x = start.right - 2, y = (start.top + start.bottom) / 2;
        add(OP_MOVE, x, y);
        add(OP_DOWN, 0, 0);
        add(OP_MOVE, x + 10, y);
        add(OP_WAIT, 200, 0);
        posts1664();
        add(OP_WAIT, 900, 0);
        add(OP_MOVE, x + 20, y);
        add(OP_UP, 0, 0);
    }
    timers1664(win, 1500);
    run();
    done1664();
    SetWindowPos(win, 0, 100, 100, 400, 300, SWP_NOZORDER | SWP_NOACTIVATE);

    /* The keyboard size loop: SC_SIZE sent, Escape at the end. */
    make_w2_1664(0);
    begin1664("1664: SC_SIZE sent (keyboard size), posted and timers");
    post_to = win;
    add(OP_WAIT, 300, 0);
    posts1664();
    add(OP_WAIT, 900, 0);
    add(OP_KEY, VK_ESCAPE, 0);
    timers1664(win, 1000);
    logging = 1;
    {
        HANDLE t = CreateThread(0, 0, helper, 0, 0, 0);
        depth++;
        LRESULT r = SendMessageW(win, WM_SYSCOMMAND, SC_SIZE, 0);
        depth--;
        line1664("  SendMessage returned %Id", (size_t)r);
        while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
            spin(20);
        CloseHandle(t);
        spin(300);
    }
    done1664();

    /* The hook answers 1 for the posted messages, the timers, the
     * WM_MENUSELECTs and a WM_KEYDOWN Down posted. */
    make_w2_1664(0);
    begin1664("1664: popup, the hook takes posted messages, timers, WM_MENUSELECT, Down; Up typed");
    timers1664(win, 900);
    add(OP_WAIT, 300, 0);
    posts1664();
    add(OP_DO, 0 << 4 | 5, 0);
    add(OP_WAIT, 900, 0);
    add(OP_KEY, VK_UP, 0);
    keys2(esc1664, 1);
    hook_takes = 1;
    tracked1664(win);
    hook_takes = 0;
    done1664();
    UnhookWindowsHookEx(filter_hook);
    printf("done\n");
}

/* Round r1696 (#1696, #1687, at the end): round r1664's posts, timers,
 * sends and paints while the loops it left out run, with round r1664's
 * window procedure, hook and log (`press left dispatched` and `press
 * returned` around a press the program's loop gave a control: what comes
 * between came from the control's own loop; `notify DEPTH CODE` a
 * control's notification; `qcd DEPTH esc ESC keys KEYS` and `feedback
 * DEPTH EFFECT` DoDragDrop's calls of the drop source, `qcd-stats` how
 * many and how many after 40 ms or more without one, which depends on the
 * machine). Then the order the thread's own GetMessage and PeekMessage
 * calls give its messages in (`got HOW WINDOW MESSAGE wParam`, `none
 * HOW` when the call gave nothing): nothing dispatched but the sent
 * messages, which come in the calls. */
static int qcd_calls, qcd_long;
static DWORD qcd_last;

static const char *notify1696(int code) {
    switch (code) {
#define N(x, s) case x: return s;
    N(NM_CLICK, "NM_CLICK") N(NM_RCLICK, "NM_RCLICK") N(NM_RELEASEDCAPTURE, "NM_RELEASEDCAPTURE")
    N(LVN_BEGINDRAG, "LVN_BEGINDRAG") N(LVN_BEGINRDRAG, "LVN_BEGINRDRAG") N(TVN_BEGINDRAGW, "TVN_BEGINDRAG")
    N(TVN_BEGINRDRAGW, "TVN_BEGINRDRAG") N(HDN_BEGINTRACKW, "HDN_BEGINTRACK") N(HDN_ENDTRACKW, "HDN_ENDTRACK")
    N(HDN_TRACKW, "HDN_TRACK")
#undef N
    }
    return 0;
}

static const GUID iid_unknown1696 = {0, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID iid_dropsource1696 = {0x121, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID iid_dataobject1696 = {0x10e, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};

static HRESULT STDMETHODCALLTYPE ds_qi(IDropSource *t, REFIID riid, void **ppv) {
    *ppv = IsEqualGUID(riid, &iid_unknown1696) || IsEqualGUID(riid, &iid_dropsource1696) ? t : 0;
    return *ppv ? S_OK : E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE ds_addref(IDropSource *t) {
    (void)t;
    return 2;
}
static ULONG STDMETHODCALLTYPE ds_release(IDropSource *t) {
    (void)t;
    return 1;
}
static HRESULT STDMETHODCALLTYPE ds_qcd(IDropSource *t, BOOL esc, DWORD keys) {
    (void)t;
    DWORD now = GetTickCount();
    if (now - qcd_last >= 40)
        qcd_long++;
    qcd_last = now;
    qcd_calls++;
    line1664("  qcd %d esc %d keys %lx", depth, esc, keys);
    if (esc)
        return DRAGDROP_S_CANCEL;
    return keys & MK_LBUTTON ? S_OK : DRAGDROP_S_DROP;
}
static HRESULT STDMETHODCALLTYPE ds_feedback(IDropSource *t, DWORD effect) {
    (void)t;
    line1664("  feedback %d %lx", depth, effect);
    return DRAGDROP_S_USEDEFAULTCURSORS;
}
static IDropSourceVtbl ds_vtbl = {ds_qi, ds_addref, ds_release, ds_qcd, ds_feedback};
static IDropSource drop_source1696 = {&ds_vtbl};

static HRESULT STDMETHODCALLTYPE do_qi(IDataObject *t, REFIID riid, void **ppv) {
    *ppv = IsEqualGUID(riid, &iid_unknown1696) || IsEqualGUID(riid, &iid_dataobject1696) ? t : 0;
    return *ppv ? S_OK : E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE do_addref(IDataObject *t) {
    (void)t;
    return 2;
}
static ULONG STDMETHODCALLTYPE do_release(IDataObject *t) {
    (void)t;
    return 1;
}
static HRESULT STDMETHODCALLTYPE do_getdata(IDataObject *t, FORMATETC *f, STGMEDIUM *m) {
    (void)t, (void)f, (void)m;
    return DV_E_FORMATETC;
}
static HRESULT STDMETHODCALLTYPE do_getdatahere(IDataObject *t, FORMATETC *f, STGMEDIUM *m) {
    (void)t, (void)f, (void)m;
    return DV_E_FORMATETC;
}
static HRESULT STDMETHODCALLTYPE do_querygetdata(IDataObject *t, FORMATETC *f) {
    (void)t, (void)f;
    return DV_E_FORMATETC;
}
static HRESULT STDMETHODCALLTYPE do_canonical(IDataObject *t, FORMATETC *f, FORMATETC *o) {
    (void)t, (void)f;
    o->ptd = 0;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE do_setdata(IDataObject *t, FORMATETC *f, STGMEDIUM *m, BOOL r) {
    (void)t, (void)f, (void)m, (void)r;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE do_enum(IDataObject *t, DWORD d, IEnumFORMATETC **e) {
    (void)t, (void)d;
    *e = 0;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE do_dadvise(IDataObject *t, FORMATETC *f, DWORD a, IAdviseSink *s, DWORD *c) {
    (void)t, (void)f, (void)a, (void)s, (void)c;
    return OLE_E_ADVISENOTSUPPORTED;
}
static HRESULT STDMETHODCALLTYPE do_dunadvise(IDataObject *t, DWORD c) {
    (void)t, (void)c;
    return OLE_E_ADVISENOTSUPPORTED;
}
static HRESULT STDMETHODCALLTYPE do_enumadvise(IDataObject *t, IEnumSTATDATA **e) {
    (void)t;
    *e = 0;
    return OLE_E_ADVISENOTSUPPORTED;
}
static IDataObjectVtbl do_vtbl = {do_qi,         do_addref,  do_release, do_getdata,  do_getdatahere, do_querygetdata,
                                  do_canonical, do_setdata, do_enum,    do_dadvise, do_dunadvise,   do_enumadvise};
static IDataObject data_object1696 = {&do_vtbl};

/* win's WM_LBUTTONDOWN with `dodrag_at`: DoDragDrop. */
static LRESULT drag1696(void) {
    DWORD effect = 0;
    dodrag_at = 0;
    qcd_calls = qcd_long = 0;
    qcd_last = GetTickCount();
    depth++;
    HRESULT hr = DoDragDrop(&data_object1696, &drop_source1696, DROPEFFECT_COPY | DROPEFFECT_MOVE, &effect);
    depth--;
    line1664("  DoDragDrop %d returned %lx effect %lx", depth, (unsigned long)hr, effect);
    printf("  qcd-stats calls %d after-40ms %d\n", qcd_calls, qcd_long);
    return 0;
}

/* A child control of win's at x,y (client), w by h. */
static HWND child1696(const WCHAR *cls, DWORD style, int x, int y, int w, int h) {
    HWND c = CreateWindowExW(0, cls, L"", WS_CHILD | WS_VISIBLE | style, x, y, w, h, win, (HMENU)77,
                             GetModuleHandleW(0), 0);
    UpdateWindow(c);
    return c;
}

/* The helper's script for a press held at x,y (screen; `right`: the
 * right button), moved by `pre` pixels down and right first (0: held
 * still): round r1664's posts to post_to, w2 and the thread, a send from
 * the helper (WM_APP+4, given up after 3 s), post_to and w2 invalidated,
 * then the pointer moved by dx,dy and the button let go. The timers come
 * while the button is held. Then run(). */
static void held1696(HWND owner, int x, int y, int right, int pre, int dx, int dy) {
    post_to = owner;
    add(OP_MOVE, x, y);
    add(right ? OP_RDOWN : OP_DOWN, 0, 0);
    if (pre)
        add(OP_MOVE, x + pre, y + pre);
    add(OP_WAIT, 200, 0);
    posts1664();
    add(OP_DO, 4 << 4 | 7, 0);
    add(OP_DO, 4, 0);
    add(OP_WAIT, 900, 0);
    add(OP_MOVE, x + dx, y + dy);
    add(right ? OP_RUP : OP_UP, 0, 0);
    timers1664(owner, pre ? 1900 : 1750);
    run();
}

/* The caption's point `dx` from its middle, and a caption button's middle
 * (TITLEBARINFOEX rgrect index). */
static POINT caption1696(int dx) {
    TITLEBARINFOEX tb = {sizeof tb};
    SendMessageW(win, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
    POINT p = {(tb.rcTitleBar.left + tb.rcTitleBar.right) / 2 + dx, (tb.rcTitleBar.top + tb.rcTitleBar.bottom) / 2};
    return p;
}
static POINT button1696(int index) {
    TITLEBARINFOEX tb = {sizeof tb};
    SendMessageW(win, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
    POINT p = {(tb.rgrect[index].left + tb.rgrect[index].right) / 2, (tb.rgrect[index].top + tb.rgrect[index].bottom) / 2};
    return p;
}

static POINT screen1696(HWND h, int x, int y) {
    POINT p = {x, y};
    ClientToScreen(h, &p);
    return p;
}

/* What a GetMessage or PeekMessage call gave. */
static void got1696(const char *how, const MSG *m) {
    const char *n = name1664(m->message);
    if (n)
        printf("  got %s %s %s %Ix\n", how, wname1664(m->hwnd), n, (size_t)m->wParam);
    else
        printf("  got %s %s 0x%x %Ix\n", how, wname1664(m->hwnd), m->message, (size_t)m->wParam);
    if (m->message == WM_PAINT)
        ValidateRect(m->hwnd, 0);
    if (m->message == WM_TIMER)
        KillTimer(m->hwnd, m->wParam);
}

/* PeekMessage(hwnd, lo, hi, PM_REMOVE | flags) until it gives nothing. */
static void drain1696(const char *how, HWND h, UINT lo, UINT hi, UINT flags) {
    MSG m;
    for (int i = 0; i < 30 && PeekMessageW(&m, h, lo, hi, PM_REMOVE | flags); i++)
        got1696(how, &m);
    printf("  none %s\n", how);
}

/* One PeekMessage(hwnd, lo, hi, PM_NOREMOVE). */
static void peek1696(const char *how, HWND h, UINT lo, UINT hi) {
    MSG m;
    if (PeekMessageW(&m, h, lo, hi, PM_NOREMOVE))
        got1696(how, &m);
    else
        printf("  none %s\n", how);
}

/* A key typed (SendInput): WM_KEYDOWN and WM_KEYUP for win. */
static void key1696(WORD vk) {
    INPUT in[2];
    memset(in, 0, sizeof in);
    in[0].type = in[1].type = INPUT_KEYBOARD;
    in[0].ki.wVk = in[1].ki.wVk = vk;
    in[1].ki.dwFlags = KEYEVENTF_KEYUP;
    SendInput(2, in, sizeof in[0]);
}

static DWORD WINAPI sender1696(void *unused) {
    (void)unused;
    LRESULT r = SendMessageW(win, WM_APP + 4, 4, 0);
    printf("  sender returned %Id\n", (size_t)r);
    return 0;
}

/* The order steps' usual posts: WM_APP+1 to win, +3 to the thread, +5
 * to w2, +2 to win, +6 to the thread. */
static void posts1696(void) {
    PostMessageW(win, WM_APP + 1, 1, 0);
    PostThreadMessageW(main_tid, WM_APP + 3, 3, 0);
    PostMessageW(w2, WM_APP + 5, 5, 0);
    PostMessageW(win, WM_APP + 2, 2, 0);
    PostThreadMessageW(main_tid, WM_APP + 6, 6, 0);
}

/* Everything at once: win invalidated, its timer 7 (1 ms), WM_APP+1 to
 * win, +3 to the thread, PostQuitMessage(9), +2 to win, a key typed and
 * WM_APP+4 sent from another thread, then 200 ms for it all to come. */
static HANDLE everything1696(void) {
    InvalidateRect(win, 0, TRUE);
    SetTimer(win, 7, 1, 0);
    PostMessageW(win, WM_APP + 1, 1, 0);
    PostThreadMessageW(main_tid, WM_APP + 3, 3, 0);
    PostQuitMessage(9);
    PostMessageW(win, WM_APP + 2, 2, 0);
    key1696('A');
    HANDLE t = CreateThread(0, 0, sender1696, 0, 0, 0);
    Sleep(200);
    return t;
}

static void order_begin1696(const char *name) {
    make_w2_1664(0);
    begin1664(name);
    logging = 1;
}

static void order_end1696(HANDLE t) {
    if (t) {
        MSG m;
        while (MsgWaitForMultipleObjects(1, &t, FALSE, INFINITE, QS_SENDMESSAGE) != WAIT_OBJECT_0)
            PeekMessageW(&m, 0, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
        CloseHandle(t);
    }
    drain1696("left", 0, 0, 0, 0);
    KillTimer(win, 7);
    done1664();
}

static void round1696(void) {
    r1615 = 1; /* (its menus' names) */
    r1664 = 1;
    r1696 = 1;
    main_tid = GetCurrentThreadId();
    OleInitialize(0);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES | ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    RECT cr;
    GetClientRect(win, &cr);
    cpt.x = cr.right / 2;
    cpt.y = cr.bottom / 2;
    ClientToScreen(win, &cpt);
    ctxm = CreatePopupMenu();
    AppendMenuW(ctxm, MF_STRING, 201, L"&Alpha");
    filter_hook = SetWindowsHookExW(WH_MSGFILTER, filter1664, 0, main_tid);
    printf("filter hook %d\n", filter_hook != 0);

    /* w2's scroll bar's thumb dragged. */
    {
        make_w2_1664(1);
        begin1664("1696: scroll thumb dragged, posted, timers, sent, invalidated");
        SetForegroundWindow(w2);
        spin(200);
        SCROLLBARINFO sbi = {sizeof sbi};
        GetScrollBarInfo(w2, OBJID_VSCROLL, &sbi);
        int x = (sbi.rcScrollBar.left + sbi.rcScrollBar.right) / 2;
        int y = sbi.rcScrollBar.top + (sbi.xyThumbTop + sbi.xyThumbBottom) / 2;
        held1696(w2, x, y, 0, 10, 0, 30);
        done1664();
    }

    /* A scroll bar control of win's: its thumb dragged, its down arrow
     * held. */
    for (int part = 0; part < 2; part++) {
        make_w2_1664(0);
        begin1664(part ? "1696: scroll bar control's arrow held, posted, timers, sent, invalidated"
                       : "1696: scroll bar control's thumb dragged, posted, timers, sent, invalidated");
        HWND sb = child1696(L"SCROLLBAR", SBS_VERT, 20, 10, 20, cr.bottom - 20);
        SetScrollRange(sb, SB_CTL, 0, 100, TRUE);
        SCROLLBARINFO sbi = {sizeof sbi};
        GetScrollBarInfo(sb, OBJID_CLIENT, &sbi);
        int x = (sbi.rcScrollBar.left + sbi.rcScrollBar.right) / 2;
        int y = part ? sbi.rcScrollBar.bottom - sbi.dxyLineButton / 2
                     : sbi.rcScrollBar.top + (sbi.xyThumbTop + sbi.xyThumbBottom) / 2;
        held1696(win, x, y, 0, part ? 0 : 10, 0, part ? 0 : 30);
        DestroyWindow(sb);
        done1664();
    }

    /* The caption pressed and held still, then let go where it was; then
     * held still and moved +20 at the end; maximized, held still. */
    for (int how = 0; how < 3; how++) {
        static const char *names[] = {"1696: caption held still, posted, timers, sent, invalidated, let go",
                                      "1696: caption held still, posted, timers, sent, invalidated, moved +20",
                                      "1696: maximized caption held still, posted, timers, sent, invalidated, let go"};
        make_w2_1664(0);
        maxed = how == 2;
        begin1664(names[how]);
        POINT p = caption1696(-40);
        held1696(win, p.x, p.y, 0, 0, how == 1 ? 20 : 0, 0);
        maxed = 0;
        done1664();
    }

    /* A caption button held: Close let go on it (SC_CLOSE, WM_CLOSE
     * eaten), Maximize moved off before it is let go. */
    for (int how = 0; how < 2; how++) {
        make_w2_1664(0);
        begin1664(how ? "1696: maximize button held, posted, timers, sent, invalidated, moved off"
                      : "1696: close button held, posted, timers, sent, invalidated, let go on it");
        POINT p = button1696(how ? 3 : 5);
        held1696(win, p.x, p.y, 0, 0, how ? -80 : 0, how ? 40 : 0);
        done1664();
    }

    /* DoDragDrop from win's WM_LBUTTONDOWN: let go in win; Escape typed;
     * WM_KEYDOWN Escape posted to win; WM_QUIT posted to the thread. */
    for (int how = 0; how < 4; how++) {
        static const char *names[] = {"1696: DoDragDrop, posted, timers, sent, invalidated, let go",
                                      "1696: DoDragDrop, posted, Escape typed",
                                      "1696: DoDragDrop, posted, WM_KEYDOWN Escape posted, let go",
                                      "1696: DoDragDrop, WM_QUIT posted, let go"};
        make_w2_1664(0);
        begin1664(names[how]);
        dodrag_at = 1;
        if (how == 0) {
            held1696(win, cpt.x, cpt.y, 0, 20, 40, 40);
        } else {
            post_to = win;
            add(OP_MOVE, cpt.x, cpt.y);
            add(OP_DOWN, 0, 0);
            add(OP_MOVE, cpt.x + 20, cpt.y + 20);
            add(OP_WAIT, 200, 0);
            if (how < 3)
                posts1664();
            if (how == 1)
                add(OP_KEY, VK_ESCAPE, 0);
            else if (how == 2)
                add(OP_DO, 1 << 4 | 5, 0);
            else
                add(OP_DO, 6, 0);
            add(OP_WAIT, 600, 0);
            add(OP_MOVE, cpt.x + 40, cpt.y + 40);
            add(OP_UP, 0, 0);
            run();
            MSG m;
            BOOL quit = PeekMessageW(&m, 0, WM_QUIT, WM_QUIT, PM_REMOVE);
            printf("  quit waiting %d %Ix\n", quit, quit ? (size_t)m.wParam : 0);
        }
        dodrag_at = 0;
        done1664();
    }

    /* A list view (icon view, three items): a marquee from empty space;
     * an item pressed, held, dragged (left, then right). */
    for (int how = 0; how < 3; how++) {
        static const char *names[] = {"1696: list view marquee, posted, timers, sent, invalidated",
                                      "1696: list view item held, posted, timers, sent, invalidated, dragged",
                                      "1696: list view item right-held, posted, timers, sent, invalidated, dragged"};
        make_w2_1664(0);
        begin1664(names[how]);
        HWND lv = child1696(WC_LISTVIEWW, LVS_ICON | LVS_AUTOARRANGE, 10, 10, cr.right - 20, cr.bottom - 20);
        static const WCHAR *items[] = {L"one", L"two", L"three"};
        for (int i = 0; i < 3; i++) {
            LVITEMW it = {LVIF_TEXT};
            it.iItem = i;
            it.pszText = (WCHAR *)items[i];
            SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
        }
        spin(100);
        RECT ir = {LVIR_BOUNDS};
        SendMessageW(lv, LVM_GETITEMRECT, 0, (LPARAM)&ir);
        RECT lc;
        GetClientRect(lv, &lc);
        POINT p = how ? screen1696(lv, (ir.left + ir.right) / 2, (ir.top + ir.bottom) / 2)
                      : screen1696(lv, lc.right - 40, lc.bottom - 40);
        held1696(win, p.x, p.y, how == 2, how ? 0 : 10, how ? 40 : -60, how ? 40 : -60);
        DestroyWindow(lv);
        done1664();
    }

    /* A tree view (two items): the first pressed, held, dragged. */
    {
        make_w2_1664(0);
        begin1664("1696: tree view item held, posted, timers, sent, invalidated, dragged");
        HWND tv = child1696(WC_TREEVIEWW, TVS_HASLINES, 10, 10, cr.right - 20, cr.bottom - 20);
        HTREEITEM first = 0;
        static const WCHAR *items[] = {L"one", L"two"};
        for (int i = 0; i < 2; i++) {
            TVINSERTSTRUCTW is = {0};
            is.hInsertAfter = TVI_LAST;
            is.item.mask = TVIF_TEXT;
            is.item.pszText = (WCHAR *)items[i];
            HTREEITEM h = (HTREEITEM)SendMessageW(tv, TVM_INSERTITEMW, 0, (LPARAM)&is);
            if (!first)
                first = h;
        }
        spin(100);
        RECT ir;
        *(HTREEITEM *)&ir = first;
        SendMessageW(tv, TVM_GETITEMRECT, TRUE, (LPARAM)&ir);
        POINT p = screen1696(tv, (ir.left + ir.right) / 2, (ir.top + ir.bottom) / 2);
        held1696(win, p.x, p.y, 0, 0, 40, 40);
        DestroyWindow(tv);
        done1664();
    }

    /* A trackbar: its thumb dragged. */
    {
        make_w2_1664(0);
        begin1664("1696: trackbar thumb dragged, posted, timers, sent, invalidated");
        HWND tb = child1696(TRACKBAR_CLASSW, TBS_HORZ, 10, 10, cr.right - 20, 40);
        SendMessageW(tb, TBM_SETRANGE, TRUE, MAKELPARAM(0, 100));
        spin(100);
        RECT th;
        SendMessageW(tb, TBM_GETTHUMBRECT, 0, (LPARAM)&th);
        POINT p = screen1696(tb, (th.left + th.right) / 2, (th.top + th.bottom) / 2);
        held1696(win, p.x, p.y, 0, 10, 60, 0);
        DestroyWindow(tb);
        done1664();
    }

    /* A header (two items 100 wide): its first divider dragged. */
    {
        make_w2_1664(0);
        begin1664("1696: header divider dragged, posted, timers, sent, invalidated");
        HWND hd = child1696(WC_HEADERW, HDS_HORZ, 10, 10, cr.right - 20, 24);
        for (int i = 0; i < 2; i++) {
            HDITEMW it = {HDI_WIDTH | HDI_TEXT};
            it.cxy = 100;
            it.pszText = i ? L"two" : L"one";
            SendMessageW(hd, HDM_INSERTITEMW, i, (LPARAM)&it);
        }
        spin(100);
        RECT ir;
        SendMessageW(hd, HDM_GETITEMRECT, 0, (LPARAM)&ir);
        POINT p = screen1696(hd, ir.right, (ir.top + ir.bottom) / 2);
        held1696(win, p.x, p.y, 0, 10, 40, 0);
        DestroyWindow(hd);
        done1664();
    }

    /* The hook and the WM_MENUSELECT of a menu whose owner is destroyed
     * (WM_APP+9 posted to it), and of SC_MOUSEMENU sent with the button
     * up (nothing to track). */
    {
        make_w2_1664(0);
        begin1664("1696: popup owned by wo, wo destroyed by a posted message");
        wo = CreateWindowExW(0, L"ncmouse1600", L"WO", WS_OVERLAPPEDWINDOW, 200, 150, 300, 200, 0, 0,
                             GetModuleHandleW(0), 0);
        ShowWindow(wo, SW_SHOW);
        SetForegroundWindow(wo);
        spin(200);
        add(OP_WAIT, 300, 0);
        add(OP_DO, 9 << 4 | 0, 0);
        keys2(esc1664, 1);
        tracked1664(wo);
        printf("  wo alive %d\n", IsWindow(wo));
        wo = 0;
        done1664();
    }
    for (int how = 0; how < 2; how++) {
        static const WPARAM wps[] = {SC_MOUSEMENU, SC_MOUSEMENU | HTMENU};
        make_w2_1664(0);
        begin1664(how ? "1696: SC_MOUSEMENU | HTMENU sent, button up" : "1696: SC_MOUSEMENU sent, button up");
        post_to = win;
        add(OP_WAIT, 300, 0);
        add(OP_KEY, VK_ESCAPE, 0);
        logging = 1;
        HANDLE t = CreateThread(0, 0, helper, 0, 0, 0);
        depth++;
        LRESULT r = SendMessageW(win, WM_SYSCOMMAND, wps[how], 0);
        depth--;
        line1664("  SendMessage returned %Id", (size_t)r);
        while (WaitForSingleObject(t, 0) != WAIT_OBJECT_0)
            spin(20);
        CloseHandle(t);
        spin(300);
        done1664();
    }

    /* #1687: the order of the thread's own calls. */
    order_begin1696("1687: posted to windows and the thread, PeekMessage");
    posts1696();
    drain1696("all", 0, 0, 0, 0);
    order_end1696(0);

    order_begin1696("1687: posted to windows and the thread, GetMessage");
    posts1696();
    PostThreadMessageW(main_tid, WM_APP + 15, 15, 0);
    {
        MSG m;
        for (int i = 0; i < 30 && GetMessageW(&m, 0, 0, 0) > 0; i++) {
            got1696("get", &m);
            if (m.message == WM_APP + 15)
                break;
        }
    }
    order_end1696(0);

    order_begin1696("1687: posted, filtered by window, then (HWND)-1, then any");
    posts1696();
    drain1696("win", win, 0, 0, 0);
    drain1696("thread", (HWND)-1, 0, 0, 0);
    drain1696("all", 0, 0, 0, 0);
    order_end1696(0);

    order_begin1696("1687: posted, filtered WM_APP+2..WM_APP+5, then any");
    posts1696();
    drain1696("range", 0, WM_APP + 2, WM_APP + 5, 0);
    drain1696("all", 0, 0, 0, 0);
    order_end1696(0);

    order_begin1696("1687: posted, PM_NOREMOVE twice, for win, then removed");
    posts1696();
    peek1696("noremove", 0, 0, 0);
    peek1696("noremove", 0, 0, 0);
    peek1696("noremove-win", win, 0, 0);
    peek1696("noremove-w2", w2, 0, 0);
    drain1696("all", 0, 0, 0, 0);
    order_end1696(0);

    {
        order_begin1696("1687: everything, PeekMessage any");
        HANDLE t = everything1696();
        drain1696("all", 0, 0, 0, 0);
        order_end1696(t);
    }
    {
        order_begin1696("1687: everything, PM_QS_PAINT, PM_QS_INPUT, PM_QS_POSTMESSAGE, PM_QS_SENDMESSAGE, any");
        HANDLE t = everything1696();
        drain1696("qs-paint", 0, 0, 0, PM_QS_PAINT);
        drain1696("qs-input", 0, 0, 0, PM_QS_INPUT);
        drain1696("qs-post", 0, 0, 0, PM_QS_POSTMESSAGE);
        drain1696("qs-send", 0, 0, 0, PM_QS_SENDMESSAGE);
        drain1696("all", 0, 0, 0, 0);
        order_end1696(t);
    }
    {
        order_begin1696("1687: everything, filtered by win, WM_APP..WM_APP+15, WM_TIMER, (HWND)-1, any");
        HANDLE t = everything1696();
        drain1696("win", win, 0, 0, 0);
        drain1696("app", 0, WM_APP, WM_APP + 15, 0);
        drain1696("timer", 0, WM_TIMER, WM_TIMER, 0);
        drain1696("thread", (HWND)-1, 0, 0, 0);
        drain1696("all", 0, 0, 0, 0);
        order_end1696(t);
    }
    {
        order_begin1696("1687: everything, GetMessage");
        HANDLE t = everything1696();
        MSG m;
        for (int i = 0; i < 12; i++) {
            BOOL r = GetMessageW(&m, 0, 0, 0);
            got1696("get", &m);
            if (!r)
                break;
        }
        order_end1696(t);
    }
    {
        order_begin1696("1687: a key typed, then posted to win and the thread");
        key1696('B');
        Sleep(100);
        PostMessageW(win, WM_APP + 1, 1, 0);
        PostThreadMessageW(main_tid, WM_APP + 3, 3, 0);
        drain1696("all", 0, 0, 0, 0);
        order_end1696(0);
    }
    {
        order_begin1696("1687: timers of win, w2 and the thread, w2 invalidated, posted; for w2, WM_TIMER, any");
        UINT_PTR tt = SetTimer(0, 0, 1, 0);
        SetTimer(win, 7, 1, 0);
        SetTimer(w2, 8, 1, 0);
        InvalidateRect(w2, 0, TRUE);
        PostMessageW(win, WM_APP + 1, 1, 0);
        PostThreadMessageW(main_tid, WM_APP + 3, 3, 0);
        Sleep(100);
        drain1696("w2", w2, 0, 0, 0);
        drain1696("timer", 0, WM_TIMER, WM_TIMER, 0);
        drain1696("all", 0, 0, 0, 0);
        KillTimer(0, tt);
        KillTimer(w2, 8);
        order_end1696(0);
    }
    {
        order_begin1696("1687: PostQuitMessage, then posted; GetMessage");
        PostQuitMessage(5);
        PostMessageW(win, WM_APP + 1, 1, 0);
        PostThreadMessageW(main_tid, WM_APP + 3, 3, 0);
        MSG m;
        for (int i = 0; i < 6; i++) {
            BOOL r = GetMessageW(&m, 0, 0, 0);
            got1696("get", &m);
            if (!r)
                break;
        }
        order_end1696(0);
    }

    /* What keeps PM_QS_PAINT from giving WM_PAINT: win invalidated with
     * one other thing waiting (0 nothing, 1 posted to win, 2 posted to the
     * thread, 3 PostQuitMessage, 4 a key typed, 5 win's timer). */
    for (int what = 0; what < 6; what++) {
        static const char *names[] = {"1687: win invalidated; PM_QS_PAINT, any",
                                      "1687: win invalidated, posted to win; PM_QS_PAINT, any",
                                      "1687: win invalidated, posted to the thread; PM_QS_PAINT, any",
                                      "1687: win invalidated, PostQuitMessage; PM_QS_PAINT, any",
                                      "1687: win invalidated, a key typed; PM_QS_PAINT, any",
                                      "1687: win invalidated, its timer; PM_QS_PAINT, any"};
        order_begin1696(names[what]);
        InvalidateRect(win, 0, TRUE);
        if (what == 1)
            PostMessageW(win, WM_APP + 1, 1, 0);
        if (what == 2)
            PostThreadMessageW(main_tid, WM_APP + 3, 3, 0);
        if (what == 3)
            PostQuitMessage(9);
        if (what == 4)
            key1696('C');
        if (what == 5)
            SetTimer(win, 7, 1, 0);
        Sleep(100);
        drain1696("qs-paint", 0, 0, 0, PM_QS_PAINT);
        drain1696("all", 0, 0, 0, 0);
        order_end1696(0);
    }

    /* WM_QUIT for a call filtered by window: (HWND)-1, w2, win; then
     * against input with PM_QS_INPUT. */
    order_begin1696("1687: PostQuitMessage, posted to win; for (HWND)-1, w2, win, any");
    PostQuitMessage(9);
    PostMessageW(win, WM_APP + 1, 1, 0);
    drain1696("thread", (HWND)-1, 0, 0, 0);
    drain1696("w2", w2, 0, 0, 0);
    drain1696("win", win, 0, 0, 0);
    drain1696("all", 0, 0, 0, 0);
    order_end1696(0);

    order_begin1696("1687: PostQuitMessage, a key typed; PM_QS_INPUT, any");
    PostQuitMessage(9);
    key1696('D');
    Sleep(100);
    drain1696("qs-input", 0, 0, 0, PM_QS_INPUT);
    drain1696("all", 0, 0, 0, 0);
    order_end1696(0);

    /* The caption's wait before its press is a move: a send 150 ms after
     * the press and a post 300 ms after, both before the 550 ms. */
    make_w2_1664(0);
    begin1664("1696: caption held still, sent and posted at once, let go");
    {
        POINT p = caption1696(-40);
        post_to = win;
        add(OP_MOVE, p.x, p.y);
        add(OP_DOWN, 0, 0);
        add(OP_DO, 4 << 4 | 7, 0);
        add(OP_DO, 1 << 4 | 0, 0);
        add(OP_WAIT, 900, 0);
        add(OP_UP, 0, 0);
        run();
    }
    done1664();
    UnhookWindowsHookEx(filter_hook);
    OleUninitialize();
    printf("done\n");
}
