/* A small-icon list view as WinForms makes one (#1058): View.SmallIcon,
 * a 16 x 16 ImageList, three items, 140 x 80 with a 3D border, Segoe UI 9.
 * How many cells go across a row in comctl32 version 5 and version 6, with
 * the system font and Segoe UI, with and without the Explorer theme, for
 * several widths; and what Shift+End selects from a mark in an icon view
 * (a rectangle from the mark, or the items between by index); and, in a
 * second round, what Shift+Down and Shift with a real click (SendInput)
 * select there.
 *
 *   cl /nologo /W3 lv1058.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *   cl /nologo /W3 /DLV_V6 /Felv1058v6.exe lv1058.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *   lv1058.exe > lv1058.txt; lv1058v6.exe > lv1058v6.txt
 *
 * Without LV_V6 no manifest: comctl32 version 5. Every list view is a
 * child of one popup window. */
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
    Sleep(90000);
    printf("watchdog: out of time\n");
    ExitProcess(3);
}

static HIMAGELIST images(void) {
    HIMAGELIST list = ImageList_Create(16, 16, ILC_COLOR32, 3, 1);
    HDC screen = GetDC(0);
    for (int i = 0; i < 3; i++) {
        HBITMAP bmp = CreateCompatibleBitmap(screen, 16, 16);
        ImageList_Add(list, bmp, 0);
        DeleteObject(bmp);
    }
    ReleaseDC(0, screen);
    return list;
}

/* WinForms' ListView: LVS_SHAREIMAGELISTS, LVS_ALIGNTOP, LVS_AUTOARRANGE
 * (AutoArrange is true by default), LVS_SMALLICON, a Fixed3D border. */
#define WINFORMS (WS_TABSTOP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | LVS_SHAREIMAGELISTS | LVS_ALIGNTOP | LVS_AUTOARRANGE | LVS_SMALLICON)

static HWND make(DWORD style, int w, int h, int font, int explorer, int count, HIMAGELIST list) {
    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, w, h, top, 0, GetModuleHandleW(0), 0);
    if (explorer)
        SetWindowTheme(lv, L"Explorer", 0);
    if (font)
        SendMessageW(lv, WM_SETFONT, (WPARAM)segoe, TRUE);
    SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)list);
    static const WCHAR *const names[] = {L"One", L"Two", L"Three", L"Four", L"Five", L"Six", L"Seven", L"Eight"};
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

static void layout(const char *what, HWND lv) {
    RECT cr;
    GetClientRect(lv, &cr);
    DWORD spacing = (DWORD)SendMessageW(lv, LVM_GETITEMSPACING, TRUE, 0);
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    printf("%s: style %08lx client %ld x %ld small spacing %u x %u;", what, (DWORD)GetWindowLongW(lv, GWL_STYLE), cr.right, cr.bottom, LOWORD(spacing), HIWORD(spacing));
    for (int i = 0; i < count; i++) {
        POINT p = {-7777, -7777};
        SendMessageW(lv, LVM_GETITEMPOSITION, i, (LPARAM)&p);
        RECT r = {0};
        r.left = LVIR_BOUNDS;
        SendMessageW(lv, LVM_GETITEMRECT, i, (LPARAM)&r);
        printf(" item %d at %ld,%ld bounds %ld %ld %ld %ld;", i, p.x, p.y, r.left, r.top, r.right, r.bottom);
    }
    printf("\n");
}

static void selected(const char *what, HWND lv) {
    int count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    printf("%s: %d selected:", what, (int)SendMessageW(lv, LVM_GETSELECTEDCOUNT, 0, 0));
    for (int i = 0; i < count; i++)
        if (SendMessageW(lv, LVM_GETITEMSTATE, i, LVIS_SELECTED) & LVIS_SELECTED)
            printf(" %d", i);
    printf("; focus %d, mark %d\n", (int)SendMessageW(lv, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED), (int)SendMessageW(lv, LVM_GETSELECTIONMARK, 0, 0));
}

static void key(HWND lv, UINT vk, int shift) {
    BYTE keys[256];
    GetKeyboardState(keys);
    keys[VK_SHIFT] = keys[VK_LSHIFT] = shift ? 0x80 : 0;
    SetKeyboardState(keys);
    SendMessageW(lv, WM_KEYDOWN, vk, 1);
    SendMessageW(lv, WM_KEYUP, vk, 0xC0000001);
    keys[VK_SHIFT] = keys[VK_LSHIFT] = 0;
    SetKeyboardState(keys);
    spin(20);
}

/* The mark and the focus on one item, it alone selected (as a click). */
static void pick(HWND lv, int index) {
    LVITEMW it;
    memset(&it, 0, sizeof it);
    it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    it.state = 0;
    SendMessageW(lv, LVM_SETITEMSTATE, (WPARAM)-1, (LPARAM)&it);
    it.state = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageW(lv, LVM_SETITEMSTATE, index, (LPARAM)&it);
    SendMessageW(lv, LVM_SETSELECTIONMARK, 0, index);
}

static void shift_end(const char *what, HWND lv, int from) {
    char line[160];
    SetFocus(lv);
    pick(lv, from);
    key(lv, VK_END, 1);
    sprintf(line, "%s, mark %d, Shift+End", what, from);
    selected(line, lv);
}

