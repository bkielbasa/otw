/* What HeidiSQL's session manager and WinMerge's file bars ask of Windows
 * (#2540, #2798). A part by its argument:
 *
 *   compact: PathCompactPathA/W in a DC with a fixed-pitch font, for each
 *     width in characters (and a pixel less), PathCompactPathExA/W for each
 *     size of the buffer: the text left and the answer. A line for each
 *     change of the text only.
 *   super: controls of classes a program registered over the common
 *     controls' and user32's (as the Delphi VCL does: the class's own
 *     procedure is the program's, which passes everything on), beside plain
 *     ones: their styles, sizes and children, and what the functions that
 *     tell a control by its kind say of them.
 *   menu: owner-drawn popup items and callback bitmaps (#2814).
 *   tree: a child that takes a part of its window in WM_NCCALCSIZE (#2804).
 *   items: a ComboBoxEx32 asked for and given items it has not (#2798).
 *
 *   cl /nologo /W3 /MT heidi2804.c user32.lib gdi32.lib shlwapi.lib comctl32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <shlwapi.h>
#include <stdio.h>
#include <string.h>

static const char *const paths[] = {
    "C:\\one\\two\\three\\file.txt",
    "C:\\file.txt",
    "C:\\one\\averylongfilename.extension",
    "averylongfilename.extension",
    "\\\\server\\share\\folder\\file.txt",
    "C:\\one\\two\\",
    "C:/one/two/three/file.txt",
    "http://host/one/two/file.txt",
    "one\\two\\file.txt",
    "C:\\",
    "",
    "C:\\one two\\three four\\five six.txt",
};

static void widen(WCHAR *to, const char *from) {
    MultiByteToWideChar(1252, 0, from, -1, to, 600);
}

static void narrow(char *to, const WCHAR *from) {
    WideCharToMultiByte(1252, 0, from, -1, to, 600, NULL, NULL);
}

static void compact(void) {
    HDC dc = CreateCompatibleDC(NULL);
    SIZE one;
    int p, n;
    SelectObject(dc, GetStockObject(ANSI_FIXED_FONT));
    GetTextExtentPoint32A(dc, "MMMMMMMMMM", 10, &one);
    printf("fixed %d\n", one.cx % 10);
    one.cx /= 10;
    for (p = 0; p < sizeof paths / sizeof *paths; p++) {
        int length = (int)strlen(paths[p]);
        char last[700] = "?";
        printf("path \"%s\"\n", paths[p]);
        for (n = 0; n <= length + 1; n++) {
            int less;
            for (less = 1; less >= 0; less--) {
                WCHAR w[600];
                char a[600], shown[600], now[700];
                BOOL rw, ra;
                int dx = n * one.cx - less;
                if (dx < 0) continue;
                widen(w, paths[p]);
                strcpy(a, paths[p]);
                rw = PathCompactPathW(dc, w, dx);
                ra = PathCompactPathA(dc, a, dx);
                narrow(shown, w);
                sprintf(now, "%d \"%s\"", rw, shown);
                if (strcmp(now, last)) printf("  dx %d%s %s\n", n, less ? "-1px" : "", now);
                strcpy(last, now);
                if (ra != rw || strcmp(a, shown)) printf("  dx %d%s A: %d \"%s\"\n", n, less ? "-1px" : "", ra, a);
            }
        }
        strcpy(last, "?");
        for (n = 0; n <= length + 2; n++) {
            WCHAR source[600], w[600];
            char a[600], shown[600], now[700];
            BOOL rw, ra;
            widen(source, paths[p]);
            memset(a, 'z', sizeof a), a[599] = 0;
            for (rw = 0; rw < 599; rw++) w[rw] = 'z';
            w[599] = 0;
            rw = PathCompactPathExW(w, source, n, 0);
            ra = PathCompactPathExA(a, paths[p], n, 0);
            narrow(shown, w);
            if (strlen(shown) > 100) strcpy(shown, "(as it was)");
            if (strlen(a) > 100) strcpy(a, "(as it was)");
            sprintf(now, "%d \"%s\"", rw, shown);
            if (strcmp(now, last)) printf("  cch %d %s\n", n, now);
            strcpy(last, now);
            if (ra != rw || strcmp(a, shown)) printf("  cch %d A: %d \"%s\"\n", n, ra, a);
        }
    }
    {
        /* No DC, and a DC that has another font than the default. */
        WCHAR w[600], v[600];
        HDC plain = CreateCompatibleDC(NULL), screen = GetDC(NULL);
        int same_plain = 1, same_screen = 1, dx;
        for (dx = 0; dx < 300; dx++) {
            widen(w, paths[0]), PathCompactPathW(NULL, w, dx);
            widen(v, paths[0]), PathCompactPathW(plain, v, dx);
            if (wcscmp(w, v)) same_plain = 0;
            widen(v, paths[0]), PathCompactPathW(screen, v, dx);
            if (wcscmp(w, v)) same_screen = 0;
        }
        printf("no DC: as a new memory DC %d, as the screen's %d\n", same_plain, same_screen);
        printf("no path: W %d A %d\n", PathCompactPathW(dc, NULL, 50), PathCompactPathA(dc, NULL, 50));
        widen(w, paths[0]);
        printf("negative: W %d", PathCompactPathW(dc, w, -5));
        narrow((char *)v, w);
        printf(" \"%s\"\n", (char *)v);
    }
}

