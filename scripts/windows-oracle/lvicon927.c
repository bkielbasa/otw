/* What a list view's icon views do that wrap897.c did not ask (#918,
 * #927): the items' places with and without image lists, after
 * LVM_SETICONSPACING, with labels wider than a cell, with LVS_ALIGNLEFT,
 * after a resize with and without LVS_AUTOARRANGE, a list view's columns
 * after LVM_SETCOLUMNWIDTH, and how far a line of each scroll bar goes.
 *
 *   cl /nologo /W3 lvicon927.c user32.lib gdi32.lib comctl32.lib
 *   lvicon927.exe > lvicon927.txt
 *
 * No manifest: comctl32 version 5, the system font. Every list view is a
 * child of one popup window, made with WS_EX_CLIENTEDGE. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

static HWND top;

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

static void place(const char *what, HWND hwnd) {
    RECT cr;
    GetClientRect(hwnd, &cr);
    printf("  %s: style %08lx, client %ld x %ld", what, (DWORD)GetWindowLongW(hwnd, GWL_STYLE), cr.right, cr.bottom);
    for (int bar = 0; bar < 2; bar++) {
        SCROLLINFO si;
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_ALL;
        BOOL ok = GetScrollInfo(hwnd, bar ? SB_VERT : SB_HORZ, &si);
        printf("; %s %d: %d..%d page %u pos %d", bar ? "SB_VERT" : "SB_HORZ", ok, si.nMin, si.nMax, si.nPage, si.nPos);
    }
    printf("\n");
}

static void rect(HWND lv, int index, int part, const char *name) {
    RECT r = {0};
    r.left = part;
    if (SendMessageW(lv, LVM_GETITEMRECT, index, (LPARAM)&r))
        printf(" %s %ld %ld %ld %ld", name, r.left, r.top, r.right, r.bottom);
    else
        printf(" %s none", name);
}

static void facts(const char *what, HWND lv) {
    POINT origin = {0, 0};
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    DWORD spacing = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, 0, 0), small_spacing = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, 1, 0);
    RECT view = {0};
    BOOL has_origin = (BOOL)SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&origin), has_view = (BOOL)SendMessageW(lv, LVM_GETVIEWRECT, 0, (LPARAM)&view);
    place(what, lv);
    printf("  %s: count %d, per page %d, top index %d, column width %d, spacing %d x %d (small %d x %d), origin %d: %ld,%ld, view rect %d: %ld %ld %ld %ld\n", what, count, (int)SendMessageW(lv, LVM_GETCOUNTPERPAGE, 0, 0),
           (int)SendMessageW(lv, LVM_GETTOPINDEX, 0, 0), (int)SendMessageW(lv, LVM_GETCOLUMNWIDTH, 0, 0), LOWORD(spacing), HIWORD(spacing), LOWORD(small_spacing), HIWORD(small_spacing), has_origin, origin.x, origin.y, has_view, view.left,
           view.top, view.right, view.bottom);
    for (int i = 0; i < count; i++) {
        if (i > 5 && i < count - 2)
            continue;
        printf("  %s: item %d:", what, i);
        rect(lv, i, LVIR_BOUNDS, "bounds");
        rect(lv, i, LVIR_ICON, "icon");
        rect(lv, i, LVIR_LABEL, "label");
        rect(lv, i, LVIR_SELECTBOUNDS, "select");
        printf("\n");
    }
}

static void origin_after(const char *what, HWND lv) {
    POINT origin = {0, 0};
    SCROLLINFO h, v;
    memset(&h, 0, sizeof h);
    h.cbSize = sizeof h;
    h.fMask = SIF_ALL;
    v = h;
    BOOL has = (BOOL)SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&origin);
    GetScrollInfo(lv, SB_HORZ, &h);
    GetScrollInfo(lv, SB_VERT, &v);
    printf("   %s: origin %d: %ld,%ld, top index %d, SB_HORZ pos %d, SB_VERT pos %d;", what, has, origin.x, origin.y, (int)SendMessageW(lv, LVM_GETTOPINDEX, 0, 0), h.nPos, v.nPos);
    rect(lv, 0, LVIR_BOUNDS, "item 0 bounds");
    printf("\n");
}

/* A line and a page of each bar, the wheel, and back. */
static void scrolls(HWND lv) {
    static const struct { UINT msg; int code; const char *name; } codes[] = {
        {WM_VSCROLL, SB_LINEDOWN, "WM_VSCROLL SB_LINEDOWN"}, {WM_VSCROLL, SB_PAGEDOWN, "WM_VSCROLL SB_PAGEDOWN"}, {WM_VSCROLL, SB_BOTTOM, "WM_VSCROLL SB_BOTTOM"},
        {WM_VSCROLL, SB_LINEUP, "WM_VSCROLL SB_LINEUP"},     {WM_VSCROLL, SB_TOP, "WM_VSCROLL SB_TOP"},           {WM_HSCROLL, SB_LINERIGHT, "WM_HSCROLL SB_LINERIGHT"},
        {WM_HSCROLL, SB_PAGERIGHT, "WM_HSCROLL SB_PAGERIGHT"}, {WM_HSCROLL, SB_RIGHT, "WM_HSCROLL SB_RIGHT"},     {WM_HSCROLL, SB_LINELEFT, "WM_HSCROLL SB_LINELEFT"},
        {WM_HSCROLL, SB_LEFT, "WM_HSCROLL SB_LEFT"},
    };
    for (int i = 0; i < 10; i++) {
        SendMessageW(lv, codes[i].msg, codes[i].code, 0);
        origin_after(codes[i].name, lv);
    }
    POINT p = {20, 20};
    ClientToScreen(lv, &p);
    SendMessageW(lv, WM_MOUSEWHEEL, MAKEWPARAM(0, -WHEEL_DELTA), MAKELPARAM(p.x, p.y));
    origin_after("a wheel notch down", lv);
    SendMessageW(lv, WM_MOUSEWHEEL, MAKEWPARAM(0, WHEEL_DELTA), MAKELPARAM(p.x, p.y));
    origin_after("a wheel notch up", lv);
    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
}

