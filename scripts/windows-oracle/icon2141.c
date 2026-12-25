/* icon2141: what GetIconInfo and GetIconInfoExW give of the system's
 * cursors (LoadCursor(NULL, IDC_*)) and icons (LoadIcon(NULL, IDI_*)), and
 * how a property sheet's tab shows a page's icon (PSP_USEHICON) whose AND
 * mask is 1 under a colour, or whose colour has alpha (#2141, #2142).
 *
 * Built twice: `icon2141.exe` (comctl32 6, a manifest dependency, /DV6)
 * and `icon2141v5.exe` (comctl32 5). The system's cursors and icons are
 * measured by the first alone.
 *
 * The page icons are 16 x 16, made with CreateIconIndirect of a 32-bit
 * top-down DIB section and a 1-bit mask:
 *   "xor":   colour 0x00123456 everywhere, AND mask 0 in columns 0-7 and 1
 *            in 8-15;
 *   "alpha": colour 0x80123456 (straight) everywhere, AND mask 0.
 * The sheet's tab control's image list draws each with ImageList_Draw
 * (ILD_NORMAL, ILD_TRANSPARENT, ILD_IMAGE, ILD_MASK) at (0, 0) into a
 * 32-bit top-down DIB section filled with 0x0000FF00, sampled at (2, 2)
 * and (12, 2). The tab control itself is drawn by WM_PRINTCLIENT into such
 * a section: where 0x123456 is first found in the first tab and the row
 * there, from 2 before it, and the same place in the second tab. A
 * status bar's parts' icons (SB_SETICON) of the same two, drawn by
 * WM_PRINTCLIENT.
 */
#ifdef V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>

static DWORD *bits;
static HDC canvas_dc;
static HBITMAP canvas_bitmap;
static int canvas_w, canvas_h;

