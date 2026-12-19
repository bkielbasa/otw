/* A list view's icons left of or above 0, and LVM_ARRANGE with
 * LVA_SNAPTOGRID (#989, past lv977.c): where LVM_GETORIGIN, the view
 * rectangle and the scroll bars go when LVM_SETITEMPOSITION puts an item
 * at a negative point and back, how many to a row LVM_ARRANGE puts with
 * the origin left of 0, and where LVA_SNAPTOGRID puts items off their
 * cells and those it finds there.
 *
 *   cl /nologo /W3 lv989.c user32.lib gdi32.lib comctl32.lib
 *   lv989.exe > lv989.txt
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

static void bars(HWND hwnd) {
    RECT cr, vr = {0};
    GetClientRect(hwnd, &cr);
    printf(" [style %08lx client %ld x %ld", (DWORD)GetWindowLongW(hwnd, GWL_STYLE), cr.right, cr.bottom);
    for (int bar = 0; bar < 2; bar++) {
        SCROLLINFO si;
        memset(&si, 0, sizeof si);
        si.cbSize = sizeof si;
        si.fMask = SIF_ALL;
        BOOL ok = GetScrollInfo(hwnd, bar ? SB_VERT : SB_HORZ, &si);
        printf("; %s %d: %d..%d page %u pos %d", bar ? "V" : "H", ok, si.nMin, si.nMax, si.nPage, si.nPos);
    }
    POINT origin = {0, 0};
    SendMessageW(hwnd, LVM_GETORIGIN, 0, (LPARAM)&origin);
    printf("; origin %ld,%ld", origin.x, origin.y);
    BOOL got = (BOOL)SendMessageW(hwnd, LVM_GETVIEWRECT, 0, (LPARAM)&vr);
    printf("; view %d: %ld %ld %ld %ld]", got, vr.left, vr.top, vr.right, vr.bottom);
}

static void rect(HWND lv, int index, int part, const char *name) {
    RECT r = {0};
    r.left = part;
    if (SendMessageW(lv, LVM_GETITEMRECT, index, (LPARAM)&r))
        printf(" %s %ld %ld %ld %ld", name, r.left, r.top, r.right, r.bottom);
    else
        printf(" %s none", name);
}

static void item(const char *what, HWND lv, int i) {
    POINT p = {-7777, -7777};
    BOOL got = (BOOL)SendMessageW(lv, LVM_GETITEMPOSITION, i, (LPARAM)&p);
    printf("  %s: item %d: position %d: %ld,%ld;", what, i, got, p.x, p.y);
    rect(lv, i, LVIR_BOUNDS, "bounds");
    rect(lv, i, LVIR_ICON, "icon");
    rect(lv, i, LVIR_LABEL, "label");
    printf("\n");
}

static void all(const char *what, HWND lv) {
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    printf("  %s:", what);
    bars(lv);
    printf("\n");
    for (int i = 0; i < count; i++)
        item(what, lv, i);
}

static HWND list_view(DWORD style, int w, int h) { return CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, w, h, top, 0, GetModuleHandleW(0), 0); }

static void add(HWND lv, int at, const WCHAR *text, int image) {
    LVITEMW it;
    memset(&it, 0, sizeof it);
    it.mask = LVIF_TEXT | (image >= 0 ? LVIF_IMAGE : 0);
    it.iItem = at;
    it.iImage = image;
    it.pszText = (WCHAR *)text;
    SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
}

static void numbered(HWND lv, int from, int to, int image) {
    for (int i = from; i < to; i++) {
        WCHAR text[32];
        wsprintfW(text, L"item %d", i);
        add(lv, i, text, image);
    }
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

static void positions_only(const char *what, HWND lv) {
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    printf("  %s:", what);
    bars(lv);
    printf("\n  %s: points", what);
    for (int i = 0; i < count; i++) {
        POINT p = {-7777, -7777};
        SendMessageW(lv, LVM_GETITEMPOSITION, i, (LPARAM)&p);
        printf(" %ld,%ld", p.x, p.y);
    }
    printf("\n");
}

static void move(HWND lv, int i, int x, int y) {
    POINT p = {x, y};
    SendMessageW(lv, LVM_SETITEMPOSITION32, i, (LPARAM)&p);
}

/* LVA_SNAPTOGRID: six items arranged three to a row of 43 (150 x 100, no
 * image list), then items moved off their cells and snapped. */
