/* What Windows' MDI does in three places the first probe (mdi1057.c)
 * left (#1557, #1555, #1554):
 *
 *   mdi1557.exe m   what GetMenuItemInfo answers for the items a maximized
 *                   child puts in the frame's menu bar (hbmpItem,
 *                   dwItemData, MIIM_TYPE alone, the old 44-byte
 *                   MENUITEMINFO), and for items of a menu of the probe's
 *                   own made with bitmaps, owner data and HBMMENU_* values
 *                   (AppendMenu, InsertMenuItem, SetMenuItemInfo,
 *                   ModifyMenu).
 *   mdi1557.exe s   an MDICLIENT made with WS_HSCROLL | WS_VSCROLL (and
 *                   without, and with MDIS_ALLCHILDSTYLES): its scroll bars
 *                   as a child is moved out of its area, what WM_HSCROLL and
 *                   WM_VSCROLL do to the children, the bars after tile,
 *                   cascade, maximize, icon arrange and a smaller frame,
 *                   CalcChildScroll and ScrollChildren.
 *   mdi1557.exe w   the "More Windows..." item and its dialog: when the
 *                   Window menu gets it, the dialog DefFrameProc opens for
 *                   its id (its caption, styles, place, controls, the list's
 *                   contents and selection, the template it is made from),
 *                   and what OK, a double click, Cancel and the keyboard do.
 *   mdi1557.exe x   what those left open: items with text and a bitmap
 *                   made three ways, the page step of the MDICLIENT's
 *                   scrolling, icons and hidden children in its range, the
 *                   Window menu with hidden and disabled children.
 *
 *   cl /nologo /W3 /MT mdi1557.c user32.lib gdi32.lib
 *
 * No manifest. Windows are named (frame, client, childA.., dialog, the
 * dialog's controls by class and id), menus too (bar, file, window,
 * sysA.., own), bitmaps the probe made bm1 and bm2, others as numbers. */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

static HINSTANCE inst;
static HWND frame, client;
static HMENU bar, window_menu, file_menu, own_menu;
static HBITMAP bm1, bm2;
static WNDPROC client_old;
static DWORD client_style;
static int logging;

#define MAX_CHILDREN 16
static HWND children[MAX_CHILDREN];
static int child_count;
static HMENU sysmenus[MAX_CHILDREN];
static HWND dialog;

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
    if (dialog && h == dialog)
        return "dialog";
    for (int i = 0; i < child_count; i++) {
        if (h == children[i]) {
            sprintf(buf, "child%c", 'A' + i);
            return buf;
        }
    }
    if (dialog && GetParent(h) == dialog) {
        wchar_t cls[64];
        GetClassNameW(h, cls, 64);
        sprintf(buf, "%ls%d", cls, GetDlgCtrlID(h));
        return buf;
    }
    if (!IsWindow(h)) {
        sprintf(buf, "?gone");
        return buf;
    }
    wchar_t cls[64];
    GetClassNameW(h, cls, 64);
    sprintf(buf, "?%ls", cls);
    return buf;
}

static const char *menu_name(HMENU m, char *buf) {
    if (!m)
        return "0";
    if (m == bar)
        return "bar";
    if (m == file_menu)
        return "file";
    if (m == window_menu)
        return "window";
    if (m == own_menu)
        return "own";
    for (int i = 0; i < child_count; i++) {
        if (sysmenus[i] && m == sysmenus[i]) {
            sprintf(buf, "sys%c", 'A' + i);
            return buf;
        }
    }
    sprintf(buf, "?menu%d", IsMenu(m) ? GetMenuItemCount(m) : -1);
    return buf;
}

static const char *bitmap_name(ULONG_PTR b, char *buf) {
    if (b && b == (ULONG_PTR)bm1)
        return "bm1";
    if (b && b == (ULONG_PTR)bm2)
        return "bm2";
    sprintf(buf, "%Ix", (size_t)b);
    return buf;
}

/* Item data: a window by name, else the number. */
static const char *data_name(ULONG_PTR d, char *buf) {
    if (d > 0x10000 && IsWindow((HWND)d))
        return name_of((HWND)d, buf);
    sprintf(buf, "%Ix", (size_t)d);
    return buf;
}

static const char *msg_name(UINT m) {
    static char buf[16];
    switch (m) {
#define N(x) case x: return #x;
        N(WM_CREATE) N(WM_DESTROY) N(WM_MOVE) N(WM_SIZE) N(WM_ACTIVATE) N(WM_SETFOCUS) N(WM_KILLFOCUS)
        N(WM_ENABLE) N(WM_SETTEXT) N(WM_CLOSE) N(WM_SHOWWINDOW) N(WM_CHILDACTIVATE) N(WM_GETMINMAXINFO)
        N(WM_WINDOWPOSCHANGING) N(WM_WINDOWPOSCHANGED) N(WM_NCCREATE) N(WM_NCDESTROY) N(WM_NCCALCSIZE)
        N(WM_NCACTIVATE) N(WM_COMMAND) N(WM_SYSCOMMAND) N(WM_HSCROLL) N(WM_VSCROLL) N(WM_TIMER)
        N(WM_MDICREATE) N(WM_MDIDESTROY) N(WM_MDIACTIVATE) N(WM_MDIRESTORE) N(WM_MDINEXT) N(WM_MDIMAXIMIZE)
        N(WM_MDITILE) N(WM_MDICASCADE) N(WM_MDIICONARRANGE) N(WM_MDIGETACTIVE) N(WM_MDISETMENU)
        N(WM_MDIREFRESHMENU) N(WM_STYLECHANGING) N(WM_STYLECHANGED) N(WM_ENTERIDLE) N(WM_INITMENU)
        N(WM_INITMENUPOPUP) N(WM_PARENTNOTIFY) N(WM_ACTIVATEAPP) N(WM_MOUSEACTIVATE) N(WM_QUERYOPEN)
        N(WM_SETREDRAW) N(WM_CANCELMODE) N(WM_ENTERSIZEMOVE) N(WM_EXITSIZEMOVE) N(WM_SETFONT)
        N(WM_CAPTURECHANGED) N(WM_SETICON) N(WM_NOTIFYFORMAT) N(WM_CONTEXTMENU)
#undef N
    case 0x003F: return "WM_MDICALCCHILDSCROLL";
    }
    sprintf(buf, "0x%04X", m);
    return buf;
}