static HWND list_view(DWORD style, int w, int h) { return CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, w, h, top, 0, GetModuleHandleW(0), 0); }

static void items(HWND lv, int from, int to, const WCHAR *format, int image) {
    for (int i = from; i < to; i++) {
        WCHAR text[64];
        wsprintfW(text, format, i);
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.mask = LVIF_TEXT | (image >= 0 ? LVIF_IMAGE : 0);
        item.iItem = i;
        item.iImage = image;
        item.pszText = text;
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&item);
    }
    spin(30);
}

static HIMAGELIST images(int size) {
    HIMAGELIST list = ImageList_Create(size, size, ILC_COLOR24, 1, 1);
    HDC screen = GetDC(0);
    HBITMAP bmp = CreateCompatibleBitmap(screen, size, size);
    ReleaseDC(0, screen);
    ImageList_Add(list, bmp, 0);
    DeleteObject(bmp);
    return list;
}

static void finish(HWND lv) {
    DestroyWindow(lv);
    spin(20);
}

static void image_lists(void) {
    static const int sizes[] = {0, 16, 32, 48};
    printf("large and small icons by their image list (LVSIL_NORMAL, LVSIL_SMALL), 12 items \"item N\" in a view 150 x 100:\n");
    for (int view = 0; view < 2; view++)
        for (int s = 0; s < 4; s++) {
            char what[96];
            HWND lv = list_view(view ? LVS_SMALLICON : LVS_ICON, 150, 100);
            HIMAGELIST list = sizes[s] ? images(sizes[s]) : 0;
            if (list)
                SendMessageW(lv, LVM_SETIMAGELIST, view ? LVSIL_SMALL : LVSIL_NORMAL, (LPARAM)list);
            sprintf(what, "%s, images %d", view ? "LVS_SMALLICON" : "LVS_ICON", sizes[s]);
            printf(" %s:\n", what);
            facts("empty", lv);
            items(lv, 0, 12, L"item %d", list ? 0 : -1);
            facts("12 items", lv);
            scrolls(lv);
            items(lv, 12, 30, L"item %d", list ? 0 : -1);
            facts("30 items", lv);
            scrolls(lv);
            finish(lv);
            if (list)
                ImageList_Destroy(list);
        }
    printf(" LVS_ICON with both lists (normal 32, small 16), then LVS_SMALLICON and LVS_LIST of it:\n");
    {
        HWND lv = list_view(LVS_ICON, 150, 100);
        HIMAGELIST normal = images(32), small = images(16);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)normal);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)small);
        items(lv, 0, 12, L"item %d", 0);
        facts("LVS_ICON", lv);
        SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_SMALLICON);
        spin(30);
        facts("LVS_SMALLICON", lv);
        scrolls(lv);
        SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_LIST);
        spin(30);
        facts("LVS_LIST", lv);
        finish(lv);
        ImageList_Destroy(normal);
        ImageList_Destroy(small);
    }
}

