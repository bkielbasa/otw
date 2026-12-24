/* Where SetParent puts a window in its new parent's Z order, and which DC
 * an owner-drawn list box gives WM_DRAWITEM when it is sent WM_PAINT with
 * a DC (#1957). Total Commander (Lazarus) makes each control a child of
 * the main window, then calls SetParent with that same parent; its file
 * lists, made after the panels that lie under them, must show above them.
 *
 * - order-*: the children of a window from the top (GW_CHILD, then
 *   GW_HWNDNEXT) after each step; the children are named by letter.
 * - paint-*: an LBS_OWNERDRAWFIXED list sent WM_PAINT with a memory DC:
 *   whether WM_DRAWITEM's hDC is that DC, and GetClipBox of the DC it is
 *   given, with and without a clip region selected in the memory DC.
 *
 * cl /nologo /W3 /MT zorder1957.c user32.lib gdi32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

static HWND named[8];
static HDC given_dc;
static int logging;

static char name_of(HWND h) {
    for (int i = 0; i < 8; i++) {
        if (named[i] == h) return (char)('A' + i);
    }
    return '?';
}

static void order(const char *what, HWND parent) {
    printf("order-%s:", what);
    for (HWND h = GetWindow(parent, GW_CHILD); h; h = GetWindow(h, GW_HWNDNEXT)) printf(" %c", name_of(h));
    printf("\n");
}

static LRESULT CALLBACK parent_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DRAWITEM && logging) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        RECT box;
        int kind = GetClipBox(d->hDC, &box);
        printf("paint-item item=%d same-dc=%d clip-kind=%d clip=(%ld,%ld,%ld,%ld) rect=(%ld,%ld,%ld,%ld)\n", (int)d->itemID,
            d->hDC == given_dc, kind, box.left, box.top, box.right, box.bottom, d->rcItem.left, d->rcItem.top, d->rcItem.right,
            d->rcItem.bottom);
        return TRUE;
    }
    if (msg == WM_MEASUREITEM) {
        ((MEASUREITEMSTRUCT *)lp)->itemHeight = 16;
        return TRUE;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static HWND child(HWND parent, int x, int y, int w, int h, DWORD style) {
    return CreateWindowExW(0, L"Z1957", L"", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style, x, y, w, h, parent, NULL,
        GetModuleHandleW(NULL), NULL);
}

static void dc_paint(HWND list, int clipped) {
    HDC screen = GetDC(list);
    HDC mem = CreateCompatibleDC(screen);
    HBITMAP bitmap = CreateCompatibleBitmap(screen, 200, 100);
    HGDIOBJ old = SelectObject(mem, bitmap);
    if (clipped) {
        HRGN rgn = CreateRectRgn(0, 0, 200, 20);
        SelectClipRgn(mem, rgn);
        DeleteObject(rgn);
    }
    given_dc = mem;
    printf("paint-clipped=%d\n", clipped);
    logging = 1;
    SendMessageW(list, WM_PAINT, (WPARAM)mem, 0);
    logging = 0;
    SelectObject(mem, old);
    DeleteObject(bitmap);
    DeleteDC(mem);
    ReleaseDC(list, screen);
}

int main(void) {
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"Z1957";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);
    HWND top = CreateWindowExW(0, L"Z1957", L"z1957", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE, 50, 50, 500, 400, NULL,
        NULL, wc.hInstance, NULL);
    HWND other = CreateWindowExW(0, L"Z1957", L"other", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 600, 50, 300, 300, NULL, NULL, wc.hInstance,
        NULL);
    named[0] = child(top, 0, 0, 200, 200, 0);
    order("created-a", top);
    named[1] = child(top, 10, 10, 50, 50, 0);
    named[2] = child(top, 20, 20, 50, 50, 0);
    order("created-abc", top);
    HWND was = SetParent(named[1], top);
    printf("setparent-same-result=%d\n", was == top);
    order("setparent-b-same", top);
    SetParent(named[0], top);
    order("setparent-a-same", top);
    ShowWindow(named[2], SW_HIDE);
    SetParent(named[2], top);
    order("setparent-c-hidden-same", top);
    ShowWindow(named[2], SW_SHOW);
    named[3] = child(other, 0, 0, 30, 30, 0);
    named[4] = child(other, 0, 0, 30, 30, 0);
    order("other-created-de", other);
    SetParent(named[4], top);
    order("setparent-e-moved", top);
    order("setparent-e-moved-other", other);
    SetParent(named[3], top);
    order("setparent-d-moved", top);
    /* A child of the top window made without a parent's SetParent: a
     * hidden child, made visible by SetWindowPos without SWP_NOZORDER. */
    named[5] = CreateWindowExW(0, L"Z1957", L"", WS_CHILD | WS_CLIPSIBLINGS, 0, 0, 10, 10, top, NULL, wc.hInstance, NULL);
    order("created-f-hidden", top);
    SetWindowPos(named[5], NULL, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    order("shown-f-nozorder", top);

    /* Total Commander's case: a panel, then a list over it, both made
     * children of the top window, then SetParent(list, top). */
    named[6] = child(top, 0, 250, 300, 120, 0);
    named[7] = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | LBS_OWNERDRAWFIXED | LBS_NOINTEGRALHEIGHT,
        5, 260, 200, 100, top, (HMENU)7, wc.hInstance, NULL);
    order("created-panel-list", top);
    SetParent(named[7], top);
    order("setparent-list-same", top);
    SendMessageW(named[7], LB_ADDSTRING, 0, 1);
    SendMessageW(named[7], LB_ADDSTRING, 0, 2);
    UpdateWindow(top);
    dc_paint(named[7], 0);
    dc_paint(named[7], 1);
    DestroyWindow(other);
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