static int noise(UINT m) {
    switch (m) {
    case WM_PAINT: case WM_NCPAINT: case WM_ERASEBKGND: case WM_GETICON: case WM_NCHITTEST:
    case WM_SETCURSOR: case WM_MOUSEMOVE: case WM_NCMOUSEMOVE: case WM_GETOBJECT: case WM_SYNCPAINT:
    case WM_GETTEXT: case WM_GETTEXTLENGTH: case WM_CTLCOLOREDIT: case WM_CTLCOLORSTATIC:
    case WM_CTLCOLORLISTBOX: case WM_CTLCOLORBTN: case WM_CTLCOLORDLG:
    case WM_NCMOUSELEAVE: case WM_MOUSELEAVE: case WM_PRINTCLIENT: case 0x0090:
    case 0x0091: case 0x0092: case 0x0093: case 0x0094: case 0x00AE: case 0x00AF: case 0x031E: case 0x031F:
    case 0x0320: case WM_GETDLGCODE: case WM_INPUTLANGCHANGE: case WM_QUERYUISTATE: case WM_UPDATEUISTATE:
    case WM_CHANGEUISTATE: case WM_IME_SETCONTEXT: case WM_IME_NOTIFY:
        return 1;
    }
    return (m >= 0x0281 && m <= 0x0291) || (m >= 0x010D && m <= 0x010F) || m == 0x0118 || m >= 0xC000;
}

static void log_msg(HWND h, UINT m, WPARAM wp, LPARAM lp) {
    if (!logging || noise(m))
        return;
    char a[64], b[64];
    printf("  msg %s %s", name_of(h, a), msg_name(m));
    switch (m) {
    case WM_WINDOWPOSCHANGING: case WM_WINDOWPOSCHANGED: {
        WINDOWPOS *p = (WINDOWPOS *)lp;
        printf(" %d,%d %dx%d flags %04X", p->x, p->y, p->cx, p->cy, p->flags);
        break;
    }
    case WM_SIZE: case WM_MOVE:
        printf(" %Ix %d,%d", (size_t)wp, (short)LOWORD(lp), (short)HIWORD(lp));
        break;
    case WM_STYLECHANGING: case WM_STYLECHANGED: {
        STYLESTRUCT *s = (STYLESTRUCT *)lp;
        printf(" %Id %08lX %08lX", (ptrdiff_t)wp, s->styleOld, s->styleNew);
        break;
    }
    case WM_MDIACTIVATE:
        if (h == client)
            printf(" %s %Ix", name_of((HWND)wp, a), (size_t)lp);
        else
            printf(" %s %s", name_of((HWND)wp, a), name_of((HWND)lp, b));
        break;
    case WM_SETFOCUS: case WM_KILLFOCUS: case WM_MDIDESTROY: case WM_MDIRESTORE: case WM_MDIMAXIMIZE:
        printf(" %s", name_of((HWND)wp, a));
        break;
    case WM_ENTERIDLE:
        printf(" %Ix %s", (size_t)wp, name_of((HWND)lp, a));
        break;
    case WM_COMMAND:
        printf(" %Ix %s", (size_t)wp, name_of((HWND)lp, a));
        break;
    case WM_NCCREATE: case WM_CREATE: {
        CREATESTRUCTW *cs = (CREATESTRUCTW *)lp;
        printf(" %d,%d %dx%d style %08lX ex %08lX", cs->x, cs->y, cs->cx, cs->cy, cs->style, cs->dwExStyle);
        break;
    }
    case WM_HSCROLL: case WM_VSCROLL: case WM_SYSCOMMAND: case WM_TIMER: case WM_SHOWWINDOW: case WM_NCACTIVATE:
    case WM_CHILDACTIVATE: case WM_NCCALCSIZE: case WM_MDITILE: case WM_MDICASCADE: case 0x003F:
        printf(" %Ix %Ix", (size_t)wp, (size_t)lp);
        break;
    }
    printf("\n");
}

static LRESULT CALLBACK frame_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    log_msg(hwnd, msg, wp, lp);
    if (msg == WM_CREATE) {
        frame = hwnd;
        CLIENTCREATESTRUCT ccs = {window_menu, 0xFF00};
        client = CreateWindowExW(WS_EX_CLIENTEDGE, L"MDICLIENT", 0, WS_CHILD | WS_CLIPCHILDREN | WS_VISIBLE | client_style, 0, 0, 0, 0, hwnd, (HMENU)0xCAC, inst, &ccs);
        return 0;
    }
    return DefFrameProcW(hwnd, client, msg, wp, lp);
}

static LRESULT CALLBACK client_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    log_msg(hwnd, msg, wp, lp);
    LRESULT r = CallWindowProcW(client_old, hwnd, msg, wp, lp);
    if (logging && (msg == WM_HSCROLL || msg == WM_VSCROLL || msg == 0x003F))
        printf("  ret client %s %Ix\n", msg_name(msg), (size_t)r);
    return r;
}

static LRESULT CALLBACK child_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NCCREATE && child_count < MAX_CHILDREN && !(child_count && children[child_count - 1] == hwnd))
        children[child_count++] = hwnd;
    log_msg(hwnd, msg, wp, lp);
    return DefMDIChildProcW(hwnd, msg, wp, lp);
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(150000);
    printf("watchdog\n");
    ExitProcess(3);
}

static void make_frame(DWORD style) {
    client_style = style;
    child_count = 0;
    memset(children, 0, sizeof children);
    memset(sysmenus, 0, sizeof sysmenus);
    bar = CreateMenu();
    file_menu = CreatePopupMenu();
    AppendMenuW(file_menu, MF_STRING, 10, L"&New");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)file_menu, L"&File");
    window_menu = CreatePopupMenu();
    AppendMenuW(window_menu, MF_STRING, 100, L"&Tile");
    AppendMenuW(window_menu, MF_STRING, 101, L"&Cascade");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)window_menu, L"&Window");
    CreateWindowExW(0, L"Mdi1557Frame", L"Frame", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 100, 100, 600, 400, 0, bar, inst, 0);
    client_old = (WNDPROC)SetWindowLongPtrW(client, GWLP_WNDPROC, (LONG_PTR)client_proc);
    ShowWindow(frame, SW_SHOW);
    SetForegroundWindow(frame);
    spin(200);
}

static HWND make_child(const wchar_t *title, int x, int y, int cx, int cy, DWORD style) {
    MDICREATESTRUCTW mc = {L"Mdi1557Child", title, inst, x, y, cx, cy, style, 0};
    HWND h = (HWND)SendMessageW(client, WM_MDICREATE, 0, (LPARAM)&mc);
    for (int i = 0; i < child_count; i++)
        if (children[i] == h && !sysmenus[i])
            sysmenus[i] = GetSystemMenu(h, FALSE);
    return h;
}

static void end_frame(void) {
    logging = 0;
    DestroyWindow(frame);
    frame = client = 0;
    spin(100);
}

/* ── Round m: menu items (#1557) ─────────────────────────────────────── */

