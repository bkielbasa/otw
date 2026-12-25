/* What Windows gives a program for its list box's and combo box's item
 * data, pointer-sized in a 64-bit program (#2082).
 *
 * - lb-*: an owner-drawn list without LBS_HASSTRINGS: LB_ADDSTRING's
 *   value, LB_GETITEMDATA, LB_GETTEXT's result and the bytes it writes
 *   (the buffer filled with 0xAA first), LB_GETTEXTLEN, LB_SETITEMDATA of
 *   0xFFFFFFFF and of -1.
 * - cb-*: the same for an owner-drawn combo box without CBS_HASSTRINGS:
 *   CB_GETLBTEXT, CB_GETLBTEXTLEN, CB_GETITEMDATA.
 * - draw-*: the itemData WM_DRAWITEM and WM_MEASUREITEM carry.
 *
 * Each result is followed by GetLastError.
 *
 * cl /nologo /W3 /MT data2082.c user32.lib gdi32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

static int logging;

static LRESULT CALLBACK parent_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DRAWITEM && logging) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        printf("draw-item type=%u item=%d data=%#llx\n", (unsigned)d->CtlType, (int)d->itemID, (unsigned long long)d->itemData);
        return TRUE;
    }
    if (msg == WM_MEASUREITEM && logging) {
        MEASUREITEMSTRUCT *m = (MEASUREITEMSTRUCT *)lp;
        printf("draw-measure type=%u item=%d data=%#llx\n", (unsigned)m->CtlType, (int)m->itemID, (unsigned long long)m->itemData);
        m->itemHeight = 16;
        return TRUE;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static LRESULT ask(const char *tag, HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    SetLastError(0xBEEF);
    LRESULT r = SendMessageW(h, msg, wp, lp);
    DWORD e = GetLastError();
    printf("%s -> %#llx le=%u\n", tag, (unsigned long long)r, (unsigned)e);
    return r;
}

static void text(const char *tag, HWND h, UINT msg) {
    unsigned char buf[16];
    memset(buf, 0xAA, sizeof buf);
    ask(tag, h, msg, 0, (LPARAM)buf);
    printf("%s bytes=", tag);
    for (int i = 0; i < 16; i++) {
        printf("%02x", buf[i]);
    }
    printf("\n");
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer=%u\n", (unsigned)sizeof(void *));
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"data2082";
    RegisterClassW(&wc);
    HWND parent = CreateWindowExW(0, L"data2082", L"data2082", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 400, 300, NULL, NULL, NULL, NULL);

    LPARAM big = (LPARAM)(ULONG_PTR)0x123456789ABCDEF0ull;
    logging = 1;
    HWND lb = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | LBS_OWNERDRAWVARIABLE, 0, 0, 200, 100, parent, (HMENU)7, NULL, NULL);
    ask("lb-addstring", lb, LB_ADDSTRING, 0, big);
    logging = 0;
    ask("lb-getitemdata", lb, LB_GETITEMDATA, 0, 0);
    text("lb-gettext", lb, LB_GETTEXT);
    ask("lb-gettextlen", lb, LB_GETTEXTLEN, 0, 0);
    ask("lb-setitemdata ffffffff", lb, LB_SETITEMDATA, 0, (LPARAM)(ULONG_PTR)0xFFFFFFFFu);
    ask("lb-getitemdata ffffffff", lb, LB_GETITEMDATA, 0, 0);
    ask("lb-setitemdata -1", lb, LB_SETITEMDATA, 0, (LPARAM)-1);
    ask("lb-getitemdata -1", lb, LB_GETITEMDATA, 0, 0);
    ask("lb-setitemdata big", lb, LB_SETITEMDATA, 0, big);
    InvalidateRect(lb, NULL, TRUE);
    logging = 1;
    UpdateWindow(lb);
    logging = 0;

    logging = 1;
    HWND cb = CreateWindowExW(0, L"COMBOBOX", L"", WS_CHILD | WS_VISIBLE | CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE, 0, 120, 200, 100, parent, (HMENU)8, NULL, NULL);
    ask("cb-addstring", cb, CB_ADDSTRING, 0, big);
    logging = 0;
    ask("cb-getitemdata", cb, CB_GETITEMDATA, 0, 0);
    text("cb-getlbtext", cb, CB_GETLBTEXT);
    ask("cb-getlbtextlen", cb, CB_GETLBTEXTLEN, 0, 0);
    ask("cb-setitemdata ffffffff", cb, CB_SETITEMDATA, 0, (LPARAM)(ULONG_PTR)0xFFFFFFFFu);
    ask("cb-getitemdata ffffffff", cb, CB_GETITEMDATA, 0, 0);
    ask("cb-setitemdata big", cb, CB_SETITEMDATA, 0, big);
    ask("cb-setcursel", cb, CB_SETCURSEL, 0, 0);
    InvalidateRect(cb, NULL, TRUE);
    logging = 1;
    UpdateWindow(cb);
    logging = 0;
    DestroyWindow(parent);
    return 0;
}
