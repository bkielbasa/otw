/* Client area, WM_NCCALCSIZE, WM_SIZE, WM_MOVE, GetWindowInfo, DC clip box
 * and update region of RICHEDIT50W (and plain/edit/other rich edit classes)
 * when sized smaller than its frame or smaller than a subclass's 2-pixel
 * themed border inset (wxMaxima / wxWidgets wxBORDER_THEME, #2951).
 *
 *   cl /nologo /W3 /MT riched2951.c user32.lib gdi32.lib uxtheme.lib
 */
#include <windows.h>
#include <richedit.h>
#include <uxtheme.h>
#include <stdio.h>

#ifndef ES_SUNKEN
#define ES_SUNKEN 0x00004000
#endif

#ifdef V6
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

typedef struct {
    int nccalc, nccalc_w;
    RECT nc_in, nc_def, nc_out;
    int wpchanged;
    UINT wp_flags;
    int sized;
    WPARAM sz_w;
    LPARAM sz_l;
    int moved;
    LPARAM mv_l;
    int paint, erase, nc;
} Trace;

static Trace tr;
static WNDPROC orig_proc;
static int inset_px;

static void clear_trace(void) { ZeroMemory(&tr, sizeof tr); }

static void pump(void) {
    MSG msg;
    int round, n = 0;
    for (round = 0; round < 2; round++) {
        while (n < 500 && PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
            DispatchMessageW(&msg);
            n++;
        }
        Sleep(10);
    }
}

