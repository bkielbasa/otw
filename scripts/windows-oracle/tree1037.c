/* When a tree view takes its horizontal scroll bar away (#1037).
 *
 * A 150 x 60 tree (TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT, no
 * border): "Item" (with "Hidden" collapsed under it), "Second" (with
 * "Child" expanded under it) and "Third". A label is made wider than the
 * client area (the bar comes), then short again; then one more thing
 * happens, each in a fresh tree: another label changed, WM_SIZE (the same
 * size, and wider then back), TVM_SETITEMHEIGHT, WM_SETFONT, TVM_SETINDENT,
 * a collapse and an expand, an item inserted or deleted, the item that was
 * wide deleted, TVM_SORTCHILDREN, TVM_ENSUREVISIBLE, TVM_SETIMAGELIST, a
 * paint, TVM_SELECTITEM, scrolling. After each: the style's scroll bits,
 * the client area and SB_HORZ (min, max, page, pos). Also the wide label
 * on a child that is then collapsed, and a parent answering CDRF_NEWFONT
 * with a 30-pixel Arial (draw1013's case).
 *
 *   cl /nologo /W3 tree1037.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DTREE_V6 /Fetree1037v6.exe tree1037.c user32.lib gdi32.lib comctl32.lib
 *
 * Without TREE_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef TREE_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top, tree;
static HTREEITEM items[16];
static int item_count;
static int new_font;
static HFONT arial;
static int second_gone;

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

static DWORD WINAPI watchdog(LPVOID unused) {
    (void)unused;
    Sleep(120000);
    printf("watchdog: out of time\n");
    ExitProcess(3);
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY && new_font) {
        NMHDR *h = (NMHDR *)lp;
        if (h->code == NM_CUSTOMDRAW && h->hwndFrom == tree) {
            NMTVCUSTOMDRAW *cd = (NMTVCUSTOMDRAW *)h;
            if (cd->nmcd.dwDrawStage == CDDS_PREPAINT)
                return CDRF_NOTIFYITEMDRAW;
            if (cd->nmcd.dwDrawStage == CDDS_ITEMPREPAINT) {
                if (cd->nmcd.hdc)
                    SelectObject(cd->nmcd.hdc, arial);
                return CDRF_NEWFONT;
            }
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static HTREEITEM add(HTREEITEM parent, const WCHAR *text) {
    TVINSERTSTRUCTW is;
    memset(&is, 0, sizeof is);
    is.hParent = parent;
    is.hInsertAfter = TVI_LAST;
    is.item.mask = TVIF_TEXT;
    is.item.pszText = (WCHAR *)text;
    HTREEITEM h = (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&is);
    items[item_count++] = h;
    return h;
}

static void new_tree(void) {
    item_count = 0;
    tree = CreateWindowExW(0, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT, 10, 10, 150, 60, top, (HMENU)7, GetModuleHandleW(0), 0);
    HTREEITEM a = add(TVI_ROOT, L"Item");
    add(a, L"Hidden");
    HTREEITEM b = add(TVI_ROOT, L"Second");
    add(b, L"Child");
    add(TVI_ROOT, L"Third");
    SendMessageW(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)b);
    UpdateWindow(tree);
}

static void set_text(int n, const WCHAR *text) {
    TVITEMW it;
    memset(&it, 0, sizeof it);
    it.mask = TVIF_TEXT;
    it.hItem = items[n];
    it.pszText = (WCHAR *)text;
    SendMessageW(tree, TVM_SETITEMW, 0, (LPARAM)&it);
}

static void state(const char *when) {
    RECT cr;
    GetClientRect(tree, &cr);
    SCROLLINFO si = {sizeof si, SIF_ALL};
    BOOL h = GetScrollInfo(tree, SB_HORZ, &si);
    DWORD style = (DWORD)GetWindowLongW(tree, GWL_STYLE);
    printf("    %s: %s%s client %ld x %ld", when, style & WS_HSCROLL ? "WS_HSCROLL " : "", style & WS_VSCROLL ? "WS_VSCROLL" : "", cr.right, cr.bottom);
    if (h)
        printf(" SB_HORZ %d..%d page %u pos %d", si.nMin, si.nMax, si.nPage, si.nPos);
    RECT r;
    *(HTREEITEM *)&r = items[2];
    if (!second_gone && SendMessageW(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r))
        printf("; Second's label %ld..%ld", r.left, r.right);
    printf("\n");
}

static const WCHAR *const WIDE = L"Second, a label wider than the tree";

/* Fresh tree, the second item's label made wide then short, then `step`. */
static void after_shrink(const char *what, int step) {
    new_tree();
    printf("  %s\n", what);
    state("made");
    set_text(2, WIDE);
    UpdateWindow(tree);
    state("wide");
    set_text(2, L"Two");
    UpdateWindow(tree);
    state("short again");
    switch (step) {
    case 0:
        break;
    case 1:
        set_text(0, L"First");
        break;
    case 2:
        SetWindowPos(tree, 0, 0, 0, 150, 60, SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED);
        break;
    case 3:
        SetWindowPos(tree, 0, 0, 0, 300, 60, SWP_NOMOVE | SWP_NOZORDER);
        state("300 x 60");
        SetWindowPos(tree, 0, 0, 0, 150, 60, SWP_NOMOVE | SWP_NOZORDER);
        break;
    case 4:
        SendMessageW(tree, TVM_SETITEMHEIGHT, 20, 0);
        break;
    case 5:
        SendMessageW(tree, WM_SETFONT, (WPARAM)SendMessageW(tree, WM_GETFONT, 0, 0), TRUE);
        break;
    case 6:
        SendMessageW(tree, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), TRUE);
        break;
    case 7:
        SendMessageW(tree, TVM_SETINDENT, 25, 0);
        break;
    case 8:
        SendMessageW(tree, TVM_EXPAND, TVE_COLLAPSE, (LPARAM)items[2]);
        state("collapsed");
        SendMessageW(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)items[2]);
        break;
    case 9:
        SendMessageW(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)items[0]);
        break;
    case 10:
        add(TVI_ROOT, L"Fourth");
        break;
    case 11:
        SendMessageW(tree, TVM_DELETEITEM, 0, (LPARAM)items[4]);
        break;
    case 12:
        SendMessageW(tree, TVM_DELETEITEM, 0, (LPARAM)items[2]);
        second_gone = 1;
        break;
    case 13:
        SendMessageW(tree, TVM_SORTCHILDREN, 0, (LPARAM)TVI_ROOT);
        break;
    case 14:
        SendMessageW(tree, TVM_ENSUREVISIBLE, 0, (LPARAM)items[4]);
        break;
    case 15: {
        HIMAGELIST il = ImageList_Create(16, 16, ILC_COLOR32, 1, 1);
        SendMessageW(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)il);
        break;
    }
    case 16:
        InvalidateRect(tree, 0, TRUE);
        break;
    case 17:
        SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)items[4]);
        break;
    case 18:
        SendMessageW(tree, WM_VSCROLL, SB_LINEDOWN, 0);
        break;
    case 19:
        SendMessageW(tree, WM_HSCROLL, SB_LINERIGHT, 0);
        break;
    case 20:
        set_text(2, WIDE);
        state("wide again");
        set_text(2, L"Two");
        break;
    case 21:
        SendMessageW(tree, TVM_SETITEMHEIGHT, (WPARAM)-1, 0);
        break;
    case 22:
        SetWindowLongW(tree, GWL_STYLE, GetWindowLongW(tree, GWL_STYLE) | TVS_NOHSCROLL);
        state("TVS_NOHSCROLL added");
        SetWindowLongW(tree, GWL_STYLE, GetWindowLongW(tree, GWL_STYLE) & ~TVS_NOHSCROLL);
        break;
    case 23:
        SendMessageW(tree, TVM_DELETEITEM, 0, (LPARAM)items[3]);
        break;
    case 24:
        SendMessageW(tree, TVM_SETINDENT, (WPARAM)SendMessageW(tree, TVM_GETINDENT, 0, 0), 0);
        break;
    }
    UpdateWindow(tree);
    state("then");
    second_gone = 0;
    DestroyWindow(tree);
    tree = 0;
}

