/* A toolbar button whose iString is a string's number (#1184).
 *
 * A toolbar in DejaVu Sans 16 with a list of 16 x 16 images and four
 * buttons, "First", "Second" and "Ab" BTNS_AUTOSIZE and "Pl" not, each
 * with iString a number: 0 for all, or 0, 1, 2, 3. The strings ("Str",
 * "Longer label") are added before the buttons, after them, or not at
 * all; then one message more. After each step TB_GETBUTTONSIZE, each
 * button's rectangle and TBIF_SIZE width, and its label as
 * TB_GETBUTTONTEXTW and TBIF_TEXT answer it: whether the label follows
 * the number or was taken when the button was added, and which
 * messages measure a BTNS_AUTOSIZE button with it.
 *
 *   cl /nologo /W3 tb1184.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetb1184v6.exe tb1184.c user32.lib gdi32.lib comctl32.lib
 *   tb1184.exe ..\..\fonts\DejaVuSans.ttf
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
static HFONT f16, f24;
static HIMAGELIST small;

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(120000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

static HWND toolbar(DWORD style) {
    HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | style, 10, 150, 700, 90, top, (HMENU)102, 0, 0);
    SendMessageW(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    return tb;
}

static void print_text(const WCHAR *text, int length) {
    printf(" \"");
    for (int i = 0; i < length && text[i]; i++)
        printf(text[i] < 0x80 ? "%c" : "\\u%04x", text[i]);
    printf("\"");
}

/* TB_GETBUTTONSIZE, then each button's rectangle, its TBIF_SIZE, and
 * its label as TB_GETBUTTONTEXTW (its length, then the text) and
 * TBIF_TEXT answer it. */
