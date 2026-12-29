/* popid2720: menu items made with MF_POPUP or MIIM_SUBMENU and a number
   that is no menu (#2720).

   "state": AppendMenu, InsertMenu, ModifyMenu, InsertMenuItem and
   SetMenuItemInfo with a small number, a large one, a destroyed menu, a
   window, NULL, the menu itself and, to compare, a real menu: the answer and
   last error, the item count, and what GetMenuState, GetMenuItemID,
   GetSubMenu and GetMenuItemInfo then say, by position and by command.
   ModifyMenu and SetMenuItemInfo are done to a plain item and to one with a
   submenu.

   "choose": a popup of a plain item, the item in question and one with a
   real submenu, tracked with and without TPM_RETURNCMD, and a menu bar with
   such an item; the item chosen by the mouse, by Enter, by its mnemonic and
   tried with Right: the window's menu messages and the answer. How many
   pixels at the right end of each row are not its ground (the arrow) is
   counted before the choice.

   cl /MT popid2720.c user32.lib gdi32.lib */
#include <windows.h>
#include <stdio.h>

static HWND wnd;
static HMENU sub, dead, itself;

static const char *say(UINT_PTR v) {
    static char text[8][32];
    static int turn;
    char *t = text[turn++ & 7];
    if (sub && v == (UINT_PTR)sub) return "SUB";
    if (dead && v == (UINT_PTR)dead) return "DEAD";
    if (itself && v == (UINT_PTR)itself) return "ITSELF";
    if (wnd && v == (UINT_PTR)wnd) return "WND";
    /* (What the low halves of these are, as an ID or a WORD.) */
    if (sub && v == LOWORD(sub)) return "loSUB";
    if (dead && v == LOWORD(dead)) return "loDEAD";
    if (itself && v == LOWORD(itself)) return "loITSELF";
    sprintf(t, "%Ix", v);
    return t;
}

/* ---- state ---- */

static void item_line(const char *what, HMENU menu, UINT pos) {
    MENUITEMINFOW m = {0};
    WCHAR text[32] = L"";
    m.cbSize = sizeof m;
    m.fMask = MIIM_ID | MIIM_SUBMENU | MIIM_FTYPE | MIIM_STATE | MIIM_STRING;
    m.dwTypeData = text;
    m.cch = 32;
    UINT state = GetMenuState(menu, pos, MF_BYPOSITION);
    BOOL ok = GetMenuItemInfoW(menu, pos, TRUE, &m);
    printf("  %s: state=%x id=%s sub=%s info=%d type=%x fstate=%x wid=%s hsub=%s text=%ls\n", what, state, say(GetMenuItemID(menu, pos)), say((UINT_PTR)GetSubMenu(menu, pos)), ok, m.fType, m.fState, say(m.wID), say((UINT_PTR)m.hSubMenu), text);
}

static void answer(int r, HMENU menu) {
    DWORD e = GetLastError();
    printf(" = %d err=%lu count=%d\n", r, e, GetMenuItemCount(menu));
}

/* 0 plain, 1 with a submenu of its own (one item). */
static HMENU fresh(int kind) {
    HMENU m = CreatePopupMenu();
    if (kind == 0) AppendMenuW(m, MF_STRING, 0x77, L"old");
    else {
        HMENU s = CreatePopupMenu();
        AppendMenuW(s, MF_STRING, 0x99, L"in");
        AppendMenuW(m, MF_POPUP, (UINT_PTR)s, L"old");
    }
    AppendMenuW(m, MF_STRING, 0x88, L"last");
    itself = m;
    return m;
}

static void by_command(HMENU m, UINT_PTR v) {
    printf("  by command: state(value)=%x state(77)=%x state(55)=%x\n", GetMenuState(m, (UINT)v, MF_BYCOMMAND), GetMenuState(m, 0x77, MF_BYCOMMAND), GetMenuState(m, 0x55, MF_BYCOMMAND));
}

