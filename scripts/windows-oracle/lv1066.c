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
 * images of 0 to 48. `lv1066v6.exe lv1087` (#1087) instead: the fonts a
 * list could use when none is set (stock, icon title, the theme's) and
 * their metrics, and each view's rows and bounds as made and after
 * WM_SETFONT of several fonts, SetWindowTheme, image lists and style
 * changes on the same list; `lv1066v6.exe lv1087b`: which messages
 * measure the rows again after the theme changed; `lv1087c`: what undoes
 * a state list, check boxes and another view. `lv1066v6.exe lv1084` and
 * `lv1066.exe lv1084` (#1084): a line of an icon view's bars by view,
 * font, theme, images and icon spacing, and what changes it afterwards;
 * `lv1084b`: when the large icons' spacing follows the large images.
 * `lv1125` and `lv1125b` (#1125, both versions): what WM_SETTINGCHANGE
 * does to the large icons' spacing, and what it is then taken from.
 * `lv1124` (#1124, both versions): the small images' room after the
 * small list is taken away, and when version 6 measures the small
 * spacing of a list in large icons.
 * `lv1085` (#1085, both versions): LVM_GETVIEWRECT in each view as the
 * list scrolls, its items move and its window changes size.
 * `lv1186` (#1186, both versions): lv1084b's runs and more with
 * LVM_GETORIGIN and the bar's position after each step, at the top and
 * after a line.
 * `lv1205` (#1205, both versions): lv1124's lines with the font's
 * average character and LVM_GETCOLUMNWIDTH, for the small spacing with
 * state images, other fonts and changes of view.
 * `lv1201` (#1201, both versions): lv1205's lines with the state list
 * LVM_GETIMAGELIST answers and whether the list the program gave still
 * is one, for check boxes over a state list; and the system's icon
 * metrics after each change of them, for when the list takes them.
 * `lv1201b`: lists made after such a change.
 * `lv1219` (#1219, both versions): lv1201's lines with item 0's select
 * bounds, hit tests across its row and where its paint puts ink, for
 * state images and check boxes in the small icon, list and report views.
 * `lv1237` (#1237, both versions): what a real click, a double click
 * and Space do to an item's state image index, its selection and the
 * parent's notifications, on its state image, image and label, in each
 * view, with check boxes and with a state list the program gave;
 * `lv1237 b`: what LVM_HITTEST finds on each row of an item's bounds.
 * `lv1245` (#1245, both versions): large icons with state lists, their
 * rectangles, hits row by row and ink row by row (step k).
 * `lv1308` (#1308, both versions): the order icons are arranged in at a
 * new spacing or view after an item was moved.
 * `lv1236` (#1236, both versions): lv1219's lines for report views with
 * a column, and item 0's LVM_GETSUBITEMRECT of column 0.
 * `lv1249` (#1249, both versions): lv1236's lines for a report view's
 * label, selected or not, in other texts and fonts, with the ink on each
 * row of item 0's bounds.
 * `lv1259` (#1259, both versions): the text calls a report view makes to
 * draw item 0's label in many fonts, logged by patching the list's
 * module's imports, with each font's metrics; the same calls in
 * WM_PRINTCLIENT into a DIB, the first ink there and TextOutW's and
 * ExtTextOutW's first ink of the text in such a DIB.
 * `lv1260` (#1260, both versions): LVM_HITTEST and LVM_SUBITEMHITTEST
 * outside the client and at its edges, in each view.
 * `lv1263` (#1263, both versions): the focus rectangle of a focused
 * item, selected or not, in each view: the colour of each pixel of item
 * 0's bounds.
 * `lv1265` (#1265, both versions): LVM_SUBITEMHITTEST far above a report
 * list's items, and across its rows with images, state images and check
 * boxes.
 * `lv1273` (#1273, both versions): lv1263's picture in the list, small
 * icon and large icon views, with the Explorer theme, other labels,
 * images and state images.
 * `lv1277` (#1277, both versions): where a list view's label ends for
 * LVM_HITTEST, by text, font, images and column width.
 * `lv1278` (#1278, both versions): a header's height by font, theme,
 * images and style, alone and in a report list, with item 0's top.
 * `lv1276` (#1276, both versions): where a report list's rows start
 * after LVM_SETEXTENDEDLISTVIEWSTYLE, by call, font and when it is sent.
 * `lv1284` (#1284, #1274, both versions): lv1263's picture of a selected
 * item in each view, with and without the Explorer theme, without the
 * keyboard focus, with LVS_SHOWSELALWAYS, on another background and
 * with coloured images.
 * `lv1275` (#1275, both versions): how far LVM_SCROLL moves a list in
 * each view, by font and small images, and what it answers; `lv1275 b`:
 * the list view's columns for every dx.
 * `lv1300` (#1300, both versions): LVM_SCROLL of large and small icons
 * with little or no room for a bar, after items put outside the client.
 * `lv1312` (#1312, both versions): where icons added without
 * LVS_AUTOARRANGE go as their bars come, and the origin the way no bar
 * shows after an item is put.
 * `lv1332` (#1332, both versions): when large icons' bar across comes,
 * for client widths a pixel apart around three cells, and how far
 * SB_RIGHT and LVM_SCROLL move it.
 * `lv1271` (#1271, #1264, both versions): which cells version 5's large
 * icons with a state list take in other spacings, and where version 6's
 * small icons start across given state images over other small images.
 * `lv1508` (#1508, #1509, both versions): large icons arranged after
 * their large images are taken away, and large icons held when the view
 * is set again, to itself or through another.
 * `lv1243` (#1243, both versions): every LVN_ITEMCHANGING and
 * LVN_ITEMCHANGED a list sends, in order, for clicks with and without
 * Ctrl and Shift, keys, LVM_SETITEMSTATE (of one item and of -1),
 * LVM_SETITEM, LVM_DELETEITEM, LVS_SINGLESEL and LVS_OWNERDATA lists,
 * with the parent refusing some.
 * `lv1524` (#1524, both versions): LVN_INSERTITEM, LVN_DELETEITEM and
 * LVN_DELETEALLITEMS (and the LVN_ITEMCHANGING and LVN_ITEMCHANGED
 * around them) of LVM_INSERTITEM, LVM_DELETEITEM, LVM_DELETEALLITEMS
 * answered 0 and TRUE, DestroyWindow of the list and of its parent,
 * LVM_SETITEMCOUNT, LVM_SORTITEMS, of LVS_OWNERDATA lists too.
 * `lv1358` (#1358, both versions): where small icons' LVM_GETORIGIN x
 * of -2 goes after item 0 is put at points across a grid.
 * `lv1399` (#1399, both versions): DrawText's DT_CALCRECT of words
 * broken onto lines, and large icons' labels broken in icon spacings.
 * `lv1207` (#1207, both versions): LVM_ARRANGE and LVS_AUTOARRANGE of
 * large and small icons, in rows and in columns, with the origin moved
 * first; LVM_SCROLL and the bars' ends after.
 * `lv1187` (#1187, both versions, built 32- and 64-bit): LVM_SETICONSPACING
 * of -1 spelled as (LPARAM)-1 and as MAKELPARAM(-1, -1), and halves of -1.
 * `lv1298` (#1298, #1295, both versions): lv1284's pictures with
 * LVM_SETTEXTBKCOLOR (h), a picture of the client's top left (q),
 * images whose every pixel tells its image, row and column (o1), and
 * the order of NM_CUSTOMDRAW's notifications of one paint (c).
 * `lv1299` (#1299, #1285, both versions): what measures a list view's
 * column again after a long label is set or inserted.
 * `lv1318` (#1318, #1325, both versions): lv1298's pictures of a report
 * row with a second column (d1), and NM_CUSTOMDRAW's subitem stages (e1)
 * and item state by UI state (u1, v1).
 * `lv1286` (#1286, both versions): where the focus rectangle's dots fall
 * when the item's bounds, the list window or the DC's origins are at odd
 * and even pixels: item 0's picture (p, ps) at window offsets and item
 * positions (step s), and DrawFocusRect alone on a memory DC and the
 * window's DC (`plain1286`).
 * `lv1329` (#1329, both versions): NM_CUSTOMDRAW's colours and the rest
 * of its structure at every stage of a report, by what the parent sets,
 * the list's colours, selection and theme, and the cells' pixels.
 * `hd1288` (#1288, both versions): where an HDS_FILTERBAR header's
 * filter row is, by font, theme, image list, HDS_BUTTONS and the
 * window's height (see `hd1288`).
 * `lv1526` (#1526, both versions): LVM_HITTEST and LVM_SUBITEMHITTEST
 * across a row and what a click, double click, right click and drag at
 * each of its places tell and select, by view, images, check boxes and
 * LVS_EX_FULLROWSELECT (see `lv1526`).
 * `lv1525` and `lv1525 b` (#1525, both versions, 32- and 64-bit): the
 * notification with code -189 after NM_CLICK, NM_DBLCLK and NM_RCLICK:
 * its fields by place, item, action, view and the parent's answer (see
 * `lv1525`).
 * `lv1541`, `lv1541 b` and `lv1541 c` (#1541, both versions): drags moved one step at a time, from
 * no item and from an item, with Ctrl and Shift, by view, full rows,
 * LVS_SINGLESEL, check boxes and a refused marquee (see `lv1541`).
 *
 *   cl/nologo /W3 lv1066.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *   cl /nologo /W3 /DLV_V6 /Felv1066v6.exe lv1066.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *
 * Without LV_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <vssym32.h>
#include <stdio.h>
#include <stdlib.h>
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

static int watch_ms = 120000;

static DWORD WINAPI watchdog(LPVOID unused) {
    (void)unused;
    Sleep(watch_ms);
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

/* lv1087 (#1087): why the list's own font gives other small-icon rows
 * than WM_SETFONT of the same font. For each candidate font (the stock
 * SYSTEM_FONT and DEFAULT_GUI_FONT, the icon title font of
 * SPI_GETICONTITLELOGFONT, the theme's font and system font for
 * ListView) its face, lfHeight and metrics, and the width it gives a
 * test string, next to LVM_GETSTRINGWIDTH's; then for each view, with
 * and without the Explorer theme and small images of 16, a list as
 * made and after each step of a sequence on the same window: the font
 * WM_GETFONT answers, LVM_GETITEMSPACING (small, large), item 0's
 * bounds and label, and the four items' y. */
static const WCHAR probe_text[] = L"Three Wide Label";

static void font_line(const char *what, HFONT font) {
    HDC dc = GetDC(top);
    HGDIOBJ old = SelectObject(dc, font);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    SIZE sz;
    GetTextExtentPoint32W(dc, probe_text, lstrlenW(probe_text), &sz);
    RECT r = {0, 0, 0, 0};
    DrawTextW(dc, probe_text, -1, &r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    WCHAR face[LF_FACESIZE] = L"";
    GetTextFaceW(dc, LF_FACESIZE, face);
    SelectObject(dc, old);
    ReleaseDC(top, dc);
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    int got = GetObjectW(font, sizeof lf, &lf);
    printf("  font %s: handle %s, logfont %d '%ls' %ld, face '%ls' tmHeight %ld ascent %ld internal %ld external %ld, extent %ld, drawn %ld\n", what, font ? "set" : "0", got, lf.lfFaceName, lf.lfHeight, face, tm.tmHeight, tm.tmAscent, tm.tmInternalLeading, tm.tmExternalLeading, sz.cx, r.right);
}

static void lf_line(const char *what, const LOGFONTW *lf) {
    HFONT font = CreateFontIndirectW(lf);
    font_line(what, font);
    DeleteObject(font);
}

static const char *view_name(DWORD view) {
    switch (view) {
    case LVS_ICON: return "LVS_ICON";
    case LVS_SMALLICON: return "LVS_SMALLICON";
    case LVS_LIST: return "LVS_LIST";
    default: return "LVS_REPORT";
    }
}

static void state1087(const char *step, HWND lv) {
    HFONT used = (HFONT)SendMessageW(lv, WM_GETFONT, 0, 0);
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    if (used)
        GetObjectW(used, sizeof lf, &lf);
    DWORD small = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, TRUE, 0);
    DWORD large = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, FALSE, 0);
    int width = (int)SendMessageW(lv, LVM_GETSTRINGWIDTHW, 0, (LPARAM)probe_text);
    RECT b, la;
    rect_of(lv, 0, LVIR_BOUNDS, &b);
    rect_of(lv, 0, LVIR_LABEL, &la);
    printf("    %s: font %s '%ls' %ld, string %d, spacing %u x %u large %u x %u, bounds %ld %ld %ld %ld label %ld %ld %ld %ld, y", step, used ? (used == (HFONT)GetStockObject(DEFAULT_GUI_FONT) ? "DEFAULT_GUI_FONT" : "set") : "0", lf.lfFaceName, lf.lfHeight, width, LOWORD(small), HIWORD(small), LOWORD(large), HIWORD(large), b.left, b.top, b.right, b.bottom, la.left, la.top, la.right, la.bottom);
    for (int i = 0; i < 4; i++) {
        RECT r;
        rect_of(lv, i, LVIR_BOUNDS, &r);
        printf(" %ld", r.top);
    }
    printf("\n");
}

static void lv1087(void) {
    printf("lv1087 fonts\n");
    font_line("SYSTEM_FONT", (HFONT)GetStockObject(SYSTEM_FONT));
    font_line("DEFAULT_GUI_FONT", (HFONT)GetStockObject(DEFAULT_GUI_FONT));
    LOGFONTW icon;
    SystemParametersInfoW(SPI_GETICONTITLELOGFONT, sizeof icon, &icon, 0);
    lf_line("SPI_GETICONTITLELOGFONT", &icon);
    NONCLIENTMETRICSW ncm;
    memset(&ncm, 0, sizeof ncm);
    ncm.cbSize = sizeof ncm;
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
    lf_line("lfMessageFont", &ncm.lfMessageFont);
    font_line("segoe", segoe);
    for (int e = 0; e < 2; e++) {
        HWND lv = make(LVS_SMALLICON, 300, 200, 0, e, 0, 0);
        HTHEME theme = OpenThemeData(lv, L"ListView");
        printf("  theme %s: OpenThemeData %s\n", e ? "Explorer" : "plain", theme ? "opened" : "0");
        if (theme) {
            LOGFONTW lf;
            HDC dc = GetDC(lv);
            for (int part = 0; part <= 1; part++) {
                memset(&lf, 0, sizeof lf);
                HRESULT hr = GetThemeFont(theme, dc, part, 0, TMT_FONT, &lf);
                printf("  theme %s GetThemeFont part %d: %08lx\n", e ? "Explorer" : "plain", part, hr);
                if (hr == S_OK)
                    lf_line("theme font", &lf);
            }
            ReleaseDC(lv, dc);
            static const int sysfonts[] = {TMT_ICONTITLEFONT, TMT_MSGBOXFONT, TMT_MENUFONT, TMT_STATUSFONT};
            for (int k = 0; k < 4; k++) {
                memset(&lf, 0, sizeof lf);
                HRESULT hr = GetThemeSysFont(theme, sysfonts[k], &lf);
                char what[64];
                sprintf(what, "GetThemeSysFont %d", sysfonts[k]);
                printf("  theme %s %s: %08lx\n", e ? "Explorer" : "plain", what, hr);
                if (hr == S_OK)
                    lf_line(what, &lf);
            }
            CloseThemeData(theme);
        }
        DestroyWindow(lv);
    }
    HFONT iconfont = CreateFontIndirectW(&icon);
    HFONT msgfont = CreateFontIndirectW(&ncm.lfMessageFont);
    HFONT arial13 = CreateFontW(-13, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Arial");
    HFONT arial20 = CreateFontW(-20, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Arial");
    HFONT tahoma = CreateFontW(-11, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Tahoma");
    HIMAGELIST list16 = images(16);
    static const DWORD views[] = {LVS_SMALLICON, LVS_LIST, LVS_ICON, LVS_REPORT};
    for (int v = 0; v < 4; v++)
        for (int e = 0; e < 2; e++)
            for (int s = 0; s < 2; s++) {
                printf("lv1087 %s%s, images %d\n", view_name(views[v]), e ? ", Explorer" : "", s ? 16 : 0);
                HWND lv = make(views[v] | LVS_AUTOARRANGE, 300, 200, 0, e, 4, s ? list16 : 0);
                state1087("as made", lv);
                HFONT own = (HFONT)SendMessageW(lv, WM_GETFONT, 0, 0);
                SendMessageW(lv, WM_SETFONT, (WPARAM)own, TRUE);
                spin(10);
                state1087("WM_SETFONT of WM_GETFONT's", lv);
                SendMessageW(lv, WM_SETFONT, (WPARAM)iconfont, TRUE);
                spin(10);
                state1087("WM_SETFONT icon title font", lv);
                SendMessageW(lv, WM_SETFONT, 0, TRUE);
                spin(10);
                state1087("WM_SETFONT 0", lv);
                SendMessageW(lv, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), TRUE);
                spin(10);
                state1087("WM_SETFONT DEFAULT_GUI_FONT", lv);
                SendMessageW(lv, WM_SETFONT, (WPARAM)msgfont, TRUE);
                spin(10);
                state1087("WM_SETFONT message font", lv);
                SendMessageW(lv, WM_SETFONT, (WPARAM)tahoma, TRUE);
                spin(10);
                state1087("WM_SETFONT Tahoma -11", lv);
                SendMessageW(lv, WM_SETFONT, (WPARAM)arial13, TRUE);
                spin(10);
                state1087("WM_SETFONT Arial -13", lv);
                SendMessageW(lv, WM_SETFONT, (WPARAM)arial20, TRUE);
                spin(10);
                state1087("WM_SETFONT Arial -20", lv);
                SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
                spin(10);
                state1087("WM_SETFONT Segoe UI -12", lv);
                SendMessageW(lv, WM_SETFONT, 0, TRUE);
                spin(10);
                state1087("WM_SETFONT 0 again", lv);
                DestroyWindow(lv);
            }
    /* Small icons: what recomputes the rows, from the list's own font. */
    for (int s = 0; s < 2; s++) {
        HIMAGELIST l = s ? list16 : 0;
        const char *im = s ? "images 16" : "images 0";
        HWND lv;
        printf("lv1087 sequence, %s: theme after\n", im);
        lv = make(LVS_SMALLICON | LVS_AUTOARRANGE, 300, 200, 0, 0, 4, l);
        state1087("plain as made", lv);
        SetWindowTheme(lv, L"Explorer", 0);
        spin(10);
        state1087("SetWindowTheme Explorer", lv);
        SendMessageW(lv, WM_THEMECHANGED, 0, 0);
        spin(10);
        state1087("WM_THEMECHANGED", lv);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)list16);
        spin(10);
        state1087("LVM_SETIMAGELIST small 16", lv);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, 0);
        spin(10);
        state1087("LVM_SETIMAGELIST small 0", lv);
        SetWindowTheme(lv, L"", L"");
        spin(10);
        state1087("SetWindowTheme empty", lv);
        SetWindowTheme(lv, 0, 0);
        spin(10);
        state1087("SetWindowTheme 0", lv);
        DestroyWindow(lv);

        printf("lv1087 sequence, %s: Explorer from the start\n", im);
        lv = make(LVS_SMALLICON | LVS_AUTOARRANGE, 300, 200, 0, 1, 4, l);
        state1087("Explorer as made", lv);
        SendMessageW(lv, WM_THEMECHANGED, 0, 0);
        spin(10);
        state1087("WM_THEMECHANGED", lv);
        SetWindowTheme(lv, L"Explorer", 0);
        spin(10);
        state1087("SetWindowTheme Explorer again", lv);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)list16);
        spin(10);
        state1087("LVM_SETIMAGELIST small 16", lv);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, 0);
        spin(10);
        state1087("LVM_SETIMAGELIST small 0", lv);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)list16);
        spin(10);
        state1087("LVM_SETIMAGELIST normal 16", lv);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_STATE, (LPARAM)list16);
        spin(10);
        state1087("LVM_SETIMAGELIST state 16", lv);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_STATE, 0);
        spin(10);
        state1087("LVM_SETIMAGELIST state 0", lv);
        SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_LIST);
        spin(10);
        state1087("style LVS_LIST", lv);
        SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_SMALLICON);
        spin(10);
        state1087("style LVS_SMALLICON", lv);
        SendMessageW(lv, LVM_SETVIEW, LV_VIEW_DETAILS, 0);
        spin(10);
        state1087("LVM_SETVIEW details", lv);
        SendMessageW(lv, LVM_SETVIEW, LV_VIEW_SMALLICON, 0);
        spin(10);
        state1087("LVM_SETVIEW small icon", lv);
        SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
        spin(10);
        state1087("LVS_EX_CHECKBOXES", lv);
        SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, 0);
        spin(10);
        state1087("LVS_EX_CHECKBOXES off", lv);
        SendMessageW(lv, WM_SETTINGCHANGE, 0, 0);
        spin(10);
        state1087("WM_SETTINGCHANGE", lv);
        SendMessageW(lv, WM_SETFONT, 0, TRUE);
        spin(10);
        state1087("WM_SETFONT 0", lv);
        SetWindowTheme(lv, 0, 0);
        spin(10);
        state1087("SetWindowTheme 0", lv);
        DestroyWindow(lv);

        printf("lv1087 sequence, %s: font, then theme\n", im);
        lv = make(LVS_SMALLICON | LVS_AUTOARRANGE, 300, 200, 0, 0, 4, l);
        SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
        spin(10);
        state1087("plain, WM_SETFONT Segoe UI -12", lv);
        SetWindowTheme(lv, L"Explorer", 0);
        spin(10);
        state1087("SetWindowTheme Explorer", lv);
        SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
        spin(10);
        state1087("WM_SETFONT Segoe UI -12 again", lv);
        SetWindowTheme(lv, 0, 0);
        spin(10);
        state1087("SetWindowTheme 0", lv);
        SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
        spin(10);
        state1087("WM_SETFONT Segoe UI -12 unthemed", lv);
        DestroyWindow(lv);
    }
    ImageList_Destroy(list16);
    DeleteObject(iconfont);
    DeleteObject(msgfont);
    DeleteObject(arial13);
    DeleteObject(arial20);
    DeleteObject(tahoma);
}

/* lv1087b: which messages measure the small icons' rows again. A list
 * whose rows were measured without the Explorer theme and that has it
 * now ("up": made, then SetWindowTheme Explorer; rows of 19, bounds 18
 * high in Segoe UI 9), or measured with it and that has lost it
 * ("down": made with it, WM_SETFONT 0, then SetWindowTheme(0, 0); rows
 * of 20, bounds 20), before and after each message. */
static void act1087(int action, HWND lv, HIMAGELIST same, HIMAGELIST other, HIMAGELIST big, int up) {
    DWORD style = (DWORD)GetWindowLongW(lv, GWL_STYLE);
    switch (action) {
    case 0: break;
    case 1: SendMessageW(lv, WM_SETFONT, 0, TRUE); break;
    case 2: SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE); break;
    case 3: SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)same); break;
    case 4: SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)other); break;
    case 5: SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, 0); break;
    case 6: SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)big); break;
    case 7: SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)other); break;
    case 8: SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_STATE, (LPARAM)other); break;
    case 9:
        SetWindowLongW(lv, GWL_STYLE, (style & ~LVS_TYPEMASK) | LVS_LIST);
        SetWindowLongW(lv, GWL_STYLE, style);
        break;
    case 10: SetWindowLongW(lv, GWL_STYLE, style); break;
    case 11:
        SendMessageW(lv, LVM_SETVIEW, LV_VIEW_LIST, 0);
        SendMessageW(lv, LVM_SETVIEW, LV_VIEW_SMALLICON, 0);
        break;
    case 12: SendMessageW(lv, LVM_SETVIEW, LV_VIEW_SMALLICON, 0); break;
    case 13: SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES); break;
    case 14: SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT); break;
    case 15: SendMessageW(lv, WM_THEMECHANGED, 0, 0); break;
    case 16: SendMessageW(lv, WM_SETTINGCHANGE, 0, 0); break;
    case 17: SendMessageW(lv, WM_SYSCOLORCHANGE, 0, 0); break;
    case 18: SetWindowPos(lv, 0, 0, 0, 280, 180, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE); break;
    case 19: {
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT;
        it.iItem = 9;
        it.pszText = L"More";
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
        break;
    }
    case 20: SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0); break;
    case 21: SendMessageW(lv, LVM_SETICONSPACING, 0, MAKELPARAM(80, 80)); break;
    case 22: RedrawWindow(lv, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW); break;
    case 23: if (up) SetWindowTheme(lv, L"Explorer", 0); else SetWindowTheme(lv, 0, 0); break;
    case 24: SendMessageW(lv, WM_SETREDRAW, FALSE, 0); SendMessageW(lv, WM_SETREDRAW, TRUE, 0); break;
    case 25: {
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.pszText = L"Changed";
        SendMessageW(lv, LVM_SETITEMTEXTW, 0, (LPARAM)&it);
        break;
    }
    case 26: SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_DOUBLEBUFFER, LVS_EX_DOUBLEBUFFER); break;
    case 27: SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_STATE, 0); break;
    case 28: SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, 0); break;
    case 29: SendMessageW(lv, LVM_SETVIEW, LV_VIEW_SMALLICON, 0); break;
    case 30: SetWindowLongW(lv, GWL_STYLE, (style & ~LVS_TYPEMASK) | LVS_SMALLICON); break;
    case 31: SendMessageW(lv, WM_SETTINGCHANGE, SPI_SETICONTITLELOGFONT, 0); break;
    case 32: SendMessageW(lv, WM_SETTINGCHANGE, SPI_SETDESKWALLPAPER, 0); break;
    case 33: SendMessageW(lv, WM_SETTINGCHANGE, 0, (LPARAM)L"ImmersiveColorSet"); break;
    case 34: SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)other); break;
    }
}

static const char *const actions1087[] = {"nothing", "WM_SETFONT 0", "WM_SETFONT Segoe UI -12", "LVM_SETIMAGELIST small the same", "LVM_SETIMAGELIST small another of 16", "LVM_SETIMAGELIST small 0", "LVM_SETIMAGELIST small of 32", "LVM_SETIMAGELIST normal", "LVM_SETIMAGELIST state", "style LVS_LIST and back", "style the same", "LVM_SETVIEW list and back", "LVM_SETVIEW small icon", "LVS_EX_CHECKBOXES", "LVS_EX_FULLROWSELECT", "WM_THEMECHANGED", "WM_SETTINGCHANGE", "WM_SYSCOLORCHANGE", "SetWindowPos 280 x 180", "LVM_INSERTITEM", "LVM_ARRANGE", "LVM_SETICONSPACING 80 x 80", "RedrawWindow", "SetWindowTheme the same again", "WM_SETREDRAW", "LVM_SETITEMTEXT", "LVS_EX_DOUBLEBUFFER", "LVM_SETIMAGELIST state 0", "LVS_EX_CHECKBOXES off", "LVM_SETVIEW small icon", "style LVS_SMALLICON", "WM_SETTINGCHANGE SPI_SETICONTITLELOGFONT", "WM_SETTINGCHANGE SPI_SETDESKWALLPAPER", "WM_SETTINGCHANGE ImmersiveColorSet", "LVM_SETIMAGELIST small another of 16"};

/* lv1087c: the rest. Before the theme changes: a state list (then
 * taken away), LVS_EX_CHECKBOXES (then off), LVM_SETVIEW list (then
 * small icon), the style LVS_LIST (then LVS_SMALLICON), small images
 * of 16 taken away (then another of 16), nothing (then WM_SETTINGCHANGE
 * of three kinds), WM_SETFONT of Segoe UI 9 (then WM_SETTINGCHANGE),
 * LVS_EX_CHECKBOXES (then WM_THEMECHANGED), a state list (then the
 * same small list again). */
static void lv1087c(void) {
    HIMAGELIST same = images(16), other = images(16), big = images(32);
    static const int pairs[][2] = {{8, 27}, {13, 28}, {-1, 29}, {-2, 30}, {5, 34}, {0, 31}, {0, 32}, {0, 33}, {0, 16}, {2, 16}, {2, 31}, {13, 15}, {8, 3}};
    for (int up = 1; up >= 0; up--)
        for (int s = 0; s < 2; s++)
            for (int k = 0; k < (int)(sizeof pairs / sizeof pairs[0]); k++) {
                int first = pairs[k][0], then = pairs[k][1];
                printf("lv1087c %s, images %d, %s, theme, %s\n", up ? "up" : "down", s ? 16 : 0, first == -1 ? "LVM_SETVIEW list" : first == -2 ? "style LVS_LIST" : actions1087[first], actions1087[then]);
                HWND lv = make(LVS_SMALLICON | LVS_AUTOARRANGE, 300, 200, 0, !up, 4, s ? same : 0);
                if (!up)
                    SendMessageW(lv, WM_SETFONT, 0, TRUE);
                if (first == -1)
                    SendMessageW(lv, LVM_SETVIEW, LV_VIEW_LIST, 0);
                else if (first == -2)
                    SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_LIST);
                else
                    act1087(first, lv, same, other, big, up);
                spin(10);
                state1087("first", lv);
                if (up)
                    SetWindowTheme(lv, L"Explorer", 0);
                else
                    SetWindowTheme(lv, 0, 0);
                spin(10);
                state1087("theme", lv);
                act1087(then, lv, same, other, big, up);
                spin(10);
                state1087("then", lv);
                DestroyWindow(lv);
            }
    ImageList_Destroy(same);
    ImageList_Destroy(other);
    ImageList_Destroy(big);
}

static void lv1087b(void) {
    HIMAGELIST same = images(16), other = images(16), big = images(32);
    for (int up = 1; up >= 0; up--)
        for (int s = 0; s < 2; s++)
            for (int a = 0; a < (int)(sizeof actions1087 / sizeof actions1087[0]); a++) {
                printf("lv1087b %s, images %d, %s\n", up ? "up" : "down", s ? 16 : 0, actions1087[a]);
                HWND lv;
                if (up) {
                    lv = make(LVS_SMALLICON | LVS_AUTOARRANGE, 300, 200, 0, 0, 4, s ? same : 0);
                    SetWindowTheme(lv, L"Explorer", 0);
                } else {
                    lv = make(LVS_SMALLICON | LVS_AUTOARRANGE, 300, 200, 0, 1, 4, s ? same : 0);
                    SendMessageW(lv, WM_SETFONT, 0, TRUE);
                    SetWindowTheme(lv, 0, 0);
                }
                spin(10);
                state1087("before", lv);
                act1087(a, lv, same, other, big, up);
                spin(10);
                state1087("after", lv);
                DestroyWindow(lv);
            }
    ImageList_Destroy(same);
    ImageList_Destroy(other);
    ImageList_Destroy(big);
}

/* lv1084 (#1084): what a line of an icon view's bars is. A list of 30
 * items too low (top aligned, the vertical bar) or too narrow
 * (LVS_ALIGNLEFT, the horizontal bar) for them, in both icon views, by
 * font, theme, small and large images and LVM_SETICONSPACING; one line a
 * case: the font's tmHeight, LVM_GETITEMSPACING of large and small
 * icons, the bar, and its position after a line on, another, a line
 * back, a page on, to the start, one wheel notch, to the start. Then
 * what changes the line on a list already made. */
static int pos1084(HWND lv, int bar) {
    SCROLLINFO si = {sizeof si, SIF_ALL};
    GetScrollInfo(lv, bar, &si);
    return si.nPos;
}

static void fill1084(HWND lv, int count) {
    for (int i = 0; i < count; i++) {
        WCHAR text[16];
        wsprintfW(text, L"Item %d", i);
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT | LVIF_IMAGE;
        it.iItem = i;
        it.iImage = i % 3;
        it.pszText = text;
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
    }
}

static void line1084(const char *what, HWND lv, int across) {
    int bar = across ? SB_HORZ : SB_VERT;
    UINT msg = across ? WM_HSCROLL : WM_VSCROLL;
    spin(10);
    HDC dc = GetDC(lv);
    HFONT used = (HFONT)SendMessageW(lv, WM_GETFONT, 0, 0);
    HGDIOBJ old = SelectObject(dc, used ? used : GetStockObject(SYSTEM_FONT));
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    SelectObject(dc, old);
    ReleaseDC(lv, dc);
    DWORD large = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, FALSE, 0);
    DWORD small = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, TRUE, 0);
    RECT cr;
    GetClientRect(lv, &cr);
    SendMessageW(lv, msg, SB_TOP, 0);
    SCROLLINFO si = {sizeof si, SIF_ALL};
    GetScrollInfo(lv, bar, &si);
    printf("  %s: tm %ld large %u x %u small %u x %u client %ld x %ld %s %d..%d page %u pos %d:", what, tm.tmHeight, LOWORD(large), HIWORD(large), LOWORD(small), HIWORD(small), cr.right, cr.bottom, across ? "SB_HORZ" : "SB_VERT", si.nMin, si.nMax, si.nPage, si.nPos);
    SendMessageW(lv, msg, SB_LINEDOWN, 0);
    printf(" line %d", pos1084(lv, bar));
    SendMessageW(lv, msg, SB_LINEDOWN, 0);
    printf(" line %d", pos1084(lv, bar));
    SendMessageW(lv, msg, SB_LINEUP, 0);
    printf(" back %d", pos1084(lv, bar));
    SendMessageW(lv, msg, SB_PAGEDOWN, 0);
    printf(" page %d", pos1084(lv, bar));
    SendMessageW(lv, msg, SB_TOP, 0);
    printf(" top %d", pos1084(lv, bar));
    if (!across) {
        POINT p = {20, 20};
        ClientToScreen(lv, &p);
        SendMessageW(lv, WM_MOUSEWHEEL, MAKEWPARAM(0, -WHEEL_DELTA), MAKELPARAM(p.x, p.y));
        printf(" wheel %d", pos1084(lv, bar));
        SendMessageW(lv, msg, SB_TOP, 0);
    }
    printf("\n");
}

static HWND make1084(DWORD view, int across, int w, int h, HFONT font, int explorer, HIMAGELIST small, HIMAGELIST normal, int cx, int cy) {
    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | view | (across ? LVS_ALIGNLEFT : 0), 10, 10, w, h, top, 0, GetModuleHandleW(0), 0);
    if (explorer)
        SetWindowTheme(lv, L"Explorer", 0);
    if (font)
        SendMessageW(lv, WM_SETFONT, (WPARAM)font, TRUE);
    if (small)
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)small);
    if (normal)
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)normal);
    if (cx)
        SendMessageW(lv, LVM_SETICONSPACING, 0, MAKELPARAM(cx, cy));
    fill1084(lv, 30);
    return lv;
}

static void lv1084(void) {
    static const struct {
        const WCHAR *face;
        int height;
    } fonts[] = {{0, 0}, {L"Segoe UI", -12}, {L"Tahoma", -11}, {L"Arial", -20}};
    static const int pairs[][2] = {{0, 0}, {16, 0}, {0, 16}, {16, 16}, {16, 32}, {32, 32}, {16, 48}, {48, 16}, {24, 24}};
    static const int spacings[][2] = {{0, 0}, {60, 40}, {100, 90}};
    HIMAGELIST by_size[49];
    memset(by_size, 0, sizeof by_size);
    by_size[16] = images(16);
    by_size[24] = images(24);
    by_size[32] = images(32);
    by_size[48] = images(48);
    printf("lv1084 lines\n");
    for (int v = 0; v < 2; v++)
        for (int f = 0; f < 4; f++) {
            HFONT font = fonts[f].face ? CreateFontW(fonts[f].height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, fonts[f].face) : 0;
            for (int e = 0; e < 2; e++)
                for (int p = 0; p < (int)(sizeof pairs / sizeof pairs[0]); p++)
                    for (int sp = 0; sp < 3; sp++) {
                        if (sp && (f != 1 || (p != 0 && p != 3)))
                            continue;
                        for (int across = 0; across < 2; across++) {
                            char what[160];
                            sprintf(what, "%s%s, %ls %d%s, small %d large %d, spacing %d x %d", v ? "LVS_ICON" : "LVS_SMALLICON", across ? " LVS_ALIGNLEFT" : "", fonts[f].face ? fonts[f].face : L"default", fonts[f].height, e ? ", Explorer" : "", pairs[p][0], pairs[p][1], spacings[sp][0], spacings[sp][1]);
                            HWND lv = make1084(v ? LVS_ICON : LVS_SMALLICON, across, across ? 300 : 150, across ? 90 : 120, font, e, by_size[pairs[p][0]], by_size[pairs[p][1]], spacings[sp][0], spacings[sp][1]);
                            line1084(what, lv, across);
                            DestroyWindow(lv);
                        }
                    }
            if (font)
                DeleteObject(font);
        }

    /* The client's size. */
    printf("lv1084 sizes\n");
    static const int heights[] = {60, 90, 200, 400};
    for (int v = 0; v < 2; v++)
        for (int i = 0; i < 4; i++) {
            char what[160];
            sprintf(what, "%s, Segoe UI -12, small 16 large 16, 150 x %d", v ? "LVS_ICON" : "LVS_SMALLICON", heights[i]);
            HWND lv = make1084(v ? LVS_ICON : LVS_SMALLICON, 0, 150, heights[i], segoe, 0, by_size[16], by_size[16], 0, 0);
            line1084(what, lv, 0);
            DestroyWindow(lv);
        }

    /* A list already made: what changes its line. */
    printf("lv1084 changes\n");
    HFONT arial = CreateFontW(-20, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Arial");
    for (int v = 0; v < 2; v++) {
        printf(" %s\n", v ? "LVS_ICON" : "LVS_SMALLICON");
        HWND lv = make1084(v ? LVS_ICON : LVS_SMALLICON, 0, 150, 120, segoe, 0, 0, 0, 0, 0);
        line1084("as made, Segoe UI -12, no images", lv, 0);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)by_size[16]);
        line1084("small images 16", lv, 0);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)by_size[32]);
        line1084("large images 32", lv, 0);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)by_size[32]);
        line1084("small images 32", lv, 0);
        SendMessageW(lv, WM_SETFONT, (WPARAM)arial, TRUE);
        line1084("WM_SETFONT Arial -20", lv, 0);
        SendMessageW(lv, LVM_SETICONSPACING, 0, MAKELPARAM(100, 90));
        line1084("LVM_SETICONSPACING 100 x 90", lv, 0);
        SendMessageW(lv, LVM_SETICONSPACING, 0, (LPARAM)-1);
        line1084("LVM_SETICONSPACING -1", lv, 0);
        SetWindowTheme(lv, L"Explorer", 0);
        line1084("SetWindowTheme Explorer", lv, 0);
        SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
        line1084("WM_SETFONT Segoe UI -12", lv, 0);
        SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | (v ? LVS_SMALLICON : LVS_ICON));
        line1084("the other icon view", lv, 0);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, 0);
        line1084("large images none", lv, 0);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, 0);
        line1084("small images none", lv, 0);
        DestroyWindow(lv);
    }
    DeleteObject(arial);
}

/* lv1084b: when the large icons' spacing (and with it the line) is
 * taken from the large images: lists made in each view, then image
 * lists set, changed and taken away and the view changed (by the style
 * or, `setview`, by LVM_SETVIEW), one line a step. With `origins1186`
 * (lv1186) LVM_GETORIGIN and the bar's position too: after the step,
 * at the top and after the line. */
static int origins1186;

static void origin1186(HWND lv, const char *what) {
    POINT o = {-99, -99};
    int got = (int)SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&o);
    printf(" %s %d,%d,%d pos %d", what, got, (int)o.x, (int)o.y, pos1084(lv, SB_VERT));
}

static void step1084(HWND lv, const char *step, HIMAGELIST *by_size, int setview) {
    static const DWORD styles[] = {LVS_ICON, LVS_SMALLICON, LVS_LIST, LVS_REPORT};
    static const DWORD views[] = {LV_VIEW_ICON, LV_VIEW_SMALLICON, LV_VIEW_LIST, LV_VIEW_DETAILS};
    static const char *const names[] = {"icon", "small", "list", "report"};
    int n = atoi(step + 1);
    switch (step[0]) {
    case 'L':
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)by_size[n]);
        break;
    case 'S':
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)by_size[n]);
        break;
    case 'X':
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_STATE, (LPARAM)by_size[n]);
        break;
    case 'F':
        SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
        break;
    case 'R':
        SendMessageW(lv, LVM_SETICONSPACING, 0, (LPARAM)-1);
        break;
    case 'A':
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        break;
    case 'V':
        for (int i = 0; i < 4; i++)
            if (!strcmp(step + 1, names[i])) {
                if (setview)
                    SendMessageW(lv, LVM_SETVIEW, views[i], 0);
                else
                    SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | styles[i]);
            }
        break;
    }
    spin(10);
    DWORD large = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, FALSE, 0);
    DWORD view = GetWindowLongW(lv, GWL_STYLE) & LVS_TYPEMASK;
    printf("  %s: %s large %u x %u", step, names[view == LVS_ICON ? 0 : view == LVS_SMALLICON ? 1 : view == LVS_LIST ? 2 : 3], LOWORD(large), HIWORD(large));
    if (view == LVS_ICON || view == LVS_SMALLICON) {
        SCROLLINFO si = {sizeof si, SIF_ALL};
        if (origins1186)
            origin1186(lv, "origin");
        SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
        if (origins1186)
            origin1186(lv, "top");
        SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
        GetScrollInfo(lv, SB_VERT, &si);
        printf(" SB_VERT 0..%d line %d", si.nMax, si.nPos);
        if (origins1186)
            origin1186(lv, "at");
        SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
        if (origins1186)
            origin1186(lv, "back");
    }
    printf("\n");
}

static void lv1084b(void) {
    static const char *const runs[] = {
        /* (lv1186's own, after lv1084b's seven.) */
        "Vicon X16 Vsmall S32 Vicon",
        "Vicon Vsmall S16 Vicon",
        "Vicon Vsmall A S16 Vicon Vsmall",
        "Vicon Vsmall F S16 S32 S0 Vicon",
        "Vsmall Vicon Vsmall S16 A Vicon",
        "Vicon L32 Vsmall S16 L16 A F Vicon",
        "Vlist Vsmall S16 A Vicon",
        "Vreport Vsmall A S16 S32 Vicon",
        "Vsmall L32 Vicon Vsmall L16 Vicon L0 Vsmall Vicon",
        "Vicon L32 L0 L16 L48 Vsmall L16 Vicon Vsmall L0 Vicon",
        "Vlist L32 Vicon Vlist L16 Vsmall Vicon",
        "Vreport L32 Vsmall Vicon Vreport L16 Vicon",
        "Vsmall L32 R L16 Vicon Vsmall L48 R L0 R",
        "Vicon L32 Vsmall L16 F A S16 Vicon",
        "Vsmall L32 F A S16 S32 Vlist Vsmall Vreport Vicon",
    };
    int count = origins1186 ? (int)(sizeof runs / sizeof runs[0]) : 7;
    HIMAGELIST by_size[49];
    memset(by_size, 0, sizeof by_size);
    by_size[16] = images(16);
    by_size[32] = images(32);
    by_size[48] = images(48);
    for (int setview = 0; setview < 2; setview++)
        for (int r = 0; r < count; r++) {
            char run[128];
            /* (lv1084b's seven are the array's last.) */
            strcpy(run, runs[origins1186 ? (r + 8) % 15 : r + 8]);
            printf("lv1084b %s: %s\n", setview ? "LVM_SETVIEW" : "style", run);
            char *step = strtok(run, " ");
            static const DWORD styles[] = {LVS_ICON, LVS_SMALLICON, LVS_LIST, LVS_REPORT};
            DWORD style = styles[step[1] == 'i' ? 0 : step[1] == 's' ? 1 : step[1] == 'l' ? 2 : 3];
            HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | style, 10, 10, 150, 120, top, 0, GetModuleHandleW(0), 0);
            fill1084(lv, 30);
            for (; step; step = strtok(0, " "))
                step1084(lv, step, by_size, setview);
            DestroyWindow(lv);
        }
}

/* lv1125 (#1125): what WM_SETTINGCHANGE does to the large icons'
 * spacing. Lists made in each view, then a step a line: image lists
 * (L large, S small, X state, of the size named, 0 for none), views (V
 * by the style, M by LVM_SETVIEW), fonts (F Segoe UI 9, Fa Arial -20, F0
 * none), check boxes (C1, C0), the Explorer theme (E, E0), a spacing set
 * (P 60 x 40, R -1), WM_THEMECHANGED (H), WM_SYSCOLORCHANGE (Y), the
 * system's icon metrics changed without a broadcast (G1 spacing 90 x
 * 100, G2 the title font Arial -20, G0 as they were) and
 * WM_SETTINGCHANGE (T of nothing named, Ti SPI_SETICONTITLELOGFONT, Tw
 * SPI_SETDESKWALLPAPER, Tn SPI_SETNONCLIENTMETRICS, Tx
 * SPI_SETICONMETRICS, Th SPI_ICONHORIZONTALSPACING, Ts
 * SPI_ICONVERTICALSPACING, Tc "ImmersiveColorSet"). */
static ICONMETRICSW metrics1125;
static int parts1124;
static int parts1205;
static int parts1201;
static int parts1187;
static int parts1219;
static int parts1236;
static HIMAGELIST given1201;

/* (lv1219: item 0's LVIR_SELECTBOUNDS; what LVM_HITTEST finds across
 * the middle of its bounds, from 20 left of them to 4 right; and where
 * WM_PRINTCLIENT puts ink in its row: the columns of the client, from
 * the bounds' left to their right and 4, with at least 12 pixels that
 * are not the window's colour between the bounds' top and bottom (the
 * images are black squares, the check boxes' edges 13 high; a label's
 * letters are lower).) */
static void parts_of1219(HWND lv) {
    RECT b, s;
    rect_of(lv, 0, LVIR_BOUNDS, &b);
    rect_of(lv, 0, LVIR_SELECTBOUNDS, &s);
    printf("  select %ld %ld %ld %ld\n", s.left, s.top, s.right, s.bottom);
    hits_across(lv, (b.top + b.bottom) / 2, b.left - 20, b.right + 4);
    RECT cr;
    GetClientRect(lv, &cr);
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = cr.right;
    bi.bmiHeader.biHeight = -cr.bottom;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits = 0;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    RECT all = {0, 0, cr.right, cr.bottom};
    FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
    SendMessageW(lv, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
    GdiFlush();
    COLORREF window = GetSysColor(COLOR_WINDOW);
    DWORD back = (GetRValue(window) << 16) | (GetGValue(window) << 8) | GetBValue(window);
    printf("  ink:");
    int from = -1;
    for (int x = b.left < 0 ? 0 : b.left; x <= b.right + 4 && x <= cr.right; x++) {
        int count = 0;
        for (int y = b.top < 0 ? 0 : b.top; x < cr.right && y < b.bottom && y < cr.bottom; y++)
            count += (bits[y * cr.right + x] & 0xFFFFFF) != back;
        int inked = count >= 12;
        if (inked && from < 0)
            from = x;
        if (!inked && from >= 0) {
            printf(" %d-%d", from, x - 1);
            from = -1;
        }
    }
    printf("\n");
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
}

/* (lv1249: item 0's texts the t steps give it; after each step its text,
 * GetTextExtentPoint32 of it in the list's font, LVM_GETSTRINGWIDTH,
 * where TextOut at x 0 of it in that font puts ink (the first and last
 * column, black on white in a DIB as the list is printed), item 0's
 * selection and focus and whether the list has the keyboard focus.) */
static int parts1249;
static const WCHAR *const texts1249[] = {L"", L"W", L"iiii", L"Item 0 wide WW", L"A longer label of item 0", L"Mm"};

static void text1249(HWND lv, HFONT font) {
    WCHAR text[64];
    LVITEMW item;
    memset(&item, 0, sizeof item);
    item.pszText = text;
    item.cchTextMax = 64;
    text[0] = 0;
    SendMessageW(lv, LVM_GETITEMTEXTW, 0, (LPARAM)&item);
    int length = lstrlenW(text);
    HDC dc = CreateCompatibleDC(0);
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 400;
    bi.bmiHeader.biHeight = -40;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits = 0;
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    HGDIOBJ old_font = SelectObject(dc, font ? font : GetStockObject(SYSTEM_FONT));
    RECT all = {0, 0, 400, 40};
    FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
    SIZE extent = {0, 0};
    GetTextExtentPoint32W(dc, text, length, &extent);
    SetTextColor(dc, RGB(0, 0, 0));
    SetBkMode(dc, TRANSPARENT);
    TextOutW(dc, 100, 4, text, length);
    GdiFlush();
    int first = -1, last = -1;
    for (int x = 0; x < 400; x++)
        for (int y = 0; y < 40; y++)
            if ((bits[y * 400 + x] & 0xFFFFFF) != 0xFFFFFF) {
                if (first < 0)
                    first = x - 100;
                last = x - 100;
                break;
            }
    SelectObject(dc, old_font);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    int string = (int)SendMessageW(lv, LVM_GETSTRINGWIDTHW, 0, (LPARAM)text);
    UINT state = (UINT)SendMessageW(lv, LVM_GETITEMSTATE, 0, LVIS_SELECTED | LVIS_FOCUSED);
    printf("  text '%ls' extent %ld string %d own ink %d-%d item %s%s focus %d\n", text, extent.cx, string, first, last, state & LVIS_SELECTED ? "s" : "", state & LVIS_FOCUSED ? "f" : "", GetFocus() == lv);
}

/* lv1237: the parent's WM_NOTIFY from the list, a line each (not
 * NM_CUSTOMDRAW, LVN_HOTTRACK, NM_HOVER, LVN_GETINFOTIP, which come as
 * the pointer rests); with Z1 it refuses an LVN_ITEMCHANGING of the
 * state image index. */
static int parts1237;
static int refuse1237;
static int listening1237;
/* (lv1243: the round's on; which LVN_ITEMCHANGING the parent refuses
 * (`refused1243`); an LVS_OWNERDATA list's texts given.) */
static int round1243, refuse1243;
static int refused1243(NMLISTVIEW *n);
/* (lv1524: the round's on; the window holding the list; the parent's
 * answer to LVN_DELETEALLITEMS.) */
static int round1524, answer1524;
static HWND host1524;
/* (lv1541: the parent answers LVN_MARQUEEBEGIN with 1.) */
static int refuse1541;
static void told1524(NMHDR *h);
/* (lv1525: the round's on; the parent's answer to code -189; the last
 * notification's address.) */
static int round1525;
static LRESULT answer1525;
static ULONG_PTR prev1525;
static HWND top1525;

static LRESULT CALLBACK parent1237(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (round1524 && listening1237 && hwnd == host1524 && (msg == WM_DESTROY || msg == WM_NCDESTROY))
        printf("    parent %s\n", msg == WM_DESTROY ? "WM_DESTROY" : "WM_NCDESTROY");
    if (msg == WM_NOTIFY && round1524 && listening1237) {
        int code = (int)((NMHDR *)lparam)->code;
        if (code == LVN_INSERTITEM || code == LVN_DELETEITEM || code == LVN_DELETEALLITEMS) {
            told1524((NMHDR *)lparam);
            return code == LVN_DELETEALLITEMS ? answer1524 : 0;
        }
    }
    if (msg == WM_NOTIFY && round1243 && ((NMHDR *)lparam)->code == LVN_GETDISPINFOW) {
        NMLVDISPINFOW *d = (NMLVDISPINFOW *)lparam;
        if (d->item.mask & LVIF_TEXT)
            wsprintfW(d->item.pszText, L"Item %d", d->item.iItem);
        return 0;
    }
    if (msg == WM_NOTIFY && round1243 && (((NMHDR *)lparam)->code == LVN_ODCACHEHINT || ((NMHDR *)lparam)->code == LVN_GETDISPINFOA))
        return 0;
    if (msg == WM_NOTIFY && listening1237) {
        NMHDR *h = (NMHDR *)lparam;
        int code = (int)h->code;
        if (code == NM_CUSTOMDRAW || code == LVN_HOTTRACK || code == NM_HOVER || code == LVN_GETINFOTIPW || code == LVN_GETINFOTIPA)
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        if (round1525) {
            ULONG_PTR was = prev1525;
            prev1525 = (ULONG_PTR)lparam;
            if (code == -189) {
                const DWORD *raw = (const DWORD *)lparam;
                const DWORD *after = (const DWORD *)(h + 1);
                printf("    raw from the header:");
                for (int k = 0; k < 40; k++)
                    printf(" %lx", raw[k]);
                printf("\n    code -189 (header %d bytes) hwndFrom %s idFrom %Id %ld bytes after the last notification; the header's last DWORD %lx\n    after the header:", (int)sizeof(NMHDR), h->hwndFrom == top1525 ? "the list" : "another", (LONG_PTR)h->idFrom, (long)((LONG_PTR)lparam - (LONG_PTR)was), raw[sizeof(NMHDR) / 4 - 1]);
                for (int k = 0; k < 24; k++)
                    printf(" %lx", after[k]);
                printf("\n    answers %Id\n", (LONG_PTR)answer1525);
                return answer1525;
            }
        }
        if (round1243 && code == LVN_ODSTATECHANGED) {
            NMLVODSTATECHANGE *o = (NMLVODSTATECHANGE *)lparam;
            printf("    LVN_ODSTATECHANGED from %d to %d new %x old %x\n", o->iFrom, o->iTo, o->uNewState, o->uOldState);
            return 0;
        }
        if (round1243 && (code == LVN_ITEMCHANGING || code == LVN_ITEMCHANGED)) {
            NMLISTVIEW *n = (NMLISTVIEW *)lparam;
            int refused = code == LVN_ITEMCHANGING && refused1243(n);
            printf("    %s item %d sub %d changed %x new %x old %x at %ld,%ld param %Id%s\n", code == LVN_ITEMCHANGING ? "LVN_ITEMCHANGING" : "LVN_ITEMCHANGED", n->iItem, n->iSubItem, n->uChanged, n->uNewState, n->uOldState, n->ptAction.x, n->ptAction.y, n->lParam, refused ? " refused" : "");
            return refused;
        }
        if (code == LVN_ITEMCHANGING || code == LVN_ITEMCHANGED) {
            NMLISTVIEW *n = (NMLISTVIEW *)lparam;
            int refused = code == LVN_ITEMCHANGING && refuse1237 && (n->uChanged & LVIF_STATE) && ((n->uNewState ^ n->uOldState) & LVIS_STATEIMAGEMASK);
            printf("    %s item %d changed %x new %x old %x%s\n", code == LVN_ITEMCHANGING ? "LVN_ITEMCHANGING" : "LVN_ITEMCHANGED", n->iItem, n->uChanged, n->uNewState, n->uOldState, refused ? " refused" : "");
            return refused;
        }
        if (code == NM_CLICK || code == NM_DBLCLK || code == LVN_ITEMACTIVATE || code == NM_RCLICK) {
            NMITEMACTIVATE *a = (NMITEMACTIVATE *)lparam;
            printf("    %s item %d sub %d at %ld,%ld keys %x\n", code == NM_CLICK ? "NM_CLICK" : code == NM_DBLCLK ? "NM_DBLCLK" : code == NM_RCLICK ? "NM_RCLICK" : "LVN_ITEMACTIVATE", a->iItem, a->iSubItem, a->ptAction.x, a->ptAction.y, a->uKeyFlags);
            return 0;
        }
        if (code == LVN_KEYDOWN) {
            printf("    LVN_KEYDOWN %x\n", ((NMLVKEYDOWN *)lparam)->wVKey);
            return 0;
        }
        if (code == LVN_BEGINDRAG) {
            printf("    LVN_BEGINDRAG item %d\n", ((NMLISTVIEW *)lparam)->iItem);
            return 0;
        }
        printf("    %s\n", code == NM_SETFOCUS ? "NM_SETFOCUS" : code == NM_KILLFOCUS ? "NM_KILLFOCUS" : code == NM_RELEASEDCAPTURE ? "NM_RELEASEDCAPTURE" : code == LVN_MARQUEEBEGIN ? "LVN_MARQUEEBEGIN" : "another");
        if (code != NM_SETFOCUS && code != NM_KILLFOCUS && code != NM_RELEASEDCAPTURE && code != LVN_MARQUEEBEGIN)
            printf("    (code %d)\n", code);
        /* (lv1243: what follows the NMHDR of a code not known, as
         * DWORDs.) */
        if (round1243 && code != NM_SETFOCUS && code != NM_KILLFOCUS && code != NM_RELEASEDCAPTURE && code != LVN_MARQUEEBEGIN) {
            const DWORD *after = (const DWORD *)(h + 1);
            printf("    (after the header:");
            for (int k = 0; k < 12; k++)
                printf(" %lx", after[k]);
            printf(")\n");
        }
        if (code == LVN_MARQUEEBEGIN && refuse1541)
            return 1;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

/* (lv1237: where item 0's part with hit flag `flag` is: the row of its
 * bounds with the widest run of that flag, and the run's middle.) */
static int part_of1237(HWND lv, UINT flag, POINT *at) {
    RECT b;
    rect_of(lv, 0, LVIR_BOUNDS, &b);
    int best = 0;
    for (int y = b.top; y < b.bottom; y++) {
        int from = -1;
        for (int x = b.left - 20; x <= b.right + 5; x++) {
            LVHITTESTINFO h;
            memset(&h, 0, sizeof h);
            h.pt.x = x;
            h.pt.y = y;
            int item = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
            int in = item == 0 && (h.flags & LVHT_ONITEM) == flag && x >= 0;
            if (in && from < 0)
                from = x;
            if (!in && from >= 0) {
                if (x - from > best) {
                    best = x - from;
                    at->x = (from + x - 1) / 2;
                    at->y = y;
                }
                from = -1;
            }
        }
    }
    return best > 0;
}

static void input1237(DWORD *flags, int count, WORD vk) {
    INPUT in[8];
    memset(in, 0, sizeof in);
    for (int i = 0; i < count; i++) {
        in[i].type = vk ? INPUT_KEYBOARD : INPUT_MOUSE;
        if (vk) {
            in[i].ki.wVk = flags[i] & 0x10000 ? VK_CONTROL : vk;
            in[i].ki.dwFlags = flags[i] & 0xFFFF;
        } else {
            in[i].mi.dwFlags = flags[i];
        }
    }
    SendInput(count, in, sizeof in[0]);
}

/* A B (click) or D (double click) step: on item 0's state image (s),
 * image (i) or label (l), or at the client's x in the middle of item 0's
 * bounds (a number). A W step: Space (Wc Ctrl+Space). A real click
 * (SendInput) each, then the double-click time waited out. */
static void click1237(HWND lv, const char *step) {
    POINT at = {0, 0};
    if (step[0] == 'W') {
        DWORD plain[] = {0, KEYEVENTF_KEYUP};
        DWORD ctrl[] = {0x10000, 0, KEYEVENTF_KEYUP, 0x10000 | KEYEVENTF_KEYUP};
        /* (The list's the keyboard focus first, unheard.) */
        SetFocus(lv);
        spin(20);
        printf("  %s: %s, focus at %d\n", step, step[1] == 'c' ? "Ctrl+Space" : "Space", GetFocus() == lv);
        listening1237 = 1;
        if (step[1] == 'c')
            input1237(ctrl, 4, VK_SPACE);
        else
            input1237(plain, 2, VK_SPACE);
        spin(200);
        listening1237 = 0;
        return;
    }
    if (step[1] >= '0' && step[1] <= '9') {
        RECT b;
        rect_of(lv, 0, LVIR_BOUNDS, &b);
        at.x = atoi(step + 1);
        at.y = (b.top + b.bottom) / 2;
    } else {
        UINT flag = step[1] == 's' ? LVHT_ONITEMSTATEICON : step[1] == 'i' ? LVHT_ONITEMICON : LVHT_ONITEMLABEL;
        if (!part_of1237(lv, flag, &at)) {
            printf("  %s: no such part\n", step);
            return;
        }
    }
    LVHITTESTINFO h;
    memset(&h, 0, sizeof h);
    h.pt = at;
    int item = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
    printf("  %s: at %ld,%ld hit %d/%x\n", step, at.x, at.y, item, h.flags);
    POINT screen = at;
    ClientToScreen(lv, &screen);
    SetCursorPos(screen.x, screen.y);
    spin(30);
    DWORD clicks[] = {MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    listening1237 = 1;
    input1237(clicks, step[0] == 'D' ? 4 : 2, 0);
    spin(GetDoubleClickTime() + 150);
    listening1237 = 0;
    /* (Away from the list, so that a tooltip or hover does not stay.) */
    SetCursorPos(5, 5);
    spin(20);
}

/* (lv1201: whether `list` still is an image list, and its images' size;
 * the handle of a destroyed list may fault.) */
static void alive1201(const char *what, HIMAGELIST list) {
    int cx = -1, cy = -1, count = -1;
    BOOL sized = FALSE;
    __try {
        sized = ImageList_GetIconSize(list, &cx, &cy);
        count = ImageList_GetImageCount(list);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf(" %s faults", what);
        return;
    }
    if (sized)
        printf(" %s %d x %d of %d", what, cx, cy, count);
    else
        printf(" %s no list (count %d)", what, count);
}

static void system1125(const char *what) {
    ICONMETRICSW im;
    memset(&im, 0, sizeof im);
    im.cbSize = sizeof im;
    SystemParametersInfoW(SPI_GETICONMETRICS, sizeof im, &im, 0);
    printf("  system %s: SM_CXICONSPACING %d SM_CYICONSPACING %d SM_CXICON %d SM_CYICON %d SM_CXSMICON %d, icon metrics %d x %d wrap %d font '%ls' %ld\n", what, GetSystemMetrics(SM_CXICONSPACING), GetSystemMetrics(SM_CYICONSPACING), GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON), GetSystemMetrics(SM_CXSMICON), im.iHorzSpacing, im.iVertSpacing, im.iTitleWrap, im.lfFont.lfFaceName, im.lfFont.lfHeight);
}

/* A G step: the system's icon metrics set, no window told (G1 a
 * spacing of 90 x 100, G2 the title font Arial -20, G0 as they were). */
static void system1201(const char *step) {
    int n = atoi(step + 1);
    ICONMETRICSW im = metrics1125;
    if (n == 1) {
        im.iHorzSpacing = 90;
        im.iVertSpacing = 100;
    } else if (n == 2) {
        im.lfFont.lfHeight = -20;
        lstrcpyW(im.lfFont.lfFaceName, L"Arial");
    } else if (n == 3) {
        /* (lv1201: G3 a spacing under the icons, G4 the two
         * spacings by their own actions, G5 no wrapping.) */
        im.iHorzSpacing = 10;
        im.iVertSpacing = 20;
    } else if (n == 5) {
        im.iTitleWrap = 0;
    }
    if (n == 4) {
        BOOL h = SystemParametersInfoW(SPI_ICONHORIZONTALSPACING, 90, 0, 0);
        BOOL v = SystemParametersInfoW(SPI_ICONVERTICALSPACING, 100, 0, 0);
        int gh = -1, gv = -1;
        SystemParametersInfoW(SPI_ICONHORIZONTALSPACING, 0, &gh, 0);
        SystemParametersInfoW(SPI_ICONVERTICALSPACING, 0, &gv, 0);
        printf("  system by the spacings' actions: answers %d %d, then %d x %d\n", h, v, gh, gv);
    } else {
        BOOL set = SystemParametersInfoW(SPI_SETICONMETRICS, sizeof im, &im, 0);
        if (parts1201 && !set)
            printf("  system not set: error %lu\n", GetLastError());
    }
    if (parts1201) {
        LOGFONTW lf;
        memset(&lf, 0, sizeof lf);
        SystemParametersInfoW(SPI_GETICONTITLELOGFONT, sizeof lf, &lf, 0);
        system1125(step);
        printf("  system title font after %s: '%ls' %ld\n", step, lf.lfFaceName, lf.lfHeight);
    }
}

/* (lv1298: while set, the parent prints each NM_CUSTOMDRAW and asks for
 * every item's and the paint's post-paint stage.) */
static int cd1298;
/* (lv1318: while set, the parent asks for each subitem's stages too, and
 * each subitem's post-paint stage.) */
static int sub1318;
/* (lv1308's round: its o steps move item 4; else o is lv1298's.) */
static int round1308;

/* (lv1329: r0 the parent changes nothing; r1 sets clrText and clrTextBk
 * at every item's prepaint and answers CDRF_NEWFONT; r2 at subitem 1's
 * prepaint only; r3 gives CLR_DEFAULT back at the item's prepaint, r4
 * CLR_NONE; r5 sets them at subitem 0's prepaint only; r6 sets only
 * clrTextBk at the item's prepaint; r7 sets both at the item's prepaint
 * and answers no CDRF_NEWFONT; r8 sets both at the control's prepaint.
 * The mode stays for the runs's paints; ext1329 prints more of the
 * structure.) */
static int mode1329, ext1329;

static DWORD colours1329(NMLVCUSTOMDRAW *cd, int mode) {
    if (mode == 3 || mode == 4) {
        cd->clrText = cd->clrTextBk = mode == 3 ? CLR_DEFAULT : CLR_NONE;
        return CDRF_NEWFONT;
    }
    cd->clrTextBk = RGB(0xe0, 0xe0, 0x60);
    if (mode != 6)
        cd->clrText = RGB(0xc0, 0x20, 0x10);
    return mode == 7 ? CDRF_DODEFAULT : CDRF_NEWFONT;
}

static LRESULT CALLBACK parent1298(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_NOTIFY && (cd1298 || mode1329) && ((NMHDR *)lparam)->code == NM_CUSTOMDRAW) {
        NMLVCUSTOMDRAW *cd = (NMLVCUSTOMDRAW *)lparam;
        NMCUSTOMDRAW *n = &cd->nmcd;
        if (cd1298) {
            printf("    cd stage %x item %d state %x rc %ld %ld %ld %ld text %06x textbk %06x sub %d", (UINT)n->dwDrawStage, (int)n->dwItemSpec, n->uItemState, n->rc.left, n->rc.top, n->rc.right, n->rc.bottom, (UINT)cd->clrText, (UINT)cd->clrTextBk, cd->iSubItem);
            if (ext1329)
                printf(" face %06x effect %d phase %d part %d state %d align %u type %u rctext %ld %ld %ld %ld", (UINT)cd->clrFace, cd->iIconEffect, cd->iIconPhase, cd->iPartId, cd->iStateId, cd->uAlign, (UINT)cd->dwItemType, cd->rcText.left, cd->rcText.top, cd->rcText.right, cd->rcText.bottom);
            printf("\n");
        }
        int subs = sub1318 || mode1329 == 2 || mode1329 == 5;
        if (n->dwDrawStage == CDDS_PREPAINT)
            return CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT | (mode1329 == 8 ? colours1329(cd, 8) : 0);
        if (n->dwDrawStage == CDDS_ITEMPREPAINT) {
            DWORD r = CDRF_NOTIFYPOSTPAINT | (subs ? CDRF_NOTIFYSUBITEMDRAW : 0);
            if (mode1329 == 1 || mode1329 == 3 || mode1329 == 4 || mode1329 == 6 || mode1329 == 7)
                r |= colours1329(cd, mode1329);
            return r;
        }
        if (n->dwDrawStage == (CDDS_ITEMPREPAINT | CDDS_SUBITEM)) {
            DWORD r = CDRF_NOTIFYPOSTPAINT;
            if ((mode1329 == 2 && cd->iSubItem == 1) || (mode1329 == 5 && cd->iSubItem == 0))
                r |= colours1329(cd, mode1329);
            return r;
        }
        return CDRF_DODEFAULT;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

/* (lv1298: images of 16 and 32 whose pixel at column x, row y of image
 * i is RGB(0x20 + 0x40 i, 8 y + 4, 8 x + 4) (32: 4 y + 2, 4 x + 2).) */
static void gradient1298(HWND lv) {
    static HIMAGELIST lists[2];
    for (int k = 0; k < 2 && !lists[1]; k++) {
        int size = k ? 32 : 16, step = k ? 4 : 8;
        lists[k] = ImageList_Create(size, size, ILC_COLOR32, 3, 1);
        HDC screen = GetDC(0);
        HDC mem = CreateCompatibleDC(screen);
        for (int i = 0; i < 3; i++) {
            HBITMAP bmp = CreateCompatibleBitmap(screen, size, size);
            HGDIOBJ was = SelectObject(mem, bmp);
            for (int y = 0; y < size; y++)
                for (int x = 0; x < size; x++)
                    SetPixelV(mem, x, y, RGB(0x20 + 0x40 * i, step * y + step / 2, step * x + step / 2));
            SelectObject(mem, was);
            ImageList_Add(lists[k], bmp, 0);
            DeleteObject(bmp);
        }
        DeleteDC(mem);
        ReleaseDC(0, screen);
    }
    SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)lists[0]);
    SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)lists[1]);
}

/* (lv1271's spacings of P1..P9, cx and cy.) */
static const int spacings1271[10][2] = {{60, 40}, {50, 50}, {59, 59}, {70, 60}, {90, 90}, {100, 40}, {45, 80}, {80, 30}, {43, 43}, {120, 120}};

static void step1125(HWND lv, const char *step, HIMAGELIST *by_size) {
    static const DWORD styles[] = {LVS_ICON, LVS_SMALLICON, LVS_LIST, LVS_REPORT};
    static const DWORD views[] = {LV_VIEW_ICON, LV_VIEW_SMALLICON, LV_VIEW_LIST, LV_VIEW_DETAILS};
    static const char *const names[] = {"icon", "small", "list", "report"};
    static HFONT arial, others[9];
    if (!arial) {
        arial = CreateFontW(-20, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Arial");
        /* (lv1205's: Ft, Fc, Fs, Fr, Fb, Fm, Fv, Fg, Fn.) */
        others[0] = CreateFontW(-11, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Tahoma");
        others[1] = CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Courier New");
        others[2] = CreateFontW(-20, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Segoe UI");
        others[3] = CreateFontW(-24, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Times New Roman");
        others[4] = CreateFontW(-12, 0, 0, 0, FW_BOLD, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Segoe UI");
        others[5] = CreateFontW(-11, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"MS Sans Serif");
        others[6] = CreateFontW(-13, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Verdana");
        others[7] = CreateFontW(-15, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Georgia");
        others[8] = CreateFontW(-13, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Consolas");
    }
    int n = atoi(step + 1);
    switch (step[0]) {
    case 'L': SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)by_size[n]); break;
    case 'S': SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)by_size[n]); break;
    /* (A list of its own each time: LVS_EX_CHECKBOXES destroys the
     * state list it takes the place of, LVS_SHAREIMAGELISTS or not.) */
    case 'X': {
        HIMAGELIST list = n ? images(n) : 0;
        HIMAGELIST old = (HIMAGELIST)SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_STATE, (LPARAM)list);
        if (parts1201) {
            printf("  %s answers %s\n", step, !old ? "none" : old == given1201 ? "the list given before" : "another list");
            if (list)
                given1201 = list;
        }
        break;
    }
    case 'F': {
        static const char letters[] = "tcsrbmvgn";
        const char *which = step[1] ? strchr(letters, step[1]) : 0;
        SendMessageW(lv, WM_SETFONT, (WPARAM)(step[1] == '0' ? 0 : step[1] == 'a' ? arial : which ? others[which - letters] : segoe), TRUE);
        break;
    }
    case 'C': SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, n ? LVS_EX_CHECKBOXES : 0); break;
    /* (lv1219: item 0's state image index.) */
    case 'I': {
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.stateMask = LVIS_STATEIMAGEMASK;
        item.state = INDEXTOSTATEIMAGEMASK(n);
        SendMessageW(lv, LVM_SETITEMSTATE, 0, (LPARAM)&item);
        break;
    }
    /* (lv1237: clicks, Space, the parent refusing, a column, the
     * selection.) */
    case 'B':
    case 'D':
    case 'W': click1237(lv, step); break;
    case 'Z': refuse1237 = n; break;
    /* (lv1237b: what LVM_HITTEST finds on each row of item 0's bounds,
     * and a column down the middle of its state image's room.) */
    case 'g': {
        RECT b, ic;
        rect_of(lv, 0, LVIR_BOUNDS, &b);
        rect_of(lv, 0, LVIR_ICON, &ic);
        printf("  g: bounds %ld %ld %ld %ld icon %ld %ld %ld %ld\n", b.left, b.top, b.right, b.bottom, ic.left, ic.top, ic.right, ic.bottom);
        for (int y = b.top; y < b.bottom; y++)
            hits_across(lv, y, b.left - 4, b.right + 2);
        break;
    }
    /* (lv1245: where WM_PRINTCLIENT puts ink on each row of item 0's
     * bounds: its label rectangle, then the runs of pixels that are not
     * the window's colour, from the bounds' left to their right and 2.) */
    case 'k': {
        RECT b, lb, cr;
        rect_of(lv, 0, LVIR_BOUNDS, &b);
        rect_of(lv, 0, LVIR_LABEL, &lb);
        printf("  k: label %ld %ld %ld %ld\n", lb.left, lb.top, lb.right, lb.bottom);
        GetClientRect(lv, &cr);
        BITMAPINFO bi;
        memset(&bi, 0, sizeof bi);
        bi.bmiHeader.biSize = sizeof bi.bmiHeader;
        bi.bmiHeader.biWidth = cr.right;
        bi.bmiHeader.biHeight = -cr.bottom;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        DWORD *bits = 0;
        HDC dc = CreateCompatibleDC(0);
        HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
        HGDIOBJ old = SelectObject(dc, bmp);
        RECT all = {0, 0, cr.right, cr.bottom};
        FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
        SendMessageW(lv, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
        GdiFlush();
        COLORREF window = GetSysColor(COLOR_WINDOW);
        DWORD back = (GetRValue(window) << 16) | (GetGValue(window) << 8) | GetBValue(window);
        for (int y = b.top < 0 ? 0 : b.top; y < b.bottom && y < cr.bottom; y++) {
            printf("  ink at y %d:", y);
            int from = -1;
            for (int x = b.left < 0 ? 0 : b.left; x <= b.right + 2 && x <= cr.right; x++) {
                int inked = x < cr.right && (bits[y * cr.right + x] & 0xFFFFFF) != back;
                if (inked && from < 0)
                    from = x;
                if (!inked && from >= 0) {
                    printf(" %d-%d", from, x - 1);
                    from = -1;
                }
            }
            printf("\n");
        }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        break;
    }
    case 'O': {
        LVCOLUMNW c;
        memset(&c, 0, sizeof c);
        c.mask = LVCF_WIDTH | LVCF_TEXT;
        c.cx = 100;
        c.pszText = L"Name";
        SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
        break;
    }
    case 'A': {
        /* (A0 nothing selected or focused; A1 items 1 and 2 selected,
         * 2 focused.) */
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        SendMessageW(lv, LVM_SETITEMSTATE, (WPARAM)-1, (LPARAM)&item);
        if (n) {
            item.state = LVIS_SELECTED;
            item.stateMask = LVIS_SELECTED;
            SendMessageW(lv, LVM_SETITEMSTATE, 1, (LPARAM)&item);
            item.state = item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
            SendMessageW(lv, LVM_SETITEMSTATE, 2, (LPARAM)&item);
        }
        break;
    }
    case 'E':
        if (step[1] == '0')
            SetWindowTheme(lv, 0, 0);
        else
            SetWindowTheme(lv, L"Explorer", 0);
        break;
    /* (lv1271: P1..P9 other spacings, `spacings1271`.) */
    case 'P': SendMessageW(lv, LVM_SETICONSPACING, 0, n ? MAKELPARAM(spacings1271[n][0], spacings1271[n][1]) : MAKELPARAM(60, 40)); break;
    /* (lv1308: o moves item 4 with LVM_SETITEMPOSITION32 to 3,4, -20,300,
     * 100,50, 64,2 or 21,150; a is LVM_ARRANGE(LVA_DEFAULT); z0 takes
     * LVS_AUTOARRANGE away and z1 gives it back. Other rounds: lv1298's
     * o1, `gradient1298`.) */
    case 'o': {
        if (!round1308) {
            gradient1298(lv);
            break;
        }
        static const POINT to[] = {{0, 0}, {3, 4}, {-20, 300}, {100, 50}, {64, 2}, {21, 150}};
        POINT p = to[n];
        SendMessageW(lv, LVM_SETITEMPOSITION32, 4, (LPARAM)&p);
        break;
    }
    case 'a': SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0); break;
    case 'z': SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_AUTOARRANGE) | (n ? LVS_AUTOARRANGE : 0)); break;
    case 'R':
    case 'Q':
    case 'K':
    case 'J':
    case 'U':
    case 'N': {
        /* (lv1187: -1 spelled several ways; in a 32-bit program R, Q
         * and U's low half are the same number.) */
        LPARAM asked = step[0] == 'R' ? (LPARAM)-1
            : step[0] == 'Q' ? (LPARAM)MAKELPARAM(-1, -1)
            : step[0] == 'K' ? (LPARAM)MAKELPARAM(60, -1)
            : step[0] == 'J' ? (LPARAM)MAKELPARAM(-1, 40)
            : step[0] == 'N' ? (LPARAM)MAKELPARAM(-1, 0)
            : (LPARAM)(~(ULONG_PTR)0xFFFFFFFF | MAKELPARAM(60, 40));
        DWORD answer = (DWORD)SendMessageW(lv, LVM_SETICONSPACING, 0, asked);
        if (parts1187)
            printf("  %s answers %u x %u\n", step, LOWORD(answer), HIWORD(answer));
        break;
    }
    /* (lv1245: a label of item 0's that breaks.) */
    case 'n': {
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.pszText = L"A longer label of item 0";
        SendMessageW(lv, LVM_SETITEMTEXTW, 0, (LPARAM)&item);
        break;
    }
    /* (lv1249: item 0's text t0..t5 (`texts1249`); x1 item 0 selected,
     * x2 selected and focused, x0 neither; f1 the list the keyboard
     * focus, f0 the top window; w1 LVS_EX_FULLROWSELECT, w0 none.) */
    case 't': {
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.pszText = (WCHAR *)texts1249[n];
        SendMessageW(lv, LVM_SETITEMTEXTW, 0, (LPARAM)&item);
        break;
    }
    /* (lv1299: what measures a list view's column again. i0 inserts
     * "Iz" at the end, i1 "A much longer label than its column" at the
     * end, i2 that at index 0; i3 deletes item 0, i4 the last item, i5
     * all; i6 LVM_SETITEMW (LVIF_TEXT) item 0 "A longer label of item
     * 0"; i7 LVM_SETITEMTEXTW the last item "Iz"; i8 LVM_REDRAWITEMS of
     * all and UpdateWindow; i9 LVM_UPDATE 0; i10 the window 180 x 120;
     * i11 LVM_SETCOLUMNWIDTH 0, 60; i12 LVSCW_AUTOSIZE; i13
     * LVSCW_AUTOSIZE_USEHEADER; i14 LVM_SETITEMTEXTW item 0 "Iz". The
     * column width steps print their answer.) */
    case 'i': {
        LVITEMW it;
        memset(&it, 0, sizeof it);
        int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
        switch (n) {
        case 0:
        case 1:
        case 2:
            it.mask = LVIF_TEXT | LVIF_IMAGE;
            it.iItem = n == 2 ? 0 : count;
            it.pszText = n == 0 ? L"Iz" : L"A much longer label than its column";
            printf("  %s inserts at %d\n", step, (int)SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it));
            break;
        case 3: SendMessageW(lv, LVM_DELETEITEM, 0, 0); break;
        case 4: SendMessageW(lv, LVM_DELETEITEM, count - 1, 0); break;
        case 5: SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0); break;
        case 6:
            it.mask = LVIF_TEXT;
            it.pszText = L"A longer label of item 0";
            SendMessageW(lv, LVM_SETITEMW, 0, (LPARAM)&it);
            break;
        case 7:
        case 14:
            it.pszText = L"Iz";
            SendMessageW(lv, LVM_SETITEMTEXTW, n == 7 ? count - 1 : 0, (LPARAM)&it);
            break;
        case 8: SendMessageW(lv, LVM_REDRAWITEMS, 0, count - 1); UpdateWindow(lv); break;
        case 9: SendMessageW(lv, LVM_UPDATE, 0, 0); break;
        case 10: SetWindowPos(lv, 0, 0, 0, 180, 120, SWP_NOMOVE | SWP_NOZORDER); break;
        case 11:
        case 12:
        case 13:
            printf("  %s answers %d\n", step, (int)SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, n == 11 ? 60 : n == 12 ? LVSCW_AUTOSIZE : LVSCW_AUTOSIZE_USEHEADER));
            break;
        }
        break;
    }
    case 'x': {
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        item.state = n == 1 ? LVIS_SELECTED : n == 2 ? LVIS_SELECTED | LVIS_FOCUSED : n == 3 ? LVIS_FOCUSED : 0;
        SendMessageW(lv, LVM_SETITEMSTATE, 0, (LPARAM)&item);
        break;
    }
    /* (lv1263: x3 item 0 focused, not selected; y1 LVS_SHOWSELALWAYS, y0
     * none; u1 WM_UPDATEUISTATE UIS_SET UISF_HIDEFOCUS to the list, u0
     * UIS_CLEAR; p the colour of each pixel of each row of item 0's
     * bounds, runs of one colour, as WM_PRINTCLIENT draws it (ps: on the
     * screen after RedrawWindow).) */
    case 'y': SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_SHOWSELALWAYS) | (n ? LVS_SHOWSELALWAYS : 0)); InvalidateRect(lv, 0, TRUE); break;
    /* (lv1284: b1 LVM_SETBKCOLOR 204080 (RGB 0x20, 0x40, 0x80), b0
     * CLR_DEFAULT; m1 small and normal image lists of 16 and 32 whose
     * three images are all 133557 (RGB 0x13, 0x35, 0x57).) */
    case 'b': SendMessageW(lv, LVM_SETBKCOLOR, 0, n ? (LPARAM)RGB(0x20, 0x40, 0x80) : (LPARAM)CLR_DEFAULT); InvalidateRect(lv, 0, TRUE); break;
    case 'm': {
        static HIMAGELIST coloured[2];
        for (int k = 0; k < 2 && !coloured[1]; k++) {
            int size = k ? 32 : 16;
            coloured[k] = ImageList_Create(size, size, ILC_COLOR32, 3, 1);
            HDC screen = GetDC(0);
            HDC mem = CreateCompatibleDC(screen);
            HBRUSH brush = CreateSolidBrush(RGB(0x13, 0x35, 0x57));
            RECT all = {0, 0, size, size};
            for (int i = 0; i < 3; i++) {
                HBITMAP bmp = CreateCompatibleBitmap(screen, size, size);
                HGDIOBJ was = SelectObject(mem, bmp);
                FillRect(mem, &all, brush);
                SelectObject(mem, was);
                ImageList_Add(coloured[k], bmp, 0);
                DeleteObject(bmp);
            }
            DeleteObject(brush);
            DeleteDC(mem);
            ReleaseDC(0, screen);
        }
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)coloured[0]);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)coloured[1]);
        break;
    }
    case 'u': SendMessageW(lv, WM_UPDATEUISTATE, MAKEWPARAM(n ? UIS_SET : UIS_CLEAR, UISF_HIDEFOCUS), 0); break;
    /* (lv1298: h0 LVM_SETTEXTBKCOLOR CLR_NONE, h1 204080 (b1's), h2
     * 408020 (RGB 0x40, 0x80, 0x20), h3 CLR_DEFAULT, then what
     * LVM_GETTEXTBKCOLOR answers; o1 `gradient1298`'s images; c one
     * RedrawWindow's NM_CUSTOMDRAW notifications; q (qs on the screen)
     * the colour runs of the client's rows 0..99, x 0..129.) */
    case 'h': {
        static const COLORREF colours[] = {CLR_NONE, RGB(0x20, 0x40, 0x80), RGB(0x40, 0x80, 0x20), CLR_DEFAULT};
        UINT before = (UINT)SendMessageW(lv, LVM_GETTEXTBKCOLOR, 0, 0);
        SendMessageW(lv, LVM_SETTEXTBKCOLOR, 0, (LPARAM)colours[n]);
        InvalidateRect(lv, 0, TRUE);
        printf("  %s answers %08x before %08x\n", step, (UINT)SendMessageW(lv, LVM_GETTEXTBKCOLOR, 0, 0), before);
        break;
    }
    /* (lv1318: d1 a second column of 24, "Sub" its subitem texts; e1
     * the parent asks for each subitem's stages in c too; v1
     * WM_UPDATEUISTATE UIS_SET UISF_HIDEACCEL to the list, v0 UIS_CLEAR;
     * c prints the list's WM_QUERYUISTATE.) */
    case 'd': {
        LVCOLUMNW c;
        memset(&c, 0, sizeof c);
        c.mask = LVCF_WIDTH | LVCF_TEXT | LVCF_SUBITEM;
        c.cx = 24;
        c.iSubItem = 1;
        c.pszText = L"Size";
        SendMessageW(lv, LVM_INSERTCOLUMNW, 1, (LPARAM)&c);
        int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
        for (int i = 0; i < count; i++) {
            LVITEMW it;
            memset(&it, 0, sizeof it);
            it.iSubItem = 1;
            it.pszText = L"Sub";
            SendMessageW(lv, LVM_SETITEMTEXTW, i, (LPARAM)&it);
        }
        break;
    }
    /* (lv1329: r0..r8 the parent's colours (see `colours1329`); l0
     * LVM_SETTEXTCOLOR CLR_DEFAULT, l1 RGB(0x10, 0x60, 0xc0); j for
     * items 0 and 1, their label's and subitem 1's cell: the cell, its
     * pixel at the left and at the right end, and its four commonest
     * colours with their counts, as WM_PRINTCLIENT draws it.) */
    case 'r': mode1329 = n; ext1329 = 1; InvalidateRect(lv, 0, TRUE); break;
    case 'l':
        SendMessageW(lv, LVM_SETTEXTCOLOR, 0, n ? (LPARAM)RGB(0x10, 0x60, 0xc0) : (LPARAM)CLR_DEFAULT);
        InvalidateRect(lv, 0, TRUE);
        printf("  %s answers %08x\n", step, (UINT)SendMessageW(lv, LVM_GETTEXTCOLOR, 0, 0));
        break;
    case 'j': {
        RECT cr;
        GetClientRect(lv, &cr);
        BITMAPINFO bi;
        memset(&bi, 0, sizeof bi);
        bi.bmiHeader.biSize = sizeof bi.bmiHeader;
        bi.bmiHeader.biWidth = cr.right;
        bi.bmiHeader.biHeight = -cr.bottom;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        DWORD *bits = 0;
        HDC dc = CreateCompatibleDC(0);
        HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
        HGDIOBJ old = SelectObject(dc, bmp);
        RECT all = {0, 0, cr.right, cr.bottom};
        FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
        SendMessageW(lv, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
        GdiFlush();
        for (int i = 0; i < 2; i++)
            for (int col = 0; col < 2; col++) {
                RECT r;
                if (col == 0)
                    rect_of(lv, i, LVIR_LABEL, &r);
                else {
                    r.top = col;
                    r.left = LVIR_BOUNDS;
                    SendMessageW(lv, LVM_GETSUBITEMRECT, i, (LPARAM)&r);
                }
                DWORD seen[24];
                int counts[24], kinds = 0;
                for (int y = r.top; y < r.bottom && y < cr.bottom; y++)
                    for (int x = r.left; x < r.right && x < cr.right; x++) {
                        DWORD c = bits[y * cr.right + x] & 0xFFFFFF;
                        int k = 0;
                        while (k < kinds && seen[k] != c)
                            k++;
                        if (k == kinds && kinds < 24) {
                            seen[k] = c;
                            counts[k] = 0;
                            kinds++;
                        }
                        if (k < kinds)
                            counts[k]++;
                    }
                printf("  j item %d col %d cell %ld %ld %ld %ld left %06x right %06x top:", i, col, r.left, r.top, r.right, r.bottom, (UINT)(bits[(r.top + 2) * cr.right + r.left + 1] & 0xFFFFFF), (UINT)(bits[(r.top + 2) * cr.right + r.right - 2] & 0xFFFFFF));
                for (int t = 0; t < 4; t++) {
                    int best = -1;
                    for (int k = 0; k < kinds; k++)
                        if (counts[k] > 0 && (best < 0 || counts[k] > counts[best]))
                            best = k;
                    if (best < 0)
                        break;
                    printf(" %06x:%d", (UINT)seen[best], counts[best]);
                    counts[best] = 0;
                }
                printf("\n");
            }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        break;
    }
    case 'e': sub1318 = n; break;
    case 'v': SendMessageW(lv, WM_UPDATEUISTATE, MAKEWPARAM(n ? UIS_SET : UIS_CLEAR, UISF_HIDEACCEL), 0); break;
    case 'c':
        printf("  c: paint uistate %u\n", (UINT)SendMessageW(lv, WM_QUERYUISTATE, 0, 0));
        cd1298 = 1;
        RedrawWindow(lv, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW);
        cd1298 = 0;
        break;
    case 'q': {
        RECT cr;
        GetClientRect(lv, &cr);
        BITMAPINFO bi;
        memset(&bi, 0, sizeof bi);
        bi.bmiHeader.biSize = sizeof bi.bmiHeader;
        bi.bmiHeader.biWidth = cr.right;
        bi.bmiHeader.biHeight = -cr.bottom;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        DWORD *bits = 0;
        HDC dc = CreateCompatibleDC(0);
        HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
        HGDIOBJ old = SelectObject(dc, bmp);
        RECT all = {0, 0, cr.right, cr.bottom};
        FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
        if (step[1] == 's') {
            RedrawWindow(lv, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW);
            spin(50);
            HDC screen = GetDC(lv);
            BitBlt(dc, 0, 0, cr.right, cr.bottom, screen, 0, 0, SRCCOPY);
            ReleaseDC(lv, screen);
        } else
            SendMessageW(lv, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
        GdiFlush();
        printf("  q: client %ld %ld textbk %08x bk %08x\n", cr.right, cr.bottom, (UINT)SendMessageW(lv, LVM_GETTEXTBKCOLOR, 0, 0), (UINT)SendMessageW(lv, LVM_GETBKCOLOR, 0, 0));
        int x1 = cr.right < 130 ? cr.right - 1 : 129;
        for (int y = 0; y < cr.bottom && y < 100; y++) {
            printf("  q at y %d:", y);
            int from = 0;
            for (int x = 1; x <= x1 + 1; x++)
                if (x > x1 || (bits[y * cr.right + x] & 0xFFFFFF) != (bits[y * cr.right + from] & 0xFFFFFF)) {
                    printf(" %d-%d=%06x", from, x - 1, (UINT)(bits[y * cr.right + from] & 0xFFFFFF));
                    from = x;
                }
            printf("\n");
        }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        break;
    }
    case 'p': {
        RECT b, lb, cr;
        rect_of(lv, 0, LVIR_BOUNDS, &b);
        rect_of(lv, 0, LVIR_LABEL, &lb);
        UINT state = (UINT)SendMessageW(lv, LVM_GETITEMSTATE, 0, LVIS_SELECTED | LVIS_FOCUSED);
        printf("  p: bounds %ld %ld %ld %ld label %ld %ld %ld %ld item %s%s focus %d uistate %u window %06x highlight %06x\n", b.left, b.top, b.right, b.bottom, lb.left, lb.top, lb.right, lb.bottom, state & LVIS_SELECTED ? "s" : "", state & LVIS_FOCUSED ? "f" : "", GetFocus() == lv, (UINT)SendMessageW(lv, WM_QUERYUISTATE, 0, 0), (UINT)GetSysColor(COLOR_WINDOW), (UINT)GetSysColor(COLOR_HIGHLIGHT));
        GetClientRect(lv, &cr);
        BITMAPINFO bi;
        memset(&bi, 0, sizeof bi);
        bi.bmiHeader.biSize = sizeof bi.bmiHeader;
        bi.bmiHeader.biWidth = cr.right;
        bi.bmiHeader.biHeight = -cr.bottom;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        DWORD *bits = 0;
        HDC dc = CreateCompatibleDC(0);
        HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
        HGDIOBJ old = SelectObject(dc, bmp);
        RECT all = {0, 0, cr.right, cr.bottom};
        FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
        /* (ps: the screen's pixels after a real WM_PAINT instead.) */
        if (step[1] == 's') {
            RedrawWindow(lv, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW);
            spin(50);
            HDC screen = GetDC(lv);
            BitBlt(dc, 0, 0, cr.right, cr.bottom, screen, 0, 0, SRCCOPY);
            ReleaseDC(lv, screen);
        } else
            SendMessageW(lv, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
        GdiFlush();
        int x0 = b.left < 0 ? 0 : b.left, x1 = b.right + 2 < cr.right ? b.right + 2 : cr.right - 1;
        for (int y = b.top < 0 ? 0 : b.top; y < b.bottom && y < cr.bottom; y++) {
            printf("  colour at y %d:", y);
            int from = x0;
            for (int x = x0 + 1; x <= x1 + 1; x++)
                if (x > x1 || (bits[y * cr.right + x] & 0xFFFFFF) != (bits[y * cr.right + from] & 0xFFFFFF)) {
                    printf(" %d-%d=%06x", from, x - 1, (UINT)(bits[y * cr.right + from] & 0xFFFFFF));
                    from = x;
                }
            printf("\n");
        }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        break;
    }
    /* (lv1286: sWPP: W = n / 100 the list's window at 10 + (W & 1), 10 +
     * (W >> 1) for W 0..3, W 4 scrolling by one pixel down, 5 right by 1, 6 by 2; P = n % 100 item 0
     * at the point of `where` below, 99 leaves it; z0 first, the list
     * being auto-arranged. The client's origin on the screen, the view's
     * origin and rectangle printed.) */
    case 's': {
        static const POINT where[] = {{2, 2}, {3, 2}, {2, 3}, {3, 3}, {100, 50}, {101, 50}, {100, 51}, {101, 51}, {22, 2}, {23, 2}, {21, 3}, {20, 2}};
        int w = n / 100, pos = n % 100;
        if (w < 4)
            SetWindowPos(lv, 0, 10 + (w & 1), 10 + ((w >> 1) & 1), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        else
            SendMessageW(lv, LVM_SCROLL, w == 5 ? 1 : w == 6 ? 2 : 0, w == 4 ? 1 : 0);
        if (pos < (int)(sizeof where / sizeof where[0])) {
            POINT pt = where[pos];
            SendMessageW(lv, LVM_SETITEMPOSITION32, 0, (LPARAM)&pt);
        }
        spin(30);
        POINT o = {0, 0}, org = {0, 0};
        RECT vr;
        ClientToScreen(lv, &o);
        SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&org);
        SendMessageW(lv, LVM_GETVIEWRECT, 0, (LPARAM)&vr);
        printf("  client origin on the screen %ld %ld view origin %ld %ld view rect %ld %ld %ld %ld\n", o.x, o.y, org.x, org.y, vr.left, vr.top, vr.right, vr.bottom);
        break;
    }
    case 'f': SetFocus(n ? lv : top); break;
    case 'w': SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_FULLROWSELECT, n ? LVS_EX_FULLROWSELECT : 0); break;
    case 'H': SendMessageW(lv, WM_THEMECHANGED, 0, 0); break;
    case 'Y': SendMessageW(lv, WM_SYSCOLORCHANGE, 0, 0); break;
    case 'G':
        system1201(step);
        break;
    case 'T':
        switch (step[1]) {
        case 'i': SendMessageW(lv, WM_SETTINGCHANGE, SPI_SETICONTITLELOGFONT, 0); break;
        case 'w': SendMessageW(lv, WM_SETTINGCHANGE, SPI_SETDESKWALLPAPER, 0); break;
        case 'n': SendMessageW(lv, WM_SETTINGCHANGE, SPI_SETNONCLIENTMETRICS, 0); break;
        case 'x': SendMessageW(lv, WM_SETTINGCHANGE, SPI_SETICONMETRICS, 0); break;
        case 'h': SendMessageW(lv, WM_SETTINGCHANGE, SPI_ICONHORIZONTALSPACING, 0); break;
        case 's': SendMessageW(lv, WM_SETTINGCHANGE, SPI_ICONVERTICALSPACING, 0); break;
        case 'c': SendMessageW(lv, WM_SETTINGCHANGE, 0, (LPARAM)L"ImmersiveColorSet"); break;
        default: SendMessageW(lv, WM_SETTINGCHANGE, 0, 0); break;
        }
        break;
    case 'V':
    case 'M':
        for (int i = 0; i < 4; i++)
            if (!strcmp(step + 1, names[i])) {
                if (step[0] == 'M')
                    SendMessageW(lv, LVM_SETVIEW, views[i], 0);
                else
                    SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | styles[i]);
            }
        break;
    }
    spin(10);
    DWORD large = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, FALSE, 0);
    DWORD small = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, TRUE, 0);
    DWORD view = GetWindowLongW(lv, GWL_STYLE) & LVS_TYPEMASK;
    HFONT used = (HFONT)SendMessageW(lv, WM_GETFONT, 0, 0);
    TEXTMETRICW tm;
    memset(&tm, 0, sizeof tm);
    HDC dc = GetDC(lv);
    HGDIOBJ old = SelectObject(dc, used ? used : GetStockObject(SYSTEM_FONT));
    GetTextMetricsW(dc, &tm);
    /* (lv1205: a "0", and the letters' average as dialogs take it.) */
    SIZE zero = {0, 0}, letters = {0, 0};
    GetTextExtentPoint32W(dc, L"0", 1, &zero);
    GetTextExtentPoint32W(dc, L"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz", 52, &letters);
    SelectObject(dc, old);
    ReleaseDC(lv, dc);
    printf("  %s: %s large %u x %u small %u x %u font %ld at", step, names[view == LVS_ICON ? 0 : view == LVS_SMALLICON ? 1 : view == LVS_LIST ? 2 : 3], LOWORD(large), HIWORD(large), LOWORD(small), HIWORD(small), tm.tmHeight);
    for (int i = 0; i < 5; i++) {
        POINT p = {0, 0};
        SendMessageW(lv, LVM_GETITEMPOSITION, i, (LPARAM)&p);
        printf(" %ld,%ld", p.x, p.y);
    }
    RECT b;
    rect_of(lv, 0, LVIR_BOUNDS, &b);
    printf(" bounds %ld %ld %ld %ld", b.left, b.top, b.right, b.bottom);
    /* (lv1124 only, so that the earlier rounds' lines stay as kept.) */
    if (parts1124) {
        rect_of(lv, 0, LVIR_ICON, &b);
        printf(" icon %ld %ld %ld %ld", b.left, b.top, b.right, b.bottom);
        rect_of(lv, 0, LVIR_LABEL, &b);
        printf(" label %ld %ld %ld %ld", b.left, b.top, b.right, b.bottom);
    }
    if (parts1205)
        printf(" ave %ld zero %ld letters %ld max %ld column %d", tm.tmAveCharWidth, zero.cx, (letters.cx / 26 + 1) / 2, tm.tmMaxCharWidth, view == LVS_REPORT ? -1 : (int)SendMessageW(lv, LVM_GETCOLUMNWIDTH, 0, 0));
    if (view == LVS_ICON || view == LVS_SMALLICON) {
        SCROLLINFO si = {sizeof si, SIF_ALL};
        SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
        SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
        GetScrollInfo(lv, SB_VERT, &si);
        printf(" SB_VERT 0..%d line %d", si.nMax, si.nPos);
        SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    }
    /* (lv1201 only: the state list the list answers, and the one the
     * program gave last.) */
    if (parts1201) {
        HIMAGELIST state = (HIMAGELIST)SendMessageW(lv, LVM_GETIMAGELIST, LVSIL_STATE, 0);
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.mask = LVIF_STATE;
        item.stateMask = LVIS_STATEIMAGEMASK;
        SendMessageW(lv, LVM_GETITEMW, 0, (LPARAM)&item);
        printf(" boxes %d state image %u state list %s", (int)(SendMessageW(lv, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0) & LVS_EX_CHECKBOXES) != 0, item.state >> 12, !state ? "none" : state == given1201 ? "given" : "another");
        if (state && state != given1201)
            alive1201("of", state);
        if (given1201)
            alive1201("given", given1201);
    }
    printf("\n");
    if (parts1219)
        parts_of1219(lv);
    /* (lv1236: item 0's LVM_GETSUBITEMRECT of column 0, its bounds, icon
     * and label.) */
    if (parts1236) {
        RECT r[3];
        static const int codes[] = {LVIR_BOUNDS, LVIR_ICON, LVIR_LABEL};
        for (int k = 0; k < 3; k++) {
            memset(&r[k], 0, sizeof r[k]);
            r[k].left = codes[k];
            r[k].top = 0;
            if (!SendMessageW(lv, LVM_GETSUBITEMRECT, 0, (LPARAM)&r[k]))
                r[k].left = r[k].top = r[k].right = r[k].bottom = -7777;
        }
        printf("  sub0 bounds %ld %ld %ld %ld icon %ld %ld %ld %ld label %ld %ld %ld %ld\n", r[0].left, r[0].top, r[0].right, r[0].bottom, r[1].left, r[1].top, r[1].right, r[1].bottom, r[2].left, r[2].top, r[2].right, r[2].bottom);
    }
    if (parts1249)
        text1249(lv, used);
    /* (lv1237: items 0 to 2's state image index and selection, "s"
     * selected, "f" focused; and the row's hit tests after a change of
     * the list.) */
    if (parts1237) {
        printf("  items:");
        for (int i = 0; i < 3; i++) {
            UINT st = (UINT)SendMessageW(lv, LVM_GETITEMSTATE, i, LVIS_STATEIMAGEMASK | LVIS_SELECTED | LVIS_FOCUSED);
            printf(" %d:%u%s%s", i, st >> 12, st & LVIS_SELECTED ? "s" : "", st & LVIS_FOCUSED ? "f" : "");
        }
        printf(" boxes %d\n", (int)(SendMessageW(lv, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0) & LVS_EX_CHECKBOXES) != 0);
        if (!strchr("BDWZA", step[0])) {
            RECT b;
            rect_of(lv, 0, LVIR_BOUNDS, &b);
            hits_across(lv, (b.top + b.bottom) / 2, b.left - 20, b.right + 4);
        }
    }
}

static void run1125(const char *text, HIMAGELIST *by_size) {
    static const DWORD styles[] = {LVS_ICON, LVS_SMALLICON, LVS_LIST, LVS_REPORT};
    char run[256];
    strcpy(run, text);
    printf("lv1125: %s\n", run);
    given1201 = 0;
    refuse1237 = 0;
    mode1329 = ext1329 = 0;
    char *step = strtok(run, " ");
    /* (lv1201: G steps before the view's are done before the list is
     * made.) */
    for (; step && step[0] == 'G'; step = strtok(0, " "))
        system1201(step);
    DWORD style = styles[step[1] == 'i' ? 0 : step[1] == 's' ? 1 : step[1] == 'l' ? 2 : 3];
    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | style, 10, 10, 150, 120, top, 0, GetModuleHandleW(0), 0);
    fill1084(lv, 30);
    for (; step; step = strtok(0, " "))
        step1125(lv, step, by_size);
    DestroyWindow(lv);
}

static void lv1125(const char *const *runs, int count, const char *whole) {
    HIMAGELIST by_size[49];
    memset(by_size, 0, sizeof by_size);
    by_size[16] = images(16);
    by_size[24] = images(24);
    by_size[32] = images(32);
    by_size[48] = images(48);
    memset(&metrics1125, 0, sizeof metrics1125);
    metrics1125.cbSize = sizeof metrics1125;
    SystemParametersInfoW(SPI_GETICONMETRICS, sizeof metrics1125, &metrics1125, 0);
    system1125("as found");
    SystemParametersInfoW(SPI_SETICONMETRICS, sizeof metrics1125, &metrics1125, 0);
    system1125("set to the same");
    for (int r = 0; r < count; r++)
        run1125(runs[r], by_size);
    /* Each start of `whole`, then WM_SETTINGCHANGE. */
    if (whole) {
        char sofar[256] = "";
        char all[256];
        strcpy(all, whole);
        int from = 0;
        for (;;) {
            char *space = strchr(all + from, ' ');
            if (space)
                *space = 0;
            if (from)
                strcat(sofar, " ");
            strcat(sofar, all + from);
            if (from) {
                char run[256];
                sprintf(run, "%s T", sofar);
                run1125(run, by_size);
            }
            if (!space)
                break;
            from = (int)(space - all) + 1;
        }
    }
    SystemParametersInfoW(SPI_SETICONMETRICS, sizeof metrics1125, &metrics1125, 0);
    system1125("at the end");
}

static const char *const runs1125[] = {
    "Vsmall T", "Vsmall E T", "Vsmall L16 T", "Vsmall L24 T", "Vsmall L32 T", "Vsmall L48 T",
    "Vsmall S16 T", "Vsmall S16 S0 T", "Vsmall S32 T", "Vsmall S16 L16 T", "Vsmall S16 L32 T", "Vsmall S32 L16 T", "Vsmall S16 S0 L32 T",
    "Vsmall X16 T", "Vsmall X16 X0 T", "Vsmall C1 T", "Vsmall C1 C0 T", "Vsmall L16 X16 T", "Vsmall L16 C1 T",
    "Vsmall L16 Vlist Vsmall T", "Vsmall L16 Mreport Msmall T",
    "Vicon T", "Vicon L16 T", "Vicon L32 T Vsmall T Vicon T", "Vicon S16 T", "Vicon S16 L32 T", "Vicon L32 L0 T", "Vicon P T", "Vicon L32 P T R T", "Vicon P Vsmall Vicon T",
    "Vlist T", "Vlist L16 T", "Vlist S16 T", "Vlist S16 L32 T", "Vreport L32 T", "Vreport S16 L32 T",
    "Vsmall L16 Ti", "Vsmall L16 Tw", "Vsmall L16 Tn", "Vsmall L16 Tx", "Vsmall L16 Th", "Vsmall L16 Ts", "Vsmall L16 Tc", "Vsmall L16 H", "Vsmall L16 Y",
    "Vicon L32 Ti", "Vicon L32 Tw", "Vicon L32 Tn", "Vicon L32 Tx", "Vicon L32 Th", "Vicon L32 Ts",
    "Vsmall L16 F T", "Vsmall L16 Fa T", "Vsmall L16 Fa F0 T", "Vsmall L16 Fa Ti", "Vicon L32 Fa T", "Vicon Fa T",
    "Vsmall L16 T T Vicon T Vsmall T", "Vsmall L16 T L32 T L0 T", "Vsmall L16 T Vlist Vsmall",
    "Vsmall G1 T G0 T", "Vsmall G2 T G0 T", "Vsmall L16 G1 T G0 T", "Vsmall L16 G2 T G0 T", "Vsmall L32 G1 T G0 T", "Vsmall L32 G2 T G0 T",
    "Vicon G1 T G0 T", "Vicon G2 T G0 T", "Vicon L32 G1 T G0 T", "Vicon L32 G2 T G0 T", "Vicon L16 G1 Tx G0 Tx", "Vicon L16 G2 Ti G0 Ti",
    "Vicon G1 Vsmall Vicon G0", "Vicon L32 G1 L16 G0", "Vsmall L16 Fa G1 T G0 T",
};

static const char *const runs1125b[] = {
    "Vsmall X16 Vlist", "Vsmall X16 Vlist Vsmall T", "Vsmall X16 X0 Vlist Vsmall T", "Vsmall C1 Vlist Vsmall", "Vsmall C1 C0 Vlist Vsmall T", "Vsmall X16 Mlist T",
    "Vsmall S16 X32 T", "Vsmall S32 X16 T", "Vsmall S16 C1 T", "Vsmall X32 T", "Vsmall X16 C1 T", "Vsmall X32 C1 C0 T", "Vsmall C1 X16 T", "Vsmall X16 X32 X0 T", "Vsmall S16 X32 Vlist", "Vsmall S16 X32 T Vlist",
    "Vicon X16 T", "Vicon C1 T", "Vicon L32 C1 T", "Vicon L16 X32 T", "Vicon X32 L16", "Vicon X32 Vsmall", "Vicon X32 Vsmall Vicon", "Vicon L16 X32 Vsmall Vicon",
    "Vlist X16 T", "Vreport X16 T", "Vreport C1 T", "Vreport S16 X32 T",
    "Vsmall S16 Ti", "Vsmall S16 Tw", "Vsmall S16 Tn", "Vsmall S16 Tx", "Vsmall S16 Th", "Vsmall S16 Ts", "Vsmall S16 Tc", "Vsmall S16 H", "Vsmall S16 Y",
    "Vsmall X16 Ti", "Vsmall X16 Tn", "Vsmall X16 Tx", "Vsmall X16 Tw",
    "Vsmall S16 F T", "Vsmall S16 F Ti", "Vsmall S16 F Tn", "Vsmall S16 F", "Vsmall S16 T F0", "Vsmall S16 F0", "Vsmall X16 F0", "Vsmall S16 E", "Vsmall S16 E H",
    "Vsmall S16 T S0 T", "Vsmall S16 T S32", "Vsmall S16 T Vicon Vsmall", "Vsmall S16 T L32", "Vsmall X16 T X0 T", "Vsmall X16 T Vlist Vsmall T", "Vsmall X16 S16",
    "Vsmall S16 P T", "Vsmall S16 P R", "Vsmall S16 L32 P R", "Vsmall P R", "Vsmall X16 P R", "Vicon L32 L0 P R", "Vicon P R", "Vsmall S16 P Vlist R", "Vicon L32 P Vsmall R", "Vicon L32 P Vsmall Vicon R",
    "Vsmall G1 Ti G0 T", "Vsmall G1 Tw G0 T", "Vsmall G1 Tn G0 T", "Vsmall G1 Tx G0 T", "Vsmall G1 Th G0 T", "Vsmall G1 Ts G0 T", "Vsmall G1 Tc G0 T", "Vsmall G1 H G0 T", "Vsmall G1 Y G0 T",
    "Vsmall F G1 Ti G0 T", "Vsmall F G1 Tn G0 T", "Vsmall F G1 Tx G0 T", "Vsmall F G1 T G0 T", "Vsmall G1 S16 G0 T", "Vsmall G1 F G0 T", "Vsmall G1 P R G0 T",
    "Vicon L32 X16 T", "Vicon L16 C1 Vsmall Vicon", "Vsmall S16 X32 Vlist Vsmall", "Vicon X16 Vsmall S32 Vicon", "Vicon L32 X48", "Vicon X48 L32", "Vicon L16 X32 P R", "Vsmall S16 X32 P R",
};

/* lv1124 (#1124, and #1187's first point): the small images' room after
 * the small list is taken away (LVM_SETIMAGELIST of none), in each view
 * and over changes of view, fonts and the theme; and when version 6
 * measures LVM_GETITEMSPACING(TRUE) of a list in large icons. lv1125's
 * steps and lines, with item 0's LVIR_ICON and LVIR_LABEL after the
 * bounds. */
static const char *const runs1124[] = {
    "Vsmall S16 S0 S16", "Vsmall S32 S0 T", "Vsmall S32 S0 S16 S0", "Vsmall S16 S0 Vlist Vsmall", "Vsmall S16 S0 Vicon Vsmall", "Vsmall S16 S0 Mlist Msmall",
    "Vsmall S16 S0 F", "Vsmall S16 S0 Fa", "Vsmall S16 S0 Ti", "Vsmall S16 S0 E", "Vsmall E S16 S0 E0", "Vsmall S16 S0 C1", "Vsmall S16 S0 X16", "Vsmall S16 S0 H", "Vsmall S16 S0 P R",
    "Vlist S16 S0 T", "Vlist S16 S0 Vsmall", "Vlist S32 S0", "Vlist S16 S0 F", "Vreport S16 S0 T", "Vreport S16 S0 Vsmall", "Vreport S32 S0 F", "Vsmall S16 Vlist S0", "Vsmall S16 Vlist S0 Vsmall", "Vsmall S16 Vreport S0 Vsmall",
    "Vicon S16 S0 Vsmall", "Vicon S16 Vsmall", "Vicon S16 S0 T", "Vicon S32 T", "Vicon S32 F", "Vicon S32 L16 F", "Vicon S16 Vsmall Vicon S0", "Vicon S16 Vsmall Vicon S32 F", "Vsmall S16 Vicon S0 Vsmall", "Vsmall S16 Vicon S0 T F Vlist",
    "Vicon L32 F", "Vicon F L32 T", "Vicon F L32 Ti", "Vicon F L32 Tn", "Vicon F L32 Tx", "Vicon L32 F0", "Vicon L32 H", "Vicon L32 Y", "Vicon L32 E", "Vicon L32 E H", "Vicon L32 P", "Vicon L32 R",
    "Vicon L32 C1 C0", "Vicon L32 C0", "Vicon X32 X0", "Vicon L32 X16 X0", "Vicon L32 S16", "Vicon L32 L16", "Vicon L32 L0 F", "Vicon L16 L32 F", "Vicon L32 Mreport Micon", "Vicon L32 Vicon", "Vicon L32 Micon",
    "Vsmall S16 Vicon L32 F", "Vsmall S16 L32 Vicon", "Vsmall S32 L16 Vicon T", "Vsmall X16 Vicon", "Vsmall C1 Vicon", "Vsmall S16 Vicon Fa Vsmall",
};

/* lv1205 (#1205, both versions): what #1124 left. lv1124's lines with
 * the font's average character width and LVM_GETCOLUMNWIDTH after them
 * (fonts Ft Tahoma -11, Fc Courier New -16, Fs Segoe UI -20, Fr Times
 * New Roman -24, Fb Segoe UI bold -12, Fm MS Sans Serif -11, Fv Verdana
 * -13, Fg Georgia -15 and Fn Consolas -13 too; the width of a "0", the
 * letters' average and the widest character; no column in report view,
 * where version 5 answers what it finds for a list with no columns): the
 * small spacing after a change of view in other
 * fonts; which WM_SETTINGCHANGE measures the small icons' rows; a report
 * with the Explorer theme; state images and check boxes in the small
 * spacing over small images and changes of view; version 5's column
 * after list and report views and the size of its check boxes; a list
 * view's column and row in version 6. */
static const char *const runs1205[] = {
    "Vsmall S16 Vicon Fa Vsmall", "Vsmall Vicon Fa Vsmall", "Vsmall Fa Vicon Vsmall", "Vsmall Fa Vlist Vsmall", "Vsmall S16 Fa Vlist Vsmall",
    "Vsmall Fa S16", "Vsmall Fa S16 F S32", "Vsmall Ft Vlist Vsmall", "Vsmall Fc Vlist Vsmall", "Vsmall Fs Vicon Vsmall", "Vsmall Fr Vicon Vsmall",
    "Vsmall S32 Vicon Fa Vsmall", "Vsmall Fa Vicon F Vsmall", "Vicon Fa Vsmall", "Vicon Fa Vsmall Vicon", "Vlist Fa Vsmall", "Vreport Fa Vsmall",
    "Vsmall Fa Mlist Msmall", "Vsmall Fa Vlist", "Vsmall Fa X16 Vlist Vsmall", "Vsmall Fa Vreport", "Vsmall Fa Vlist Vsmall F Vlist Vsmall",
    "Vsmall Fc S16", "Vsmall Ft S16", "Vlist Fa S16", "Vlist Fc", "Vsmall F Vlist Vsmall", "Vsmall Vicon Fa F0 Vsmall", "Vsmall Fa", "Vsmall Fa T",
    "Vsmall E Ti", "Vsmall E Tn", "Vsmall E Tx", "Vsmall E Tw", "Vsmall E Th", "Vsmall S16 E Tn", "Vsmall S16 E Tx", "Vsmall F E Tn", "Vsmall F E T",
    "Vsmall S16 S0 Vlist Vsmall E S16", "Vsmall S16 S0 E S16", "Vsmall S16 Vlist Vsmall E S16", "Vsmall S16 S0 Vlist Vsmall E S32",
    "Vsmall S32 S0 Vlist Vsmall S32", "Vsmall S16 S0 Vlist Vsmall E S16 S0 S16", "Vreport E", "Vreport E T", "Vreport E F", "Vreport E S16",
    "Vreport E S32", "Vsmall E Vreport", "Vsmall E T Vreport", "Vsmall E T Mreport", "Vsmall E Mreport Msmall", "Vsmall E S32 Mreport",
    "Vreport E Vsmall", "Vsmall Mreport", "Vsmall S16 Mreport", "Vsmall E T Vlist", "Vsmall X16 X0 S16", "Vsmall X16 S16 S0", "Vsmall X16 S0",
    "Vsmall S16 X16 S32", "Vsmall C1 S16", "Vsmall C1 C0 S16", "Vsmall X16 Vlist Vsmall X0", "Vsmall X16 Vlist Vsmall X0 S16",
    "Vsmall X16 Vlist Vsmall X32", "Vsmall X16 Vlist Vsmall X32 S16", "Vsmall X16 Vreport", "Vsmall X16 Vreport Vsmall", "Vsmall X16 Mreport Msmall",
    "Vsmall X16 Vicon Vsmall", "Vreport X16 S16", "Vlist X16 S16", "Vlist X16 Vsmall", "Vreport X16 Vsmall", "Vsmall X16 F", "Vsmall E X32",
    "Vsmall E S16 X32", "Vsmall E X16 Vlist Vsmall", "Vsmall E C1 Vlist Vsmall", "Vsmall X32 X16", "Vsmall S32 X48", "Vlist X32 X0", "Vlist C1",
    "Vsmall X16 Vlist X0", "Vsmall X16 Vlist S16", "Vicon X16 S16 Vsmall", "Vsmall C1 X16 Vlist Vsmall", "Vsmall X16 C1 Vlist Vsmall",
    "Vsmall X16 C1 C0 Vlist Vsmall", "Vsmall X32", "Vsmall X16 Vlist Vsmall", "Vsmall C1 Vlist Vsmall", "Vlist Vsmall", "Vreport Vsmall",
    "Vlist Vsmall Vlist Vsmall", "Vlist S16 Vsmall", "Vlist S16 Vsmall Vlist Vsmall", "Vlist Vsmall S16 Vlist Vsmall", "Vlist Vreport Vsmall",
    "Vreport Vlist", "Vreport S16 Vlist", "Vlist Vicon", "Vlist S16 Vicon", "Vsmall Vlist Vsmall", "Vsmall S16 Vlist Vsmall",
    "Vsmall S16 Vreport Vsmall", "Vlist C1 Vsmall", "Vlist S16 Vsmall Vicon Vsmall", "Vreport Vicon Vsmall", "Vlist Vsmall Vicon", "Vsmall Vicon",
    "Vsmall Vicon Vlist Vsmall", "Vlist S16 S0 Vsmall", "Vsmall S16 S0 Vlist Vsmall", "Vsmall L32 C1", "Vsmall S32 C1", "Vsmall S16 L32 C1",
    "Vsmall S32 L16 C1", "Vicon L48 C1", "Vicon C1 L32", "Vicon L32 C1 Vsmall", "Vsmall L32 C1 Vicon", "Vlist S32 C1", "Vreport L32 C1",
    "Vicon S32 C1", "Vicon S16 L32 C1", "Vsmall S32 S0 C1", "Vsmall S16 C1 C0", "Vlist Vsmall Vlist", "Vlist S16 Vsmall Vlist", "Vlist Mreport Mlist",
    "Vlist S16 S32", "Vlist Vicon Vlist", "Vicon Vlist", "Vicon S16 Vlist", "Vicon L32 Vlist", "Vicon L32 Mlist", "Vicon L32 Mreport",
    "Vicon L32 Vreport", "Vicon L32 Msmall", "Vicon S16 L32 Mreport", "Vlist F", "Vsmall Mlist Micon", "Vsmall S16 Mlist Micon",
    "Vsmall S16 Vlist Vicon", "Vsmall Fs S16", "Vsmall Fr S16", "Vsmall Fb S16", "Vsmall Fm S16", "Vsmall Fv S16", "Vsmall Fg S16", "Vsmall Fn S16",
    "Vsmall Fs Vlist Vsmall", "Vsmall Fr Vlist Vsmall", "Vsmall Fb Vlist Vsmall", "Vsmall Fm Vlist Vsmall", "Vsmall Fv Vlist Vsmall",
    "Vsmall Fg Vlist Vsmall", "Vsmall Fn Vlist Vsmall", "Vlist Fc S16", "Vsmall X32 X16 F", "Vsmall X32 X16 T", "Vsmall X32 X16 Vlist Vsmall",
    "Vsmall E T E0 X16", "Vsmall E T E0 X0", "Vsmall X32 X16 X0", "Vsmall X32 X0 X16", "Vsmall X32 X16 S32 S16", "Vlist X32 X16", "Vicon X32 X16",
    "Vicon X32 X16 F", "Vsmall X32 X0 F", "Vsmall X32 X0 T", "Vsmall X32 X0 S16", "Vsmall X32 X0 C1", "Vsmall X16 X32 X0 F", "Vsmall X32 X48 X16",
    "Vsmall S32 S0 X16", "Vsmall S32 S0 F", "Vsmall S32 S0 C1 F", "Vsmall S32 S0 Ti", "Vsmall S32 S0 X0", "Vsmall X32 C1", "Vsmall X32 E",
    "Vsmall X32 X16 C1 C0", "Vsmall Vlist Vreport", "Vsmall X16 Vlist Vreport", "Vsmall X16 Vlist Mreport", "Vicon X16 Vreport", "Vicon S16 Vreport",
    "Vicon L32 S16 Vreport Vsmall", "Vlist S16 Vsmall Vlist Vreport", "Vicon L32 Vreport Vlist", "Vicon L32 Vreport Vicon",
    "Vsmall S16 Vlist Vreport Vicon",
};

/* lv1201 (#1201, both versions): lv1205's lines with, after them,
 * whether the list has LVS_EX_CHECKBOXES, item 0's state image, the
 * state list LVM_GETIMAGELIST answers (none, the one the program gave
 * last, or another with its images' size and count) and whether the one
 * the program gave last still is a list; a line for what
 * LVM_SETIMAGELIST of a state list answers; and after each change of
 * the system's icon metrics (G3 a spacing of 10 x 20, G4 90 x 100 by
 * SPI_ICONHORIZONTALSPACING and SPI_ICONVERTICALSPACING, G5 no title
 * wrap) the system's metrics and icon title font. Check boxes over a
 * state list the program gave, and when each version takes the system's
 * icon spacing and title font. */
static const char *const runs1201[] = {
    "Vsmall X16", "Vsmall X16 C1", "Vsmall X16 C1 C0", "Vsmall X32 C1 C0 Vlist", "Vsmall X32 C1 C0 Vlist Vsmall", "Vsmall X32 C1 C0 T",
    "Vsmall X16 C1 C0 X16 Vlist Vsmall", "Vsmall C1 X16", "Vsmall C1 X16 C0", "Vsmall C1 X16 C0 Vlist Vsmall", "Vsmall C1 X16 Vlist Vsmall",
    "Vsmall C1 X32 C0 T", "Vsmall C1 C0", "Vsmall C1 C0 C1", "Vsmall X16 C1 X32 C0 T", "Vsmall X16 C1 X0", "Vsmall C1 X0", "Vsmall C1 X0 Vlist Vsmall",
    "Vsmall C1 X0 C0 C1", "Vsmall X16 C1 C1", "Vsmall X16 C0", "Vsmall X16 C0 Vlist Vsmall", "Vsmall X16 C1 C0 C1 C0", "Vsmall X16 C1 E", "Vsmall X16 C1 H",
    "Vsmall X16 C1 T", "Vsmall X16 C1 F", "Vicon X32 C1 C0 Vsmall", "Vicon X32 C1 Vsmall", "Vreport X16 C1 C0", "Vreport X32 C1 C0 Vsmall",
    "Vlist X32 C1 C0", "Vlist X32 C1 C0 Vsmall", "Vsmall S16 X32 C1 C0", "Vsmall S16 X32 C1 C0 Vlist Vsmall", "Vsmall L32 X16 C1 C0 Vicon",
    "Vsmall G2 Tn G0 T", "Vsmall G2 Tx G0 T", "Vsmall G2 Tw G0 T", "Vsmall G2 Th G0 T", "Vsmall G2 Tc G0 T", "Vsmall G2 H G0 T", "Vsmall G2 Y G0 T",
    "Vsmall F G2 T G0 T", "Vsmall G2 Vlist Vsmall G0 T", "Vsmall G2 F0 G0 T", "Vsmall G2 F F0 G0 T", "Vsmall G2 S16 G0 T", "Vsmall G2 C1 G0 T",
    "Vsmall G3 T G0 T", "Vicon L32 G3 T G0 T", "Vsmall G4 T G0 T", "Vicon G4 Th G0 T", "Vsmall G5 T G0 T", "Vicon G1 L32 G0 T", "Vsmall G1 L32 G0 T",
    "Vicon G1 P R G0 T", "Vicon G1 T L16 G0 L32 T", "Vsmall G1 T Vicon G0 Vsmall T", "Vsmall G1 Vicon G0 T", "Vsmall G1 Mlist G0 T",
    "Vicon G1 X32 G0 T", "Vicon G1 C1 G0 T", "Vicon G1 S16 G0 T", "Vicon L32 G1 L0 G0 T", "Vicon G1 Fa G0 T", "Vicon G1 E G0 T",
    /* (A list not told of the change, then a new one: whether version
     * 5 keeps what it took for all its lists.) */
    "Vsmall G1 T G0", "Vicon L32 T", "Vicon G1 T G0", "Vicon", "Vicon L32", "Vicon L32 T",
};

/* lv1219 (#1219, both versions): state images and check boxes in the
 * small icon, list and report views' items. lv1201's lines with, after
 * each, item 0's LVIR_SELECTBOUNDS, what LVM_HITTEST finds across its
 * row and where the paint puts ink in it (`parts_of1219`); I steps set
 * item 0's state image index (I0 none, I1 the first image). */
static const char *const runs1219[] = {
    "Vsmall X16 I1", "Vsmall X16 I2 I0", "Vsmall S16 X16 I1", "Vsmall S16 X32 I1", "Vsmall S16 X16 I1 Vlist Vsmall", "Vsmall E S16 X16 I1",
    "Vsmall C1", "Vsmall S16 C1", "Vsmall S16 C1 I2", "Vsmall C1 I0", "Vsmall C1 X0", "Vsmall S16 X16 I1 X0", "Vsmall L32 C1",
    "Vlist X16", "Vlist X16 I1", "Vlist S16 X16 I1", "Vlist S16 X32 I1", "Vlist C1", "Vlist S16 C1", "Vlist S16 C1 I0",
    "Vreport X16", "Vreport X16 I1", "Vreport S16 X16 I1", "Vreport C1", "Vreport S16 C1", "Vreport S16 C1 I2", "Vreport S16 C1 I0",
};

/* lv1236 (#1236, both versions): state images and check boxes in a
 * report view's rows, with a column of 100 (O) so that the rows have
 * room: lv1219's lines (select bounds, hits across the row, ink) and
 * item 0's LVM_GETSUBITEMRECT of column 0; g LVM_HITTEST on each row of
 * its bounds. */
static const char *const runs1236[] = {
    "Vreport O X16 I1 g", "Vreport O X32 I1", "Vreport O X48 I1", "Vreport O S16 X16 I1", "Vreport O S16 X32 I1", "Vreport O S32 X16 I1",
    "Vreport O X16 I0", "Vreport O X16 I2", "Vreport O S16 X16 X0", "Vreport O C1 g", "Vreport O S16 C1", "Vreport O S16 C1 I2", "Vreport O C1 I0",
    "Vreport O L32 C1", "Vreport O L32 S16 C1", "Vreport O S32 C1", "Vreport O C1 X16 I1", "Vreport O X16 C1 C0", "Vreport O E S16 X16 I1",
    "Vreport O E S16 C1", "Vreport O E C1 I2", "Vreport O L32 C1 g",
};

/* lv1249 (#1249, both versions): a report view's label with and without
 * small images, selected (x1, x2 also focused) in a list with the
 * keyboard focus (f1) or not, with LVS_EX_FULLROWSELECT (w1), the
 * Explorer theme, other texts (t0..t5) and fonts (Fa, Ft, Fs): lv1236's
 * lines, item 0's text and its measures (`text1249`) and the paint's ink
 * on each row of item 0's bounds (k). */
static const char *const runs1249[] = {
    "Vreport O k", "Vreport O S16 k", "Vreport O x1 k", "Vreport O f1 x1 k", "Vreport O S16 f1 x1 k", "Vreport O f1 x2 k",
    "Vreport O S16 f1 x2 k", "Vreport O w1 f1 x1 k", "Vreport O S16 w1 f1 x1 k", "Vreport O S16 w1 k", "Vreport O S32 f1 x1 k",
    "Vreport O E k", "Vreport O E S16 k", "Vreport O E f1 x1 k", "Vreport O E S16 f1 x1 k", "Vreport O E S16 w1 f1 x1 k",
    "Vreport O S16 X16 I1 f1 x1 k", "Vreport O S16 C1 f1 x1 k", "Vreport O t0 k", "Vreport O S16 t0 f1 x1 k", "Vreport O t1 k",
    "Vreport O S16 t1 k", "Vreport O t2 k", "Vreport O t3 k", "Vreport O S16 t3 f1 x1 k", "Vreport O t4 k", "Vreport O S16 t4 f1 x1 k",
    "Vreport O E S16 t4 f1 x1 k", "Vreport O t5 k", "Vreport O Fa k", "Vreport O S16 Fa f1 x1 k", "Vreport O Ft k", "Vreport O S16 Ft k",
    "Vreport O Fs t3 k", "Vreport O O k", "Vreport O O w1 k", "Vreport O O S16 w1 f1 x1 k", "Vreport O Fa t0 k", "Vreport O Ft t0 k",
    "Vreport O Fs t0 k", "Vreport O E t0 k", "Vreport O S16 Fa t0 k",
};

/* lv1263 (#1263, both versions): the focused item's focus rectangle:
 * item 0 focused (x3) or selected and focused (x2), in a list with the
 * keyboard focus (f1) or not, with images (S16), LVS_EX_FULLROWSELECT
 * (w1), two columns, the Explorer theme (E), LVS_SHOWSELALWAYS (y1),
 * UISF_HIDEFOCUS (u1, u0), other texts and the other views; the colour
 * of each pixel of item 0's bounds (p, ps on the screen). */
static const char *const runs1263[] = {
    "Vreport O p x3 p f1 p ps", "Vreport O f1 x2 p ps", "Vreport O S16 f1 x3 p x2 p", "Vreport O w1 f1 x3 p x2 p",
    "Vreport O S16 w1 f1 x3 p x2 p", "Vreport O O w1 f1 x3 p x2 p", "Vreport O E f1 x3 p x2 p", "Vreport O E S16 f1 x3 p x2 p",
    "Vreport O E S16 w1 f1 x3 p x2 p", "Vreport O f1 x3 u1 p u0 p", "Vreport O f1 x2 u1 p", "Vreport O y1 x3 p x2 p f1 p",
    "Vreport O t0 f1 x3 p x2 p", "Vreport O t4 f1 x3 p x2 p", "Vreport O S16 t4 f1 x3 p", "Vreport O Fa f1 x3 p", "Vreport O Ft f1 x3 p",
    "Vlist f1 x3 p x2 p", "Vlist S16 f1 x3 p", "Vsmall f1 x3 p x2 p", "Vsmall S16 f1 x3 p", "Vicon f1 x3 p x2 p", "Vicon L32 f1 x3 p",
    "Vreport O E t0 f1 x3 p", "Vreport O E t1 f1 x3 p", "Vreport O E t3 f1 x3 p", "Vreport O E t4 f1 x3 p", "Vreport O E S16 t4 f1 x3 p",
    "Vreport O E Fa f1 x3 p", "Vreport O E w1 f1 x3 p", "Vreport O O E w1 f1 x3 p", "Vreport O S16 t0 f1 x3 p", "Vreport O E S16 t0 f1 x3 p",
};

/* lv1273 (#1273, both versions): lv1263's steps in the list, small icon
 * and large icon views: the Explorer theme (E), an empty (t0), short
 * (t1) and long (t4) label, images (S16, L32), state images (X16 I1),
 * no keyboard focus, UISF_HIDEFOCUS (u1), the screen (ps). */
static const char *const runs1273[] = {
    "Vlist x3 p f1 p ps", "Vlist E f1 x3 p x2 p", "Vlist t0 f1 x3 p x2 p", "Vlist t1 f1 x3 p", "Vlist t4 f1 x3 p x2 p",
    "Vlist S16 t4 f1 x3 p", "Vlist X16 I1 f1 x3 p x2 p", "Vlist S16 X16 I1 f1 x3 p x2 p", "Vlist E S16 f1 x3 p x2 p", "Vlist f1 x3 u1 p u0 p",
    "Vsmall x3 p f1 p ps", "Vsmall E f1 x3 p x2 p", "Vsmall t0 f1 x3 p x2 p", "Vsmall t1 f1 x3 p", "Vsmall t4 f1 x3 p x2 p",
    "Vsmall S16 t4 f1 x3 p", "Vsmall X16 I1 f1 x3 p x2 p", "Vsmall S16 X16 I1 f1 x3 p x2 p", "Vsmall E S16 f1 x3 p x2 p", "Vsmall f1 x3 u1 p u0 p",
    "Vicon x3 p f1 p ps", "Vicon E f1 x3 p x2 p", "Vicon t0 f1 x3 p x2 p", "Vicon t1 f1 x3 p", "Vicon t4 f1 x3 p x2 p ps",
    "Vicon L32 t4 f1 x3 p x2 p", "Vicon X16 I1 f1 x3 p x2 p", "Vicon L32 X16 I1 f1 x3 p x2 p", "Vicon E L32 f1 x3 p x2 p", "Vicon E L32 t4 f1 x3 p x2 p",
    "Vicon E t0 f1 x3 p", "Vicon L32 t0 f1 x3 p", "Vicon f1 x3 u1 p u0 p", "Vicon t3 f1 x3 p x2 p", "Vicon L32 Fa f1 x3 p",
    "Vlist E t0 f1 x3 p", "Vlist E t4 f1 x3 p", "Vlist E X16 I1 f1 x3 p", "Vsmall E t0 f1 x3 p", "Vsmall E t4 f1 x3 p",
    "Vsmall E X16 I1 f1 x3 p", "Vicon E t4 f1 x3 p", "Vicon E X16 I1 f1 x3 p", "Vicon E t1 f1 x3 p", "Vlist S16 t0 f1 x3 p",
};

/* lv1299 (#1299, #1285, both versions): when a list view measures its
 * column again: a long label set (t4, i6, i14) or inserted (i1, i2),
 * items inserted and deleted after, fonts, images, views, themes,
 * settings, redraws, a resize and LVM_SETCOLUMNWIDTH (the `i` steps). */
static const char *const runs1299[] = {
    "Vlist i0", "Vlist i1", "Vlist i2", "Vlist t4 i0", "Vlist t4 i1", "Vlist t4 i2", "Vlist t4 i0 i1",
    "Vlist i1 i0", "Vlist i1 i4", "Vlist i1 i4 i0", "Vlist i1 i7", "Vlist i1 i7 i0", "Vlist i2 i3", "Vlist i2 i3 i0",
    "Vlist t4 i3", "Vlist t4 i4", "Vlist t4 i5 i0", "Vlist i1 i5 i0", "Vlist i6", "Vlist t4 t0", "Vlist i14", "Vlist i14 i0",
    "Vlist t4 F", "Vlist t4 Fa", "Vlist t4 Fa F", "Vlist t4 F0", "Vlist Fa t4", "Vlist Fa i1", "Vlist i1 i7 F",
    "Vlist t4 S16", "Vlist t4 S16 S0", "Vlist S16 t4 S0", "Vlist t4 S32", "Vlist t4 X16", "Vlist t4 L32", "Vlist t4 C1",
    "Vlist t4 Vsmall Vlist", "Vlist t4 Vreport Vlist", "Vlist t4 Vicon Vlist", "Vlist t4 Mreport Mlist", "Vlist t4 Vlist", "Vlist t4 Mlist",
    "Vsmall t4 Vlist", "Vicon t4 Vlist", "Vreport t4 Vlist", "Vlist i1 i7 Vsmall Vlist", "Vlist i1 i7 Vreport Vlist",
    "Vlist t4 i8", "Vlist t4 i9", "Vlist t4 i10", "Vlist t4 T", "Vlist t4 Ti", "Vlist t4 Tn", "Vlist t4 H", "Vlist t4 E", "Vlist t4 Y",
    "Vlist t4 i11", "Vlist t4 i11 F", "Vlist i11 i1", "Vlist i11 F", "Vlist i11 S16", "Vlist i11 Vsmall Vlist", "Vlist i11 Vreport Vlist",
    "Vlist t4 i12", "Vlist t4 i13", "Vlist i1 i12", "Vlist E t4 i0", "Vlist E t4 F", "Vlist S16 t4 i0", "Vlist S16 t4 F",
};

/* lv1299 b: the column measured at an insert or a change of view, with
 * images, after a column set (i11) and after all items are deleted. */
static const char *const runs1299b[] = {
    "Vlist i1 i7 S16", "Vlist i1 i7 S16 S0", "Vlist S16 i1", "Vlist S32 i1", "Vlist S16 i1 i7 S0", "Vlist X16 i1", "Vlist C1 i1", "Vlist t4 S16 i0",
    "Vlist Fa S16", "Vlist i1 i7 Fa S16", "Vlist S16 i11 S16", "Vlist S16 i11 S32",
    "Vlist t4 Vsmall Vlist i0", "Vlist t4 Vsmall Vlist i1", "Vlist i1 i7 Vsmall Vlist i0", "Vlist i1 i7 Vsmall Vlist i1",
    "Vlist i1 i7 Vreport Vlist i0", "Vlist t4 Vreport Vlist i0", "Vlist i1 i7 Mreport Mlist", "Vlist i1 i7 Vicon Vlist",
    "Vlist i11 i5 i0", "Vlist t4 Vsmall Vlist i5 i0", "Vlist i11 X16", "Vlist i11 C1", "Vlist i11 L32",
    "Vlist t4 i11 Vsmall Vlist", "Vlist i11 Vicon Vlist", "Vlist i11 Mreport Mlist", "Vlist S16 i11 Vsmall Vlist", "Vlist i11 Vsmall i1 Vlist",
};

/* lv1284 (#1284, #1274, both versions): a selected item in each view
 * with and without the Explorer theme (E): selected without the
 * keyboard focus (x1), with LVS_SHOWSELALWAYS (y1), with the focus
 * (f1), selected and focused (x2), the focus taken away (f0); on a
 * background of 204080 (b1); with images of 133557 (m1). */
static const char *const runs1284[] = {
    "Vsmall E S16 x1 p y1 p f1 p x2 p f0 p", "Vicon E L32 x1 p y1 p f1 p x2 p f0 p", "Vlist E S16 x1 p y1 p f1 p x2 p f0 p",
    "Vreport O E S16 x1 p y1 p f1 p x2 p f0 p", "Vreport O E S16 w1 x1 p y1 p f1 p x2 p f0 p", "Vreport O O E w1 f1 x2 p",
    "Vsmall E b1 f1 x2 p y1 f0 p", "Vicon E b1 f1 x2 p", "Vlist E b1 f1 x2 p", "Vreport O E b1 f1 x2 p",
    "Vsmall E m1 f1 x2 p y1 f0 p", "Vicon E m1 f1 x2 p", "Vreport O E m1 f1 x2 p",
    "Vsmall S16 x1 p y1 p f1 p x2 p f0 p", "Vicon L32 x1 p y1 p f1 p x2 p f0 p", "Vlist S16 x1 p y1 p f1 p x2 p f0 p",
    "Vreport O S16 x1 p y1 p f1 p x2 p f0 p", "Vreport O S16 w1 f1 x2 p y1 f0 p",
    "Vsmall m1 f1 x2 p y1 f0 p", "Vicon m1 f1 x2 p y1 f0 p", "Vlist m1 f1 x2 p", "Vreport O m1 f1 x2 p y1 f0 p",
    "Vsmall b1 S16 f1 x2 p", "Vicon b1 L32 f1 x2 p",
    /* (WM_PRINTCLIENT leaves LVM_SETBKCOLOR's background out: b1 on the
     * screen, ps; the focus taken away without LVS_SHOWSELALWAYS.) */
    "Vsmall E b1 f1 x2 ps", "Vicon E b1 L32 f1 x2 ps", "Vreport O E b1 S16 f1 x2 ps", "Vsmall b1 S16 f1 x2 ps",
    "Vsmall E f1 x2 p f0 p", "Vsmall E x1 p f1 p f0 p", "Vicon E f1 x2 p f0 p", "Vreport O E f1 x2 p f0 p", "Vlist E f1 x2 p f0 p",
    "Vsmall f1 x2 p f0 p", "Vsmall E b1 y1 S16 x1 ps", "Vicon E b1 y1 L32 x1 ps", "Vlist E b1 y1 x1 ps",
};

/* lv1298 (#1298, #1295, both versions): what a label's background is
 * filled with and where (LVM_SETTEXTBKCOLOR h0 CLR_NONE, h1 b1's 204080,
 * h2 408020, h3 CLR_DEFAULT), large icons overlapping (L32), selected and
 * not, with and without the focus, on LVM_SETBKCOLOR's 204080 (b1, on
 * the screen: ps, qs); the row under a small image of 16 in a row of 17
 * with images that tell their pixels (o1); and the order of NM_CUSTOMDRAW
 * notifications of one paint (c). */
static const char *const runs1298[] = {
    "Vicon L32 p q", "Vicon L32 h2 p q", "Vicon L32 h0 p q", "Vicon L32 h3 p", "Vicon L32 h1 p",
    "Vicon L32 b1 ps qs", "Vicon L32 b1 h1 ps qs", "Vicon L32 b1 h2 ps qs", "Vicon L32 b1 h0 ps qs",
    "Vicon L32 h2 x1 p f1 p x2 p x3 p", "Vicon L32 h2 y1 x1 p", "Vicon L32 h0 f1 x2 p q",
    "Vicon L32 t4 h2 p f1 x3 p q", "Vicon L32 t4 p q", "Vicon h2 p q", "Vicon L32 t0 h2 p", "Vicon L32 E h2 p q", "Vicon L32 Fa h2 p",
    "Vsmall S16 h2 p q", "Vsmall S16 h0 p", "Vsmall S16 b1 h2 ps", "Vsmall S16 h2 f1 x2 p x3 p", "Vsmall h2 p",
    "Vlist S16 h2 p", "Vlist h2 f1 x2 p x3 p", "Vreport O S16 h2 p f1 x2 p",
    "Vsmall o1 p", "Vsmall o1 f1 x2 p", "Vsmall o1 y1 x1 p", "Vsmall o1 X16 p", "Vsmall o1 h2 p", "Vsmall o1 h0 p", "Vsmall o1 b1 ps",
    "Vsmall o1 Fa p", "Vlist o1 p", "Vreport O o1 p", "Vicon o1 p", "Vsmall E o1 p",
    "Vicon L32 c", "Vicon c", "Vicon L32 f1 x2 c", "Vicon L32 t4 f1 x3 c", "Vsmall S16 c", "Vlist c", "Vreport O c", "Vicon E L32 c",
};

/* lv1298b: the client's top left of a small icon view with o1's images,
 * where the rows under the last image show. */
static const char *const runs1298b[] = {"Vsmall o1 q", "Vsmall o1 Fa q"};

/* lv1318 (#1318, #1325, both versions): a report view's label and
 * subitem backgrounds with a second column of 24 (d1): LVM_SETTEXTBKCOLOR
 * (h), selected and not, with and without the focus, LVS_SHOWSELALWAYS,
 * LVS_EX_FULLROWSELECT, on LVM_SETBKCOLOR's 204080 (b1, on the screen),
 * the Explorer theme; NM_CUSTOMDRAW's subitem stages (e1) and item state
 * by UI state (u1 UISF_HIDEFOCUS, v1 UISF_HIDEACCEL), in report view and
 * large icons. */
static const char *const runs1318[] = {
    "Vreport O S16 d1 h2 p x1 p f1 x2 p x3 p", "Vreport O S16 d1 h2 y1 x1 p", "Vreport O S16 d1 h2 w1 p f1 x2 p",
    "Vreport O S16 d1 h2 w1 y1 x1 p", "Vreport O S16 d1 p f1 x2 p", "Vreport O S16 d1 h0 f1 x2 p", "Vreport O S16 d1 h3 p",
    "Vreport O S16 d1 b1 ps f1 x2 ps", "Vreport O S16 d1 b1 h2 ps f1 x2 ps", "Vreport O S16 d1 b1 h3 ps", "Vreport O S16 d1 b1 h0 ps",
    "Vreport O S16 d1 E h2 p f1 x2 p", "Vreport O d1 h2 t4 p f1 x2 p",
    "Vreport O d1 c", "Vreport O d1 e1 c", "Vreport O d1 e1 f1 x2 c", "Vreport O d1 E e1 c",
    "Vreport O d1 u1 c", "Vreport O d1 v1 c", "Vreport O d1 u1 v1 c", "Vicon v1 c", "Vicon u1 c",
    "Vreport O S16 d1 e1 c", "Vreport O X16 d1 e1 c", "Vreport O C1 d1 e1 c", "Vreport O S16 d1 E e1 c",
    "Vreport O S16 d1 h2 x3 p", "Vreport O S16 d1 h2 u1 f1 x3 p", "Vreport O S16 d1 E h2 f1 x3 p",
};

/* lv1329 (#1329, both versions): lv1318's report with a second column
 * and the parent asking for each subitem's stages (e1): NM_CUSTOMDRAW's
 * colours and the rest of its structure at every stage (c, r0..r8: what
 * the parent sets, see `colours1329`), with LVM_SETTEXTCOLOR (l),
 * LVM_SETTEXTBKCOLOR (h), selected and focused or not, LVS_SHOWSELALWAYS
 * (y1), full row select (w1) and the Explorer theme (E); and the cells'
 * pixels (j) so what is drawn and what the stages tell can be compared. */
/* lv1286 (#1286, both versions): item 0 focused (x3) with the keyboard
 * focus, its bounds' picture (p WM_PRINTCLIENT, ps the screen) at the
 * list window's offsets (s00 10,10; s10 11,10; s20 10,11; s30 11,11) and
 * at item 0's positions (s0N: N 0..3 at 2,2 3,2 2,3 3,3), in each view,
 * with Arial -20 (Fa; version 6's odd bounds of #1273), the Explorer
 * theme (E), and scrolled by one pixel (s499: LVM_SCROLL 0, 1 after
 * the window steps; item 0 at -1). */
static const char *const runs1286[] = {
    "Vicon L32 f1 x3 p ps s199 p ps s299 p ps s399 p ps s499 p ps",
    "Vicon L32 Fa f1 x3 p ps s199 p ps s299 p ps s399 p ps s499 p ps",
    "Vicon L32 f1 x3 z0 s000 p s001 p s002 p s003 p s004 p s005 p s006 p s007 p s008 p s009 p s010 p s011 p",
    "Vicon L32 Fa f1 x3 z0 s000 p s001 p s002 p s003 p s004 p s005 p s006 p s007 p s008 p s009 p s010 p s011 p",
    "Vicon L32 E Fa f1 x3 p z0 s000 p s001 p s004 p s005 p",
    "Vsmall S16 f1 x3 p ps s199 p ps s299 p ps s399 p ps s499 p ps",
    "Vsmall S16 f1 x3 z0 s000 p s001 p s002 p s003 p s004 p s005 p s006 p s007 p s008 p s009 p",
    "Vsmall S16 Fa f1 x3 p ps s199 p ps z0 s004 p s005 p s006 p s007 p",
    "Vlist S16 f1 x3 p ps s199 p ps s299 p ps s399 p ps",
    "Vlist S16 Fa f1 x3 p ps s199 p ps s299 p ps",
    "Vreport O S16 f1 x3 p ps s199 p ps s299 p ps s399 p ps",
    "Vreport O S16 Fa f1 x3 p ps s199 p ps s299 p ps",
    "Vreport O S16 E f1 x3 p ps s199 p ps",
    "Vreport O O S16 f1 x3 p s599 p s599 p s699 p s499 p s499 p",
    "Vreport O O S16 Fa f1 x3 p s599 p s699 p s499 p",
    "Vlist S16 f1 x3 p s599 p s599 p s699 p s499 p",
    "Vicon L32 f1 x3 z0 s004 p s599 p s599 p s699 p s499 p s499 p",
    "Vicon L32 Fa f1 x3 z0 s004 p s599 p s699 p s499 p",
    "Vsmall S16 f1 x3 z0 s004 p s599 p s599 p s699 p s499 p s499 p",
};

/* lv1286: DrawFocusRect on a rectangle of 60 x 25 at left 8 or 9 and top
 * 37 or 38 on a white DIB (client 150 x 120) the way each DC is placed:
 * a memory DC, one with its viewport origin moved by 1 in x, in y, and
 * with SetBrushOrgEx(1, 0) and (0, 1) (and its window origin), and the
 * window's own DC (the list's, and the top window's at 10,10 offset),
 * then copied out. Per case, each of the first three rows and the last
 * row prints the x of every pixel that is not white (up to 12), and the
 * first three of the left column. */
static void case1286(const char *what, HDC dc, int bits_w, DWORD *bits, int ox, int oy, int left, int top_, int w, int h) {
    (void)ox; (void)oy;
    RECT r = {left, top_, left + w, top_ + h};
    DrawFocusRect(dc, &r);
    GdiFlush();
    printf("lv1286 plain %s rect %d %d %d %d\n", what, left, top_, left + w, top_ + h);
    int rows[4] = {top_, top_ + 1, top_ + 2, top_ + h - 1};
    for (int k = 0; k < 4; k++) {
        printf("  row %d:", rows[k]);
        int n = 0;
        for (int x = left - 1; x <= left + w && n < 12; x++)
            if ((bits[rows[k] * bits_w + x] & 0xFFFFFF) != 0xFFFFFF) {
                printf(" %d", x);
                n++;
            }
        printf("\n");
    }
    printf("  column %d:", left);
    int n = 0;
    for (int y = top_ - 1; y <= top_ + h && n < 12; y++)
        if ((bits[y * bits_w + left] & 0xFFFFFF) != 0xFFFFFF) {
            printf(" %d", y);
            n++;
        }
    printf("\n");
}

static void plain1286(void) {
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 150;
    bi.bmiHeader.biHeight = -120;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    for (int mode = 0; mode < 12; mode++) {
        for (int c = 0; c < 4; c++) {
            DWORD *bits = 0;
            HDC dc = CreateCompatibleDC(0);
            HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
            HGDIOBJ old = SelectObject(dc, bmp);
            RECT all = {0, 0, 150, 120};
            FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
            int left = 8 + (c & 1), top_ = 37 + (c >> 1);
            char what[120];
            static const char *const modes[] = {"memory DC", "viewport 1,0", "viewport 0,1", "brush origin 1,0", "brush origin 0,1", "brush origin 1,1", "window origin 1,0 (rect moved)", "viewport 1,1", "brush origin 2,0", "window DC of the top window at 0,0", "window DC of the top window at 1,0", "window DC of the top window at 0,1"};
            sprintf(what, "%s", modes[mode]);
            if (mode == 1) SetViewportOrgEx(dc, 1, 0, 0);
            if (mode == 2) SetViewportOrgEx(dc, 0, 1, 0);
            if (mode == 3) SetBrushOrgEx(dc, 1, 0, 0);
            if (mode == 4) SetBrushOrgEx(dc, 0, 1, 0);
            if (mode == 5) SetBrushOrgEx(dc, 1, 1, 0);
            if (mode == 6) SetWindowOrgEx(dc, 1, 0, 0);
            if (mode == 7) SetViewportOrgEx(dc, 1, 1, 0);
            if (mode == 8) SetBrushOrgEx(dc, 2, 0, 0);
            if (mode >= 9) {
                /* The screen: the top window's client at its own origin
                 * (the DIB is only the copy of what was drawn there). */
                HDC win = GetDC(top);
                RECT paint = {0, 0, 150, 120};
                FillRect(win, &paint, (HBRUSH)GetStockObject(WHITE_BRUSH));
                int dx = mode == 10, dy = mode == 11;
                RECT r = {left + dx, top_ + dy, left + dx + 60, top_ + dy + 25};
                DrawFocusRect(win, &r);
                GdiFlush();
                BitBlt(dc, 0, 0, 150, 120, win, 0, 0, SRCCOPY);
                ReleaseDC(top, win);
                /* (what the memory DC then holds, printed as a case.) */
                printf("lv1286 plain %s rect %d %d %d %d\n", what, r.left, r.top, r.right, r.bottom);
                int rows[4] = {r.top, r.top + 1, r.top + 2, r.bottom - 1};
                for (int k = 0; k < 4; k++) {
                    printf("  row %d:", rows[k]);
                    int n = 0;
                    for (int x = r.left - 1; x <= r.right && n < 12; x++)
                        if ((bits[rows[k] * 150 + x] & 0xFFFFFF) != 0xFFFFFF) {
                            printf(" %d", x);
                            n++;
                        }
                    printf("\n");
                }
            } else
                case1286(what, dc, 150, bits, 0, 0, left, top_, 60, 25);
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
        }
    }
}

static const char *const runs1329[] = {
    "Vreport O d1 e1 r0 c j", "Vreport O d1 e1 r1 c j", "Vreport O d1 e1 r2 c j", "Vreport O d1 e1 r3 c j",
    "Vreport O d1 e1 r4 c j", "Vreport O d1 e1 r5 c j", "Vreport O d1 e1 r6 c j", "Vreport O d1 e1 r7 c j",
    "Vreport O d1 e1 r8 c j", "Vreport O d1 e1 r0 f1 x2 c j", "Vreport O d1 e1 r1 f1 x2 c j", "Vreport O d1 e1 r2 f1 x2 c j",
    "Vreport O d1 e1 r3 f1 x2 c j", "Vreport O d1 e1 r4 f1 x2 c j", "Vreport O d1 e1 r5 f1 x2 c j",
    "Vreport O d1 e1 r6 f1 x2 c j", "Vreport O d1 e1 r7 f1 x2 c j", "Vreport O d1 e1 r8 f1 x2 c j",
    "Vreport O d1 e1 r0 f0 x1 c j", "Vreport O d1 e1 r1 f0 x1 c j", "Vreport O d1 e1 r2 f0 x1 c j",
    "Vreport O d1 e1 r5 f0 x1 c j", "Vreport O d1 e1 r3 f0 x1 c j", "Vreport O d1 e1 y1 r0 f0 x1 c j",
    "Vreport O d1 e1 y1 r1 f0 x1 c j", "Vreport O d1 e1 y1 r2 f0 x1 c j", "Vreport O d1 e1 w1 r0 f1 x2 c j",
    "Vreport O d1 e1 w1 r1 f1 x2 c j", "Vreport O d1 e1 w1 r2 f1 x2 c j", "Vreport O d1 e1 w1 r5 f1 x2 c j",
    "Vreport O d1 e1 w1 r1 f0 y1 x1 c j", "Vreport O d1 e1 r0 f1 x3 c j", "Vreport O d1 e1 r1 f1 x3 c j",
    "Vreport O d1 e1 E r0 c j", "Vreport O d1 e1 E r1 c j", "Vreport O d1 e1 E r2 c j", "Vreport O d1 e1 E r0 f1 x2 c j",
    "Vreport O d1 e1 E r1 f1 x2 c j", "Vreport O d1 e1 E r2 f1 x2 c j", "Vreport O d1 e1 l1 r0 c j", "Vreport O d1 e1 l1 r1 c j",
    "Vreport O d1 e1 l1 r3 c j", "Vreport O d1 e1 l1 r4 c j", "Vreport O d1 e1 l1 h2 r0 c j", "Vreport O d1 e1 l1 h2 r3 c j",
    "Vreport O d1 e1 l1 h2 r4 c j", "Vreport O d1 e1 l1 r0 f1 x2 c j", "Vreport O d1 e1 l1 r1 f1 x2 c j",
    "Vreport O d1 e1 l1 r3 f1 x2 c j", "Vreport O d1 e1 l0 h3 r0 c j", "Vreport O d1 e1 h0 r0 c j", "Vreport O d1 e1 h0 r1 c j",
    "Vreport O d1 e1 l1 h2 E r0 c j", "Vreport O d1 e1 l1 h2 E r1 c j", "Vreport O d1 e1 l1 h2 r0 f1 x2 c j",
    "Vreport O d1 e1 l1 h2 r0 f0 x1 c j",
};

/* lv1237 (#1237, both versions): what a real click (B), a double click
 * (D) on item 0's state image (s), image (i), label (l) or at a client
 * x, and Space (W, Wc Ctrl+Space) do to the state image index, the
 * selection and the parent's notifications, with check boxes (C1) and
 * with a state list the program gave (X16, three images); Z1 the parent
 * refuses LVN_ITEMCHANGING of the index; O a column of 100; A0 nothing
 * selected, A1 items 1 and 2. lv1124's lines (icon and label), each with
 * items 0 to 2's index and selection. */
static const char *const runs1237[] = {
    "Vsmall C1 Bs Bs", "Vsmall C1 Bi Bl", "Vsmall C1 Ds", "Vsmall C1 Di", "Vsmall C1 Bl W W Wc", "Vsmall C1 A1 Bs", "Vsmall C1 A1 W",
    "Vsmall X16 I1 Bs Ds", "Vsmall C1 X16 Bs Bs Bs Bs", "Vsmall C1 X16 I3 W", "Vsmall C1 Z1 Bs Ds Bl W", "Vsmall C1 I0 Bs Bs", "Vsmall C1 I0 Bl W",
    "Vsmall S16 C1 Bs Bi", "Vsmall E S16 C1 Bs", "Vsmall C1 C0 Bl Bs W",
    "Vlist C1 Bs Bs", "Vlist C1 Bi Bl", "Vlist C1 Ds", "Vlist C1 Bl W", "Vlist C1 A1 Bs", "Vlist X16 I1 Bs", "Vlist S16 C1 Bs Bi", "Vlist C1 X16 Bs Bs Bs",
    "Vlist C1 X16 I3 Bs W W", "Vlist C1 I0 Bs W", "Vlist C1 Z1 Bs Ds W", "Vlist X16 I1 Bl W", "Vlist C1 A1 W Wc",
    "Vreport O C1 Bs Bs", "Vreport O C1 Bi Bl", "Vreport O C1 Ds", "Vreport O C1 Di", "Vreport O C1 Bl W Wc", "Vreport O C1 A1 Bs", "Vreport O C1 A1 W",
    "Vreport O X16 I1 Bs", "Vreport O S16 C1 Bs Bi", "Vreport O C1 X16 Bs Bs Bs", "Vreport O C1 Z1 Bs Ds W", "Vreport O C1 I0 Bs",
    "Vreport O C1 B1 B2 B3 B4 B5 B14 B15 B16 B17 B18 B19 B20", "Vreport O S16 C1 B17 B18 B19 B20 B21 B22", "Vreport C1 Bs",
    "Vicon C1 Bs Bs", "Vicon L32 C1 Bs Bi Bl", "Vicon L32 C1 Ds", "Vicon L32 X16 I1 Bs", "Vicon L32 C1 Bl W",
};

/* lv1237b (#1237, both versions): where on item 0's bounds LVM_HITTEST
 * finds its state image, image and label, row by row (g), in the small
 * and large icon views with check boxes and state lists of 16 and 32. */
static const char *const runs1237b[] = {
    "Vsmall C1 g", "Vsmall S16 C1 g", "Vsmall X32 I1 g", "Vsmall S16 X32 I1 g", "Vsmall E S16 C1 g",
    "Vicon C1 g", "Vicon L32 C1 g", "Vicon L32 X16 I1 g", "Vicon L32 X32 I1 g", "Vicon L32 X16 I0 g", "Vicon L32 X48 I1 g",
    "Vicon L16 C1 g", "Vicon E L32 C1 g", "Vicon L32 C1 Bs Bs",
};

/* lv1245 (#1245, both versions): large icons with check boxes and state
 * lists of 16, 32 and 48 over images of 16 and 32 or none: item 0's
 * rectangles and positions (lv1124's lines), LVM_HITTEST on each row of
 * its bounds (g) and the paint's ink on each row (k); with a label that
 * breaks (n: item 0's text "A longer label of item 0"), another spacing
 * (P: LVM_SETICONSPACING 60 x 40), the check boxes taken away (C0). */
static const char *const runs1245[] = {
    "Vicon C1 k g", "Vicon L32 C1 k g", "Vicon L32 X16 I1 k", "Vicon L32 X32 I1 k", "Vicon L32 X48 I1 k g", "Vicon L16 C1 k",
    "Vicon E L32 C1 k", "Vicon L32 X16 I0 k", "Vicon S16 X16 I1 k", "Vicon L32 C1 C0 k g", "Vicon L32 C1 n k g", "Vicon L32 C1 P k g",
    "Vicon L32 C1 I2 k",
};

/* lv1308 (#1308, #1272, both versions): the order large and small icons
 * are arranged in when the spacing or the view changes after an item was
 * moved (o, a, z: see step1125), lv1124's lines. */
static const char *const runs1308[] = {
    "Vicon o1", "Vicon o1 P", "Vicon o1 L32", "Vicon o3 L32", "Vicon o5 L32", "Vicon o4 L32", "Vicon L32 o1 P", "Vicon L32 o3 P",
    "Vicon L32 o5 P", "Vicon o1 a", "Vicon o1 T", "Vicon z0 o1 z1", "Vicon z0 o3 z1", "Vicon z0 o3 L32", "Vicon z0 o3 L32 z1",
    "Vicon z0 o5 L32 z1", "Vicon z0 o5 P z1", "Vicon z0 o1 L32 a", "Vicon z0 o2 P a", "Vicon z0 o3 a", "Vicon z0 L32 z1",
    "Vicon z0 o5 L32 o3 z1", "Vicon L16 Vsmall Vicon", "Vicon L16 C1 Vsmall Vicon", "Vicon Vsmall Vicon", "Vsmall S16 Vicon",
    "Vsmall o1 Vicon", "Vsmall o3 Vicon", "Vsmall S16 o3 S32", "Vsmall z0 o3 S32 z1", "Vicon P L32", "Vicon L32 X16 P",
    "Vicon z0 o1 z1 L32", "Vicon z0 o1 z1 P", "Vicon z0 o1 z1 o3", "Vicon z0 o1 z1 o5 L32", "Vicon z0 o1 a z1 L32", "Vicon z0 o1 L32 a P",
    "Vicon z0 o1 z1 T", "Vicon z0 o1 z1 C1", "Vicon z0 o1 z1 Fa", "Vicon z0 o1 z1 Vsmall Vicon", "Vicon z0 o1 z1 z0 L32 z1",
    "Vicon z0 o1 z1 a", "Vicon z0 o1 z1 a L32", "Vsmall z0 o1 z1 S32", "Vicon z0 o1 z1 Micon L32", "Vicon z0 o1 z1 E",
};

/* lv1201b (#1201, both versions): lists made after the system's icon
 * metrics changed (the G steps before the view's), lv1201's lines.
 * No list of large icons with no images while the system's spacing is
 * the icons' size (G3): its cells are 0 x 0, and both versions' programs
 * ended there with an exception (0xC000041D; runs 50835655633 and
 * 50836149198, "G3 Vicon" made so and "G1 Vsmall G0 Vicon" after a
 * program that left the system so), leaving the system's metrics set. */
static const char *const runs1201b[] = {
    "G1 Vicon L32 G0 T", "G1 Vsmall L32 Vicon G0 T", "G1 Vicon G0 L32 T", "G1 Vsmall G0 Vicon T", "G2 Vsmall G0 T", "G2 Vsmall G0 F0 T",
    "G2 Vicon F G0 F0", "G1 Vicon G0 P R T", "G1 Vicon G0", "Vicon",
};

/* lv1187 (#1187, both versions, 32- and 64-bit): LVM_SETICONSPACING's -1
 * spelled several ways, lv1125's lines with, before each, what
 * LVM_SETICONSPACING answered. R (LPARAM)-1, Q MAKELPARAM(-1, -1) (in a
 * 64-bit program 0xFFFFFFFF, not -1), K MAKELPARAM(60, -1), J
 * MAKELPARAM(-1, 40), N MAKELPARAM(-1, 0), U 60 x 40 with the upper 32
 * bits set (in a 32-bit program P). lvicon927.c's "65535 x 65535" after
 * MAKELPARAM(-1, -1) against lv1125's 43 x 43 after (LPARAM)-1. */
static const char *const runs1187[] = {
    "Vicon R", "Vicon Q", "Vicon P R", "Vicon P Q", "Vicon P Q R", "Vicon P Q P", "Vicon P Q Q", "Vicon P K", "Vicon P K R", "Vicon P K Q",
    "Vicon P J", "Vicon P N", "Vicon P U", "Vicon K", "Vicon J", "Vicon Q P", "Vicon P Q T", "Vicon P Q Vsmall Vicon", "Vicon P Q Vsmall",
    "Vicon P Q L32", "Vicon L32 P Q", "Vicon L32 P R", "Vicon L32 P K", "Vicon L32 L0 P Q", "Vicon L32 P Q L0", "Vsmall P Q", "Vsmall P R",
    "Vsmall S16 P Q", "Vsmall S16 L32 P Q", "Vlist P Q", "Vicon G1 P Q G0 T",
};

/* lv1085 (#1085, both versions): LVM_GETVIEWRECT. A line a step: the
 * style, the client area, both bars, LVM_GETORIGIN and LVM_GETVIEWRECT
 * (each with what it answers, the point and rectangle 7777 before), the
 * items' count and the union of their LVIR_BOUNDS. "places": each item's
 * point and bounds. */
static LRESULT guarded1085(HWND lv, UINT msg, int *faulted) {
    LRESULT r = -1;
    *faulted = 0;
    __try {
        r = SendMessageW(lv, msg, 0, 0);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        *faulted = 1;
    }
    return r;
}

static void state1085(const char *what, HWND lv) {
    spin(10);
    RECT cr;
    GetClientRect(lv, &cr);
    printf("  %s: style %08lx client %ld x %ld", what, (DWORD)GetWindowLongW(lv, GWL_STYLE), cr.right, cr.bottom);
    for (int bar = 0; bar < 2; bar++) {
        SCROLLINFO si;
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_ALL;
        BOOL ok = GetScrollInfo(lv, bar ? SB_VERT : SB_HORZ, &si);
        printf("; %s %d: %d..%d page %u pos %d", bar ? "V" : "H", ok, si.nMin, si.nMax, si.nPage, si.nPos);
    }
    POINT o = {7777, 7777};
    int got = (int)SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&o);
    printf("; origin %d: %ld,%ld", got, o.x, o.y);
    RECT v = {7777, 7777, 7777, 7777};
    got = (int)SendMessageW(lv, LVM_GETVIEWRECT, 0, (LPARAM)&v);
    printf("; view %d: %ld %ld %ld %ld", got, v.left, v.top, v.right, v.bottom);
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    RECT all = {0, 0, 0, 0};
    for (int i = 0; i < count; i++) {
        RECT b;
        rect_of(lv, i, LVIR_BOUNDS, &b);
        if (!i)
            all = b;
        if (b.left < all.left) all.left = b.left;
        if (b.top < all.top) all.top = b.top;
        if (b.right > all.right) all.right = b.right;
        if (b.bottom > all.bottom) all.bottom = b.bottom;
    }
    printf("; items %d: %ld %ld %ld %ld\n", count, all.left, all.top, all.right, all.bottom);
}

static void places1085(const char *what, HWND lv) {
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    printf("  %s: places", what);
    for (int i = 0; i < count && i < 12; i++) {
        POINT p = {-7777, -7777};
        SendMessageW(lv, LVM_GETITEMPOSITION, i, (LPARAM)&p);
        RECT b;
        rect_of(lv, i, LVIR_BOUNDS, &b);
        printf(" %ld,%ld %ld %ld %ld %ld |", p.x, p.y, b.left, b.top, b.right, b.bottom);
    }
    printf("\n");
}

static void fill1085(HWND lv, int count) {
    for (int i = 0; i < count; i++) {
        WCHAR text[16];
        wsprintfW(text, L"item %d", i);
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT | LVIF_IMAGE;
        it.iItem = i;
        it.iImage = i % 3;
        it.pszText = text;
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
    }
}

static HWND make1085(DWORD style, int w, int h, int explorer, HIMAGELIST small, HIMAGELIST normal, int count) {
    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | style, 10, 10, w, h, top, 0, GetModuleHandleW(0), 0);
    if (explorer)
        SetWindowTheme(lv, L"Explorer", 0);
    if (small)
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)small);
    if (normal)
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)normal);
    fill1085(lv, count);
    spin(30);
    return lv;
}

static void widths1085(HWND lv) {
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    DWORD large = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, FALSE, 0);
    DWORD small = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, TRUE, 0);
    printf("  large %u x %u small %u x %u widths", LOWORD(large), HIWORD(large), LOWORD(small), HIWORD(small));
    for (int i = 0; i < count && i < 12; i++) {
        WCHAR text[16];
        wsprintfW(text, L"item %d", i);
        printf(" %d", (int)SendMessageW(lv, LVM_GETSTRINGWIDTHW, 0, (LPARAM)text));
    }
    printf("\n");
}

static void put1085(HWND lv, int i, int x, int y) {
    POINT p = {x, y};
    char what[64];
    SendMessageW(lv, LVM_SETITEMPOSITION32, i, (LPARAM)&p);
    sprintf(what, "item %d at %d,%d", i, x, y);
    state1085(what, lv);
}

static void icons1085(HWND lv, int w, int h) {
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    widths1085(lv);
    state1085("made", lv);
    places1085("made", lv);
    SendMessageW(lv, LVM_SCROLL, 0, 10);
    state1085("LVM_SCROLL 0,10", lv);
    SendMessageW(lv, LVM_SCROLL, 10, 0);
    state1085("LVM_SCROLL 10,0", lv);
    SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
    state1085("SB_LINEDOWN", lv);
    SendMessageW(lv, WM_HSCROLL, SB_LINERIGHT, 0);
    state1085("SB_LINERIGHT", lv);
    SendMessageW(lv, WM_VSCROLL, SB_BOTTOM, 0);
    SendMessageW(lv, WM_HSCROLL, SB_RIGHT, 0);
    state1085("SB_BOTTOM, SB_RIGHT", lv);
    places1085("SB_BOTTOM, SB_RIGHT", lv);
    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
    state1085("SB_TOP, SB_LEFT", lv);
    if (count > 3 && !(GetWindowLongW(lv, GWL_STYLE) & LVS_AUTOARRANGE)) {
        put1085(lv, 3, -20, 2);
        put1085(lv, 3, -50, -30);
        SendMessageW(lv, LVM_SCROLL, 5, 5);
        state1085("LVM_SCROLL 5,5", lv);
        put1085(lv, 3, 300, 200);
        SendMessageW(lv, LVM_SCROLL, 20, 20);
        state1085("LVM_SCROLL 20,20", lv);
        places1085("LVM_SCROLL 20,20", lv);
        put1085(lv, 3, 30, 20);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        state1085("arranged", lv);
        places1085("arranged", lv);
    }
    SetWindowPos(lv, 0, 0, 0, 400, 300, SWP_NOMOVE | SWP_NOZORDER);
    state1085("400 x 300", lv);
    SetWindowPos(lv, 0, 0, 0, 100, 60, SWP_NOMOVE | SWP_NOZORDER);
    state1085("100 x 60", lv);
    SendMessageW(lv, LVM_SCROLL, 7, 9);
    state1085("LVM_SCROLL 7,9", lv);
    SetWindowPos(lv, 0, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER);
    state1085("its size again", lv);
    SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
    state1085("no items", lv);
    fill1085(lv, 1);
    state1085("one item", lv);
    places1085("one item", lv);
    fill1085(lv, 1);
    state1085("two items", lv);
}

static void rows1085(HWND lv, int list) {
    widths1085(lv);
    HWND header = (HWND)SendMessageW(lv, LVM_GETHEADER, 0, 0);
    RECT hr = {0, 0, 0, 0};
    if (header)
        GetWindowRect(header, &hr);
    printf("  header %ld x %ld visible %d per page %d\n", hr.right - hr.left, hr.bottom - hr.top, header ? IsWindowVisible(header) : 0, (int)SendMessageW(lv, LVM_GETCOUNTPERPAGE, 0, 0));
    state1085("made", lv);
    places1085("made", lv);
    if (list) {
        SendMessageW(lv, LVM_SCROLL, 150, 0);
        state1085("LVM_SCROLL 150,0", lv);
    } else {
        SendMessageW(lv, LVM_SCROLL, 0, 40);
        state1085("LVM_SCROLL 0,40", lv);
        SendMessageW(lv, LVM_SCROLL, 30, 0);
        state1085("LVM_SCROLL 30,0", lv);
    }
    SendMessageW(lv, WM_VSCROLL, SB_BOTTOM, 0);
    SendMessageW(lv, WM_HSCROLL, SB_RIGHT, 0);
    state1085("SB_BOTTOM, SB_RIGHT", lv);
    places1085("SB_BOTTOM, SB_RIGHT", lv);
    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
    SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
    SetWindowPos(lv, 0, 0, 0, 400, 300, SWP_NOMOVE | SWP_NOZORDER);
    state1085("400 x 300", lv);
    SetWindowPos(lv, 0, 0, 0, 100, 60, SWP_NOMOVE | SWP_NOZORDER);
    state1085("100 x 60", lv);
    if (!list) {
        SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 37);
        state1085("column 0 of 37", lv);
    }
    SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
    state1085("no items", lv);
}

static void column1085(HWND lv, int index, int width) {
    LVCOLUMNW c;
    memset(&c, 0, sizeof c);
    c.mask = LVCF_WIDTH | LVCF_TEXT;
    c.cx = width;
    c.pszText = L"Name";
    SendMessageW(lv, LVM_INSERTCOLUMNW, index, (LPARAM)&c);
}

static void lv1085(void) {
    HIMAGELIST s16 = images(16), s32 = images(32);
    static const struct {
        const char *name;
        DWORD style;
        int w, h, count, explorer, images;
    } icons[] = {
        {"190 x 150, 6 items", 0, 190, 150, 6, 0, 1},
        {"130 x 70, 8 items", 0, 130, 70, 8, 0, 1},
        {"130 x 70, 8 items, no images", 0, 130, 70, 8, 0, 0},
        {"130 x 70, 8 items, Explorer", 0, 130, 70, 8, 1, 1},
        {"130 x 70, 8 items, LVS_AUTOARRANGE", LVS_AUTOARRANGE, 130, 70, 8, 0, 1},
        {"130 x 70, 8 items, LVS_NOSCROLL", LVS_NOSCROLL, 130, 70, 8, 0, 1},
        {"190 x 90, 12 items, LVS_ALIGNLEFT", LVS_ALIGNLEFT, 190, 90, 12, 0, 1},
        {"190 x 150, no items", 0, 190, 150, 0, 0, 1},
    };
    printf("lv1085 icons\n");
    for (int v = 0; v < 2; v++)
        for (int i = 0; i < (int)(sizeof icons / sizeof icons[0]); i++) {
            printf(" %s, %s\n", v ? "LVS_SMALLICON" : "LVS_ICON", icons[i].name);
            HWND lv = make1085((v ? LVS_SMALLICON : LVS_ICON) | icons[i].style, icons[i].w, icons[i].h, icons[i].explorer, icons[i].images ? s16 : 0, icons[i].images ? s32 : 0, icons[i].count);
            icons1085(lv, icons[i].w, icons[i].h);
            DestroyWindow(lv);
        }
    static const struct {
        const char *name;
        DWORD style;
        int count, explorer, images, columns[2];
    } rows[] = {
        {"LVS_LIST, 4 items", LVS_LIST, 4, 0, 1, {0, 0}},
        {"LVS_LIST, no items", LVS_LIST, 0, 0, 1, {0, 0}},
        {"LVS_LIST, 1 item, no images", LVS_LIST, 1, 0, 0, {0, 0}},
        {"LVS_LIST, 30 items", LVS_LIST, 30, 0, 1, {0, 0}},
        {"LVS_LIST, 30 items, Explorer", LVS_LIST, 30, 1, 1, {0, 0}},
        {"LVS_REPORT, 4 items, a column of 100", LVS_REPORT, 4, 0, 1, {100, 0}},
        {"LVS_REPORT, 4 items, a column of 50", LVS_REPORT, 4, 0, 1, {50, 0}},
        {"LVS_REPORT, 4 items, a column of 200", LVS_REPORT, 4, 0, 1, {200, 0}},
        {"LVS_REPORT, 4 items, no images, a column of 100", LVS_REPORT, 4, 0, 0, {100, 0}},
        {"LVS_REPORT, 4 items, columns of 100 and 80", LVS_REPORT, 4, 0, 1, {100, 80}},
        {"LVS_REPORT, 4 items, columns of 300 and 80", LVS_REPORT, 4, 0, 1, {300, 80}},
        {"LVS_REPORT, 4 items, no columns", LVS_REPORT, 4, 0, 1, {0, 0}},
        {"LVS_REPORT, no items, a column of 100", LVS_REPORT, 0, 0, 1, {100, 0}},
        {"LVS_REPORT, 1 item, a column of 100", LVS_REPORT, 1, 0, 1, {100, 0}},
        {"LVS_REPORT, 30 items, a column of 100", LVS_REPORT, 30, 0, 1, {100, 0}},
        {"LVS_REPORT, 30 items, columns of 300 and 80", LVS_REPORT, 30, 0, 1, {300, 80}},
        {"LVS_REPORT, 30 items, a column of 100, Explorer", LVS_REPORT, 30, 1, 1, {100, 0}},
        {"LVS_REPORT, 30 items, a column of 100, LVS_NOCOLUMNHEADER", LVS_REPORT | LVS_NOCOLUMNHEADER, 30, 0, 1, {100, 0}},
        {"LVS_REPORT, 4 items, a column of 100, LVS_NOCOLUMNHEADER", LVS_REPORT | LVS_NOCOLUMNHEADER, 4, 0, 1, {100, 0}},
    };
    printf("lv1085 rows\n");
    for (int i = 0; i < (int)(sizeof rows / sizeof rows[0]); i++) {
        printf(" %s, 300 x 120\n", rows[i].name);
        HWND lv = make1085(rows[i].style, 300, 120, rows[i].explorer, rows[i].images ? s16 : 0, 0, 0);
        for (int c = 0; c < 2; c++)
            if (rows[i].columns[c])
                column1085(lv, c, rows[i].columns[c]);
        fill1085(lv, rows[i].count);
        rows1085(lv, (rows[i].style & LVS_TYPEMASK) == LVS_LIST);
        DestroyWindow(lv);
    }
    printf("lv1085 no rectangle\n");
    for (int v = 0; v < 4; v++) {
        static const DWORD views[] = {LVS_ICON, LVS_SMALLICON, LVS_LIST, LVS_REPORT};
        static const char *const view_names[] = {"LVS_ICON", "LVS_SMALLICON", "LVS_LIST", "LVS_REPORT"};
        HWND lv = make1085(views[v], 190, 150, 0, s16, s32, 0);
        if (views[v] == LVS_REPORT)
            column1085(lv, 0, 100);
        fill1085(lv, 4);
        int fv, fo;
        LRESULT view = guarded1085(lv, LVM_GETVIEWRECT, &fv);
        LRESULT origin = guarded1085(lv, LVM_GETORIGIN, &fo);
        printf(" %s: LVM_GETVIEWRECT of no rectangle %ld fault %d, LVM_GETORIGIN of no point %ld fault %d\n", view_names[v], (long)view, fv, (long)origin, fo);
        DestroyWindow(lv);
    }
}
/* lv1260 (#1260, both versions): what LVM_HITTEST and LVM_SUBITEMHITTEST
 * find at points left of, right of, above and below the client and in
 * its corners, and at those of the first and last item's middles, in
 * each view, with and without scroll bars (and scrolled so items lie
 * above or left of the client), a header and full-row selection.
 * "x:item/flags" for LVM_HITTEST, then "item.sub/flags" for
 * LVM_SUBITEMHITTEST (iItem and iSubItem preset to 85). */
static void probe1260(const char *what, HWND lv, int count) {
    RECT cr, b0, bl;
    GetClientRect(lv, &cr);
    rect_of(lv, 0, LVIR_BOUNDS, &b0);
    rect_of(lv, count - 1, LVIR_BOUNDS, &bl);
    int cw = cr.right, ch = cr.bottom;
    printf("%s: client %ld x %ld item 0 %ld %ld %ld %ld last %ld %ld %ld %ld\n", what, cr.right, cr.bottom, b0.left, b0.top, b0.right, b0.bottom, bl.left, bl.top, bl.right, bl.bottom);
    int xs[] = {-20, -1, 0, (b0.left + b0.right) / 2, (bl.left + bl.right) / 2, cw - 1, cw, cw + 5, cw + 20};
    int ys[] = {-20, -1, 0, (b0.top + b0.bottom) / 2, (bl.top + bl.bottom) / 2, ch - 1, ch, ch + 5, ch + 20};
    for (int j = 0; j < 9; j++) {
        printf("  y %d:", ys[j]);
        for (int i = 0; i < 9; i++) {
            LVHITTESTINFO h;
            memset(&h, 0, sizeof h);
            h.pt.x = xs[i];
            h.pt.y = ys[j];
            int item = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
            LVHITTESTINFO s;
            memset(&s, 0, sizeof s);
            s.pt.x = xs[i];
            s.pt.y = ys[j];
            s.iItem = s.iSubItem = 85;
            int sitem = (int)SendMessageW(lv, LVM_SUBITEMHITTEST, 0, (LPARAM)&s);
            printf(" %d:%d/%x %d,%d.%d/%x", xs[i], item, h.flags, sitem, s.iItem, s.iSubItem, s.flags);
        }
        printf("\n");
    }
}

static HWND make1260(DWORD style, int w, int h, int count, int wide) {
    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | style, 10, 10, w, h, top, 0, GetModuleHandleW(0), 0);
    SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
    if ((style & LVS_TYPEMASK) == LVS_REPORT) {
        LVCOLUMNW c;
        memset(&c, 0, sizeof c);
        c.mask = LVCF_WIDTH | LVCF_TEXT;
        c.cx = wide ? 200 : 100;
        c.pszText = L"Name";
        SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
        c.pszText = L"Size";
        c.mask |= LVCF_SUBITEM;
        c.iSubItem = 1;
        SendMessageW(lv, LVM_INSERTCOLUMNW, 1, (LPARAM)&c);
    }
    for (int i = 0; i < count; i++) {
        WCHAR text[16];
        wsprintfW(text, L"Item %d", i);
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT;
        it.iItem = i;
        it.pszText = text;
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
        it.iSubItem = 1;
        it.pszText = L"12 KB";
        SendMessageW(lv, LVM_SETITEMTEXTW, i, (LPARAM)&it);
    }
    spin(50);
    return lv;
}

static void lv1260(void) {
    static const struct {
        DWORD style;
        const char *name;
    } views[] = {{LVS_ICON | LVS_AUTOARRANGE, "icon"}, {LVS_SMALLICON | LVS_AUTOARRANGE, "small"}, {LVS_LIST, "list"}, {LVS_REPORT, "report"}};
    char what[160];
    for (int v = 0; v < 4; v++) {
        int report = (views[v].style & LVS_TYPEMASK) == LVS_REPORT;
        for (int c = 0; c < (report ? 5 : 3); c++) {
            /* 0: 300 x 200, 3 items, no bars; 1: 150 x 120, 40 items, the
             * bars; 2: as 1 scrolled down (across in the list view);
             * report only, 3: no header, 4: full-row selection with the
             * bars, scrolled. */
            int many = c != 0 && c != 3, count = many ? 40 : 3;
            DWORD style = views[v].style | (c == 3 ? LVS_NOCOLUMNHEADER : 0);
            HWND lv = many ? make1260(style, 150, 120, count, 1) : make1260(style, 300, 200, count, 0);
            if (c == 4)
                SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT);
            if (c == 2 || c == 4) {
                if ((views[v].style & LVS_TYPEMASK) == LVS_LIST)
                    SendMessageW(lv, LVM_SCROLL, 60, 0);
                else
                    SendMessageW(lv, LVM_SCROLL, report ? 30 : 0, 60);
                spin(20);
            }
            static const char *const cases[] = {"no bars", "bars", "bars scrolled", "no header", "full row, bars scrolled"};
            sprintf(what, "lv1260 %s, %s", views[v].name, cases[c]);
            probe1260(what, lv, count);
            DestroyWindow(lv);
        }
    }
}

/* lv1265 (#1265, both versions): LVM_SUBITEMHITTEST in lv1260's report
 * list of 3 items (300 x 200, no bars): "far": at x 150 (the second
 * column), 20 (the first) and 250 (past the columns) at every y from
 * -130 to 0, "y:item.sub/flags", to find the rows far above the items;
 * then with images, lv1260's "x:item/flags item,iItem.sub/flags" at
 * points across the row inside and outside the client: small images of
 * 16 (item i image i), a state list of 16 (state image 1), both, check
 * boxes, LVS_EX_SUBITEMIMAGES with small images (subitem 1 image 1),
 * large images only. */
static void probe1265(const char *what, HWND lv) {
    RECT cr, b0, i0, l0;
    GetClientRect(lv, &cr);
    rect_of(lv, 0, LVIR_BOUNDS, &b0);
    rect_of(lv, 0, LVIR_ICON, &i0);
    rect_of(lv, 0, LVIR_LABEL, &l0);
    printf("%s: client %ld x %ld item 0 %ld %ld %ld %ld icon %ld %ld %ld %ld label %ld %ld %ld %ld\n", what, cr.right, cr.bottom, b0.left, b0.top, b0.right, b0.bottom, i0.left, i0.top, i0.right, i0.bottom, l0.left, l0.top, l0.right, l0.bottom);
    int xs[] = {-20, 0, 1, 3, 5, 10, 19, 21, 25, 30, 40, 60, 90, 99, 100, 101, 102, 104, 110, 116, 118, 120, 150, 199, 200, 295, 316};
    int mid = (b0.top + b0.bottom) / 2;
    int ys[] = {-20, b0.top, mid, b0.bottom - 1, mid + (b0.bottom - b0.top) * 2, (int)cr.bottom + 5};
    for (int j = 0; j < 6; j++) {
        printf("  y %d:", ys[j]);
        for (int i = 0; i < (int)(sizeof xs / sizeof xs[0]); i++) {
            LVHITTESTINFO h;
            memset(&h, 0, sizeof h);
            h.pt.x = xs[i];
            h.pt.y = ys[j];
            int item = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
            LVHITTESTINFO s;
            memset(&s, 0, sizeof s);
            s.pt.x = xs[i];
            s.pt.y = ys[j];
            s.iItem = s.iSubItem = 85;
            int sitem = (int)SendMessageW(lv, LVM_SUBITEMHITTEST, 0, (LPARAM)&s);
            printf(" %d:%d/%x %d,%d.%d/%x", xs[i], item, h.flags, sitem, s.iItem, s.iSubItem, s.flags);
        }
        printf("\n");
    }
}

static void lv1265(void) {
    char what[160];
    HWND lv = make1260(LVS_REPORT, 300, 200, 3, 0);
    static const int far_xs[] = {150, 20, 250};
    for (int k = 0; k < 3; k++) {
        printf("lv1265 far, x %d:", far_xs[k]);
        for (int y = -130; y <= 0; y++) {
            LVHITTESTINFO s;
            memset(&s, 0, sizeof s);
            s.pt.x = far_xs[k];
            s.pt.y = y;
            s.iItem = s.iSubItem = 85;
            int sitem = (int)SendMessageW(lv, LVM_SUBITEMHITTEST, 0, (LPARAM)&s);
            printf(" %d:%d.%d/%x", y, sitem, s.iSubItem, s.flags);
        }
        printf("\n");
    }
    DestroyWindow(lv);
    static const char *const cases[] = {"small images", "state images", "small and state images", "check boxes", "subitem images", "large images"};
    for (int c = 0; c < 6; c++) {
        lv = make1260(LVS_REPORT, 300, 200, 3, 0);
        if (c == 0 || c == 2 || c == 4)
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images(16));
        if (c == 1 || c == 2)
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_STATE, (LPARAM)images(16));
        if (c == 3)
            SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
        if (c == 4)
            SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_SUBITEMIMAGES, LVS_EX_SUBITEMIMAGES);
        if (c == 5)
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)images(32));
        for (int i = 0; i < 3; i++) {
            LVITEMW it;
            memset(&it, 0, sizeof it);
            it.mask = LVIF_IMAGE | LVIF_STATE;
            it.iItem = i;
            it.iImage = i;
            it.state = INDEXTOSTATEIMAGEMASK(1);
            it.stateMask = c == 1 || c == 2 ? LVIS_STATEIMAGEMASK : 0;
            SendMessageW(lv, LVM_SETITEMW, 0, (LPARAM)&it);
            if (c == 4) {
                it.mask = LVIF_IMAGE;
                it.iSubItem = 1;
                it.iImage = 1;
                SendMessageW(lv, LVM_SETITEMW, 0, (LPARAM)&it);
            }
        }
        spin(20);
        sprintf(what, "lv1265 %s", cases[c]);
        probe1265(what, lv);
        DestroyWindow(lv);
    }
}

/* lv1277 (#1277, both versions): where a list view's (LVS_LIST) label
 * ends. A 300 x 200 list of six items ("", "i", "Item 0", "Item 12",
 * "WWWWWWWW", a text wider than its column) in the system font and
 * Segoe UI 9, with no images, small images of 16, a state list of 16
 * (state image 1) and both, its column as made and set to 60; in
 * Segoe UI 9 under the Explorer theme too. Per case
 * LVM_GETCOLUMNWIDTH; per item its LVIR_BOUNDS, LVIR_ICON, LVIR_LABEL
 * and LVIR_SELECTBOUNDS, LVM_GETSTRINGWIDTHW of its text, then what
 * LVM_HITTEST and LVM_SUBITEMHITTEST find at every x from 3 left of its
 * bounds to 3 right of them at its middle, as runs
 * "x0..x1:item/flags item.sub/flags". */
static void probe1277(const char *what, HWND lv, const char *const *texts, int count) {
    printf("%s: column %d\n", what, (int)SendMessageW(lv, LVM_GETCOLUMNWIDTH, 0, 0));
    for (int i = 0; i < count; i++) {
        RECT b, ic, l, s;
        rect_of(lv, i, LVIR_BOUNDS, &b);
        rect_of(lv, i, LVIR_ICON, &ic);
        rect_of(lv, i, LVIR_LABEL, &l);
        rect_of(lv, i, LVIR_SELECTBOUNDS, &s);
        WCHAR text[64];
        int n = 0;
        for (; texts[i][n]; n++)
            text[n] = (WCHAR)texts[i][n];
        text[n] = 0;
        int sw = (int)SendMessageW(lv, LVM_GETSTRINGWIDTHW, 0, (LPARAM)text);
        printf("  item %d \"%s\": string %d bounds %ld %ld %ld %ld icon %ld %ld %ld %ld label %ld %ld %ld %ld select %ld %ld %ld %ld\n   ", i, texts[i], sw, b.left, b.top, b.right, b.bottom, ic.left, ic.top, ic.right, ic.bottom, l.left, l.top, l.right, l.bottom, s.left, s.top, s.right, s.bottom);
        int y = (b.top + b.bottom) / 2, from = b.left - 3;
        char prev[64] = "", cur[64];
        for (int x = b.left - 3; x <= b.right + 3; x++) {
            LVHITTESTINFO h;
            memset(&h, 0, sizeof h);
            h.pt.x = x;
            h.pt.y = y;
            int item = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
            LVHITTESTINFO t;
            memset(&t, 0, sizeof t);
            t.pt.x = x;
            t.pt.y = y;
            t.iItem = t.iSubItem = 85;
            SendMessageW(lv, LVM_SUBITEMHITTEST, 0, (LPARAM)&t);
            sprintf(cur, "%d/%x %d.%d/%x", item, h.flags, t.iItem, t.iSubItem, t.flags);
            if (x > from && strcmp(cur, prev)) {
                printf(" %d..%d:%s", from, x - 1, prev);
                from = x;
            }
            strcpy(prev, cur);
        }
        printf(" %d..%ld:%s\n", from, b.right + 3, prev);
    }
}

static void lv1277(void) {
    static const char *const texts[] = {"", "i", "Item 0", "Item 12", "WWWWWWWW", "A much longer label than its column"};
    static const char *const kinds[] = {"no images", "small images", "state images", "small and state images"};
    char what[160];
    for (int f = 0; f < 2; f++)
        for (int k = 0; k < 8; k++)
            for (int c = 0; c < 2; c++) {
                int explorer = k >= 4, images_of = k & 3;
                if (explorer && !f)
                    continue;
                HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_LIST, 10, 10, 300, 200, top, 0, GetModuleHandleW(0), 0);
                if (explorer)
                    SetWindowTheme(lv, L"Explorer", 0);
                if (f)
                    SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
                if (images_of & 1)
                    SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images(16));
                if (images_of & 2)
                    SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_STATE, (LPARAM)images(16));
                for (int i = 0; i < 6; i++) {
                    WCHAR text[64];
                    int n = 0;
                    for (; texts[i][n]; n++)
                        text[n] = (WCHAR)texts[i][n];
                    text[n] = 0;
                    LVITEMW it;
                    memset(&it, 0, sizeof it);
                    it.mask = LVIF_TEXT | LVIF_IMAGE | LVIF_STATE;
                    it.iItem = i;
                    it.iImage = i % 3;
                    it.pszText = text;
                    it.state = INDEXTOSTATEIMAGEMASK(1);
                    it.stateMask = images_of & 2 ? LVIS_STATEIMAGEMASK : 0;
                    SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
                }
                if (c)
                    SendMessageW(lv, LVM_SETCOLUMNWIDTH, 0, 60);
                spin(20);
                sprintf(what, "lv1277 %s, %s%s, column %s", f ? "Segoe UI 9" : "system font", explorer ? "Explorer, " : "", kinds[images_of], c ? "60" : "as made");
                probe1277(what, lv, texts, 6);
                DestroyWindow(lv);
            }
}

/* lv1278 (#1278, both versions): a header control's height. Each font's
 * metrics; a header of its own (300 wide) in each font, theme, image list
 * and style, empty and with an item: HDM_LAYOUT's answer for 0,0,300,200
 * and the window after SetWindowPos to it; a report list (300 x 200, a 3D
 * border, two columns, three items) in each font, theme and small image
 * list: its header's window in the list's client, its font, HDM_LAYOUT's
 * answer for the list's client and item 0's LVIR_BOUNDS. */
static void metrics1278(const char *what, HFONT font) {
    HDC dc = GetDC(0);
    HGDIOBJ old = SelectObject(dc, font ? font : GetStockObject(SYSTEM_FONT));
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    SIZE s;
    GetTextExtentPoint32W(dc, L"Name", 4, &s);
    SelectObject(dc, old);
    ReleaseDC(0, dc);
    printf("lv1278 font %s: tmHeight %ld ascent %ld descent %ld internal %ld external %ld avg %ld, Name %d x %d\n", what, tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading, tm.tmAveCharWidth, s.cx, s.cy);
}

static void header1278(const char *what, HWND hdr, int w, int h) {
    RECT rc = {0, 0, w, h};
    WINDOWPOS wp;
    memset(&wp, 0, sizeof wp);
    HDLAYOUT hl = {&rc, &wp};
    int ok = (int)SendMessageW(hdr, HDM_LAYOUT, 0, (LPARAM)&hl);
    RECT wr, cr;
    GetWindowRect(hdr, &wr);
    GetClientRect(hdr, &cr);
    HFONT font = (HFONT)SendMessageW(hdr, WM_GETFONT, 0, 0);
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    if (font)
        GetObjectW(font, sizeof lf, &lf);
    printf("%s: layout %d %d,%d %d x %d flags %x rest %ld %ld %ld %ld, window %ld x %ld client %ld x %ld, theme %d, font %ls %ld\n", what, ok, wp.x, wp.y, wp.cx, wp.cy, wp.flags, rc.left, rc.top, rc.right, rc.bottom, wr.right - wr.left, wr.bottom - wr.top, cr.right, cr.bottom, GetWindowTheme(hdr) != 0, font ? lf.lfFaceName : L"(none)", lf.lfHeight);
}

static void lv1278(void) {
    static const struct {
        const WCHAR *face;
        int height;
        const char *name;
    } fonts[] = {{0, 0, "none"}, {L"Segoe UI", -12, "Segoe UI -12"}, {L"Tahoma", -11, "Tahoma -11"}, {L"Arial", -20, "Arial -20"}};
    static const char *const themes[] = {"default", "off", "Explorer"};
    static const struct {
        DWORD style;
        const char *name;
    } styles[] = {{0, "plain"}, {HDS_BUTTONS, "HDS_BUTTONS"}, {HDS_FLAT, "HDS_FLAT"}, {HDS_FILTERBAR, "HDS_FILTERBAR"}, {HDS_BUTTONS | HDS_FILTERBAR, "HDS_BUTTONS|HDS_FILTERBAR"}};
    static const int sizes[] = {0, 16, 32};
    HFONT made[4];
    for (int f = 0; f < 4; f++) {
        made[f] = fonts[f].face ? CreateFontW(fonts[f].height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, fonts[f].face) : 0;
        metrics1278(fonts[f].name, made[f]);
    }
    metrics1278("DEFAULT_GUI_FONT", (HFONT)GetStockObject(DEFAULT_GUI_FONT));
    char what[200];
    for (int f = 0; f < 4; f++)
        for (int t = 0; t < 3; t++)
            for (int i = 0; i < 3; i++)
                for (int s = 0; s < 5; s++) {
                    HWND hdr = CreateWindowExW(0, WC_HEADERW, L"", WS_CHILD | WS_VISIBLE | HDS_HORZ | styles[s].style, 0, 0, 300, 30, top, 0, GetModuleHandleW(0), 0);
                    if (t == 1)
                        SetWindowTheme(hdr, L"", L"");
                    if (t == 2)
                        SetWindowTheme(hdr, L"Explorer", 0);
                    if (made[f])
                        SendMessageW(hdr, WM_SETFONT, (WPARAM)made[f], TRUE);
                    if (sizes[i])
                        SendMessageW(hdr, HDM_SETIMAGELIST, 0, (LPARAM)images(sizes[i]));
                    sprintf(what, "lv1278 header, %s, theme %s, images %d, %s, empty", fonts[f].name, themes[t], sizes[i], styles[s].name);
                    header1278(what, hdr, 300, 200);
                    HDITEMW it;
                    memset(&it, 0, sizeof it);
                    it.mask = HDI_TEXT | HDI_WIDTH | HDI_FORMAT | (sizes[i] ? HDI_IMAGE : 0);
                    it.cxy = 100;
                    it.pszText = L"Name";
                    it.fmt = HDF_LEFT | HDF_STRING | (sizes[i] ? HDF_IMAGE : 0);
                    it.iImage = 0;
                    SendMessageW(hdr, HDM_INSERTITEMW, 0, (LPARAM)&it);
                    sprintf(what, "lv1278 header, %s, theme %s, images %d, %s, an item", fonts[f].name, themes[t], sizes[i], styles[s].name);
                    header1278(what, hdr, 300, 200);
                    DestroyWindow(hdr);
                }
    for (int f = 0; f < 4; f++)
        for (int t = 0; t < 3; t++)
            for (int i = 0; i < 3; i++)
                for (int late = 0; late < 2; late++) {
                    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_REPORT, 10, 10, 300, 200, top, 0, GetModuleHandleW(0), 0);
                    if (t == 1)
                        SetWindowTheme(lv, L"", L"");
                    if (t == 2)
                        SetWindowTheme(lv, L"Explorer", 0);
                    if (made[f] && !late)
                        SendMessageW(lv, WM_SETFONT, (WPARAM)made[f], TRUE);
                    if (sizes[i])
                        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images(sizes[i]));
                    LVCOLUMNW c;
                    memset(&c, 0, sizeof c);
                    c.mask = LVCF_WIDTH | LVCF_TEXT;
                    c.cx = 100;
                    c.pszText = L"Name";
                    SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
                    c.pszText = L"Size";
                    c.mask |= LVCF_SUBITEM;
                    c.iSubItem = 1;
                    SendMessageW(lv, LVM_INSERTCOLUMNW, 1, (LPARAM)&c);
                    for (int k = 0; k < 3; k++) {
                        LVITEMW it;
                        memset(&it, 0, sizeof it);
                        it.mask = LVIF_TEXT;
                        it.iItem = k;
                        it.pszText = (WCHAR *)names[k];
                        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
                    }
                    if (made[f] && late)
                        SendMessageW(lv, WM_SETFONT, (WPARAM)made[f], TRUE);
                    spin(20);
                    HWND hdr = (HWND)SendMessageW(lv, LVM_GETHEADER, 0, 0);
                    RECT wr, client, b;
                    GetWindowRect(hdr, &wr);
                    MapWindowPoints(0, lv, (POINT *)&wr, 2);
                    GetClientRect(lv, &client);
                    rect_of(lv, 0, LVIR_BOUNDS, &b);
                    sprintf(what, "lv1278 list, %s%s, theme %s, images %d: header at %ld,%ld %ld x %ld, item 0 %ld %ld %ld %ld, list theme %d, header", fonts[f].name, late ? " late" : "", themes[t], sizes[i], wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top, b.left, b.top, b.right, b.bottom, GetWindowTheme(lv) != 0);
                    header1278(what, hdr, client.right, client.bottom);
                    DestroyWindow(lv);
                }
}

/* hd1288 (#1288, both versions): where an HDS_FILTERBAR header's filter
 * row is. A header (300 wide, two items of 100 and 120, "Name" and
 * "Size") in each font, theme (as made, SetWindowTheme(L"", L""),
 * "Explorer"), image list (none, 16) and style (HDS_FILTERBAR,
 * HDS_BUTTONS | HDS_FILTERBAR, HDS_BUTTONS for comparison), its window
 * HDM_LAYOUT's height, 16 more or 8 less. Each case: `layout` HDM_LAYOUT's
 * answer for 0,0,300,200 and the client; `items` HDM_GETITEMRECT of both;
 * `hit col X` HDM_HITTEST down column X (y -1 to the client's bottom),
 * runs `y0-y1 flags item`; `hit row Y` along row Y (x -1 to 300); `edit`
 * HDM_EDITFILTER's answer for item 0 and the Edit window it made, in the
 * header's client, then for item 1; `button` HDN_FILTERBTNCLICK's
 * rectangle and item after a click at item 0's button (its middle,
 * found by the row's hits), the answer FALSE; `px col X` the colours
 * WM_PRINTCLIENT puts down column X, runs `y0-y1 rrggbb`; `px row Y`
 * along row Y. */
static int got1288;
static RECT btn1288;
static int btnitem1288;

static LRESULT CALLBACK parent1288(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_NOTIFY && ((NMHDR *)lparam)->code == HDN_FILTERBTNCLICK) {
        NMHDFILTERBTNCLICK *n = (NMHDFILTERBTNCLICK *)lparam;
        got1288++;
        btn1288 = n->rc;
        btnitem1288 = n->iItem;
        return FALSE;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static void hits1288(HWND hdr, int col, int x0, int x1, int fixed) {
    int from = x0, flags = -1, item = -2;
    printf("  hit %s %d:", col ? "col" : "row", fixed);
    for (int v = x0; v <= x1; v++) {
        HDHITTESTINFO h;
        memset(&h, 0, sizeof h);
        h.pt.x = col ? fixed : v;
        h.pt.y = col ? v : fixed;
        SendMessageW(hdr, HDM_HITTEST, 0, (LPARAM)&h);
        if ((int)h.flags != flags || h.iItem != item) {
            if (flags >= 0)
                printf(" %d-%d %x %d", from, v - 1, flags, item);
            from = v;
            flags = (int)h.flags;
            item = h.iItem;
        }
    }
    printf(" %d-%d %x %d\n", from, x1, flags, item);
}

static int button_x1288(HWND hdr, int y) {
    int first = -1, last = -1;
    for (int x = 0; x < 100; x++) {
        HDHITTESTINFO h;
        memset(&h, 0, sizeof h);
        h.pt.x = x;
        h.pt.y = y;
        SendMessageW(hdr, HDM_HITTEST, 0, (LPARAM)&h);
        if (h.flags & HHT_ONFILTERBUTTON) {
            if (first < 0)
                first = x;
            last = x;
        }
    }
    return first < 0 ? -1 : (first + last) / 2;
}

static void pixels1288(HWND hdr, int w, int h, const int *cols, int ncols, const int *rows, int nrows) {
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits = 0;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    RECT all = {0, 0, w, h};
    FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
    SendMessageW(hdr, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
    GdiFlush();
    for (int c = 0; c < ncols; c++) {
        printf("  px col %d:", cols[c]);
        int from = 0;
        for (int y = 1; y <= h; y++)
            if (y == h || (bits[y * w + cols[c]] & 0xFFFFFF) != (bits[from * w + cols[c]] & 0xFFFFFF)) {
                printf(" %d-%d %06lx", from, y - 1, bits[from * w + cols[c]] & 0xFFFFFF);
                from = y;
            }
        printf("\n");
    }
    for (int r = 0; r < nrows; r++) {
        if (rows[r] < 0 || rows[r] >= h)
            continue;
        printf("  px row %d:", rows[r]);
        int from = 0;
        DWORD *line = bits + rows[r] * w;
        for (int x = 1; x <= w; x++)
            if (x == w || (line[x] & 0xFFFFFF) != (line[from] & 0xFFFFFF)) {
                printf(" %d-%d %06lx", from, x - 1, line[from] & 0xFFFFFF);
                from = x;
            }
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
}

static void edit1288(HWND hdr, int item) {
    int ok = (int)SendMessageW(hdr, HDM_EDITFILTER, item, FALSE);
    HWND edit = FindWindowExW(hdr, 0, L"Edit", 0);
    RECT r = {0, 0, 0, 0};
    DWORD style = 0;
    if (edit) {
        GetWindowRect(edit, &r);
        MapWindowPoints(0, hdr, (POINT *)&r, 2);
        style = (DWORD)GetWindowLongW(edit, GWL_STYLE);
    }
    printf("  edit %d: answer %d, edit %d at %ld %ld %ld %ld style %lx ex %lx\n", item, ok, edit != 0, r.left, r.top, r.right, r.bottom, style, edit ? (DWORD)GetWindowLongW(edit, GWL_EXSTYLE) : 0);
    SetFocus(top);
    spin(5);
}

/* (hd1288 b: the whole picture, every row's runs, of a header in the
 * system font, Segoe UI 9 and Arial -20, each theme, HDS_FILTERBAR with
 * and without HDS_BUTTONS, no images, HDM_LAYOUT's height and 16 more,
 * its filters empty and item 0's "abc" (HDFT_ISSTRING).) */
static void hd1288b(void) {
    static const struct {
        const WCHAR *face;
        int height;
        const char *name;
    } fonts[] = {{0, 0, "none"}, {L"Segoe UI", -12, "Segoe UI -12"}, {L"Arial", -20, "Arial -20"}};
    static const char *const themes[] = {"default", "off", "Explorer"};
    static const struct {
        DWORD style;
        const char *name;
    } styles[] = {{HDS_FILTERBAR, "HDS_FILTERBAR"}, {HDS_BUTTONS | HDS_FILTERBAR, "HDS_BUTTONS|HDS_FILTERBAR"}};
    printf("hd1288b colours: face %06lx shadow %06lx dark %06lx light %06lx highlight %06lx window %06lx gray %06lx text %06lx\n", GetSysColor(COLOR_BTNFACE), GetSysColor(COLOR_BTNSHADOW), GetSysColor(COLOR_3DDKSHADOW), GetSysColor(COLOR_3DLIGHT), GetSysColor(COLOR_BTNHIGHLIGHT), GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_GRAYTEXT), GetSysColor(COLOR_WINDOWTEXT));
    for (int f = 0; f < 3; f++)
        for (int t = 0; t < 3; t++)
            for (int s = 0; s < 2; s++)
                for (int e = 0; e < 2; e++)
                    for (int v = 0; v < 2; v++) {
                        HFONT font = fonts[f].face ? CreateFontW(fonts[f].height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, fonts[f].face) : 0;
                        HWND hdr = CreateWindowExW(0, WC_HEADERW, L"", WS_CHILD | WS_VISIBLE | HDS_HORZ | styles[s].style, 0, 0, 300, 30, top, 0, GetModuleHandleW(0), 0);
                        if (t == 1)
                            SetWindowTheme(hdr, L"", L"");
                        if (t == 2)
                            SetWindowTheme(hdr, L"Explorer", 0);
                        if (font)
                            SendMessageW(hdr, WM_SETFONT, (WPARAM)font, TRUE);
                        static const WCHAR *const texts[] = {L"Name", L"Size"};
                        static const int widths[] = {100, 120};
                        for (int k = 0; k < 2; k++) {
                            HDITEMW it;
                            memset(&it, 0, sizeof it);
                            it.mask = HDI_TEXT | HDI_WIDTH | HDI_FORMAT;
                            it.cxy = widths[k];
                            it.pszText = (WCHAR *)texts[k];
                            it.fmt = HDF_LEFT | HDF_STRING;
                            SendMessageW(hdr, HDM_INSERTITEMW, k, (LPARAM)&it);
                        }
                        if (v) {
                            HD_TEXTFILTERW tf = {L"abc", 10};
                            HDITEMW it;
                            memset(&it, 0, sizeof it);
                            it.mask = HDI_FILTER;
                            it.type = HDFT_ISSTRING;
                            it.pvFilter = &tf;
                            SendMessageW(hdr, HDM_SETITEMW, 0, (LPARAM)&it);
                        }
                        RECT rc = {0, 0, 300, 200};
                        WINDOWPOS wp;
                        memset(&wp, 0, sizeof wp);
                        HDLAYOUT hl = {&rc, &wp};
                        SendMessageW(hdr, HDM_LAYOUT, 0, (LPARAM)&hl);
                        int h = wp.cy + (e ? 16 : 0);
                        SetWindowPos(hdr, 0, 0, 0, 300, h, SWP_NOZORDER | SWP_NOACTIVATE);
                        spin(5);
                        printf("hd1288b %s, theme %s, %s, height %+d, %s: client 300 x %d\n", fonts[f].name, themes[t], styles[s].name, e ? 16 : 0, v ? "item 0 abc" : "empty", h);
                        int rows[80];
                        for (int y = 0; y < h && y < 80; y++)
                            rows[y] = y;
                        pixels1288(hdr, 300, h, 0, 0, rows, h < 80 ? h : 80);
                        DestroyWindow(hdr);
                        if (font)
                            DeleteObject(font);
                    }
}

static void hd1288(void) {
    static const struct {
        const WCHAR *face;
        int height;
        const char *name;
    } fonts[] = {{0, 0, "none"}, {L"Segoe UI", -8, "Segoe UI -8"}, {L"Tahoma", -11, "Tahoma -11"}, {L"Segoe UI", -12, "Segoe UI -12"}, {L"Arial", -20, "Arial -20"}, {L"Segoe UI", -32, "Segoe UI -32"}};
    static const char *const themes[] = {"default", "off", "Explorer"};
    static const struct {
        DWORD style;
        const char *name;
    } styles[] = {{HDS_FILTERBAR, "HDS_FILTERBAR"}, {HDS_BUTTONS | HDS_FILTERBAR, "HDS_BUTTONS|HDS_FILTERBAR"}, {HDS_BUTTONS, "HDS_BUTTONS"}};
    static const int sizes[] = {0, 16};
    static const int extra[] = {0, 16, -8};
    enum { NF = sizeof fonts / sizeof fonts[0] };
    HFONT made[NF];
    for (int f = 0; f < NF; f++) {
        made[f] = fonts[f].face ? CreateFontW(fonts[f].height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, fonts[f].face) : 0;
        HDC dc = GetDC(0);
        HGDIOBJ old = SelectObject(dc, made[f] ? made[f] : GetStockObject(SYSTEM_FONT));
        TEXTMETRICW tm;
        GetTextMetricsW(dc, &tm);
        SelectObject(dc, old);
        ReleaseDC(0, dc);
        printf("hd1288 font %s: tmHeight %ld ascent %ld\n", fonts[f].name, tm.tmHeight, tm.tmAscent);
    }
    for (int f = 0; f < NF; f++)
        for (int t = 0; t < 3; t++)
            for (int i = 0; i < 2; i++)
                for (int s = 0; s < 3; s++)
                    for (int e = 0; e < 3; e++) {
                        HWND hdr = CreateWindowExW(0, WC_HEADERW, L"", WS_CHILD | WS_VISIBLE | HDS_HORZ | styles[s].style, 0, 0, 300, 30, top, 0, GetModuleHandleW(0), 0);
                        if (t == 1)
                            SetWindowTheme(hdr, L"", L"");
                        if (t == 2)
                            SetWindowTheme(hdr, L"Explorer", 0);
                        if (made[f])
                            SendMessageW(hdr, WM_SETFONT, (WPARAM)made[f], TRUE);
                        if (sizes[i])
                            SendMessageW(hdr, HDM_SETIMAGELIST, 0, (LPARAM)images(sizes[i]));
                        static const WCHAR *const texts[] = {L"Name", L"Size"};
                        static const int widths[] = {100, 120};
                        for (int k = 0; k < 2; k++) {
                            HDITEMW it;
                            memset(&it, 0, sizeof it);
                            it.mask = HDI_TEXT | HDI_WIDTH | HDI_FORMAT | (sizes[i] ? HDI_IMAGE : 0);
                            it.cxy = widths[k];
                            it.pszText = (WCHAR *)texts[k];
                            it.fmt = HDF_LEFT | HDF_STRING | (sizes[i] ? HDF_IMAGE : 0);
                            it.iImage = 0;
                            SendMessageW(hdr, HDM_INSERTITEMW, k, (LPARAM)&it);
                        }
                        RECT rc = {0, 0, 300, 200};
                        WINDOWPOS wp;
                        memset(&wp, 0, sizeof wp);
                        HDLAYOUT hl = {&rc, &wp};
                        SendMessageW(hdr, HDM_LAYOUT, 0, (LPARAM)&hl);
                        int h = wp.cy + extra[e];
                        SetWindowPos(hdr, 0, 0, 0, 300, h, SWP_NOZORDER | SWP_NOACTIVATE);
                        spin(5);
                        RECT cr;
                        GetClientRect(hdr, &cr);
                        printf("hd1288 %s, theme %s, images %d, %s, height %+d: layout %d client %ld x %ld theme %d\n", fonts[f].name, themes[t], sizes[i], styles[s].name, extra[e], wp.cy, cr.right, cr.bottom, GetWindowTheme(hdr) != 0);
                        RECT a, b;
                        SendMessageW(hdr, HDM_GETITEMRECT, 0, (LPARAM)&a);
                        SendMessageW(hdr, HDM_GETITEMRECT, 1, (LPARAM)&b);
                        printf("  items %ld %ld %ld %ld, %ld %ld %ld %ld\n", a.left, a.top, a.right, a.bottom, b.left, b.top, b.right, b.bottom);
                        hits1288(hdr, 1, -1, cr.bottom, 50);
                        hits1288(hdr, 1, -1, cr.bottom, 92);
                        hits1288(hdr, 0, -1, 300, cr.bottom - 3);
                        int bx = button_x1288(hdr, cr.bottom - 3);
                        if (styles[s].style & HDS_FILTERBAR) {
                            edit1288(hdr, 0);
                            edit1288(hdr, 1);
                        }
                        got1288 = 0;
                        if (bx >= 0) {
                            LPARAM at = MAKELPARAM(bx, cr.bottom - 3);
                            SendMessageW(hdr, WM_LBUTTONDOWN, MK_LBUTTON, at);
                            SendMessageW(hdr, WM_LBUTTONUP, 0, at);
                            spin(5);
                        }
                        printf("  button at %d: %d notes, rc %ld %ld %ld %ld item %d\n", bx, got1288, got1288 ? btn1288.left : 0, got1288 ? btn1288.top : 0, got1288 ? btn1288.right : 0, got1288 ? btn1288.bottom : 0, got1288 ? btnitem1288 : -1);
                        SetFocus(top);
                        spin(5);
                        static const int cols[] = {50, 92, 150, 250};
                        int rows[3] = {cr.bottom - 3, cr.bottom / 2, 2};
                        pixels1288(hdr, cr.right, cr.bottom, cols, 4, rows, 3);
                        DestroyWindow(hdr);
                    }
}

/* lv1276 (#1276, both versions): where a report list's rows start after
 * LVM_SETEXTENDEDLISTVIEWSTYLE. A list 300 x 200 (a 3D border, two
 * columns of 100, three items) in each font, with each call (or none),
 * sent right after CreateWindow, after the font, after the columns, after
 * the items, or in icon view before the style is changed to report; then,
 * for the call after the items, a later resize, LVM_UPDATE, LVM_ARRANGE,
 * WM_SETFONT and the same style set again. Each line: the header's window
 * in the list's client, HDM_LAYOUT's answer for the client, item 0's
 * LVIR_BOUNDS, LVM_GETORIGIN, LVM_GETVIEWRECT, LVM_GETTOPINDEX,
 * LVM_GETCOUNTPERPAGE and the extended style. */
static void state1276(const char *what, HWND lv) {
    HWND hdr = (HWND)SendMessageW(lv, LVM_GETHEADER, 0, 0);
    RECT wr = {0, 0, 0, 0}, client, b, view = {0, 0, 0, 0};
    if (hdr) {
        GetWindowRect(hdr, &wr);
        MapWindowPoints(0, lv, (POINT *)&wr, 2);
    }
    GetClientRect(lv, &client);
    RECT rc = client;
    WINDOWPOS wp;
    memset(&wp, 0, sizeof wp);
    HDLAYOUT hl = {&rc, &wp};
    int ok = hdr ? (int)SendMessageW(hdr, HDM_LAYOUT, 0, (LPARAM)&hl) : 0;
    rect_of(lv, 0, LVIR_BOUNDS, &b);
    POINT origin = {-99, -99};
    int got = (int)SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&origin);
    SendMessageW(lv, LVM_GETVIEWRECT, 0, (LPARAM)&view);
    printf("%s: header %ld,%ld %ld x %ld visible %d, layout %d %d,%d %d x %d, item 0 %ld %ld %ld %ld, origin %d %ld,%ld, view %ld %ld %ld %ld, top %d per page %d, ex %lx\n", what, wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top, hdr && IsWindowVisible(hdr), ok, wp.x, wp.y, wp.cx, wp.cy, b.left, b.top, b.right, b.bottom, got, origin.x, origin.y, view.left, view.top, view.right, view.bottom, (int)SendMessageW(lv, LVM_GETTOPINDEX, 0, 0), (int)SendMessageW(lv, LVM_GETCOUNTPERPAGE, 0, 0), (unsigned long)SendMessageW(lv, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0));
}

static void lv1276(void) {
    static const struct {
        const WCHAR *face;
        int height;
        const char *name;
    } fonts[] = {{0, 0, "none"}, {L"Segoe UI", -12, "Segoe UI -12"}, {L"Tahoma", -11, "Tahoma -11"}, {L"Arial", -20, "Arial -20"}};
    static const struct {
        DWORD mask, value, mask2, value2, style;
        const char *name;
    } calls[] = {
        {0, 0, 0, 0, 0, "no call"},
        {LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT, 0, 0, 0, "FULLROWSELECT"},
        {LVS_EX_GRIDLINES, LVS_EX_GRIDLINES, 0, 0, 0, "GRIDLINES"},
        {LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES, 0, 0, 0, "CHECKBOXES"},
        {LVS_EX_SUBITEMIMAGES, LVS_EX_SUBITEMIMAGES, 0, 0, 0, "SUBITEMIMAGES"},
        {LVS_EX_HEADERDRAGDROP, LVS_EX_HEADERDRAGDROP, 0, 0, 0, "HEADERDRAGDROP"},
        {LVS_EX_INFOTIP, LVS_EX_INFOTIP, 0, 0, 0, "INFOTIP"},
        {LVS_EX_DOUBLEBUFFER, LVS_EX_DOUBLEBUFFER, 0, 0, 0, "DOUBLEBUFFER"},
        {LVS_EX_FULLROWSELECT, 0, 0, 0, 0, "FULLROWSELECT mask only"},
        {0, 0, 0, 0, 0, "mask 0 value 0"},
        {LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT, 0, 0, "FULLROWSELECT set and cleared"},
        {LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT, 0, 0, LVS_NOCOLUMNHEADER, "FULLROWSELECT, LVS_NOCOLUMNHEADER"},
        {0, 0, 0, 0, LVS_NOCOLUMNHEADER, "no call, LVS_NOCOLUMNHEADER"},
    };
    static const char *const whens[] = {"made", "font", "columns", "items", "icon view"};
    char what[240];
    for (int f = 0; f < 4; f++) {
        HFONT font = fonts[f].face ? CreateFontW(fonts[f].height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, fonts[f].face) : 0;
        for (int c = 0; c < (int)(sizeof calls / sizeof calls[0]); c++)
            for (int w = 0; w < 5; w++) {
                DWORD extra = calls[c].style & LVS_NOCOLUMNHEADER;
                int send = c != 0 && c != 12;
                HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | extra | (w == 4 ? LVS_ICON : LVS_REPORT), 10, 10, 300, 200, top, 0, GetModuleHandleW(0), 0);
#define CALL1276()                                                                                 \
    do {                                                                                           \
        if (send) {                                                                                \
            SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, calls[c].mask, calls[c].value);         \
            if (calls[c].mask2)                                                                    \
                SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, calls[c].mask2, calls[c].value2);   \
        }                                                                                          \
    } while (0)
                if (w == 0)
                    CALL1276();
                if (font)
                    SendMessageW(lv, WM_SETFONT, (WPARAM)font, TRUE);
                if (w == 1)
                    CALL1276();
                LVCOLUMNW col;
                memset(&col, 0, sizeof col);
                col.mask = LVCF_WIDTH | LVCF_TEXT;
                col.cx = 100;
                col.pszText = L"Name";
                SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
                col.pszText = L"Size";
                col.mask |= LVCF_SUBITEM;
                col.iSubItem = 1;
                SendMessageW(lv, LVM_INSERTCOLUMNW, 1, (LPARAM)&col);
                if (w == 2)
                    CALL1276();
                for (int k = 0; k < 3; k++) {
                    LVITEMW it;
                    memset(&it, 0, sizeof it);
                    it.mask = LVIF_TEXT;
                    it.iItem = k;
                    it.pszText = (WCHAR *)names[k];
                    SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
                }
                if (w == 3 || w == 4)
                    CALL1276();
                if (w == 4)
                    SetWindowLongW(lv, GWL_STYLE, (GetWindowLongW(lv, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_REPORT);
                spin(20);
                sprintf(what, "lv1276 %s, %s, after %s", fonts[f].name, calls[c].name, whens[w]);
                state1276(what, lv);
                if (w == 3) {
                    SetWindowPos(lv, 0, 0, 0, 300, 230, SWP_NOMOVE | SWP_NOZORDER);
                    spin(20);
                    sprintf(what, "lv1276 %s, %s, after items, then resized to 300 x 230", fonts[f].name, calls[c].name);
                    state1276(what, lv);
                    SendMessageW(lv, LVM_UPDATE, 0, 0);
                    spin(20);
                    sprintf(what, "lv1276 %s, %s, after items, then LVM_UPDATE", fonts[f].name, calls[c].name);
                    state1276(what, lv);
                    SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
                    spin(20);
                    sprintf(what, "lv1276 %s, %s, after items, then LVM_ARRANGE", fonts[f].name, calls[c].name);
                    state1276(what, lv);
                    SendMessageW(lv, WM_SETFONT, (WPARAM)(font ? font : (HFONT)SendMessageW(lv, WM_GETFONT, 0, 0)), TRUE);
                    spin(20);
                    sprintf(what, "lv1276 %s, %s, after items, then WM_SETFONT", fonts[f].name, calls[c].name);
                    state1276(what, lv);
                    CALL1276();
                    spin(20);
                    sprintf(what, "lv1276 %s, %s, after items, then the call again", fonts[f].name, calls[c].name);
                    state1276(what, lv);
                    SetWindowLongW(lv, GWL_STYLE, GetWindowLongW(lv, GWL_STYLE));
                    SetWindowPos(lv, 0, 0, 0, 300, 200, SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED);
                    spin(20);
                    sprintf(what, "lv1276 %s, %s, after items, then the style set again and resized back with SWP_FRAMECHANGED", fonts[f].name, calls[c].name);
                    state1276(what, lv);
                }
#undef CALL1276
                DestroyWindow(lv);
            }
    }
}

/* lv1275 (#1275, both versions): how far LVM_SCROLL moves a list. A
 * list of 100 items "Item i" (200 x 160, a 3D border, columns of 200 and
 * 200 in report view) in Segoe UI 9, Tahoma 8 and Arial 20, with no
 * small images and small images of 16 and 32. After each LVM_SCROLL a
 * line "dx,dy: ret R top T origin O x,y item0 l,t v min..max/page/pos h
 * min..max/page/pos": the return, LVM_GETTOPINDEX, LVM_GETORIGIN's
 * return and point, item 0's LVIR_BOUNDS left and top and the bars'
 * GetScrollInfo. Each "fresh" step is a new list; "from" steps start
 * from a list sent LVM_SCROLL(0, 30 rows) (its state printed first);
 * "again" steps send the same message several times to one list. */
static HWND make1275(DWORD view, HFONT font, HIMAGELIST small) {
    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | view, 10, 10, 200, 160, top, 0, GetModuleHandleW(0), 0);
    SendMessageW(lv, WM_SETFONT, (WPARAM)font, TRUE);
    if (small)
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)small);
    if (view == LVS_REPORT) {
        LVCOLUMNW c;
        memset(&c, 0, sizeof c);
        c.mask = LVCF_WIDTH | LVCF_TEXT;
        c.cx = 200;
        c.pszText = L"Name";
        SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
        c.pszText = L"Size";
        c.mask |= LVCF_SUBITEM;
        c.iSubItem = 1;
        SendMessageW(lv, LVM_INSERTCOLUMNW, 1, (LPARAM)&c);
    }
    for (int i = 0; i < 100; i++) {
        WCHAR text[16];
        wsprintfW(text, L"Item %d", i);
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT | LVIF_IMAGE;
        it.iItem = i;
        it.iImage = i % 3;
        it.pszText = text;
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
    }
    spin(5);
    return lv;
}

static void state1275(const char *what, HWND lv, LRESULT ret) {
    RECT b0;
    rect_of(lv, 0, LVIR_BOUNDS, &b0);
    POINT o = {-77, -77};
    int got = (int)SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&o);
    int topi = (int)SendMessageW(lv, LVM_GETTOPINDEX, 0, 0);
    SCROLLINFO v = {sizeof v, SIF_ALL}, h = {sizeof h, SIF_ALL};
    if (!GetScrollInfo(lv, SB_VERT, &v))
        v.nMin = v.nMax = v.nPage = v.nPos = 0;
    if (!GetScrollInfo(lv, SB_HORZ, &h))
        h.nMin = h.nMax = h.nPage = h.nPos = 0;
    printf("  %s: ret %d top %d origin %d %ld,%ld item0 %ld,%ld v %d..%d/%u/%d h %d..%d/%u/%d\n", what, (int)ret, topi, got, o.x, o.y, b0.left, b0.top, v.nMin, v.nMax, v.nPage, v.nPos, h.nMin, h.nMax, h.nPage, h.nPos);
}

static void scroll1275(const char *kind, HWND lv, int dx, int dy) {
    char what[64];
    LRESULT r = SendMessageW(lv, LVM_SCROLL, dx, dy);
    spin(5);
    sprintf(what, "%s %d,%d", kind, dx, dy);
    state1275(what, lv, r);
}

static void fresh1275(DWORD view, HFONT font, HIMAGELIST small, int dx, int dy) {
    HWND lv = make1275(view, font, small);
    scroll1275("fresh", lv, dx, dy);
    DestroyWindow(lv);
}

static void from1275(DWORD view, HFONT font, HIMAGELIST small, int fx, int fy, int dx, int dy) {
    HWND lv = make1275(view, font, small);
    LRESULT r = SendMessageW(lv, LVM_SCROLL, fx, fy);
    spin(5);
    char what[64];
    sprintf(what, "start %d,%d", fx, fy);
    state1275(what, lv, r);
    scroll1275("from", lv, dx, dy);
    DestroyWindow(lv);
}

static void lv1275(void) {
    static const struct {
        const WCHAR *face;
        int height;
        const char *name;
    } fonts[] = {{L"Segoe UI", -12, "Segoe UI 9"}, {L"Tahoma", -11, "Tahoma 8"}, {L"Arial", -27, "Arial 20"}};
    static const struct {
        DWORD view;
        const char *name;
    } views[] = {{LVS_REPORT, "report"}, {LVS_LIST, "list"}, {LVS_SMALLICON, "small icon"}, {LVS_ICON, "icon"}};
    HIMAGELIST lists[3] = {0, images(16), images(32)};
    static const int sizes[3] = {0, 16, 32};
    for (int f = 0; f < 3; f++) {
        HFONT font = CreateFontW(fonts[f].height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, fonts[f].face);
        for (int v = 0; v < 4; v++)
            for (int s = 0; s < 3; s++) {
                DWORD view = views[v].view;
                HIMAGELIST small = lists[s];
                HWND lv = make1275(view, font, small);
                RECT b0, b1;
                rect_of(lv, 0, LVIR_BOUNDS, &b0);
                rect_of(lv, 1, LVIR_BOUNDS, &b1);
                /* The list view's column: the first item right of item 0. */
                int column = 0;
                for (int i = 1; i < 100 && view == LVS_LIST; i++) {
                    RECT b;
                    rect_of(lv, i, LVIR_BOUNDS, &b);
                    if (b.left > b0.left) {
                        column = b.left - b0.left;
                        break;
                    }
                }
                int row = b1.top - b0.top;
                printf("lv1275 %s, %s, images %d: item0 %ld %ld %ld %ld item1 %ld %ld %ld %ld row %d column %d\n", views[v].name, fonts[f].name, sizes[s], b0.left, b0.top, b0.right, b0.bottom, b1.left, b1.top, b1.right, b1.bottom, row, column);
                state1275("as made", lv, 0);
                DestroyWindow(lv);
                int unit = view == LVS_REPORT ? row : view == LVS_LIST ? column : 0;
                if (view == LVS_REPORT || view == LVS_LIST) {
                    /* Along the list's way: down in report, across in list. */
                    int steps[] = {1, unit / 2 - 1, unit / 2, unit / 2 + 1, unit / 2 + 2, unit - 1, unit, unit + 1, 2 * unit - 1, 2 * unit + unit / 2, 2 * unit + unit / 2 + 1, 60, 100, 100000};
                    int report = view == LVS_REPORT;
                    for (int k = 0; k < (int)(sizeof steps / sizeof steps[0]); k++)
                        fresh1275(view, font, small, report ? 0 : steps[k], report ? steps[k] : 0);
                    int start = report ? 30 * unit : 5 * unit;
                    for (int k = 0; k < (int)(sizeof steps / sizeof steps[0]); k++)
                        from1275(view, font, small, report ? 0 : start, report ? start : 0, report ? 0 : -steps[k], report ? -steps[k] : 0);
                    /* Near the end, past it. */
                    from1275(view, font, small, report ? 0 : 100000, report ? 100000 : 0, report ? 0 : unit / 2, report ? unit / 2 : 0);
                    from1275(view, font, small, report ? 0 : 100000, report ? 100000 : 0, report ? 0 : -(unit / 2 + 1), report ? -(unit / 2 + 1) : 0);
                    /* Again and again on one list. */
                    lv = make1275(view, font, small);
                    for (int k = 0; k < 5; k++)
                        scroll1275("again", lv, report ? 0 : 1, report ? 1 : 0);
                    for (int k = 0; k < 4; k++)
                        scroll1275("again", lv, report ? 0 : unit / 2, report ? unit / 2 : 0);
                    for (int k = 0; k < 4; k++)
                        scroll1275("again", lv, report ? 0 : -(unit / 2), report ? -(unit / 2) : 0);
                    DestroyWindow(lv);
                    /* The other way. */
                    static const int across[] = {1, 3, 5, 6, 7, 30, 60, 100000};
                    for (int k = 0; k < (int)(sizeof across / sizeof across[0]); k++)
                        fresh1275(view, font, small, report ? across[k] : 0, report ? 0 : across[k]);
                    from1275(view, font, small, report ? 100 : 0, report ? 0 : 100, report ? -7 : 0, report ? 0 : -7);
                    from1275(view, font, small, report ? 100 : 0, report ? 0 : 100, report ? -100000 : 0, report ? 0 : -100000);
                    /* Both at once. */
                    fresh1275(view, font, small, 30, 60);
                    fresh1275(view, font, small, 7, unit / 2);
                    fresh1275(view, font, small, unit / 2, 7);
                } else {
                    static const int steps[] = {1, 7, 10, 30, 60, 100, 100000};
                    for (int k = 0; k < (int)(sizeof steps / sizeof steps[0]); k++)
                        fresh1275(view, font, small, 0, steps[k]);
                    for (int k = 0; k < (int)(sizeof steps / sizeof steps[0]); k++)
                        fresh1275(view, font, small, steps[k], 0);
                    from1275(view, font, small, 0, 100, 0, -7);
                    from1275(view, font, small, 0, 100, 0, -100000);
                    from1275(view, font, small, 0, 100000, 0, 7);
                    fresh1275(view, font, small, 30, 60);
                }
            }
        DeleteObject(font);
    }
}

/* lv1300 (#1300, both versions): how far LVM_SCROLL moves large and
 * small icons where a bar has little or no room, from a new list each
 * step. Lists (lv1085's): 190 x 150 with 6 items, 130 x 70 with 8 and no
 * images, 190 x 90 with 12 and LVS_ALIGNLEFT, 300 x 120 with 4, 130 x 70
 * with 8 and LVS_NOSCROLL, and with LVS_AUTOARRANGE. Before the step
 * nothing, LVM_SCROLL 0,10, 10,0 or 5,5 twice, or item 0 put at -20,2,
 * 2,-30, 400,2 or 2,400 (LVM_SETITEMPOSITION32); the state then is a
 * "before" line. Each step's line is lv1085's state line (the bars,
 * LVM_GETORIGIN, LVM_GETVIEWRECT, the items' bounds together). */
static void pre1300(HWND lv, int pre) {
    POINT at[] = {{-20, 2}, {2, -30}, {400, 2}, {2, 400}};
    switch (pre) {
    case 1: SendMessageW(lv, LVM_SCROLL, 0, 10); break;
    case 2: SendMessageW(lv, LVM_SCROLL, 10, 0); break;
    case 3: case 4: case 5: case 6: SendMessageW(lv, LVM_SETITEMPOSITION32, 0, (LPARAM)&at[pre - 3]); break;
    case 7: SendMessageW(lv, LVM_SCROLL, 5, 5); SendMessageW(lv, LVM_SCROLL, 5, 5); break;
    }
}

static void lv1300(void) {
    HIMAGELIST s16 = images(16), s32 = images(32);
    static const struct {
        const char *name;
        DWORD style;
        int w, h, count, images;
    } lists[] = {
        {"190 x 150, 6 items", 0, 190, 150, 6, 1},
        {"130 x 70, 8 items, no images", 0, 130, 70, 8, 0},
        {"190 x 90, 12 items, LVS_ALIGNLEFT", LVS_ALIGNLEFT, 190, 90, 12, 1},
        {"300 x 120, 4 items", 0, 300, 120, 4, 1},
        {"130 x 70, 8 items, LVS_NOSCROLL", LVS_NOSCROLL, 130, 70, 8, 1},
        {"130 x 70, 8 items, LVS_AUTOARRANGE", LVS_AUTOARRANGE, 130, 70, 8, 1},
    };
    static const char *const pres[] = {"new", "after 0,10", "after 10,0", "item 0 at -20,2", "item 0 at 2,-30", "item 0 at 400,2", "item 0 at 2,400", "after 5,5 twice"};
    static const int by[] = {3, 10, 13, 14, 100000, -3, -10, -100000};
    for (int v = 0; v < 2; v++)
        for (int i = 0; i < (int)(sizeof lists / sizeof lists[0]); i++)
            for (int p = 0; p < 8; p++) {
                printf("lv1300 %s, %s, %s\n", v ? "LVS_SMALLICON" : "LVS_ICON", lists[i].name, pres[p]);
                for (int k = -1; k < 18; k++) {
                    HWND lv = make1085((v ? LVS_SMALLICON : LVS_ICON) | lists[i].style, lists[i].w, lists[i].h, 0, lists[i].images ? s16 : 0, lists[i].images ? s32 : 0, lists[i].count);
                    pre1300(lv, p);
                    if (k < 0) {
                        state1085("before", lv);
                    } else {
                        int dx = k < 8 ? by[k] : k < 16 ? 0 : (k == 16 ? 10 : -10);
                        int dy = k < 8 ? 0 : k < 16 ? by[k - 8] : dx;
                        char what[64];
                        LRESULT r = SendMessageW(lv, LVM_SCROLL, dx, dy);
                        sprintf(what, "%d,%d ret %d", dx, dy, (int)r);
                        state1085(what, lv);
                    }
                    DestroyWindow(lv);
                }
            }
}

/* lv1312 (#1312, both versions): where large and small icons added
 * without LVS_AUTOARRANGE take their places as the bars they bring come
 * (Segoe UI 9, no images, "Item i", lv1085's state and places lines):
 * small icons in a list 200 wide (cells of 96: two to a row in 196, one
 * beside the vertical bar) and large icons 180 wide (cells of 43: four
 * in 176, three beside the bar), of 3 to 100 items; 3 placed (asked
 * for) and then 97 more; 9 made 150 and 400 wide after. lv1260's large
 * icons (150 x 120, 40 items, with LVS_AUTOARRANGE and without): the
 * view rectangle and the bars. lv1300's lists (190 x 150, 6 items,
 * images) with item 0 put at 400,y and x,400: where the origin goes
 * the way no bar shows. */
static void add1312(HWND lv, int from, int to) {
    for (int i = from; i < to; i++) {
        WCHAR text[16];
        wsprintfW(text, L"Item %d", i);
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT;
        it.iItem = i;
        it.pszText = text;
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
    }
}

static HWND make1312(DWORD style, int w, int h, int count) {
    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | style, 10, 10, w, h, top, 0, GetModuleHandleW(0), 0);
    SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
    add1312(lv, 0, count);
    spin(30);
    return lv;
}

static void lv1312(void) {
    static const struct {
        DWORD view;
        int w;
        const char *name;
    } kinds[] = {{LVS_SMALLICON, 200, "LVS_SMALLICON, 200 x 160"}, {LVS_ICON, 180, "LVS_ICON, 180 x 160"}};
    static const int counts[] = {3, 9, 12, 13, 16, 17, 20, 100};
    char what[96];
    for (int k = 0; k < 2; k++) {
        for (int c = 0; c < (int)(sizeof counts / sizeof counts[0]); c++) {
            printf("lv1312 %s, %d items\n", kinds[k].name, counts[c]);
            HWND lv = make1312(kinds[k].view, kinds[k].w, 160, counts[c]);
            state1085("made", lv);
            places1085("made", lv);
            DestroyWindow(lv);
        }
        printf("lv1312 %s, 3 items placed, then 97\n", kinds[k].name);
        HWND lv = make1312(kinds[k].view, kinds[k].w, 160, 3);
        places1085("3 placed", lv);
        add1312(lv, 3, 100);
        spin(30);
        state1085("then 97", lv);
        places1085("then 97", lv);
        DestroyWindow(lv);
        printf("lv1312 %s, 9 items, resized\n", kinds[k].name);
        lv = make1312(kinds[k].view, kinds[k].w, 160, 9);
        places1085("made", lv);
        SetWindowPos(lv, 0, 0, 0, 150, 160, SWP_NOMOVE | SWP_NOZORDER);
        spin(30);
        state1085("150 wide", lv);
        places1085("150 wide", lv);
        SetWindowPos(lv, 0, 0, 0, 400, 160, SWP_NOMOVE | SWP_NOZORDER);
        spin(30);
        state1085("400 wide", lv);
        places1085("400 wide", lv);
        DestroyWindow(lv);
    }
    for (int a = 0; a < 2; a++) {
        printf("lv1312 lv1260's LVS_ICON, 150 x 120, 40 items%s\n", a ? ", LVS_AUTOARRANGE" : "");
        HWND lv = make1312(LVS_ICON | (a ? LVS_AUTOARRANGE : 0), 150, 120, 40);
        state1085("made", lv);
        places1085("made", lv);
        DestroyWindow(lv);
    }
    HIMAGELIST s16 = images(16), s32 = images(32);
    static const int ats[] = {2, 10, -10, 140};
    for (int v = 0; v < 2; v++)
        for (int across = 0; across < 2; across++)
            for (int i = 0; i < (int)(sizeof ats / sizeof ats[0]); i++) {
                int x = across ? ats[i] : 400, y = across ? 400 : ats[i];
                sprintf(what, "lv1312 %s, 190 x 150, 6 items, item 0 at %d,%d", v ? "LVS_SMALLICON" : "LVS_ICON", x, y);
                printf("%s\n", what);
                HWND lv = make1085(v ? LVS_SMALLICON : LVS_ICON, 190, 150, 0, s16, s32, 6);
                state1085("made", lv);
                POINT p = {x, y};
                SendMessageW(lv, LVM_SETITEMPOSITION32, 0, (LPARAM)&p);
                state1085("put", lv);
                places1085("put", lv);
                DestroyWindow(lv);
            }
}

/* lv1332 (#1332, both versions): when large icons' bar across comes,
 * lv1312's lists ("Item i" in Segoe UI 9, no images) of 40 items (the
 * bar down shown) and of 3 (one row, none down) with and without
 * LVS_AUTOARRANGE, made a pixel wider at a time around the width of
 * three cells: lv1085's state line as made, after WM_HSCROLL SB_RIGHT,
 * SB_LEFT, LVM_SCROLL 10 and -20 across; then each made 300 wide and
 * sized down to the width. */
static void lv1332(void) {
    static const int counts[] = {40, 3};
    for (int c = 0; c < 2; c++)
        for (int a = 0; a < 2; a++)
            for (int sized = 0; sized < 2; sized++)
                for (int w = 146; w <= 156; w++) {
                    /* (The client: w less the border's 4, less the bar
                     * down's 17 for 40 items.) */
                    int width = counts[c] == 3 ? w - 17 : w;
                    printf("lv1332 %d items%s, %d x 120%s\n", counts[c], a ? ", LVS_AUTOARRANGE" : "", width, sized ? ", sized from 300" : "");
                    HWND lv = make1312(LVS_ICON | (a ? LVS_AUTOARRANGE : 0), sized ? 300 : width, 120, counts[c]);
                    if (sized) {
                        SetWindowPos(lv, 0, 0, 0, width, 120, SWP_NOMOVE | SWP_NOZORDER);
                        spin(30);
                    }
                    state1085("made", lv);
                    SendMessageW(lv, WM_HSCROLL, SB_RIGHT, 0);
                    state1085("SB_RIGHT", lv);
                    SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
                    state1085("SB_LEFT", lv);
                    int got = (int)SendMessageW(lv, LVM_SCROLL, 10, 0);
                    char what[32];
                    sprintf(what, "LVM_SCROLL 10 (%d)", got);
                    state1085(what, lv);
                    got = (int)SendMessageW(lv, LVM_SCROLL, -20, 0);
                    sprintf(what, "LVM_SCROLL -20 (%d)", got);
                    state1085(what, lv);
                    DestroyWindow(lv);
                }
}

/* lv1358 (#1358, both versions): where LVM_GETORIGIN's x goes after item 0
 * is put, for small icons whose bounds start 2 right of their points
 * (origin -2: the small images given after the items, as lv1125's
 * "Vsmall S16") and large icons for contrast: lv1125's list (150 x 120,
 * LVS_AUTOARRANGE, "Item i" in the system font, images 0..2) of 30 items
 * (the bar down shown) and of 3 (none), LVS_AUTOARRANGE taken away, item 0
 * put at each of a grid of points. lv1085's state line as made, right
 * after the put, after lv1125's own line's SB_TOP, SB_LINEDOWN, SB_TOP, and
 * after item 0 is put back at 2,2; item 0's point and bounds with each. */
static void item1358(const char *what, HWND lv) {
    POINT p = {-7777, -7777};
    SendMessageW(lv, LVM_GETITEMPOSITION, 0, (LPARAM)&p);
    RECT b;
    rect_of(lv, 0, LVIR_BOUNDS, &b);
    printf("  %s: item 0 %ld,%ld bounds %ld %ld %ld %ld\n", what, p.x, p.y, b.left, b.top, b.right, b.bottom);
}

static void lv1358(void) {
    static const int xs[] = {0, 2, 10, 40, 60, 70, 71, 72, 73, 74, 75, 76, 77, 78, 92, 93, 94, 95, 100, 120, 150};
    static const int ys[] = {0, 2, 10, 50, 80, 97, 98, 99, 100, 110, 120, 130, 200, 420};
    static const int counts[] = {30, 3};
    HIMAGELIST s16 = images(16), s32 = images(32);
    for (int v = 0; v < 2; v++)
        for (int c = 0; c < 2; c++)
            for (int i = 0; i < (int)(sizeof xs / sizeof xs[0]); i++)
                for (int j = 0; j < (int)(sizeof ys / sizeof ys[0]); j++) {
                    printf("lv1358 %s, %d items, item 0 at %d,%d\n", v ? "LVS_ICON" : "LVS_SMALLICON", counts[c], xs[i], ys[j]);
                    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | (v ? LVS_ICON : LVS_SMALLICON), 10, 10, 150, 120, top, 0, GetModuleHandleW(0), 0);
                    fill1084(lv, counts[c]);
                    SendMessageW(lv, LVM_SETIMAGELIST, v ? LVSIL_NORMAL : LVSIL_SMALL, (LPARAM)(v ? s32 : s16));
                    SetWindowLongW(lv, GWL_STYLE, GetWindowLongW(lv, GWL_STYLE) & ~LVS_AUTOARRANGE);
                    spin(30);
                    if (!i && !j) {
                        state1085("made", lv);
                        item1358("made", lv);
                    }
                    POINT p = {xs[i], ys[j]};
                    SendMessageW(lv, LVM_SETITEMPOSITION32, 0, (LPARAM)&p);
                    state1085("put", lv);
                    item1358("put", lv);
                    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
                    SendMessageW(lv, WM_VSCROLL, SB_LINEDOWN, 0);
                    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
                    state1085("top", lv);
                    item1358("top", lv);
                    POINT back = {2, 2};
                    SendMessageW(lv, LVM_SETITEMPOSITION32, 0, (LPARAM)&back);
                    state1085("back", lv);
                    item1358("back", lv);
                    DestroyWindow(lv);
                }
}

/* lv1399 (#1399, both versions): how a large icon's label broken onto
 * lines is measured. Two layers, measured apart.
 * 1. DrawText alone, in Segoe UI 9 (-12) and Tahoma 8 (-11) on a screen
 *    DC: "ext FONT "TEXT" X ..." is GetTextExtentPoint32W's cx of the
 *    text's first 1..n characters; "calc FONT FLAGS "TEXT"" then
 *    "W:L,R,B" for widths 20..80: DT_CALCRECT of the text in 0,0,W,200
 *    with FLAGS (WB DT_WORDBREAK, EC DT_EDITCONTROL, C DT_CENTER, NP
 *    DT_NOPREFIX): the rectangle's left, right and bottom.
 * 2. The list view: LVS_ICON (images of 32, LVS_AUTOARRANGE) in the
 *    list's own font and in Tahoma 8, LVM_SETICONSPACING cx from 28 to
 *    80 (cy -1) before the items; "spacing S font F" then for each item
 *    "  i "TEXT" label L T R B bounds L T R B"; then the list focused and
 *    each item in turn LVIS_FOCUSED: "  focused i label ... bounds ...". */
static const WCHAR *const texts1399[] = {L"Item 0", L"Item 10", L"aa bb cc", L"a  b", L"Item 0 ", L"averyveryverylongword", L"wide label", L"abcd efghi", L"one two three four"};
#define TEXTS1399 ((int)(sizeof texts1399 / sizeof texts1399[0]))

static void lv1399_drawtext(void) {
    HFONT fonts[2] = {CreateFontW(-12, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Segoe UI"), CreateFontW(-11, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Tahoma")};
    static const char *const font_names[2] = {"segoe9", "tahoma8"};
    static const UINT flags[] = {DT_WORDBREAK, DT_WORDBREAK | DT_EDITCONTROL, DT_WORDBREAK | DT_CENTER | DT_NOPREFIX, DT_WORDBREAK | DT_EDITCONTROL | DT_CENTER | DT_NOPREFIX};
    static const char *const flag_names[] = {"WB", "WB|EC", "WB|C|NP", "WB|EC|C|NP"};
    HDC dc = GetDC(0);
    for (int f = 0; f < 2; f++) {
        HGDIOBJ old = SelectObject(dc, fonts[f]);
        for (int t = 0; t < TEXTS1399; t++) {
            int n = lstrlenW(texts1399[t]);
            printf("ext %s \"%ls\"", font_names[f], texts1399[t]);
            for (int k = 1; k <= n; k++) {
                SIZE s;
                GetTextExtentPoint32W(dc, texts1399[t], k, &s);
                printf(" %ld", s.cx);
            }
            printf("\n");
            for (int g = 0; g < (int)(sizeof flags / sizeof flags[0]); g++) {
                printf("calc %s %s \"%ls\"", font_names[f], flag_names[g], texts1399[t]);
                for (int w = 20; w <= 80; w++) {
                    RECT r = {0, 0, w, 200};
                    DrawTextW(dc, texts1399[t], -1, &r, flags[g] | DT_CALCRECT);
                    printf(" %d:%ld,%ld,%ld", w, r.left, r.right, r.bottom);
                }
                printf("\n");
            }
        }
        SelectObject(dc, old);
    }
    ReleaseDC(0, dc);
}

static void lv1399_list(void) {
    HIMAGELIST s32 = images(32);
    HFONT tahoma = CreateFontW(-11, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Tahoma");
    for (int f = 0; f < 2; f++)
        for (int s = 28; s <= 80; s++) {
            printf("spacing %d font %s\n", s, f ? "tahoma8" : "own");
            HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | LVS_ICON, 10, 10, 600, 400, top, 0, GetModuleHandleW(0), 0);
            if (f)
                SendMessageW(lv, WM_SETFONT, (WPARAM)tahoma, TRUE);
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)s32);
            SendMessageW(lv, LVM_SETICONSPACING, 0, MAKELPARAM(s, 0xFFFF));
            for (int i = 0; i < TEXTS1399; i++) {
                LVITEMW it;
                memset(&it, 0, sizeof it);
                it.mask = LVIF_TEXT | LVIF_IMAGE;
                it.iItem = i;
                it.pszText = (WCHAR *)texts1399[i];
                SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
            }
            spin(20);
            for (int pass = 0; pass < 2; pass++) {
                if (pass)
                    SetFocus(lv);
                for (int i = 0; i < TEXTS1399; i++) {
                    if (pass) {
                        LVITEMW st;
                        memset(&st, 0, sizeof st);
                        st.stateMask = LVIS_FOCUSED;
                        st.state = LVIS_FOCUSED;
                        SendMessageW(lv, LVM_SETITEMSTATE, i, (LPARAM)&st);
                    }
                    RECT l, b;
                    rect_of(lv, i, LVIR_LABEL, &l);
                    rect_of(lv, i, LVIR_BOUNDS, &b);
                    printf("  %s%d \"%ls\" label %ld %ld %ld %ld bounds %ld %ld %ld %ld\n", pass ? "focused " : "", i, texts1399[i], l.left, l.top, l.right, l.bottom, b.left, b.top, b.right, b.bottom);
                }
            }
            DestroyWindow(lv);
        }
}

/* lv1207 (#1207, both versions): where LVM_ARRANGE (and LVS_AUTOARRANGE)
 * puts large and small icons with the origin moved first, by
 * LVM_SCROLL or by an item put left and SB_LEFT, in rows and in
 * columns (LVS_ALIGNLEFT): lv1085's state and places lines before and
 * after; then LVM_SCROLL and the bars' ends after it. */
static void lv1207(void) {
    HIMAGELIST s16 = images(16), s32 = images(32);
    static const struct {
        const char *name;
        DWORD style;
        int w, h, count;
    } lists[] = {
        {"190 x 90, 12 items, LVS_ALIGNLEFT", LVS_ALIGNLEFT, 190, 90, 12},
        {"190 x 150, 6 items", 0, 190, 150, 6},
        {"130 x 70, 8 items", 0, 130, 70, 8},
        {"190 x 90, 12 items, LVS_ALIGNLEFT | LVS_AUTOARRANGE", LVS_ALIGNLEFT | LVS_AUTOARRANGE, 190, 90, 12},
    };
    static const char *const pres[] = {"after 35,20", "after 3,0", "item 3 at -50,-40, SB_TOP, SB_LEFT", "item 3 at -50,-40, SB_TOP, SB_LEFT, after 20,10", "after 0,30, SB_RIGHT"};
    for (int v = 0; v < 2; v++)
        for (int i = 0; i < (int)(sizeof lists / sizeof lists[0]); i++)
            for (int p = 0; p < 5; p++) {
                printf("lv1207 %s, %s, %s\n", v ? "LVS_SMALLICON" : "LVS_ICON", lists[i].name, pres[p]);
                HWND lv = make1085((v ? LVS_SMALLICON : LVS_ICON) | lists[i].style, lists[i].w, lists[i].h, 0, s16, s32, lists[i].count);
                POINT aside = {-50, -40}, back = {30, 20};
                switch (p) {
                case 0: SendMessageW(lv, LVM_SCROLL, 35, 20); break;
                case 1: SendMessageW(lv, LVM_SCROLL, 3, 0); break;
                case 2: case 3:
                    SendMessageW(lv, LVM_SETITEMPOSITION32, 3, (LPARAM)&aside);
                    SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
                    SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
                    if (p == 3)
                        SendMessageW(lv, LVM_SCROLL, 20, 10);
                    SendMessageW(lv, LVM_SETITEMPOSITION32, 3, (LPARAM)&back);
                    break;
                case 4:
                    SendMessageW(lv, LVM_SCROLL, 0, 30);
                    SendMessageW(lv, WM_HSCROLL, SB_RIGHT, 0);
                    break;
                }
                state1085("before", lv);
                places1085("before", lv);
                if (lists[i].style & LVS_AUTOARRANGE)
                    fill1085(lv, 1);
                else
                    SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
                state1085("arranged", lv);
                places1085("arranged", lv);
                SendMessageW(lv, LVM_SCROLL, 6, 6);
                state1085("LVM_SCROLL 6,6", lv);
                SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
                SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
                state1085("SB_LEFT, SB_TOP", lv);
                SendMessageW(lv, LVM_SCROLL, -4, -4);
                state1085("LVM_SCROLL -4,-4", lv);
                DestroyWindow(lv);
            }
}

/* lv1275b: the list view's columns for every dx from -(3 columns + 3)
 * to 3 columns + 3, from 0, 1, 3 and 5 columns across (each step from a
 * list sent LVM_SCROLL(-100000, 0) and then LVM_SCROLL(start columns'
 * pixels, 0)): "dx:columns moved", in Segoe UI 9 and Tahoma 8 with no
 * small images and small images of 16. */
static void lv1275b(void) {
    static const struct {
        const WCHAR *face;
        int height;
        const char *name;
    } fonts[] = {{L"Segoe UI", -12, "Segoe UI 9"}, {L"Tahoma", -11, "Tahoma 8"}};
    HIMAGELIST lists[2] = {0, images(16)};
    static const int starts[] = {0, 1, 3, 5};
    for (int f = 0; f < 2; f++) {
        HFONT font = CreateFontW(fonts[f].height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, fonts[f].face);
        for (int s = 0; s < 2; s++) {
            HWND lv = make1275(LVS_LIST, font, lists[s]);
            RECT b0;
            rect_of(lv, 0, LVIR_BOUNDS, &b0);
            int column = 0;
            for (int i = 1; i < 100; i++) {
                RECT b;
                rect_of(lv, i, LVIR_BOUNDS, &b);
                if (b.left > b0.left) {
                    column = b.left - b0.left;
                    break;
                }
            }
            for (int k = 0; k < 4; k++) {
                printf("lv1275b list, %s, images %d, column %d, from %d:", fonts[f].name, s ? 16 : 0, column, starts[k]);
                for (int dx = -(3 * column + 3); dx <= 3 * column + 3; dx++) {
                    SendMessageW(lv, LVM_SCROLL, -100000, 0);
                    SendMessageW(lv, LVM_SCROLL, starts[k] * column, 0);
                    int before = GetScrollPos(lv, SB_HORZ);
                    SendMessageW(lv, LVM_SCROLL, dx, 0);
                    printf(" %d:%d", dx, GetScrollPos(lv, SB_HORZ) - before);
                }
                printf("\n");
            }
            DestroyWindow(lv);
        }
        DeleteObject(font);
    }
}

/* lv1313: a report and a list view's rows from their font and images.
 * Each line: the font's TEXTMETRIC (height, ascent, descent, internal
 * and external leading) as a DC with it selected answers, the header's
 * height, item 0's LVIR_BOUNDS, item 1's top, LVM_GETCOUNTPERPAGE,
 * LVM_APPROXIMATEVIEWRECT of the 3 items and LVM_GETITEMSPACING(TRUE),
 * for a list 300 x 200 with 3 items (a column of 100 in report view).
 * "lv1313 fonts": Segoe UI, Tahoma, Arial, Courier New and MS Sans
 * Serif at -8 to -32, normal and bold, with no small images and small
 * images of 16 and 32. "lv1313 extras": a few of them with
 * LVS_EX_GRIDLINES, LVM_SETEXTENDEDLISTVIEWSTYLE of nothing, state
 * images of 16, 24 and 40, the Explorer theme before and after the font,
 * LVM_SETICONSPACING of 60 x 60. "lv1313 default": no font, WM_SETFONT
 * of WM_GETFONT's handle, of the stock fonts, a font then NULL, with
 * GetObject of the handle WM_GETFONT answers. */
static void tm1313(HFONT font, TEXTMETRICW *tm) {
    HDC dc = GetDC(0);
    HGDIOBJ old = SelectObject(dc, font ? (HGDIOBJ)font : GetStockObject(SYSTEM_FONT));
    memset(tm, 0, sizeof *tm);
    GetTextMetricsW(dc, tm);
    SelectObject(dc, old);
    ReleaseDC(0, dc);
}

static HWND make1313(DWORD view, int explorer) {
    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | view, 10, 10, 300, 200, top, 0, GetModuleHandleW(0), 0);
    if (explorer)
        SetWindowTheme(lv, L"Explorer", 0);
    return lv;
}

static void fill1313(HWND lv, DWORD view) {
    if (view == LVS_REPORT) {
        LVCOLUMNW c;
        memset(&c, 0, sizeof c);
        c.mask = LVCF_WIDTH | LVCF_TEXT;
        c.cx = 100;
        c.pszText = L"Name";
        SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
    }
    for (int i = 0; i < 3; i++) {
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT | LVIF_IMAGE;
        it.iItem = i;
        it.pszText = (LPWSTR)names[i];
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
    }
}

static void line1313(const char *what, HWND lv, HFONT font) {
    TEXTMETRICW tm;
    tm1313(font, &tm);
    RECT r0, r1, hr;
    rect_of(lv, 0, LVIR_BOUNDS, &r0);
    rect_of(lv, 1, LVIR_BOUNDS, &r1);
    HWND header = (HWND)SendMessageW(lv, LVM_GETHEADER, 0, 0);
    int hh = 0;
    if (header && IsWindowVisible(header) && GetWindowRect(header, &hr))
        hh = hr.bottom - hr.top;
    DWORD approx = (DWORD)SendMessageW(lv, LVM_APPROXIMATEVIEWRECT, (WPARAM)-1, MAKELPARAM(-1, -1));
    DWORD spacing = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, TRUE, 0);
    printf("lv1313 %s: tm %ld %ld %ld %ld %ld; header %d; row0 %ld %ld %ld %ld; row1 %ld; per page %d; approx %d %d; spacing %d %d\n", what, tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading, hh, r0.left, r0.top, r0.right, r0.bottom, r1.top, (int)SendMessageW(lv, LVM_GETCOUNTPERPAGE, 0, 0), LOWORD(approx), HIWORD(approx), LOWORD(spacing), HIWORD(spacing));
}

static const char *view1313(DWORD view) {
    return view == LVS_REPORT ? "report" : "list";
}

static void lv1313_fonts(void) {
    static const WCHAR *const faces[] = {L"Segoe UI", L"Tahoma", L"Arial", L"Courier New", L"MS Sans Serif"};
    static const char *const faces8[] = {"Segoe UI", "Tahoma", "Arial", "Courier New", "MS Sans Serif"};
    HIMAGELIST lists[3] = {0, images(16), images(32)};
    static const int sizes[3] = {0, 16, 32};
    static const DWORD views[2] = {LVS_REPORT, LVS_LIST};
    for (int f = 0; f < 5; f++)
        for (int weight = FW_NORMAL; weight <= FW_BOLD; weight += FW_BOLD - FW_NORMAL)
            for (int h = -8; h >= -32; h--) {
                HFONT font = CreateFontW(h, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, faces[f]);
                for (int v = 0; v < 2; v++)
                    for (int s = 0; s < 3; s++) {
                        HWND lv = make1313(views[v], 0);
                        SendMessageW(lv, WM_SETFONT, (WPARAM)font, TRUE);
                        if (lists[s])
                            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)lists[s]);
                        fill1313(lv, views[v]);
                        char what[160];
                        sprintf(what, "%s %d %s, %s, small %d", faces8[f], h, weight == FW_BOLD ? "bold" : "normal", view1313(views[v]), sizes[s]);
                        line1313(what, lv, font);
                        DestroyWindow(lv);
                    }
                DeleteObject(font);
            }
}

static void lv1313_extras(void) {
    static const struct {
        const WCHAR *face;
        int height, weight;
        const char *name;
    } fonts[] = {{L"Segoe UI", -12, FW_NORMAL, "Segoe UI -12"}, {L"Tahoma", -11, FW_NORMAL, "Tahoma -11"}, {L"Arial", -27, FW_NORMAL, "Arial -27"}, {L"Arial", -20, FW_NORMAL, "Arial -20"}, {L"Courier New", -20, FW_NORMAL, "Courier New -20"}, {L"MS Sans Serif", -11, FW_NORMAL, "MS Sans Serif -11"}, {L"Segoe UI", -24, FW_BOLD, "Segoe UI -24 bold"}};
    HIMAGELIST lists[3] = {0, images(16), images(32)};
    static const int sizes[3] = {0, 16, 32};
    HIMAGELIST states[3] = {images(16), images(24), images(40)};
    static const DWORD views[2] = {LVS_REPORT, LVS_LIST};
    static const char *const extras[] = {"gridlines", "ex style of nothing", "state 16", "state 24", "state 40", "Explorer before the font", "Explorer after the font", "icon spacing 60 x 60", "gridlines before the font"};
    for (int f = 0; f < (int)(sizeof fonts / sizeof fonts[0]); f++) {
        HFONT font = CreateFontW(fonts[f].height, 0, 0, 0, fonts[f].weight, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, fonts[f].face);
        for (int v = 0; v < 2; v++)
            for (int s = 0; s < 3; s++)
                for (int e = 0; e < (int)(sizeof extras / sizeof extras[0]); e++) {
                    HWND lv = make1313(views[v], e == 5);
                    if (e == 8)
                        SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_GRIDLINES, LVS_EX_GRIDLINES);
                    SendMessageW(lv, WM_SETFONT, (WPARAM)font, TRUE);
                    if (e == 6)
                        SetWindowTheme(lv, L"Explorer", 0);
                    if (lists[s])
                        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)lists[s]);
                    if (e == 0)
                        SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_GRIDLINES, LVS_EX_GRIDLINES);
                    if (e == 1)
                        SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, 0);
                    if (e >= 2 && e <= 4)
                        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_STATE, (LPARAM)states[e - 2]);
                    if (e == 7)
                        SendMessageW(lv, LVM_SETICONSPACING, 0, MAKELPARAM(60, 60));
                    fill1313(lv, views[v]);
                    char what[200];
                    sprintf(what, "%s, %s, small %d, %s", fonts[f].name, view1313(views[v]), sizes[s], extras[e]);
                    line1313(what, lv, font);
                    DestroyWindow(lv);
                }
        DeleteObject(font);
    }
}

static void lv1313_default(void) {
    HIMAGELIST lists[3] = {0, images(16), images(32)};
    static const int sizes[3] = {0, 16, 32};
    static const DWORD views[2] = {LVS_REPORT, LVS_LIST};
    static const char *const cases[] = {"no font", "WM_SETFONT of WM_GETFONT's", "WM_SETFONT of 0", "SYSTEM_FONT", "DEFAULT_GUI_FONT", "ANSI_VAR_FONT", "Segoe UI -12 then NULL", "Arial -27 then NULL", "WM_GETFONT's then NULL", "Segoe UI -12 made", "no font, items first, then WM_SETFONT of WM_GETFONT's"};
    for (int v = 0; v < 2; v++)
        for (int s = 0; s < 3; s++)
            for (int c = 0; c < (int)(sizeof cases / sizeof cases[0]); c++) {
                HWND lv = make1313(views[v], 0);
                HFONT made = 0;
                if (c == 10) {
                    fill1313(lv, views[v]);
                    SendMessageW(lv, WM_SETFONT, SendMessageW(lv, WM_GETFONT, 0, 0), TRUE);
                }
                if (c == 1 || c == 8)
                    SendMessageW(lv, WM_SETFONT, SendMessageW(lv, WM_GETFONT, 0, 0), TRUE);
                if (c == 2)
                    SendMessageW(lv, WM_SETFONT, 0, TRUE);
                if (c == 3)
                    SendMessageW(lv, WM_SETFONT, (WPARAM)GetStockObject(SYSTEM_FONT), TRUE);
                if (c == 4)
                    SendMessageW(lv, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), TRUE);
                if (c == 5)
                    SendMessageW(lv, WM_SETFONT, (WPARAM)GetStockObject(ANSI_VAR_FONT), TRUE);
                if (c == 6 || c == 9)
                    made = CreateFontW(-12, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Segoe UI");
                if (c == 7)
                    made = CreateFontW(-27, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Arial");
                if (made)
                    SendMessageW(lv, WM_SETFONT, (WPARAM)made, TRUE);
                if (c == 6 || c == 7 || c == 8)
                    SendMessageW(lv, WM_SETFONT, 0, TRUE);
                if (lists[s])
                    SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)lists[s]);
                if (c != 10)
                    fill1313(lv, views[v]);
                HFONT answer = (HFONT)SendMessageW(lv, WM_GETFONT, 0, 0);
                LOGFONTW lf;
                memset(&lf, 0, sizeof lf);
                int got = GetObjectW(answer, sizeof lf, &lf);
                char what[240];
                sprintf(what, "%s, %s, small %d (WM_GETFONT: %s, GetObject %d, %ld %ld, %ls)", cases[c], view1313(views[v]), sizes[s], answer ? "a font" : "0", got, lf.lfHeight, lf.lfWeight, lf.lfFaceName);
                /* (The font measured: the one WM_GETFONT answers when it
                 * still names one, else the system font.) */
                line1313(what, lv, got ? answer : 0);
                DestroyWindow(lv);
                if (made)
                    DeleteObject(made);
            }
}

/* lv1259 (#1259, both versions): how a report view draws item 0's label
 * in many fonts. The list's module's imports of the GDI and USER text
 * calls are patched to log each call (its point, options, rectangle,
 * text and the DC's alignment, extra and origins) during one paint of
 * item 0 not selected, with the font's metrics and the first characters'
 * ABC widths beside them. */
static int logging1259;

static void dc1259(HDC dc) {
    POINT wo = {0, 0}, vo = {0, 0};
    GetWindowOrgEx(dc, &wo);
    GetViewportOrgEx(dc, &vo);
    printf(" align %x extra %d map %d window %ld,%ld viewport %ld,%ld bk %d\n", GetTextAlign(dc), GetTextCharacterExtra(dc), GetMapMode(dc), wo.x, wo.y, vo.x, vo.y, GetBkMode(dc));
}

typedef BOOL(WINAPI *ext_t1259)(HDC, int, int, UINT, const RECT *, LPCWSTR, UINT, const INT *);
typedef BOOL(WINAPI *out_t1259)(HDC, int, int, LPCWSTR, int);
typedef int(WINAPI *draw_t1259)(HDC, LPCWSTR, int, LPRECT, UINT);
typedef int(WINAPI *drawex_t1259)(HDC, LPWSTR, int, LPRECT, UINT, LPDRAWTEXTPARAMS);
typedef BOOL(WINAPI *extent_t1259)(HDC, LPCWSTR, int, LPSIZE);
static ext_t1259 real_ext1259;
static out_t1259 real_out1259;
static draw_t1259 real_draw1259;
static drawex_t1259 real_drawex1259;
static extent_t1259 real_extent1259;

static BOOL WINAPI ext1259(HDC dc, int x, int y, UINT o, const RECT *r, LPCWSTR s, UINT c, const INT *dx) {
    if (logging1259) {
        int sum = 0;
        for (UINT i = 0; dx && s && i < c; i++)
            sum += dx[i];
        printf("    ExtTextOutW %d,%d options %x", x, y, o);
        if (r)
            printf(" rect %ld %ld %ld %ld", r->left, r->top, r->right, r->bottom);
        printf(" '%.*ls' dx %s %d", s ? (int)c : 0, s ? s : L"", dx ? "yes" : "no", sum);
        dc1259(dc);
    }
    return real_ext1259(dc, x, y, o, r, s, c, dx);
}

static BOOL WINAPI out1259(HDC dc, int x, int y, LPCWSTR s, int c) {
    if (logging1259) {
        printf("    TextOutW %d,%d '%.*ls'", x, y, c, s);
        dc1259(dc);
    }
    return real_out1259(dc, x, y, s, c);
}

static int WINAPI draw1259(HDC dc, LPCWSTR s, int c, LPRECT r, UINT f) {
    if (logging1259) {
        printf("    DrawTextW rect %ld %ld %ld %ld flags %x '%.*ls'", r->left, r->top, r->right, r->bottom, f, c < 0 ? lstrlenW(s) : c, s);
        dc1259(dc);
    }
    return real_draw1259(dc, s, c, r, f);
}

static int WINAPI drawex1259(HDC dc, LPWSTR s, int c, LPRECT r, UINT f, LPDRAWTEXTPARAMS p) {
    if (logging1259) {
        printf("    DrawTextExW rect %ld %ld %ld %ld flags %x '%.*ls'", r->left, r->top, r->right, r->bottom, f, c < 0 ? lstrlenW(s) : c, s);
        if (p)
            printf(" margins %d %d tab %d", p->iLeftMargin, p->iRightMargin, p->iTabLength);
        dc1259(dc);
    }
    return real_drawex1259(dc, s, c, r, f, p);
}

static BOOL WINAPI extent1259(HDC dc, LPCWSTR s, int c, LPSIZE size) {
    BOOL ok = real_extent1259(dc, s, c, size);
    if (logging1259)
        printf("    GetTextExtentPoint32W '%.*ls' %ld x %ld\n", c, s, size->cx, size->cy);
    return ok;
}

static void *hook_for1259(const char *name) {
    if (!strcmp(name, "ExtTextOutW"))
        return (void *)ext1259;
    if (!strcmp(name, "TextOutW"))
        return (void *)out1259;
    if (!strcmp(name, "DrawTextW"))
        return (void *)draw1259;
    if (!strcmp(name, "DrawTextExW"))
        return (void *)drawex1259;
    if (!strcmp(name, "GetTextExtentPoint32W"))
        return (void *)extent1259;
    return 0;
}

static void patch_table1259(BYTE *base, IMAGE_THUNK_DATA *names, IMAGE_THUNK_DATA *iat, const char *dll) {
    for (; names->u1.AddressOfData; names++, iat++) {
        if (IMAGE_SNAP_BY_ORDINAL(names->u1.Ordinal))
            continue;
        IMAGE_IMPORT_BY_NAME *n = (IMAGE_IMPORT_BY_NAME *)(base + names->u1.AddressOfData);
        void *mine = hook_for1259((const char *)n->Name);
        if (!mine)
            continue;
        DWORD old;
        VirtualProtect(&iat->u1.Function, sizeof iat->u1.Function, PAGE_READWRITE, &old);
        iat->u1.Function = (ULONG_PTR)mine;
        VirtualProtect(&iat->u1.Function, sizeof iat->u1.Function, old, &old);
        printf("  hooked %s from %s\n", (const char *)n->Name, dll);
    }
}

static void patch1259(HMODULE module) {
    BYTE *base = (BYTE *)module;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_DATA_DIRECTORY dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    for (IMAGE_IMPORT_DESCRIPTOR *imp = (IMAGE_IMPORT_DESCRIPTOR *)(base + dir.VirtualAddress); dir.VirtualAddress && imp->Name; imp++)
        if (imp->OriginalFirstThunk)
            patch_table1259(base, (IMAGE_THUNK_DATA *)(base + imp->OriginalFirstThunk), (IMAGE_THUNK_DATA *)(base + imp->FirstThunk), (const char *)(base + imp->Name));
    IMAGE_DATA_DIRECTORY delay = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT];
    for (IMAGE_DELAYLOAD_DESCRIPTOR *d = (IMAGE_DELAYLOAD_DESCRIPTOR *)(base + delay.VirtualAddress); delay.VirtualAddress && d->DllNameRVA; d++)
        patch_table1259(base, (IMAGE_THUNK_DATA *)(base + d->ImportNameTableRVA), (IMAGE_THUNK_DATA *)(base + d->ImportAddressTableRVA), (const char *)(base + d->DllNameRVA));
}

/* (lv1259: the first column of ink in a DIB of 400 x 60, from x 0 and
 * rows top..bottom, or -1.) */
static int first_ink1259(const DWORD *bits, int top, int bottom) {
    for (int x = 0; x < 400; x++)
        for (int y = top; y < bottom; y++)
            if ((bits[y * 400 + x] & 0xFFFFFF) != 0xFFFFFF)
                return x;
    return -1;
}

/* (lv1259: WM_PRINTCLIENT of the list into a DIB, its calls logged and
 * the first ink of item 0's label row; then in the same kind of DIB the
 * text drawn at x 100 by TextOutW, ExtTextOutW and ExtTextOutW with
 * ETO_CLIPPED to x 98.., each's first ink less 100.) */
static void print1259(HWND lv, HFONT font, const WCHAR *text, const RECT *label) {
    HDC dc = CreateCompatibleDC(0);
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 400;
    bi.bmiHeader.biHeight = -60;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits = 0;
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    RECT all = {0, 0, 400, 60};
    FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
    logging1259 = 1;
    SendMessageW(lv, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
    logging1259 = 0;
    GdiFlush();
    int printed = first_ink1259(bits, label->top, label->bottom < 60 ? label->bottom : 60);
    HGDIOBJ old_font = SelectObject(dc, font);
    SetTextColor(dc, RGB(0, 0, 0));
    SetBkMode(dc, TRANSPARENT);
    int ways[3];
    for (int way = 0; way < 3; way++) {
        FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
        RECT clip = {98, 0, 300, 40};
        if (way == 0)
            real_out1259(dc, 100, 4, text, lstrlenW(text));
        else
            real_ext1259(dc, 100, 4, way == 2 ? ETO_CLIPPED : 0, way == 2 ? &clip : 0, text, lstrlenW(text), 0);
        GdiFlush();
        int x = first_ink1259(bits, 0, 60);
        ways[way] = x < 0 ? -999 : x - 100;
    }
    printf("  printed: first ink %d (label %ld); TextOutW %d ExtTextOutW %d clipped %d\n", printed, label->left, ways[0], ways[1], ways[2]);
    SelectObject(dc, old_font);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
}

static void lv1259(void) {
    static const struct {
        const WCHAR *face;
        int height, weight;
    } fonts[] = {
        {L"Tahoma", -8, 400}, {L"Tahoma", -9, 400}, {L"Tahoma", -10, 400}, {L"Tahoma", -11, 400}, {L"Tahoma", -12, 400}, {L"Tahoma", -13, 400},
        {L"Tahoma", -14, 400}, {L"Tahoma", -16, 400}, {L"Tahoma", -20, 400}, {L"Tahoma", -11, 700},
        {L"Segoe UI", -9, 400}, {L"Segoe UI", -11, 400}, {L"Segoe UI", -12, 400}, {L"Segoe UI", -13, 400}, {L"Segoe UI", -15, 400}, {L"Segoe UI", -20, 400},
        {L"Arial", -11, 400}, {L"Arial", -12, 400}, {L"Arial", -13, 400}, {L"Arial", -20, 400}, {L"Verdana", -11, 400},
        {L"Microsoft Sans Serif", -11, 400}, {L"MS Sans Serif", -11, 400}, {L"Courier New", -11, 400}, {L"Courier New", -13, 400},
        {L"Times New Roman", -11, 400}, {L"Times New Roman", -13, 400},
    };
    static const WCHAR *const texts[] = {L"Item 0", L"W", L"jW"};
    HMODULE gdi = GetModuleHandleW(L"gdi32.dll"), user = GetModuleHandleW(L"user32.dll");
    real_ext1259 = (ext_t1259)GetProcAddress(gdi, "ExtTextOutW");
    real_out1259 = (out_t1259)GetProcAddress(gdi, "TextOutW");
    real_extent1259 = (extent_t1259)GetProcAddress(gdi, "GetTextExtentPoint32W");
    real_draw1259 = (draw_t1259)GetProcAddress(user, "DrawTextW");
    real_drawex1259 = (drawex_t1259)GetProcAddress(user, "DrawTextExW");
    int patched = 0;
    for (int f = 0; f < (int)(sizeof fonts / sizeof fonts[0]); f++) {
        HWND lv = make(LVS_REPORT, 300, 200, 0, 0, 1, 0);
        if (!patched) {
            HMODULE module = (HMODULE)GetClassLongPtrW(lv, GCLP_HMODULE);
            WCHAR path[MAX_PATH];
            GetModuleFileNameW(module, path, MAX_PATH);
            printf("lv1259: list module %ls\n", path);
            patch1259(module);
            patched = 1;
        }
        HFONT font = CreateFontW(fonts[f].height, 0, 0, 0, fonts[f].weight, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, fonts[f].face);
        SendMessageW(lv, WM_SETFONT, (WPARAM)font, TRUE);
        spin(20);
        HDC dc = GetDC(lv);
        HGDIOBJ old = SelectObject(dc, font);
        TEXTMETRICW tm;
        GetTextMetricsW(dc, &tm);
        WCHAR face[LF_FACESIZE];
        GetTextFaceW(dc, LF_FACESIZE, face);
        printf("font %ls %d weight %d: face %ls height %ld ascent %ld ave %ld max %ld overhang %ld pitch %x\n", fonts[f].face, fonts[f].height, fonts[f].weight, face, tm.tmHeight, tm.tmAscent, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmOverhang, tm.tmPitchAndFamily);
        for (int t = 0; t < (int)(sizeof texts / sizeof texts[0]); t++) {
            ABC abc = {0, 0, 0};
            BOOL got = GetCharABCWidthsW(dc, texts[t][0], texts[t][0], &abc);
            SIZE extent = {0, 0};
            real_extent1259(dc, texts[t], lstrlenW(texts[t]), &extent);
            LVITEMW item;
            memset(&item, 0, sizeof item);
            item.iSubItem = 0;
            item.pszText = (WCHAR *)texts[t];
            SendMessageW(lv, LVM_SETITEMTEXTW, 0, (LPARAM)&item);
            spin(20);
            RECT bounds, label;
            rect_of(lv, 0, LVIR_BOUNDS, &bounds);
            rect_of(lv, 0, LVIR_LABEL, &label);
            printf("  text '%ls' extent %ld first abc %s %d %u %d bounds %ld %ld %ld %ld label %ld %ld %ld %ld\n", texts[t], extent.cx, got ? "" : "(none)", abc.abcA, abc.abcB, abc.abcC, bounds.left, bounds.top, bounds.right, bounds.bottom, label.left, label.top, label.right, label.bottom);
            logging1259 = 1;
            RedrawWindow(lv, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW);
            logging1259 = 0;
            print1259(lv, font, texts[t], &label);
        }
        SelectObject(dc, old);
        ReleaseDC(lv, dc);
        DestroyWindow(lv);
        DeleteObject(font);
    }
}

static void lv1271(void);
static void lv1508(void);
static void lv1243(int b);
static void lv1524(int b);
static void lv1526(void);
static void lv1525(int b);
static void lv1541(void);
static void lv1541b(void);
static void lv1541c(void);

int main(int argc, char **argv) {
    setvbuf(stdout, 0, _IONBF, 0);
    if (argc > 1 && !strcmp(argv[1], "lv1313"))
        watch_ms = 1200000;
    if (argc > 1 && (!strcmp(argv[1], "lv1275") || !strcmp(argv[1], "lv1300")))
        watch_ms = 900000;
    /* (lv1237's clicks wait out the double-click time.) */
    if (argc > 1 && (!strcmp(argv[1], "lv1237") || !strcmp(argv[1], "lv1243") || !strcmp(argv[1], "lv1526") || !strcmp(argv[1], "lv1541")))
        watch_ms = 900000;
    if (argc > 1 && !strcmp(argv[1], "lv1525"))
        watch_ms = 2100000;
    CreateThread(0, 0, watchdog, 0, 0, 0);
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = argc > 1 && !strcmp(argv[1], "hd1288") ? parent1288 : argc > 1 && (!strcmp(argv[1], "lv1237") || !strcmp(argv[1], "lv1243") || !strcmp(argv[1], "lv1524") || !strcmp(argv[1], "lv1526") || !strcmp(argv[1], "lv1525") || !strcmp(argv[1], "lv1541")) ? parent1237 : argc > 1 && (!strcmp(argv[1], "lv1298") || !strcmp(argv[1], "lv1318") || !strcmp(argv[1], "lv1329")) ? parent1298 : DefWindowProcW;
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
    if (argc > 1 && !strcmp(argv[1], "lv1313")) {
        printf("lv1313 default\n");
        lv1313_default();
        printf("lv1313 extras\n");
        lv1313_extras();
        printf("lv1313 fonts\n");
        lv1313_fonts();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1085")) {
        lv1085();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1087")) {
        lv1087();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1084")) {
        lv1084();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && (!strcmp(argv[1], "lv1084b") || !strcmp(argv[1], "lv1186"))) {
        origins1186 = !strcmp(argv[1], "lv1186");
        lv1084b();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1125")) {
        lv1125(runs1125, (int)(sizeof runs1125 / sizeof runs1125[0]), "Vsmall E S16 S0 L16 X16 X0 Vlist Vsmall Mreport Msmall C1 C0");
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1124")) {
        parts1124 = 1;
        lv1125(runs1124, (int)(sizeof runs1124 / sizeof runs1124[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1205")) {
        parts1124 = parts1205 = 1;
        lv1125(runs1205, (int)(sizeof runs1205 / sizeof runs1205[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1187")) {
        parts1187 = 1;
        printf("lv1066: %d-bit\n", (int)(sizeof(void *) * 8));
        lv1125(runs1187, (int)(sizeof runs1187 / sizeof runs1187[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && (!strcmp(argv[1], "lv1201") || !strcmp(argv[1], "lv1201b"))) {
        parts1124 = parts1205 = parts1201 = 1;
        if (argv[1][6])
            lv1125(runs1201b, (int)(sizeof runs1201b / sizeof runs1201b[0]), 0);
        else
            lv1125(runs1201, (int)(sizeof runs1201 / sizeof runs1201[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1219")) {
        parts1124 = parts1205 = parts1201 = parts1219 = 1;
        lv1125(runs1219, (int)(sizeof runs1219 / sizeof runs1219[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1308")) {
        parts1124 = round1308 = 1;
        lv1125(runs1308, (int)(sizeof runs1308 / sizeof runs1308[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1245")) {
        parts1124 = 1;
        lv1125(runs1245, (int)(sizeof runs1245 / sizeof runs1245[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1249")) {
        parts1124 = parts1205 = parts1201 = parts1219 = parts1236 = parts1249 = 1;
        SetForegroundWindow(top);
        SetCursorPos(5, 5);
        spin(100);
        printf("lv1249: foreground %d\n", GetForegroundWindow() == top);
        lv1125(runs1249, (int)(sizeof runs1249 / sizeof runs1249[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1259")) {
        lv1259();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1276")) {
        lv1276();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "hd1288")) {
        INITCOMMONCONTROLSEX hicc = {sizeof hicc, ICC_LISTVIEW_CLASSES | ICC_WIN95_CLASSES};
        InitCommonControlsEx(&hicc);
        if (argc > 2 && !strcmp(argv[2], "b"))
            hd1288b();
        else
            hd1288();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1278")) {
        INITCOMMONCONTROLSEX hicc = {sizeof hicc, ICC_LISTVIEW_CLASSES | ICC_WIN95_CLASSES};
        InitCommonControlsEx(&hicc);
        lv1278();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1277")) {
        lv1277();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1265")) {
        lv1265();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1207")) {
        lv1207();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1399")) {
        lv1399_drawtext();
        lv1399_list();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1271")) {
        lv1271();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1243")) {
        SetForegroundWindow(top);
        spin(100);
        printf("lv1243: double-click time %u, foreground %d\n", GetDoubleClickTime(), GetForegroundWindow() == top);
        lv1243(argc > 2 && !strcmp(argv[2], "b"));
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1524")) {
        lv1524(argc > 2 && !strcmp(argv[2], "b"));
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1525")) {
        SetForegroundWindow(top);
        spin(100);
        printf("lv1525: double-click time %u, foreground %d, pointer size %d\n", GetDoubleClickTime(), GetForegroundWindow() == top, (int)sizeof(void *));
        lv1525(argc > 2 && !strcmp(argv[2], "b"));
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1526")) {
        SetForegroundWindow(top);
        spin(100);
        printf("lv1526: double-click time %u, foreground %d\n", GetDoubleClickTime(), GetForegroundWindow() == top);
        lv1526();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1541")) {
        SetForegroundWindow(top);
        spin(100);
        printf("lv1541: foreground %d\n", GetForegroundWindow() == top);
        if (argc > 2 && !strcmp(argv[2], "b"))
            lv1541b();
        else if (argc > 2 && !strcmp(argv[2], "c"))
            lv1541c();
        else
            lv1541();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1508")) {
        lv1508();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1358")) {
        lv1358();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1312")) {
        lv1312();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1332")) {
        lv1332();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1300")) {
        lv1300();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1275")) {
        if (argv[2] && !strcmp(argv[2], "b"))
            lv1275b();
        else
            lv1275();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1260")) {
        lv1260();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && (!strcmp(argv[1], "lv1263") || !strcmp(argv[1], "lv1273") || !strcmp(argv[1], "lv1284") || !strcmp(argv[1], "lv1298") || !strcmp(argv[1], "lv1318") || !strcmp(argv[1], "lv1329") || !strcmp(argv[1], "lv1286"))) {
        int r1273 = !strcmp(argv[1], "lv1273"), r1284 = !strcmp(argv[1], "lv1284"), r1298 = !strcmp(argv[1], "lv1298"), r1318 = !strcmp(argv[1], "lv1318"), r1329 = !strcmp(argv[1], "lv1329"), r1286 = !strcmp(argv[1], "lv1286");
        parts1124 = parts1205 = parts1201 = parts1219 = parts1236 = parts1249 = 1;
        SetForegroundWindow(top);
        SetCursorPos(5, 5);
        spin(100);
        printf("%s: foreground %d uistate %u\n", argv[1], GetForegroundWindow() == top, (UINT)SendMessageW(top, WM_QUERYUISTATE, 0, 0));
        if (r1286) {
            plain1286();
            lv1125(runs1286, (int)(sizeof runs1286 / sizeof runs1286[0]), 0);
        } else if (r1329)
            lv1125(runs1329, (int)(sizeof runs1329 / sizeof runs1329[0]), 0);
        else if (r1318)
            lv1125(runs1318, (int)(sizeof runs1318 / sizeof runs1318[0]), 0);
        else if (r1298 && argc > 2 && !strcmp(argv[2], "b"))
            lv1125(runs1298b, (int)(sizeof runs1298b / sizeof runs1298b[0]), 0);
        else if (r1298)
            lv1125(runs1298, (int)(sizeof runs1298 / sizeof runs1298[0]), 0);
        else if (r1284)
            lv1125(runs1284, (int)(sizeof runs1284 / sizeof runs1284[0]), 0);
        else if (r1273)
            lv1125(runs1273, (int)(sizeof runs1273 / sizeof runs1273[0]), 0);
        else
            lv1125(runs1263, (int)(sizeof runs1263 / sizeof runs1263[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1299")) {
        parts1124 = parts1205 = 1;
        if (argc > 2 && !strcmp(argv[2], "b"))
            lv1125(runs1299b, (int)(sizeof runs1299b / sizeof runs1299b[0]), 0);
        else
            lv1125(runs1299, (int)(sizeof runs1299 / sizeof runs1299[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1236")) {
        parts1124 = parts1205 = parts1201 = parts1219 = parts1236 = 1;
        lv1125(runs1236, (int)(sizeof runs1236 / sizeof runs1236[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1237")) {
        parts1124 = parts1237 = 1;
        SetForegroundWindow(top);
        spin(100);
        printf("lv1237: double-click time %u, foreground %d\n", GetDoubleClickTime(), GetForegroundWindow() == top);
        if (argv[2] && !strcmp(argv[2], "b"))
            lv1125(runs1237b, (int)(sizeof runs1237b / sizeof runs1237b[0]), 0);
        else
            lv1125(runs1237, (int)(sizeof runs1237 / sizeof runs1237[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1125b")) {
        lv1125(runs1125b, (int)(sizeof runs1125b / sizeof runs1125b[0]), 0);
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1087c")) {
        lv1087c();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "lv1087b")) {
        lv1087b();
        DestroyWindow(top);
        printf("done\n");
        return 0;
    }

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

/* lv1271 (#1271, #1264, both versions): lv1125's runs, lv1124's lines.
 * Version 5's large icons with a state list (check boxes, or a state list
 * of three images with item 0's index set) arranged into cells of other
 * spacings (P1..P9, `spacings1271`), with images of 16, 32, 48 or none,
 * which cell each item takes; the same spacings with no state list; and
 * version 6's small icons given state images over small images of other
 * sizes, where they start across (item 0's bounds' left). */
static const char *const runs1271[] = {
    "Vicon C1 P8", "Vicon C1 P1", "Vicon C1 P2", "Vicon C1 P3", "Vicon C1 P4", "Vicon C1 P5", "Vicon C1 P6", "Vicon C1 P7", "Vicon C1 P",
    "Vicon L16 C1 P8", "Vicon L16 C1 P1", "Vicon L16 C1 P2", "Vicon L16 C1 P3", "Vicon L16 C1 P4", "Vicon L16 C1 P5", "Vicon L16 C1 P6",
    "Vicon L16 C1 P7", "Vicon L16 C1 P", "Vicon L16 C1 T", "Vicon L32 C1 P8", "Vicon L32 C1 P1", "Vicon L32 C1 P2", "Vicon L32 C1 P3",
    "Vicon L32 C1 P4", "Vicon L32 C1 P5", "Vicon L32 C1 P6", "Vicon L32 C1 P7", "Vicon L32 C1 P9", "Vicon L48 C1 T", "Vicon L48 C1 P4",
    "Vicon L32 P8", "Vicon L32 P1", "Vicon L32 P6", "Vicon L32 P7", "Vicon P8", "Vicon P7", "Vicon L16 P6",
    "Vicon L32 X48 I1 P", "Vicon L32 X48 I1 P4", "Vicon X48 I1 P4", "Vicon X48 I1 P8", "Vicon L16 X32 I1 P3", "Vicon X32 I1 T",
    "Vicon L32 X16 I1 P1", "Vicon X16 I1 T", "Vicon C1 n P4", "Vicon L32 C1 n P", "Vicon C1 a", "Vicon L16 C1 a", "Vicon C1 P8 T",
    "Vsmall S32 X48", "Vsmall S16 X48", "Vsmall X48", "Vsmall S24 X48", "Vsmall S48 X48", "Vsmall S32 X32", "Vsmall S48 X32",
    "Vsmall S16 X32", "Vsmall S24 X32", "Vsmall S32 X64", "Vsmall S16 X64", "Vsmall S32 X40", "Vsmall S32 X36", "Vsmall S32 X34",
    "Vsmall S32 X33", "Vsmall S32 X48 T", "Vsmall S32 T X48", "Vsmall X48 S32", "Vsmall S32 X48 X0", "Vsmall S32 X48 Vlist Vsmall",
    "Vsmall S32 C1", "Vsmall S48 C1", "Vsmall S32 X16", "Vsmall S16 X16", "Vsmall L32 S32 X48", "Vsmall S32 X48 S16", "Vsmall S16 S32 X48",
};

static void lv1271(void) {
    parts1124 = 1;
    lv1125(runs1271, (int)(sizeof runs1271 / sizeof runs1271[0]), 0);
}

/* lv1508 (#1508, #1509, both versions): lv1125's runs, lv1124's lines.
 * Large icons arranged again after their large images are taken away
 * (L0), across a change of view and other images; and large icons held
 * where they were (version 5: images given under LVS_AUTOARRANGE) when
 * the view is set again, to itself or through another. */
static const char *const runs1508[] = {
    "Vicon L32 L0 T", "Vicon L48 L0 T", "Vicon L16 L0 T", "Vicon L48 L16 L0 T", "Vicon L32 L0 a", "Vicon L32 L0 P8",
    "Vicon L32 L0 Vicon T", "Vicon L32 L0 Vreport Vicon T", "Vicon L32 L0 Vlist Vicon T", "Vicon L32 L0 Vsmall Vicon T",
    "Vicon L32 L0 Mreport Micon T", "Vicon L32 L0 Msmall Micon T", "Vicon L32 Vsmall L0 Vicon T", "Vsmall L32 L0 Vicon T",
    "Vicon L32 L0 S16 T", "Vicon L32 L0 X16 T", "Vicon L32 L0 H T", "Vicon L32 L0 Fa T",
    "Vicon L32 Vicon", "Vicon L32 Vicon T", "Vicon L32 Vicon Vicon", "Vicon L32 Vicon a", "Vicon L32 Vreport Vicon",
    "Vicon L32 Vreport Vicon T", "Vicon L32 Vlist Vicon", "Vicon L32 Vsmall Vicon", "Vicon L32 Mreport Vicon",
    "Vicon L32 Vreport Micon", "Vicon L32 Mlist Micon", "Vicon L32 Msmall Micon", "Vicon L32 C1 Vicon", "Vicon L32 C1 Vreport Vicon",
    "Vicon X16 Vicon", "Vicon L16 Vicon", "Vicon L32 Vreport Vlist Vicon", "Vicon L32 Vreport Vicon Vicon", "Vicon L32 Vicon Vreport Vicon",
    "Vicon L32 Vicon P8", "Vsmall S16 Vsmall", "Vsmall S16 Vreport Vsmall", "Vsmall S16 Vlist Vsmall", "Vsmall S16 Msmall",
    "Vsmall S16 Mreport Msmall",
};

static void lv1508(void) {
    parts1124 = 1;
    lv1125(runs1508, (int)(sizeof runs1508 / sizeof runs1508[0]), 0);
}

/* lv1243 (#1243, both versions): every LVN_ITEMCHANGING and
 * LVN_ITEMCHANGED (and LVN_ODSTATECHANGED, NM_RELEASEDCAPTURE, NM_CLICK)
 * a list view of 30 items, 300 x 200, sends its parent, in order, for
 * real clicks (SendInput, the double-click time waited out after each),
 * keys and messages. A run's first word: the view (r report with a
 * column of 100, s small icons, l list, i large icons) and S
 * LVS_SINGLESEL, W LVS_OWNERDATA, C LVS_EX_CHECKBOXES. Steps: A (unheard)
 * items 1 and 2 selected, 2 focused; Rn the parent refuses LVN_ITEMCHANGING
 * (1 every one, 2 those that select, 3 those of item 1, 4 those that
 * focus); cN a click on item N's label (made visible first), ^ before it
 * with Ctrl, + with Shift; b0 a click on item 0's state image; e a click
 * right of item 0's row; kNAME a key (down up left right home end space),
 * ^ and + as for clicks; sN=STATE/MASK LVM_SETITEMSTATE (N -1: every
 * item), tN=STATE/MASK LVM_SETITEMW with LVIF_STATE, dN LVM_DELETEITEM,
 * x LVM_DELETEALLITEMS. After each step items 0 to 5 (s selected, f
 * focused, the state image index), the selection mark and the selected
 * count. A code the probe does not know is printed with the 12 DWORDs
 * after its NMHDR. */
static const char *const runs1243[] = {
    "r c0 c2 ^c4 ^c2 +c3 ^+c0 c1 c1 e",
    "r A c0",
    "r A ^c0",
    "r A +c4",
    "r A e",
    "r c2 kdown +kdown +kdown kup ^kdown ^kspace kspace khome",
    "r A kdown",
    "r A kspace",
    "r s0=3/3 s0=3/3 s1=2/2 s1=1/1 s-1=2/2 s-1=2/2 s-1=0/2 s-1=0/2 s-1=1/1 s-1=0/3 s2=0/0 s3=1000/f000",
    "r t1=3/3 t1=3/3 t1=0/2 t-1=2/2",
    "r A d1 d2 d0",
    "r A x",
    "rS c0 c2 ^c3 +c4 s3=2/2 s-1=2/2 kdown",
    "r R1 c0 kdown s1=3/3 s-1=2/2 s-1=0/2",
    "r A R1 c0 kdown e",
    "r A R2 c0 ^c3 +c4 kdown",
    "r A R3 c0 s-1=0/2 s-1=2/2",
    "r A R4 c0 kdown",
    "rC b0 b0 c0 kspace ^kspace",
    "rC R1 b0 kspace",
    "rW c0 c2 ^c4 ^c2 +c3 c1 c1 kdown +kdown s-1=2/2 s-1=0/2 s1=3/3 s1=2/2 s-1=0/1 e",
    "rW A c0",
    "rW R1 c0 +c3 kdown s1=2/2 s-1=2/2 s-1=0/2",
    "rW R2 c0 c3",
    "rWS c0 c2 s-1=2/2",
    "s c0 c0 c1 ^c2 +c4",
    "l c0 c0 c1 ^c2 +c4",
    "i c0 c0 c1 ^c2 +c4",
    "s A kdown kright",
    "i A kright +kright",
};

/* lv1243 b: clicks 3 into the label's text where LVM_HITTEST finds it
 * (round a's report and list clicks were right of the text: no item),
 * with other items selected first. */
static int b1243;
static const char *const runs1243b[] = {
    "r c0 c2 ^c4 ^c2 +c3 ^+c0 c1 c1 e",
    "r A c0", "r A c2", "r A c1", "r A ^c0", "r A ^c1", "r A +c4", "r A ^+c4", "r A e", "r A ^e",
    "r A +kdown", "r A +kup", "r A ^kdown ^kspace",
    "rS A c0", "rS c0 c2 ^c3 +c4",
    "r A R1 c0", "r A R2 c0 ^c3 +c4", "r A R3 c0 +c4", "r A R4 c0 c1",
    "rW c0 c2 ^c4 ^c2 +c3 c1 c1 e", "rW A c0", "rW R1 c0",
    "l c0 c0 c1 ^c2 +c4", "l A +kdown",
    "i A c2 +c4",
};

static int refused1243(NMLISTVIEW *n) {
    switch (refuse1243) {
    case 1: return 1;
    case 2: return (n->uNewState & LVIS_SELECTED) && !(n->uOldState & LVIS_SELECTED);
    case 3: return n->iItem == 1;
    case 4: return (n->uNewState & LVIS_FOCUSED) && !(n->uOldState & LVIS_FOCUSED);
    }
    return 0;
}

static void items1243(HWND lv, int boxes) {
    printf("  items:");
    for (int i = 0; i < 6; i++) {
        UINT st = (UINT)SendMessageW(lv, LVM_GETITEMSTATE, i, LVIS_SELECTED | LVIS_FOCUSED | (boxes ? LVIS_STATEIMAGEMASK : 0));
        printf(" %d:%s%s", i, st & LVIS_SELECTED ? "s" : "", st & LVIS_FOCUSED ? "f" : "");
        if (boxes)
            printf("%u", st >> 12);
    }
    printf(" mark %d count %d\n", (int)SendMessageW(lv, LVM_GETSELECTIONMARK, 0, 0), (int)SendMessageW(lv, LVM_GETSELECTEDCOUNT, 0, 0));
}

/* A click at client point `at`, or a key `vk`, with Ctrl and Shift held
 * as `mods` (1 Ctrl, 2 Shift). */
static void input1243(HWND lv, POINT at, WORD vk, int mods) {
    INPUT in[8];
    int n = 0;
    memset(in, 0, sizeof in);
    WORD keys[2] = {VK_CONTROL, VK_SHIFT};
    for (int k = 0; k < 2; k++)
        if (mods & (1 << k)) {
            in[n].type = INPUT_KEYBOARD;
            in[n++].ki.wVk = keys[k];
        }
    if (vk) {
        in[n].type = INPUT_KEYBOARD;
        in[n++].ki.wVk = vk;
        in[n].type = INPUT_KEYBOARD;
        in[n].ki.wVk = vk;
        in[n++].ki.dwFlags = KEYEVENTF_KEYUP;
    } else {
        POINT screen = at;
        ClientToScreen(lv, &screen);
        SetCursorPos(screen.x, screen.y);
        spin(30);
        in[n].type = INPUT_MOUSE;
        in[n++].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
        in[n].type = INPUT_MOUSE;
        in[n++].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    }
    for (int k = 1; k >= 0; k--)
        if (mods & (1 << k)) {
            in[n].type = INPUT_KEYBOARD;
            in[n].ki.wVk = keys[k];
            in[n++].ki.dwFlags = KEYEVENTF_KEYUP;
        }
    listening1237 = 1;
    SendInput(n, in, sizeof in[0]);
    spin(vk ? 200 : (int)GetDoubleClickTime() + 150);
    listening1237 = 0;
    if (!vk) {
        SetCursorPos(5, 5);
        spin(20);
    }
}

static void step1243(HWND lv, const char *step, int boxes) {
    const char *s = step;
    int mods = 0;
    for (; *s == '^' || *s == '+'; s++)
        mods |= *s == '^' ? 1 : 2;
    switch (s[0]) {
    case 'A': {
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        SendMessageW(lv, LVM_SETITEMSTATE, (WPARAM)-1, (LPARAM)&item);
        item.state = item.stateMask = LVIS_SELECTED;
        SendMessageW(lv, LVM_SETITEMSTATE, 1, (LPARAM)&item);
        item.state = item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        SendMessageW(lv, LVM_SETITEMSTATE, 2, (LPARAM)&item);
        printf("  %s:\n", step);
        break;
    }
    case 'R':
        refuse1243 = atoi(s + 1);
        printf("  %s:\n", step);
        break;
    case 'c':
    case 'b':
    case 'e': {
        POINT at = {0, 0};
        RECT r;
        if (s[0] == 'b') {
            if (!part_of1237(lv, LVHT_ONITEMSTATEICON, &at)) {
                printf("  %s: no such part\n", step);
                break;
            }
        } else if (s[0] == 'e') {
            rect_of(lv, 0, LVIR_BOUNDS, &r);
            at.x = r.right + 10;
            at.y = (r.top + r.bottom) / 2;
        } else {
            int i = atoi(s + 1);
            SendMessageW(lv, LVM_ENSUREVISIBLE, i, FALSE);
            spin(20);
            rect_of(lv, i, LVIR_LABEL, &r);
            at.x = (r.left + r.right) / 2;
            at.y = (r.top + r.bottom) / 2;
            /* (Round b: 3 into the first run of the label LVM_HITTEST
             * finds on that row.) */
            if (b1243)
                for (int x = r.left; x < r.right; x++) {
                    LVHITTESTINFO h;
                    memset(&h, 0, sizeof h);
                    h.pt.x = x;
                    h.pt.y = at.y;
                    if ((int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h) == i && (h.flags & LVHT_ONITEM) == LVHT_ONITEMLABEL) {
                        at.x = x + 3;
                        break;
                    }
                }
        }
        LVHITTESTINFO h;
        memset(&h, 0, sizeof h);
        h.pt = at;
        int item = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
        printf("  %s: at %ld,%ld hit %d/%x\n", step, at.x, at.y, item, h.flags);
        input1243(lv, at, 0, mods);
        break;
    }
    case 'k': {
        static const struct { const char *name; WORD vk; } keys[] = {{"down", VK_DOWN}, {"up", VK_UP}, {"left", VK_LEFT}, {"right", VK_RIGHT}, {"home", VK_HOME}, {"end", VK_END}, {"space", VK_SPACE}};
        WORD vk = 0;
        for (int k = 0; k < 7; k++)
            if (!strcmp(s + 1, keys[k].name))
                vk = keys[k].vk;
        SetFocus(lv);
        spin(20);
        printf("  %s: focus at %d\n", step, GetFocus() == lv);
        POINT none = {0, 0};
        input1243(lv, none, vk, mods);
        break;
    }
    case 's':
    case 't': {
        int i = atoi(s + 1);
        UINT state = 0, mask = 0;
        const char *eq = strchr(s, '=');
        sscanf(eq + 1, "%x/%x", &state, &mask);
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.mask = LVIF_STATE;
        item.iItem = i;
        item.state = state;
        item.stateMask = mask;
        printf("  %s:\n", step);
        listening1237 = 1;
        LRESULT ret = s[0] == 's' ? SendMessageW(lv, LVM_SETITEMSTATE, (WPARAM)i, (LPARAM)&item) : SendMessageW(lv, LVM_SETITEMW, 0, (LPARAM)&item);
        listening1237 = 0;
        printf("  %s answers %Id\n", step, ret);
        break;
    }
    case 'd':
    case 'x': {
        printf("  %s:\n", step);
        listening1237 = 1;
        LRESULT ret = s[0] == 'd' ? SendMessageW(lv, LVM_DELETEITEM, atoi(s + 1), 0) : SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
        listening1237 = 0;
        printf("  %s answers %Id\n", step, ret);
        break;
    }
    default:
        printf("  %s: not a step\n", step);
        return;
    }
    items1243(lv, boxes);
}

static void lv1243(int b) {
    round1243 = 1;
    b1243 = b;
    const char *const *runs = b ? runs1243b : runs1243;
    int count = b ? (int)(sizeof runs1243b / sizeof runs1243b[0]) : (int)(sizeof runs1243 / sizeof runs1243[0]);
    for (int r = 0; r < count; r++) {
        char run[256];
        strcpy(run, runs[r]);
        printf("lv1243: %s\n", run);
        refuse1243 = 0;
        char *step = strtok(run, " ");
        DWORD style = step[0] == 'i' ? LVS_ICON : step[0] == 's' ? LVS_SMALLICON : step[0] == 'l' ? LVS_LIST : LVS_REPORT;
        if (strchr(step, 'S'))
            style |= LVS_SINGLESEL;
        if (strchr(step, 'W'))
            style |= LVS_OWNERDATA;
        int boxes = strchr(step, 'C') != 0;
        HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | style, 10, 10, 300, 200, top, 0, GetModuleHandleW(0), 0);
        if (step[0] == 'r') {
            LVCOLUMNW c;
            memset(&c, 0, sizeof c);
            c.mask = LVCF_WIDTH | LVCF_TEXT;
            c.cx = 100;
            c.pszText = L"Name";
            SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
        }
        if (style & LVS_OWNERDATA)
            SendMessageW(lv, LVM_SETITEMCOUNT, 30, 0);
        else
            fill1084(lv, 30);
        if (boxes)
            SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
        spin(50);
        items1243(lv, boxes);
        for (step = strtok(0, " "); step; step = strtok(0, " "))
            step1243(lv, step, boxes);
        DestroyWindow(lv);
        spin(20);
    }
    round1243 = 0;
}

/* lv1524 (#1524, both versions): what a list view (report view with a
 * column of 100, or i large icons; W LVS_OWNERDATA), 300 x 200 in a
 * window of its own (`host1524`), tells its parent as its items come and
 * go: every WM_NOTIFY in order, LVN_INSERTITEM, LVN_DELETEITEM and
 * LVN_DELETEALLITEMS with their NMLISTVIEW's fields, the list's
 * LVM_GETITEMCOUNT then, LVM_GETITEMW's answer and lParam of the item
 * named, and whether the list is still a window, and the parent's answer.
 * Steps: F six items inserted (lParam 100 + index, hexadecimal); iN one
 * inserted at N (lParam 200 + N); A (unheard) items 1 and 2 selected, 2
 * focused; Pn the parent answers n to LVN_DELETEALLITEMS; dN
 * LVM_DELETEITEM; x LVM_DELETEALLITEMS; cN LVM_SETITEMCOUNT; o
 * LVM_SORTITEMS by lParam from the highest; D DestroyWindow of the list,
 * Q of its window (with the list's and the window's WM_DESTROY and
 * WM_NCDESTROY, as they start and end). After each step but D and Q the
 * list's count and its first eight items' lParam, selection and focus. */
static const char *const runs1524[] = {
    "r F", "r F i0 i3", "r F A d1 d0 d9", "r F A x", "r F A P1 x",
    "r F A x F", "r F A d2 x F", "r F o", "r F A D", "r F A P1 D",
    "r F A Q", "r F P1 Q", "r D", "r x", "r Q", "i F A d1 x", "i F A D",
    "rW c6 A d1 x", "rW c6 c3 c0 c5", "rW c6 P1 x", "rW c6 A D", "rW c6 Q",
    "rW c6 o",
};

/* lv1524 b: the focused item deleted (Sn: item n alone selected and
 * focused, unheard; Fn item n alone focused), the first, the last, the
 * only one, of LVS_OWNERDATA lists too; items inserted into an
 * LVS_OWNERDATA list and into an LVS_SORTASCENDING one (O). */
static const char *const runs1524b[] = {
    "r F S2 d2", "r F F2 d2", "r F S5 d5", "r F F5 d5", "r F S0 d0", "r F S5 d4",
    "r i0 S0 d0", "r F S2 d2 d2 d2 d2", "rW c6 S2 d2", "rW c6 S5 d5", "rW c6 F2 d2",
    "rW c6 i2", "rO i5 i0 i3",
};

static WNDPROC proc1524;

static LRESULT CALLBACK list1524(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    const char *name = msg == WM_DESTROY ? "WM_DESTROY" : msg == WM_NCDESTROY ? "WM_NCDESTROY" : 0;
    WNDPROC proc = proc1524;
    if (name && listening1237)
        printf("    list %s\n", name);
    LRESULT r = CallWindowProcW(proc, hwnd, msg, wparam, lparam);
    if (name && listening1237)
        printf("    list %s done\n", name);
    return r;
}

static void told1524(NMHDR *h) {
    NMLISTVIEW *n = (NMLISTVIEW *)h;
    int code = (int)h->code;
    int window = IsWindow(h->hwndFrom) != 0;
    int count = window ? (int)SendMessageW(h->hwndFrom, LVM_GETITEMCOUNT, 0, 0) : -1;
    LVITEMW it;
    memset(&it, 0, sizeof it);
    it.mask = LVIF_PARAM;
    it.iItem = n->iItem;
    it.lParam = 0xEEEE;
    int got = window && n->iItem >= 0 ? (int)SendMessageW(h->hwndFrom, LVM_GETITEMW, 0, (LPARAM)&it) : -1;
    printf("    %s item %d sub %d changed %x new %x old %x at %ld,%ld param %Ix count %d get %d %Ix window %d answers %d\n",
           code == LVN_INSERTITEM ? "LVN_INSERTITEM" : code == LVN_DELETEITEM ? "LVN_DELETEITEM" : "LVN_DELETEALLITEMS",
           n->iItem, n->iSubItem, n->uChanged, n->uNewState, n->uOldState, n->ptAction.x, n->ptAction.y, n->lParam,
           count, got, it.lParam, window, code == LVN_DELETEALLITEMS ? answer1524 : 0);
}

static void items1524(HWND lv) {
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    printf("  items: count %d", count);
    for (int i = 0; i < count && i < 8; i++) {
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_PARAM | LVIF_STATE;
        it.iItem = i;
        it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        SendMessageW(lv, LVM_GETITEMW, 0, (LPARAM)&it);
        printf(" %d:%Ix%s%s", i, it.lParam, it.state & LVIS_SELECTED ? "s" : "", it.state & LVIS_FOCUSED ? "f" : "");
    }
    printf(" mark %d\n", (int)SendMessageW(lv, LVM_GETSELECTIONMARK, 0, 0));
}

static int CALLBACK compare1524(LPARAM a, LPARAM b, LPARAM sort) {
    (void)sort;
    return a < b ? 1 : a > b ? -1 : 0;
}

static void insert1524(HWND lv, int at, LPARAM param) {
    WCHAR text[16];
    wsprintfW(text, L"Item %x", (int)param);
    LVITEMW it;
    memset(&it, 0, sizeof it);
    it.mask = LVIF_TEXT | LVIF_PARAM;
    it.iItem = at;
    it.lParam = param;
    it.pszText = text;
    LRESULT r = SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
    printf("  inserted at %d answers %Id\n", at, r);
}

/* A step; whether the list is still there. */
static int step1524(HWND lv, const char *s) {
    printf("  %s:\n", s);
    listening1237 = 1;
    switch (s[0]) {
    case 'F':
    case 'S':
        if (s[0] == 'F' && !s[1]) {
            for (int i = 0; i < 6; i++)
                insert1524(lv, i, 0x100 + i);
            break;
        }
        {
            listening1237 = 0;
            LVITEMW item;
            memset(&item, 0, sizeof item);
            item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
            SendMessageW(lv, LVM_SETITEMSTATE, (WPARAM)-1, (LPARAM)&item);
            item.stateMask = s[0] == 'S' ? LVIS_SELECTED | LVIS_FOCUSED : LVIS_FOCUSED;
            item.state = item.stateMask;
            SendMessageW(lv, LVM_SETITEMSTATE, atoi(s + 1), (LPARAM)&item);
            SendMessageW(lv, LVM_SETSELECTIONMARK, 0, atoi(s + 1));
        }
        break;
    case 'i':
        insert1524(lv, atoi(s + 1), 0x200 + atoi(s + 1));
        break;
    case 'A': {
        listening1237 = 0;
        LVITEMW item;
        memset(&item, 0, sizeof item);
        item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        SendMessageW(lv, LVM_SETITEMSTATE, (WPARAM)-1, (LPARAM)&item);
        item.state = item.stateMask = LVIS_SELECTED;
        SendMessageW(lv, LVM_SETITEMSTATE, 1, (LPARAM)&item);
        item.state = item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        SendMessageW(lv, LVM_SETITEMSTATE, 2, (LPARAM)&item);
        break;
    }
    case 'P':
        answer1524 = atoi(s + 1);
        break;
    case 'd':
    case 'x':
    case 'c':
    case 'o': {
        LRESULT r = s[0] == 'd' ? SendMessageW(lv, LVM_DELETEITEM, atoi(s + 1), 0)
                  : s[0] == 'x' ? SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0)
                  : s[0] == 'c' ? SendMessageW(lv, LVM_SETITEMCOUNT, atoi(s + 1), 0)
                  : SendMessageW(lv, LVM_SORTITEMS, 0, (LPARAM)compare1524);
        printf("  %s answers %Id\n", s, r);
        break;
    }
    case 'D':
    case 'Q':
        DestroyWindow(s[0] == 'D' ? lv : host1524);
        listening1237 = 0;
        printf("  %s: list a window %d, its window %d\n", s, IsWindow(lv) != 0, IsWindow(host1524) != 0);
        return 0;
    default:
        printf("  %s: not a step\n", s);
    }
    listening1237 = 0;
    items1524(lv);
    return 1;
}

static void lv1524(int b) {
    round1524 = round1243 = 1;
    refuse1243 = 0;
    const char *const *runs = b ? runs1524b : runs1524;
    int count = b ? (int)(sizeof runs1524b / sizeof runs1524b[0]) : (int)(sizeof runs1524 / sizeof runs1524[0]);
    for (int r = 0; r < count; r++) {
        char run[256];
        strcpy(run, runs[r]);
        printf("lv1524: %s\n", run);
        answer1524 = 0;
        char *step = strtok(run, " ");
        DWORD style = step[0] == 'i' ? LVS_ICON : LVS_REPORT;
        if (strchr(step, 'W'))
            style |= LVS_OWNERDATA;
        if (strchr(step, 'O'))
            style |= LVS_SORTASCENDING;
        host1524 = CreateWindowExW(0, L"Lv1066Plain", L"host", WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN, 0, 0, 400, 300, top, 0, GetModuleHandleW(0), 0);
        HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | style, 10, 10, 300, 200, host1524, 0, GetModuleHandleW(0), 0);
        proc1524 = (WNDPROC)SetWindowLongPtrW(lv, GWLP_WNDPROC, (LONG_PTR)list1524);
        if (step[0] == 'r') {
            LVCOLUMNW c;
            memset(&c, 0, sizeof c);
            c.mask = LVCF_WIDTH | LVCF_TEXT;
            c.cx = 100;
            c.pszText = L"Name";
            SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
        }
        spin(20);
        int alive = 1;
        for (step = strtok(0, " "); step && alive; step = strtok(0, " "))
            alive = step1524(lv, step);
        if (IsWindow(host1524))
            DestroyWindow(host1524);
        spin(20);
    }
    round1524 = round1243 = 0;
}

/* lv1526 (#1526, both versions): what LVM_HITTEST and LVM_SUBITEMHITTEST
 * find at the places of a row, and what a click, a double click, a
 * right click and a drag there tell and select. A list of 4 items
 * ("Item N", the report's second column "Sub N"), 300 x 200, per run:
 * its view (r report with columns of 100 and 80, l list, s small icons,
 * i large icons), I small and large images of 16, C LVS_EX_CHECKBOXES,
 * F LVS_EX_FULLROWSELECT. First LVM_HITTEST and LVM_SUBITEMHITTEST
 * across item 1's row (its bounds' middle y, x -5 to 304), as runs of the
 * same answer ("x0..x1 item/flags item.sub/flags"). Then at each place
 * of item 1's row (L its bounds' left + 1, S its state image, I its
 * image, T 3 into its label's text, P 4 before its label's right
 * (the report: of the first column), U 8 into its second column, V 4
 * before the second column's end, R 30 right of the columns or 10 right of the
 * bounds, B 15 below the last item under item 0's text) and per action
 * (c click, d double click, m right click, g a drag 40 down): the
 * place's two answers, every WM_NOTIFY, then items 0 to 3 as lv1243
 * prints them. Before each action item 3 is selected and focused, the
 * rest not, and the list has the focus. */
static const char *const runs1526[] = {"r", "rF", "rI", "rC", "rIC", "rICF", "l", "lIC", "s", "sIC", "i", "iIC"};

static void sweep1526(HWND lv, int y) {
    printf("  row y %d:", y);
    char last[64] = "", now[64];
    int from = -5;
    for (int x = -5; x <= 305; x++) {
        now[0] = 0;
        if (x < 305) {
            LVHITTESTINFO h, s;
            memset(&h, 0, sizeof h);
            h.pt.x = x;
            h.pt.y = y;
            int item = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
            memset(&s, 0, sizeof s);
            s.pt = h.pt;
            int sitem = (int)SendMessageW(lv, LVM_SUBITEMHITTEST, 0, (LPARAM)&s);
            sprintf(now, "%d/%x %d.%d/%x", item, h.flags, sitem, s.iSubItem, s.flags);
        }
        if (strcmp(now, last)) {
            if (last[0])
                printf(" %d..%d %s", from, x - 1, last);
            strcpy(last, now);
            from = x;
        }
    }
    printf("\n");
}

static int place1526(HWND lv, char place, int report, POINT *at) {
    RECT b, l;
    rect_of(lv, 1, LVIR_BOUNDS, &b);
    rect_of(lv, 1, LVIR_LABEL, &l);
    at->y = (b.top + b.bottom) / 2;
    switch (place) {
    case 'L':
        at->x = b.left + 1;
        return 1;
    case 'S':
    case 'I':
    case 'T':
        for (int x = b.left; x < b.right + 50; x++) {
            LVHITTESTINFO h;
            memset(&h, 0, sizeof h);
            h.pt.x = x;
            h.pt.y = at->y;
            UINT want = place == 'S' ? LVHT_ONITEMSTATEICON : place == 'I' ? LVHT_ONITEMICON : LVHT_ONITEMLABEL;
            if ((int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h) == 1 && (h.flags & LVHT_ONITEM) == want) {
                at->x = x + (place == 'T' ? 3 : 2);
                return 1;
            }
        }
        return 0;
    case 'P':
        at->x = l.right - 4;
        return 1;
    case 'U':
    case 'V': {
        if (!report)
            return 0;
        RECT s;
        memset(&s, 0, sizeof s);
        s.top = 1;
        s.left = LVIR_BOUNDS;
        SendMessageW(lv, LVM_GETSUBITEMRECT, 1, (LPARAM)&s);
        at->x = place == 'U' ? s.left + 8 : s.right - 4;
        return 1;
    }
    case 'R':
        at->x = report ? 210 : b.right + 10;
        return 1;
    case 'B': {
        RECT last, first;
        rect_of(lv, 3, LVIR_BOUNDS, &last);
        rect_of(lv, 0, LVIR_LABEL, &first);
        at->x = first.left + 3;
        at->y = last.bottom + 15;
        return 1;
    }
    }
    return 0;
}

/* A click (c), double click (d), right click (m) or drag 40 down (g) at
 * client point `at`, waited out. */
static void act1526(HWND lv, POINT at, char action) {
    INPUT in[8];
    int n = 0;
    memset(in, 0, sizeof in);
    POINT screen = at;
    ClientToScreen(lv, &screen);
    SetCursorPos(screen.x, screen.y);
    spin(30);
    DWORD down = action == 'm' ? MOUSEEVENTF_RIGHTDOWN : MOUSEEVENTF_LEFTDOWN, up = action == 'm' ? MOUSEEVENTF_RIGHTUP : MOUSEEVENTF_LEFTUP;
    for (int k = 0; k < (action == 'd' ? 2 : 1); k++) {
        in[n].type = INPUT_MOUSE;
        in[n++].mi.dwFlags = down;
        if (action == 'g') {
            int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
            for (int step = 1; step <= 4; step++) {
                in[n].type = INPUT_MOUSE;
                in[n].mi.dx = (screen.x * 65535) / (w - 1);
                in[n].mi.dy = ((screen.y + step * 10) * 65535) / (h - 1);
                in[n++].mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
            }
        }
        in[n].type = INPUT_MOUSE;
        in[n++].mi.dwFlags = up;
    }
    listening1237 = 1;
    SendInput(n, in, sizeof in[0]);
    spin((int)GetDoubleClickTime() + 150);
    listening1237 = 0;
    SetCursorPos(5, 5);
    spin(20);
    /* (A menu or a capture left: let go.) */
    if (GetCapture())
        ReleaseCapture();
}

static void lv1526(void) {
    round1243 = 1;
    for (int r = 0; r < (int)(sizeof runs1526 / sizeof runs1526[0]); r++) {
        const char *run = runs1526[r];
        printf("lv1526: %s\n", run);
        refuse1243 = 0;
        DWORD style = run[0] == 'i' ? LVS_ICON : run[0] == 's' ? LVS_SMALLICON : run[0] == 'l' ? LVS_LIST : LVS_REPORT;
        int report = style == LVS_REPORT;
        HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | style, 10, 10, 300, 200, top, 0, GetModuleHandleW(0), 0);
        if (strchr(run, 'I')) {
            HIMAGELIST list = images(16);
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)list);
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)list);
        }
        if (report) {
            const WCHAR *titles[2] = {L"Name", L"Two"};
            for (int c = 0; c < 2; c++) {
                LVCOLUMNW col;
                memset(&col, 0, sizeof col);
                col.mask = LVCF_WIDTH | LVCF_TEXT;
                col.cx = c ? 80 : 100;
                col.pszText = (WCHAR *)titles[c];
                SendMessageW(lv, LVM_INSERTCOLUMNW, c, (LPARAM)&col);
            }
        }
        fill1084(lv, 4);
        if (report)
            for (int i = 0; i < 4; i++) {
                WCHAR text[16];
                wsprintfW(text, L"Sub %d", i);
                LVITEMW it;
                memset(&it, 0, sizeof it);
                it.iSubItem = 1;
                it.pszText = text;
                SendMessageW(lv, LVM_SETITEMTEXTW, i, (LPARAM)&it);
            }
        DWORD ex = (strchr(run, 'C') ? LVS_EX_CHECKBOXES : 0) | (strchr(run, 'F') ? LVS_EX_FULLROWSELECT : 0);
        if (ex)
            SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, ex, ex);
        spin(50);
        RECT b;
        rect_of(lv, 1, LVIR_BOUNDS, &b);
        sweep1526(lv, (b.top + b.bottom) / 2);
        const char *places = "LSITPUVRB", *actions = "cdmg";
        for (const char *p = places; *p; p++) {
            POINT at;
            if (!place1526(lv, *p, report, &at)) {
                printf("  %c: no such place\n", *p);
                continue;
            }
            for (const char *a = actions; *a; a++) {
                LVITEMW item;
                memset(&item, 0, sizeof item);
                item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
                SendMessageW(lv, LVM_SETITEMSTATE, (WPARAM)-1, (LPARAM)&item);
                item.state = LVIS_SELECTED | LVIS_FOCUSED;
                SendMessageW(lv, LVM_SETITEMSTATE, 3, (LPARAM)&item);
                SendMessageW(lv, LVM_SETSELECTIONMARK, 0, 3);
                SetFocus(lv);
                spin(20);
                LVHITTESTINFO h, s;
                memset(&h, 0, sizeof h);
                h.pt = at;
                int hit = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
                memset(&s, 0, sizeof s);
                s.pt = at;
                int shit = (int)SendMessageW(lv, LVM_SUBITEMHITTEST, 0, (LPARAM)&s);
                printf("  %c%c: at %ld,%ld hit %d/%x sub %d.%d/%x focus %d\n", *p, *a, at.x, at.y, hit, h.flags, shit, s.iSubItem, s.flags, GetFocus() == lv);
                act1526(lv, at, *a);
                items1243(lv, strchr(run, 'C') != 0);
            }
        }
        DestroyWindow(lv);
        spin(20);
    }
    round1243 = 0;
}

/* lv1525 (#1525, both versions, built 32- and 64-bit): the notification
 * with code -189 a version 6 list sends after NM_CLICK, NM_DBLCLK and
 * NM_RCLICK. A list of 4 items ("Item N", the report's second column
 * "Sub N", item i's lParam 0x1000 + 0x111 * i), 300 x 200, per run: its
 * view (r report with columns of 100 and 80, l list, s small icons, i
 * large icons), I images of 16, C LVS_EX_CHECKBOXES, F
 * LVS_EX_FULLROWSELECT, N the parent answers code -189 with 1, M with
 * -1. Every WM_NOTIFY is printed as lv1526 does; code -189 with its
 * header's size, its hwndFrom, idFrom, how far its address is from the
 * notification before it, the header's last DWORD and 24 DWORDs after
 * the header, and the answer. Without `b`: item 1's places (L its bounds'
 * left + 1, S its state image, I its image, T 3 into its label's text, P
 * 4 before its label's right, U 8 into the report's second column, V 4
 * before the second column's end, R 30 right of the columns or 10 right
 * of the bounds, B 15 below the last item) by action (c click, d double
 * click, m right click, ^ Ctrl+click, + Shift+click), and Space (k) once
 * with item 1 focused. With `b`: items 0, 2 and 3's places S, I, T, U, R by
 * c and m, the click answered N and M in places S, T and R by c, d, m and
 * k, and item 1's row clicked at x -2 to 60, every 2 (c). Before each
 * action another item (3, or 0 for item 3) is selected and focused, the
 * list has the focus. Then items 0 to 3 as lv1243 prints them. */
static const char *const runs1525[] = {"r", "rC", "rIC", "rICF", "l", "lC", "lIC", "s", "sC", "sIC", "i", "iC", "iIC"};
static const char *const runs1525b[] = {"rC", "lC", "sC", "iC", "rCN", "rCM", "iCN", "sCM"};

static int place1525(HWND lv, int item, char place, int report, POINT *at) {
    RECT b, l;
    rect_of(lv, item, LVIR_BOUNDS, &b);
    rect_of(lv, item, LVIR_LABEL, &l);
    at->y = (b.top + b.bottom) / 2;
    switch (place) {
    case 'L':
        at->x = b.left + 1;
        return 1;
    case 'S':
    case 'I':
    case 'T':
        for (int x = b.left; x < b.right + 50; x++) {
            LVHITTESTINFO h;
            memset(&h, 0, sizeof h);
            h.pt.x = x;
            h.pt.y = at->y;
            UINT want = place == 'S' ? LVHT_ONITEMSTATEICON : place == 'I' ? LVHT_ONITEMICON : LVHT_ONITEMLABEL;
            if ((int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h) == item && (h.flags & LVHT_ONITEM) == want) {
                at->x = x + (place == 'T' ? 3 : 2);
                return 1;
            }
        }
        return 0;
    case 'P':
        at->x = l.right - 4;
        return 1;
    case 'U':
    case 'V': {
        if (!report)
            return 0;
        RECT s;
        memset(&s, 0, sizeof s);
        s.top = 1;
        s.left = LVIR_BOUNDS;
        SendMessageW(lv, LVM_GETSUBITEMRECT, item, (LPARAM)&s);
        at->x = place == 'U' ? s.left + 8 : s.right - 4;
        return 1;
    }
    case 'R':
        at->x = report ? 210 : b.right + 10;
        return 1;
    case 'B': {
        RECT last;
        rect_of(lv, 3, LVIR_BOUNDS, &last);
        at->x = b.left + 3;
        at->y = last.bottom + 15;
        return 1;
    }
    }
    return 0;
}

/* Writes 0xA5A5A5A5 over the stack below this call, so what a
 * notification's structure on it leaves untouched shows. */
#pragma optimize("", off)
static void fill1525(void) {
    volatile DWORD pad[16384];
    for (int i = 0; i < 16384; i++)
        pad[i] = 0xA5A5A5A5;
}
#pragma optimize("", on)

static void do1525(HWND lv, int item, POINT at, char action, int boxes, const char *name) {
    LVITEMW state;
    memset(&state, 0, sizeof state);
    state.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageW(lv, LVM_SETITEMSTATE, (WPARAM)-1, (LPARAM)&state);
    /* (Space acts on the focused item: item `item`; a click's list has
     * another item selected and focused.) */
    int other = action == 'k' ? item : item == 3 ? 0 : 3;
    state.state = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageW(lv, LVM_SETITEMSTATE, other, (LPARAM)&state);
    SendMessageW(lv, LVM_SETSELECTIONMARK, 0, other);
    SetFocus(lv);
    spin(20);
    LVHITTESTINFO h, s;
    memset(&h, 0, sizeof h);
    h.pt = at;
    int hit = (int)SendMessageW(lv, LVM_HITTEST, 0, (LPARAM)&h);
    memset(&s, 0, sizeof s);
    s.pt = at;
    int shit = (int)SendMessageW(lv, LVM_SUBITEMHITTEST, 0, (LPARAM)&s);
    printf("  %s%c: at %ld,%ld hit %d/%x sub %d.%d/%x focus %d\n", name, action, at.x, at.y, hit, h.flags, shit, s.iSubItem, s.flags, GetFocus() == lv);
    prev1525 = 0;
    fill1525();
    if (action == 'k')
        input1243(lv, at, VK_SPACE, 0);
    else if (action == '^' || action == '+')
        input1243(lv, at, 0, action == '^' ? 1 : 2);
    else
        act1526(lv, at, action);
    items1243(lv, boxes);
}

static void lv1525(int b) {
    round1243 = 1;
    round1525 = 1;
    const char *const *list = b ? runs1525b : runs1525;
    int count = b ? (int)(sizeof runs1525b / sizeof runs1525b[0]) : (int)(sizeof runs1525 / sizeof runs1525[0]);
    for (int r = 0; r < count; r++) {
        const char *run = list[r];
        printf("lv1525: %s\n", run);
        refuse1243 = 0;
        answer1525 = strchr(run, 'N') ? 1 : strchr(run, 'M') ? (LRESULT)-1 : 0;
        DWORD style = run[0] == 'i' ? LVS_ICON : run[0] == 's' ? LVS_SMALLICON : run[0] == 'l' ? LVS_LIST : LVS_REPORT;
        int report = style == LVS_REPORT;
        int boxes = strchr(run, 'C') != 0;
        HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | style, 10, 10, 300, 200, top, 0, GetModuleHandleW(0), 0);
        top1525 = lv;
        printf("  the list is %Ix\n", (ULONG_PTR)lv);
        if (strchr(run, 'I')) {
            HIMAGELIST images16 = images(16);
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images16);
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)images16);
        }
        if (report) {
            const WCHAR *titles[2] = {L"Name", L"Two"};
            for (int c = 0; c < 2; c++) {
                LVCOLUMNW col;
                memset(&col, 0, sizeof col);
                col.mask = LVCF_WIDTH | LVCF_TEXT;
                col.cx = c ? 80 : 100;
                col.pszText = (WCHAR *)titles[c];
                SendMessageW(lv, LVM_INSERTCOLUMNW, c, (LPARAM)&col);
            }
        }
        fill1084(lv, 4);
        for (int i = 0; i < 4; i++) {
            LVITEMW it;
            memset(&it, 0, sizeof it);
            it.iItem = i;
            it.mask = LVIF_PARAM;
            it.lParam = 0x1000 + 0x111 * i;
            SendMessageW(lv, LVM_SETITEMW, 0, (LPARAM)&it);
            if (report) {
                WCHAR text[16];
                wsprintfW(text, L"Sub %d", i);
                memset(&it, 0, sizeof it);
                it.iSubItem = 1;
                it.pszText = text;
                SendMessageW(lv, LVM_SETITEMTEXTW, i, (LPARAM)&it);
            }
        }
        DWORD ex = (boxes ? LVS_EX_CHECKBOXES : 0) | (strchr(run, 'F') ? LVS_EX_FULLROWSELECT : 0);
        if (ex)
            SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, ex, ex);
        spin(50);
        POINT at;
        char name[8];
        if (!b) {
            for (const char *p = "LSITPUVRB"; *p; p++) {
                if (!place1525(lv, 1, *p, report, &at)) {
                    printf("  %c: no such place\n", *p);
                    continue;
                }
                sprintf(name, "1%c", *p);
                for (const char *a = "cdm^+"; *a; a++)
                    do1525(lv, 1, at, *a, boxes, name);
                if (*p == 'L')
                    do1525(lv, 1, at, 'k', boxes, name);
            }
        } else if (!strchr(run, 'N') && !strchr(run, 'M')) {
            static const int items[] = {0, 2, 3};
            for (int k = 0; k < 3; k++) {
                int item = items[k];
                for (const char *p = "SITUR"; *p; p++) {
                    if (!place1525(lv, item, *p, report, &at)) {
                        printf("  %d%c: no such place\n", item, *p);
                        continue;
                    }
                    sprintf(name, "%d%c", item, *p);
                    do1525(lv, item, at, 'c', boxes, name);
                    do1525(lv, item, at, 'm', boxes, name);
                    do1525(lv, item, at, '^', boxes, name);
                    do1525(lv, item, at, '+', boxes, name);
                }
            }
            RECT bnd;
            rect_of(lv, 1, LVIR_BOUNDS, &bnd);
            for (int x = -2; x <= 60; x += 2) {
                at.x = x;
                at.y = (bnd.top + bnd.bottom) / 2;
                sprintf(name, "x%d", x);
                do1525(lv, 1, at, 'c', boxes, name);
                do1525(lv, 1, at, '^', boxes, name);
            }
        } else {
            for (const char *p = "STR"; *p; p++) {
                if (!place1525(lv, 1, *p, report, &at)) {
                    printf("  %c: no such place\n", *p);
                    continue;
                }
                sprintf(name, "1%c", *p);
                for (const char *a = "cdmk^"; *a; a++)
                    do1525(lv, 1, at, *a, boxes, name);
            }
        }
        DestroyWindow(lv);
        spin(20);
    }
    round1525 = 0;
    round1243 = 0;
}

/* lv1541 (#1541, both versions): what a drag of the left button tells
 * and selects, its moves let through one at a time (a thread of its own
 * moves the pointer with SetCursorPos, 60 ms apart; the thread's
 * WH_MOUSE hook prints each move and button the list takes as "move
 * x,y", "down", "up", client points). A list of 8 items "Item N", 300 x
 * 200, per run: its view (r report, one column of 100, l list, s small
 * icons, i large icons), F LVS_EX_FULLROWSELECT, 1 LVS_SINGLESEL, C check
 * boxes, X the parent answers LVN_MARQUEEBEGIN with 1. Before each drag
 * item 3 is selected and focused, the rest not, the selection mark 3,
 * the list with the focus. Each drag (`drags1541`): its start (B 15
 * below the last item's bounds, 3 into item 0's label's x, or in the icon
 * views the client's corner 290,190; R the report's x 210 at B's y; L
 * item 1's bounds' left + 1; T 3 into item 1's label's text), 6 up (out
 * of the drag rectangle, touching nothing), then the waypoints (items'
 * label's left + 10 in the report, their bounds' middle in the others, in
 * the report R's x 150 instead), then the button let go; c with Ctrl
 * held, s with Shift. Printed: the drag's line, every WM_NOTIFY and the
 * hook's lines, then the items' states. */
static const char *const runs1541[] = {"r", "rF", "r1", "rC", "rX", "l", "s", "i", "i1"};
/* (Name, start, keys, waypoints as item indices.) */
static const struct {
    const char *name;
    char start, keys;
    const char *path;
} drags1541[] = {
    {"B", 'B', 0, "6415"},
    {"Bc", 'B', 'c', "6415"},
    {"Bs", 'B', 's', "6415"},
    {"R", 'R', 0, "51"},
    {"L", 'L', 0, "53"},
    {"Lc", 'L', 'c', "53"},
    {"T", 'T', 0, "4"},
};
static HHOOK hook1541;
static HWND lv1541h;
static struct {
    POINT at[8];
    int n;
    WORD vk;
} input1541;

static LRESULT CALLBACK mouse1541(int code, WPARAM wparam, LPARAM lparam) {
    if (code == HC_ACTION && listening1237) {
        MOUSEHOOKSTRUCT *m = (MOUSEHOOKSTRUCT *)lparam;
        POINT p = m->pt;
        ScreenToClient(lv1541h, &p);
        if (wparam == WM_MOUSEMOVE)
            printf("    move %ld,%ld\n", p.x, p.y);
        else if (wparam == WM_LBUTTONDOWN)
            printf("    down\n");
        else if (wparam == WM_LBUTTONUP)
            printf("    up\n");
    }
    return CallNextHookEx(hook1541, code, wparam, lparam);
}

static void key1541(WORD vk, int up) {
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
    SendInput(1, &in, sizeof in);
}

static void button1541(DWORD flags) {
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_MOUSE;
    in.mi.dwFlags = flags;
    SendInput(1, &in, sizeof in);
}

static DWORD WINAPI drive1541(LPVOID unused) {
    (void)unused;
    if (input1541.vk) {
        key1541(input1541.vk, 0);
        Sleep(60);
    }
    SetCursorPos(input1541.at[0].x, input1541.at[0].y);
    Sleep(60);
    button1541(MOUSEEVENTF_LEFTDOWN);
    for (int k = 1; k < input1541.n; k++) {
        Sleep(60);
        SetCursorPos(input1541.at[k].x, input1541.at[k].y);
    }
    Sleep(60);
    button1541(MOUSEEVENTF_LEFTUP);
    Sleep(60);
    if (input1541.vk)
        key1541(input1541.vk, 1);
    return 0;
}

static void items1541(HWND lv, int boxes) {
    printf("  items:");
    for (int i = 0; i < 8; i++) {
        UINT st = (UINT)SendMessageW(lv, LVM_GETITEMSTATE, i, LVIS_SELECTED | LVIS_FOCUSED | (boxes ? LVIS_STATEIMAGEMASK : 0));
        printf(" %d:%s%s", i, st & LVIS_SELECTED ? "s" : "", st & LVIS_FOCUSED ? "f" : "");
        if (boxes)
            printf("%u", st >> 12);
    }
    printf(" mark %d count %d\n", (int)SendMessageW(lv, LVM_GETSELECTIONMARK, 0, 0), (int)SendMessageW(lv, LVM_GETSELECTEDCOUNT, 0, 0));
}

/* Item `i`'s waypoint of a drag. */
static POINT waypoint1541(HWND lv, int i, int report, char start) {
    RECT b, l;
    rect_of(lv, i, LVIR_BOUNDS, &b);
    rect_of(lv, i, LVIR_LABEL, &l);
    POINT p;
    p.y = (b.top + b.bottom) / 2;
    p.x = report ? (start == 'R' ? 150 : l.left + 10) : (b.left + b.right) / 2;
    return p;
}

/* One drag through client points `pts` (its press at the first, its
 * release at the last), item 3 selected and focused before it, keys 'c'
 * Ctrl or 's' Shift held: its line, what it told, the items after it. */
static void drag1541(HWND lv, const char *name, const POINT *pts, int n, char keys, int boxes) {
    LVITEMW item;
    memset(&item, 0, sizeof item);
    item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageW(lv, LVM_SETITEMSTATE, (WPARAM)-1, (LPARAM)&item);
    item.state = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageW(lv, LVM_SETITEMSTATE, 3, (LPARAM)&item);
    SendMessageW(lv, LVM_SETSELECTIONMARK, 0, 3);
    SetFocus(lv);
    spin(20);
    printf("  %s:", name);
    for (int k = 0; k < n; k++)
        printf(" %ld,%ld", pts[k].x, pts[k].y);
    printf(" focus %d\n", GetFocus() == lv);
    input1541.n = n;
    for (int k = 0; k < n; k++) {
        input1541.at[k] = pts[k];
        ClientToScreen(lv, &input1541.at[k]);
    }
    input1541.vk = keys == 'c' ? VK_CONTROL : keys == 's' ? VK_SHIFT : 0;
    listening1237 = 1;
    HANDLE thread = CreateThread(0, 0, drive1541, 0, 0, 0);
    while (WaitForSingleObject(thread, 0) == WAIT_TIMEOUT)
        spin(10);
    CloseHandle(thread);
    spin(300);
    listening1237 = 0;
    SetCursorPos(5, 5);
    spin(20);
    if (GetCapture())
        ReleaseCapture();
    items1541(lv, boxes);
}

/* lv1541c (#1541, both versions): lv1541b's frames one pixel apart,
 * nothing printed but how many items each selected: from x0 1 to x1 2..44,
 * and from x0 98..6 (every 2) to x1 99, in lists "r", "rI", "rC" and
 * "rL" (item 4's text "Item 4 has a much longer label"). Each run's
 * line gives item 4's LVIR_ICON and LVIR_LABEL and its text's width
 * (LVM_GETSTRINGWIDTHW). */
static void lv1541c(void) {
    static const char *const runs[] = {"r", "rI", "rC", "rL"};
    hook1541 = 0;
    for (int r = 0; r < 4; r++) {
        const char *run = runs[r];
        HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_REPORT, 10, 10, 300, 200, top, 0, GetModuleHandleW(0), 0);
        if (strchr(run, 'I'))
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images(16));
        LVCOLUMNW col;
        memset(&col, 0, sizeof col);
        col.mask = LVCF_WIDTH | LVCF_TEXT;
        col.cx = 100;
        col.pszText = L"Name";
        SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
        fill1084(lv, 8);
        if (strchr(run, 'C'))
            SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
        WCHAR text[64] = L"Item 4";
        if (strchr(run, 'L')) {
            wcscpy(text, L"Item 4 has a much longer label");
            LVITEMW it;
            memset(&it, 0, sizeof it);
            it.pszText = text;
            SendMessageW(lv, LVM_SETITEMTEXTW, 4, (LPARAM)&it);
        }
        spin(50);
        RECT last, four, icon, label;
        rect_of(lv, 7, LVIR_BOUNDS, &last);
        rect_of(lv, 4, LVIR_BOUNDS, &four);
        rect_of(lv, 4, LVIR_ICON, &icon);
        rect_of(lv, 4, LVIR_LABEL, &label);
        printf("lv1541c: %s icon %ld..%ld label %ld..%ld text %d\n", run, icon.left, icon.right, label.left, label.right, (int)SendMessageW(lv, LVM_GETSTRINGWIDTHW, 0, (LPARAM)text));
        for (int d = 0; d < 43 + 47; d++) {
            int x0 = d < 43 ? 1 : 98 - 2 * (d - 43), x1 = d < 43 ? d + 2 : 99;
            LVITEMW item;
            memset(&item, 0, sizeof item);
            item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
            SendMessageW(lv, LVM_SETITEMSTATE, (WPARAM)-1, (LPARAM)&item);
            SetFocus(lv);
            spin(10);
            POINT pts[3] = {{x0, last.bottom + 15}, {x0, last.bottom + 9}, {x1, (four.top + four.bottom) / 2}};
            input1541.n = 3;
            for (int k = 0; k < 3; k++) {
                input1541.at[k] = pts[k];
                ClientToScreen(lv, &input1541.at[k]);
            }
            input1541.vk = 0;
            HANDLE thread = CreateThread(0, 0, drive1541, 0, 0, 0);
            while (WaitForSingleObject(thread, 0) == WAIT_TIMEOUT)
                spin(10);
            CloseHandle(thread);
            spin(200);
            if (GetCapture())
                ReleaseCapture();
            printf("  %d-%d %d\n", x0, x1, (int)SendMessageW(lv, LVM_GETSELECTEDCOUNT, 0, 0));
        }
        DestroyWindow(lv);
        spin(20);
    }
}

static void lv1541(void) {
    round1243 = 1;
    hook1541 = SetWindowsHookExW(WH_MOUSE, mouse1541, 0, GetCurrentThreadId());
    printf("lv1541: drag %d,%d, hook %d\n", GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG), hook1541 != 0);
    for (int r = 0; r < (int)(sizeof runs1541 / sizeof runs1541[0]); r++) {
        const char *run = runs1541[r];
        printf("lv1541: %s\n", run);
        refuse1243 = 0;
        refuse1541 = strchr(run, 'X') != 0;
        DWORD style = run[0] == 'i' ? LVS_ICON : run[0] == 's' ? LVS_SMALLICON : run[0] == 'l' ? LVS_LIST : LVS_REPORT;
        if (strchr(run, '1'))
            style |= LVS_SINGLESEL;
        int report = (style & LVS_TYPEMASK) == LVS_REPORT;
        HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | style, 10, 10, 300, 200, top, 0, GetModuleHandleW(0), 0);
        lv1541h = lv;
        if (report) {
            LVCOLUMNW col;
            memset(&col, 0, sizeof col);
            col.mask = LVCF_WIDTH | LVCF_TEXT;
            col.cx = 100;
            col.pszText = L"Name";
            SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
        }
        fill1084(lv, 8);
        DWORD ex = (strchr(run, 'C') ? LVS_EX_CHECKBOXES : 0) | (strchr(run, 'F') ? LVS_EX_FULLROWSELECT : 0);
        if (ex)
            SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, ex, ex);
        spin(50);
        for (int d = 0; d < (int)(sizeof drags1541 / sizeof drags1541[0]); d++) {
            char start = drags1541[d].start;
            if ((start == 'R' || start == 'L') && !report)
                continue;
            RECT last, first, one, label;
            rect_of(lv, 7, LVIR_BOUNDS, &last);
            rect_of(lv, 0, LVIR_LABEL, &first);
            rect_of(lv, 1, LVIR_BOUNDS, &one);
            rect_of(lv, 1, LVIR_LABEL, &label);
            POINT from;
            switch (start) {
            case 'B':
                from.x = report ? first.left + 3 : 290;
                from.y = report ? last.bottom + 15 : 190;
                break;
            case 'R':
                from.x = 210;
                from.y = last.bottom + 15;
                break;
            case 'L':
                from.x = one.left + 1;
                from.y = (one.top + one.bottom) / 2;
                break;
            default:
                from.x = label.left + 3;
                from.y = (one.top + one.bottom) / 2;
                break;
            }
            POINT pts[8];
            int n = 0;
            pts[n++] = from;
            pts[n] = from;
            pts[n++].y -= 6;
            for (const char *w = drags1541[d].path; *w; w++)
                pts[n++] = waypoint1541(lv, *w - '0', report, start);
            drag1541(lv, drags1541[d].name, pts, n, drags1541[d].keys, strchr(run, 'C') != 0);
        }
        DestroyWindow(lv);
        spin(20);
    }
    UnhookWindowsHookEx(hook1541);
    round1243 = 0;
}

/* lv1541b (#1541, both versions): which report rows a marquee takes, by
 * where its frame is across the row. Report lists as lv1541's (r, rI
 * with small images of 16, rC check boxes), each drag from x0 15 below
 * the last row, 6 up, then to x1 at item 4's middle, let go: x0 1 and x1
 * 3, 8, 12, 20, 30, 60, 90, 99; x0 99 and x1 90, 60, 30, 20, 8. Printed
 * as lv1541's. */
static void lv1541b(void) {
    static const char *const runs[] = {"r", "rI", "rC"};
    static const int across[][2] = {{1, 3}, {1, 8}, {1, 12}, {1, 20}, {1, 30}, {1, 60}, {1, 90}, {1, 99}, {99, 90}, {99, 60}, {99, 30}, {99, 20}, {99, 8}};
    round1243 = 1;
    hook1541 = SetWindowsHookExW(WH_MOUSE, mouse1541, 0, GetCurrentThreadId());
    for (int r = 0; r < 3; r++) {
        const char *run = runs[r];
        printf("lv1541b: %s\n", run);
        HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | LVS_REPORT, 10, 10, 300, 200, top, 0, GetModuleHandleW(0), 0);
        lv1541h = lv;
        if (strchr(run, 'I'))
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images(16));
        LVCOLUMNW col;
        memset(&col, 0, sizeof col);
        col.mask = LVCF_WIDTH | LVCF_TEXT;
        col.cx = 100;
        col.pszText = L"Name";
        SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
        fill1084(lv, 8);
        if (strchr(run, 'C'))
            SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
        spin(50);
        RECT last, four, icon, label;
        rect_of(lv, 7, LVIR_BOUNDS, &last);
        rect_of(lv, 4, LVIR_BOUNDS, &four);
        rect_of(lv, 4, LVIR_ICON, &icon);
        rect_of(lv, 4, LVIR_LABEL, &label);
        printf("  item 4: bounds %ld,%ld,%ld,%ld icon %ld,%ld,%ld,%ld label %ld,%ld,%ld,%ld\n", four.left, four.top, four.right, four.bottom, icon.left, icon.top, icon.right, icon.bottom, label.left, label.top, label.right, label.bottom);
        for (int d = 0; d < (int)(sizeof across / sizeof across[0]); d++) {
            POINT pts[3];
            pts[0].x = across[d][0];
            pts[0].y = last.bottom + 15;
            pts[1] = pts[0];
            pts[1].y -= 6;
            pts[2].x = across[d][1];
            pts[2].y = (four.top + four.bottom) / 2;
            char name[16];
            sprintf(name, "%d-%d", across[d][0], across[d][1]);
            drag1541(lv, name, pts, 3, 0, strchr(run, 'C') != 0);
        }
        DestroyWindow(lv);
        spin(20);
    }
    UnhookWindowsHookEx(hook1541);
    round1243 = 0;
}