static void item_full(HMENU m, int i) {
    wchar_t text[128];
    MENUITEMINFOW mi;
    char a[64], b[64], c[64], d[64], e[64];
    memset(&mi, 0, sizeof mi);
    wcscpy(text, L"(untouched)");
    mi.cbSize = sizeof mi;
    mi.fMask = MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_STRING | MIIM_BITMAP | MIIM_SUBMENU | MIIM_DATA | MIIM_CHECKMARKS;
    mi.dwTypeData = text;
    mi.cch = 128;
    BOOL r = GetMenuItemInfoW(m, i, TRUE, &mi);
    printf("   %d all: ret %d type %04X state %04X id %04X sub %s checked %s unchecked %s data %s bitmap %s cch %u \"%ls\"\n", i, r, mi.fType, mi.fState, mi.wID,
           menu_name(mi.hSubMenu, a), bitmap_name((ULONG_PTR)mi.hbmpChecked, b), bitmap_name((ULONG_PTR)mi.hbmpUnchecked, c), data_name(mi.dwItemData, d),
           bitmap_name((ULONG_PTR)mi.hbmpItem, e), mi.cch, text);
    /* MIIM_TYPE alone: dwTypeData the text or, for a bitmap item, the bitmap. */
    memset(&mi, 0, sizeof mi);
    wcscpy(text, L"(untouched)");
    mi.cbSize = sizeof mi;
    mi.fMask = MIIM_TYPE;
    mi.dwTypeData = text;
    mi.cch = 128;
    r = GetMenuItemInfoW(m, i, TRUE, &mi);
    printf("   %d type: ret %d type %04X typedata %s cch %u bitmap %s \"%ls\"\n", i, r, mi.fType, mi.dwTypeData == text ? "buffer" : bitmap_name((ULONG_PTR)mi.dwTypeData, a), mi.cch,
           bitmap_name((ULONG_PTR)mi.hbmpItem, b), text);
    /* The 44-byte MENUITEMINFO (no hbmpItem): what it answers and whether
     * the field past it is written. */
    struct {
        MENUITEMINFOW mi;
        ULONG_PTR guard[2];
    } old;
    memset(&old, 0xCC, sizeof old);
    old.mi.cbSize = FIELD_OFFSET(MENUITEMINFOW, hbmpItem);
    old.mi.fMask = MIIM_FTYPE | MIIM_ID | MIIM_DATA | MIIM_BITMAP;
    old.mi.dwTypeData = 0;
    old.mi.cch = 0;
    SetLastError(0);
    r = GetMenuItemInfoW(m, i, TRUE, &old.mi);
    printf("   %d old size %u, MIIM_BITMAP asked: ret %d error %lu type %04X id %04X data %s hbmpItem field %s\n", i, old.mi.cbSize, r, GetLastError(), r ? old.mi.fType : 0,
           r ? old.mi.wID : 0, r ? data_name(old.mi.dwItemData, a) : "-", bitmap_name((ULONG_PTR)old.mi.hbmpItem, b));
    memset(&old, 0xCC, sizeof old);
    old.mi.cbSize = FIELD_OFFSET(MENUITEMINFOW, hbmpItem);
    old.mi.fMask = MIIM_TYPE | MIIM_ID | MIIM_DATA;
    old.mi.dwTypeData = text;
    old.mi.cch = 128;
    wcscpy(text, L"(untouched)");
    SetLastError(0);
    r = GetMenuItemInfoW(m, i, TRUE, &old.mi);
    printf("   %d old size, MIIM_TYPE: ret %d error %lu type %04X id %04X data %s typedata %s hbmpItem field %s \"%ls\"\n", i, r, GetLastError(), r ? old.mi.fType : 0, r ? old.mi.wID : 0,
           r ? data_name(old.mi.dwItemData, a) : "-", old.mi.dwTypeData == text ? "buffer" : bitmap_name((ULONG_PTR)old.mi.dwTypeData, c), bitmap_name((ULONG_PTR)old.mi.hbmpItem, b), text);
    wchar_t s[64] = L"(untouched)";
    int n = GetMenuStringW(m, i, s, 64, MF_BYPOSITION);
    printf("   %d GetMenuState %04X GetMenuItemID %d GetMenuString %d \"%ls\" GetSubMenu %s\n", i, GetMenuState(m, i, MF_BYPOSITION), (int)GetMenuItemID(m, i), n, s,
           menu_name(GetSubMenu(m, i), a));
}

static void items(const char *what, HMENU m) {
    int n = GetMenuItemCount(m);
    printf("  %s: %d items\n", what, n);
    for (int i = 0; i < n; i++)
        item_full(m, i);
}

static void insert(HMENU m, UINT mask, UINT type, UINT id, const wchar_t *text, HBITMAP bitmap, ULONG_PTR data) {
    MENUITEMINFOW mi;
    memset(&mi, 0, sizeof mi);
    mi.cbSize = sizeof mi;
    mi.fMask = mask;
    mi.fType = type;
    mi.wID = id;
    mi.dwTypeData = (LPWSTR)text;
    mi.hbmpItem = bitmap;
    mi.dwItemData = data;
    BOOL r = InsertMenuItemW(m, GetMenuItemCount(m), TRUE, &mi);
    printf("  InsertMenuItem mask %04X type %04X id %u returned %d\n", mask, type, id, r);
}

static void set_info(HMENU m, int pos, UINT mask, UINT type, const wchar_t *text, HBITMAP bitmap, ULONG_PTR data) {
    MENUITEMINFOW mi;
    memset(&mi, 0, sizeof mi);
    mi.cbSize = sizeof mi;
    mi.fMask = mask;
    mi.fType = type;
    mi.dwTypeData = (LPWSTR)text;
    mi.hbmpItem = bitmap;
    mi.dwItemData = data;
    BOOL r = SetMenuItemInfoW(m, pos, TRUE, &mi);
    printf("  SetMenuItemInfo %d mask %04X type %04X returned %d\n", pos, mask, type, r);
}