static WNDPROC own_proc;
static HWND parent;
static int notified;

static LRESULT CALLBACK over_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    return CallWindowProcW(own_proc, h, m, w, l);
}

static LRESULT CALLBACK parent_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NOTIFYFORMAT) return NFR_UNICODE;
    if (m == WM_NOTIFY) notified++;
    return DefWindowProcW(h, m, w, l);
}

static BOOL CALLBACK child(HWND w, LPARAM l) {
    WCHAR name[80];
    RECT r;
    GetClassNameW(w, name, 80);
    GetWindowRect(w, &r);
    MapWindowPoints(NULL, GetParent(w), (POINT *)&r, 2);
    printf("    child %ls id %d style %08lx ex %lx at %ld,%ld %ldx%ld\n", name, GetDlgCtrlID(w), GetWindowLongW(w, GWL_STYLE),
           GetWindowLongW(w, GWL_EXSTYLE), r.left, r.top, r.right - r.left, r.bottom - r.top);
    return TRUE;
}

static HWND make(const WCHAR *base, int over, DWORD style, int w, int h) {
    WNDCLASSW c;
    WCHAR name[80];
    HWND made;
    lstrcpyW(name, base);
    if (over) {
        if (!GetClassInfoW(NULL, base, &c) && !GetClassInfoW(GetModuleHandleW(L"comctl32"), base, &c)) {
            printf("no class %ls\n", base);
            return NULL;
        }
        wsprintfW(name, L"T%s", base);
        own_proc = c.lpfnWndProc;
        c.lpfnWndProc = over_proc;
        c.hInstance = GetModuleHandleW(NULL);
        c.lpszClassName = name;
        c.style &= ~CS_GLOBALCLASS;
        RegisterClassW(&c);
    }
    made = CreateWindowExW(0, name, L"", style | WS_CHILD | WS_VISIBLE, 10, 10, w, h, parent, (HMENU)77, GetModuleHandleW(NULL), NULL);
    return made;
}

static void look(const char *what, HWND w) {
    RECT r;
    GetWindowRect(w, &r);
    printf("  %s: style %08lx ex %lx %ldx%ld\n", what, GetWindowLongW(w, GWL_STYLE), GetWindowLongW(w, GWL_EXSTYLE), r.right - r.left, r.bottom - r.top);
    EnumChildWindows(w, child, 0);
}

static void info(HWND w) {
    COMBOBOXINFO c = {sizeof c};
    SCROLLBARINFO s = {sizeof s};
    BOOL ok = GetComboBoxInfo(w, &c);
    printf("    GetComboBoxInfo %d", ok);
    if (ok) printf(" item %ld,%ld-%ld,%ld button %ld,%ld-%ld,%ld", c.rcItem.left, c.rcItem.top, c.rcItem.right, c.rcItem.bottom, c.rcButton.left, c.rcButton.top, c.rcButton.right, c.rcButton.bottom);
    ok = GetScrollBarInfo(w, OBJID_CLIENT, &s);
    printf(", GetScrollBarInfo(client) %d", ok);
    if (ok) printf(" line %d thumb %d-%d", s.dxyLineButton, s.xyThumbTop, s.xyThumbBottom);
    printf(", GetListBoxInfo %lu\n", GetListBoxInfo(w));
}

