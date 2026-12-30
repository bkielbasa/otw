// Whether a window's pending background erase outlives the update region it
// came with: WM_SETREDRAW, ValidateRect and InvalidateRect without erase
// after it, and what is on the screen then (#3004).
//
// Then WM_GETDLGCODE of a command link and what Enter does on one.
//
//   cl /nologo /W3 /MT eraseflag3004.c user32.lib gdi32.lib comctl32.lib
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static HWND top, child;
static int paints, erases, said;

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (h == top && m == WM_ERASEBKGND) erases++;
    if (m == WM_PAINT) {
        PAINTSTRUCT ps;
        BeginPaint(h, &ps);
        if (h == top) { paints++; said = ps.fErase; }
        if (h == child) FillRect(ps.hdc, &ps.rcPaint, GetStockObject(BLACK_BRUSH));
        EndPaint(h, &ps);
        return 0;
    }
    return DefWindowProcA(h, m, w, l);
}

static void pump(void)
{
    MSG msg;
    int round, n = 0;
    for (round = 0; round < 3; round++) {
        while (n < 500 && PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
            DispatchMessageA(&msg);
            n++;
        }
        Sleep(20);
    }
}

static void off(void) { SendMessageA(top, WM_SETREDRAW, FALSE, 0); }
static void on(void) { SendMessageA(top, WM_SETREDRAW, TRUE, 0); }

static void step(char c)
{
    switch (c) {
    case 'E': InvalidateRect(top, NULL, TRUE); break;
    case 'I': InvalidateRect(top, NULL, FALSE); break;
    case 'V': ValidateRect(top, NULL); break;
    case '0': off(); break;
    case '1': on(); break;
    case 'D': DestroyWindow(child); child = NULL; break;
    case 'H': ShowWindow(child, SW_HIDE); break;
    case 'P': pump(); break;
    case 'N': RedrawWindow(top, NULL, NULL, RDW_VALIDATE | RDW_NOERASE); break;
    }
}

static int command;

static INT_PTR CALLBACK dialog_proc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (m == WM_COMMAND && HIWORD(w) == 0) command = LOWORD(w);
    return FALSE;
}

// Each kind of button of common controls 6: its WM_GETDLGCODE, and the
// WM_COMMAND a dialog gets for Enter with it focused (id 77; a default
// button with id 78 beside it).
static void buttons(void)
{
    static const struct { const char *name; DWORD style; const WCHAR *cls; } kinds[] = {
        { "push", BS_PUSHBUTTON, L"BUTTON" }, { "defpush", BS_DEFPUSHBUTTON, L"BUTTON" },
        { "split", 0xC, L"BUTTON" }, { "defsplit", 0xD, L"BUTTON" },
        { "commandlink", 0xE, L"BUTTON" }, { "defcommandlink", 0xF, L"BUTTON" },
        { "tree", 0, L"SysTreeView32" }, { "tree with check boxes", TVS_CHECKBOXES, L"SysTreeView32" },
        { "list", LVS_REPORT, L"SysListView32" },
    };
    struct { DLGTEMPLATE t; WORD menu, cls, title; } box = { { WS_POPUP | WS_VISIBLE, 0, 0, 10, 10, 200, 100 } };
    int i;
    for (i = 0; i < (int)(sizeof kinds / sizeof kinds[0]); i++) {
        HWND d = CreateDialogIndirectParamA(GetModuleHandleA(NULL), &box.t, NULL, dialog_proc, 0);
        HWND b = CreateWindowExW(0, kinds[i].cls, L"one",WS_CHILD | WS_VISIBLE | WS_TABSTOP | kinds[i].style, 0, 0, 100, 40, d, (HMENU)77, NULL, NULL);
        MSG msg = { 0 };
        long code = (long)SendMessageW(b, WM_GETDLGCODE, 0, 0);
        CreateWindowExW(0, L"BUTTON", L"two", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON, 0, 50, 100, 40, d, (HMENU)78, NULL, NULL);
        SendMessageW(d, DM_SETDEFID, 78, 0);
        SetActiveWindow(d);
        SetFocus(b);
        command = 0;
        msg.hwnd = b;
        msg.message = WM_KEYDOWN;
        msg.wParam = VK_RETURN;
        msg.lParam = 0x1C0001;
        IsDialogMessageW(d, &msg);
        printf("button %s: dlgcode %#lx focused %d enter %d\n", kinds[i].name, code, GetFocus() == b, command);
        DestroyWindow(d);
    }
}

int main(void)
{
    // Each letter one step; then the messages are pumped.
    static const char *cases[] = {
        "I", "E", "EI", "EV", "EVI", "EN", "ENI",
        "E0", "E01", "E01I", "E0P1I", "0E1I", "01I",
        "D", "DI", "D01", "D01I", "D0P1I", "0D1", "0D1I", "DVI",
        "H", "H01I", "0H1I",
    };
    WNDCLASSA wc = { 0 };
    int i;
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "ef";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    RegisterClassA(&wc);
    setvbuf(stdout, NULL, _IONBF, 0);
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        const char *c;
        HDC dc;
        COLORREF pixel;
        RECT r;
        BOOL pending;
        top = CreateWindowExA(WS_EX_TOPMOST, "ef", "", WS_POPUP | WS_VISIBLE, 50, 50, 200, 100, NULL, NULL, wc.hInstance, NULL);
        child = CreateWindowExA(0, "ef", "", WS_CHILD | WS_VISIBLE, 0, 0, 150, 80, top, NULL, wc.hInstance, NULL);
        pump();
        paints = erases = 0;
        said = -1;
        for (c = cases[i]; *c; c++) step(*c);
        pending = GetUpdateRect(top, &r, FALSE);
        if (!pending) SetRectEmpty(&r);
        printf("%s: update %ld %ld %ld %ld;", cases[i], r.left, r.top, r.right, r.bottom);
        pump();
        dc = GetDC(NULL);
        pixel = GetPixel(dc, 60, 60);
        ReleaseDC(NULL, dc);
        printf(" paint %d erase %d fErase %d pixel %06lx\n", paints, erases, said, (unsigned long)pixel);
        DestroyWindow(top);
        top = child = NULL;
        pump();
    }
    InitCommonControls();
    buttons();
    return 0;
}