static void spacing(void) {
    static const int sizes[] = {0, 32};
    static const int asked[][2] = {{60, 40}, {100, 90}, {10, 10}, {1, 1}, {0, 0}, {-1, -1}, {200, 30}, {60, -1}, {-1, 60}};
    printf("LVM_SETICONSPACING, 12 items \"item N\" in a view 190 x 100:\n");
    for (int view = 0; view < 2; view++)
        for (int s = 0; s < 2; s++) {
            HWND lv = list_view(view ? LVS_SMALLICON : LVS_ICON, 190, 100);
            HIMAGELIST list = sizes[s] ? images(sizes[s]) : 0;
            if (list)
                SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)list);
            printf(" %s, normal images %d:\n", view ? "LVS_SMALLICON" : "LVS_ICON", sizes[s]);
            items(lv, 0, 12, L"item %d", list ? 0 : -1);
            facts("before", lv);
            for (int a = 0; a < 9; a++) {
                char what[64];
                DWORD was = (DWORD)SendMessageW(lv, LVM_SETICONSPACING, 0, MAKELPARAM(asked[a][0], asked[a][1]));
                spin(30);
                sprintf(what, "after %d x %d", asked[a][0], asked[a][1]);
                printf("  LVM_SETICONSPACING %d x %d answers %d x %d\n", asked[a][0], asked[a][1], (int)(short)LOWORD(was), (int)(short)HIWORD(was));
                facts(what, lv);
                if (a == 0)
                    scrolls(lv);
            }
            finish(lv);
            if (list)
                ImageList_Destroy(list);
        }
    printf(" the spacing set before the items (LVS_ICON | LVS_AUTOARRANGE, 190 x 50, 60 x 40, four items \"It N\"):\n");
    {
        HWND lv = list_view(LVS_ICON | LVS_AUTOARRANGE | LVS_SHOWSELALWAYS, 190, 50);
        DWORD was = (DWORD)SendMessageW(lv, LVM_SETICONSPACING, 0, MAKELPARAM(60, 40));
        printf("  LVM_SETICONSPACING 60 x 40 answers %d x %d\n", LOWORD(was), HIWORD(was));
        items(lv, 0, 4, L"It %d", -1);
        facts("four items", lv);
        scrolls(lv);
        finish(lv);
    }
}

static void wide_labels(void) {
    static const DWORD styles[] = {LVS_ICON, LVS_ICON | LVS_NOLABELWRAP, LVS_SMALLICON};
    static const char *const names[] = {"LVS_ICON", "LVS_ICON | LVS_NOLABELWRAP", "LVS_SMALLICON"};
    printf("labels wider than a cell, 150 x 100:\n");
    for (int k = 0; k < 3; k++) {
        HWND lv = list_view(styles[k], 150, 100);
        printf(" %s:\n", names[k]);
        items(lv, 0, 1, L"wide label number %d", -1);
        facts("1 item \"wide label number 0\"", lv);
        items(lv, 1, 3, L"wide label number %d", -1);
        facts("3 items", lv);
        scrolls(lv);
        items(lv, 3, 12, L"wide label number %d", -1);
        facts("12 items", lv);
        scrolls(lv);
        finish(lv);
        lv = list_view(styles[k], 150, 100);
        items(lv, 0, 1, L"averyveryverylongsinglewordlabel%d", -1);
        facts("1 item \"averyveryverylongsinglewordlabel0\"", lv);
        items(lv, 1, 12, L"i%d", -1);
        facts("and 11 \"iN\"", lv);
        scrolls(lv);
        finish(lv);
    }
}

