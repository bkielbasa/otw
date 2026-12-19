/* A TVS_CHECKBOXES tree view's check boxes (#984): the state image list
 * the tree makes for itself (when, how many images, their size and
 * pixels), the state its items get, what a click on the box, the space
 * bar and TVM_SETITEM do to it and what the parent is told, and
 * TVM_HITTEST along a row.
 *
 *   cl /nologo /W3 tree984.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DTREE_V6 /Fetree984v6.exe tree984.c user32.lib gdi32.lib comctl32.lib
 *   tree984.exe > tree984.txt
 *
 * Without TREE_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef TREE_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#ifndef TVN_ITEMCHANGINGW
#define TVN_ITEMCHANGINGW (TVN_FIRST - 17)
#define TVN_ITEMCHANGEDW (TVN_FIRST - 19)
#endif

static HINSTANCE inst;
static HWND top, tree;
static HTREEITEM items[4];
static int logging, answer_click, answer_changing, answer_stateimage;

static int index_of(HTREEITEM h) {
    for (int i = 0; i < 4; i++)
        if (items[i] == h)
            return i;
    return h ? 9 : -1;
}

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

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY && logging) {
        NMHDR *h = (NMHDR *)lp;
        int code = (int)h->code;
        if (code == NM_CUSTOMDRAW)
            return 0;
        if (code == TVN_ITEMCHANGINGW || code == TVN_ITEMCHANGEDW || code == TVN_FIRST - 16 || code == TVN_FIRST - 18) {
            NMTVITEMCHANGE *c = (NMTVITEMCHANGE *)lp;
            printf("     WM_NOTIFY %d item %d changed %x new %x old %x\n", code, index_of(c->hItem), c->uChanged, c->uStateNew, c->uStateOld);
            return code == TVN_ITEMCHANGINGW ? answer_changing : 0;
        }
        if (code == TVN_SELCHANGINGW || code == TVN_SELCHANGEDW) {
            NMTREEVIEWW *t = (NMTREEVIEWW *)lp;
            printf("     WM_NOTIFY %d action %u old %d new %d new state %x\n", code, t->action, index_of(t->itemOld.hItem), index_of(t->itemNew.hItem), t->itemNew.state);
            return 0;
        }
        if (code == TVN_KEYDOWN) {
            NMTVKEYDOWN *k = (NMTVKEYDOWN *)lp;
            printf("     WM_NOTIFY %d key %x\n", code, k->wVKey);
            return 0;
        }
        if (code == NM_FIRST - 24) {
            /* NMTVSTATEIMAGECHANGING: NMHDR, hti, the old and new state
             * image. */
            struct {
                NMHDR hdr;
                HTREEITEM hti;
                int old_index, new_index;
            } *c = (void *)lp;
            printf("     WM_NOTIFY %d item %d old %d new %d\n", code, index_of(c->hti), c->old_index, c->new_index);
            return answer_stateimage;
        }
        printf("     WM_NOTIFY %d\n", code);
        if (code == NM_CLICK)
            return answer_click;
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static UINT state_of(int i) { return (UINT)SendMessageW(tree, TVM_GETITEMSTATE, (WPARAM)items[i], 0xFFFF); }

static void states(const char *what) {
    printf("    %s: states", what);
    for (int i = 0; i < 4; i++)
        if (items[i])
            printf(" %x", state_of(i));
    printf("\n");
}

static void list_info(const char *what) {
    HIMAGELIST list = (HIMAGELIST)SendMessageW(tree, TVM_GETIMAGELIST, TVSIL_STATE, 0);
    int cx = 0, cy = 0;
    if (list)
        ImageList_GetIconSize(list, &cx, &cy);
    printf("    %s: state list %s, %d images %d x %d; item height %d, indent %d\n", what, list ? "made" : "none", list ? ImageList_GetImageCount(list) : 0, cx, cy, (int)SendMessageW(tree, TVM_GETITEMHEIGHT, 0, 0), (int)SendMessageW(tree, TVM_GETINDENT, 0, 0));
}

static HTREEITEM insert(HTREEITEM parent, const WCHAR *text, UINT mask, UINT state, UINT state_mask) {
    TVINSERTSTRUCTW is = {0};
    is.hParent = parent;
    is.hInsertAfter = TVI_LAST;
    is.item.mask = TVIF_TEXT | mask;
    is.item.pszText = (WCHAR *)text;
    is.item.state = state;
    is.item.stateMask = state_mask;
    return (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&is);
}