static void super(void) {
    static const DWORD combo_styles[] = {CBS_DROPDOWN | WS_VSCROLL, CBS_DROPDOWNLIST | WS_VSCROLL, CBS_DROPDOWNLIST, CBS_SIMPLE | WS_VSCROLL,
                                         CBS_DROPDOWNLIST | CBS_AUTOHSCROLL | CBS_HASSTRINGS | WS_VSCROLL};
    INITCOMMONCONTROLSEX all = {sizeof all, ICC_USEREX_CLASSES | ICC_WIN95_CLASSES | ICC_COOL_CLASSES | ICC_BAR_CLASSES};
    WNDCLASSW c = {0};
    int i, over;
    InitCommonControlsEx(&all);
    c.lpfnWndProc = parent_proc;
    c.hInstance = GetModuleHandleW(NULL);
    c.lpszClassName = L"probe";
    RegisterClassW(&c);
    parent = CreateWindowW(L"probe", L"", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 600, 500, NULL, NULL, c.hInstance, NULL);
    for (i = 0; i < 5; i++) {
        for (over = 0; over < 2; over++) {
            HFONT font = GetStockObject(DEFAULT_GUI_FONT);
            COMBOBOXEXITEMW item = {CBEIF_TEXT};
            HWND w, inner;
            printf("ComboBoxEx32 %08lx %s\n", combo_styles[i], over ? "over" : "plain");
            w = make(L"ComboBoxEx32", over, combo_styles[i], 231, 23);
            look("made", w);
            SendMessageW(w, WM_SETFONT, (WPARAM)font, 0);
            look("font", w);
            item.pszText = L"first";
            item.iItem = -1;
            printf("    insert %d", (int)SendMessageW(w, CBEM_INSERTITEMW, 0, (LPARAM)&item));
            printf(" count %d", (int)SendMessageW(w, CB_GETCOUNT, 0, 0));
            printf(" select %d\n", (int)SendMessageW(w, CB_SETCURSEL, 0, 0));
            SetWindowPos(w, NULL, 10, 10, 300, 200, SWP_NOZORDER);
            look("sized 300x200", w);
            info(w);
            inner = (HWND)SendMessageW(w, CBEM_GETCOMBOCONTROL, 0, 0);
            printf("  inner\n");
            info(inner);
            DestroyWindow(w);
        }
    }
    for (over = 0; over < 2; over++) {
        HWND w, bar, up, edit;
        REBARBANDINFOW band = {sizeof band};
        RECT r;
        SCROLLINFO s = {sizeof s, SIF_ALL, 0, 100, 10, 20};
        printf("others %s\n", over ? "over" : "plain");
        w = make(L"ComboBox", over, CBS_DROPDOWNLIST | WS_VSCROLL, 100, 200);
        look("ComboBox", w);
        info(w);
        bar = CreateWindowW(REBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | RBS_BANDBORDERS | CCS_NODIVIDER, 0, 0, 500, 60, parent, NULL, c.hInstance, NULL);
        band.fMask = RBBIM_CHILD | RBBIM_CHILDSIZE | RBBIM_SIZE | RBBIM_STYLE;
        band.fStyle = RBBS_CHILDEDGE;
        band.hwndChild = w;
        band.cxMinChild = 50;
        band.cyMinChild = 50;
        band.cx = 200;
        SendMessageW(bar, RB_INSERTBANDW, -1, (LPARAM)&band);
        GetWindowRect(w, &r);
        MapWindowPoints(NULL, bar, (POINT *)&r, 2);
        printf("  ComboBox in a rebar band 50 high: top %ld height %ld\n", r.top, r.bottom - r.top);
        DestroyWindow(bar);

        w = make(L"ScrollBar", over, SBS_HORZ, 200, 17);
        SetScrollInfo(w, SB_CTL, &s, FALSE);
        look("ScrollBar", w);
        info(w);
        DestroyWindow(w);

        w = make(L"ListBox", over, LBS_NOTIFY, 100, 100);
        look("ListBox", w);
        info(w);
        up = CreateUpDownControl(WS_CHILD | WS_VISIBLE | UDS_SETBUDDYINT | UDS_ALIGNRIGHT, 0, 0, 16, 20, parent, 5, c.hInstance, w, 3, 0, 1);
        SendMessageW(w, LB_ADDSTRING, 0, (LPARAM)L"a");
        SendMessageW(w, LB_ADDSTRING, 0, (LPARAM)L"b");
        SendMessageW(w, LB_ADDSTRING, 0, (LPARAM)L"c");
        SendMessageW(up, UDM_SETPOS, 0, 2);
        printf("  an up-down's list box buddy: selection %d\n", (int)SendMessageW(w, LB_GETCURSEL, 0, 0));
        DestroyWindow(up);
        DestroyWindow(w);

        edit = make(L"Edit", over, WS_BORDER, 100, 21);
        look("Edit", edit);
        up = CreateUpDownControl(WS_CHILD | WS_VISIBLE | UDS_SETBUDDYINT | UDS_ALIGNRIGHT, 0, 0, 16, 20, parent, 5, c.hInstance, edit, 9000, 0, 1234);
        {
            WCHAR text[40] = L"";
            GetWindowTextW(edit, text, 40);
            look("Edit with an up-down", edit);
            printf("    text \"%ls\"\n", text);
        }
        DestroyWindow(up);
        DestroyWindow(edit);
        w = make(L"ToolbarWindow32", over, TBSTYLE_TOOLTIPS, 200, 30);
        look("ToolbarWindow32", w);
        DestroyWindow(w);
        w = make(L"SysTabControl32", over, 0, 200, 60);
        look("SysTabControl32", w);
        DestroyWindow(w);
    }
}

