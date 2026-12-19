/* NM_CUSTOMDRAW that #1013 and #1020 left open.
 *
 * #1013 ("tip"): a tooltip's NM_CUSTOMDRAW (NMTTCUSTOMDRAW) to its tool's
 * window for a tracking tip and a plain one shown by the pointer, with
 * the window's answers CDRF_DODEFAULT, CDRF_NOTIFYPOSTPAINT,
 * CDRF_NOTIFYITEMDRAW, CDRF_NEWFONT (with and without a font and text
 * colour put in the DC), CDRF_SKIPDEFAULT, answered at measuring
 * (DT_CALCRECT) or drawing or both: each notification (stage, rc, hdc,
 * item, state, lParam, uDrawFlags, what the DC holds), the tip's size and
 * the colours left in it.
 *
 * #1020 ("tree"): what TVM_SETITEM makes a tree view invalidate
 * (GetUpdateRgn's rectangles right after it) for text, state, image,
 * lParam and children changes of a shown, a child and a hidden item, the
 * NM_CUSTOMDRAW sent during TVM_SETITEM (version 6 measures the label
 * with one) and during the paint that follows, for several answers, and
 * the label's rectangle afterwards (TVM_GETITEMRECT) when the parent
 * puts a font in the measuring DC.
 *
 *   cl /nologo /W3 draw1013.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DDRAW_V6 /Fedraw1013v6.exe draw1013.c user32.lib gdi32.lib comctl32.lib
 *
 * Without DRAW_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

#ifdef DRAW_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HINSTANCE inst;
static HWND top, child, tip, tree;
static HFONT big;
static int logging;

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

static const char *who(HWND w) {
    return w == top ? "the parent" : w == child ? "the child" : w == tip && tip ? "the tooltip" : w == tree && tree ? "the tree" : w ? "another" : "0";
}

static const char *stage_name(DWORD s) {
    switch (s) {
    case CDDS_PREPAINT: return "PREPAINT";
    case CDDS_POSTPAINT: return "POSTPAINT";
    case CDDS_PREERASE: return "PREERASE";
    case CDDS_POSTERASE: return "POSTERASE";
    case CDDS_ITEMPREPAINT: return "ITEMPREPAINT";
    case CDDS_ITEMPOSTPAINT: return "ITEMPOSTPAINT";
    case CDDS_ITEMPREERASE: return "ITEMPREERASE";
    case CDDS_ITEMPOSTERASE: return "ITEMPOSTERASE";
    case CDDS_ITEMPREPAINT | CDDS_SUBITEM: return "SUBITEMPREPAINT";
    }
    return "?";
}

/* What a DC holds: its font's face and height, text colour, background
 * colour and mode. */
static void dc_says(HDC dc) {
    LOGFONTW lf = {0};
    HGDIOBJ f;
    if (!dc) {
        printf(" (no DC)");
        return;
    }
    f = GetCurrentObject(dc, OBJ_FONT);
    GetObjectW(f, sizeof lf, &lf);
    printf(" dc font %ls %ld%s text %#lx back %#lx mode %d", lf.lfFaceName, lf.lfHeight, f == GetStockObject(SYSTEM_FONT) ? " (SYSTEM_FONT)" : "", GetTextColor(dc), GetBkColor(dc), GetBkMode(dc));
}

/* ---- #1013: the tooltip ---- */

static DWORD tip_measure_answer, tip_draw_answer;
static int tip_put_font, tip_put_colour;

static LRESULT tip_notify(HWND self, NMHDR *h) {
    NMTTCUSTOMDRAW *cd = (NMTTCUSTOMDRAW *)h;
    DWORD stage;
    int measuring;
    LRESULT answer = 0;
    if (!logging)
        return 0;
    if (h->code != NM_CUSTOMDRAW) {
        if (h->code != TTN_GETDISPINFOW && h->code != TTN_GETDISPINFOA)
            printf("      %s: WM_NOTIFY %d from %s\n", who(self), (int)h->code, who(h->hwndFrom));
        return 0;
    }
    stage = cd->nmcd.dwDrawStage;
    measuring = (cd->uDrawFlags & DT_CALCRECT) != 0;
    if (stage == CDDS_PREPAINT || stage == CDDS_ITEMPREPAINT) {
        answer = measuring ? tip_measure_answer : tip_draw_answer;
        /* (0x80000000: put them without CDRF_NEWFONT.) */
        if ((answer & (CDRF_NEWFONT | 0x80000000u)) && cd->nmcd.hdc) {
            if (tip_put_font)
                SelectObject(cd->nmcd.hdc, big);
            if (tip_put_colour)
                SetTextColor(cd->nmcd.hdc, RGB(255, 0, 0));
        }
        answer &= ~(LRESULT)0x80000000u;
    }
    printf("      %s: NM_CUSTOMDRAW from %s id %s %s rc %ld %ld %ld %ld hdc %s item %Iu state %#x lParam %Id uDrawFlags %#x", who(self), who(h->hwndFrom), (HWND)h->idFrom == child ? "the child" : (HWND)h->idFrom == top ? "the parent" : h->idFrom == 1 ? "1" : "other", stage_name(stage), cd->nmcd.rc.left, cd->nmcd.rc.top, cd->nmcd.rc.right, cd->nmcd.rc.bottom,
           cd->nmcd.hdc ? "set" : "0", (size_t)cd->nmcd.dwItemSpec, (unsigned)cd->nmcd.uItemState, (INT_PTR)cd->nmcd.lItemlParam, cd->uDrawFlags);
    dc_says(cd->nmcd.hdc);
    printf(" -> %#lx\n", (unsigned long)answer);
    return answer;
}