static void align_left(void) {
    static const DWORD styles[] = {LVS_ICON | LVS_ALIGNLEFT, LVS_SMALLICON | LVS_ALIGNLEFT, LVS_ICON | LVS_ALIGNLEFT | LVS_AUTOARRANGE};
    static const char *const names[] = {"LVS_ICON | LVS_ALIGNLEFT", "LVS_SMALLICON | LVS_ALIGNLEFT", "LVS_ICON | LVS_ALIGNLEFT | LVS_AUTOARRANGE"};
    printf("LVS_ALIGNLEFT, 150 x 100, items \"item N\":\n");
    for (int k = 0; k < 3; k++) {
        HWND lv = list_view(styles[k], 150, 100);
        printf(" %s:\n", names[k]);
        for (int n = 1; n <= 8; n++) {
            char what[32];
            items(lv, n - 1, n, L"item %d", -1);
            sprintf(what, "%d items", n);
            facts(what, lv);
        }
        items(lv, 8, 30, L"item %d", -1);
        facts("30 items", lv);
        scrolls(lv);
        SendMessageW(lv, LVM_ENSUREVISIBLE, 29, FALSE);
        origin_after("LVM_ENSUREVISIBLE 29", lv);
        SendMessageW(lv, LVM_ENSUREVISIBLE, 13, FALSE);
        origin_after("LVM_ENSUREVISIBLE 13", lv);
        SendMessageW(lv, LVM_ENSUREVISIBLE, 0, FALSE);
        origin_after("LVM_ENSUREVISIBLE 0", lv);
        SendMessageW(lv, LVM_SCROLL, 40, 0);
        origin_after("LVM_SCROLL 40,0", lv);
        SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
        SetWindowPos(lv, 0, 0, 0, 150, 200, SWP_NOMOVE | SWP_NOZORDER);
        spin(30);
        facts("150 x 200", lv);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        spin(30);
        facts("after LVM_ARRANGE", lv);
        finish(lv);
    }
}

static void resizes(void) {
    static const DWORD styles[] = {LVS_ICON, LVS_ICON | LVS_AUTOARRANGE, LVS_SMALLICON, LVS_SMALLICON | LVS_AUTOARRANGE};
    static const char *const names[] = {"LVS_ICON", "LVS_ICON | LVS_AUTOARRANGE", "LVS_SMALLICON", "LVS_SMALLICON | LVS_AUTOARRANGE"};
    printf("a resize, 30 items \"item N\" in a view made 150 x 100:\n");
    for (int k = 0; k < 4; k++) {
        HWND lv = list_view(styles[k], 150, 100);
        printf(" %s:\n", names[k]);
        items(lv, 0, 30, L"item %d", -1);
        facts("150 x 100", lv);
        SetWindowPos(lv, 0, 0, 0, 300, 100, SWP_NOMOVE | SWP_NOZORDER);
        spin(30);
        facts("300 x 100", lv);
        items(lv, 30, 31, L"item %d", -1);
        facts("an item added", lv);
        SendMessageW(lv, LVM_DELETEITEM, 3, 0);
        spin(30);
        facts("item 3 deleted", lv);
        SetWindowPos(lv, 0, 0, 0, 100, 100, SWP_NOMOVE | SWP_NOZORDER);
        spin(30);
        facts("100 x 100", lv);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        spin(30);
        facts("after LVM_ARRANGE", lv);
        SetWindowPos(lv, 0, 0, 0, 300, 100, SWP_NOMOVE | SWP_NOZORDER);
        spin(30);
        SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_REPORT);
        spin(30);
        SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | (styles[k] & LVS_TYPEMASK));
        spin(30);
        facts("300 x 100, after report view and back", lv);
        finish(lv);
    }
}

