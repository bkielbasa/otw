/* What a list view's icon views do with the places of their items, past
 * lvicon927.c (#977, #975, #978): when an item added takes its place (one
 * at a time, or all of a batch), LVM_GETITEMPOSITION and
 * LVM_SETITEMPOSITION(32), LVM_ARRANGE after an item was moved, the
 * labels that break into lines, and LVM_ENSUREVISIBLE.
 *
 *   cl /nologo /W3 lv977.c user32.lib gdi32.lib comctl32.lib
 *   lv977.exe > lv977.txt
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
    RECT cr;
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
    printf("; origin %ld,%ld]", origin.x, origin.y);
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

/* When an item added takes its place: 12 items in a view 190 x 100, whose
 * client area holds 4 cells of 43 without its vertical bar and 3 with it. */
static void batches(void) {
    printf("when items take their places, LVS_ICON 190 x 100, 12 items \"item N\":\n");
    static const char *const ways[] = {"all, then spin", "one at a time, LVM_GETITEMRECT of each", "one at a time, spin after each", "one at a time, LVM_GETITEMCOUNT after each",
                                       "one at a time, LVM_GETVIEWRECT after each", "one at a time, LVM_GETORIGIN after each", "one at a time, UpdateWindow after each"};
    for (int way = 0; way < 7; way++) {
        HWND lv = list_view(LVS_ICON, 190, 100);
        spin(30);
        for (int i = 0; i < 12; i++) {
            WCHAR text[32];
            wsprintfW(text, L"item %d", i);
            add(lv, i, text, -1);
            RECT r = {0};
            POINT p;
            switch (way) {
            case 1:
                r.left = LVIR_BOUNDS;
                SendMessageW(lv, LVM_GETITEMRECT, i, (LPARAM)&r);
                break;
            case 2:
                spin(30);
                break;
            case 3:
                SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
                break;
            case 4:
                SendMessageW(lv, LVM_GETVIEWRECT, 0, (LPARAM)&r);
                break;
            case 5:
                SendMessageW(lv, LVM_GETORIGIN, 0, (LPARAM)&p);
                break;
            case 6:
                UpdateWindow(lv);
                break;
            }
        }
        spin(30);
        printf(" %s:", ways[way]);
        bars(lv);
        printf("\n");
        for (int i = 3; i < 12; i += 4)
            item(ways[way], lv, i);
        item(ways[way], lv, 11);
        finish(lv);
    }
}