/* The tip's window and client sizes and the colours in its client area:
 * how many pixels of the background, of red, and of anything else. */
static void tip_result(void) {
    RECT wr, cr;
    HDC dc;
    int x, y, back = 0, red = 0, other = 0;
    COLORREF bk = GetSysColor(COLOR_INFOBK);
    GetWindowRect(tip, &wr);
    GetClientRect(tip, &cr);
    dc = GetDC(tip);
    for (y = 0; y < cr.bottom; y++)
        for (x = 0; x < cr.right; x++) {
            COLORREF c = GetPixel(dc, x, y);
            if (c == bk)
                back++;
            else if (c == RGB(255, 0, 0))
                red++;
            else
                other++;
        }
    ReleaseDC(tip, dc);
    printf("      %s, window %ld x %ld, client %ld x %ld; pixels: %d background, %d red, %d other\n", IsWindowVisible(tip) ? "shown" : "hidden", wr.right - wr.left, wr.bottom - wr.top, cr.right, cr.bottom, back, red, other);
}

static void tip_case(const char *what, DWORD style, int tracking, int to_child, DWORD measure, DWORD draw, int font, int colour, int max_width, const WCHAR *text) {
    TTTOOLINFOW ti = {TTTOOLINFOW_V1_SIZE};
    tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, L"", WS_POPUP | TTS_ALWAYSTIP | style, 0, 0, 0, 0, top, 0, inst, 0);
    tip_measure_answer = measure;
    tip_draw_answer = draw;
    tip_put_font = font;
    tip_put_colour = colour;
    if (tracking) {
        ti.uFlags = TTF_TRACK | TTF_ABSOLUTE;
        ti.hwnd = to_child ? child : top;
        ti.uId = 1;
    } else {
        ti.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
        ti.hwnd = to_child ? child : top;
        ti.uId = (UINT_PTR)child;
    }
    ti.lpszText = (WCHAR *)text;
    SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    if (max_width)
        SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, max_width);
    SendMessageW(tip, TTM_SETDELAYTIME, TTDT_INITIAL, 50);
    SendMessageW(tip, TTM_SETDELAYTIME, TTDT_AUTOPOP, 30000);
    printf("    %s:\n", what);
    if (tracking) {
        SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(300, 250));
        logging = 1;
        printf("     shown:\n");
        SendMessageW(tip, TTM_TRACKACTIVATE, TRUE, (LPARAM)&ti);
        UpdateWindow(tip);
        spin(80);
        tip_result();
        printf("     repainted:\n");
        InvalidateRect(tip, 0, TRUE);
        UpdateWindow(tip);
        printf("     moved (TTM_TRACKPOSITION 320,260):\n");
        SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(320, 260));
        UpdateWindow(tip);
        spin(80);
        printf("     hidden:\n");
        SendMessageW(tip, TTM_TRACKACTIVATE, FALSE, (LPARAM)&ti);
        spin(50);
        logging = 0;
    } else {
        SetCursorPos(5, 5);
        spin(150);
        logging = 1;
        printf("     the pointer on the child:\n");
        SetCursorPos(300, 250);
        spin(30);
        SetCursorPos(300, 251);
        spin(30);
        SetCursorPos(300, 250);
        spin(500);
        tip_result();
        printf("     TTM_POP:\n");
        SendMessageW(tip, TTM_POP, 0, 0);
        spin(50);
        logging = 0;
        SetCursorPos(5, 5);
        spin(100);
    }
    DestroyWindow(tip);
    tip = 0;
}

