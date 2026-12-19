/* Small icons in comctl32 version 6 (#1066): where an item's parts are.
 * A small-icon list view (LVS_SMALLICON | LVS_AUTOARRANGE, a 3D border)
 * with no image list and with images of 16 and 32, in the system font and
 * Segoe UI 9, with and without the Explorer theme: LVM_GETITEMSPACING,
 * each item's LVM_GETITEMPOSITION and its LVIR_BOUNDS, LVIR_ICON,
 * LVIR_LABEL and LVIR_SELECTBOUNDS rectangles, LVM_GETVIEWRECT; what
 * LVM_HITTEST finds at points across the first two rows; a list too low
 * for its items (the vertical bar, SB_LINEDOWN); list and report views
 * with images of 16 for comparison; no LVS_AUTOARRANGE. Round 2: the
 * rows' pitch and the bounds' height in fonts of several heights with
 * images of 0 to 48.
 *
 *   cl /nologo /W3 lv1066.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *   cl /nologo /W3 /DLV_V6 /Felv1066v6.exe lv1066.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *
 * Without LV_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <stdio.h>
#include <string.h>

#ifdef LV_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top;
static HFONT segoe;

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

static HIMAGELIST images(int size) {
    HIMAGELIST list = ImageList_Create(size, size, ILC_COLOR32, 3, 1);
    HDC screen = GetDC(0);
    for (int i = 0; i < 3; i++) {
        HBITMAP bmp = CreateCompatibleBitmap(screen, size, size);
        ImageList_Add(list, bmp, 0);
        DeleteObject(bmp);
    }
    ReleaseDC(0, screen);
    return list;
}

static const WCHAR *const names[] = {L"One", L"Two", L"Three", L"Four", L"Five", L"Six", L"Seven", L"Eight", L"Nine", L"Ten"};

static HWND make(DWORD style, int w, int h, int font, int explorer, int count, HIMAGELIST list) {
    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_SHAREIMAGELISTS | style, 10, 10, w, h, top, 0, GetModuleHandleW(0), 0);
    if (explorer)
        SetWindowTheme(lv, L"Explorer", 0);
    if (font)
        SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
    if (list) {
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)list);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)list);
    }
    if ((style & LVS_TYPEMASK) == LVS_REPORT) {
        LVCOLUMNW c;
        memset(&c, 0, sizeof c);
        c.mask = LVCF_WIDTH | LVCF_TEXT;
        c.cx = 100;
        c.pszText = L"Name";
        SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
    }
    for (int i = 0; i < count; i++) {
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT | LVIF_IMAGE;
        it.iItem = i;
        it.iImage = i % 3;
        it.pszText = (WCHAR *)names[i];
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
    }
    spin(50);
    return lv;
}

static void rect_of(HWND lv, int i, int code, RECT *r) {
    memset(r, 0, sizeof *r);
    r->left = code;
    SendMessageW(lv, LVM_GETITEMRECT, i, (LPARAM)r);
}

static void layout(const char *what, HWND lv, int items) {
    RECT cr, view;
    GetClientRect(lv, &cr);
    SendMessageW(lv, LVM_GETVIEWRECT, 0, (LPARAM)&view);
    DWORD spacing = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, TRUE, 0);
    printf("%s: client %ld x %ld small spacing %u x %u view %ld %ld %ld %ld\n", what, cr.right, cr.bottom, LOWORD(spacing), HIWORD(spacing), view.left, view.top, view.right, view.bottom);
    for (int i = 0; i < items; i++) {
        POINT p = {-7777, -7777};
        SendMessageW(lv, LVM_GETITEMPOSITION, i, (LPARAM)&p);
        RECT b, ic, la, sb;
        rect_of(lv, i, LVIR_BOUNDS, &b);
        rect_of(lv, i, LVIR_ICON, &ic);
        rect_of(lv, i, LVIR_LABEL, &la);
        rect_of(lv, i, LVIR_SELECTBOUNDS, &sb);
        printf("  item %d at %ld,%ld: bounds %ld %ld %ld %ld icon %ld %ld %ld %ld label %ld %ld %ld %ld select %ld %ld %ld %ld\n", i, p.x, p.y, b.left, b.top, b.right, b.bottom, ic.left, ic.top, ic.right, ic.bottom, la.left, la.top, la.right, la.bottom, sb.left, sb.top, sb.right, sb.bottom);
    }
}

/* LVM_HITTEST down column x from y0 to y1: "y:item/flags" where it changes. */
static void hits(HWND lv, int x, int y0, int y1) {
    printf("  hits at x %d:", x);
    int last_item = -2;
    UINT last_flags = 0xFFFFFFFF;
    for (int y = y0; y <= y1; y++) {
        LVHITTESTINFO h;
        memset(&h, 0, sizeof h);
        h.pt.x = x;
        h.pt.y = y;
        int item = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
        if (item != last_item || h.flags != last_flags)
            printf(" %d:%d/%x", y, item, h.flags);
        last_item = item;
        last_flags = h.flags;
    }
    printf("\n");
}

