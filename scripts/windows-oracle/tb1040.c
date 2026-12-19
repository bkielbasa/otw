/* A toolbar's padding, TB_SETIMAGELIST and its buttons' top (#1040).
 *
 * padding: TB_SETPADDING's answer, TB_GETPADDING, and TB_GETBUTTONSIZE
 * after TB_SETPADDING of several sizes, then TB_SETBITMAPSIZE, labelled or
 * unlabelled buttons, TB_SETBUTTONSIZE smaller than the images, WM_SETFONT,
 * TB_AUTOSIZE, in toolbars with and without TBSTYLE_LIST.
 *
 * image lists: TB_SETIMAGELIST of a list of 24 x 24, then of 0, then of a
 * list of 16 x 16, with and without labels and TBSTYLE_LIST; TB_ADDBITMAP
 * of the standard images after TB_SETBITMAPSIZE; buttons' rectangles.
 *
 * tops: where the first button is in toolbars of several styles.
 *
 *   cl /nologo /W3 tb1040.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetb1040v6.exe tb1040.c user32.lib gdi32.lib comctl32.lib
 *
 * Without TB_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef TB_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top;

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static HWND toolbar(DWORD style) {
    HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | style, 10, 150, 300, 60, top, (HMENU)102, 0, 0);
    SendMessageW(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    return tb;
}

static void size_of(HWND tb, const char *when) {
    DWORD size = (DWORD)SendMessageW(tb, TB_GETBUTTONSIZE, 0, 0);
    DWORD pad = (DWORD)SendMessageW(tb, TB_GETPADDING, 0, 0);
    printf("    %s: TB_GETBUTTONSIZE %u x %u, TB_GETPADDING %u,%u", when, LOWORD(size), HIWORD(size), LOWORD(pad), HIWORD(pad));
    int n = (int)SendMessageW(tb, TB_BUTTONCOUNT, 0, 0);
    for (int i = 0; i < n && i < 3; i++) {
        RECT r = {0};
        SendMessageW(tb, TB_GETITEMRECT, i, (LPARAM)&r);
        printf("; button %d %ld,%ld..%ld,%ld", i, r.left, r.top, r.right, r.bottom);
    }
    printf("\n");
}

static void add_buttons(HWND tb, int std, int labels, int autosize) {
    if (std == 1) {
        TBADDBITMAP ab = {HINST_COMMCTRL, IDB_STD_SMALL_COLOR};
        SendMessageW(tb, TB_ADDBITMAP, 0, (LPARAM)&ab);
    }
    TBBUTTON buttons[3];
    memset(buttons, 0, sizeof buttons);
    static const WCHAR *const texts[] = {L"First", L"Second", L"Ab"};
    for (int i = 0; i < 3; i++) {
        buttons[i].iBitmap = std ? i : I_IMAGENONE;
        buttons[i].idCommand = 1 + i;
        buttons[i].fsState = TBSTATE_ENABLED;
        buttons[i].fsStyle = BTNS_BUTTON | (autosize ? BTNS_AUTOSIZE : 0);
        buttons[i].iString = labels ? (INT_PTR)texts[i] : 0;
    }
    SendMessageW(tb, TB_ADDBUTTONSW, 3, (LPARAM)buttons);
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

static void padding(void) {
    printf("1040 padding\n");
    static const int pads[][2] = {{20, 10}, {0, 0}, {3, 2}, {7, 6}, {-1, -1}};
    HFONT gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    for (int list = 0; list < 2; list++)
        for (int p = 0; p < 5; p++)
            for (int then = 0; then < 5; then++) {
                static const char *const what[] = {"TB_SETBITMAPSIZE 20 x 10, 16 x 16", "unlabelled buttons with the standard images", "labelled buttons", "TB_SETBUTTONSIZE 5 x 5", "labelled buttons with the standard images, WM_SETFONT, TB_AUTOSIZE"};
                printf("  %s, TB_SETPADDING %d x %d, then %s\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", pads[p][0], pads[p][1], what[then]);
                HWND tb = toolbar(list ? TBSTYLE_LIST : 0);
                DWORD old = (DWORD)SendMessageW(tb, TB_SETPADDING, 0, MAKELPARAM(pads[p][0], pads[p][1]));
                printf("    TB_SETPADDING -> %u,%u\n", LOWORD(old), HIWORD(old));
                size_of(tb, "after TB_SETPADDING");
                switch (then) {
                case 0:
                    SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(20, 10));
                    size_of(tb, "after TB_SETBITMAPSIZE 20 x 10");
                    SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(16, 16));
                    size_of(tb, "after TB_SETBITMAPSIZE 16 x 16");
                    break;
                case 1:
                    add_buttons(tb, 1, 0, 0);
                    size_of(tb, "after the buttons");
                    break;
                case 2:
                    add_buttons(tb, 0, 1, 0);
                    size_of(tb, "after the buttons");
                    break;
                case 3:
                    SendMessageW(tb, TB_SETBUTTONSIZE, 0, MAKELONG(5, 5));
                    size_of(tb, "after TB_SETBUTTONSIZE 5 x 5");
                    break;
                case 4:
                    add_buttons(tb, 1, 1, 0);
                    size_of(tb, "after the buttons");
                    SendMessageW(tb, WM_SETFONT, (WPARAM)gui, 0);
                    size_of(tb, "after WM_SETFONT");
                    SendMessageW(tb, TB_AUTOSIZE, 0, 0);
                    size_of(tb, "after TB_AUTOSIZE");
                    break;
                }
                DestroyWindow(tb);
            }
}

static void image_lists(void) {
    printf("1040 image lists\n");
    HIMAGELIST big = images(24), small = images(16);
    for (int list = 0; list < 2; list++)
        for (int labels = 0; labels < 2; labels++)
            for (int autosize = 0; autosize < 2; autosize++) {
                printf("  %s, %s, %s buttons\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", labels ? "labels" : "no labels", autosize ? "BTNS_AUTOSIZE" : "plain");
                HWND tb = toolbar(list ? TBSTYLE_LIST : 0);
                size_of(tb, "made");
                SendMessageW(tb, TB_SETIMAGELIST, 0, (LPARAM)big);
                size_of(tb, "after TB_SETIMAGELIST 24 x 24");
                add_buttons(tb, 2, labels, autosize);
                size_of(tb, "after the buttons");
                SendMessageW(tb, TB_SETIMAGELIST, 0, 0);
                size_of(tb, "after TB_SETIMAGELIST 0");
                SendMessageW(tb, TB_AUTOSIZE, 0, 0);
                size_of(tb, "after TB_AUTOSIZE");
                SendMessageW(tb, TB_SETIMAGELIST, 0, (LPARAM)small);
                size_of(tb, "after TB_SETIMAGELIST 16 x 16");
                SendMessageW(tb, TB_SETIMAGELIST, 0, 0);
                size_of(tb, "after TB_SETIMAGELIST 0 again");
                SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(16, 16));
                size_of(tb, "after TB_SETBITMAPSIZE 16 x 16");
                DestroyWindow(tb);
            }
    for (int list = 0; list < 2; list++) {
        printf("  %s, TB_SETIMAGELIST 0 first\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST");
        HWND tb = toolbar(list ? TBSTYLE_LIST : 0);
        SendMessageW(tb, TB_SETIMAGELIST, 0, 0);
        size_of(tb, "after TB_SETIMAGELIST 0");
        add_buttons(tb, 0, 0, 1);
        size_of(tb, "after unlabelled buttons");
        DestroyWindow(tb);
        printf("  %s, TB_SETMAXTEXTROWS 0, then TB_SETIMAGELIST 0\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST");
        tb = toolbar(list ? TBSTYLE_LIST : 0);
        SendMessageW(tb, TB_SETMAXTEXTROWS, 0, 0);
        size_of(tb, "after TB_SETMAXTEXTROWS 0");
        SendMessageW(tb, TB_SETIMAGELIST, 0, 0);
        size_of(tb, "after TB_SETIMAGELIST 0");
        DestroyWindow(tb);
    }
    static const int bitmaps[][2] = {{20, 10}, {8, 8}, {32, 32}, {16, 16}};
    for (int list = 0; list < 2; list++)
        for (int b = 0; b < 4; b++) {
            printf("  %s, TB_SETBITMAPSIZE %d x %d, then the standard images\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", bitmaps[b][0], bitmaps[b][1]);
            HWND tb = toolbar(list ? TBSTYLE_LIST : 0);
            SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(bitmaps[b][0], bitmaps[b][1]));
            size_of(tb, "after TB_SETBITMAPSIZE");
            TBADDBITMAP ab = {HINST_COMMCTRL, IDB_STD_SMALL_COLOR};
            LRESULT first = SendMessageW(tb, TB_ADDBITMAP, 15, (LPARAM)&ab);
            HIMAGELIST il = (HIMAGELIST)SendMessageW(tb, TB_GETIMAGELIST, 0, 0);
            int cx = -1, cy = -1;
            if (il)
                ImageList_GetIconSize(il, &cx, &cy);
            printf("    TB_ADDBITMAP -> %Id, its image list %s %d x %d\n", first, il ? "set" : "none", cx, cy);
            size_of(tb, "after TB_ADDBITMAP");
            add_buttons(tb, 2, 0, 0);
            size_of(tb, "after unlabelled buttons");
            DestroyWindow(tb);
        }
}

static void tops(void) {
    printf("1040 tops\n");
    static const struct {
        const char *name;
        DWORD style;
    } cases[] = {
        {"0", 0},
        {"TBSTYLE_FLAT", TBSTYLE_FLAT},
        {"TBSTYLE_LIST", TBSTYLE_LIST},
        {"TBSTYLE_LIST | TBSTYLE_FLAT", TBSTYLE_LIST | TBSTYLE_FLAT},
        {"TBSTYLE_TRANSPARENT", TBSTYLE_TRANSPARENT},
        {"TBSTYLE_WRAPABLE", TBSTYLE_WRAPABLE},
    };
    for (int c = 0; c < 6; c++)
        for (int labels = 0; labels < 2; labels++) {
            printf("  %s, %s\n", cases[c].name, labels ? "labels" : "no labels");
            HWND tb = toolbar(cases[c].style);
            add_buttons(tb, 1, labels, 0);
            size_of(tb, "after the buttons");
            DestroyWindow(tb);
        }
}

int main(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Tb1040";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Tb1040", L"Tb1040", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 420, 340, 0, 0, 0, 0);
    printf("tb1040: comctl32 %s\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5");
    fflush(stdout);
    padding();
    fflush(stdout);
    image_lists();
    fflush(stdout);
    tops();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