static void tips(void) {
    const WCHAR *t = L"A tip";
    const WCHAR *long_t = L"A longer tip that breaks into lines";
    printf("tip (#1013): tracked at 300,250; the child is at 150,150..450,350 on the screen\n");
    tip_case("tracking, to the parent, answered 0", 0, 1, 0, 0, 0, 0, 0, 0, t);
    tip_case("tracking, TTS_NOPREFIX, answered 0", TTS_NOPREFIX, 1, 0, 0, 0, 0, 0, 0, t);
    tip_case("tracking, to the child, answered 0", 0, 1, 1, 0, 0, 0, 0, 0, t);
    tip_case("tracking, CDRF_NOTIFYPOSTPAINT", 0, 1, 0, CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT, 0, 0, 0, t);
    tip_case("tracking, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT", 0, 1, 0, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, 0, 0, 0, t);
    tip_case("tracking, CDRF_NEWFONT, nothing put in the DC", 0, 1, 0, CDRF_NEWFONT, CDRF_NEWFONT, 0, 0, 0, t);
    tip_case("tracking, CDRF_NEWFONT, a 30-pixel Arial and red put in the DC at both", 0, 1, 0, CDRF_NEWFONT, CDRF_NEWFONT, 1, 1, 0, t);
    tip_case("tracking, CDRF_NEWFONT, the font put at measuring only", 0, 1, 0, CDRF_NEWFONT, 0, 1, 0, 0, t);
    tip_case("tracking, CDRF_NEWFONT, the font and red put at drawing only", 0, 1, 0, 0, CDRF_NEWFONT, 1, 1, 0, t);
    tip_case("tracking, red put in the DC without CDRF_NEWFONT", 0, 1, 0, CDRF_NOTIFYPOSTPAINT | 0x80000000u, CDRF_NOTIFYPOSTPAINT | 0x80000000u, 0, 1, 0, t);
    tip_case("tracking, CDRF_SKIPDEFAULT at both", 0, 1, 0, CDRF_SKIPDEFAULT, CDRF_SKIPDEFAULT, 0, 0, 0, t);
    tip_case("tracking, CDRF_SKIPDEFAULT at measuring only", 0, 1, 0, CDRF_SKIPDEFAULT, 0, 0, 0, 0, t);
    tip_case("tracking, CDRF_SKIPDEFAULT at drawing only", 0, 1, 0, 0, CDRF_SKIPDEFAULT, 0, 0, 0, t);
    tip_case("tracking, CDRF_SKIPDEFAULT | CDRF_NOTIFYPOSTPAINT at drawing", 0, 1, 0, 0, CDRF_SKIPDEFAULT | CDRF_NOTIFYPOSTPAINT, 0, 0, 0, t);
    tip_case("tracking, TTM_SETMAXTIPWIDTH 60, answered 0", 0, 1, 0, 0, 0, 0, 0, 60, long_t);
    tip_case("tracking, balloon, answered CDRF_NOTIFYPOSTPAINT", TTS_BALLOON, 1, 0, CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT, 0, 0, 0, t);
    tip_case("the pointer, to the parent, answered 0", 0, 0, 0, 0, 0, 0, 0, 0, t);
    tip_case("the pointer, to the parent, CDRF_NOTIFYPOSTPAINT", 0, 0, 0, CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT, 0, 0, 0, t);
    tip_case("the pointer, to the child, answered 0", 0, 0, 1, 0, 0, 0, 0, 0, t);
}

/* ---- #1020: the tree view ---- */

static HTREEITEM items[8];
static int item_count;
static DWORD tree_prepaint, tree_item;
static int tree_font;

static int item_number(DWORD_PTR spec) {
    int i;
    for (i = 0; i < item_count; i++)
        if ((DWORD_PTR)items[i] == spec)
            return i;
    return -1;
}

static LRESULT tree_notify(NMHDR *h) {
    NMTVCUSTOMDRAW *cd = (NMTVCUSTOMDRAW *)h;
    DWORD stage = cd->nmcd.dwDrawStage;
    LRESULT answer = CDRF_DODEFAULT;
    if (h->code != NM_CUSTOMDRAW || h->hwndFrom != tree || !logging)
        return 0;
    if (stage == CDDS_PREPAINT)
        answer = tree_prepaint;
    else if (stage == CDDS_ITEMPREPAINT) {
        answer = tree_item;
        if ((answer & CDRF_NEWFONT) && tree_font && cd->nmcd.hdc)
            SelectObject(cd->nmcd.hdc, big);
    }
    printf("      NM_CUSTOMDRAW %s rc %ld %ld %ld %ld item %d state %#x lParam %ld text %#lx back %#lx level %d hdc %s", stage_name(stage), cd->nmcd.rc.left, cd->nmcd.rc.top, cd->nmcd.rc.right, cd->nmcd.rc.bottom, item_number(cd->nmcd.dwItemSpec), cd->nmcd.uItemState, (long)cd->nmcd.lItemlParam,
           cd->clrText, cd->clrTextBk, stage & CDDS_ITEM ? cd->iLevel : 0, cd->nmcd.hdc ? "set" : "0");
    if (stage == CDDS_PREPAINT || stage == CDDS_ITEMPREPAINT)
        dc_says(cd->nmcd.hdc);
    printf(" -> %#lx\n", (unsigned long)answer);
    return answer;
}

