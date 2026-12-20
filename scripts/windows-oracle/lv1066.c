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
 * a state list, check boxes and another view.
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
#include <vssym32.h>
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

int main(int argc, char **argv) {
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
    if (argc > 1 && !strcmp(argv[1], "lv1087")) {
        lv1087();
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