/* LVM_GETITEMPOSITION in each view, and LVM_SETITEMPOSITION(32). */
static void positions(void) {
    static const DWORD views[] = {LVS_ICON, LVS_SMALLICON, LVS_LIST, LVS_REPORT};
    static const char *const names[] = {"LVS_ICON", "LVS_SMALLICON", "LVS_LIST", "LVS_REPORT"};
    static const int sizes[] = {0, 16, 32};
    printf("LVM_GETITEMPOSITION, 150 x 100, 4 items \"item N\":\n");
    for (int v = 0; v < 4; v++)
        for (int s = 0; s < 3; s++) {
            char what[64];
            HWND lv = list_view(views[v] | LVS_NOCOLUMNHEADER, 150, 100);
            HIMAGELIST list = sizes[s] ? images(sizes[s]) : 0;
            if (list) {
                SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)list);
                SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)list);
            }
            if (views[v] == LVS_REPORT) {
                LVCOLUMNW c;
                memset(&c, 0, sizeof c);
                c.mask = LVCF_WIDTH;
                c.cx = 80;
                SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
            }
            numbered(lv, 0, 4, list ? 0 : -1);
            spin(30);
            sprintf(what, "%s, images %d", names[v], sizes[s]);
            item(what, lv, 0);
            item(what, lv, 1);
            item(what, lv, 3);
            finish(lv);
            if (list)
                ImageList_Destroy(list);
        }

    static const DWORD styles[] = {LVS_ICON, LVS_ICON | LVS_AUTOARRANGE, LVS_SMALLICON, LVS_ICON | LVS_ALIGNLEFT, LVS_LIST, LVS_REPORT};
    static const char *const style_names[] = {"LVS_ICON", "LVS_ICON | LVS_AUTOARRANGE", "LVS_SMALLICON", "LVS_ICON | LVS_ALIGNLEFT", "LVS_LIST", "LVS_REPORT"};
    printf("LVM_SETITEMPOSITION, 190 x 150, 6 items \"item N\", images of 32 in LVS_ICON:\n");
    for (int k = 0; k < 6; k++) {
        HWND lv = list_view(styles[k] | LVS_NOCOLUMNHEADER, 190, 150);
        HIMAGELIST list = (styles[k] & LVS_TYPEMASK) == LVS_ICON ? images(32) : 0;
        if (list)
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)list);
        if ((styles[k] & LVS_TYPEMASK) == LVS_REPORT) {
            LVCOLUMNW c;
            memset(&c, 0, sizeof c);
            c.mask = LVCF_WIDTH;
            c.cx = 80;
            SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&c);
        }
        numbered(lv, 0, 6, list ? 0 : -1);
        spin(30);
        printf(" %s:\n", style_names[k]);
        all("before", lv);
        printf("  LVM_SETITEMPOSITION 1, 100,50 answers %d\n", (int)SendMessageW(lv, LVM_SETITEMPOSITION, 1, MAKELPARAM(100, 50)));
        spin(30);
        all("item 1 at 100,50", lv);
        POINT p = {3, 4};
        printf("  LVM_SETITEMPOSITION32 2, 3,4 answers %d\n", (int)SendMessageW(lv, LVM_SETITEMPOSITION32, 2, (LPARAM)&p));
        spin(30);
        all("item 2 at 3,4", lv);
        printf("  LVM_SETITEMPOSITION 3, -20,300 answers %d\n", (int)SendMessageW(lv, LVM_SETITEMPOSITION, 3, MAKELPARAM(-20, 300)));
        spin(30);
        all("item 3 at -20,300", lv);
        printf("  LVM_SETITEMPOSITION 4, -1,-1 answers %d\n", (int)SendMessageW(lv, LVM_SETITEMPOSITION, 4, MAKELPARAM(-1, -1)));
        spin(30);
        all("item 4 at -1,-1", lv);
        printf("  LVM_SETITEMPOSITION 9, 0,0 answers %d\n", (int)SendMessageW(lv, LVM_SETITEMPOSITION, 9, 0));
        numbered(lv, 6, 8, list ? 0 : -1);
        spin(30);
        all("two items added", lv);
        printf("  LVM_ARRANGE answers %d\n", (int)SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0));
        spin(30);
        all("after LVM_ARRANGE", lv);
        finish(lv);
        if (list)
            ImageList_Destroy(list);
    }
    printf("LVM_SETITEMPOSITION before the view shows, LVS_ICON 190 x 150, 3 items:\n");
    {
        HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | LVS_ICON, 10, 10, 190, 150, top, 0, GetModuleHandleW(0), 0);
        numbered(lv, 0, 3, -1);
        printf("  LVM_SETITEMPOSITION 0, 100,50 answers %d\n", (int)SendMessageW(lv, LVM_SETITEMPOSITION, 0, MAKELPARAM(100, 50)));
        all("hidden", lv);
        ShowWindow(lv, SW_SHOW);
        spin(30);
        all("shown", lv);
        finish(lv);
    }
    printf("an item moved far away, then LVM_ARRANGE, LVS_ICON 150 x 100, 6 items:\n");
    {
        HWND lv = list_view(LVS_ICON, 150, 100);
        numbered(lv, 0, 6, -1);
        spin(30);
        SendMessageW(lv, LVM_SETITEMPOSITION, 0, MAKELPARAM(90, 60));
        SendMessageW(lv, LVM_SETITEMPOSITION, 5, MAKELPARAM(0, 0));
        spin(30);
        all("0 at 90,60 and 5 at 0,0", lv);
        SendMessageW(lv, LVM_ARRANGE, LVA_DEFAULT, 0);
        spin(30);
        all("after LVM_ARRANGE", lv);
        SendMessageW(lv, LVM_SETITEMPOSITION, 4, MAKELPARAM(30, 5));
        SendMessageW(lv, LVM_ARRANGE, LVA_SNAPTOGRID, 0);
        spin(30);
        all("4 at 30,5 then LVA_SNAPTOGRID", lv);
        finish(lv);
    }
}