static void columns(void) {
    printf("a list view's columns (LVS_LIST):\n");
    {
        HWND lv = list_view(LVS_LIST | LVS_SHOWSELALWAYS, 190, 50);
        items(lv, 0, 6, L"Item %d", -1);
        facts("190 x 50, six items \"Item N\"", lv);
        printf("  LVM_SETCOLUMNWIDTH 0, 70 answers %d\n", (int)SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 70));
        spin(30);
        facts("columns 70", lv);
        scrolls(lv);
        printf("  LVM_SETCOLUMNWIDTH 0, 20 answers %d\n", (int)SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 20));
        spin(30);
        facts("columns 20", lv);
        printf("  LVM_SETCOLUMNWIDTH 0, 300 answers %d\n", (int)SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 300));
        spin(30);
        facts("columns 300", lv);
        items(lv, 6, 7, L"a seventh item rather long %d", -1);
        facts("columns 300 and a seventh item", lv);
        printf("  LVM_SETCOLUMNWIDTH 0, LVSCW_AUTOSIZE answers %d\n", (int)SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, LVSCW_AUTOSIZE));
        spin(30);
        facts("columns LVSCW_AUTOSIZE", lv);
        printf("  LVM_SETCOLUMNWIDTH 0, 0 answers %d\n", (int)SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 0));
        spin(30);
        facts("columns 0", lv);
        printf("  LVM_SETCOLUMNWIDTH 1, 50 answers %d\n", (int)SendMessageW(lv, LVM_SETCOLUMNWIDTH, 1, 50));
        spin(30);
        facts("column 1 set to 50", lv);
        finish(lv);
    }
    {
        HWND lv = list_view(LVS_LIST, 190, 50);
        printf("  LVM_SETCOLUMNWIDTH 0, 70 before the items answers %d\n", (int)SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 70));
        items(lv, 0, 6, L"Item %d", -1);
        facts("columns 70 set first", lv);
        finish(lv);
    }
    {
        HWND lv = list_view(LVS_LIST | LVS_NOSCROLL, 150, 100);
        items(lv, 0, 30, L"item %d", -1);
        facts("LVS_LIST | LVS_NOSCROLL 150 x 100, 30 items", lv);
        printf("  LVM_SETCOLUMNWIDTH 0, 40 answers %d\n", (int)SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 40));
        spin(30);
        facts("LVS_NOSCROLL, columns 40", lv);
        finish(lv);
    }
    {
        HWND lv = list_view(LVS_SMALLICON, 190, 50);
        items(lv, 0, 6, L"Item %d", -1);
        printf("  LVS_SMALLICON: LVM_SETCOLUMNWIDTH 0, 70 answers %d\n", (int)SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 70));
        spin(30);
        facts("LVS_SMALLICON after it", lv);
        finish(lv);
    }
}

/* The view is not kept inside its items: the program's own SetScrollInfo,
 * then the list's codes. */
static void own_scroll(void) {
    printf("the program's own SetScrollInfo, 30 items \"item N\" in LVS_ICON 150 x 100:\n");
    HWND lv = list_view(LVS_ICON, 150, 100);
    items(lv, 0, 30, L"item %d", -1);
    static const int positions[] = {50, 400, 0};
    for (int p = 0; p < 3; p++) {
        SCROLLINFO si;
        char what[64];
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_POS;
        si.nPos = positions[p];
        SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
        SetScrollInfo(lv, SB_VERT, &si, TRUE);
        sprintf(what, "SetScrollInfo(SB_VERT, pos %d)", positions[p]);
        origin_after(what, lv);
        SendMessageW(lv, WM_VSCROLL, MAKEWPARAM(SB_THUMBTRACK, 10), 0);
        origin_after("then SB_THUMBTRACK", lv);
        SendMessageW(lv, WM_VSCROLL, SB_LINEUP, 0);
        origin_after("then SB_LINEUP", lv);
        SendMessageW(lv, WM_VSCROLL, SB_LINEUP, 0);
        origin_after("SB_LINEUP again", lv);
        SendMessageW(lv, WM_VSCROLL, SB_PAGEUP, 0);
        origin_after("then SB_PAGEUP", lv);
        SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
        origin_after("then SB_LINEDOWN", lv);
        SendMessageW(lv, LVM_ENSUREVISIBLE, 0, FALSE);
        origin_after("then LVM_ENSUREVISIBLE 0", lv);
        SendMessageW(lv, LVM_SCROLL, 0, -500);
        origin_after("then LVM_SCROLL 0,-500", lv);
        SendMessageW(lv, LVM_SCROLL, 0, 5000);
        origin_after("then LVM_SCROLL 0,5000", lv);
    }
    finish(lv);
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(240000);
    printf("(stopped by the watchdog after 240 s)\n");
    ExitProcess(3);
}

int main(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = inst;
    wc.lpszClassName = L"LvIconPlain";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    printf("pointer size %d, SM_CXICON %d, SM_CXSMICON %d, SM_CXICONSPACING %d, SM_CYICONSPACING %d, SM_CXVSCROLL %d\n", (int)sizeof(void *), GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CXICONSPACING),
           GetSystemMetrics(SM_CYICONSPACING), GetSystemMetrics(SM_CXVSCROLL));
    top = CreateWindowExW(0, L"LvIconPlain", L"the window", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 500, 350, 0, 0, inst, 0);
    SetForegroundWindow(top);
    spin(200);
    image_lists();
    spacing();
    wide_labels();
    align_left();
    resizes();
    columns();
    own_scroll();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
