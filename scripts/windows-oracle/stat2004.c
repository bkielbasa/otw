/* How a text static of each kind lays out a text with line breaks and a
 * line longer than the control (#2004: 7-Zip's Copy dialog shows its
 * "Folders: 1 ... \nFiles: 2 ...\nSize: ..." summary in an LTEXT with
 * SS_NOPREFIX | SS_LEFTNOWORDWRAP, its lines parted by LF alone). For
 * SS_LEFT, SS_CENTER, SS_RIGHT, SS_SIMPLE and SS_LEFTNOWORDWRAP, with LF
 * and with CR LF, the static (300 x 120, DEFAULT_GUI_FONT, white
 * background through WM_CTLCOLORSTATIC) is painted and the rows that have
 * ink are printed as runs (top..bottom), each with its leftmost and
 * rightmost inked column.
 *
 *   cl /nologo /W3 stat2004.c user32.lib gdi32.lib
 *   stat2004.exe > stat2004.txt
 *
 * With /DV6, comctl32 version 6 (a manifest dependency, as 7-Zip has).
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#ifdef V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HBRUSH white;

static LRESULT CALLBACK parent_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_CTLCOLORSTATIC) {
        SetBkColor((HDC)wparam, RGB(255, 255, 255));
        SetTextColor((HDC)wparam, RGB(0, 0, 0));
        return (LRESULT)white;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static void runs(HWND st) {
    HDC dc = GetDC(st);
    RECT r;
    GetClientRect(st, &r);
    int top = -1, left = 10000, right = -1;
    for (int y = 0; y <= r.bottom; y++) {
        int l = 10000, rt = -1;
        for (int x = 0; y < r.bottom && x < r.right; x++) {
            COLORREF c = GetPixel(dc, x, y);
            if (GetRValue(c) + GetGValue(c) + GetBValue(c) < 384) {
                if (x < l) l = x;
                rt = x;
            }
        }
        if (rt >= 0) {
            if (top < 0) top = y;
            if (l < left) left = l;
            if (rt > right) right = rt;
        } else if (top >= 0) {
            printf("    rows %d..%d columns %d..%d\n", top, y - 1, left, right);
            top = -1, left = 10000, right = -1;
        }
    }
    ReleaseDC(st, dc);
}

int main(void) {
    static const struct { DWORD style; const char *name; } kinds[] = {
        {SS_LEFT, "SS_LEFT"}, {SS_CENTER, "SS_CENTER"}, {SS_RIGHT, "SS_RIGHT"}, {SS_SIMPLE, "SS_SIMPLE"}, {SS_LEFTNOWORDWRAP, "SS_LEFTNOWORDWRAP"},
    };
    static const struct { const wchar_t *text; const char *name; } texts[] = {
        {L"Folders: 1\nFiles: 2\nSize: 93 905 bytes", "LF"},
        {L"Folders: 1\r\nFiles: 2\r\nSize: 93 905 bytes", "CR LF"},
        {L"A long first line that goes on and on past the right edge of the control\nshort", "long, LF"},
        {L"Tab\there\nnext", "tab, LF"},
    };
    white = CreateSolidBrush(RGB(255, 255, 255));
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.hbrBackground = white;
    wc.lpszClassName = L"stat2004";
    RegisterClassW(&wc);
    HWND parent = CreateWindowW(L"stat2004", L"stat2004", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 400, 300, NULL, NULL, wc.hInstance, NULL);
    for (int t = 0; t < (int)(sizeof texts / sizeof texts[0]); t++) {
        for (int k = 0; k < (int)(sizeof kinds / sizeof kinds[0]); k++) {
            for (int noprefix = 0; noprefix < 2; noprefix++) {
                HWND st = CreateWindowW(L"STATIC", texts[t].text, WS_CHILD | WS_VISIBLE | kinds[k].style | (noprefix ? SS_NOPREFIX : 0), 10, 10, 300, 120, parent, (HMENU)1, wc.hInstance, NULL);
                SendMessageW(st, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), 0);
                InvalidateRect(st, NULL, TRUE);
                UpdateWindow(st);
                printf("%s, %s%s:\n", texts[t].name, kinds[k].name, noprefix ? " | SS_NOPREFIX" : "");
                runs(st);
                DestroyWindow(st);
            }
        }
    }
    DestroyWindow(parent);
    return 0;
}