/* Labels that break into lines: their rectangles, focused and not. */
static void labels(void) {
    static const WCHAR *const texts[] = {L"item 10", L"wide label", L"wide label number 0", L"ab cd", L"abc defg", L"abcd efghi", L"one two three four five six seven", L"a b c d e f g h i j k l m n o p q r s t", L"averyveryverylongsinglewordlabel0", L"x"};
    HDC dc = GetDC(top);
    HFONT font = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    printf("labels that break into lines, LVS_ICON 400 x 300 (and spacing 60 x 60 and 120 x 60):\n");
    for (int k = 0; k < 3; k++) {
        HWND lv = list_view(LVS_ICON | LVS_AUTOARRANGE, 400, 300);
        if (k)
            SendMessageW(lv, LVM_SETICONSPACING, 0, MAKELPARAM(k == 1 ? 60 : 120, 60));
        HFONT lf = (HFONT)SendMessageW(lv, WM_GETFONT, 0, 0);
        HGDIOBJ old = SelectObject(dc, lf ? lf : font);
        for (int i = 0; i < 10; i++)
            add(lv, i, texts[i], -1);
        spin(30);
        printf(" spacing %s:\n", k == 0 ? "43 x 43" : k == 1 ? "60 x 60" : "120 x 60");
        for (int i = 0; i < 10; i++) {
            SIZE sz;
            RECT calc = {0, 0, k == 0 ? 39 : k == 1 ? 56 : 116, 0};
            GetTextExtentPoint32W(dc, texts[i], lstrlenW(texts[i]), &sz);
            int h = DrawTextW(dc, texts[i], -1, &calc, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_CENTER);
            printf("  \"%ls\" (extent %ld, DrawText in %d: %ld x %d):", texts[i], sz.cx, k == 0 ? 39 : k == 1 ? 56 : 116, calc.right, h);
            rect(lv, i, LVIR_BOUNDS, "bounds");
            rect(lv, i, LVIR_LABEL, "label");
            printf("\n");
        }
        SetFocus(lv);
        for (int i = 0; i < 10; i++) {
            LVITEMW st;
            memset(&st, 0, sizeof st);
            st.stateMask = LVIS_FOCUSED | LVIS_SELECTED;
            st.state = LVIS_FOCUSED | LVIS_SELECTED;
            SendMessageW(lv, LVM_SETITEMSTATE, i, (LPARAM)&st);
            spin(10);
            printf("  focused \"%ls\":", texts[i]);
            rect(lv, i, LVIR_BOUNDS, "bounds");
            rect(lv, i, LVIR_LABEL, "label");
            printf("\n");
        }
        SelectObject(dc, old);
        finish(lv);
    }
    ReleaseDC(top, dc);
}

/* LVM_ENSUREVISIBLE across: 30 items in LVS_ICON 150 x 100. */
static void ensure(void) {
    static const WCHAR *const lasts[] = {L"item 29", L"i", L"item number 29"};
    printf("LVM_ENSUREVISIBLE, LVS_ICON 150 x 100, 30 items \"item N\", the last as said:\n");
    for (int k = 0; k < 3; k++) {
        HWND lv = list_view(LVS_ICON, 150, 100);
        numbered(lv, 0, 29, -1);
        add(lv, 29, lasts[k], -1);
        spin(30);
        printf(" the last \"%ls\":", lasts[k]);
        bars(lv);
        printf("\n");
        item("", lv, 29);
        static const int which[] = {29, 0, 2, 0, 28, 0, 27, 0, 26, 29, 29};
        for (int w = 0; w < 11; w++) {
            SendMessageW(lv, LVM_ENSUREVISIBLE, which[w], FALSE);
            printf("  LVM_ENSUREVISIBLE %d:", which[w]);
            bars(lv);
            printf("\n");
        }
        SendMessageW(lv, WM_VSCROLL, SB_BOTTOM, 0);
        SendMessageW(lv, LVM_ENSUREVISIBLE, 29, FALSE);
        printf("  SB_BOTTOM then LVM_ENSUREVISIBLE 29:");
        bars(lv);
        printf("\n");
        SendMessageW(lv, WM_VSCROLL, SB_TOP, 0);
        SendMessageW(lv, WM_HSCROLL, SB_LEFT, 0);
        SendMessageW(lv, LVM_ENSUREVISIBLE, 2, FALSE);
        printf("  SB_TOP, SB_LEFT then LVM_ENSUREVISIBLE 2:");
        bars(lv);
        printf("\n");
        finish(lv);
    }
    printf("LVM_ENSUREVISIBLE, LVS_SMALLICON 150 x 100, 30 items, hidden horizontal bar:\n");
    {
        HWND lv = list_view(LVS_SMALLICON, 150, 100);
        numbered(lv, 0, 30, -1);
        spin(30);
        all("30", lv);
        SendMessageW(lv, LVM_ENSUREVISIBLE, 29, FALSE);
        printf("  LVM_ENSUREVISIBLE 29:");
        bars(lv);
        printf("\n");
        SendMessageW(lv, WM_HSCROLL, SB_RIGHT, 0);
        printf("  SB_RIGHT:");
        bars(lv);
        printf("\n");
        SendMessageW(lv, LVM_ENSUREVISIBLE, 0, FALSE);
        printf("  LVM_ENSUREVISIBLE 0:");
        bars(lv);
        printf("\n");
        SendMessageW(lv, LVM_SCROLL, 30, 0);
        printf("  LVM_SCROLL 30,0:");
        bars(lv);
        printf("\n");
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
    wc.lpszClassName = L"Lv977Plain";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    top = CreateWindowExW(0, L"Lv977Plain", L"the window", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 50, 50, 600, 500, 0, 0, inst, 0);
    SetForegroundWindow(top);
    spin(200);
    batches();
    positions();
    labels();
    ensure();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