static void fill(void) {
    memset(items, 0, sizeof items);
    items[0] = insert(TVI_ROOT, L"Root", 0, 0, 0);
    items[1] = insert(items[0], L"Child one", 0, 0, 0);
    items[2] = insert(items[0], L"Child two", 0, 0, 0);
    items[3] = insert(TVI_ROOT, L"Second", 0, 0, 0);
    SendMessageW(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)items[0]);
}

static void make(DWORD style) {
    tree = CreateWindowExW(0, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | WS_BORDER | style, 10, 10, 200, 150, top, (HMENU)77, inst, 0);
}

static void hits(int row) {
    RECT r = {0};
    int last = -2;
    *(HTREEITEM *)&r = items[row];
    SendMessageW(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r);
    printf("    TVM_HITTEST along row %d (label %ld..%ld, %ld..%ld) at y %ld:", row, r.left, r.right, r.top, r.bottom, (r.top + r.bottom) / 2);
    for (int x = 0; x < 120; x++) {
        TVHITTESTINFO ht = {{x, (r.top + r.bottom) / 2}, 0, 0};
        SendMessageW(tree, TVM_HITTEST, 0, (LPARAM)&ht);
        if ((int)ht.flags != last)
            printf(" %d:%x", x, ht.flags), last = (int)ht.flags;
    }
    printf("\n");
}

/* The tree's client pixels over a rectangle, one hex colour each. */
static void pixels(const char *what, int x0, int y0, int w, int h) {
    HDC dc = GetDC(tree);
    printf("    pixels %s (%d,%d %d x %d):\n", what, x0, y0, w, h);
    for (int y = y0; y < y0 + h; y++) {
        printf("     ");
        for (int x = x0; x < x0 + w; x++)
            printf(" %06lx", (unsigned long)GetPixel(dc, x, y));
        printf("\n");
    }
    ReleaseDC(tree, dc);
}

/* The state list's images drawn on 0xFF00FF (ILD_NORMAL). */
static void images(void) {
    HIMAGELIST list = (HIMAGELIST)SendMessageW(tree, TVM_GETIMAGELIST, TVSIL_STATE, 0);
    int cx = 0, cy = 0, n;
    if (!list)
        return;
    ImageList_GetIconSize(list, &cx, &cy);
    n = ImageList_GetImageCount(list);
    for (int i = 0; i < n; i++) {
        HDC screen = GetDC(0), dc = CreateCompatibleDC(screen);
        HBITMAP bmp = CreateCompatibleBitmap(screen, cx, cy), old = (HBITMAP)SelectObject(dc, bmp);
        HBRUSH magenta = CreateSolidBrush(RGB(255, 0, 255));
        RECT all = {0, 0, cx, cy};
        IMAGEINFO info = {0};
        FillRect(dc, &all, magenta);
        ImageList_Draw(list, i, dc, 0, 0, ILD_NORMAL);
        ImageList_GetImageInfo(list, i, &info);
        printf("    state image %d (mask %s):\n", i, info.hbmMask ? "yes" : "no");
        for (int y = 0; y < cy; y++) {
            printf("     ");
            for (int x = 0; x < cx; x++)
                printf(" %06lx", (unsigned long)GetPixel(dc, x, y));
            printf("\n");
        }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteObject(magenta);
        DeleteDC(dc);
        ReleaseDC(0, screen);
    }
}

static POINT box_of(int i) {
    RECT r = {0};
    POINT p;
    *(HTREEITEM *)&r = items[i];
    SendMessageW(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r);
    p.x = r.left - 8;
    p.y = (r.top + r.bottom) / 2;
    return p;
}

/* A click by posted messages: the button's up posted first, then its
 * down sent, as the tree may wait for the up itself. */
static void posted_click(int i, const char *what) {
    POINT p = box_of(i);
    printf("   %s on item %d at %ld,%ld:\n", what, i, p.x, p.y);
    logging = 1;
    PostMessageW(tree, WM_LBUTTONUP, 0, MAKELPARAM(p.x, p.y));
    SendMessageW(tree, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(p.x, p.y));
    printf("    (down sent)\n");
    spin(100);
    logging = 0;
    states("after");
}