static void canvas(int w, int h)
{
    BITMAPINFO bi;
    int i;
    if (canvas_dc) {
        DeleteDC(canvas_dc);
        DeleteObject(canvas_bitmap);
    }
    ZeroMemory(&bi, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    canvas_bitmap = CreateDIBSection(NULL, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    canvas_dc = CreateCompatibleDC(NULL);
    SelectObject(canvas_dc, canvas_bitmap);
    canvas_w = w;
    canvas_h = h;
    for (i = 0; i < w * h; i++)
        bits[i] = 0x0000FF00;
}

static DWORD at(int x, int y)
{
    GdiFlush();
    if (x < 0 || y < 0 || x >= canvas_w || y >= canvas_h)
        return 0xFFFFFFFF;
    return bits[y * canvas_w + x];
}

static void print_bitmap(const char *what, HBITMAP bitmap)
{
    BITMAP bm;
    if (!bitmap) {
        printf(" %s none", what);
        return;
    }
    if (!GetObjectA(bitmap, sizeof bm, &bm)) {
        printf(" %s ?", what);
        return;
    }
    printf(" %s %ldx%ld %ubpp", what, bm.bmWidth, bm.bmHeight, bm.bmBitsPixel);
}

/* GetIconInfo and GetIconInfoExW of `handle`. */
static void info(const char *name, unsigned id, HICON handle)
{
    ICONINFO plain;
    ICONINFOEXW ex;
    char mod[MAX_PATH], res[MAX_PATH];
    BOOL ok;
    printf("%s %u: handle %s", name, id, handle ? "made" : "NULL");
    if (!handle) {
        printf("\n");
        return;
    }
    ZeroMemory(&plain, sizeof plain);
    ok = GetIconInfo(handle, &plain);
    printf("\n  GetIconInfo %d fIcon %d hot %lu,%lu", ok, plain.fIcon, plain.xHotspot, plain.yHotspot);
    print_bitmap("mask", plain.hbmMask);
    print_bitmap("colour", plain.hbmColor);
    printf("\n");
    if (ok) {
        DeleteObject(plain.hbmMask);
        if (plain.hbmColor)
            DeleteObject(plain.hbmColor);
    }
    ZeroMemory(&ex, sizeof ex);
    ex.cbSize = sizeof ex;
    ok = GetIconInfoExW(handle, &ex);
    WideCharToMultiByte(CP_ACP, 0, ex.szModName, -1, mod, MAX_PATH, NULL, NULL);
    WideCharToMultiByte(CP_ACP, 0, ex.szResName, -1, res, MAX_PATH, NULL, NULL);
    printf("  ExW %d fIcon %d hot %lu,%lu wResID %u mod \"%s\" res \"%s\"\n", ok, ex.fIcon, ex.xHotspot, ex.yHotspot, ex.wResID, mod, res);
    if (ok) {
        DeleteObject(ex.hbmMask);
        if (ex.hbmColor)
            DeleteObject(ex.hbmColor);
    }
}

static const struct {
    const char *name;
    unsigned id;
} cursors[] = {
    {"IDC_ARROW", 32512}, {"IDC_IBEAM", 32513}, {"IDC_WAIT", 32514}, {"IDC_CROSS", 32515},
    {"IDC_UPARROW", 32516}, {"IDC_SIZE", 32640}, {"IDC_ICON", 32641}, {"IDC_SIZENWSE", 32642},
    {"IDC_SIZENESW", 32643}, {"IDC_SIZEWE", 32644}, {"IDC_SIZENS", 32645}, {"IDC_SIZEALL", 32646},
    {"IDC_NO", 32648}, {"IDC_HAND", 32649}, {"IDC_APPSTARTING", 32650}, {"IDC_HELP", 32651},
    {"IDC_PIN", 32671}, {"IDC_PERSON", 32672},
};

static const struct {
    const char *name;
    unsigned id;
} icons[] = {
    {"IDI_APPLICATION", 32512}, {"IDI_HAND", 32513}, {"IDI_QUESTION", 32514}, {"IDI_EXCLAMATION", 32515},
    {"IDI_ASTERISK", 32516}, {"IDI_WINLOGO", 32517}, {"IDI_SHIELD", 32518},
};

/* ---- The property sheet ---- */

static HICON make_icon(int alpha)
{
    BITMAPINFO bi;
    DWORD *colour;
    BYTE mask[16 * 2];
    ICONINFO ii;
    HBITMAP colour_bitmap, mask_bitmap;
    HICON icon;
    int i;
    ZeroMemory(&bi, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 16;
    bi.bmiHeader.biHeight = -16;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    colour_bitmap = CreateDIBSection(NULL, &bi, DIB_RGB_COLORS, (void **)&colour, NULL, 0);
    for (i = 0; i < 256; i++)
        colour[i] = alpha ? 0x80123456 : 0x00123456;
    for (i = 0; i < 16; i++) {
        mask[2 * i] = 0x00;
        mask[2 * i + 1] = alpha ? 0x00 : 0xFF;
    }
    mask_bitmap = CreateBitmap(16, 16, 1, 1, mask);
    ZeroMemory(&ii, sizeof ii);
    ii.fIcon = TRUE;
    ii.hbmMask = mask_bitmap;
    ii.hbmColor = colour_bitmap;
    icon = CreateIconIndirect(&ii);
    DeleteObject(colour_bitmap);
    DeleteObject(mask_bitmap);
    return icon;
}

static INT_PTR CALLBACK page_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
    (void)hwnd; (void)wp; (void)lp;
    return msg == WM_INITDIALOG;
}

/* A page's dialog: WS_CHILD, no controls, 200 x 100 units. */
static WORD page_template[16];

static void list_draws(HIMAGELIST list, int index)
{
    static const struct {
        const char *name;
        UINT style;
    } styles[] = {{"ILD_NORMAL", ILD_NORMAL}, {"ILD_TRANSPARENT", ILD_TRANSPARENT}, {"ILD_IMAGE", ILD_IMAGE}, {"ILD_MASK", ILD_MASK}};
    int i;
    for (i = 0; i < 4; i++) {
        BOOL ok;
        canvas(16, 16);
        ok = ImageList_Draw(list, index, canvas_dc, 0, 0, styles[i].style);
        printf("  image %d %s %d: (2,2) %08lX (12,2) %08lX\n", index, styles[i].name, ok, at(2, 2), at(12, 2));
    }
}

static void sheet(void)
{
    PROPSHEETPAGEW pages[2];
    PROPSHEETHEADERW header;
    HICON xor_icon = make_icon(0), alpha_icon = make_icon(1);
    HWND hwnd, tab;
    HIMAGELIST list;
    IMAGEINFO ii;
    RECT item0, item1, client;
    int i, found_x = -1, found_y = -1, x, y;
    DLGTEMPLATE *t = (DLGTEMPLATE *)page_template;
    ZeroMemory(page_template, sizeof page_template);
    t->style = WS_CHILD | WS_DISABLED;
    t->cx = 200;
    t->cy = 100;
    ZeroMemory(pages, sizeof pages);
    for (i = 0; i < 2; i++) {
        pages[i].dwSize = sizeof pages[i];
        pages[i].dwFlags = PSP_DLGINDIRECT | PSP_USEHICON | PSP_USETITLE;
        pages[i].hInstance = GetModuleHandleW(NULL);
        pages[i].pResource = t;
        pages[i].hIcon = i ? alpha_icon : xor_icon;
        pages[i].pszTitle = i ? L"Alpha" : L"Xor";
        pages[i].pfnDlgProc = page_proc;
    }
    ZeroMemory(&header, sizeof header);
    header.dwSize = sizeof header;
    header.dwFlags = PSH_PROPSHEETPAGE | PSH_MODELESS | PSH_NOAPPLYNOW;
    header.hInstance = GetModuleHandleW(NULL);
    header.pszCaption = L"Sheet 2141";
    header.nPages = 2;
    header.ppsp = pages;
    hwnd = (HWND)PropertySheetW(&header);
    printf("sheet: %s\n", hwnd ? "made" : "NULL");
    if (!hwnd)
        return;
    tab = PropSheet_GetTabControl(hwnd);
    list = TabCtrl_GetImageList(tab);
    printf("  tab image list %s, %d images", list ? "made" : "none", list ? ImageList_GetImageCount(list) : 0);
    if (list && ImageList_GetImageInfo(list, 0, &ii)) {
        print_bitmap("image", ii.hbmImage);
        print_bitmap("mask", ii.hbmMask);
    }
    printf("\n");
    if (list) {
        list_draws(list, 0);
        list_draws(list, 1);
    }
    GetClientRect(tab, &client);
    TabCtrl_GetItemRect(tab, 0, &item0);
    TabCtrl_GetItemRect(tab, 1, &item1);
    printf("  tab client %ld,%ld,%ld,%ld item 0 %ld,%ld,%ld,%ld item 1 %ld,%ld,%ld,%ld (selected %d)\n", client.left, client.top, client.right, client.bottom, item0.left, item0.top, item0.right, item0.bottom, item1.left, item1.top, item1.right, item1.bottom, TabCtrl_GetCurSel(tab));
    canvas(client.right, client.bottom);
    SendMessageW(tab, WM_PRINTCLIENT, (WPARAM)canvas_dc, PRF_CLIENT | PRF_ERASEBKGND);
    for (y = item0.top; y < item0.bottom && found_x < 0; y++)
        for (x = item0.left; x < item0.right; x++)
            if ((at(x, y) & 0xFFFFFF) == 0x123456) {
                found_x = x;
                found_y = y;
                break;
            }
    if (found_x < 0) {
        printf("  tab 0: no 0x123456\n");
    } else {
        printf("  tab 0: 0x123456 first at %ld,%ld of the item; row from 2 before:", found_x - item0.left, found_y - item0.top);
        for (x = found_x - 2; x < found_x + 18; x++)
            printf(" %06lX", at(x, found_y) & 0xFFFFFF);
        printf("\n  tab 1 there:");
        for (x = found_x - 2; x < found_x + 18; x++)
            printf(" %06lX", at(x - item0.left + item1.left, found_y - item0.top + item1.top) & 0xFFFFFF);
        printf("\n");
    }
    DestroyWindow(hwnd);
}

/* A status bar's parts' icons (SB_SETICON): part 0 the "xor" icon, part 1
 * the "alpha" one; the bar drawn by WM_PRINTCLIENT, a row 2 below each
 * icon's top from 1 before its left (the icon at the part's left and 2
 * in, centred in its height, sb1291.c). */
static void status_bar(void)
{
    HICON xor_icon = make_icon(0), alpha_icon = make_icon(1);
    HWND parent, bar;
    int edges[2] = {200, -1}, part, x;
    RECT client, rect;
    parent = CreateWindowExW(0, L"STATIC", L"bar 2141", WS_OVERLAPPEDWINDOW, 0, 0, 500, 200, NULL, NULL, GetModuleHandleW(NULL), NULL);
    bar = CreateWindowExW(0, STATUSCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, parent, NULL, GetModuleHandleW(NULL), NULL);
    printf("status bar: %s\n", bar ? "made" : "NULL");
    if (!bar)
        return;
    SendMessageW(bar, SB_SETPARTS, 2, (LPARAM)edges);
    SendMessageW(bar, SB_SETICON, 0, (LPARAM)xor_icon);
    SendMessageW(bar, SB_SETICON, 1, (LPARAM)alpha_icon);
    GetClientRect(bar, &client);
    canvas(client.right, client.bottom);
    SendMessageW(bar, WM_PRINTCLIENT, (WPARAM)canvas_dc, PRF_CLIENT | PRF_ERASEBKGND);
    for (part = 0; part < 2; part++) {
        int left, top;
        SendMessageW(bar, SB_GETRECT, part, (LPARAM)&rect);
        left = rect.left + 2;
        top = rect.top + (rect.bottom - rect.top - 16) / 2;
        printf("  part %d %ld,%ld,%ld,%ld icon at %d,%d; row %d from %d:", part, rect.left, rect.top, rect.right, rect.bottom, left, top, top + 2, left - 1);
        for (x = left - 1; x < left + 17; x++)
            printf(" %06lX", at(x, top + 2) & 0xFFFFFF);
        printf("\n");
    }
    DestroyWindow(parent);
}

int main(void)
{
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES};
    int i;
    InitCommonControlsEx(&icc);
#ifdef V6
    printf("comctl32 6\n");
    printf("SM_CXCURSOR %d SM_CYCURSOR %d SM_CXICON %d\n", GetSystemMetrics(SM_CXCURSOR), GetSystemMetrics(SM_CYCURSOR), GetSystemMetrics(SM_CXICON));
    for (i = 0; i < (int)(sizeof cursors / sizeof cursors[0]); i++)
        info(cursors[i].name, cursors[i].id, LoadCursorW(NULL, MAKEINTRESOURCEW(cursors[i].id)));
    info("copycursor-IDC_IBEAM", 32513, CopyIcon(LoadCursorW(NULL, MAKEINTRESOURCEW(32513))));
    for (i = 0; i < (int)(sizeof icons / sizeof icons[0]); i++)
        info(icons[i].name, icons[i].id, LoadIconW(NULL, MAKEINTRESOURCEW(icons[i].id)));
#else
    printf("comctl32 5\n");
#endif
    sheet();
    status_bar();
    return 0;
}
