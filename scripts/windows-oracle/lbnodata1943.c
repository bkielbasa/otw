/* What Windows answers for list boxes without data (LBS_NODATA, #1943):
 * Total Commander's file panels are owner-drawn LBS_NODATA lists that it
 * fills with LB_SETCOUNT alone.
 *
 * - style-*: the style a list keeps after creation.
 * - setcount-*: LB_SETCOUNT's result and GetLastError, and LB_GETCOUNT
 *   after, for a no-data list and for lists without the style.
 * - msg-*: the other LB_ messages on a no-data list with items: text,
 *   data, adding, inserting, deleting, finding, selection, reset.
 * - draw-*: each WM_DRAWITEM (item, action, state, data, rectangle) and
 *   WM_MEASUREITEM the parent gets as the list paints.
 *
 * Each result is followed by GetLastError.
 *
 * cl /nologo /W3 /MT lbnodata1943.c user32.lib gdi32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <wchar.h>
#include <stdio.h>

static int logging;

static LRESULT CALLBACK parent_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DRAWITEM && logging) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        printf("draw-item id=%d item=%d action=%#x state=%#x data=%#llx rect=(%ld,%ld,%ld,%ld)\n", (int)wp, (int)d->itemID,
            (unsigned)d->itemAction, (unsigned)d->itemState, (unsigned long long)d->itemData, d->rcItem.left, d->rcItem.top,
            d->rcItem.right, d->rcItem.bottom);
        return TRUE;
    }
    if (msg == WM_MEASUREITEM && logging) {
        MEASUREITEMSTRUCT *m = (MEASUREITEMSTRUCT *)lp;
        printf("draw-measure id=%d item=%d height=%u data=%#llx\n", (int)wp, (int)m->itemID, (unsigned)m->itemHeight,
            (unsigned long long)m->itemData);
        m->itemHeight = 16;
        return TRUE;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static HWND parent;

static HWND list(const char *tag, DWORD style) {
    logging = 1;
    HWND h = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | WS_VSCROLL | style, 0, 0, 200, 100, parent, (HMENU)7, NULL, NULL);
    logging = 0;
    printf("style-%s asked=%#lx kept=%#lx\n", tag, (unsigned long)style, (unsigned long)(GetWindowLongW(h, GWL_STYLE) & 0xFFFF));
    return h;
}

static LRESULT ask(const char *tag, HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    SetLastError(0xBEEF);
    LRESULT r = SendMessageW(h, msg, wp, lp);
    DWORD e = GetLastError();
    printf("%s -> %lld le=%u count=%lld\n", tag, (long long)r, (unsigned)e, (long long)SendMessageW(h, LB_GETCOUNT, 0, 0));
    return r;
}

static void paint(const char *tag, HWND h) {
    printf("draw-%s\n", tag);
    InvalidateRect(h, NULL, TRUE);
    logging = 1;
    UpdateWindow(h);
    logging = 0;
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"lbnodata1943";
    RegisterClassW(&wc);
    parent = CreateWindowExW(0, L"lbnodata1943", L"lbnodata1943", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 400, 300, NULL, NULL, NULL, NULL);

    /* Total Commander's style: NODATA | NOINTEGRALHEIGHT | HASSTRINGS | OWNERDRAWFIXED | MULTIPLESEL | NOTIFY. */
    HWND tc = list("tc", 0x2159);
    ask("setcount-tc 3", tc, LB_SETCOUNT, 3, 0);
    paint("tc-3", tc);
    ask("msg-tc gettextlen 0", tc, LB_GETTEXTLEN, 0, 0);
    {
        wchar_t buf[64];
        wmemset(buf, L'#', 64);
        LRESULT r = ask("msg-tc gettext 0", tc, LB_GETTEXT, 0, (LPARAM)buf);
        printf("msg-tc gettext first=%#x %#x %#x %#x %#x\n", buf[0], buf[1], buf[2], buf[3], buf[4]);
        (void)r;
    }
    ask("msg-tc getitemdata 0", tc, LB_GETITEMDATA, 0, 0);
    ask("msg-tc setitemdata 0", tc, LB_SETITEMDATA, 0, 0x55);
    ask("msg-tc getitemdata 0 after", tc, LB_GETITEMDATA, 0, 0);
    ask("msg-tc getitemdata 5", tc, LB_GETITEMDATA, 5, 0);
    ask("msg-tc addstring", tc, LB_ADDSTRING, 0, (LPARAM)L"x");
    ask("msg-tc insertstring 1", tc, LB_INSERTSTRING, 1, (LPARAM)L"y");
    ask("msg-tc insertstring -1", tc, LB_INSERTSTRING, (WPARAM)-1, (LPARAM)L"z");
    ask("msg-tc deletestring 0", tc, LB_DELETESTRING, 0, 0);
    ask("msg-tc findstring", tc, LB_FINDSTRING, (WPARAM)-1, (LPARAM)L"x");
    ask("msg-tc findstringexact", tc, LB_FINDSTRINGEXACT, (WPARAM)-1, (LPARAM)L"x");
    ask("msg-tc selectstring", tc, LB_SELECTSTRING, (WPARAM)-1, (LPARAM)L"x");
    ask("msg-tc setsel 1 2", tc, LB_SETSEL, 1, 2);
    ask("msg-tc getsel 2", tc, LB_GETSEL, 2, 0);
    ask("msg-tc getselcount", tc, LB_GETSELCOUNT, 0, 0);
    ask("msg-tc setcaretindex 1", tc, LB_SETCARETINDEX, 1, 0);
    ask("msg-tc getcaretindex", tc, LB_GETCARETINDEX, 0, 0);
    ask("msg-tc gettopindex", tc, LB_GETTOPINDEX, 0, 0);
    ask("msg-tc getitemheight", tc, LB_GETITEMHEIGHT, 0, 0);
    paint("tc-sel", tc);
    ask("setcount-tc 100", tc, LB_SETCOUNT, 100, 0);
    ask("msg-tc getsel 2 after 100", tc, LB_GETSEL, 2, 0);
    ask("msg-tc getselcount after 100", tc, LB_GETSELCOUNT, 0, 0);
    ask("setcount-tc 1", tc, LB_SETCOUNT, 1, 0);
    ask("msg-tc getselcount after 1", tc, LB_GETSELCOUNT, 0, 0);
    ask("setcount-tc 0", tc, LB_SETCOUNT, 0, 0);
    ask("setcount-tc 5", tc, LB_SETCOUNT, 5, 0);
    ask("msg-tc resetcontent", tc, LB_RESETCONTENT, 0, 0);
    ask("setcount-tc -1", tc, LB_SETCOUNT, (WPARAM)-1, 0);
    ask("setcount-tc 0x10000", tc, LB_SETCOUNT, 0x10000, 0);
    ask("setcount-tc 3 again", tc, LB_SETCOUNT, 3, 0);

    /* Single selection. */
    HWND single = list("single", LBS_NODATA | LBS_OWNERDRAWFIXED | LBS_NOTIFY);
    ask("setcount-single 4", single, LB_SETCOUNT, 4, 0);
    ask("msg-single setcursel 2", single, LB_SETCURSEL, 2, 0);
    ask("msg-single getcursel", single, LB_GETCURSEL, 0, 0);
    paint("single", single);
    ask("setcount-single 2", single, LB_SETCOUNT, 2, 0);
    ask("msg-single getcursel after 2", single, LB_GETCURSEL, 0, 0);

    /* Lists without the style, and the style without owner draw. */
    HWND plain = list("plain", LBS_NOTIFY);
    ask("setcount-plain 3", plain, LB_SETCOUNT, 3, 0);
    HWND owner = list("owner", LBS_OWNERDRAWFIXED);
    ask("setcount-owner 3", owner, LB_SETCOUNT, 3, 0);
    HWND hasstrings = list("ownerstrings", LBS_OWNERDRAWFIXED | LBS_HASSTRINGS);
    ask("setcount-ownerstrings 3", hasstrings, LB_SETCOUNT, 3, 0);
    HWND nodraw = list("nodata-plain", LBS_NODATA);
    ask("setcount-nodata-plain 3", nodraw, LB_SETCOUNT, 3, 0);
    HWND sorted = list("nodata-sort", LBS_NODATA | LBS_OWNERDRAWFIXED | LBS_SORT);
    ask("setcount-nodata-sort 3", sorted, LB_SETCOUNT, 3, 0);
    HWND variable = list("nodata-variable", LBS_NODATA | LBS_OWNERDRAWVARIABLE);
    ask("setcount-nodata-variable 3", variable, LB_SETCOUNT, 3, 0);
    printf("done\n");
    return 0;
}