static void size_of(HWND tb, const char *when) {
    DWORD size = (DWORD)SendMessageW(tb, TB_GETBUTTONSIZE, 0, 0);
    printf("    %s: TB_GETBUTTONSIZE %u x %u", when, LOWORD(size), HIWORD(size));
    int n = (int)SendMessageW(tb, TB_BUTTONCOUNT, 0, 0);
    for (int i = 0; i < n && i < 6; i++) {
        RECT r = {0};
        SendMessageW(tb, TB_GETITEMRECT, i, (LPARAM)&r);
        WCHAR text[64];
        memset(text, 0, sizeof text);
        TBBUTTONINFOW info;
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        info.dwMask = TBIF_BYINDEX | TBIF_SIZE | TBIF_TEXT | TBIF_COMMAND;
        info.pszText = text;
        info.cchText = 64;
        SendMessageW(tb, TB_GETBUTTONINFOW, i, (LPARAM)&info);
        printf("; button %d %ld,%ld..%ld,%ld cx %d info", i, r.left, r.top, r.right, r.bottom, info.cx);
        print_text(text, 64);
        WCHAR got[64];
        memset(got, 0, sizeof got);
        int length = (int)SendMessageW(tb, TB_GETBUTTONTEXTW, info.idCommand, 0);
        SendMessageW(tb, TB_GETBUTTONTEXTW, info.idCommand, (LPARAM)got);
        printf(" text %d", length);
        print_text(got, 64);
    }
    printf("\n");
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

static void one_button(TBBUTTON *b, int image, int command, int style, INT_PTR string) {
    memset(b, 0, sizeof *b);
    b->iBitmap = image;
    b->idCommand = command;
    b->fsState = TBSTATE_ENABLED;
    b->fsStyle = (BYTE)style;
    b->iString = string;
}

/* Buttons 1 to 3 BTNS_AUTOSIZE, button 4 not; iString 0 for all or 0
 * to 3. */
static void add_buttons(HWND tb, int numbered) {
    TBBUTTON buttons[4];
    for (int i = 0; i < 4; i++)
        one_button(&buttons[i], i % 3, 1 + i, BTNS_BUTTON | (i < 3 ? BTNS_AUTOSIZE : 0), numbered ? i : 0);
    SendMessageW(tb, TB_ADDBUTTONSW, 4, (LPARAM)buttons);
}

static void add_strings(HWND tb, int two) {
    int first = (int)SendMessageW(tb, TB_ADDSTRINGW, 0, (LPARAM)(two ? L"Str\0Longer label\0" : L"Str\0"));
    printf("    TB_ADDSTRING -> %d\n", first);
}

static const char *const actions[] = {
    "nothing",
    "TB_ADDSTRING",
    "TB_ADDSTRING two",
    "WM_SETFONT DejaVu Sans 24",
    "TB_SETMAXTEXTROWS 1",
    "TB_SETBUTTONWIDTH 0 0",
    "TB_SETBUTTONINFO button 0 TBIF_STYLE BTNS_AUTOSIZE",
    "TB_SETBUTTONINFO button 1 TBIF_SIZE 0",
    "TB_SETBUTTONINFO button 0 TBIF_TEXT New",
    "TB_INSERTBUTTON 0 BTNS_AUTOSIZE iString 0",
    "TB_INSERTBUTTON 0 BTNS_AUTOSIZE iString 1",
    "TB_DELETEBUTTON 3",
};

static void act(HWND tb, const char *action) {
#define IS(s) (strcmp(action, s) == 0)
    if (IS("nothing")) {
    } else if (IS("TB_ADDSTRING"))
        add_strings(tb, 0);
    else if (IS("TB_ADDSTRING two"))
        add_strings(tb, 1);
    else if (IS("WM_SETFONT DejaVu Sans 24"))
        SendMessageW(tb, WM_SETFONT, (WPARAM)f24, 0);
    else if (IS("TB_SETMAXTEXTROWS 1"))
        SendMessageW(tb, TB_SETMAXTEXTROWS, 1, 0);
    else if (IS("TB_SETBUTTONWIDTH 0 0"))
        SendMessageW(tb, TB_SETBUTTONWIDTH, 0, 0);
    else if (IS("TB_SETBUTTONINFO button 0 TBIF_STYLE BTNS_AUTOSIZE")) {
        TBBUTTONINFOW info;
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        info.dwMask = TBIF_BYINDEX | TBIF_STYLE;
        info.fsStyle = BTNS_AUTOSIZE;
        SendMessageW(tb, TB_SETBUTTONINFOW, 0, (LPARAM)&info);
    } else if (IS("TB_SETBUTTONINFO button 1 TBIF_SIZE 0")) {
        TBBUTTONINFOW info;
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        info.dwMask = TBIF_BYINDEX | TBIF_SIZE;
        SendMessageW(tb, TB_SETBUTTONINFOW, 1, (LPARAM)&info);
    } else if (IS("TB_SETBUTTONINFO button 0 TBIF_TEXT New")) {
        TBBUTTONINFOW info;
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        info.dwMask = TBIF_BYINDEX | TBIF_TEXT;
        info.pszText = L"New";
        SendMessageW(tb, TB_SETBUTTONINFOW, 0, (LPARAM)&info);
    } else if (IS("TB_INSERTBUTTON 0 BTNS_AUTOSIZE iString 0") || IS("TB_INSERTBUTTON 0 BTNS_AUTOSIZE iString 1")) {
        TBBUTTON b;
        one_button(&b, 1, 9, BTNS_BUTTON | BTNS_AUTOSIZE, IS("TB_INSERTBUTTON 0 BTNS_AUTOSIZE iString 1") ? 1 : 0);
        SendMessageW(tb, TB_INSERTBUTTONW, 0, (LPARAM)&b);
    } else if (IS("TB_DELETEBUTTON 3"))
        SendMessageW(tb, TB_DELETEBUTTON, 3, 0);
    else
        printf("    unknown action %s\n", action);
#undef IS
}

/* when: 0 strings before the buttons, 1 after them, 2 none. */
static void numbered(void) {
    static const char *const whens[] = {"strings before", "strings after", "no strings"};
    printf("1184 numbered\n");
    for (int list = 0; list < 2; list++)
        for (int numbers = 0; numbers < 2; numbers++)
            for (int when = 0; when < 3; when++)
                for (int a = 0; a < (int)(sizeof actions / sizeof *actions); a++) {
                    if (when == 2 && a > 2)
                        continue;
                    printf("  %s, %s, %s, %s\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", numbers ? "iString 0 to 3" : "iString 0", whens[when], actions[a]);
                    HWND tb = toolbar(list ? TBSTYLE_LIST : 0);
                    SendMessageW(tb, WM_SETFONT, (WPARAM)f16, 0);
                    SendMessageW(tb, TB_SETIMAGELIST, 0, (LPARAM)small);
                    if (when == 0)
                        add_strings(tb, 1);
                    add_buttons(tb, numbers);
                    size_of(tb, "after the buttons");
                    if (when == 1) {
                        add_strings(tb, 0);
                        size_of(tb, "after TB_ADDSTRING");
                    }
                    act(tb, actions[a]);
                    size_of(tb, "after it");
                    SendMessageW(tb, TB_AUTOSIZE, 0, 0);
                    size_of(tb, "after TB_AUTOSIZE");
                    DestroyWindow(tb);
                }
}

int wmain(int argc, WCHAR **argv) {
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    int added = argc > 1 ? AddFontResourceExW(argv[1], FR_PRIVATE, 0) : 0;
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Tb1184";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Tb1184", L"Tb1184", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 800, 340, 0, 0, 0, 0);
    f16 = CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"DejaVu Sans");
    f24 = CreateFontW(-24, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"DejaVu Sans");
    small = images(16);
    printf("tb1184: comctl32 %s, fonts added %d\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", added);
    fflush(stdout);
    numbered();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