static LRESULT CALLBACK plain_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_PAINT) {
        PAINTSTRUCT ps;
        BeginPaint(h, &ps);
        EndPaint(h, &ps);
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

static LRESULT record_and_call(WNDPROC base, HWND h, UINT m, WPARAM w, LPARAM l) {
    LRESULT res;
    if (m == WM_NCCALCSIZE) {
        RECT *r = w ? &((NCCALCSIZE_PARAMS *)l)->rgrc[0] : (RECT *)l;
        tr.nccalc++;
        tr.nccalc_w = (int)w;
        tr.nc_in = *r;
        res = base ? CallWindowProcW(base, h, m, w, l) : DefWindowProcW(h, m, w, l);
        tr.nc_def = *r;
        if (inset_px)
            InflateRect(r, -inset_px, -inset_px);
        tr.nc_out = *r;
        return res;
    }
    if (m == WM_WINDOWPOSCHANGED) {
        tr.wpchanged++;
        tr.wp_flags = ((WINDOWPOS *)l)->flags;
    }
    if (m == WM_SIZE) {
        tr.sized++;
        tr.sz_w = w;
        tr.sz_l = l;
    }
    if (m == WM_MOVE) {
        tr.moved++;
        tr.mv_l = l;
    }
    if (m == WM_PAINT) tr.paint++;
    if (m == WM_ERASEBKGND) tr.erase++;
    if (m == WM_NCPAINT) tr.nc++;
    if (base)
        return CallWindowProcW(base, h, m, w, l);
    if (m == WM_PAINT) {
        PAINTSTRUCT ps;
        BeginPaint(h, &ps);
        EndPaint(h, &ps);
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

static LRESULT CALLBACK sub_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    return record_and_call(orig_proc, h, m, w, l);
}

static LRESULT CALLBACK inset_class_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    return record_and_call(NULL, h, m, w, l);
}

static void describe_geom(const char *tag, HWND h) {
    RECT wr = {0}, cr = {-99, -99, -99, -99}, clip = {0};
    POINT pt = {0, 0};
    WINDOWINFO wi = {sizeof wi};
    SCROLLBARINFO sb = {sizeof sb};
    BOOL ok_cr, ok_pt, ok_wi, ok_sb;
    HDC dc;
    int clip_kind;

    GetWindowRect(h, &wr);
    ok_cr = GetClientRect(h, &cr);
    ok_pt = ClientToScreen(h, &pt);
    ok_wi = GetWindowInfo(h, &wi);
    ok_sb = GetScrollBarInfo(h, (LONG)0xFFFFFFFB, &sb);
    dc = GetDC(h);
    clip_kind = GetClipBox(dc, &clip);
    ReleaseDC(h, dc);

    printf("  %s: win %ldx%ld style %08lx ex %08lx | cr(%d)=%ld,%ld,%ld,%ld | org(%d)=%ld,%ld | wi(%d)=%ld,%ld-%ld,%ld b=%u,%u | clip(%d)=%ld,%ld-%ld,%ld",
           tag, wr.right - wr.left, wr.bottom - wr.top,
           (unsigned long)GetWindowLongW(h, GWL_STYLE),
           (unsigned long)GetWindowLongW(h, GWL_EXSTYLE),
           ok_cr, cr.left, cr.top, cr.right, cr.bottom,
           ok_pt, pt.x - wr.left, pt.y - wr.top,
           ok_wi, wi.rcClient.left - wr.left, wi.rcClient.top - wr.top,
           wi.rcClient.right - wr.left, wi.rcClient.bottom - wr.top,
           wi.cxWindowBorders, wi.cyWindowBorders,
           clip_kind, clip.left, clip.top, clip.right, clip.bottom);
    if (ok_sb) {
        printf(" | vsb st=%lx %ld,%ld-%ld,%ld",
               (unsigned long)sb.rgstate[0],
               sb.rcScrollBar.left - wr.left, sb.rcScrollBar.top - wr.top,
               sb.rcScrollBar.right - wr.left, sb.rcScrollBar.bottom - wr.top);
    } else {
        printf(" | vsb=0");
    }
    printf("\n");
}

static void describe_trace(void) {
    printf("    trace: nccalc=%d(w=%d in=%ld,%ld-%ld,%ld def=%ld,%ld-%ld,%ld out=%ld,%ld-%ld,%ld) wpc=%d(%04x) sz=%d(%d,%d raw=%08lx) mv=%d(%d,%d)\n",
           tr.nccalc, tr.nccalc_w,
           tr.nc_in.left, tr.nc_in.top, tr.nc_in.right, tr.nc_in.bottom,
           tr.nc_def.left, tr.nc_def.top, tr.nc_def.right, tr.nc_def.bottom,
           tr.nc_out.left, tr.nc_out.top, tr.nc_out.right, tr.nc_out.bottom,
           tr.wpchanged, tr.wp_flags,
           tr.sized, (int)(short)LOWORD(tr.sz_l), (int)(short)HIWORD(tr.sz_l), (unsigned long)tr.sz_l,
           tr.moved, (int)(short)LOWORD(tr.mv_l), (int)(short)HIWORD(tr.mv_l));
}

static void part_plain(HWND top) {
    static const WCHAR *const classes[] = {
        L"zp", L"Edit", L"RICHEDIT", L"RichEdit20A", L"RichEdit20W", L"RICHEDIT50W"
    };
    static const struct { const char *name; DWORD style, ex; } styles[] = {
        {"vscroll+disablenoscroll", ES_MULTILINE | ES_DISABLENOSCROLL | WS_VSCROLL, 0},
        {"wxmaxima", WS_CLIPCHILDREN | ES_MULTILINE | ES_WANTRETURN | WS_VSCROLL | ES_AUTOVSCROLL | ES_DISABLENOSCROLL | ES_READONLY | WS_TABSTOP, 0},
        {"ws_border", ES_MULTILINE | ES_DISABLENOSCROLL | WS_VSCROLL | WS_BORDER, 0},
        {"es_sunken", ES_MULTILINE | ES_DISABLENOSCROLL | WS_VSCROLL | ES_SUNKEN, 0},
        {"clientedge", ES_MULTILINE | ES_DISABLENOSCROLL | WS_VSCROLL, WS_EX_CLIENTEDGE},
    };
    static const int sizes[][2] = {
        {127, 38}, {30, 4}, {30, 0}, {17, 10}, {17, 0}, {10, 10}, {10, 4}, {10, 2}, {10, 0}, {2, 10}, {0, 0}
    };
    HWND panel = CreateWindowExW(0, L"zp", L"", WS_CHILD | WS_VISIBLE, 10, 10, 20, 20, top, NULL, GetModuleHandleW(NULL), NULL);
    int c, s, k;

    printf("== plain classes\n");
    for (c = 0; c < (int)(sizeof classes / sizeof *classes); c++) {
        for (s = 0; s < (int)(sizeof styles / sizeof *styles); s++) {
            HWND h = CreateWindowExW(styles[s].ex, classes[c], L"",
                                     WS_CHILD | WS_VISIBLE | styles[s].style,
                                     0, 0, 127, 38, panel, NULL, GetModuleHandleW(NULL), NULL);
            printf("class %ls [%s]: hwnd=%d\n", classes[c], styles[s].name, h != NULL);
            if (!h) continue;
            pump();
            for (k = 0; k < (int)(sizeof sizes / sizeof *sizes); k++) {
                char tag[32];
                sprintf(tag, "%dx%d", sizes[k][0], sizes[k][1]);
                SetWindowPos(h, NULL, 5, 25, sizes[k][0], sizes[k][1], SWP_NOZORDER | SWP_NOACTIVATE);
                describe_geom(tag, h);
            }
            DestroyWindow(h);
        }
    }
    DestroyWindow(panel);
}

static void part_wx_subclass(HWND top) {
    static const WCHAR *const classes[] = { L"zp", L"RICHEDIT50W" };
    static const int sizes[][2] = {
        {127, 38},
        {30, 10}, {30, 5}, {30, 4}, {30, 3}, {30, 2}, {30, 1}, {30, 0},
        {10, 10}, {10, 5}, {10, 4}, {10, 3}, {10, 2}, {10, 1}, {10, 0},
        {5, 10}, {4, 10}, {3, 10}, {2, 10}, {1, 10}, {0, 10},
        {5, 5}, {4, 4}, {3, 3}, {2, 2}, {1, 1}, {0, 0}
    };
    int c, p_small, k;

    printf("== subclassed InflateRect(-2,-2) in WM_NCCALCSIZE\n");
    inset_px = 2;
    for (p_small = 0; p_small < 2; p_small++) {
        int pw = p_small ? 20 : 200;
        HWND panel = CreateWindowExW(0, L"zp", L"", WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
                                     10, 10, pw, pw, top, NULL, GetModuleHandleW(NULL), NULL);
        for (c = 0; c < 2; c++) {
            DWORD st = WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN;
            HWND h;
            if (c == 1)
                st |= ES_MULTILINE | ES_WANTRETURN | WS_VSCROLL | ES_AUTOVSCROLL | ES_DISABLENOSCROLL | ES_READONLY | WS_TABSTOP;
            h = CreateWindowExW(0, classes[c], L"", st, 0, 0, 1, 1, panel, NULL, GetModuleHandleW(NULL), NULL);
            orig_proc = (WNDPROC)SetWindowLongPtrW(h, GWLP_WNDPROC, (LONG_PTR)sub_proc);
            pump();
            printf("panel %dx%d class %ls:\n", pw, pw, classes[c]);
            for (k = 0; k < (int)(sizeof sizes / sizeof *sizes); k++) {
                char tag[48];
                RECT ur = {0};
                BOOL has_ur;
                int x = p_small && sizes[k][0] <= 10 ? 5 : 2;
                int y = p_small && sizes[k][1] == 0 ? 25 : 2;
                clear_trace();
                SetWindowPos(h, NULL, x, y, sizes[k][0], sizes[k][1], SWP_NOZORDER | SWP_NOACTIVATE);
                sprintf(tag, "at %d,%d %dx%d", x, y, sizes[k][0], sizes[k][1]);
                describe_geom(tag, h);
                describe_trace();
                clear_trace();
                InvalidateRect(h, NULL, TRUE);
                has_ur = GetUpdateRect(h, &ur, FALSE);
                pump();
                printf("    inv: ur(%d)=%ld,%ld-%ld,%ld paint=%d erase=%d nc=%d\n",
                       has_ur, ur.left, ur.top, ur.right, ur.bottom, tr.paint, tr.erase, tr.nc);
            }
            DestroyWindow(h);
        }
        DestroyWindow(panel);
    }
    inset_px = 0;
}

static void part_created_and_top(HWND top) {
    static const int sizes[][2] = {
        {10, 10}, {10, 5}, {10, 4}, {10, 3}, {10, 2}, {10, 1}, {10, 0},
        {3, 10}, {2, 10}, {1, 10}, {0, 10}, {3, 3}, {2, 2}, {1, 1}, {0, 0}
    };
    HWND panel = CreateWindowExW(0, L"zp", L"", WS_CHILD | WS_VISIBLE, 10, 10, 200, 200, top, NULL, GetModuleHandleW(NULL), NULL);
    int k;

    printf("== created directly with inset=2 (child and popup)\n");
    inset_px = 2;
    for (k = 0; k < (int)(sizeof sizes / sizeof *sizes); k++) {
        char tag[32];
        HWND h;
        clear_trace();
        h = CreateWindowExW(0, L"zpinset", L"", WS_CHILD | WS_VISIBLE,
                            5, 5, sizes[k][0], sizes[k][1], panel, NULL, GetModuleHandleW(NULL), NULL);
        sprintf(tag, "child %dx%d", sizes[k][0], sizes[k][1]);
        describe_geom(tag, h);
        describe_trace();
        DestroyWindow(h);
    }
    for (k = 0; k < (int)(sizeof sizes / sizeof *sizes); k++) {
        char tag[32];
        HWND h;
        clear_trace();
        h = CreateWindowExW(0, L"zpinset", L"", WS_POPUP | WS_VISIBLE,
                            60, 60, sizes[k][0], sizes[k][1], NULL, NULL, GetModuleHandleW(NULL), NULL);
        sprintf(tag, "popup %dx%d", sizes[k][0], sizes[k][1]);
        describe_geom(tag, h);
        describe_trace();
        DestroyWindow(h);
    }
    inset_px = 0;
    DestroyWindow(panel);
}

static void part_theme(HWND top) {
    static const RECT rects[] = {
        {0, 0, 100, 40}, {5, 25, 15, 25}, {5, 25, 7, 27}, {5, 25, 6, 26}, {5, 25, 5, 25}
    };
    HTHEME th = OpenThemeData(top, L"EDIT");
    HDC dc = GetDC(top);
    int st, i;

    printf("== uxtheme EDIT EP_EDITTEXT content rect (theme=%d active=%d app=%d)\n",
           th != NULL, IsThemeActive(), IsAppThemed());
    if (th) {
        for (st = 1; st <= 4; st += 3) {
            for (i = 0; i < (int)(sizeof rects / sizeof *rects); i++) {
                RECT out = {-9, -9, -9, -9};
                HRESULT hr = GetThemeBackgroundContentRect(th, dc, 1, st, &rects[i], &out);
                printf("  state %d in=%ld,%ld-%ld,%ld -> hr=%08lx out=%ld,%ld-%ld,%ld\n",
                       st, rects[i].left, rects[i].top, rects[i].right, rects[i].bottom,
                       (unsigned long)hr, out.left, out.top, out.right, out.bottom);
            }
        }
        CloseThemeData(th);
    }
    ReleaseDC(top, dc);
}

int main(void) {
    WNDCLASSW wc = {0};
    HWND top;

    setvbuf(stdout, NULL, _IONBF, 0);
    LoadLibraryW(L"riched32.dll");
    LoadLibraryW(L"riched20.dll");
    LoadLibraryW(L"msftedit.dll");

    wc.lpfnWndProc = plain_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"zp";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);

    wc.lpfnWndProc = inset_class_proc;
    wc.lpszClassName = L"zpinset";
    RegisterClassW(&wc);

    printf("ptr=%d\n", (int)sizeof(void *));
    top = CreateWindowExW(0, L"zp", L"", WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                          50, 50, 400, 300, NULL, NULL, GetModuleHandleW(NULL), NULL);
    pump();

    part_plain(top);
    part_wx_subclass(top);
    part_created_and_top(top);
    part_theme(top);

    DestroyWindow(top);
    return 0;
}
