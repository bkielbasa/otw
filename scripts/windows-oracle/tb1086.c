/* What a toolbar's BTNS_AUTOSIZE buttons keep, and the large standard
 * images (#1086).
 *
 * stored: a toolbar in DejaVu Sans 16 with a list of 24 x 24 images and
 * four buttons, three BTNS_AUTOSIZE and one not; the list is replaced by
 * one of 16 x 16, then one message is sent, then TB_AUTOSIZE. After each
 * step TB_GETBUTTONSIZE, and each button's rectangle and TBIF_SIZE width:
 * which messages measure the BTNS_AUTOSIZE buttons again and which leave
 * the width they had.
 *
 * fonts: the same four buttons with the standard small images in a
 * first font (the toolbar's own, DejaVu Sans 16 or 24), then WM_SETFONT
 * of a second, then one message more.
 *
 * large: TB_ADDBITMAP of the standard images, small and large, after
 * nothing or TB_SETBITMAPSIZE, then buttons, then the other size.
 *
 *   cl /nologo /W3 tb1086.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetb1086v6.exe tb1086.c user32.lib gdi32.lib comctl32.lib
 *   tb1086.exe ..\..\fonts\DejaVuSans.ttf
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
static HIMAGELIST big, small;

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

/* TB_GETBUTTONSIZE, then each button's rectangle and its TBIF_SIZE. */
static void size_of(HWND tb, const char *when) {
    DWORD size = (DWORD)SendMessageW(tb, TB_GETBUTTONSIZE, 0, 0);
    printf("    %s: TB_GETBUTTONSIZE %u x %u", when, LOWORD(size), HIWORD(size));
    int n = (int)SendMessageW(tb, TB_BUTTONCOUNT, 0, 0);
    for (int i = 0; i < n && i < 6; i++) {
        RECT r = {0};
        SendMessageW(tb, TB_GETITEMRECT, i, (LPARAM)&r);
        TBBUTTONINFOW info;
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        info.dwMask = TBIF_BYINDEX | TBIF_SIZE;
        SendMessageW(tb, TB_GETBUTTONINFOW, i, (LPARAM)&info);
        printf("; button %d %ld,%ld..%ld,%ld cx %d", i, r.left, r.top, r.right, r.bottom, info.cx);
    }
    printf("\n");
}

static void one_button(TBBUTTON *b, int image, int command, int style, const WCHAR *text) {
    memset(b, 0, sizeof *b);
    b->iBitmap = image;
    b->idCommand = command;
    b->fsState = TBSTATE_ENABLED;
    b->fsStyle = (BYTE)style;
    b->iString = (INT_PTR)text;
}