static void real_click(int i, int dx, const char *what) {
    POINT p = box_of(i);
    INPUT in[2];
    p.x += dx;
    printf("   %s on item %d at %ld,%ld (SendInput):\n", what, i, p.x, p.y);
    ClientToScreen(tree, &p);
    SetCursorPos(p.x, p.y);
    spin(50);
    logging = 1;
    /* Down and up in one SendInput: the tree waits for the up in a loop
     * of its own on the down. */
    memset(in, 0, sizeof in);
    in[0].type = in[1].type = INPUT_MOUSE;
    in[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(2, in, sizeof in[0]);
    spin(300);
    logging = 0;
    states("after");
    SetCursorPos(600, 500);
    spin(600);
}

static void key(UINT vk, const char *what) {
    printf("   %s:\n", what);
    logging = 1;
    SendMessageW(tree, WM_KEYDOWN, vk, 1);
    printf("    (WM_KEYDOWN)\n");
    states("between");
    if (vk == VK_SPACE) {
        SendMessageW(tree, WM_CHAR, L' ', 1);
        printf("    (WM_CHAR)\n");
        states("between");
    }
    SendMessageW(tree, WM_KEYUP, vk, 0xC0000001);
    printf("    (WM_KEYUP)\n");
    logging = 0;
    states("after");
}

static void set_state(int i, UINT state, UINT mask, const char *what) {
    TVITEMW it = {0};
    it.mask = TVIF_STATE;
    it.hItem = items[i];
    it.state = state;
    it.stateMask = mask;
    printf("   %s:\n", what);
    logging = 1;
    printf("    answered %d\n", (int)SendMessageW(tree, TVM_SETITEMW, 0, (LPARAM)&it));
    logging = 0;
    states("after");
}

static void checks(void) {
    static const struct {
        const char *name;
        DWORD style;
    } styles[] = {{"TVS_CHECKBOXES", TVS_CHECKBOXES}, {"TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS", TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS}};
    for (int s = 0; s < 2; s++) {
        printf("  a tree made with %s:\n", styles[s].name);
        make(styles[s].style);
        list_info("made");
        fill();
        list_info("filled");
        states("filled");
        UpdateWindow(tree);
        spin(50);
        list_info("painted");
        states("painted");
        hits(0);
        hits(1);
        if (s == 0)
            images();
        {
            POINT p = box_of(0);
            pixels("of row 0 unchecked", 0, 0, p.x + 10, 18);
        }
        SetFocus(tree);
        spin(50);
        logging = 1;
        printf("   TVM_SELECTITEM TVGN_CARET item 1:\n");
        SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)items[1]);
        logging = 0;
        states("after");
        posted_click(0, "a posted click on the box");
        {
            POINT p = box_of(0);
            UpdateWindow(tree);
            pixels("of row 0 after", 0, 0, p.x + 10, 18);
        }
        posted_click(0, "again");
        real_click(2, 0, "a real click on the box");
        real_click(2, 0, "again");
        real_click(3, 30, "a real click on the label");
        key(VK_SPACE, "the space bar, item 3 selected");
        key(VK_SPACE, "the space bar again");
        key(VK_RETURN, "Enter");
        set_state(1, INDEXTOSTATEIMAGEMASK(2), TVIS_STATEIMAGEMASK, "TVM_SETITEM item 1 state image 2");
        set_state(1, INDEXTOSTATEIMAGEMASK(0), TVIS_STATEIMAGEMASK, "TVM_SETITEM item 1 state image 0");
        set_state(1, TVIS_BOLD, TVIS_BOLD, "TVM_SETITEM item 1 TVIS_BOLD");
        posted_click(1, "a posted click on the box of item 1 (state image 0)");
        set_state(1, INDEXTOSTATEIMAGEMASK(3), TVIS_STATEIMAGEMASK, "TVM_SETITEM item 1 state image 3");
        posted_click(1, "a posted click on the box of item 1 (state image 3)");
        answer_click = 1;
        posted_click(2, "a posted click, NM_CLICK answered 1");
        answer_click = 0;
        answer_changing = 1;
        posted_click(2, "a posted click, TVN_ITEMCHANGING answered 1");
        SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)items[2]);
        key(VK_SPACE, "the space bar, item 2 selected, TVN_ITEMCHANGING answered 1");
        answer_changing = 0;
        DestroyWindow(tree);
    }

    printf("  inserted with a state:\n");
    make(TVS_CHECKBOXES);
    memset(items, 0, sizeof items);
    items[0] = insert(TVI_ROOT, L"Given 2", TVIF_STATE, INDEXTOSTATEIMAGEMASK(2), TVIS_STATEIMAGEMASK);
    items[1] = insert(TVI_ROOT, L"Given 0", TVIF_STATE, INDEXTOSTATEIMAGEMASK(0), TVIS_STATEIMAGEMASK);
    items[2] = insert(TVI_ROOT, L"Given bold", TVIF_STATE, TVIS_BOLD, TVIS_BOLD);
    items[3] = insert(TVI_ROOT, L"Given 2 no mask", TVIF_STATE, INDEXTOSTATEIMAGEMASK(2), 0);
    states("inserted");
    DestroyWindow(tree);

    printf("  TVS_CHECKBOXES set with SetWindowLong:\n");
    make(TVS_HASLINES);
    list_info("made without");
    SetWindowLongW(tree, GWL_STYLE, GetWindowLongW(tree, GWL_STYLE) | TVS_CHECKBOXES);
    list_info("then the style");
    fill();
    list_info("filled");
    states("filled");
    DestroyWindow(tree);
    make(TVS_HASLINES);
    fill();
    SetWindowLongW(tree, GWL_STYLE, GetWindowLongW(tree, GWL_STYLE) | TVS_CHECKBOXES);
    list_info("filled, then the style");
    states("filled, then the style");
    UpdateWindow(tree);
    states("painted");
    SetWindowLongW(tree, GWL_STYLE, GetWindowLongW(tree, GWL_STYLE) & ~TVS_CHECKBOXES);
    list_info("the style taken off");
    states("the style taken off");
    DestroyWindow(tree);

    printf("  a program's state list on a TVS_CHECKBOXES tree:\n");
    make(TVS_CHECKBOXES);
    {
        HIMAGELIST own = ImageList_Create(13, 13, ILC_COLOR24, 2, 2), old;
        list_info("made");
        old = (HIMAGELIST)SendMessageW(tree, TVM_SETIMAGELIST, TVSIL_STATE, (LPARAM)own);
        printf("    TVM_SETIMAGELIST answered %s\n", old ? "the tree's" : "0");
        list_info("set");
        fill();
        states("filled");
    }
    DestroyWindow(tree);
}

