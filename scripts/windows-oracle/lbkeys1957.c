/* What the keys do to a list box of several selected, and the states its
 * items are drawn with (#1957). Total Commander's file panels are
 * LBS_MULTIPLESEL owner-drawn lists: the arrow keys move its cursor (the
 * caret), its marked files are the selected items.
 *
 * For an LBS_MULTIPLESEL and an LBS_EXTENDEDSEL owner-drawn list of 5
 * items (with LBS_NOTIFY), focused, after each key sent as WM_KEYDOWN:
 * - key-*: the caret (LB_GETCARETINDEX), LB_GETCURSEL, each item's
 *   LB_GETSEL as a string of 0/1, LB_GETSELCOUNT, LB_GETTOPINDEX and the
 *   LBN_ notifications the parent got.
 * - draw-*: then each WM_DRAWITEM (item, action, state) as it repaints.
 * The same for Total Commander's style 0x2159 with LBS_NODATA (items
 * added with LB_INSERTSTRING).
 *
 * cl /nologo /W3 /MT lbkeys1957.c user32.lib gdi32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

static int logging;
static char notes[256];

static LRESULT CALLBACK parent_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DRAWITEM && logging) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        printf("  draw item=%d action=%#x state=%#x\n", (int)d->itemID, (unsigned)d->itemAction, (unsigned)d->itemState);
        return TRUE;
    }
    if (msg == WM_MEASUREITEM) {
        ((MEASUREITEMSTRUCT *)lp)->itemHeight = 16;
        return TRUE;
    }
    if (msg == WM_COMMAND && logging && lp) {
        char one[16];
        sprintf(one, " %u", (unsigned)HIWORD(wp));
        if (strlen(notes) + strlen(one) < sizeof notes) strcat(notes, one);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void state(HWND list, const char *what) {
    char sel[16] = {0};
    int count = (int)SendMessageW(list, LB_GETCOUNT, 0, 0);
    for (int i = 0; i < count && i < 15; i++) sel[i] = SendMessageW(list, LB_GETSEL, i, 0) > 0 ? '1' : '0';
    printf("key-%s caret=%d cursel=%d sel=%s selcount=%d top=%d notes=[%s]\n", what, (int)SendMessageW(list, LB_GETCARETINDEX, 0, 0),
        (int)SendMessageW(list, LB_GETCURSEL, 0, 0), sel, (int)SendMessageW(list, LB_GETSELCOUNT, 0, 0),
        (int)SendMessageW(list, LB_GETTOPINDEX, 0, 0), notes);
    notes[0] = 0;
}

static void key(HWND list, UINT vk, const char *what) {
    logging = 1;
    SendMessageW(list, WM_KEYDOWN, vk, 1);
    SendMessageW(list, WM_KEYUP, vk, 0xC0000001);
    if (vk == VK_SPACE) SendMessageW(list, WM_CHAR, ' ', 1);
    logging = 0;
    state(list, what);
    InvalidateRect(list, NULL, TRUE);
    logging = 1;
    UpdateWindow(list);
    logging = 0;
}

static void run(HWND top, DWORD style, const char *name) {
    printf("list %s style=%#lx\n", name, style);
    HWND list = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | WS_VSCROLL | style, 10, 10, 200, 60, top, (HMENU)5,
        GetModuleHandleW(NULL), NULL);
    for (int i = 0; i < 5; i++) {
        if (style & LBS_HASSTRINGS) SendMessageW(list, LB_INSERTSTRING, i, (LPARAM)L"x");
        else SendMessageW(list, LB_ADDSTRING, 0, i + 1);
    }
    SetFocus(list);
    UpdateWindow(list);
    state(list, "start");
    key(list, VK_DOWN, "down");
    key(list, VK_DOWN, "down2");
    key(list, VK_SPACE, "space");
    key(list, VK_DOWN, "down3");
    key(list, VK_UP, "up");
    key(list, VK_END, "end");
    key(list, VK_HOME, "home");
    key(list, VK_NEXT, "pagedown");
    logging = 1;
    SendMessageW(list, LB_SETSEL, FALSE, -1);
    SendMessageW(list, LB_SETCARETINDEX, 2, 0);
    logging = 0;
    state(list, "setcaret2");
    InvalidateRect(list, NULL, TRUE);
    logging = 1;
    UpdateWindow(list);
    logging = 0;
    /* The messages Total Commander's Insert sends (mark, then the caret
     * to the next item), focused: what each draws at once, and what is
     * left to paint (msgdraw-*). */
    static const struct { UINT msg; WPARAM wp; LPARAM lp; const char *name; } msgs[] = {
        {LB_SETSEL, TRUE, 2, "setsel-2"},
        {LB_SETCARETINDEX, 3, 0, "setcaret-3"},
        {LB_SETSEL, TRUE, 4, "setsel-4"},
        {LB_SETSEL, FALSE, 2, "unsel-2"},
        {LB_SETCARETINDEX, 0, 0, "setcaret-0"},
    };
    for (int i = 0; i < 5; i++) {
        printf("msgdraw-%s\n", msgs[i].name);
        logging = 1;
        SendMessageW(list, msgs[i].msg, msgs[i].wp, msgs[i].lp);
        logging = 0;
        RECT update;
        printf("msgdraw-%s-update %d\n", msgs[i].name, GetUpdateRect(list, &update, FALSE));
        logging = 1;
        UpdateWindow(list);
        logging = 0;
        char what[32];
        sprintf(what, "msg-%s", msgs[i].name);
        state(list, what);
    }
    SetFocus(top);
    InvalidateRect(list, NULL, TRUE);
    printf("unfocused\n");
    logging = 1;
    UpdateWindow(list);
    logging = 0;
    DestroyWindow(list);
}

int main(void) {
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"K1957";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);
    HWND top = CreateWindowExW(0, L"K1957", L"k1957", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 50, 50, 400, 300, NULL, NULL, wc.hInstance,
        NULL);
    SetForegroundWindow(top);
    run(top, LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_MULTIPLESEL | LBS_NOINTEGRALHEIGHT, "multiple");
    run(top, LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_EXTENDEDSEL | LBS_NOINTEGRALHEIGHT, "extended");
    run(top, 0x2159, "totalcmd");
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