/* "First", "Second" and "Ab" BTNS_AUTOSIZE, "Pl" not. */
static void add_buttons(HWND tb, int labels) {
    static const WCHAR *const texts[] = {L"First", L"Second", L"Ab", L"Pl"};
    TBBUTTON buttons[4];
    for (int i = 0; i < 4; i++)
        one_button(&buttons[i], i % 3, 1 + i, BTNS_BUTTON | (i < 3 ? BTNS_AUTOSIZE : 0), labels ? texts[i] : 0);
    SendMessageW(tb, TB_ADDBUTTONSW, 4, (LPARAM)buttons);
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

static void set_info(HWND tb, int index, DWORD mask, int image, int style, int cx, const WCHAR *text) {
    TBBUTTONINFOW info;
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    info.dwMask = TBIF_BYINDEX | mask;
    info.iImage = image;
    info.fsStyle = (BYTE)style;
    info.cx = (WORD)cx;
    info.pszText = (WCHAR *)text;
    SendMessageW(tb, TB_SETBUTTONINFOW, index, (LPARAM)&info);
}

static const char *const actions[] = {
    "nothing",
    "TB_SETBITMAPSIZE 32 x 32",
    "TB_SETBUTTONSIZE 60 x 40",
    "TB_SETPADDING 20 x 10",
    "WM_SETFONT DejaVu Sans 24",
    "WM_SETFONT DejaVu Sans 16",
    "TB_SETBUTTONINFO button 0 TBIF_TEXT Longer label",
    "TB_SETBUTTONINFO button 0 TBIF_IMAGE I_IMAGENONE",
    "TB_SETBUTTONINFO button 0 TBIF_IMAGE 1",
    "TB_SETBUTTONINFO button 0 TBIF_STYLE BTNS_BUTTON",
    "TB_SETBUTTONINFO button 3 TBIF_STYLE BTNS_AUTOSIZE",
    "TB_SETBUTTONINFO button 0 TBIF_STYLE BTNS_AUTOSIZE BTNS_CHECK",
    "TB_SETBUTTONINFO button 0 TBIF_SIZE 50",
    "TB_SETBUTTONINFO button 0 TBIF_SIZE 50 then 0",
    "TB_SETBUTTONINFO button 3 TBIF_SIZE 50",
    "TB_ADDBUTTONS New BTNS_AUTOSIZE",
    "TB_INSERTBUTTON 0 New",
    "TB_DELETEBUTTON 3",
    "TB_SETMAXTEXTROWS 0",
    "TB_SETMAXTEXTROWS 0 then 1",
    "TB_SETBUTTONWIDTH 10..20",
    "TB_SETEXTENDEDSTYLE TBSTYLE_EX_MIXEDBUTTONS",
    "TB_SETEXTENDEDSTYLE TBSTYLE_EX_DRAWDDARROWS",
    "TB_SETSTYLE TBSTYLE_LIST changed",
    "TB_ADDSTRING",
    "TB_HIDEBUTTON 2 on and off",
    "TB_SETSTATE 1 TBSTATE_ENABLED TBSTATE_CHECKED",
    "SetWindowPos 500 x 70",
    "TB_CHANGEBITMAP 1 2",
    "TB_SETINDENT 5",
    "TB_SETIMAGELIST 24 x 24",
    "TB_SETIMAGELIST 0",
    "TB_SETDRAWTEXTFLAGS DT_RIGHT",
};

static void act(HWND tb, const char *action, int labels) {
#define IS(text) (strcmp(action, text) == 0)
    TBBUTTON b;
    if (IS("nothing"))
        ;
    else if (IS("TB_SETBITMAPSIZE 32 x 32"))
        SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(32, 32));
    else if (IS("TB_SETBITMAPSIZE 20 x 20"))
        SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(20, 20));
    else if (IS("TB_SETBUTTONSIZE 60 x 40"))
        SendMessageW(tb, TB_SETBUTTONSIZE, 0, MAKELONG(60, 40));
    else if (IS("TB_SETPADDING 20 x 10"))
        SendMessageW(tb, TB_SETPADDING, 0, MAKELONG(20, 10));
    else if (IS("WM_SETFONT DejaVu Sans 24"))
        SendMessageW(tb, WM_SETFONT, (WPARAM)f24, 0);
    else if (IS("WM_SETFONT DejaVu Sans 16"))
        SendMessageW(tb, WM_SETFONT, (WPARAM)f16, 0);
    else if (IS("TB_SETBUTTONINFO button 0 TBIF_TEXT Longer label"))
        set_info(tb, 0, TBIF_TEXT, 0, 0, 0, L"Longer label");
    else if (IS("TB_SETBUTTONINFO button 0 TBIF_IMAGE I_IMAGENONE"))
        set_info(tb, 0, TBIF_IMAGE, I_IMAGENONE, 0, 0, 0);
    else if (IS("TB_SETBUTTONINFO button 0 TBIF_IMAGE 1"))
        set_info(tb, 0, TBIF_IMAGE, 1, 0, 0, 0);
    else if (IS("TB_SETBUTTONINFO button 0 TBIF_STYLE BTNS_BUTTON"))
        set_info(tb, 0, TBIF_STYLE, 0, BTNS_BUTTON, 0, 0);
    else if (IS("TB_SETBUTTONINFO button 3 TBIF_STYLE BTNS_AUTOSIZE"))
        set_info(tb, 3, TBIF_STYLE, 0, BTNS_AUTOSIZE, 0, 0);
    else if (IS("TB_SETBUTTONINFO button 0 TBIF_STYLE BTNS_AUTOSIZE BTNS_CHECK"))
        set_info(tb, 0, TBIF_STYLE, 0, BTNS_AUTOSIZE | BTNS_CHECK, 0, 0);
    else if (IS("TB_SETBUTTONINFO button 0 TBIF_SIZE 50"))
        set_info(tb, 0, TBIF_SIZE, 0, 0, 50, 0);
    else if (IS("TB_SETBUTTONINFO button 0 TBIF_SIZE 50 then 0")) {
        set_info(tb, 0, TBIF_SIZE, 0, 0, 50, 0);
        set_info(tb, 0, TBIF_SIZE, 0, 0, 0, 0);
    } else if (IS("TB_SETBUTTONINFO button 3 TBIF_SIZE 50"))
        set_info(tb, 3, TBIF_SIZE, 0, 0, 50, 0);
    else if (IS("TB_ADDBUTTONS New BTNS_AUTOSIZE")) {
        one_button(&b, 1, 9, BTNS_BUTTON | BTNS_AUTOSIZE, labels ? L"New" : 0);
        SendMessageW(tb, TB_ADDBUTTONSW, 1, (LPARAM)&b);
    } else if (IS("TB_INSERTBUTTON 0 New")) {
        one_button(&b, 1, 9, BTNS_BUTTON, labels ? L"New" : 0);
        SendMessageW(tb, TB_INSERTBUTTONW, 0, (LPARAM)&b);
    } else if (IS("TB_DELETEBUTTON 3"))
        SendMessageW(tb, TB_DELETEBUTTON, 3, 0);
    else if (IS("TB_SETMAXTEXTROWS 0"))
        SendMessageW(tb, TB_SETMAXTEXTROWS, 0, 0);
    else if (IS("TB_SETMAXTEXTROWS 0 then 1")) {
        SendMessageW(tb, TB_SETMAXTEXTROWS, 0, 0);
        SendMessageW(tb, TB_SETMAXTEXTROWS, 1, 0);
    } else if (IS("TB_SETBUTTONWIDTH 10..20"))
        SendMessageW(tb, TB_SETBUTTONWIDTH, 0, MAKELONG(10, 20));
    else if (IS("TB_SETEXTENDEDSTYLE TBSTYLE_EX_MIXEDBUTTONS"))
        SendMessageW(tb, TB_SETEXTENDEDSTYLE, 0, TBSTYLE_EX_MIXEDBUTTONS);
    else if (IS("TB_SETEXTENDEDSTYLE TBSTYLE_EX_DRAWDDARROWS"))
        SendMessageW(tb, TB_SETEXTENDEDSTYLE, 0, TBSTYLE_EX_DRAWDDARROWS);
    else if (IS("TB_SETSTYLE TBSTYLE_LIST changed"))
        SendMessageW(tb, TB_SETSTYLE, 0, SendMessageW(tb, TB_GETSTYLE, 0, 0) ^ TBSTYLE_LIST);
    else if (IS("TB_ADDSTRING"))
        SendMessageW(tb, TB_ADDSTRINGW, 0, (LPARAM)L"Str\0");
    else if (IS("TB_HIDEBUTTON 2 on and off")) {
        SendMessageW(tb, TB_HIDEBUTTON, 2, MAKELONG(TRUE, 0));
        SendMessageW(tb, TB_HIDEBUTTON, 2, MAKELONG(FALSE, 0));
    } else if (IS("TB_SETSTATE 1 TBSTATE_ENABLED TBSTATE_CHECKED"))
        SendMessageW(tb, TB_SETSTATE, 1, MAKELONG(TBSTATE_ENABLED | TBSTATE_CHECKED, 0));
    else if (IS("SetWindowPos 500 x 70"))
        SetWindowPos(tb, 0, 0, 0, 500, 70, SWP_NOMOVE | SWP_NOZORDER);
    else if (IS("TB_CHANGEBITMAP 1 2"))
        SendMessageW(tb, TB_CHANGEBITMAP, 1, 2);
    else if (IS("TB_SETINDENT 5"))
        SendMessageW(tb, TB_SETINDENT, 5, 0);
    else if (IS("TB_SETIMAGELIST 24 x 24"))
        SendMessageW(tb, TB_SETIMAGELIST, 0, (LPARAM)big);
    else if (IS("TB_SETIMAGELIST 0"))
        SendMessageW(tb, TB_SETIMAGELIST, 0, 0);
    else if (IS("TB_SETDRAWTEXTFLAGS DT_RIGHT"))
        SendMessageW(tb, TB_SETDRAWTEXTFLAGS, DT_RIGHT, DT_RIGHT);
    else if (IS("TB_AUTOSIZE"))
        SendMessageW(tb, TB_AUTOSIZE, 0, 0);
    else
        printf("    unknown action %s\n", action);