static void round_m(void) {
    make_frame(0);
    printf("step two children, B maximized\n");
    make_child(L"A", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0);
    HWND b = make_child(L"B", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0);
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)b, 0);
    spin(150);
    items("bar", GetMenu(frame));
    printf("step A activated, maximized\n");
    SendMessageW(client, WM_MDIACTIVATE, (WPARAM)children[0], 0);
    spin(150);
    items("bar", GetMenu(frame));
    printf("step restored\n");
    SendMessageW(client, WM_MDIRESTORE, (WPARAM)children[0], 0);
    spin(150);
    items("bar", GetMenu(frame));
    end_frame();

    printf("step a menu of the probe's own\n");
    bm1 = CreateBitmap(8, 8, 1, 1, 0);
    bm2 = CreateBitmap(16, 8, 1, 1, 0);
    own_menu = CreatePopupMenu();
    printf("  AppendMenu string %d\n", AppendMenuW(own_menu, MF_STRING, 1, L"one"));
    printf("  AppendMenu MF_BITMAP bm1 %d\n", AppendMenuW(own_menu, MF_BITMAP, 2, (LPCWSTR)bm1));
    printf("  AppendMenu MF_OWNERDRAW 1234 %d\n", AppendMenuW(own_menu, MF_OWNERDRAW, 3, (LPCWSTR)0x1234));
    printf("  AppendMenu MF_BITMAP HBMMENU_MBAR_CLOSE %d\n", AppendMenuW(own_menu, MF_BITMAP, 4, (LPCWSTR)HBMMENU_MBAR_CLOSE));
    insert(own_menu, MIIM_ID | MIIM_STRING | MIIM_BITMAP | MIIM_DATA, 0, 5, L"five", HBMMENU_MBAR_RESTORE, 0x5678);
    insert(own_menu, MIIM_ID | MIIM_BITMAP, 0, 6, 0, HBMMENU_SYSTEM, 0);
    insert(own_menu, MIIM_ID | MIIM_TYPE, MFT_BITMAP, 7, (const wchar_t *)bm2, 0, 0);
    insert(own_menu, MIIM_ID | MIIM_FTYPE | MIIM_BITMAP, MFT_STRING, 8, 0, bm1, 0);
    insert(own_menu, MIIM_ID | MIIM_STRING | MIIM_DATA | MIIM_FTYPE, MFT_OWNERDRAW, 9, L"nine", 0, 0x9999);
    items("own", own_menu);
    printf("step SetMenuItemInfo\n");
    set_info(own_menu, 0, MIIM_BITMAP | MIIM_DATA, 0, 0, HBMMENU_POPUP_CLOSE, 0xABCD);
    set_info(own_menu, 1, MIIM_STRING, 0, L"two", 0, 0);
    set_info(own_menu, 2, MIIM_DATA, 0, 0, 0, 0x4321);
    set_info(own_menu, 4, MIIM_BITMAP, 0, 0, 0, 0);
    set_info(own_menu, 6, MIIM_TYPE, MFT_STRING, L"seven", 0, 0);
    set_info(own_menu, 7, MIIM_TYPE, MFT_BITMAP, (const wchar_t *)bm2, 0, 0);
    items("own", own_menu);
    printf("step ModifyMenu\n");
    printf("  ModifyMenu 0 MF_STRING %d\n", ModifyMenuW(own_menu, 0, MF_BYPOSITION | MF_STRING, 1, L"uno"));
    printf("  ModifyMenu 1 MF_BITMAP bm2 %d\n", ModifyMenuW(own_menu, 1, MF_BYPOSITION | MF_BITMAP, 2, (LPCWSTR)bm2));
    printf("  ModifyMenu 2 MF_STRING %d\n", ModifyMenuW(own_menu, 2, MF_BYPOSITION | MF_STRING, 3, L"tres"));
    printf("  ModifyMenu 3 MF_OWNERDRAW 77 %d\n", ModifyMenuW(own_menu, 3, MF_BYPOSITION | MF_OWNERDRAW, 4, (LPCWSTR)0x77));
    items("own", own_menu);
}

/* ── Round s: the MDICLIENT's scroll bars (#1555) ────────────────────── */

static void bar_state(const char *what, int which) {
    SCROLLINFO si;
    memset(&si, 0, sizeof si);
    si.cbSize = sizeof si;
    si.fMask = SIF_ALL;
    SetLastError(0);
    BOOL r = GetScrollInfo(client, which, &si);
    SCROLLBARINFO sb;
    memset(&sb, 0, sizeof sb);
    sb.cbSize = sizeof sb;
    BOOL rb = GetScrollBarInfo(client, which == SB_HORZ ? OBJID_HSCROLL : OBJID_VSCROLL, &sb);
    printf("  %s: ret %d error %lu min %d max %d page %u pos %d track %d; bar info %d state %08lX\n", what, r, GetLastError(), si.nMin, si.nMax, si.nPage, si.nPos, si.nTrackPos, rb,
           sb.rgstate[0]);
}

static void scroll_state(const char *step) {
    int was = logging;
    char a[64];
    logging = 0;
    printf(" after %s:\n", step);
    for (int i = 0; i < child_count; i++) {
        HWND c = children[i];
        if (!IsWindow(c))
            continue;
        RECT r;
        GetWindowRect(c, &r);
        MapWindowPoints(0, client, (POINT *)&r, 2);
        printf("  %s: %ld,%ld %ldx%ld style %08lX%s%s\n", name_of(c, a), r.left, r.top, r.right - r.left, r.bottom - r.top, GetWindowLongW(c, GWL_STYLE),
               IsIconic(c) ? " iconic" : "", IsZoomed(c) ? " zoomed" : "");
    }
    RECT cr, wr;
    GetClientRect(client, &cr);
    GetWindowRect(client, &wr);
    printf("  client %ldx%ld window %ldx%ld style %08lX\n", cr.right, cr.bottom, wr.right - wr.left, wr.bottom - wr.top, GetWindowLongW(client, GWL_STYLE));
    bar_state("horz", SB_HORZ);
    bar_state("vert", SB_VERT);
    logging = was;
}

