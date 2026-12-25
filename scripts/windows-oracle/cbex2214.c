/* cbex2214.c: how a ComboBoxEx32 lays out and draws its items' images
 * (#2214: 7-Zip File Manager's address bar).
 *
 *   cl /nologo /W3 cbex2214.c user32.lib gdi32.lib comctl32.lib
 *   (with a comctl32 6 manifest by default; /DNOMANIFEST: comctl32 5.82)
 *   cbex2214.exe > cbex2214.txt
 *
 * Prints the COMBOBOXEXITEMW and NMCOMBOBOXEXW layouts of this width, then
 * for a CBS_DROPDOWN and a CBS_DROPDOWNLIST ComboBoxEx32 (id 42, 10,10
 * 300 x 200 in a shown popup, the default GUI font):
 *
 * - its child windows (class, id, style, rect in the ComboBoxEx's client)
 *   and GetComboBoxInfo of its combo box, before and after
 *   CBEM_SETIMAGELIST (a 16 x 16 list of solid images: 0 red, 1 green,
 *   2 blue, 3 yellow, 4 magenta, 5 cyan) and after the items;
 * - three items: 0 "zero" image 0 selected 1 indent 0; 1 "one" image 2
 *   selected 3 indent 1; 2 LPSTR_TEXTCALLBACK, I_IMAGECALLBACK both, and
 *   I_INDENTCALLBACK, which the parent answers with "cb", 4, 5 and 2;
 * - every WM_NOTIFY and WM_COMMAND the parent gets (CBEN_GETDISPINFOW:
 *   mask, iItem and the fields asked);
 * - for no selection and each item selected: where each solid colour is
 *   in the ComboBoxEx (its bounding box, from PrintWindow of the popup)
 *   and where the field's dark (text) pixels are;
 * - the list dropped with item 1 selected: per row, the colours' boxes
 *   and the row's text pixels, from PrintWindow of the list window, and
 *   the item height. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <stddef.h>
#ifndef NOMANIFEST
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top, cbex;
static const COLORREF solid[6] = {RGB(255, 0, 0), RGB(0, 255, 0), RGB(0, 0, 255), RGB(255, 255, 0), RGB(255, 0, 255), RGB(0, 255, 255)};
static const char *names[6] = {"red(0)", "green(1)", "blue(2)", "yellow(3)", "magenta(4)", "cyan(5)"};

static void print_item(const char *what, const COMBOBOXEXITEMW *it) {
    printf("    %s mask %x iItem %d iImage %d iSelectedImage %d iOverlay %d iIndent %d cchTextMax %d text %s\n", what, it->mask, (int)it->iItem, it->iImage, it->iSelectedImage,
           it->iOverlay, it->iIndent, it->cchTextMax, it->pszText == NULL ? "null" : (it->pszText == LPSTR_TEXTCALLBACKW ? "callback" : "buffer"));
}

static LRESULT CALLBACK parent_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lparam;
        printf("   WM_NOTIFY id %u code %d from %s\n", (unsigned)h->idFrom, (int)h->code, h->hwndFrom == cbex ? "cbex" : "other");
        if (h->code == CBEN_GETDISPINFOW) {
            NMCOMBOBOXEXW *n = (NMCOMBOBOXEXW *)lparam;
            print_item("GETDISPINFOW", &n->ceItem);
            if (n->ceItem.mask & CBEIF_IMAGE)
                n->ceItem.iImage = 4;
            if (n->ceItem.mask & CBEIF_SELECTEDIMAGE)
                n->ceItem.iSelectedImage = 5;
            if (n->ceItem.mask & CBEIF_INDENT)
                n->ceItem.iIndent = 2;
            if ((n->ceItem.mask & CBEIF_TEXT) && n->ceItem.pszText && n->ceItem.cchTextMax > 2)
                lstrcpyW(n->ceItem.pszText, L"cb");
        } else if (h->code == CBEN_INSERTITEM || h->code == CBEN_DELETEITEM) {
            print_item(h->code == CBEN_INSERTITEM ? "INSERTITEM" : "DELETEITEM", &((NMCOMBOBOXEXW *)lparam)->ceItem);
        }
        return 0;
    }
    if (msg == WM_COMMAND && (HWND)lparam == cbex) {
        printf("   WM_COMMAND id %u code %u\n", LOWORD(wparam), HIWORD(wparam));
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static void pump(void) {
    MSG msg;
    while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

static BOOL CALLBACK print_child(HWND child, LPARAM depth) {
    WCHAR cls[64];
    RECT r;
    GetClassNameW(child, cls, 64);
    GetWindowRect(child, &r);
    MapWindowPoints(NULL, cbex, (POINT *)&r, 2);
    printf("    child %ls id %d style %08lx parent %s rect %ld %ld %ld %ld\n", cls, GetDlgCtrlID(child), (unsigned long)GetWindowLongW(child, GWL_STYLE),
           GetParent(child) == cbex ? "cbex" : "combo", r.left, r.top, r.right, r.bottom);
    return TRUE;
}

static void windows(const char *what) {
    RECT r;
    printf("  %s:\n", what);
    GetWindowRect(cbex, &r);
    printf("    cbex %ld x %ld\n", r.right - r.left, r.bottom - r.top);
    EnumChildWindows(cbex, print_child, 0);
    HWND combo = (HWND)SendMessageW(cbex, CBEM_GETCOMBOCONTROL, 0, 0);
    COMBOBOXINFO info = {sizeof info};
    if (combo && GetComboBoxInfo(combo, &info))
        printf("    comboinfo item %ld %ld %ld %ld button %ld %ld %ld %ld edit %s\n", info.rcItem.left, info.rcItem.top, info.rcItem.right, info.rcItem.bottom, info.rcButton.left,
               info.rcButton.top, info.rcButton.right, info.rcButton.bottom, info.hwndItem == (HWND)SendMessageW(cbex, CBEM_GETEDITCONTROL, 0, 0) && info.hwndItem ? "edit" : "none");
    printf("    itemheight field %d item %d\n", (int)SendMessageW(cbex, CB_GETITEMHEIGHT, (WPARAM)-1, 0), (int)SendMessageW(cbex, CB_GETITEMHEIGHT, 0, 0));
}

/* The window `w` as it paints, in a memory DC (PrintWindow). */
static HDC shot(HWND w, HBITMAP *bmp, int *width, int *height) {
    RECT r;
    GetWindowRect(w, &r);
    *width = r.right - r.left;
    *height = r.bottom - r.top;
    HDC screen = GetDC(NULL);
    HDC mem = CreateCompatibleDC(screen);
    *bmp = CreateCompatibleBitmap(screen, *width, *height);
    SelectObject(mem, *bmp);
    ReleaseDC(NULL, screen);
    PrintWindow(w, mem, 2 /* PW_RENDERFULLCONTENT */);
    return mem;
}