static HTREEITEM add(HTREEITEM parent, const WCHAR *text) {
    TVINSERTSTRUCTW is = {0};
    is.hParent = parent;
    is.hInsertAfter = TVI_LAST;
    is.item.mask = TVIF_TEXT | TVIF_PARAM;
    is.item.pszText = (WCHAR *)text;
    is.item.lParam = 100 + item_count;
    items[item_count] = (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&is);
    return items[item_count++];
}

static void update_region(void) {
    HRGN rgn = CreateRectRgn(0, 0, 0, 0);
    int kind = GetUpdateRgn(tree, rgn, FALSE);
    printf("      invalid:");
    if (kind == NULLREGION)
        printf(" nothing");
    else {
        DWORD size = GetRegionData(rgn, 0, 0);
        RGNDATA *data = (RGNDATA *)malloc(size);
        DWORD i;
        GetRegionData(rgn, size, data);
        for (i = 0; i < data->rdh.nCount; i++) {
            RECT *r = (RECT *)data->Buffer + i;
            printf(" %ld,%ld..%ld,%ld", r->left, r->top, r->right, r->bottom);
        }
        free(data);
    }
    printf("\n");
    DeleteObject(rgn);
}

static void labels(void) {
    int i;
    printf("      labels:");
    for (i = 0; i < item_count; i++) {
        RECT r;
        *(HTREEITEM *)&r = items[i];
        if (SendMessageW(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r))
            printf(" %d %ld,%ld..%ld,%ld", i, r.left, r.top, r.right, r.bottom);
        else
            printf(" %d hidden", i);
    }
    printf("\n");
}

/* A tree: Item (Hidden under it, collapsed), Second (Child under it,
 * expanded), Third: rows Item, Second, Child, Third (the last below the
 * window's 60). */
static void new_tree(DWORD style) {
    item_count = 0;
    tree = CreateWindowExW(0, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, 150, 60, top, (HMENU)7, inst, 0);
    {
        HTREEITEM a = add(TVI_ROOT, L"Item");
        HTREEITEM b;
        add(a, L"Hidden");
        b = add(TVI_ROOT, L"Second");
        add(b, L"Child");
        add(TVI_ROOT, L"Third");
        SendMessageW(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)b);
    }
    UpdateWindow(tree);
}

/* A TVM_SETITEMW of item `n`: `mask` with the text, state or other field
 * given; what it invalidates and notifies, then the paint. */
static void set_item(const char *what, int n, UINT mask, const WCHAR *text, UINT state, UINT state_mask, int image, LPARAM lp, int children) {
    TVITEMW it = {0};
    LRESULT r;
    it.mask = mask;
    it.hItem = items[n];
    it.pszText = (WCHAR *)text;
    it.state = state;
    it.stateMask = state_mask;
    it.iImage = image;
    it.iSelectedImage = image;
    it.lParam = lp;
    it.cChildren = children;
    printf("     %s:\n", what);
    UpdateWindow(tree);
    logging = 1;
    r = SendMessageW(tree, TVM_SETITEMW, 0, (LPARAM)&it);
    printf("      TVM_SETITEMW -> %Id\n", r);
    update_region();
    printf("      the paint:\n");
    UpdateWindow(tree);
    logging = 0;
    labels();
}

