/* What a WS_EX_TRANSPARENT window takes from the visible region of its
 * parent (WS_CLIPCHILDREN) and of its siblings (WS_CLIPSIBLINGS), against a
 * plain one (#2801: Chromium's software compositor draws with GetDC of a
 * WS_CLIPCHILDREN window that a WS_EX_TRANSPARENT child covers).
 *
 * One line per case: `LABEL: ` and the rectangles of the DC's system region
 * (GetRandomRgn, SYSRGN) in the client area of the DC's window.
 *
 * cl /nologo /W3 /MT clip2801.c user32.lib gdi32.lib */
#include <windows.h>
#include <stdio.h>

static HWND top;

static void rects(const char *label, HWND hwnd, HDC dc) {
    HRGN region = CreateRectRgn(0, 0, 0, 0);
    int got = GetRandomRgn(dc, region, SYSRGN);
    POINT origin = {0, 0};
    ClientToScreen(hwnd, &origin);
    OffsetRgn(region, -origin.x, -origin.y);
    static union { RGNDATA data; char room[4096]; } out;
    out.data.rdh.nCount = 0;
    GetRegionData(region, sizeof out, &out.data);
    printf("%s: got=%d", label, got);
    for (DWORD i = 0; i < out.data.rdh.nCount; i++) {
        RECT *r = (RECT *)out.data.Buffer + i;
        printf(" %ld,%ld,%ld,%ld", r->left, r->top, r->right, r->bottom);
    }
    printf("\n");
    DeleteObject(region);
}

static void dc_line(const char *label, HWND hwnd) {
    HDC dc = GetDC(hwnd);
    rects(label, hwnd, dc);
    ReleaseDC(hwnd, dc);
}

static HWND child(HWND parent, DWORD style, DWORD ex, int x, int y, int w, int h) {
    return CreateWindowExW(ex, L"clip2801", L"", WS_CHILD | WS_VISIBLE | style, x, y, w, h, parent, NULL, NULL, NULL);
}

int main(void) {
    WNDCLASSW class = {0};
    class.lpfnWndProc = DefWindowProcW;
    class.lpszClassName = L"clip2801";
    RegisterClassW(&class);
    static const struct { const char *name; DWORD ex; } kinds[] = {{"plain", 0}, {"transparent", WS_EX_TRANSPARENT}};
    for (int kind = 0; kind < 2; kind++) {
        char label[80];
        DWORD ex = kinds[kind].ex;
        top = CreateWindowExW(WS_EX_TOPMOST, L"clip2801", L"", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 200, 100, NULL, NULL, NULL, NULL);
        HWND part = child(top, 0, ex, 20, 10, 50, 40);
        sprintf(label, "%s child, parent", kinds[kind].name);
        dc_line(label, top);
        HDC dc = GetDCEx(top, NULL, DCX_CACHE | DCX_CLIPCHILDREN);
        sprintf(label, "%s child, DCX_CLIPCHILDREN", kinds[kind].name);
        rects(label, top, dc);
        ReleaseDC(top, dc);
        InvalidateRect(top, NULL, FALSE);
        PAINTSTRUCT paint;
        dc = BeginPaint(top, &paint);
        sprintf(label, "%s child, BeginPaint", kinds[kind].name);
        rects(label, top, dc);
        EndPaint(top, &paint);
        /* Does a plain window inside it count for the parent? */
        child(part, 0, 0, 5, 5, 10, 10);
        sprintf(label, "%s child with a plain child, parent", kinds[kind].name);
        dc_line(label, top);
        MoveWindow(part, 0, 0, 200, 100, FALSE);
        sprintf(label, "%s child over all, parent", kinds[kind].name);
        dc_line(label, top);
        DestroyWindow(part);
        /* Siblings. */
        HWND above = child(top, WS_CLIPSIBLINGS, ex, 20, 10, 50, 40);
        HWND below = child(top, WS_CLIPSIBLINGS | WS_CLIPCHILDREN, 0, 0, 0, 100, 60);
        SetWindowPos(above, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        sprintf(label, "%s sibling above, the one below", kinds[kind].name);
        dc_line(label, below);
        /* A window inside the one below: its ancestor's siblings. */
        HWND inner = child(below, WS_CLIPSIBLINGS, 0, 0, 0, 80, 50);
        sprintf(label, "%s sibling above its parent, a child", kinds[kind].name);
        dc_line(label, inner);
        DestroyWindow(top);
    }
    return 0;
}