static void move_child(int i, int x, int y) {
    char s[96];
    sprintf(s, "child%c moved to %d,%d", 'A' + i, x, y);
    printf("step %s\n", s);
    logging = 1;
    SetWindowPos(children[i], 0, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    scroll_state("the call");
    spin(200);
    scroll_state(s);
}

static void scroll(const char *what, UINT msg, WPARAM wp) {
    printf("step %s\n", what);
    logging = 1;
    LRESULT r = SendMessageW(client, msg, wp, 0);
    printf("  returned %Ix\n", (size_t)r);
    scroll_state("the call");
    spin(200);
    scroll_state(what);
}

typedef void(WINAPI *CalcChildScrollFn)(HWND, INT);
typedef void(WINAPI *ScrollChildrenFn)(HWND, UINT, WPARAM, LPARAM);

static void scroll_round(DWORD style, const char *name) {
    printf("round %s: client style %08lX\n", name, style);
    make_frame(style);
    scroll_state("made");
    printf("step childA at 10,10 200x150\n");
    logging = 1;
    make_child(L"A", 10, 10, 200, 150, 0);
    scroll_state("the call");
    spin(200);
    scroll_state("childA made");
    move_child(0, 450, 10);
    move_child(0, 450, 250);
    move_child(0, 10, 10);
    move_child(0, -100, -50);
    move_child(0, 500, 300);
    scroll("WM_HSCROLL SB_LINEDOWN", WM_HSCROLL, SB_LINEDOWN);
    scroll("WM_HSCROLL SB_LINEDOWN again", WM_HSCROLL, SB_LINEDOWN);
    scroll("WM_HSCROLL SB_LINEUP", WM_HSCROLL, SB_LINEUP);
    scroll("WM_HSCROLL SB_PAGEDOWN", WM_HSCROLL, SB_PAGEDOWN);
    scroll("WM_HSCROLL SB_PAGEUP", WM_HSCROLL, SB_PAGEUP);
    scroll("WM_HSCROLL SB_THUMBTRACK 30", WM_HSCROLL, MAKEWPARAM(SB_THUMBTRACK, 30));
    scroll("WM_HSCROLL SB_THUMBPOSITION 40", WM_HSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 40));
    scroll("WM_HSCROLL SB_BOTTOM", WM_HSCROLL, SB_BOTTOM);
    scroll("WM_HSCROLL SB_TOP", WM_HSCROLL, SB_TOP);
    scroll("WM_HSCROLL SB_ENDSCROLL", WM_HSCROLL, SB_ENDSCROLL);
    scroll("WM_VSCROLL SB_LINEDOWN", WM_VSCROLL, SB_LINEDOWN);
    scroll("WM_VSCROLL SB_PAGEDOWN", WM_VSCROLL, SB_PAGEDOWN);
    scroll("WM_VSCROLL SB_THUMBPOSITION 5", WM_VSCROLL, MAKEWPARAM(SB_THUMBPOSITION, 5));
    scroll("WM_VSCROLL SB_BOTTOM", WM_VSCROLL, SB_BOTTOM);
    scroll("WM_VSCROLL SB_TOP", WM_VSCROLL, SB_TOP);
    printf("step childB made, CW_USEDEFAULT\n");
    logging = 1;
    make_child(L"B", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0);
    spin(200);
    scroll_state("childB made");
    printf("step childB maximized\n");
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)children[1], 0);
    scroll_state("the call");
    spin(200);
    scroll_state("childB maximized");
    printf("step childB restored\n");
    SendMessageW(client, WM_MDIRESTORE, (WPARAM)children[1], 0);
    spin(200);
    scroll_state("childB restored");
    printf("step WM_MDITILE\n");
    SendMessageW(client, WM_MDITILE, MDITILE_VERTICAL, 0);
    scroll_state("the call");
    spin(200);
    scroll_state("WM_MDITILE");
    move_child(0, 500, 300);
    printf("step WM_MDICASCADE\n");
    SendMessageW(client, WM_MDICASCADE, 0, 0);
    scroll_state("the call");
    spin(200);
    scroll_state("WM_MDICASCADE");
    move_child(1, 450, 200);
    printf("step childA minimized\n");
    ShowWindow(children[0], SW_MINIMIZE);
    spin(200);
    scroll_state("childA minimized");
    printf("step WM_MDIICONARRANGE\n");
    SendMessageW(client, WM_MDIICONARRANGE, 0, 0);
    spin(200);
    scroll_state("WM_MDIICONARRANGE");
    printf("step childA restored\n");
    ShowWindow(children[0], SW_RESTORE);
    spin(200);
    scroll_state("childA restored");
    move_child(0, 20, 20);
    move_child(1, 30, 30);
    printf("step the frame sized to 300x250\n");
    SetWindowPos(frame, 0, 0, 0, 300, 250, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    scroll_state("the call");
    spin(200);
    scroll_state("the frame sized to 300x250");
    printf("step the frame sized to 600x400\n");
    SetWindowPos(frame, 0, 0, 0, 600, 400, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    spin(200);
    scroll_state("the frame sized to 600x400");
    HMODULE user = GetModuleHandleW(L"user32.dll");
    CalcChildScrollFn calc = (CalcChildScrollFn)GetProcAddress(user, "CalcChildScroll");
    ScrollChildrenFn scr = (ScrollChildrenFn)GetProcAddress(user, "ScrollChildren");
    printf("  CalcChildScroll %s ScrollChildren %s\n", calc ? "exported" : "missing", scr ? "exported" : "missing");
    logging = 0;
    SetWindowPos(children[0], 0, 500, 300, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    if (calc) {
        printf("step childA moved to 500,300 then CalcChildScroll SB_BOTH at once\n");
        logging = 1;
        calc(client, SB_BOTH);
        scroll_state("CalcChildScroll SB_BOTH");
        spin(200);
        scroll_state("CalcChildScroll SB_BOTH, later");
    }
    if (scr) {
        printf("step ScrollChildren WM_HSCROLL SB_LINEDOWN\n");
        logging = 1;
        scr(client, WM_HSCROLL, SB_LINEDOWN, 0);
        scroll_state("ScrollChildren WM_HSCROLL SB_LINEDOWN");
        spin(200);
        scroll_state("ScrollChildren WM_HSCROLL SB_LINEDOWN, later");
        printf("step ScrollChildren WM_VSCROLL SB_PAGEDOWN\n");
        scr(client, WM_VSCROLL, SB_PAGEDOWN, 0);
        scroll_state("ScrollChildren WM_VSCROLL SB_PAGEDOWN");
    }
    printf("step childA destroyed\n");
    logging = 1;
    SendMessageW(client, WM_MDIDESTROY, (WPARAM)children[0], 0);
    spin(200);
    scroll_state("childA destroyed");
    printf("step childB destroyed\n");
    SendMessageW(client, WM_MDIDESTROY, (WPARAM)children[1], 0);
    spin(200);
    scroll_state("childB destroyed");
    end_frame();
}

static void round_s(void) {
    scroll_round(WS_HSCROLL | WS_VSCROLL, "both bars");
    scroll_round(0, "no bars");
    scroll_round(WS_VSCROLL, "vertical only");
    scroll_round(WS_HSCROLL | WS_VSCROLL | MDIS_ALLCHILDSTYLES, "both bars, MDIS_ALLCHILDSTYLES");
}

/* ── Round w: "More Windows..." (#1554) ──────────────────────────────── */

static int action, tries;

static void print_window_menu(void) {
    int n = GetMenuItemCount(window_menu);
    printf("  window menu: %d items\n", n);
    for (int i = 0; i < n; i++) {
        wchar_t text[128] = {0};
        GetMenuStringW(window_menu, i, text, 128, MF_BYPOSITION);
        printf("   %d: id %04X state %04X \"%ls\"\n", i, GetMenuItemID(window_menu, i), GetMenuState(window_menu, i, MF_BYPOSITION), text);
    }
}

static void mdi_state(const char *step) {
    char a[64], b[64];
    int was = logging;
    logging = 0;
    printf(" after %s:\n", step);
    BOOL maxed = 0;
    HWND active = (HWND)SendMessageW(client, WM_MDIGETACTIVE, 0, (LPARAM)&maxed);
    printf("  active %s maximized %d focus %s z-order:", name_of(active, a), maxed, name_of(GetFocus(), b));
    for (HWND h = GetWindow(client, GW_CHILD); h; h = GetWindow(h, GW_HWNDNEXT))
        printf(" %s", name_of(h, a));
    printf("\n");
    logging = was;
}

static BOOL CALLBACK find_dialog(HWND h, LPARAM lp) {
    (void)lp;
    wchar_t cls[16];
    GetClassNameW(h, cls, 16);
    if (!wcscmp(cls, L"#32770") && IsWindowVisible(h)) {
        dialog = h;
        return FALSE;
    }
    return TRUE;
}

static BOOL CALLBACK print_control(HWND h, LPARAM lp) {
    (void)lp;
    char a[64];
    wchar_t cls[64], text[128];
    GetClassNameW(h, cls, 64);
    GetWindowTextW(h, text, 128);
    RECT r;
    GetWindowRect(h, &r);
    MapWindowPoints(0, dialog, (POINT *)&r, 2);
    printf("  control %s class %ls id %d style %08lX ex %08lX at %ld,%ld %ldx%ld visible %d enabled %d \"%ls\"\n", name_of(h, a), cls, GetDlgCtrlID(h), GetWindowLongW(h, GWL_STYLE),
           GetWindowLongW(h, GWL_EXSTYLE), r.left, r.top, r.right - r.left, r.bottom - r.top, IsWindowVisible(h), IsWindowEnabled(h), text);
    if (!wcscmp(cls, L"ListBox")) {
        int n = (int)SendMessageW(h, LB_GETCOUNT, 0, 0);
        printf("   list: count %d cursel %d top %d caret %d item height %d\n", n, (int)SendMessageW(h, LB_GETCURSEL, 0, 0), (int)SendMessageW(h, LB_GETTOPINDEX, 0, 0),
               (int)SendMessageW(h, LB_GETCARETINDEX, 0, 0), (int)SendMessageW(h, LB_GETITEMHEIGHT, 0, 0));
        for (int i = 0; i < n; i++) {
            wchar_t t[128] = {0};
            SendMessageW(h, LB_GETTEXT, i, (LPARAM)t);
            printf("   %d: data %s \"%ls\"\n", i, data_name(SendMessageW(h, LB_GETITEMDATA, i, 0), a), t);
        }
    }
    return TRUE;
}

static void print_dialog(void) {
    char a[64], b[64];
    wchar_t text[128];
    GetWindowTextW(dialog, text, 128);
    RECT r, c, fr;
    GetWindowRect(dialog, &r);
    GetClientRect(dialog, &c);
    GetWindowRect(frame, &fr);
    RECT units = {0, 0, 4, 8};
    MapDialogRect(dialog, &units);
    printf("  dialog \"%ls\" style %08lX ex %08lX at %ld,%ld (frame at %ld,%ld) %ldx%ld client %ldx%ld owner %s parent %s base units %ldx%ld defid %08lX focus %s\n", text,
           GetWindowLongW(dialog, GWL_STYLE), GetWindowLongW(dialog, GWL_EXSTYLE), r.left, r.top, fr.left, fr.top, r.right - r.left, r.bottom - r.top, c.right, c.bottom,
           name_of(GetWindow(dialog, GW_OWNER), a), name_of((HWND)GetWindowLongPtrW(dialog, GWLP_HWNDPARENT), b), units.right, units.bottom,
           (DWORD)SendMessageW(dialog, DM_GETDEFID, 0, 0), name_of(GetFocus(), a));
    printf("  frame enabled %d foreground %s\n", IsWindowEnabled(frame), name_of(GetForegroundWindow(), a));
    EnumChildWindows(dialog, print_control, 0);
}

static void send_keys(const WORD *keys, int n) {
    for (int i = 0; i < n; i++) {
        INPUT in[2];
        memset(in, 0, sizeof in);
        in[0].type = in[1].type = INPUT_KEYBOARD;
        in[0].ki.wVk = in[1].ki.wVk = keys[i];
        in[1].ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(2, in, sizeof in[0]);
    }
}

static void double_click(HWND list, int item) {
    RECT r;
    SendMessageW(list, LB_GETITEMRECT, item, (LPARAM)&r);
    POINT p = {(r.left + r.right) / 2, (r.top + r.bottom) / 2};
    ClientToScreen(list, &p);
    SetCursorPos(p.x, p.y);
    INPUT in[4];
    memset(in, 0, sizeof in);
    for (int i = 0; i < 4; i++) {
        in[i].type = INPUT_MOUSE;
        in[i].mi.dwFlags = i % 2 ? MOUSEEVENTF_LEFTUP : MOUSEEVENTF_LEFTDOWN;
    }
    SendInput(4, in, sizeof in[0]);
}

static void CALLBACK timer_proc(HWND h, UINT m, UINT_PTR id, DWORD t) {
    (void)h; (void)m; (void)t;
    dialog = 0;
    EnumThreadWindows(GetCurrentThreadId(), find_dialog, 0);
    if (!dialog) {
        if (++tries > 30) {
            KillTimer(0, id);
            printf("  no dialog\n");
        }
        return;
    }
    KillTimer(0, id);
    int was = logging;
    logging = 0;
    print_dialog();
    logging = was;
    HWND list = 0, ok = GetDlgItem(dialog, IDOK), cancel = GetDlgItem(dialog, IDCANCEL);
    for (HWND c = GetWindow(dialog, GW_CHILD); c; c = GetWindow(c, GW_HWNDNEXT)) {
        wchar_t cls[16];
        GetClassNameW(c, cls, 16);
        if (!wcscmp(cls, L"ListBox"))
            list = c;
    }
    switch (action) {
    case 1:
        printf("  (list index 1 selected, OK clicked)\n");
        SendMessageW(list, LB_SETCURSEL, 1, 0);
        SendMessageW(ok, BM_CLICK, 0, 0);
        break;
    case 2:
        printf("  (list index 2 double-clicked)\n");
        double_click(list, 2);
        break;
    case 3:
        printf("  (list index 3 selected, Cancel clicked)\n");
        SendMessageW(list, LB_SETCURSEL, 3, 0);
        SendMessageW(cancel, BM_CLICK, 0, 0);
        break;
    case 4: {
        printf("  (keys: Down, Down, Enter)\n");
        WORD k[] = {VK_DOWN, VK_DOWN, VK_RETURN};
        send_keys(k, 3);
        break;
    }
    case 5: {
        printf("  (keys: Escape)\n");
        WORD k[] = {VK_ESCAPE};
        send_keys(k, 1);
        break;
    }
    case 6:
        printf("  (list index 0 selected, OK clicked)\n");
        SendMessageW(list, LB_SETCURSEL, 0, 0);
        SendMessageW(ok, BM_CLICK, 0, 0);
        break;
    case 7:
        printf("  (no selection, OK clicked)\n");
        SendMessageW(list, LB_SETCURSEL, (WPARAM)-1, 0);
        SendMessageW(ok, BM_CLICK, 0, 0);
        break;
    default:
        SendMessageW(cancel, BM_CLICK, 0, 0);
    }
}

static void more_windows(int what, const char *name) {
    printf("step More Windows, %s\n", name);
    action = what;
    tries = 0;
    logging = 1;
    SetTimer(0, 0, 300, timer_proc);
    LRESULT r = SendMessageW(frame, WM_COMMAND, 0xFF09, 0);
    printf("  returned %Ix\n", (size_t)r);
    spin(300);
    dialog = 0;
    mdi_state(name);
    print_window_menu();
}

/* The dialog resources of USER32 (in its MUI file): each one's header,
 * and whole for the one whose caption is the dialog's. */
static const WORD *sz_or_ord(const WORD *p, char *out) {
    if (*p == 0xFFFF) {
        sprintf(out, "#%u", p[1]);
        return p + 2;
    }
    int n = 0;
    out[n++] = '"';
    while (*p) {
        n += sprintf(out + n, "%lc", *p);
        p++;
    }
    out[n++] = '"';
    out[n] = 0;
    return p + 1;
}

static wchar_t dialog_caption[128];

static BOOL CALLBACK dialog_resource(HMODULE m, LPCWSTR type, LPWSTR name, LONG_PTR lp) {
    (void)type; (void)lp;
    HRSRC rs = FindResourceW(m, name, RT_DIALOG);
    const WORD *p = rs ? (const WORD *)LockResource(LoadResource(m, rs)) : 0;
    if (!p)
        return TRUE;
    int ex = p[0] == 1 && p[1] == 0xFFFF;
    DWORD style, exstyle;
    const WORD *q;
    if (ex) {
        exstyle = *(const DWORD *)(p + 4);
        style = *(const DWORD *)(p + 6);
        q = p + 8;
    } else {
        style = *(const DWORD *)p;
        exstyle = *(const DWORD *)(p + 2);
        q = p + 4;
    }
    int count = q[0];
    short x = q[1], y = q[2], cx = q[3], cy = q[4];
    q += 5;
    char menu[160], cls[160], cap[256];
    q = sz_or_ord(q, menu);
    q = sz_or_ord(q, cls);
    const wchar_t *caption = (const wchar_t *)q;
    q = sz_or_ord(q, cap);
    if (wcscmp(caption, dialog_caption))
        return TRUE;
    printf("  resource %s%u: %s style %08lX ex %08lX items %d at %d,%d %dx%d menu %s class %s caption %s", IS_INTRESOURCE(name) ? "#" : "", IS_INTRESOURCE(name) ? (unsigned)(size_t)name : 0,
           ex ? "DLGTEMPLATEEX" : "DLGTEMPLATE", style, exstyle, count, x, y, cx, cy, menu, cls, cap);
    if (style & DS_SETFONT) {
        char face[128];
        int pt = q[0];
        if (ex) {
            printf(" font %d weight %u italic %u charset %u", pt, q[1], q[2] & 0xFF, q[2] >> 8);
            q += 3;
        } else {
            printf(" font %d", pt);
            q += 1;
        }
        q = sz_or_ord(q, face);
        printf(" %s", face);
    }
    printf("\n");
    for (int i = 0; i < count; i++) {
        q = (const WORD *)(((size_t)q + 3) & ~(size_t)3);
        DWORD is, iex, id;
        const WORD *g;
        if (ex) {
            iex = *(const DWORD *)(q + 2);
            is = *(const DWORD *)(q + 4);
            g = q + 6;
            id = *(const DWORD *)(q + 10);
            q += 12;
        } else {
            is = *(const DWORD *)q;
            iex = *(const DWORD *)(q + 2);
            g = q + 4;
            id = q[8];
            q += 9;
        }
        char icls[160], itext[256];
        q = sz_or_ord(q, icls);
        q = sz_or_ord(q, itext);
        WORD extra = *q++;
        q = (const WORD *)((const BYTE *)q + extra);
        printf("   item %d: id %lu class %s style %08lX ex %08lX at %d,%d %dx%d text %s\n", i, id, icls, is, iex, (short)g[0], (short)g[1], (short)g[2], (short)g[3], itext);
    }
    return TRUE;
}

static BOOL CALLBACK record_caption(HWND h, LPARAM lp) {
    (void)lp;
    wchar_t cls[16];
    GetClassNameW(h, cls, 16);
    if (!wcscmp(cls, L"#32770") && IsWindowVisible(h)) {
        GetWindowTextW(h, dialog_caption, 128);
        SendMessageW(GetDlgItem(h, IDCANCEL), BM_CLICK, 0, 0);
        return FALSE;
    }
    return TRUE;
}

static void CALLBACK caption_timer(HWND h, UINT m, UINT_PTR id, DWORD t) {
    (void)h; (void)m; (void)t;
    if (++tries > 30 || !EnumThreadWindows(GetCurrentThreadId(), record_caption, 0))
        KillTimer(0, id);
}

static void round_w(void) {
    make_frame(0);
    static const wchar_t *titles[] = {L"Delta", L"alpha", L"Charlie", L"Bravo", L"Echo", L"foxtrot", L"Golf", L"Hotel", L"India", L"Juliet", L"Kilo", L"Lima", L""};
    for (int i = 0; i < 9; i++)
        make_child(titles[i], CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0);
    spin(100);
    printf("step nine children\n");
    print_window_menu();
    printf("step a tenth, hidden\n");
    make_child(titles[9], CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0);
    ShowWindow(children[9], SW_HIDE);
    spin(100);
    mdi_state("a tenth, hidden");
    print_window_menu();
    printf("step the tenth shown\n");
    ShowWindow(children[9], SW_SHOW);
    spin(100);
    print_window_menu();
    printf("step the tenth hidden again, an eleventh\n");
    ShowWindow(children[9], SW_HIDE);
    make_child(titles[10], CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0);
    spin(100);
    print_window_menu();
    printf("step a twelfth, minimized, a thirteenth without a title, the third disabled, Charlie activated\n");
    make_child(titles[11], CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0);
    ShowWindow(children[11], SW_MINIMIZE);
    make_child(titles[12], CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0);
    EnableWindow(children[2], FALSE);
    EnableWindow(children[2], TRUE);
    SendMessageW(client, WM_MDIACTIVATE, (WPARAM)children[2], 0);
    EnableWindow(children[3], FALSE);
    spin(100);
    mdi_state("Charlie activated, Bravo disabled");
    print_window_menu();

    more_windows(1, "index 1 and OK");
    more_windows(2, "a double click on index 2");
    more_windows(3, "index 3 and Cancel");
    more_windows(4, "Down, Down, Enter");
    more_windows(5, "Escape");
    more_windows(7, "no selection and OK");
    printf("step the active child maximized\n");
    logging = 0;
    HWND active = (HWND)SendMessageW(client, WM_MDIGETACTIVE, 0, 0);
    SendMessageW(client, WM_MDIMAXIMIZE, (WPARAM)active, 0);
    spin(150);
    mdi_state("the active child maximized");
    more_windows(6, "maximized, index 0 and OK");

    printf("step the dialog's template\n");
    logging = 0;
    tries = 0;
    SetTimer(0, 0, 300, caption_timer);
    SendMessageW(frame, WM_COMMAND, 0xFF09, 0);
    spin(100);
    printf("  caption \"%ls\"\n", dialog_caption);
    HMODULE user = GetModuleHandleW(L"user32.dll");
    EnumResourceNamesW(user, RT_DIALOG, dialog_resource, 0);
    end_frame();
}

/* ── Round x: what rounds m, s and w left open ───────────────────────── */

static void two_views(HMENU m, int i) {
    wchar_t text[64];
    MENUITEMINFOW mi;
    char a[64], b[64];
    memset(&mi, 0, sizeof mi);
    wcscpy(text, L"(untouched)");
    mi.cbSize = sizeof mi;
    mi.fMask = MIIM_FTYPE | MIIM_STRING | MIIM_BITMAP;
    mi.dwTypeData = text;
    mi.cch = 64;
    GetMenuItemInfoW(m, i, TRUE, &mi);
    printf(" all type %04X bitmap %s cch %u \"%ls\";", mi.fType, bitmap_name((ULONG_PTR)mi.hbmpItem, a), mi.cch, text);
    memset(&mi, 0, sizeof mi);
    wcscpy(text, L"(untouched)");
    mi.cbSize = sizeof mi;
    mi.fMask = MIIM_TYPE;
    mi.dwTypeData = text;
    mi.cch = 64;
    GetMenuItemInfoW(m, i, TRUE, &mi);
    printf(" type %04X typedata %s cch %u \"%ls\"; state %08X\n", mi.fType, mi.dwTypeData == text ? "buffer" : bitmap_name((ULONG_PTR)mi.dwTypeData, b), mi.cch, text,
           GetMenuState(m, i, MF_BYPOSITION));
}

static void round_x(void) {
    printf("step text and bitmap items, three ways\n");
    bm1 = CreateBitmap(8, 8, 1, 1, 0);
    own_menu = CreatePopupMenu();
    static const ULONG_PTR values[] = {1, 2, 3, 5, 7, 8, 11};
    for (int k = 0; k < 8; k++) {
        HBITMAP v = k < 7 ? (HBITMAP)values[k] : bm1;
        char a[64];
        MENUITEMINFOW mi;
        int at = GetMenuItemCount(own_menu);
        memset(&mi, 0, sizeof mi);
        mi.cbSize = sizeof mi;
        mi.fMask = MIIM_STRING | MIIM_BITMAP;
        mi.dwTypeData = L"t";
        mi.hbmpItem = v;
        InsertMenuItemW(own_menu, at, TRUE, &mi);
        printf("  %s inserted with its text:", bitmap_name((ULONG_PTR)v, a));
        two_views(own_menu, at);
        AppendMenuW(own_menu, MF_STRING, 0, L"t");
        memset(&mi, 0, sizeof mi);
        mi.cbSize = sizeof mi;
        mi.fMask = MIIM_BITMAP;
        mi.hbmpItem = v;
        SetMenuItemInfoW(own_menu, at + 1, TRUE, &mi);
        printf("  %s set on a text item:", bitmap_name((ULONG_PTR)v, a));
        two_views(own_menu, at + 1);
        memset(&mi, 0, sizeof mi);
        mi.cbSize = sizeof mi;
        mi.fMask = MIIM_BITMAP;
        mi.hbmpItem = v;
        InsertMenuItemW(own_menu, at + 2, TRUE, &mi);
        memset(&mi, 0, sizeof mi);
        mi.cbSize = sizeof mi;
        mi.fMask = MIIM_STRING;
        mi.dwTypeData = L"t";
        SetMenuItemInfoW(own_menu, at + 2, TRUE, &mi);
        printf("  %s, then a text set:", bitmap_name((ULONG_PTR)v, a));
        two_views(own_menu, at + 2);
    }

    printf("round paging\n");
    make_frame(WS_HSCROLL | WS_VSCROLL);
    make_child(L"A", 10, 10, 200, 150, 0);
    spin(200);
    move_child(0, 3000, 2000);
    scroll("WM_HSCROLL SB_PAGEDOWN", WM_HSCROLL, SB_PAGEDOWN);
    scroll("WM_HSCROLL SB_PAGEDOWN again", WM_HSCROLL, SB_PAGEDOWN);
    scroll("WM_VSCROLL SB_PAGEDOWN", WM_VSCROLL, SB_PAGEDOWN);
    scroll("WM_VSCROLL SB_LINEDOWN", WM_VSCROLL, SB_LINEDOWN);
    scroll("WM_VSCROLL SB_PAGEUP", WM_VSCROLL, SB_PAGEUP);
    move_child(0, 2990, 1990);
    printf("step the frame sized to 400x300\n");
    SetWindowPos(frame, 0, 0, 0, 400, 300, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    spin(200);
    scroll_state("the frame sized to 400x300");
    scroll("WM_HSCROLL SB_PAGEDOWN, smaller", WM_HSCROLL, SB_PAGEDOWN);
    scroll("WM_HSCROLL SB_LINEDOWN, smaller", WM_HSCROLL, SB_LINEDOWN);
    scroll("WM_VSCROLL SB_PAGEDOWN, smaller", WM_VSCROLL, SB_PAGEDOWN);
    move_child(0, -500, -400);
    scroll("WM_HSCROLL SB_TOP", WM_HSCROLL, SB_TOP);
    scroll("WM_HSCROLL SB_LINEUP at the top", WM_HSCROLL, SB_LINEUP);
    scroll("WM_VSCROLL SB_THUMBPOSITION -20", WM_VSCROLL, MAKEWPARAM(SB_THUMBPOSITION, (WORD)-20));
    scroll("WM_VSCROLL SB_BOTTOM", WM_VSCROLL, SB_BOTTOM);
    move_child(0, 10, 10);
    printf("step childB made, childA minimized\n");
    make_child(L"B", 20, 20, 100, 80, 0);
    ShowWindow(children[0], SW_MINIMIZE);
    spin(200);
    scroll_state("childA minimized");
    move_child(0, 700, 10);
    move_child(0, 10, 500);
    printf("step childB hidden\n");
    ShowWindow(children[0], SW_RESTORE);
    SetWindowPos(children[0], 0, 10, 10, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    spin(200);
    SetWindowPos(children[1], 0, 700, 10, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    spin(200);
    scroll_state("childB at 700,10");
    ShowWindow(children[1], SW_HIDE);
    spin(200);
    scroll_state("childB hidden");
    end_frame();

    printf("round menus with hidden and disabled children\n");
    make_frame(0);
    for (int i = 0; i < 4; i++)
        make_child(i == 0 ? L"A" : i == 1 ? L"B" : i == 2 ? L"C" : L"D", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0);
    spin(100);
    printf("step childB hidden, childC disabled\n");
    ShowWindow(children[1], SW_HIDE);
    EnableWindow(children[2], FALSE);
    SendMessageW(client, WM_MDIREFRESHMENU, 0, 0);
    spin(100);
    mdi_state("childB hidden");
    print_window_menu();
    printf("step childB activated\n");
    SendMessageW(client, WM_MDIACTIVATE, (WPARAM)children[1], 0);
    spin(100);
    mdi_state("childB activated");
    printf("  childB visible %d\n", IsWindowVisible(children[1]));
    print_window_menu();
    end_frame();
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
    wc.lpszClassName = L"Mdi1557Frame";
    wc.hbrBackground = (HBRUSH)(COLOR_APPWORKSPACE + 1);
    RegisterClassW(&wc);
    wc.lpfnWndProc = child_proc;
    wc.lpszClassName = L"Mdi1557Child";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.hIcon = LoadIcon(0, IDI_APPLICATION);
    RegisterClassW(&wc);
    printf("pointer %d bits; SM_CXVSCROLL %d SM_CYHSCROLL %d\n", (int)sizeof(void *) * 8, GetSystemMetrics(SM_CXVSCROLL), GetSystemMetrics(SM_CYHSCROLL));
    const char *round = argc > 1 ? argv[1] : "m";
    if (!strcmp(round, "m"))
        round_m();
    else if (!strcmp(round, "s"))
        round_s();
    else if (!strcmp(round, "w"))
        round_w();
    else if (!strcmp(round, "x"))
        round_x();
    printf("done\n");
    return 0;
}