static void tree_case(const char *what, DWORD style, DWORD prepaint, DWORD item, int font, int focus_select) {
    printf("    %s:\n", what);
    tree_prepaint = prepaint;
    tree_item = item;
    tree_font = font;
    new_tree(style);
    if (focus_select) {
        SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)items[2]);
        SetFocus(tree);
        UpdateWindow(tree);
    }
    labels();
    set_item("the second item's text, longer", 2, TVIF_TEXT, L"Second, longer", 0, 0, 0, 0, 0);
    set_item("the second item's text, the same", 2, TVIF_TEXT, L"Second, longer", 0, 0, 0, 0, 0);
    set_item("the second item's text, shorter", 2, TVIF_TEXT, L"Two", 0, 0, 0, 0, 0);
    set_item("the first item's text", 0, TVIF_TEXT, L"First", 0, 0, 0, 0, 0);
    set_item("the child's text (level 1)", 3, TVIF_TEXT, L"Child!", 0, 0, 0, 0, 0);
    set_item("the hidden item's text", 1, TVIF_TEXT, L"Hidden!", 0, 0, 0, 0, 0);
    set_item("the item below the window's text", 4, TVIF_TEXT, L"Third!", 0, 0, 0, 0, 0);
    set_item("the second item TVIS_BOLD", 2, TVIF_STATE, 0, TVIS_BOLD, TVIS_BOLD, 0, 0, 0);
    set_item("the second item TVIS_BOLD again", 2, TVIF_STATE, 0, TVIS_BOLD, TVIS_BOLD, 0, 0, 0);
    set_item("the second item TVIS_CUT", 2, TVIF_STATE, 0, TVIS_CUT, TVIS_CUT, 0, 0, 0);
    set_item("the second item's image", 2, TVIF_IMAGE | TVIF_SELECTEDIMAGE, 0, 0, 0, 3, 0, 0);
    set_item("the second item's lParam", 2, TVIF_PARAM, 0, 0, 0, 0, 555, 0);
    set_item("the third item's cChildren 1", 4, TVIF_CHILDREN, 0, 0, 0, 0, 0, 1);
    set_item("the second item's text and state", 2, TVIF_TEXT | TVIF_STATE, L"Both", 0, TVIS_BOLD, 0, 0, 0);
    set_item("the second item's text by callback", 2, TVIF_TEXT, LPSTR_TEXTCALLBACKW, 0, 0, 0, 0, 0);
    SetFocus(top);
    DestroyWindow(tree);
    tree = 0;
}

static void trees(void) {
    DWORD style = TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT;
    printf("tree (#1020): 150 x 60 at 10,10; items 0 Item, 1 Hidden (under 0, collapsed), 2 Second, 3 Child (under 2), 4 Third\n");
    tree_case("answered 0", style, 0, 0, 0, 0);
    tree_case("CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, items CDRF_NOTIFYPOSTPAINT", style, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT, 0, 0);
    tree_case("CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, items 0", style, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, 0, 0, 0);
    tree_case("CDRF_NOTIFYITEMDRAW, items CDRF_NEWFONT with a 30-pixel Arial", style, CDRF_NOTIFYITEMDRAW, CDRF_NEWFONT, 1, 0);
    tree_case("CDRF_NOTIFYITEMDRAW, items CDRF_SKIPDEFAULT", style, CDRF_NOTIFYITEMDRAW, CDRF_SKIPDEFAULT, 0, 0);
    tree_case("CDRF_SKIPDEFAULT", style, CDRF_SKIPDEFAULT | CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT, 0, 0);
    tree_case("TVS_FULLROWSELECT, the second selected and focused, all notified", TVS_HASBUTTONS | TVS_FULLROWSELECT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT, 0, 1);
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lp;
        if (tree && h->hwndFrom == tree)
            return tree_notify(h);
        if (tip && h->hwndFrom == tip)
            return tip_notify(hwnd, h);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

int main(int argc, char **argv) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_TREEVIEW_CLASSES};
    OSVERSIONINFOW ver = {sizeof ver};
    const char *only = argc > 1 ? argv[1] : "";
    setvbuf(stdout, 0, _IONBF, 0);
    inst = GetModuleHandleW(0);
    InitCommonControlsEx(&icc);
    big = CreateFontW(-30, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Arial");
    wc.lpfnWndProc = proc;
    wc.hInstance = inst;
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.lpszClassName = L"Draw1013";
    RegisterClassW(&wc);
#pragma warning(suppress : 4996)
    GetVersionExW(&ver);
#ifdef DRAW_V6
    printf("draw1013 (comctl32 version 6): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#else
    printf("draw1013 (comctl32 version 5): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#endif
    printf("  COLOR_INFOBK %#lx, COLOR_INFOTEXT %#lx\n", GetSysColor(COLOR_INFOBK), GetSysColor(COLOR_INFOTEXT));
    top = CreateWindowExW(0, L"Draw1013", L"draw1013", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 500, 400, 0, 0, inst, 0);
    child = CreateWindowExW(0, L"Draw1013", L"", WS_CHILD | WS_VISIBLE, 50, 50, 300, 200, top, (HMENU)1, inst, 0);
    SetForegroundWindow(top);
    UpdateWindow(top);
    spin(100);
    if (!*only || !strcmp(only, "tip"))
        tips();
    if (!*only || !strcmp(only, "tree"))
        trees();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