/* ---- owner-drawn menu items (#2814) ---- */

static HMENU menu;
static HWND menu_owner;
static int menu_step, menu_steps, measured_w, measured_h, answers;
static const UINT *menu_keys;

static const char *menu_name(HMENU m) {
    return m == menu ? "menu" : m ? "another" : "none";
}

static BOOL CALLBACK popups(HWND w, LPARAM l) {
    char name[40];
    GetClassNameA(w, name, 40);
    if (!strcmp(name, "#32768") && IsWindowVisible(w)) {
        RECT r, c;
        DWORD pid;
        GetWindowThreadProcessId(w, &pid);
        if (pid != GetCurrentProcessId()) return TRUE;
        GetWindowRect(w, &r);
        GetClientRect(w, &c);
        printf("  popup window %ldx%ld client %ldx%ld style %08lx ex %lx\n", r.right - r.left, r.bottom - r.top, c.right, c.bottom,
               GetWindowLongA(w, GWL_STYLE), GetWindowLongA(w, GWL_EXSTYLE));
        if (l) {
            int i;
            for (i = 0; i < GetMenuItemCount(menu); i++) {
                RECT at;
                BOOL ok = GetMenuItemRect(menu_owner, menu, i, &at);
                printf("  row %d: %d %ld,%ld %ldx%ld\n", i, ok, at.left - r.left, at.top - r.top, at.right - at.left, at.bottom - at.top);
            }
        }
    }
    return TRUE;
}

static VOID CALLBACK menu_tick(HWND w, UINT m, UINT_PTR id, DWORD t) {
    if (menu_step < menu_steps) {
        UINT key = menu_keys[menu_step++];
        printf("  -- step %d key %x\n", menu_step, key);
        if (menu_step == 1) EnumWindows(popups, 1);
        PostMessageA(menu_owner, WM_KEYDOWN, key, 0);
        return;
    }
    printf("  -- end\n");
    KillTimer(w, id);
    EndMenu();
}