/* Bounding boxes of each solid colour and of dark pixels in x0..x1, y0..y1
 * of the DC, printed relative to (ox, oy). */
static void boxes(HDC dc, int x0, int y0, int x1, int y1, int ox, int oy, const char *indent) {
    /* 0..5 the solid images, 6 COLOR_HIGHLIGHT, 7 "ink": anything that is
       none of those nor COLOR_WINDOW nor COLOR_BTNFACE (text, the focus
       rectangle). */
    static const char *more[2] = {"highlight", "ink"};
    COLORREF highlight = GetSysColor(COLOR_HIGHLIGHT), window = GetSysColor(COLOR_WINDOW), face = GetSysColor(COLOR_BTNFACE);
    for (int c = 0; c < 8; c++) {
        int l = 100000, t = 100000, r = -1, b = -1;
        for (int y = y0; y < y1; y++)
            for (int x = x0; x < x1; x++) {
                COLORREF p = GetPixel(dc, x, y);
                int known = p == highlight || p == window || p == face;
                for (int s = 0; s < 6; s++)
                    known |= p == solid[s];
                int hit = c < 6 ? p == solid[c] : c == 6 ? p == highlight : !known;
                if (hit) {
                    if (x < l) l = x;
                    if (y < t) t = y;
                    if (x + 1 > r) r = x + 1;
                    if (y + 1 > b) b = y + 1;
                }
            }
        if (r >= 0)
            printf("%s%s %d %d %d %d\n", indent, c < 6 ? names[c] : more[c - 6], l - ox, t - oy, r - ox, b - oy);
    }
}