static void fill(MENUITEMINFOW *mi, UINT mask, UINT_PTR v) {
    memset(mi, 0, sizeof *mi);
    mi->cbSize = sizeof *mi;
    mi->fMask = mask;
    mi->wID = 0x55;
    mi->hSubMenu = (HMENU)v;
    mi->dwTypeData = L"new";
}

static void states(const char *name, UINT_PTR v, UINT extra) {
    HMENU m;
    MENUITEMINFOW mi;
    BOOL r;
    int own = !strcmp(name, "itself");
#define V (own ? (UINT_PTR)m : v)
#define START(kind) m = fresh(kind); SetLastError(0)
#define TITLE(what) printf("## %s %s", name, what)

    START(0); r = AppendMenuW(m, MF_POPUP | extra, V, L"new");
    TITLE("AppendMenuW"); answer(r, m); item_line("item", m, 2); by_command(m, V);
    START(0); r = AppendMenuA(m, MF_POPUP | extra, V, "new");
    TITLE("AppendMenuA"); answer(r, m); item_line("item", m, 2);
    START(0); r = InsertMenuW(m, 0, MF_BYPOSITION | MF_POPUP | extra, V, L"new");
    TITLE("InsertMenuW"); answer(r, m); item_line("item", m, 0);
    START(0); r = InsertMenuA(m, 0, MF_BYPOSITION | MF_POPUP | extra, V, "new");
    TITLE("InsertMenuA"); answer(r, m); item_line("item", m, 0);
    START(0); r = ModifyMenuW(m, 0, MF_BYPOSITION | MF_POPUP | extra, V, L"new");
    TITLE("ModifyMenuW plain"); answer(r, m); item_line("item", m, 0);
    START(1); r = ModifyMenuW(m, 0, MF_BYPOSITION | MF_POPUP | extra, V, L"new");
    TITLE("ModifyMenuW submenu"); answer(r, m); item_line("item", m, 0);
    START(1); r = ModifyMenuA(m, 0, MF_BYPOSITION | MF_POPUP | extra, V, "new");
    TITLE("ModifyMenuA submenu"); answer(r, m); item_line("item", m, 0);
    if (extra) return;

    START(0); fill(&mi, MIIM_ID | MIIM_SUBMENU | MIIM_STRING, V);
    r = InsertMenuItemW(m, 0, TRUE, &mi);
    TITLE("InsertMenuItemW id+submenu"); answer(r, m); item_line("item", m, 0);
    START(0); fill(&mi, MIIM_SUBMENU | MIIM_STRING, V);
    r = InsertMenuItemW(m, 0, TRUE, &mi);
    TITLE("InsertMenuItemW submenu"); answer(r, m); item_line("item", m, 0);
    START(0); fill(&mi, MIIM_SUBMENU, V);
    r = SetMenuItemInfoW(m, 0, TRUE, &mi);
    TITLE("SetMenuItemInfoW plain"); answer(r, m); item_line("item", m, 0);
    START(1); fill(&mi, MIIM_SUBMENU, V);
    r = SetMenuItemInfoW(m, 0, TRUE, &mi);
    TITLE("SetMenuItemInfoW submenu"); answer(r, m); item_line("item", m, 0);
    START(0); fill(&mi, MIIM_ID | MIIM_SUBMENU | MIIM_STRING, V);
    r = SetMenuItemInfoA(m, 0, TRUE, (MENUITEMINFOA *)&mi);
    TITLE("SetMenuItemInfoA id+submenu"); answer(r, m); item_line("item", m, 0);
    fflush(stdout);
}

/* An item whose submenu's handle is made a number later, and one whose text
   is changed without MF_POPUP after it was made with a number. */