static LRESULT CALLBACK menu_owner_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    switch (m) {
    case WM_INITMENUPOPUP: printf("  WM_INITMENUPOPUP\n"); break;
    case WM_ENTERMENULOOP: printf("  WM_ENTERMENULOOP\n"); break;
    case WM_MENUSELECT: printf("  WM_MENUSELECT %x %x\n", LOWORD(w), HIWORD(w)); break;
    case WM_MEASUREITEM: {
        MEASUREITEMSTRUCT *i = (MEASUREITEMSTRUCT *)l;
        printf("  WM_MEASUREITEM w %x type %u ctl %u item %x size %ux%u data %x\n", (int)w, i->CtlType, i->CtlID, i->itemID, i->itemWidth, i->itemHeight, (int)i->itemData);
        if (answers) i->itemWidth = measured_w, i->itemHeight = measured_h + (i->itemID & 3);
        return answers;
    }
    case WM_DRAWITEM: {
        DRAWITEMSTRUCT *i = (DRAWITEMSTRUCT *)l;
        RECT clip;
        LOGFONTA font;
        int kind = GetClipBox(i->hDC, &clip);
        GetObjectA(GetCurrentObject(i->hDC, OBJ_FONT), sizeof font, &font);
        printf("  WM_DRAWITEM w %x type %u ctl %u item %x action %u state %x hwnd %s rect %ld,%ld-%ld,%ld data %x text %06lx on %06lx mode %d clip %d %ld,%ld-%ld,%ld font %ld %s dcwindow %d\n", (int)w, i->CtlType,
               i->CtlID, i->itemID, i->itemAction, i->itemState, menu_name((HMENU)i->hwndItem), i->rcItem.left, i->rcItem.top, i->rcItem.right, i->rcItem.bottom, (int)i->itemData, GetTextColor(i->hDC),
               GetBkColor(i->hDC), GetBkMode(i->hDC), kind, clip.left, clip.top, clip.right, clip.bottom, font.lfHeight, font.lfFaceName, WindowFromDC(i->hDC) != NULL);
        return TRUE;
    }
    }
    return DefWindowProcA(h, m, w, l);
}

static void add(UINT type, UINT state, UINT id, HMENU sub, const char *text, HBITMAP bitmap, int data) {
    MENUITEMINFOA i = {sizeof i};
    i.fMask = MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_DATA | (sub ? MIIM_SUBMENU : 0) | (text ? MIIM_STRING : 0) | (bitmap ? MIIM_BITMAP : 0);
    i.fType = type;
    i.fState = state;
    i.wID = id;
    i.hSubMenu = sub;
    i.dwTypeData = (char *)text;
    i.hbmpItem = bitmap;
    i.dwItemData = data;
    InsertMenuItemA(menu, 1000, TRUE, &i);
}

static void track(const char *title, int answer, int w, int h, const UINT *keys, int count) {
    int again;
    answers = answer, measured_w = w, measured_h = h, menu_keys = keys, menu_steps = count;
    for (again = 0; again < 2; again++) {
        menu_step = 0;
        printf("%s%s\n", title, again ? " again" : "");
        SetTimer(menu_owner, 9, 400, menu_tick);
        printf("  tracked %d\n", TrackPopupMenu(menu, TPM_RIGHTBUTTON, 100, 100, 0, menu_owner, NULL));
    }
    DestroyMenu(menu);
}