/* The first and last row and column of the state image column of row 0
 * that differ from the window's background. */
static void ink(const char *what) {
    HDC dc = GetDC(tree);
    RECT r = {0};
    int top = -1, bottom = -1, left = 999, right = -1;
    COLORREF back = GetSysColor(COLOR_WINDOW);
    *(HTREEITEM *)&r = items[0];
    SendMessageW(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r);
    for (int y = 0; y < r.bottom; y++)
        for (int x = 0; x < r.left; x++)
            if (GetPixel(dc, x, y) != back) {
                if (top < 0)
                    top = y;
                bottom = y;
                if (x < left)
                    left = x;
                if (x > right)
                    right = x;
            }
    printf("    %s: row 0 is %ld..%ld high, its label from %ld; the box's ink x %d..%d, y %d..%d\n", what, r.top, r.bottom, r.left, left, right, top, bottom);
    ReleaseDC(tree, dc);
}

static void round3(void) {
    printf("  where the box is drawn by the row's height:\n");
    {
        static const int heights[] = {0, 16, 17, 20, 24, 25, 31, 40};
        for (int n = 0; n < 2; n++)
            for (int i = 0; i < (int)(sizeof heights / sizeof heights[0]); i++) {
                char what[96];
                make(TVS_CHECKBOXES | (n ? TVS_NONEVENHEIGHT : 0));
                fill();
                if (heights[i])
                    SendMessageW(tree, TVM_SETITEMHEIGHT, heights[i], 0);
                InvalidateRect(tree, 0, TRUE);
                UpdateWindow(tree);
                sprintf(what, "%sTVM_SETITEMHEIGHT %d (item height %d)", n ? "TVS_NONEVENHEIGHT, " : "", heights[i], (int)SendMessageW(tree, TVM_GETITEMHEIGHT, 0, 0));
                ink(what);
                DestroyWindow(tree);
            }
    }
    printf("  the style added after the items:\n");
    make(TVS_HASLINES);
    fill();
    states("filled without it");
    list_info("filled without it");
    logging = 1;
    SetWindowLongW(tree, GWL_STYLE, GetWindowLongW(tree, GWL_STYLE) | TVS_CHECKBOXES);
    logging = 0;
    states("the style added");
    set_state(1, INDEXTOSTATEIMAGEMASK(0), TVIS_STATEIMAGEMASK, "TVM_SETITEM item 1 state image 0");
    logging = 1;
    SetWindowLongW(tree, GWL_STYLE, GetWindowLongW(tree, GWL_STYLE) & ~TVS_CHECKBOXES);
    states("taken off");
    SetWindowLongW(tree, GWL_STYLE, GetWindowLongW(tree, GWL_STYLE) | TVS_CHECKBOXES);
    logging = 0;
    states("added again");
    list_info("added again");
    DestroyWindow(tree);

    printf("  a program's state list set before the first paint:\n");
    make(TVS_CHECKBOXES);
    {
        HIMAGELIST own = ImageList_Create(13, 13, ILC_COLOR24, 2, 2), now;
        SendMessageW(tree, TVM_SETIMAGELIST, TVSIL_STATE, (LPARAM)own);
        fill();
        UpdateWindow(tree);
        now = (HIMAGELIST)SendMessageW(tree, TVM_GETIMAGELIST, TVSIL_STATE, 0);
        printf("    painted: the state list is %s\n", now == own ? "the program's" : now ? "another" : "none");
        now = (HIMAGELIST)SendMessageW(tree, TVM_SETIMAGELIST, TVSIL_STATE, 0);
        printf("    TVM_SETIMAGELIST 0 answered %s\n", now == own ? "the program's" : now ? "another" : "0");
        InvalidateRect(tree, 0, TRUE);
        UpdateWindow(tree);
        list_info("then painted");
    }
    DestroyWindow(tree);
    printf("  the tree's own list taken away:\n");
    make(TVS_CHECKBOXES);
    fill();
    UpdateWindow(tree);
    {
        HIMAGELIST mine = (HIMAGELIST)SendMessageW(tree, TVM_SETIMAGELIST, TVSIL_STATE, 0);
        printf("    TVM_SETIMAGELIST 0 answered %s; ImageList_GetImageCount of it %d\n", mine ? "its list" : "0", mine ? ImageList_GetImageCount(mine) : -1);
        InvalidateRect(tree, 0, TRUE);
        UpdateWindow(tree);
        list_info("then painted");
    }
    DestroyWindow(tree);

    printf("  answers:\n");
    make(TVS_CHECKBOXES);
    fill();
    UpdateWindow(tree);
    answer_stateimage = 1;
    posted_click(0, "NM_TVSTATEIMAGECHANGING answered 1, a posted click");
    SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)items[3]);
    key(VK_SPACE, "NM_TVSTATEIMAGECHANGING answered 1, the space bar");
    answer_stateimage = 0;
    answer_changing = 1;
    set_state(1, INDEXTOSTATEIMAGEMASK(2), TVIS_STATEIMAGEMASK, "TVN_ITEMCHANGING answered 1, TVM_SETITEM item 1 state image 2");
    set_state(1, TVIS_BOLD, TVIS_BOLD, "TVN_ITEMCHANGING answered 1, TVM_SETITEM item 1 TVIS_BOLD");
    logging = 1;
    printf("   TVN_ITEMCHANGING answered 1, TVM_SELECTITEM item 1:\n");
    SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)items[1]);
    logging = 0;
    states("after");
    answer_changing = 0;
    logging = 1;
    printf("   TVM_EXPAND collapse item 0:\n");
    SendMessageW(tree, TVM_EXPAND, TVE_COLLAPSE, (LPARAM)items[0]);
    logging = 0;
    states("after");
    DestroyWindow(tree);

    printf("  a tree without TVS_CHECKBOXES:\n");
    make(TVS_HASLINES);
    fill();
    states("filled");
    UpdateWindow(tree);
    logging = 1;
    printf("   TVM_SELECTITEM item 2:\n");
    SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)items[2]);
    logging = 0;
    set_state(1, INDEXTOSTATEIMAGEMASK(2), TVIS_STATEIMAGEMASK, "TVM_SETITEM item 1 state image 2");
    key(VK_SPACE, "the space bar, item 2 selected");
    DestroyWindow(tree);
}

/* A probe that hangs ends itself and says so. */
static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(150000);
    printf("watchdog: no end after 150 s\n");
    ExitProcess(3);
}

int main(void) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_TREEVIEW_CLASSES};
    OSVERSIONINFOW ver = {sizeof ver};
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    inst = GetModuleHandleW(0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.lpszClassName = L"Tree984";
    RegisterClassW(&wc);
#pragma warning(suppress : 4996)
    GetVersionExW(&ver);
#ifdef TREE_V6
    printf("tree984 (comctl32 version 6): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#else
    printf("tree984 (comctl32 version 5): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#endif
    top = CreateWindowExW(WS_EX_TOPMOST, L"Tree984", L"tree984", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 0, 0, 400, 300, 0, 0, inst, 0);
    SetForegroundWindow(top);
    UpdateWindow(top);
    spin(100);
    checks();
    round3();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