static void after(void) {
    HMENU m = fresh(0);
    AppendMenuW(m, MF_POPUP, 0x1234, L"new");
    SetLastError(0);
    BOOL r = ModifyMenuW(m, 2, MF_BYPOSITION | MF_STRING, 0x66, L"newer");
    printf("## ModifyMenuW MF_STRING of a number's item"); answer(r, m); item_line("item", m, 2);
    m = fresh(1);
    SetLastError(0);
    r = ModifyMenuW(m, 0, MF_BYPOSITION | MF_STRING, 0x66, L"newer");
    printf("## ModifyMenuW MF_STRING of a submenu's item"); answer(r, m); item_line("item", m, 0);
    m = fresh(0);
    AppendMenuW(m, MF_POPUP | MF_SEPARATOR, 0x1234, NULL);
    printf("## AppendMenuW MF_POPUP|MF_SEPARATOR 1234\n"); item_line("item", m, 2);
    m = fresh(0);
    AppendMenuW(m, MF_SEPARATOR, 0, NULL);
    printf("## AppendMenuW MF_SEPARATOR\n"); item_line("item", m, 2);
    m = fresh(0);
    AppendMenuW(m, MF_POPUP, 0x1234, L"new");
    SetLastError(0);
    printf("## CheckMenuItem 1234 = %x, EnableMenuItem 1234 = %x\n", CheckMenuItem(m, 0x1234, MF_BYCOMMAND | MF_CHECKED), EnableMenuItem(m, 0x1234, MF_BYCOMMAND | MF_GRAYED)); item_line("item", m, 2);
    r = DeleteMenu(m, 0x1234, MF_BYCOMMAND);
    printf("## DeleteMenu 1234"); answer(r, m);
    fflush(stdout);
}

/* ---- choose ---- */

static const char *steps;
static HMENU tracked, bar;

static void key(int vk, int up) {
    INPUT in = {0};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = (WORD)vk;
    in.ki.wScan = (WORD)MapVirtualKeyA(vk, MAPVK_VK_TO_VSC);
    in.ki.dwFlags = (up ? KEYEVENTF_KEYUP : 0) | (vk == VK_DOWN || vk == VK_RIGHT || vk == VK_LEFT ? KEYEVENTF_EXTENDEDKEY : 0);
    SendInput(1, &in, sizeof in);
}

static void press(int vk) { key(vk, 0); key(vk, 1); }