static void send_key(WORD vk, DWORD flags) {
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.dwFlags = flags;
    SendInput(1, &in, sizeof in);
}

/* A real click (SendInput) at the middle of item `index`'s icon, Shift
 * held through it when `shift`. */
static void click(HWND lv, int index, int shift) {
    RECT r = {0};
    r.left = LVIR_ICON;
    SendMessageW(lv, LVM_GETITEMRECT, index, (LPARAM)&r);
    POINT p = {(r.left + r.right) / 2, (r.top + r.bottom) / 2};
    ClientToScreen(lv, &p);
    SetCursorPos(p.x, p.y);
    spin(30);
    if (shift)
        send_key(VK_SHIFT, 0);
    INPUT in[2];
    memset(in, 0, sizeof in);
    in[0].type = in[1].type = INPUT_MOUSE;
    in[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(2, in, sizeof in[0]);
    spin(100);
    if (shift)
        send_key(VK_SHIFT, KEYEVENTF_KEYUP);
    spin(400);
}

int main(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    CreateThread(0, 0, watchdog, 0, 0, 0);
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = inst;
    wc.lpszClassName = L"Lv1058Plain";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES};
    InitCommonControlsEx(&icc);
#ifdef LV_V6
    printf("comctl32 version 6\n");
#else
    printf("comctl32 version 5\n");
#endif
    top = CreateWindowExW(0, L"Lv1058Plain", L"the window", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 50, 50, 700, 500, 0, 0, inst, 0);
    SetForegroundWindow(top);
    segoe = CreateFontW(-12, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Segoe UI");
    HIMAGELIST list = images();
    spin(200);

    static const int widths[] = {140, 200, 230, 240, 260, 300, 360};
    for (int f = 0; f < 2; f++)
        for (int e = 0; e < 2; e++)
            for (int w = 0; w < (int)(sizeof widths / sizeof widths[0]); w++) {
                char what[96];
                sprintf(what, "%s%s, %d x 80, 3 items", f ? "Segoe UI 9" : "system font", e ? ", Explorer" : "", widths[w]);
                HWND lv = make(WINFORMS, widths[w], 80, f, e, 3, list);
                layout(what, lv);
                DestroyWindow(lv);
            }

    /* Labels wider than the cells: does a long label widen them? */
    {
        HWND lv = make(WINFORMS, 300, 80, 1, 0, 0, list);
        LVITEMW it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT | LVIF_IMAGE;
        it.pszText = L"a label wider than a small icon's cell";
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
        it.iItem = 1;
        it.pszText = L"Two";
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&it);
        layout("Segoe UI 9, 300 x 80, a long label then Two", lv);
        DestroyWindow(lv);
    }

    /* Shift+End from a mark: OtwForms' case, then rows of two and three. */
    {
        HWND lv = make(WINFORMS, 140, 80, 1, 0, 3, list);
        layout("WinForms' list", lv);
        shift_end("WinForms' list", lv, 0);
        DestroyWindow(lv);
        static const int across[] = {260, 380};
        for (int a = 0; a < 2; a++)
            for (int n = 5; n <= 6; n++)
                for (int from = 0; from < 3; from++) {
                    char what[96];
                    sprintf(what, "Segoe UI 9, %d x 120, %d items", across[a], n);
                    lv = make(WINFORMS, across[a], 120, 1, 0, n, list);
                    if (from == 0)
                        layout(what, lv);
                    shift_end(what, lv, from);
                    DestroyWindow(lv);
                }
        /* Without LVS_AUTOARRANGE, and Shift+Home. */
        lv = make(WINFORMS & ~LVS_AUTOARRANGE, 260, 120, 1, 0, 6, list);
        layout("no LVS_AUTOARRANGE, 260 x 120, 6 items", lv);
        shift_end("no LVS_AUTOARRANGE, 260 x 120, 6 items", lv, 1);
        SetFocus(lv);
        pick(lv, 4);
        key(lv, VK_HOME, 1);
        selected("no LVS_AUTOARRANGE, 260 x 120, 6 items, mark 4, Shift+Home", lv);
        DestroyWindow(lv);
    }
    /* Round 2: Shift+Down, and Shift with real clicks, in rows of two. */
    {
        SetForegroundWindow(top);
        spin(100);
        HWND lv = make(WINFORMS, 260, 120, 1, 0, 6, list);
        layout("round 2, 260 x 120, 6 items", lv);
        SetFocus(lv);
        pick(lv, 0);
        key(lv, VK_DOWN, 1);
        selected("round 2, mark 0, Shift+Down", lv);
        key(lv, VK_RIGHT, 1);
        selected("round 2, then Shift+Right", lv);
        static const int pairs[][2] = {{1, 4}, {1, 5}, {0, 3}, {5, 0}};
        for (int k = 0; k < 4; k++) {
            char what[96];
            click(lv, pairs[k][0], 0);
            sprintf(what, "round 2, click %d", pairs[k][0]);
            selected(what, lv);
            click(lv, pairs[k][1], 1);
            sprintf(what, "round 2, click %d, Shift+click %d", pairs[k][0], pairs[k][1]);
            selected(what, lv);
        }
        DestroyWindow(lv);
    }
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