static void menus(void) {
    static const UINT down[] = {VK_DOWN, VK_DOWN, VK_DOWN, VK_DOWN};
    WNDCLASSA c = {0};
    HMENU sub;
    c.lpfnWndProc = menu_owner_proc;
    c.hInstance = GetModuleHandleA(NULL);
    c.lpszClassName = "menu probe";
    c.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassA(&c);
    menu_owner = CreateWindowA("menu probe", "", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 50, 50, 600, 400, NULL, NULL, c.hInstance, NULL);
    SetForegroundWindow(menu_owner);
    printf("check mark %d x %d, menu check %d x %d, menu %d, menu size %d\n", GetSystemMetrics(SM_CXMENUCHECK), GetSystemMetrics(SM_CYMENUCHECK), (int)LOWORD(GetMenuCheckMarkDimensions()),
           (int)HIWORD(GetMenuCheckMarkDimensions()), GetSystemMetrics(SM_CYMENU), GetSystemMetrics(SM_CYMENUSIZE));

    menu = CreatePopupMenu();
    add(MFT_OWNERDRAW, 0, 10, NULL, NULL, NULL, 0x111);
    add(MFT_OWNERDRAW, MFS_CHECKED, 11, NULL, NULL, NULL, 0x222);
    add(MFT_OWNERDRAW | MFT_SEPARATOR, 0, 12, NULL, NULL, NULL, 0x333);
    add(MFT_OWNERDRAW, MFS_GRAYED, 13, NULL, NULL, NULL, 0x444);
    sub = CreatePopupMenu();
    AppendMenuA(sub, MF_STRING, 20, "Inside");
    add(MFT_OWNERDRAW, MFS_DEFAULT, 14, sub, NULL, NULL, 0x555);
    track("all owner-drawn", 1, 90, 24, down, 4);

    menu = CreatePopupMenu();
    add(0, 0, 10, NULL, "Plain", NULL, 1);
    add(MFT_OWNERDRAW, 0, 11, NULL, "With a text", NULL, 2);
    add(0, 0, 12, NULL, "A much longer plain item than the others", NULL, 3);
    track("one among plain ones", 1, 30, 24, down, 2);

    menu = CreatePopupMenu();
    add(MFT_OWNERDRAW, 0, 10, NULL, NULL, NULL, 0x111);
    add(MFT_OWNERDRAW, 0, 11, NULL, "With a text", NULL, 0x222);
    track("not measured", 0, 0, 0, down, 1);

    menu = CreatePopupMenu();
    add(0, 0, 10, NULL, "Callback", HBMMENU_CALLBACK, 0x111);
    add(0, MFS_CHECKED, 11, NULL, "Checked", HBMMENU_CALLBACK, 0x222);
    add(0, 0, 12, NULL, "Plain", NULL, 0x333);
    add(MFT_SEPARATOR, 0, 13, NULL, NULL, NULL, 0x444);
    track("callback bitmaps", 1, 24, 24, down, 3);

    menu = CreatePopupMenu();
    add(0, 0, 10, NULL, "Callback", HBMMENU_CALLBACK, 0x111);
    add(0, 0, 12, NULL, "Plain", NULL, 0x333);
    track("callback bitmaps, small", 1, 16, 8, down, 1);

    menu = CreatePopupMenu();
    add(0, 0, 10, NULL, "First", NULL, 0);
    add(0, 0, 12, NULL, "Plain", NULL, 0);
    track("plain", 1, 16, 8, down, 1);
}

/* ---- a child that takes rows and columns of its client area for a header
 * of its own in WM_NCCALCSIZE, as the virtual tree view does (#2804) ---- */

static RECT take;
static int frameless;

static LRESULT CALLBACK tree_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    switch (m) {
    case WM_NCCALCSIZE: {
        RECT *r = (RECT *)l, asked = *r;
        LRESULT answer = frameless ? 0 : DefWindowProcA(h, m, w, l);
        printf("    WM_NCCALCSIZE w %d of %ld,%ld-%ld,%ld frame %ld,%ld-%ld,%ld", (int)w, asked.left, asked.top, asked.right, asked.bottom, r->left, r->top, r->right, r->bottom);
        if (w) printf(" was %ld,%ld-%ld,%ld client %ld,%ld-%ld,%ld flags %x", r[1].left, r[1].top, r[1].right, r[1].bottom, r[2].left, r[2].top, r[2].right, r[2].bottom, ((NCCALCSIZE_PARAMS *)l)->lppos->flags);
        r->left += take.left, r->top += take.top, r->right -= take.right, r->bottom -= take.bottom;
        printf(" answered %d\n", (int)answer);
        return answer;
    }
    case WM_NCCREATE: printf("    WM_NCCREATE\n"); break;
    case WM_CREATE: {
        RECT r;
        GetClientRect(h, &r);
        printf("    WM_CREATE client %ldx%ld\n", r.right, r.bottom);
        return 0;
    }
    case WM_SIZE: printf("    WM_SIZE %d %dx%d\n", (int)w, LOWORD(l), HIWORD(l)); break;
    case WM_MOVE: printf("    WM_MOVE %d,%d\n", (short)LOWORD(l), (short)HIWORD(l)); break;
    case WM_WINDOWPOSCHANGED: printf("    WM_WINDOWPOSCHANGED %x\n", ((WINDOWPOS *)l)->flags); break;
    }
    return DefWindowProcA(h, m, w, l);
}