static void hits_across(HWND lv, int y, int x0, int x1) {
    printf("  hits at y %d:", y);
    int last_item = -2;
    UINT last_flags = 0xFFFFFFFF;
    for (int x = x0; x <= x1; x++) {
        LVHITTESTINFO h;
        memset(&h, 0, sizeof h);
        h.pt.x = x;
        h.pt.y = y;
        int item = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
        if (item != last_item || h.flags != last_flags)
            printf(" %d:%d/%x", x, item, h.flags);
        last_item = item;
        last_flags = h.flags;
    }
    printf("\n");
}

static void bars(const char *what, HWND lv) {
    SCROLLINFO si = {sizeof si, SIF_ALL};
    GetScrollInfo(lv, SB_VERT, &si);
    POINT o = {0, 0};
    SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&o);
    RECT cr;
    GetClientRect(lv, &cr);
    printf("  %s: style %08lx client %ld x %ld SB_VERT %d..%d page %u pos %d origin %ld,%ld\n", what, (DWORD)GetWindowLongW(lv, GWL_STYLE), cr.right, cr.bottom, si.nMin, si.nMax, si.nPage, si.nPos, o.x, o.y);
}

/* Round 2: the rows' pitch and the bounds' height by the font's height
 * and the images' size: one line a case, "C" LVM_GETITEMSPACING's
 * height, "bounds" item 0's LVIR_BOUNDS top and bottom, "rows" the four
 * items' y. */
static void round2(void) {
    static const struct {
        const WCHAR *face;
        int height;
    } fonts[] = {{0, 0}, {L"Segoe UI", -12}, {L"Arial", -9}, {L"Arial", -13}, {L"Arial", -16}, {L"Arial", -20}, {L"Tahoma", -11}, {L"Segoe UI", -24}};
    static const int sizes[] = {0, 8, 12, 16, 18, 20, 24, 32, 48};
    printf("1066 round 2\n");
    for (int f = 0; f < (int)(sizeof fonts / sizeof fonts[0]); f++) {
        HFONT font = fonts[f].face ? CreateFontW(fonts[f].height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, fonts[f].face) : 0;
        for (int e = 0; e < 2; e++)
            for (int s = 0; s < (int)(sizeof sizes / sizeof sizes[0]); s++) {
                HIMAGELIST list = sizes[s] ? images(sizes[s]) : 0;
                HWND lv = make(LVS_SMALLICON | LVS_AUTOARRANGE, 300, 200, 0, e, 4, list);
                if (font)
                    SendMessageW(lv, WM_SETFONT, (WPARAM)font, TRUE);
                spin(20);
                HDC dc = GetDC(lv);
                HFONT used = (HFONT)SendMessageW(lv, WM_GETFONT, 0, 0);
                HGDIOBJ old = SelectObject(dc, used ? used : GetStockObject(SYSTEM_FONT));
                TEXTMETRICW tm;
                GetTextMetricsW(dc, &tm);
                SelectObject(dc, old);
                ReleaseDC(lv, dc);
                DWORD spacing = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, TRUE, 0);
                RECT b;
                rect_of(lv, 0, LVIR_BOUNDS, &b);
                printf("  %ls %d%s, images %d: tmHeight %ld, C %u, bounds %ld..%ld, rows", fonts[f].face ? fonts[f].face : L"default", fonts[f].height, e ? ", Explorer" : "", sizes[s], tm.tmHeight, HIWORD(spacing), b.top, b.bottom);
                for (int i = 0; i < 4; i++) {
                    POINT p = {-7777, -7777};
                    SendMessageW(lv, LVM_GETITEMPOSITION, i, (LPARAM)&p);
                    printf(" %ld", p.y);
                }
                printf("\n");
                DestroyWindow(lv);
                if (list)
                    ImageList_Destroy(list);
            }
        if (font)
            DeleteObject(font);
    }
}