#undef IS
}

static void stored(void) {
    printf("1086 stored\n");
    for (int list = 0; list < 2; list++)
        for (int labels = 0; labels < 2; labels++)
            for (int a = 0; a < (int)(sizeof actions / sizeof *actions); a++) {
                printf("  %s, %s, %s\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", labels ? "labels" : "no labels", actions[a]);
                HWND tb = toolbar(list ? TBSTYLE_LIST : 0);
                SendMessageW(tb, WM_SETFONT, (WPARAM)f16, 0);
                SendMessageW(tb, TB_SETIMAGELIST, 0, (LPARAM)big);
                add_buttons(tb, labels);
                size_of(tb, "after the buttons");
                SendMessageW(tb, TB_SETIMAGELIST, 0, (LPARAM)small);
                size_of(tb, "after TB_SETIMAGELIST 16 x 16");
                act(tb, actions[a], labels);
                size_of(tb, "after it");
                SendMessageW(tb, TB_AUTOSIZE, 0, 0);
                size_of(tb, "after TB_AUTOSIZE");
                DestroyWindow(tb);
            }
}

static void fonts(void) {
    printf("1086 fonts\n");
    static const char *const first[] = {"its own font", "DejaVu Sans 16", "DejaVu Sans 24"};
    static const char *const second[] = {"DejaVu Sans 16", "DejaVu Sans 24"};
    static const char *const then[] = {
        "TB_AUTOSIZE",
        "TB_ADDBUTTONS New BTNS_AUTOSIZE",
        "TB_INSERTBUTTON 0 New",
        "TB_SETBUTTONINFO button 0 TBIF_TEXT Longer label",
        "TB_SETBITMAPSIZE 20 x 20",
        "TB_SETBUTTONSIZE 60 x 40",
        "TB_ADDSTRING",
        "TB_SETMAXTEXTROWS 0 then 1",
        "TB_SETBUTTONWIDTH 10..20",
        "TB_SETEXTENDEDSTYLE TBSTYLE_EX_MIXEDBUTTONS",
    };
    for (int list = 0; list < 2; list++)
        for (int f = 0; f < 3; f++)
            for (int s = 0; s < 2; s++) {
                if (f == s + 1)
                    continue;
                for (int t = 0; t < (int)(sizeof then / sizeof *then); t++) {
                    printf("  %s, %s, then WM_SETFONT %s, then %s\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", first[f], second[s], then[t]);
                    HWND tb = toolbar(list ? TBSTYLE_LIST : 0);
                    if (f)
                        SendMessageW(tb, WM_SETFONT, (WPARAM)(f == 1 ? f16 : f24), 0);
                    TBADDBITMAP ab = {HINST_COMMCTRL, IDB_STD_SMALL_COLOR};
                    SendMessageW(tb, TB_ADDBITMAP, 0, (LPARAM)&ab);
                    add_buttons(tb, 1);
                    size_of(tb, "after the buttons");
                    SendMessageW(tb, WM_SETFONT, (WPARAM)(s == 0 ? f16 : f24), 0);
                    size_of(tb, "after WM_SETFONT");
                    act(tb, then[t], 1);
                    size_of(tb, "after it");
                    DestroyWindow(tb);
                }
            }
}