static void tree_look(HWND w) {
    static const LONG objects[] = {OBJID_VSCROLL, OBJID_HSCROLL};
    RECT outer, c;
    POINT at = {0, 0};
    int i, y, x, last = 9999;
    GetWindowRect(w, &outer);
    GetClientRect(w, &c);
    ClientToScreen(w, &at);
    printf("  window %ldx%ld client %ldx%ld at %ld,%ld\n", outer.right - outer.left, outer.bottom - outer.top, c.right, c.bottom, at.x - outer.left, at.y - outer.top);
    for (i = 0; i < 2; i++) {
        SCROLLBARINFO s = {sizeof s};
        BOOL ok = GetScrollBarInfo(w, objects[i], &s);
        printf("  %s bar %d state %lx", i ? "horizontal" : "vertical", ok, s.rgstate[0]);
        if (ok && !(s.rgstate[0] & STATE_SYSTEM_INVISIBLE)) printf(" %ld,%ld-%ld,%ld", s.rcScrollBar.left - outer.left, s.rcScrollBar.top - outer.top, s.rcScrollBar.right - outer.left, s.rcScrollBar.bottom - outer.top);
        printf("\n");
    }
    x = 60;
    printf("  down x %d:", x);
    for (y = 0; y < outer.bottom - outer.top; y++) {
        int hit = (int)SendMessageA(w, WM_NCHITTEST, 0, MAKELPARAM(outer.left + x, outer.top + y));
        if (hit != last) printf(" %d from %d", hit, y);
        last = hit;
    }
    last = 9999;
    printf("\n  across y 10:");
    for (x = 0; x < outer.right - outer.left; x++) {
        int hit = (int)SendMessageA(w, WM_NCHITTEST, 0, MAKELPARAM(outer.left + x, outer.top + 10));
        if (hit != last) printf(" %d from %d", hit, x);
        last = hit;
    }
    last = 9999;
    printf("\n  across y 100:");
    for (x = 0; x < outer.right - outer.left; x++) {
        int hit = (int)SendMessageA(w, WM_NCHITTEST, 0, MAKELPARAM(outer.left + x, outer.top + 100));
        if (hit != last) printf(" %d from %d", hit, x);
        last = hit;
    }
    printf("\n");
}