int main(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = inst;
    wc.lpszClassName = L"Lv1066Plain";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES};
    InitCommonControlsEx(&icc);
#ifdef LV_V6
    printf("lv1066: comctl32 version 6\n");
#else
    printf("lv1066: comctl32 version 5\n");
#endif
    top = CreateWindowExW(0, L"Lv1066Plain", L"the window", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 50, 50, 700, 500, 0, 0, inst, 0);
    segoe = CreateFontW(-12, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Segoe UI");
    HIMAGELIST lists[3] = {0, images(16), images(32)};
    static const int sizes[3] = {0, 16, 32};
    spin(100);

    for (int f = 0; f < 2; f++)
        for (int e = 0; e < 2; e++)
            for (int s = 0; s < 3; s++) {
                char what[128];
                sprintf(what, "1066 %s%s, images %d, 300 x 120, 4 items", f ? "Segoe UI 9" : "system font", e ? ", Explorer" : "", sizes[s]);
                HWND lv = make(LVS_SMALLICON | LVS_AUTOARRANGE, 300, 120, f, e, 4, lists[s]);
                layout(what, lv, 4);
                if (s == 1 && f == 1) {
                    hits(lv, 1, 0, 45);
                    hits(lv, 8, 0, 45);
                    hits(lv, 17, 0, 45);
                    hits(lv, 25, 0, 45);
                    hits(lv, 44, 0, 45);
                    hits_across(lv, 1, 0, 120);
                    hits_across(lv, 10, 0, 120);
                    hits_across(lv, 20, 0, 120);
                }
                DestroyWindow(lv);
            }

    /* Too low for its items: one to a row, the vertical bar, a line down. */
    for (int e = 0; e < 2; e++) {
        char what[128];
        sprintf(what, "1066 Segoe UI 9%s, images 16, 130 x 70, 8 items", e ? ", Explorer" : "");
        HWND lv = make(LVS_SMALLICON | LVS_AUTOARRANGE, 130, 70, 1, e, 8, lists[1]);
        layout(what, lv, 8);
        bars("as made", lv);
        SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
        spin(20);
        bars("after SB_LINEDOWN", lv);
        SendMessageW(lv, LVM_SCROLL, 0, 30);
        spin(20);
        bars("after LVM_SCROLL 0,30", lv);
        SendMessageW(lv, LVM_ENSUREVISIBLE, 7, FALSE);
        spin(20);
        bars("after LVM_ENSUREVISIBLE 7", lv);
        DestroyWindow(lv);
    }

    /* No LVS_AUTOARRANGE; LVM_SETITEMPOSITION and LVM_ARRANGE. */
    {
        HWND lv = make(LVS_SMALLICON, 300, 120, 1, 0, 6, lists[1]);
        layout("1066 no LVS_AUTOARRANGE, Segoe UI 9, images 16, 300 x 120, 6 items", lv, 6);
        SendMessageW(lv, LVM_SETITEMPOSITION, 1, MAKELPARAM(40, 50));
        layout("1066 then item 1 put at 40,50", lv, 2);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        layout("1066 then LVM_ARRANGE", lv, 6);
        DestroyWindow(lv);
    }

    /* The list and report views, for comparison. */
    for (int e = 0; e < 2; e++) {
        char what[128];
        sprintf(what, "1066 LVS_LIST, Segoe UI 9%s, images 16, 300 x 120, 4 items", e ? ", Explorer" : "");
        HWND lv = make(LVS_LIST, 300, 120, 1, e, 4, lists[1]);
        layout(what, lv, 4);
        DestroyWindow(lv);
        sprintf(what, "1066 LVS_REPORT, Segoe UI 9%s, images 16, 300 x 120, 4 items", e ? ", Explorer" : "");
        lv = make(LVS_REPORT, 300, 120, 1, e, 4, lists[1]);
        layout(what, lv, 4);
        DestroyWindow(lv);
    }
    round2();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