static void large(void) {
    printf("1086 large\n");
    static const struct {
        const char *name;
        int id, count;
    } ids[] = {
        {"IDB_STD_SMALL_COLOR", IDB_STD_SMALL_COLOR, 15},
        {"IDB_STD_LARGE_COLOR", IDB_STD_LARGE_COLOR, 15},
        {"IDB_VIEW_SMALL_COLOR", IDB_VIEW_SMALL_COLOR, 12},
        {"IDB_VIEW_LARGE_COLOR", IDB_VIEW_LARGE_COLOR, 12},
        {"IDB_HIST_SMALL_COLOR", IDB_HIST_SMALL_COLOR, 5},
        {"IDB_HIST_LARGE_COLOR", IDB_HIST_LARGE_COLOR, 5},
        {"2", 2, 15},
        {"3", 3, 15},
    };
    static const int before[][2] = {{0, 0}, {20, 10}, {24, 24}, {32, 32}};
    for (int list = 0; list < 2; list++)
        for (int labels = 0; labels < 2; labels++)
            for (int b = 0; b < 4; b++)
                for (int i = 0; i < 8; i++) {
                    if (labels && (b == 1 || i > 3))
                        continue;
                    printf("  %s, %s, ", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", labels ? "labels" : "no labels");
                    if (b)
                        printf("TB_SETBITMAPSIZE %d x %d, ", before[b][0], before[b][1]);
                    printf("TB_ADDBITMAP %s\n", ids[i].name);
                    HWND tb = toolbar(list ? TBSTYLE_LIST : 0);
                    SendMessageW(tb, WM_SETFONT, (WPARAM)f16, 0);
                    if (b) {
                        SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(before[b][0], before[b][1]));
                        size_of(tb, "after TB_SETBITMAPSIZE");
                    }
                    for (int round = 0; round < 2; round++) {
                        /* The second round: the other size of the same images. */
                        int id = ids[i].id ^ round;
                        TBADDBITMAP ab = {HINST_COMMCTRL, (UINT_PTR)id};
                        LRESULT got = SendMessageW(tb, TB_ADDBITMAP, ids[i].count, (LPARAM)&ab);
                        HIMAGELIST il = (HIMAGELIST)SendMessageW(tb, TB_GETIMAGELIST, 0, 0);
                        int cx = -1, cy = -1;
                        if (il)
                            ImageList_GetIconSize(il, &cx, &cy);
                        printf("    TB_ADDBITMAP %d -> %Id, its image list %s %d x %d of %d\n", id, got, il ? "set" : "none", cx, cy, il ? ImageList_GetImageCount(il) : -1);
                        size_of(tb, "after TB_ADDBITMAP");
                        if (round == 0) {
                            add_buttons(tb, labels);
                            size_of(tb, "after the buttons");
                        }
                    }
                    DestroyWindow(tb);
                }
    for (int list = 0; list < 2; list++)
        for (int i = 0; i < 2; i++) {
            printf("  %s, TB_SETIMAGELIST 16 x 16, TB_ADDBITMAP %s\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", ids[i].name);
            HWND tb = toolbar(list ? TBSTYLE_LIST : 0);
            SendMessageW(tb, WM_SETFONT, (WPARAM)f16, 0);
            HIMAGELIST mine = images(16);
            SendMessageW(tb, TB_SETIMAGELIST, 0, (LPARAM)mine);
            size_of(tb, "after TB_SETIMAGELIST");
            TBADDBITMAP ab = {HINST_COMMCTRL, (UINT_PTR)ids[i].id};
            LRESULT got = SendMessageW(tb, TB_ADDBITMAP, 15, (LPARAM)&ab);
            HIMAGELIST il = (HIMAGELIST)SendMessageW(tb, TB_GETIMAGELIST, 0, 0);
            int cx = -1, cy = -1;
            if (il)
                ImageList_GetIconSize(il, &cx, &cy);
            printf("    TB_ADDBITMAP %d -> %Id, its image list %s %d x %d of %d\n", ids[i].id, got, il == mine ? "the same" : il ? "another" : "none", cx, cy, il ? ImageList_GetImageCount(il) : -1);
            size_of(tb, "after TB_ADDBITMAP");
            add_buttons(tb, 0);
            size_of(tb, "after the buttons");
            DestroyWindow(tb);
            ImageList_Destroy(mine);
        }
}