static void snap(void) {
    static const struct { DWORD style; int moves; int item[3]; int x[3]; int y[3]; } cases[] = {
        {LVS_ICON, 1, {4}, {30}, {5}},
        {LVS_ICON, 1, {4}, {10}, {20}},
        {LVS_ICON, 1, {4}, {42}, {22}},
        {LVS_ICON, 1, {4}, {43}, {23}},
        {LVS_ICON, 1, {4}, {44}, {24}},
        {LVS_ICON, 1, {4}, {85}, {66}},
        {LVS_ICON, 1, {4}, {86}, {67}},
        {LVS_ICON, 1, {0}, {-30}, {-10}},
        {LVS_ICON, 1, {0}, {-5}, {-5}},
        {LVS_ICON, 1, {0}, {-22}, {-22}},
        {LVS_ICON, 1, {0}, {-23}, {-23}},
        {LVS_ICON, 1, {5}, {100}, {100}},
        {LVS_ICON, 1, {0}, {200}, {2}},
        {LVS_ICON, 1, {0}, {64}, {45}},
        {LVS_ICON, 2, {0, 3}, {30, 30}, {5, 5}},
        {LVS_ICON, 2, {2, 5}, {21, 21}, {2, 2}},
        {LVS_ICON, 3, {1, 2, 4}, {21, 22, 23}, {45, 46, 47}},
        {LVS_ICON | LVS_ALIGNLEFT, 1, {3}, {5}, {30}},
        {LVS_ICON | LVS_ALIGNLEFT, 1, {3}, {30}, {5}},
        {LVS_ICON | LVS_ALIGNLEFT, 2, {0, 5}, {21, 21}, {2, 2}},
        {LVS_SMALLICON, 1, {2}, {50}, {7}},
        {LVS_SMALLICON, 1, {2}, {30}, {40}},
        {LVS_SMALLICON, 1, {4}, {0}, {0}},
        {LVS_ICON | LVS_AUTOARRANGE, 1, {4}, {30}, {5}},
    };
    printf("LVA_SNAPTOGRID, 150 x 100, 6 items \"item N\", no image list:\n");
    for (int k = 0; k < (int)(sizeof cases / sizeof cases[0]); k++) {
        char what[160];
        int n = sprintf(what, "%s", (cases[k].style & LVS_TYPEMASK) == LVS_SMALLICON ? "LVS_SMALLICON" : cases[k].style & LVS_ALIGNLEFT ? "LVS_ICON | LVS_ALIGNLEFT" : cases[k].style & LVS_AUTOARRANGE ? "LVS_ICON | LVS_AUTOARRANGE" : "LVS_ICON");
        HWND lv = list_view(cases[k].style, 150, 100);
        numbered(lv, 0, 6, -1);
        spin(30);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        spin(30);
        for (int m = 0; m < cases[k].moves; m++) {
            move(lv, cases[k].item[m], cases[k].x[m], cases[k].y[m]);
            n += sprintf(what + n, ", %d at %d,%d", cases[k].item[m], cases[k].x[m], cases[k].y[m]);
        }
        spin(30);
        printf(" %s:\n", what);
        positions_only("moved", lv);
        printf("  LVA_SNAPTOGRID answers %d\n", (int)SendMessageW(lv, LVM_ARRANGE, LVA_SNAPTOGRID, 0));
        spin(30);
        positions_only("snapped", lv);
        finish(lv);
    }
}

/* LVM_ARRANGE with the origin left of or above 0: six large icons with
 * images of 32 (cells of 75), one moved to a negative point, then
 * arranged; in views of several widths. */