static void paint(const char *what) {
    printf("  paint %s:\n", what);
    InvalidateRect(cbex, NULL, TRUE);
    UpdateWindow(cbex);
    pump();
    HBITMAP bmp;
    int w, h;
    HDC dc = shot(top, &bmp, &w, &h);
    RECT r;
    GetWindowRect(cbex, &r);
    POINT at = {r.left, r.top};
    RECT tr;
    GetWindowRect(top, &tr);
    int ox = at.x - tr.left, oy = at.y - tr.top;
    /* The combo box's field: GetComboBoxInfo's rcItem. */
    HWND combo = (HWND)SendMessageW(cbex, CBEM_GETCOMBOCONTROL, 0, 0);
    COMBOBOXINFO info = {sizeof info};
    GetComboBoxInfo(combo, &info);
    RECT cr;
    GetWindowRect(combo, &cr);
    int cx = cr.left - tr.left, cy = cr.top - tr.top;
    boxes(dc, cx + info.rcItem.left, cy + info.rcItem.top, cx + info.rcItem.right, cy + info.rcItem.bottom, ox, oy, "    ");
    printf("    pixel at 11 11 %06lx\n", (unsigned long)GetPixel(dc, ox + 11, oy + 11));
    DeleteDC(dc);
    DeleteObject(bmp);
}

static void dropped(void) {
    HWND combo = (HWND)SendMessageW(cbex, CBEM_GETCOMBOCONTROL, 0, 0);
    COMBOBOXINFO info = {sizeof info};
    SendMessageW(cbex, CB_SETCURSEL, 1, 0);
    printf("  drop (item 1 selected):\n");
    SendMessageW(cbex, CB_SHOWDROPDOWN, TRUE, 0);
    pump();
    GetComboBoxInfo(combo, &info);
    UpdateWindow(info.hwndList);
    pump();
    int rowh = (int)SendMessageW(info.hwndList, LB_GETITEMHEIGHT, 0, 0);
    printf("    list item height %d cursel %d\n", rowh, (int)SendMessageW(info.hwndList, LB_GETCURSEL, 0, 0));
    HBITMAP bmp;
    int w, h;
    HDC dc = shot(info.hwndList, &bmp, &w, &h);
    RECT lr, lc;
    GetWindowRect(info.hwndList, &lr);
    GetClientRect(info.hwndList, &lc);
    MapWindowPoints(info.hwndList, NULL, (POINT *)&lc, 2);
    int ox = lc.left - lr.left, oy = lc.top - lr.top;
    for (int i = 0; i < 3; i++) {
        RECT ir;
        SendMessageW(info.hwndList, LB_GETITEMRECT, i, (LPARAM)&ir);
        printf("    row %d rect %ld %ld %ld %ld\n", i, ir.left, ir.top, ir.right, ir.bottom);
        boxes(dc, ox + ir.left, oy + ir.top, ox + ir.right, oy + ir.bottom, ox, oy, "     ");
        /* The pixel in the middle of where the row's image is, its indent
           10 a level (0, 1 and 2 for rows 0, 1 and 2). */
        printf("     pixel at %d %ld %06lx\n", 3 + 10 * i + 8, ir.top + 8, (unsigned long)GetPixel(dc, ox + 3 + 10 * i + 8, oy + ir.top + 8));
    }
    printf("    highlight %06lx\n", (unsigned long)GetSysColor(COLOR_HIGHLIGHT));
    DeleteDC(dc);
    DeleteObject(bmp);
    SendMessageW(cbex, CB_SHOWDROPDOWN, FALSE, 0);
    pump();
}

static HIMAGELIST solid_list(void) {
    HIMAGELIST images = ImageList_Create(16, 16, ILC_COLOR32, 6, 0);
    HDC screen = GetDC(NULL);
    for (int i = 0; i < 6; i++) {
        HBITMAP bmp = CreateCompatibleBitmap(screen, 16, 16);
        HDC mem = CreateCompatibleDC(screen);
        HGDIOBJ old = SelectObject(mem, bmp);
        HBRUSH brush = CreateSolidBrush(solid[i]);
        RECT r = {0, 0, 16, 16};
        FillRect(mem, &r, brush);
        DeleteObject(brush);
        SelectObject(mem, old);
        DeleteDC(mem);
        ImageList_Add(images, bmp, NULL);
        DeleteObject(bmp);
    }
    ReleaseDC(NULL, screen);
    return images;
}