static void click(HWND of, HMENU menu, UINT pos) {
    RECT r = {0};
    BOOL ok = GetMenuItemRect(of, menu, pos, &r);
    if (!ok) { printf("-- no rect\n"); return; }
    INPUT in[2] = {0};
    SetCursorPos((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    in[0].type = in[1].type = INPUT_MOUSE;
    in[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(2, in, sizeof in[0]);
}

/* Pixels at each row's right end that differ from the row's first one. */
static void arrows(void) {
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    int n = GetMenuItemCount(tracked);
    printf("-- right ends:");
    for (int i = 0; i < n; i++) {
        RECT r = {0};
        GetMenuItemRect(NULL, tracked, i, &r);
        int w = 24, h = r.bottom - r.top - 6, count = 0;
        BITMAPINFO bi = {0};
        DWORD *bits = NULL;
        bi.bmiHeader.biSize = sizeof bi.bmiHeader;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        HBITMAP bmp = CreateDIBSection(NULL, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
        if (!bmp) { printf(" none"); continue; }
        HGDIOBJ old = SelectObject(dc, bmp);
        BitBlt(dc, 0, 0, w, h, screen, r.right - w - 4, r.top + 3, SRCCOPY);
        GdiFlush();
        for (int p = 0; p < w * h; p++) count += (bits[p] & 0xFFFFFF) != (bits[0] & 0xFFFFFF);
        printf(" %s", count ? "marked" : "empty");
        SelectObject(dc, old);
        DeleteObject(bmp);
    }
    printf("\n");
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
}

static void step(void) {
    GUITHREADINFO g = {0};
    g.cbSize = sizeof g;
    GetGUIThreadInfo(GetCurrentThreadId(), &g);
    int in = (g.flags & GUI_INMENUMODE) != 0;
    if (!*steps) {
        if (in) { printf("-- left over, Esc\n"); press(VK_ESCAPE); }
        return;
    }
    char s = *steps++;
    switch (s) {
    case 'p': arrows(); break;
    case 'd': printf("-- Down\n"); press(VK_DOWN); break;
    case 'r': printf("-- Right\n"); press(VK_RIGHT); break;
    case 'e': printf("-- Enter\n"); press(VK_RETURN); break;
    case 'b': printf("-- B\n"); press('B'); break;
    case 'm': printf("-- click item 1\n"); click(NULL, tracked, 1); break;
    case 'M': printf("-- click bar item 1\n"); click(wnd, bar, 1); break;
    case 'B': printf("-- Alt+B\n"); key(VK_LMENU, 0); press('B'); key(VK_LMENU, 1); break;
    case 'A': printf("-- Alt+A\n"); key(VK_LMENU, 0); press('A'); key(VK_LMENU, 1); break;
    case 'C': printf("-- Alt+C\n"); key(VK_LMENU, 0); press('C'); key(VK_LMENU, 1); break;
    case 'f': printf("-- F10\n"); press(VK_F10); break;
    case 'l': printf("-- Left\n"); press(VK_LEFT); break;
    case 'w':printf("-- wait, in menu %d\n", in); break;
    }
    fflush(stdout);
}

static const char *which(HMENU m) {
    return !m ? "none" : m == tracked ? "tracked" : m == bar ? "bar" : m == sub ? "SUB" : "other";
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_TIMER: step(); return 0;
    case WM_COMMAND: printf("WM_COMMAND %Ix %Ix\n", wp, lp); return 0;
    case WM_MENUCOMMAND: printf("WM_MENUCOMMAND %Ix %s\n", wp, which((HMENU)lp)); return 0;
    case WM_INITMENUPOPUP: printf("WM_INITMENUPOPUP %s %Ix\n", which((HMENU)wp), lp); break;
    case WM_UNINITMENUPOPUP: printf("WM_UNINITMENUPOPUP %s\n", which((HMENU)wp)); break;
    case WM_MENUSELECT: printf("WM_MENUSELECT %s flags %x %s\n", say(LOWORD(wp)), HIWORD(wp), which((HMENU)lp)); break;
    case WM_MENUCHAR: printf("WM_MENUCHAR %Ix\n", wp); break;
    case WM_ENTERMENULOOP: printf("WM_ENTERMENULOOP\n"); break;
    case WM_EXITMENULOOP: printf("WM_EXITMENULOOP\n"); break;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void pump(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    for (;;) {
        MSG m;
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        DWORD now = GetTickCount();
        if ((int)(end - now) <= 0) break;
        MsgWaitForMultipleObjects(0, NULL, FALSE, end - now, QS_ALLINPUT);
    }
}

static HMENU three(int popup, UINT_PTR v, UINT extra) {
    HMENU m = popup ? CreatePopupMenu() : CreateMenu();
    AppendMenuW(m, MF_STRING, 0x21, L"&Alpha");
    AppendMenuW(m, MF_POPUP | extra, v, L"&Bravo");
    sub = CreatePopupMenu();
    AppendMenuW(sub, MF_STRING, 0x31, L"&Leaf");
    AppendMenuW(m, MF_POPUP, (UINT_PTR)sub, L"&Charlie");
    return m;
}

static void park(void) { SetCursorPos(700, 600); }

static void track(const char *name, UINT_PTR v, UINT extra, const char *how, UINT flags) {
    park();
    tracked = three(1, v, extra);
    steps = how;
    printf("## track %s flags %x steps %s\n", name, flags, how);
    SetTimer(wnd, 1, 250, NULL);
    SetLastError(0);
    int r = TrackPopupMenuEx(tracked, flags, 150, 150, wnd, NULL);
    printf("TrackPopupMenuEx = %s err=%lu\n", say(r), GetLastError());
    steps = "";
    pump(100);
    KillTimer(wnd, 1);
    DestroyMenu(tracked);
    tracked = NULL;
    fflush(stdout);
}

static void on_bar(const char *name, UINT_PTR v, UINT extra, const char *how) {
    park();
    bar = three(0, v, extra);
    SetMenu(wnd, bar);
    pump(100);
    steps = how;
    printf("## bar %s steps %s\n", name, how);
    SetTimer(wnd, 1, 250, NULL);
    pump(250 * ((DWORD)strlen(how) + 4));
    KillTimer(wnd, 1);
    SetMenu(wnd, NULL);
    DestroyMenu(bar);
    bar = NULL;
    fflush(stdout);
}

static HMENU destroyed(void) {
    HMENU m = CreatePopupMenu();
    AppendMenuW(m, MF_STRING, 0x41, L"&Gone");
    DestroyMenu(m);
    return m;
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(150000);
    printf("== watchdog: still running after 150 s\n");
    fflush(stdout);
    ExitProcess(3);
}

int main(void) {
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"popid2720";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassW(&wc);
    steps = "";
    SystemParametersInfoW(SPI_SETMENUANIMATION, 0, (void *)FALSE, 0);
    SystemParametersInfoW(SPI_SETSELECTIONFADE, 0, (void *)FALSE, 0);
    wnd = CreateWindowExW(0, L"popid2720", L"popid2720", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 500, 400, NULL, NULL, wc.hInstance, NULL);

    printf("#### state\n");
    sub = CreatePopupMenu();
    AppendMenuW(sub, MF_STRING, 0x31, L"leaf");
    dead = destroyed();
    states("number 10", 0x10, 0);
    states("number 12345678", 0x12345678, 0);
    states("number fffffff0", (UINT_PTR)(INT_PTR)-16, 0);
    states("destroyed", (UINT_PTR)dead, 0);
    states("window", (UINT_PTR)wnd, 0);
    states("null", 0, 0);
    states("real", (UINT_PTR)sub, 0);
    states("number 10 grayed+checked", 0x10, MF_GRAYED | MF_CHECKED);
    after();

    printf("#### choose\n");
    dead = NULL;
    SetForegroundWindow(wnd);
    pump(500);
    printf("foreground %d\n", GetForegroundWindow() == wnd);
    static const char *const hows[] = {"pm", "pdde", "b", "ddrwe"};
    for (int i = 0; i < 4; i++) {
        track("number 10", 0x10, 0, hows[i], TPM_RETURNCMD);
        track("number 10", 0x10, 0, hows[i], 0);
    }
    track("number 10 as foobar2000", 0x10, 0, "pm", 0x1C0);
    track("number 10 grayed", 0x10, MF_GRAYED, "pbw", TPM_RETURNCMD);
    track("number 12345678", 0x12345678, 0, "b", TPM_RETURNCMD);
    track("number 12345678", 0x12345678, 0, "b", 0);
    dead = destroyed();
    track("destroyed", (UINT_PTR)dead, 0, "pmw", TPM_RETURNCMD);
    dead = destroyed();
    track("destroyed", (UINT_PTR)dead, 0, "b", 0);
    track("null", 0, 0, "pmw", TPM_RETURNCMD);
    track("null", 0, 0, "b", 0);
    dead = NULL;
    static const char *const bars[] = {"M", "B", "A", "fre", "frb", "frdw", "Clew", "Cldw", "Clbw"};
    for (int i = 0; i < 9; i++) on_bar("number 10", 0x10, 0, bars[i]);
    on_bar("null", 0, 0, "B");
    on_bar("null", 0, 0, "M");
    on_bar("number 10 grayed", 0x10, MF_GRAYED, "Bw");
    on_bar("number 10 grayed", 0x10, MF_GRAYED, "frew");
    on_bar("number 10 grayed", 0x10, MF_GRAYED, "Mw");
    printf("#### itself\n");
    fflush(stdout);
    states("itself", 0, 0);
    return 0;
}