static void tree_case(const char *title, HWND over, DWORD style, DWORD ex, int none, int left, int top, int right, int bottom) {
    static const RECT nothing = {0, 0, 0, 0};
    HWND w;
    printf("%s\n", title);
    SetRect(&take, left, top, right, bottom);
    frameless = none;
    printf("  made\n");
    w = CreateWindowExA(ex, "tree probe", "", WS_CHILD | WS_VISIBLE | style, 8, 36, 300, 200, over, (HMENU)7, GetModuleHandleA(NULL), NULL);
    tree_look(w);
    printf("  sized 260x180\n");
    SetWindowPos(w, NULL, 0, 0, 260, 180, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    printf("  moved 20,40\n");
    SetWindowPos(w, NULL, 20, 40, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    printf("  taking nothing, SWP_FRAMECHANGED\n");
    take = nothing;
    SetWindowPos(w, NULL, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOSENDCHANGING | SWP_FRAMECHANGED);
    tree_look(w);
    printf("  taking it again, SWP_FRAMECHANGED\n");
    SetRect(&take, left, top, right, bottom);
    SetWindowPos(w, NULL, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOSENDCHANGING | SWP_FRAMECHANGED);
    tree_look(w);
    DestroyWindow(w);
}

static void tree(void) {
    WNDCLASSA c = {0};
    HWND over;
    c.lpfnWndProc = DefWindowProcA;
    c.hInstance = GetModuleHandleA(NULL);
    c.lpszClassName = "tree parent";
    c.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassA(&c);
    c.lpfnWndProc = tree_proc;
    c.lpszClassName = "tree probe";
    RegisterClassA(&c);
    over = CreateWindowA("tree parent", "", WS_POPUP | WS_VISIBLE, 50, 50, 600, 400, NULL, NULL, c.hInstance, NULL);
    tree_case("a header 20 high", over, 0, 0, 0, 0, 20, 0, 0);
    tree_case("a header 20 high under WS_BORDER", over, WS_BORDER, 0, 0, 0, 20, 0, 0);
    tree_case("a header 20 high under WS_EX_CLIENTEDGE with both scroll bars", over, WS_HSCROLL | WS_VSCROLL, WS_EX_CLIENTEDGE, 0, 0, 20, 0, 0);
    tree_case("all four sides with both scroll bars", over, WS_HSCROLL | WS_VSCROLL, 0, 0, 5, 20, 7, 9);
    tree_case("WS_BORDER taken into the client area", over, WS_BORDER, 0, 1, 0, 0, 0, 0);
    DestroyWindow(over);
}

/* ---- CBEM_GETITEM and CBEM_SETITEM of items there are and are not (#2798) ---- */

static void items_ask(HWND w, int wide) {
    static const int at[] = {-2, -1, 0, 2, 3};
    static const UINT masks[] = {0, CBEIF_TEXT, CBEIF_TEXT | CBEIF_IMAGE | CBEIF_SELECTEDIMAGE | CBEIF_OVERLAY | CBEIF_INDENT | CBEIF_LPARAM};
    int i, m;
    for (i = 0; i < 5; i++) {
        printf("    item %d:", at[i]);
        for (m = 0; m < 3; m++) {
            WCHAR text[40] = L"zz";
            COMBOBOXEXITEMW item = {0};
            int got;
            item.mask = masks[m];
            item.iItem = at[i];
            item.pszText = text;
            item.cchTextMax = 40;
            item.iImage = item.iSelectedImage = item.iOverlay = item.iIndent = 7;
            item.lParam = 7;
            if (!wide) lstrcpyA((char *)text, "zz");
            got = (int)SendMessageW(w, wide ? CBEM_GETITEMW : CBEM_GETITEMA, 0, (LPARAM)&item);
            printf(" mask %x get %d ", masks[m], got);
            if (wide) printf("\"%ls\"", text); else printf("\"%s\"", (char *)text);
            printf(" %d %d %d %d %d;", item.iImage, item.iSelectedImage, item.iOverlay, item.iIndent, (int)item.lParam);
        }
        printf("\n");
    }
}

static void items_set(HWND w) {
    static const int at[] = {-2, -1, 0, 2, 3};
    int i;
    for (i = 0; i < 5; i++) {
        COMBOBOXEXITEMW item = {CBEIF_TEXT | CBEIF_IMAGE};
        item.iItem = at[i];
        item.pszText = L"set";
        item.iImage = 1;
        printf("    item %d: set %d count %d\n", at[i], (int)SendMessageW(w, CBEM_SETITEMW, 0, (LPARAM)&item), (int)SendMessageW(w, CB_GETCOUNT, 0, 0));
    }
}

static void items(void) {
    static const DWORD styles[] = {CBS_DROPDOWN, CBS_DROPDOWNLIST};
    INITCOMMONCONTROLSEX all = {sizeof all, ICC_USEREX_CLASSES};
    WNDCLASSW c = {0};
    int i, over, n;
    InitCommonControlsEx(&all);
    c.lpfnWndProc = parent_proc;
    c.hInstance = GetModuleHandleW(NULL);
    c.lpszClassName = L"probe";
    RegisterClassW(&c);
    parent = CreateWindowW(L"probe", L"", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 600, 500, NULL, NULL, c.hInstance, NULL);
    for (i = 0; i < 2; i++) {
        for (over = 0; over < 2; over++) {
            HWND w = make(L"ComboBoxEx32", over, styles[i], 231, 200);
            printf("ComboBoxEx32 %08lx %s\n", styles[i], over ? "over" : "plain");
            printf("  empty\n");
            items_ask(w, 1);
            items_ask(w, 0);
            items_set(w);
            for (n = 0; n < 3; n++) {
                WCHAR text[] = L"one 0";
                COMBOBOXEXITEMW item = {CBEIF_TEXT | CBEIF_LPARAM};
                text[4] = (WCHAR)(L'0' + n);
                item.iItem = n;
                item.pszText = text;
                item.lParam = 100 + n;
                printf("  insert %d\n", (int)SendMessageW(w, CBEM_INSERTITEMW, 0, (LPARAM)&item));
            }
            items_ask(w, 1);
            items_ask(w, 0);
            items_set(w);
            DestroyWindow(w);
        }
    }
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 1 && !strcmp(argv[1], "items")) items();
    if (argc > 1 && !strcmp(argv[1], "tree")) tree();
    if (argc > 1 && !strcmp(argv[1], "menu")) menus();
    if (argc > 1 && !strcmp(argv[1], "compact")) compact();
    if (argc > 1 && !strcmp(argv[1], "super")) super();
    printf("done\n");
    return 0;
}