static void arrange(void) {
    static const struct { int w, h, x, y; } cases[] = {
        {190, 150, -20, 300}, {190, 150, -5, 300}, {190, 150, -60, 300}, {190, 150, -100, 300},
        {190, 150, -20, 100}, {190, 150, 100, -40}, {190, 150, -20, -40},
        {250, 150, -20, 300}, {250, 150, -60, 300}, {250, 150, -100, 300}, {320, 150, -20, 300}, {320, 150, -60, 300},
        {400, 300, -20, 2}, {400, 300, -60, 2}, {400, 300, -100, 2}, {400, 300, 2, -40},
    };
    printf("LVM_ARRANGE after an item at a negative point, 6 items, images of 32:\n");
    for (int k = 0; k < (int)(sizeof cases / sizeof cases[0]); k++) {
        HWND lv = list_view(LVS_ICON, cases[k].w, cases[k].h);
        HIMAGELIST list = images(32);
        SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)list);
        numbered(lv, 0, 6, 0);
        spin(30);
        printf(" %d x %d, item 3 at %d,%d:\n", cases[k].w, cases[k].h, cases[k].x, cases[k].y);
        positions_only("before", lv);
        move(lv, 3, cases[k].x, cases[k].y);
        spin(30);
        positions_only("moved", lv);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        spin(30);
        positions_only("arranged", lv);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        spin(30);
        positions_only("arranged again", lv);
        SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
        SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        spin(30);
        positions_only("SB_LEFT, SB_TOP, arranged", lv);
        finish(lv);
        ImageList_Destroy(list);
    }
}

/* The origin as items go left of 0 and come back. */
static void back(void) {
    static const struct { DWORD style; int w, h; } cases[] = {
        {LVS_ICON, 190, 150}, {LVS_ICON, 400, 300}, {LVS_SMALLICON, 190, 150}, {LVS_SMALLICON, 400, 300},
    };
    printf("an item left of 0 and back, 6 items \"item N\", images of 32 in LVS_ICON:\n");
    for (int k = 0; k < 4; k++) {
        HWND lv = list_view(cases[k].style, cases[k].w, cases[k].h);
        HIMAGELIST list = cases[k].style == LVS_ICON ? images(32) : 0;
        if (list)
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)list);
        numbered(lv, 0, 6, list ? 0 : -1);
        spin(30);
        printf(" %s %d x %d:\n", cases[k].style == LVS_ICON ? "LVS_ICON" : "LVS_SMALLICON", cases[k].w, cases[k].h);
        positions_only("before", lv);
        static const int xs[] = {-20, -50, -10, 30, 300, 150, -30};
        static const int ys[] = {2, 2, -30, 2, 2, 200, -10};
        for (int s = 0; s < 7; s++) {
            char what[64];
            move(lv, 3, xs[s], ys[s]);
            spin(30);
            sprintf(what, "item 3 at %d,%d", xs[s], ys[s]);
            positions_only(what, lv);
        }
        SendMessageW(lv, LVM_SCROLL, 5, 5);
        positions_only("LVM_SCROLL 5,5", lv);
        SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
        SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
        positions_only("SB_LEFT, SB_TOP", lv);
        move(lv, 3, 96, 2);
        spin(30);
        positions_only("item 3 at 96,2", lv);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        spin(30);
        positions_only("arranged", lv);
        finish(lv);
        if (list)
            ImageList_Destroy(list);
    }
    printf("LVS_NOLABELWRAP, 150 x 100, one item \"wide label number 0\":\n");
    {
        HWND lv = list_view(LVS_ICON | LVS_NOLABELWRAP, 150, 100);
        add(lv, 0, L"wide label number 0", -1);
        spin(30);
        positions_only("one", lv);
        move(lv, 0, 60, 2);
        spin(30);
        positions_only("at 60,2", lv);
        move(lv, 0, 21, 2);
        spin(30);
        positions_only("at 21,2", lv);
        add(lv, 1, L"x", -1);
        spin(30);
        positions_only("and x", lv);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        spin(30);
        positions_only("arranged", lv);
        finish(lv);
    }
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
    wc.lpszClassName = L"Lv989Plain";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    top = CreateWindowExW(0, L"Lv989Plain", L"the window", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 50, 50, 600, 500, 0, 0, inst, 0);
    SetForegroundWindow(top);
    spin(200);
    snap();
    arrange();
    back();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