static void one(DWORD kind, const char *what, HIMAGELIST images) {
    printf("%s:\n", what);
    printf("  create:\n");
    cbex = CreateWindowExW(0, WC_COMBOBOXEXW, L"", WS_CHILD | WS_VISIBLE | WS_VSCROLL | kind, 10, 10, 300, 200, top, (HMENU)42, GetModuleHandleW(NULL), NULL);
    SendMessageW(cbex, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), TRUE);
    pump();
    windows("made");
    printf("  setimagelist:\n");
    SendMessageW(cbex, CBEM_SETIMAGELIST, 0, (LPARAM)images);
    pump();
    windows("with images");
    printf("  insert:\n");
    COMBOBOXEXITEMW it = {0};
    it.mask = CBEIF_TEXT | CBEIF_IMAGE | CBEIF_SELECTEDIMAGE | CBEIF_INDENT;
    it.iItem = 0;
    it.pszText = L"zero";
    it.iImage = 0, it.iSelectedImage = 1, it.iIndent = 0;
    SendMessageW(cbex, CBEM_INSERTITEMW, 0, (LPARAM)&it);
    it.iItem = 1;
    it.pszText = L"one";
    it.iImage = 2, it.iSelectedImage = 3, it.iIndent = 1;
    SendMessageW(cbex, CBEM_INSERTITEMW, 0, (LPARAM)&it);
    it.iItem = 2;
    it.pszText = LPSTR_TEXTCALLBACKW;
    it.iImage = I_IMAGECALLBACK, it.iSelectedImage = I_IMAGECALLBACK, it.iIndent = I_INDENTCALLBACK;
    SendMessageW(cbex, CBEM_INSERTITEMW, 0, (LPARAM)&it);
    pump();
    windows("with items");
    printf("  getitem 2:\n");
    COMBOBOXEXITEMW g = {0};
    WCHAR buf[32];
    g.mask = CBEIF_TEXT | CBEIF_IMAGE | CBEIF_SELECTEDIMAGE | CBEIF_INDENT;
    g.iItem = 2;
    g.pszText = buf;
    g.cchTextMax = 32;
    buf[0] = 0;
    SendMessageW(cbex, CBEM_GETITEMW, 0, (LPARAM)&g);
    print_item("got", &g);
    paint("none selected");
    for (int i = 0; i < 3; i++) {
        char name[32];
        printf("  setcursel %d:\n", i);
        SendMessageW(cbex, CB_SETCURSEL, i, 0);
        sprintf(name, "item %d selected", i);
        paint(name);
    }
    printf("  focus:\n");
    SetFocus(cbex);
    pump();
    paint("item 2 selected, focused");
    dropped();
    SetFocus(top);
    pump();
    paint("item 1 selected after the drop");
    DestroyWindow(cbex);
    pump();
}

int main(void) {
    printf("COMBOBOXEXITEMW size %u mask %u iItem %u pszText %u cchTextMax %u iImage %u iSelectedImage %u iOverlay %u iIndent %u lParam %u\n", (unsigned)sizeof(COMBOBOXEXITEMW),
           (unsigned)offsetof(COMBOBOXEXITEMW, mask), (unsigned)offsetof(COMBOBOXEXITEMW, iItem), (unsigned)offsetof(COMBOBOXEXITEMW, pszText),
           (unsigned)offsetof(COMBOBOXEXITEMW, cchTextMax), (unsigned)offsetof(COMBOBOXEXITEMW, iImage), (unsigned)offsetof(COMBOBOXEXITEMW, iSelectedImage),
           (unsigned)offsetof(COMBOBOXEXITEMW, iOverlay), (unsigned)offsetof(COMBOBOXEXITEMW, iIndent), (unsigned)offsetof(COMBOBOXEXITEMW, lParam));
    printf("NMCOMBOBOXEXW size %u ceItem %u\n", (unsigned)sizeof(NMCOMBOBOXEXW), (unsigned)offsetof(NMCOMBOBOXEXW, ceItem));
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_USEREX_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.lpszClassName = L"cbex2214";
    RegisterClassW(&wc);
    top = CreateWindowExW(WS_EX_TOPMOST, L"cbex2214", L"cbex2214", WS_POPUP | WS_VISIBLE, 50, 50, 400, 300, NULL, NULL, wc.hInstance, NULL);
    pump();
    HIMAGELIST images = solid_list();
    one(CBS_DROPDOWN, "CBS_DROPDOWN", images);
    one(CBS_DROPDOWNLIST, "CBS_DROPDOWNLIST", images);
    return 0;
}
