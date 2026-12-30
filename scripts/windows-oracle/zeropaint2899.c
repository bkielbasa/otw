// Whether a window with nothing of it to see (no width or height, or wholly
// outside its parent's client area) gets an update region, WM_PAINT,
// WM_ERASEBKGND and WM_NCPAINT (#2899).
//
//   cl /nologo /W3 /MT zeropaint2899.c user32.lib gdi32.lib
#include <windows.h>
#include <richedit.h>
#include <stdio.h>

typedef struct { int paint, erase, nc; } Count;
enum { TOP, P, C, G, S, WINDOWS };
static const char *names[WINDOWS] = { "top", "P", "C", "G", "S" };
static HWND win[WINDOWS];
static Count count[WINDOWS];

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    int i;
    for (i = 0; i < WINDOWS; i++) {
        if (win[i] != h) continue;
        if (m == WM_PAINT) count[i].paint++;
        if (m == WM_ERASEBKGND) count[i].erase++;
        if (m == WM_NCPAINT) count[i].nc++;
    }
    if (m == WM_PAINT) {
        PAINTSTRUCT ps;
        BeginPaint(h, &ps);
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

static void reset(void) { ZeroMemory(count, sizeof count); }

static void updates(const char *when)
{
    int i;
    printf("  %s update:", when);
    for (i = 0; i < WINDOWS; i++) {
        RECT r;
        if (!win[i]) continue;
        if (GetUpdateRect(win[i], &r, FALSE))
            printf(" %s %ld %ld %ld %ld;", names[i], r.left, r.top, r.right, r.bottom);
        else
            printf(" %s none;", names[i]);
    }
    printf("\n");
}

static void counts(const char *when)
{
    int i;
    printf("  %s sent:", when);
    for (i = 0; i < WINDOWS; i++) {
        if (!win[i]) continue;
        printf(" %s paint %d erase %d nc %d;", names[i], count[i].paint, count[i].erase, count[i].nc);
    }
    printf("\n");
}

static HWND make(const char *cls, DWORD style, int x, int y, int cx, int cy, HWND parent)
{
    return CreateWindowExA(0, cls, "", style, x, y, cx, cy, parent, NULL, GetModuleHandleA(NULL), NULL);
}

// top (400x300 at 50,50) > P (at 10,10, pw x ph) > C (x,y,cx,cy)
static void begin(const char *name, DWORD clip, int x, int y, int cx, int cy)
{
    int i;
    for (i = WINDOWS - 1; i >= 0; i--) {
        if (win[i]) DestroyWindow(win[i]);
        win[i] = NULL;
    }
    pump();
    printf("case %s:\n", name);
    win[TOP] = make("zp", WS_OVERLAPPEDWINDOW | WS_VISIBLE | clip, 50, 50, 400, 300, NULL);
    win[P] = make("zp", WS_CHILD | WS_VISIBLE | clip, 10, 10, 20, 20, win[TOP]);
    reset();
    win[C] = make("zp", WS_CHILD | WS_VISIBLE | clip, x, y, cx, cy, win[P]);
    pump();
    counts("made");
}

static void invalidate_and_update(HWND h)
{
    reset();
    InvalidateRect(h, NULL, TRUE);
    updates("invalidated");
    UpdateWindow(h);
    counts("UpdateWindow");
    pump();
    counts("pumped");
}

static void redraw_all(void)
{
    reset();
    RedrawWindow(win[TOP], NULL, NULL, RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN);
    updates("RedrawWindow all");
    pump();
    counts("pumped");
}

static void size(HWND h, int x, int y, int cx, int cy)
{
    SetWindowPos(h, NULL, x, y, cx, cy, SWP_NOZORDER | SWP_NOACTIVATE);
}

static WNDPROC edit_proc;

static LRESULT CALLBACK counting_edit(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (m == WM_PAINT) count[C].paint++;
    if (m == WM_ERASEBKGND) count[C].erase++;
    if (m == WM_NCPAINT) count[C].nc++;
    return CallWindowProcA(edit_proc, h, m, w, l);
}

static void redraw_off_on(HWND h)
{
    SendMessageA(h, WM_SETREDRAW, FALSE, 0);
    SendMessageA(h, WM_SETREDRAW, TRUE, 0);
}

// WM_SETREDRAW with an update pending, for a window of the probe's class
// and for a rich edit.
static void redraw_cases(DWORD clip, int rich)
{
    static const char *steps[] = { "off", "off and on", "moved outside, off and on", "moved outside, off and on, redraw", "off and on, moved outside" };
    int i;
    for (i = 0; i < 5; i++) {
        char name[96];
        RECT r;
        sprintf(name, "%s: invalid, then %s", rich ? "rich edit" : "window", steps[i]);
        begin(name, clip, 5, 5, 10, 10);
        if (rich) {
            DestroyWindow(win[C]);
            win[C] = CreateWindowExW(0, L"RICHEDIT50W", L"", WS_CHILD | WS_VISIBLE | clip | ES_MULTILINE | ES_DISABLENOSCROLL | WS_VSCROLL,
                                     0, 0, 127, 38, win[P], NULL, GetModuleHandleA(NULL), NULL);
            edit_proc = (WNDPROC)SetWindowLongPtrA(win[C], GWLP_WNDPROC, (LONG_PTR)counting_edit);
            pump();
        }
        reset();
        InvalidateRect(win[C], NULL, TRUE);
        if (i == 0) SendMessageA(win[C], WM_SETREDRAW, FALSE, 0);
        if (i == 1) redraw_off_on(win[C]);
        if (i == 2 || i == 3) {
            SetWindowPos(win[C], NULL, 5, 25, 10, 0, SWP_NOZORDER | SWP_NOACTIVATE);
            redraw_off_on(win[C]);
        }
        if (i == 3) RedrawWindow(win[C], NULL, NULL, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
        if (i == 4) {
            redraw_off_on(win[C]);
            SetWindowPos(win[C], NULL, 5, 25, 10, 0, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        updates("then");
        pump();
        counts("pumped");
        GetClientRect(win[C], &r);
        printf("  client %ld %ld visible %d\n", r.right, r.bottom, (GetWindowLongA(win[C], GWL_STYLE) & WS_VISIBLE) != 0);
    }
}

int main(void)
{
    WNDCLASSA wc = { 0 };
    DWORD styles[2] = { 0, WS_CLIPCHILDREN };
    int s;
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "zp";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    setvbuf(stdout, NULL, _IONBF, 0);
    LoadLibraryW(L"msftedit.dll");
    for (s = 0; s < 2; s++) {
        DWORD clip = styles[s];
        printf("style %s\n", clip ? "clipchildren" : "plain");
        redraw_cases(clip, 0);
        redraw_cases(clip, 1);

        begin("no height", clip, 5, 5, 10, 0);
        invalidate_and_update(win[C]);
        redraw_all();

        begin("no width", clip, 5, 5, 0, 10);
        invalidate_and_update(win[C]);
        redraw_all();

        begin("wholly outside the parent", clip, 5, 25, 10, 10);
        invalidate_and_update(win[C]);
        redraw_all();
        reset();
        size(win[P], 10, 10, 50, 50);
        updates("parent grown");
        pump();
        counts("pumped");

        begin("partly outside the parent", clip, 15, 12, 10, 10);
        invalidate_and_update(win[C]);

        begin("inside the parent", clip, 5, 5, 10, 10);
        invalidate_and_update(win[C]);

        begin("invalid, then no height", clip, 5, 5, 10, 10);
        reset();
        InvalidateRect(win[C], NULL, TRUE);
        size(win[C], 5, 5, 10, 0);
        updates("resized");
        pump();
        counts("pumped");

        begin("invalid, then moved outside", clip, 5, 5, 10, 10);
        reset();
        InvalidateRect(win[C], NULL, TRUE);
        size(win[C], 5, 25, 10, 10);
        updates("moved");
        pump();
        counts("pumped");
        reset();
        size(win[C], 5, 5, 10, 10);
        updates("moved back");
        pump();
        counts("pumped");

        begin("invalid, then the parent shrunk past it", clip, 5, 12, 10, 8);
        reset();
        InvalidateRect(win[C], NULL, TRUE);
        size(win[P], 10, 10, 20, 10);
        updates("shrunk");
        pump();
        counts("pumped");

        begin("grandchild of a window outside", clip, 5, 25, 10, 10);
        reset();
        win[G] = make("zp", WS_CHILD | WS_VISIBLE, 0, 0, 5, 5, win[C]);
        pump();
        counts("grandchild made");
        invalidate_and_update(win[G]);

        begin("internal paint with no height", clip, 5, 5, 10, 0);
        reset();
        RedrawWindow(win[C], NULL, NULL, RDW_INTERNALPAINT);
        pump();
        counts("RDW_INTERNALPAINT");

        begin("internal paint outside", clip, 5, 25, 10, 10);
        reset();
        RedrawWindow(win[C], NULL, NULL, RDW_INTERNALPAINT);
        pump();
        counts("RDW_INTERNALPAINT");

        begin("bordered child with no client", clip | WS_BORDER, 5, 5, 10, 2);
        invalidate_and_update(win[C]);

        begin("covered by a sibling", clip, 5, 5, 10, 10);
        win[S] = make("zp", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS, 0, 0, 20, 20, win[P]);
        SetWindowPos(win[S], HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        SetWindowLongA(win[C], GWL_STYLE, GetWindowLongA(win[C], GWL_STYLE) | WS_CLIPSIBLINGS);
        SetWindowPos(win[C], NULL, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
        pump();
        invalidate_and_update(win[C]);

        begin("top with no client height", clip, 5, 5, 10, 10);
        reset();
        size(win[TOP], 50, 50, 400, 10);
        pump();
        InvalidateRect(win[TOP], NULL, TRUE);
        updates("invalidated");
        pump();
        counts("pumped");
    }
    return 0;
}