int main(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_TREEVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Tree1037";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Tree1037", L"Tree1037", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 420, 340, 0, 0, 0, 0);
    arial = CreateFontW(-30, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Arial");
    spin(100);
#ifdef TREE_V6
    printf("tree1037: comctl32 version 6\n");
#else
    printf("tree1037: comctl32 version 5\n");
#endif
    static const char *const steps[] = {
        "nothing more", "the first item's text", "SetWindowPos the same size, SWP_FRAMECHANGED", "SetWindowPos 300 x 60, then 150 x 60",
        "TVM_SETITEMHEIGHT 20", "WM_SETFONT its own font", "WM_SETFONT DEFAULT_GUI_FONT", "TVM_SETINDENT 25",
        "the second item collapsed, then expanded", "the first item expanded", "an item added", "the last item deleted",
        "the item that was wide deleted", "TVM_SORTCHILDREN of the root", "TVM_ENSUREVISIBLE of the last item", "TVM_SETIMAGELIST",
        "InvalidateRect and a paint", "TVM_SELECTITEM of the last item", "SB_LINEDOWN", "SB_LINERIGHT",
        "wide and short again", "TVM_SETITEMHEIGHT -1", "TVS_NOHSCROLL added and taken off", "the child deleted",
        "TVM_SETINDENT the same"};
    for (int pass = 0; pass < 2; pass++) {
        new_font = pass;
        printf(pass ? "1037 the parent answers CDRF_NEWFONT, a 30-pixel Arial\n" : "1037 the tree's own font\n");
        for (int s = 0; s < (int)(sizeof steps / sizeof steps[0]); s++)
            after_shrink(steps[s], s);
    }
    /* The wide label on the child, then its parent collapsed. */
    new_font = 0;
    printf("1037 the child's label wide\n");
    new_tree();
    set_text(3, WIDE);
    UpdateWindow(tree);
    state("wide child");
    SendMessageW(tree, TVM_EXPAND, TVE_COLLAPSE, (LPARAM)items[2]);
    UpdateWindow(tree);
    state("its parent collapsed");
    SendMessageW(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)items[2]);
    UpdateWindow(tree);
    state("expanded again");
    set_text(3, L"C");
    UpdateWindow(tree);
    state("short");
    SendMessageW(tree, TVM_EXPAND, TVE_COLLAPSE, (LPARAM)items[2]);
    UpdateWindow(tree);
    state("its parent collapsed");
    DestroyWindow(tree);
    /* An item added with a wide label, then deleted. */
    printf("1037 a wide item added, then deleted\n");
    new_tree();
    HTREEITEM w = add(TVI_ROOT, WIDE);
    UpdateWindow(tree);
    state("added");
    SendMessageW(tree, TVM_DELETEITEM, 0, (LPARAM)w);
    UpdateWindow(tree);
    state("deleted");
    DestroyWindow(tree);
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
