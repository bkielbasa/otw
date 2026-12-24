/* How a report list view (comctl32 version 6) gets an item's image the
 * parent keeps (#1920: WinSCP's file panels answer I_IMAGECALLBACK through
 * LVN_GETDISPINFO): which LVN_GETDISPINFOW notifications (item, subitem,
 * mask) an insert, LVM_GETITEM and a paint send for items with and
 * without LVIF_IMAGE, with I_IMAGECALLBACK, I_IMAGENONE and an index;
 * what LVM_GETITEM answers; which image a paint draws (the pixel in the
 * middle of LVIR_ICON); and what LVIF_DI_SETITEM keeps.
 *
 *   cl /nologo /W3 lvimg1920.c user32.lib gdi32.lib comctl32.lib
 *   lvimg1920.exe > lvimg1920.txt
 *
 * The small image list's images are solid: 0 red, 1 green, 2 blue, 3
 * yellow. The parent answers LVIF_IMAGE with 2 (round 2: 3, with
 * LVIF_DI_SETITEM) and LVIF_TEXT with "cbN". */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static int answer_image = 2, keep;
static HWND list;

static LRESULT CALLBACK parent_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_NOTIFY && ((NMHDR *)lparam)->hwndFrom == list) {
        NMHDR *h = (NMHDR *)lparam;
        if (h->code == LVN_GETDISPINFOW) {
            NMLVDISPINFOW *d = (NMLVDISPINFOW *)lparam;
            printf("  GETDISPINFOW item %d sub %d mask %04x stateMask %04x iImage %d cchTextMax %d\n", d->item.iItem, d->item.iSubItem, d->item.mask, d->item.stateMask, d->item.iImage,
                   (d->item.mask & LVIF_TEXT) ? d->item.cchTextMax : -1);
            if (d->item.mask & LVIF_IMAGE)
                d->item.iImage = answer_image;
            if (d->item.mask & LVIF_TEXT)
                wsprintfW(d->item.pszText, L"cb%d", d->item.iItem);
            if (keep)
                d->item.mask |= LVIF_DI_SETITEM;
        } else if (h->code == LVN_ODCACHEHINT) {
            NMLVCACHEHINT *c = (NMLVCACHEHINT *)lparam;
            printf("  ODCACHEHINT %d %d\n", c->iFrom, c->iTo);
        } else if (h->code == LVN_GETDISPINFOA) {
            printf("  GETDISPINFOA\n");
        }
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

static const char *colour(COLORREF c) {
    static char buf[32];
    switch (c) {
    case RGB(255, 0, 0): return "red(0)";
    case RGB(0, 255, 0): return "green(1)";
    case RGB(0, 0, 255): return "blue(2)";
    case RGB(255, 255, 0): return "yellow(3)";
    case RGB(255, 255, 255): return "white(none)";
    }
    sprintf(buf, "%06lx", (unsigned long)c);
    return buf;
}

static void get_items(const char *what) {
    printf("%s:\n", what);
    for (int i = 0; i < 5; i++) {
        LVITEMW item = {0};
        item.mask = LVIF_IMAGE;
        item.iItem = i;
        item.iImage = 77;
        BOOL ok = (BOOL)SendMessageW(list, LVM_GETITEMW, 0, (LPARAM)&item);
        printf(" LVM_GETITEM(LVIF_IMAGE) item %d -> %d iImage %d\n", i, ok, item.iImage);
    }
}

static void paint(const char *what) {
    printf("%s:\n", what);
    InvalidateRect(list, NULL, TRUE);
    UpdateWindow(list);
    HDC dc = GetDC(list);
    for (int i = 0; i < 5; i++) {
        RECT r = {LVIR_ICON};
        SendMessageW(list, LVM_GETITEMRECT, i, (LPARAM)&r);
        printf(" item %d icon %ld %ld %ld %ld pixel %s\n", i, r.left, r.top, r.right, r.bottom, colour(GetPixel(dc, (r.left + r.right) / 2, (r.top + r.bottom) / 2)));
    }
    ReleaseDC(list, dc);
}

static HIMAGELIST solid_list(int size) {
    HIMAGELIST images = ImageList_Create(size, size, ILC_COLOR32, 4, 0);
    static const COLORREF solid[] = {RGB(255, 0, 0), RGB(0, 255, 0), RGB(0, 0, 255), RGB(255, 255, 0)};
    HDC screen = GetDC(NULL);
    for (int i = 0; i < 4; i++) {
        HBITMAP bmp = CreateCompatibleBitmap(screen, size, size);
        HDC mem = CreateCompatibleDC(screen);
        HGDIOBJ old = SelectObject(mem, bmp);
        HBRUSH brush = CreateSolidBrush(solid[i]);
        RECT r = {0, 0, size, size};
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

/* Round 1992 (`lvimg1920.exe views1992`): an LVS_OWNERDATA list in the
 * report, list, small and large icon views, and an ordinary list in the
 * three views that are not the report: the same notifications, images
 * drawn and LVM_GETITEM answers as round 1920 printed for the report. */
static void views1992(HWND top) {
    static const struct {
        DWORD style;
        const char *what;
    } views[] = {
        {LVS_REPORT | LVS_OWNERDATA, "ownerdata report"}, {LVS_LIST | LVS_OWNERDATA, "ownerdata list"},
        {LVS_SMALLICON | LVS_OWNERDATA, "ownerdata smallicon"}, {LVS_ICON | LVS_OWNERDATA, "ownerdata icon"},
        {LVS_LIST, "list"}, {LVS_SMALLICON, "smallicon"}, {LVS_ICON, "icon"},
    };
    HIMAGELIST small = solid_list(16), large = solid_list(32);
    for (int v = 0; v < sizeof views / sizeof *views; v++) {
        printf("view %s:\n", views[v].what);
        list = CreateWindowExW(0, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_SHAREIMAGELISTS | views[v].style, 0, 0, 400, 300, top, (HMENU)7, GetModuleHandleW(NULL), NULL);
        SendMessageW(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)small);
        SendMessageW(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)large);
        LVCOLUMNW col = {LVCF_WIDTH | LVCF_TEXT, 0, 150, L"Name"};
        SendMessageW(list, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
        col.pszText = L"Type";
        SendMessageW(list, LVM_INSERTCOLUMNW, 1, (LPARAM)&col);
        if (views[v].style & LVS_OWNERDATA) {
            printf("set item count 5:\n");
            SendMessageW(list, LVM_SETITEMCOUNT, 5, 0);
        } else {
            static const struct {
                UINT mask;
                WCHAR *text;
                int image;
            } items[] = {
                {LVIF_TEXT, L"no image", 0},
                {LVIF_TEXT | LVIF_IMAGE, L"callback", I_IMAGECALLBACK},
                {LVIF_TEXT | LVIF_IMAGE, LPSTR_TEXTCALLBACKW, I_IMAGECALLBACK},
                {LVIF_TEXT | LVIF_IMAGE, LPSTR_TEXTCALLBACKW, 1},
                {LVIF_TEXT | LVIF_IMAGE, L"none", I_IMAGENONE},
            };
            for (int i = 0; i < 5; i++) {
                LVITEMW item = {0};
                item.mask = items[i].mask;
                item.iItem = i;
                item.pszText = items[i].text;
                item.iImage = items[i].image;
                printf("insert %d:\n", i);
                SendMessageW(list, LVM_INSERTITEMW, 0, (LPARAM)&item);
            }
        }
        pump();
        answer_image = 2;
        get_items("get");
        paint("paint");
        pump();
        answer_image = 3;
        keep = 1;
        paint("paint (answers 3 with LVIF_DI_SETITEM)");
        keep = 0;
        answer_image = 0;
        paint("paint again (answers 0)");
        DestroyWindow(list);
        list = NULL;
    }
}

int main(int argc, char **argv) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"lvimg1920";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);
    HWND top = CreateWindowExW(0, L"lvimg1920", L"lvimg1920", WS_POPUP | WS_VISIBLE, 50, 50, 400, 300, NULL, NULL, wc.hInstance, NULL);
    list = CreateWindowExW(0, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_REPORT, 0, 0, 400, 300, top, (HMENU)7, wc.hInstance, NULL);
    printf("parent unicode %d\n", IsWindowUnicode(top));
    if (argc > 1 && !strcmp(argv[1], "views1992")) {
        DestroyWindow(list);
        views1992(top);
        DestroyWindow(top);
        return 0;
    }
    HIMAGELIST images = ImageList_Create(16, 16, ILC_COLOR32, 4, 0);
    static const COLORREF solid[] = {RGB(255, 0, 0), RGB(0, 255, 0), RGB(0, 0, 255), RGB(255, 255, 0)};
    HDC screen = GetDC(NULL);
    for (int i = 0; i < 4; i++) {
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
    SendMessageW(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images);
    LVCOLUMNW col = {LVCF_WIDTH | LVCF_TEXT, 0, 150, L"Name"};
    SendMessageW(list, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
    col.pszText = L"Type";
    SendMessageW(list, LVM_INSERTCOLUMNW, 1, (LPARAM)&col);
    static const struct {
        UINT mask;
        WCHAR *text;
        int image;
        const char *what;
    } items[] = {
        {LVIF_TEXT, L"no image", 0, "text, no LVIF_IMAGE"},
        {LVIF_TEXT | LVIF_IMAGE, L"callback", I_IMAGECALLBACK, "text, I_IMAGECALLBACK"},
        {LVIF_TEXT | LVIF_IMAGE, LPSTR_TEXTCALLBACKW, I_IMAGECALLBACK, "LPSTR_TEXTCALLBACK, I_IMAGECALLBACK"},
        {LVIF_TEXT | LVIF_IMAGE, LPSTR_TEXTCALLBACKW, 1, "LPSTR_TEXTCALLBACK, image 1"},
        {LVIF_TEXT | LVIF_IMAGE, L"none", I_IMAGENONE, "text, I_IMAGENONE"},
    };
    for (int i = 0; i < 5; i++) {
        LVITEMW item = {0};
        item.mask = items[i].mask;
        item.iItem = i;
        item.pszText = items[i].text;
        item.iImage = items[i].image;
        printf("insert %d (%s):\n", i, items[i].what);
        SendMessageW(list, LVM_INSERTITEMW, 0, (LPARAM)&item);
    }
    pump();
    get_items("get");
    paint("paint");
    pump();
    printf("round 2: answers 3 with LVIF_DI_SETITEM\n");
    answer_image = 3;
    keep = 1;
    paint("paint");
    keep = 0;
    answer_image = 0;
    paint("paint again (answers 0, no LVIF_DI_SETITEM)");
    get_items("get");
    printf("set item 1 image I_IMAGECALLBACK again:\n");
    LVITEMW again = {0};
    again.mask = LVIF_IMAGE;
    again.iItem = 1;
    again.iImage = I_IMAGECALLBACK;
    SendMessageW(list, LVM_SETITEMW, 0, (LPARAM)&again);
    paint("paint");
    DestroyWindow(top);
    return 0;
}