static void extents(HFONT font, const char *name) {
    static const WCHAR *const texts[] = {L"First", L"Second", L"Ab", L"Pl", L"New", L"Longer label", L"Str"};
    HDC dc = GetDC(top);
    HGDIOBJ old = SelectObject(dc, font);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    printf("  %s: tmHeight %ld", name, tm.tmHeight);
    for (int i = 0; i < 7; i++) {
        RECT r = {0, 0, 0, 0};
        DrawTextW(dc, texts[i], -1, &r, DT_CALCRECT | DT_SINGLELINE);
        printf("; %ls %ld", texts[i], r.right);
    }
    printf("\n");
    SelectObject(dc, old);
    ReleaseDC(top, dc);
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
    wc.lpszClassName = L"Tb1086";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Tb1086", L"Tb1086", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 800, 340, 0, 0, 0, 0);
    f16 = CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"DejaVu Sans");
    f24 = CreateFontW(-24, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"DejaVu Sans");
    big = images(24);
    small = images(16);
    printf("tb1086: comctl32 %s, fonts added %d\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", added);
    printf("1086 labels\n");
    extents(f16, "DejaVu Sans 16");
    extents(f24, "DejaVu Sans 24");
    HWND tb = toolbar(0);
    extents((HFONT)SendMessageW(tb, WM_GETFONT, 0, 0), "its own font");
    DestroyWindow(tb);
    fflush(stdout);
    stored();
    fflush(stdout);
    fonts();
    fflush(stdout);
    large();
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
