/* marq2833.c: progress bar marquee (PBS_MARQUEE, PBM_SETMARQUEE) in
 * common controls 5 and 6 (themed and unthemed, horizontal and vertical,
 * plain and PBS_SMOOTH, PBST_NORMAL/ERROR/PAUSED, and CLSID_ProgressDialog).
 *
 * Built twice:
 *   cl /nologo /W3 /MT marq2833.c
 *   cl /nologo /W3 /MT /DV6 marq2833.c
 */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <mmsystem.h>
#include <stdio.h>
#include <string.h>

#ifdef V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#define VERSION "v6"
#else
#define VERSION "v5"
#endif

#pragma comment(lib, "comctl32.lib")
#pragma comment(lib, "uxtheme.lib")
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "winmm.lib")

#ifndef PBS_MARQUEE
#define PBS_MARQUEE 0x08
#endif
#ifndef PBM_SETMARQUEE
#define PBM_SETMARQUEE (WM_USER + 10)
#endif
#ifndef PBM_SETSTATE
#define PBM_SETSTATE (WM_USER + 16)
#endif
#ifndef PBM_GETSTATE
#define PBM_GETSTATE (WM_USER + 17)
#endif
#ifndef SPI_GETCLIENTAREAANIMATION
#define SPI_GETCLIENTAREAANIMATION 0x1042
#define SPI_SETCLIENTAREAANIMATION 0x1043
#endif

typedef struct {
    DWORD cbSize;
    DWORD dwMajorVersion;
    DWORD dwMinorVersion;
    DWORD dwBuildNumber;
    DWORD dwPlatformID;
} DLLVER;
typedef HRESULT (CALLBACK *PFNDLLGETVERSION)(DLLVER *);

static HWND g_parent;
static LARGE_INTEGER g_qpc_freq;

/* Subclass + PeekMessage timer watcher */
static WNDPROC g_orig_proc;
static HWND g_watch;
static int g_wndproc_timers;
static WPARAM g_wndproc_last_id;
static LPARAM g_wndproc_last_lp;

static int g_peek_timers;
static WPARAM g_peek_first_id;
static LPARAM g_peek_first_lp;
static double g_peek_deltas_ms[64];
static int g_peek_delta_n;
static LARGE_INTEGER g_peek_prev_qpc;

static void reset_watch(HWND hwnd) {
    g_watch = hwnd;
    g_wndproc_timers = 0;
    g_wndproc_last_id = 0;
    g_wndproc_last_lp = 0;
    g_peek_timers = 0;
    g_peek_first_id = 0;
    g_peek_first_lp = 0;
    g_peek_delta_n = 0;
    g_peek_prev_qpc.QuadPart = 0;
}

static LRESULT CALLBACK sub_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (hwnd == g_watch && msg == WM_TIMER) {
        g_wndproc_timers++;
        g_wndproc_last_id = wp;
        g_wndproc_last_lp = lp;
    }
    return CallWindowProcW(g_orig_proc, hwnd, msg, wp, lp);
}

static HWND make_bar(DWORD style, int w, int h, int untheme) {
    HWND bar = CreateWindowExW(0, PROGRESS_CLASSW, NULL,
        WS_CHILD | WS_VISIBLE | style, 10, 10, w, h,
        g_parent, (HMENU)100, GetModuleHandleW(NULL), NULL);
    if (untheme && bar) {
        SetWindowTheme(bar, L"", L"");
    }
    return bar;
}

static HWND make_watched_bar(DWORD style, int w, int h, int untheme) {
    HWND bar = make_bar(style, w, h, untheme);
    reset_watch(bar);
    g_orig_proc = (WNDPROC)SetWindowLongPtrW(bar, GWLP_WNDPROC, (LONG_PTR)sub_proc);
    return bar;
}

static void pump_now(void) {
    MSG m;
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
        if (m.hwnd == g_watch && m.message == WM_TIMER) {
            LARGE_INTEGER now;
            QueryPerformanceCounter(&now);
            if (g_peek_timers == 0) {
                g_peek_first_id = m.wParam;
                g_peek_first_lp = m.lParam;
            } else if (g_peek_delta_n < 64) {
                g_peek_deltas_ms[g_peek_delta_n++] =
                    (double)(now.QuadPart - g_peek_prev_qpc.QuadPart) * 1000.0 / (double)g_qpc_freq.QuadPart;
            }
            g_peek_prev_qpc = now;
            g_peek_timers++;
        }
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
}

static void pump_for_ms(DWORD ms) {
    LARGE_INTEGER start, now;
    QueryPerformanceCounter(&start);
    for (;;) {
        pump_now();
        QueryPerformanceCounter(&now);
        double elapsed = (double)(now.QuadPart - start.QuadPart) * 1000.0 / (double)g_qpc_freq.QuadPart;
        if (elapsed >= (double)ms) break;
        MsgWaitForMultipleObjects(0, NULL, FALSE, 2, QS_ALLINPUT);
    }
    pump_now();
}

/* Offscreen 32-bpp DIB capture via WM_PRINTCLIENT */
typedef struct {
    int w, h;
    DWORD *px;
    HDC dc;
    HBITMAP bmp;
    HGDIOBJ old;
} Surface;

static void surf_init(Surface *s, int w, int h) {
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    s->w = w;
    s->h = h;
    s->dc = CreateCompatibleDC(NULL);
    s->bmp = CreateDIBSection(NULL, &bi, DIB_RGB_COLORS, (void **)&s->px, NULL, 0);
    s->old = SelectObject(s->dc, s->bmp);
}

static void surf_free(Surface *s) {
    SelectObject(s->dc, s->old);
    DeleteObject(s->bmp);
    DeleteDC(s->dc);
}

static void surf_capture(Surface *s, HWND bar, int via_paint) {
    int i;
    for (i = 0; i < s->w * s->h; i++) s->px[i] = 0xFF00FF;
    if (via_paint) {
        SendMessageW(bar, WM_PAINT, (WPARAM)s->dc, 0);
    } else {
        SendMessageW(bar, WM_PRINTCLIENT, (WPARAM)s->dc, PRF_CLIENT | PRF_ERASEBKGND);
    }
    GdiFlush();
    for (i = 0; i < s->w * s->h; i++) s->px[i] &= 0xFFFFFF;
}

/* Format contiguous spans [start..end) along primary axis where s != ref */
static void format_spans(const Surface *s, const Surface *ref, int vertical, char *out, size_t cap) {
    int len = vertical ? s->h : s->w;
    int mid = vertical ? (s->w / 2) : (s->h / 2);
    int i = 0;
    size_t pos = 0;
    int any = 0;
    out[0] = '\0';
    while (i < len) {
        DWORD a = vertical ? s->px[i * s->w + mid] : s->px[mid * s->w + i];
        DWORD b = vertical ? ref->px[i * s->w + mid] : ref->px[mid * s->w + i];
        if (a != b) {
            int start = i;
            while (i < len) {
                DWORD a2 = vertical ? s->px[i * s->w + mid] : s->px[mid * s->w + i];
                DWORD b2 = vertical ? ref->px[i * s->w + mid] : ref->px[mid * s->w + i];
                if (a2 == b2) break;
                i++;
            }
            int n = _snprintf(out + pos, cap - pos, "%s[%d..%d)", any ? " " : "", start, i);
            if (n > 0 && (size_t)n < cap - pos) pos += (size_t)n;
            any = 1;
        } else {
            i++;
        }
    }
    if (!any) {
        _snprintf(out, cap, "none");
    }
}

/* Bounding box of all pixels where s != ref */
static void format_bbox(const Surface *s, const Surface *ref, char *out, size_t cap) {
    int minx = s->w, miny = s->h, maxx = -1, maxy = -1;
    int x, y;
    for (y = 0; y < s->h; y++) {
        for (x = 0; x < s->w; x++) {
            if (s->px[y * s->w + x] != ref->px[y * s->w + x]) {
                if (x < minx) minx = x;
                if (x > maxx) maxx = x;
                if (y < miny) miny = y;
                if (y > maxy) maxy = y;
            }
        }
    }
    if (maxx < 0) {
        _snprintf(out, cap, "empty");
    } else {
        DWORD sample = s->px[((miny + maxy) / 2) * s->w + ((minx + maxx) / 2)];
        _snprintf(out, cap, "x=[%d..%d) y=[%d..%d) midrgb=%06lx",
            minx, maxx + 1, miny, maxy + 1, (unsigned long)sample);
    }
}

static void print_env(void) {
    BOOL anim = FALSE;
    HMODULE hcc = GetModuleHandleW(L"comctl32.dll");
    DLLVER dv = { sizeof dv };
    if (hcc) {
        PFNDLLGETVERSION pfn = (PFNDLLGETVERSION)GetProcAddress(hcc, "DllGetVersion");
        if (pfn) pfn(&dv);
    }
    SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &anim, 0);
    printf("env build=%s ptr=%d comctl=%lu.%lu.%lu theme_active=%d app_themed=%d client_anim=%d\n",
        VERSION, (int)sizeof(void *),
        (unsigned long)dv.dwMajorVersion, (unsigned long)dv.dwMinorVersion, (unsigned long)dv.dwBuildNumber,
        (int)IsThemeActive(), (int)IsAppThemed(), (int)anim);

#ifdef V6
    {
        HWND bar = make_bar(PBS_MARQUEE, 200, 16, 0);
        HTHEME ht = OpenThemeData(bar, L"Progress");
        printf("env progress_theme=%d wnd_theme=%d\n", ht != NULL, GetWindowTheme(bar) != NULL);
        if (ht) {
            int p, prop, val;
            for (p = 0; p <= 12; p++) {
                MARGINS m = {0};
                SIZE sz_true = {0}, sz_draw = {0};
                HRESULT hm = GetThemeMargins(ht, NULL, p, 1, 3602 /*TMT_CONTENTMARGINS*/, NULL, &m);
                HRESULT ht1 = GetThemePartSize(ht, NULL, p, 1, NULL, TS_TRUE, &sz_true);
                HRESULT ht2 = GetThemePartSize(ht, NULL, p, 1, NULL, TS_DRAW, &sz_draw);
                if (hm == S_OK || ht1 == S_OK || ht2 == S_OK) {
                    printf("theme part=%d margins(%08lx)=%d,%d,%d,%d true(%08lx)=%ldx%ld draw(%08lx)=%ldx%ld\n",
                        p, (unsigned long)hm, m.cxLeftWidth, m.cxRightWidth, m.cyTopHeight, m.cyBottomHeight,
                        (unsigned long)ht1, sz_true.cx, sz_true.cy,
                        (unsigned long)ht2, sz_draw.cx, sz_draw.cy);
                }
                for (prop = 2400; prop <= 2435; prop++) {
                    val = -999;
                    if (GetThemeInt(ht, p, 1, prop, &val) == S_OK || (p == 0 && GetThemeInt(ht, 0, 0, prop, &val) == S_OK)) {
                        printf("theme int part=%d prop=%d val=%d\n", p, prop, val);
                    }
                }
            }
            CloseThemeData(ht);
        }
        DestroyWindow(bar);
    }
#endif
}

static void test_messages_and_timers(const char *tag, int untheme) {
    Surface s_ref, s_cur;
    char spans[256], bbox[128];
    HWND ref = make_bar(0, 200, 16, untheme);
    HWND bar;
    LRESULT r;
    DWORD err;
    LONG_PTR st;

    surf_init(&s_ref, 200, 16);
    surf_init(&s_cur, 200, 16);
    surf_capture(&s_ref, ref, 0);

    /* 1. Without PBS_MARQUEE */
    bar = make_watched_bar(0, 200, 16, untheme);
    SendMessageW(bar, PBM_SETRANGE32, 10, 200);
    SendMessageW(bar, PBM_SETPOS, 80, 0);

    {
        struct { const char *name; WPARAM wp; LPARAM lp; } cases[] = {
            { "off_0", 0, 0 },
            { "on_0", 1, 0 },
            { "on_40", 1, 40 },
            { "wp2_0", 2, 0 },
            { "wpneg_0", (WPARAM)-1, 0 },
            { "on_lpneg", 1, (LPARAM)-1 },
        };
        int i;
        for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
            SetLastError(0xDEAD);
            r = SendMessageW(bar, PBM_SETMARQUEE, cases[i].wp, cases[i].lp);
            err = GetLastError();
            printf("msg %s no_style case=%s ret=%Id err=%lx pos=%Id\n",
                tag, cases[i].name, r, (unsigned long)err, SendMessageW(bar, PBM_GETPOS, 0, 0));
        }
    }
    reset_watch(bar);
    pump_for_ms(120);
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, 0, spans, sizeof spans);
    printf("msg %s no_style timers_120ms peek=%d wndproc=%d spans=%s\n",
        tag, g_peek_timers, g_wndproc_timers, spans);

    /* Dynamically add PBS_MARQUEE via SetWindowLongPtrW while pos=80 */
    st = GetWindowLongPtrW(bar, GWL_STYLE);
    reset_watch(bar);
    SetWindowLongPtrW(bar, GWL_STYLE, st | PBS_MARQUEE);
    InvalidateRect(bar, NULL, TRUE);
    UpdateWindow(bar);
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, 0, spans, sizeof spans);
    pump_for_ms(120);
    printf("msg %s dyn_add_style before_setmarquee pos=%Id peek_timers=%d wndproc_timers=%d spans=%s\n",
        tag, SendMessageW(bar, PBM_GETPOS, 0, 0), g_peek_timers, g_wndproc_timers, spans);

    /* Now send PBM_SETMARQUEE(1, 0) after dynamic style add */
    reset_watch(bar);
    SetLastError(0xDEAD);
    r = SendMessageW(bar, PBM_SETMARQUEE, 1, 0);
    err = GetLastError();
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, 0, spans, sizeof spans);
    pump_for_ms(260);
    {
        double sum = 0.0;
        int i;
        for (i = 0; i < g_peek_delta_n; i++) sum += g_peek_deltas_ms[i];
        printf("msg %s dyn_add_style on_0 ret=%Id err=%lx pos=%Id init_spans=%s peek=%d wndproc=%d id=0x%Ix cb=%d avg_ms=%.1f\n",
            tag, r, (unsigned long)err, SendMessageW(bar, PBM_GETPOS, 0, 0), spans,
            g_peek_timers, g_wndproc_timers, g_peek_first_id, g_peek_first_lp != 0,
            g_peek_delta_n > 0 ? sum / g_peek_delta_n : 0.0);
    }

    /* Dynamically remove PBS_MARQUEE while timer was active */
    st = GetWindowLongPtrW(bar, GWL_STYLE);
    SetWindowLongPtrW(bar, GWL_STYLE, st & ~(LONG_PTR)PBS_MARQUEE);
    InvalidateRect(bar, NULL, TRUE);
    UpdateWindow(bar);
    reset_watch(bar);
    pump_for_ms(120);
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, 0, spans, sizeof spans);
    printf("msg %s dyn_rem_style pos=%Id peek=%d wndproc=%d spans=%s\n",
        tag, SendMessageW(bar, PBM_GETPOS, 0, 0), g_peek_timers, g_wndproc_timers, spans);
    DestroyWindow(bar);

    /* 2. Created WITH PBS_MARQUEE from the start */
    bar = make_watched_bar(PBS_MARQUEE, 200, 16, untheme);
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, 0, spans, sizeof spans);
    pump_for_ms(120);
    printf("msg %s created_marquee initial pos=%Id peek=%d wndproc=%d spans=%s\n",
        tag, SendMessageW(bar, PBM_GETPOS, 0, 0), g_peek_timers, g_wndproc_timers, spans);

    /* PBM_SETPOS(50) on PBS_MARQUEE bar before PBM_SETMARQUEE */
    r = SendMessageW(bar, PBM_SETPOS, 50, 0);
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, 0, spans, sizeof spans);
    printf("msg %s created_marquee setpos50 ret=%Id getpos=%Id spans=%s\n",
        tag, r, SendMessageW(bar, PBM_GETPOS, 0, 0), spans);

    /* Various PBM_SETMARQUEE wParam / lParam combinations */
    {
        struct { const char *name; WPARAM wp; LPARAM lp; DWORD wait_ms; } cases[] = {
            { "off_initial", 0, 0, 90 },
            { "on_default0", 1, 0, 320 },
            { "on_60ms", 1, 60, 320 },
            { "on_1ms", 1, 1, 150 },
            { "on_neg1", 1, (LPARAM)-1, 120 },
            { "on_neg50", 1, (LPARAM)-50, 120 },
            { "wp2_50ms", 2, 50, 220 },
            { "wpneg_50ms", (WPARAM)-1, 50, 220 },
            { "off_after_on", 0, 0, 120 },
            { "off_with_lp50", 0, 50, 90 },
        };
        int i;
        for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
            double sum = 0.0;
            int j;
            reset_watch(bar);
            SetLastError(0xDEAD);
            r = SendMessageW(bar, PBM_SETMARQUEE, cases[i].wp, cases[i].lp);
            err = GetLastError();
            pump_for_ms(cases[i].wait_ms);
            for (j = 0; j < g_peek_delta_n; j++) sum += g_peek_deltas_ms[j];
            surf_capture(&s_cur, bar, 0);
            format_spans(&s_cur, &s_ref, 0, spans, sizeof spans);
            format_bbox(&s_cur, &s_ref, bbox, sizeof bbox);
            printf("msg %s case=%s ret=%Id err=%lx peek=%d wndproc=%d id=0x%Ix cb=%d avg_ms=%.1f spans=%s bbox=(%s)\n",
                tag, cases[i].name, r, (unsigned long)err,
                g_peek_timers, g_wndproc_timers, g_peek_first_id, g_peek_first_lp != 0,
                g_peek_delta_n > 0 ? sum / g_peek_delta_n : 0.0, spans, bbox);
        }
    }

    /* Check KillTimer directly with discovered timer ID (if any) */
    {
        WPARAM tid = 0;
        BOOL killed = FALSE;
        reset_watch(bar);
        SendMessageW(bar, PBM_SETMARQUEE, 1, 20);
        pump_for_ms(80);
        tid = g_peek_first_id;
        if (tid != 0 || g_peek_timers > 0) {
            killed = KillTimer(bar, tid);
        }
        printf("msg %s killtimer id=0x%Ix killed=%d\n", tag, tid, (int)killed);
    }

    DestroyWindow(bar);
    DestroyWindow(ref);
    surf_free(&s_cur);
    surf_free(&s_ref);
}

/* Deterministic stepping via SendMessageW(bar, WM_TIMER, id, 0) + pause/restart checks */
static void test_stepping(const char *tag, DWORD extra_style, int w, int h, int untheme, int steps) {
    int vertical = (extra_style & PBS_VERTICAL) != 0;
    Surface s_ref, s_cur, s_paint;
    char spans[256], bbox[128];
    HWND ref = make_bar(extra_style & ~PBS_MARQUEE, w, h, untheme);
    HWND bar = make_watched_bar(PBS_MARQUEE | extra_style, w, h, untheme);
    WPARAM tid = 1;
    int t, diff_paint = 0, i;

    surf_init(&s_ref, w, h);
    surf_init(&s_cur, w, h);
    surf_init(&s_paint, w, h);
    surf_capture(&s_ref, ref, 0);

    /* Capture before PBM_SETMARQUEE */
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, vertical, spans, sizeof spans);
    format_bbox(&s_cur, &s_ref, bbox, sizeof bbox);
    printf("step %s %dx%d before: spans=%s bbox=(%s)\n", tag, w, h, spans, bbox);

    /* Discover timer ID cleanly using 15ms timer, then set long interval 10000ms so we control ticks */
    reset_watch(bar);
    SendMessageW(bar, PBM_SETMARQUEE, 1, 15);
    pump_for_ms(60);
    if (g_peek_timers > 0) tid = g_peek_first_id;
    DestroyWindow(bar);

    /* Fresh bar so tick 0 is completely unstepped */
    bar = make_watched_bar(PBS_MARQUEE | extra_style, w, h, untheme);
    SendMessageW(bar, PBM_SETMARQUEE, 1, 10000);
    surf_capture(&s_cur, bar, 0);
    surf_capture(&s_paint, bar, 1);
    for (i = 0; i < w * h; i++) if (s_cur.px[i] != s_paint.px[i]) diff_paint++;
    format_spans(&s_cur, &s_ref, vertical, spans, sizeof spans);
    format_bbox(&s_cur, &s_ref, bbox, sizeof bbox);
    printf("step %s %dx%d tick=0 tid=0x%Ix paint_diff=%d spans=%s bbox=(%s)\n",
        tag, w, h, tid, diff_paint, spans, bbox);

    /* Check if sleeping 80ms WITHOUT WM_TIMER changes anything */
    Sleep(80);
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, vertical, spans, sizeof spans);
    printf("step %s %dx%d sleep80_no_timer: spans=%s\n", tag, w, h, spans);

    for (t = 1; t <= steps; t++) {
        SendMessageW(bar, WM_TIMER, tid, 0);
        surf_capture(&s_cur, bar, 0);
        format_spans(&s_cur, &s_ref, vertical, spans, sizeof spans);
        printf("step %s %dx%d tick=%d spans=%s\n", tag, w, h, t, spans);
    }

    /* Check re-sending PBM_SETMARQUEE(1, 10000), PBM_SETMARQUEE(0, 0), and PBM_SETMARQUEE(1, 10000) again */
    SendMessageW(bar, PBM_SETMARQUEE, 1, 10000);
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, vertical, spans, sizeof spans);
    printf("step %s %dx%d resend_on: spans=%s\n", tag, w, h, spans);

    SendMessageW(bar, PBM_SETMARQUEE, 0, 0);
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, vertical, spans, sizeof spans);
    printf("step %s %dx%d after_off: spans=%s\n", tag, w, h, spans);

    /* Send WM_TIMER while off: does WM_TIMER still step if sent manually, or only while running? */
    SendMessageW(bar, WM_TIMER, tid, 0);
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, vertical, spans, sizeof spans);
    printf("step %s %dx%d manual_timer_while_off: spans=%s\n", tag, w, h, spans);

    SendMessageW(bar, PBM_SETMARQUEE, 1, 10000);
    surf_capture(&s_cur, bar, 0);
    format_spans(&s_cur, &s_ref, vertical, spans, sizeof spans);
    printf("step %s %dx%d restart_on: spans=%s\n", tag, w, h, spans);

    /* PBM_SETSTATE (PBST_ERROR=2, PBST_PAUSED=3, PBST_NORMAL=1) on marquee */
    {
        int st_id;
        for (st_id = 2; st_id <= 3; st_id++) {
            SendMessageW(bar, PBM_SETSTATE, st_id, 0);
            surf_capture(&s_cur, bar, 0);
            format_spans(&s_cur, &s_ref, vertical, spans, sizeof spans);
            format_bbox(&s_cur, &s_ref, bbox, sizeof bbox);
            printf("step %s %dx%d state=%d before_tick: spans=%s bbox=(%s)\n", tag, w, h, st_id, spans, bbox);
            SendMessageW(bar, WM_TIMER, tid, 0);
            surf_capture(&s_cur, bar, 0);
            format_spans(&s_cur, &s_ref, vertical, spans, sizeof spans);
            printf("step %s %dx%d state=%d after_tick: spans=%s\n", tag, w, h, st_id, spans);
        }
        SendMessageW(bar, PBM_SETSTATE, 1, 0);
    }

    DestroyWindow(bar);
    DestroyWindow(ref);
    surf_free(&s_paint);
    surf_free(&s_cur);
    surf_free(&s_ref);
}

/* Also verify real pumped WM_TIMER ticks match manual WM_TIMER ticks */
static void test_live_pump(const char *tag, int untheme) {
    Surface s_ref, s_cur;
    char spans[256];
    HWND ref = make_bar(0, 200, 16, untheme);
    HWND bar = make_watched_bar(PBS_MARQUEE, 200, 16, untheme);
    int seen = 0, guard = 0;

    surf_init(&s_ref, 200, 16);
    surf_init(&s_cur, 200, 16);
    surf_capture(&s_ref, ref, 0);

    reset_watch(bar);
    SendMessageW(bar, PBM_SETMARQUEE, 1, 25);
    while (seen < 8 && guard < 300) {
        int prev = g_peek_timers;
        MsgWaitForMultipleObjects(0, NULL, FALSE, 5, QS_ALLINPUT);
        pump_now();
        if (g_peek_timers > prev) {
            seen = g_peek_timers;
            surf_capture(&s_cur, bar, 0);
            format_spans(&s_cur, &s_ref, 0, spans, sizeof spans);
            printf("live %s tick=%d spans=%s\n", tag, seen, spans);
        }
        guard++;
    }

    DestroyWindow(bar);
    DestroyWindow(ref);
    surf_free(&s_cur);
    surf_free(&s_ref);
}

/* Minimal C COM definitions for CLSID_ProgressDialog + IOleWindow */
static const GUID MY_CLSID_ProgressDialog =
    { 0xF8383852, 0xFCD3, 0x11D1, { 0xA6, 0xB9, 0x00, 0x60, 0x97, 0xDF, 0x5B, 0xD4 } };
static const GUID MY_IID_IProgressDialog =
    { 0xEBBC7C04, 0x315E, 0x11D2, { 0xB6, 0x2F, 0x00, 0x60, 0x97, 0xDF, 0x5B, 0xD4 } };
static const GUID MY_IID_IOleWindow =
    { 0x00000114, 0x0000, 0x0000, { 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46 } };

typedef struct MyOleWindow MyOleWindow;
typedef struct {
    HRESULT (STDMETHODCALLTYPE *QueryInterface)(MyOleWindow *, const GUID *, void **);
    ULONG   (STDMETHODCALLTYPE *AddRef)(MyOleWindow *);
    ULONG   (STDMETHODCALLTYPE *Release)(MyOleWindow *);
    HRESULT (STDMETHODCALLTYPE *GetWindow)(MyOleWindow *, HWND *);
    HRESULT (STDMETHODCALLTYPE *ContextSensitiveHelp)(MyOleWindow *, BOOL);
} MyOleWindowVtbl;
struct MyOleWindow { const MyOleWindowVtbl *lpVtbl; };

typedef struct MyProgressDialog MyProgressDialog;
typedef struct {
    HRESULT (STDMETHODCALLTYPE *QueryInterface)(MyProgressDialog *, const GUID *, void **);
    ULONG   (STDMETHODCALLTYPE *AddRef)(MyProgressDialog *);
    ULONG   (STDMETHODCALLTYPE *Release)(MyProgressDialog *);
    HRESULT (STDMETHODCALLTYPE *StartProgressDialog)(MyProgressDialog *, HWND, void *, DWORD, const void *);
    HRESULT (STDMETHODCALLTYPE *StopProgressDialog)(MyProgressDialog *);
    HRESULT (STDMETHODCALLTYPE *SetTitle)(MyProgressDialog *, PCWSTR);
    HRESULT (STDMETHODCALLTYPE *SetAnimation)(MyProgressDialog *, HINSTANCE, UINT);
    BOOL    (STDMETHODCALLTYPE *HasUserCancelled)(MyProgressDialog *);
    HRESULT (STDMETHODCALLTYPE *SetProgress)(MyProgressDialog *, DWORD, DWORD);
    HRESULT (STDMETHODCALLTYPE *SetProgress64)(MyProgressDialog *, ULONGLONG, ULONGLONG);
    HRESULT (STDMETHODCALLTYPE *SetLine)(MyProgressDialog *, DWORD, PCWSTR, BOOL, const void *);
    HRESULT (STDMETHODCALLTYPE *SetCancelMsg)(MyProgressDialog *, PCWSTR, const void *);
    HRESULT (STDMETHODCALLTYPE *Timer)(MyProgressDialog *, DWORD, const void *);
} MyProgressDialogVtbl;
struct MyProgressDialog { const MyProgressDialogVtbl *lpVtbl; };

static BOOL CALLBACK find_prog_bar(HWND w, LPARAM lp) {
    wchar_t cls[64] = L"";
    GetClassNameW(w, cls, 64);
    if (!_wcsicmp(cls, L"msctls_progress32")) {
        *(HWND *)lp = w;
        return FALSE;
    }
    return TRUE;
}

static void inspect_progdlg_bar(const char *label, HWND dlg) {
    HWND bar = NULL;
    RECT rc;
    Surface s_ref, s[4];
    char sp[4][256];
    HWND ref;
    int w, h, k;

    EnumChildWindows(dlg, find_prog_bar, (LPARAM)&bar);
    if (!bar) {
        printf("progdlg %s no_bar\n", label);
        return;
    }
    GetClientRect(bar, &rc);
    w = rc.right;
    h = rc.bottom;
    ref = make_bar(0, w, h, GetWindowTheme(bar) == NULL);
    surf_init(&s_ref, w, h);
    surf_capture(&s_ref, ref, 0);
    for (k = 0; k < 4; k++) {
        if (k > 0) Sleep(45);
        surf_init(&s[k], w, h);
        surf_capture(&s[k], bar, 0);
        format_spans(&s[k], &s_ref, 0, sp[k], sizeof sp[k]);
    }
    printf("progdlg %s style=%08lx themed=%d size=%dx%d sp0=%s sp1=%s sp2=%s sp3=%s\n",
        label, (unsigned long)GetWindowLongW(bar, GWL_STYLE), GetWindowTheme(bar) != NULL,
        w, h, sp[0], sp[1], sp[2], sp[3]);

    for (k = 0; k < 4; k++) surf_free(&s[k]);
    surf_free(&s_ref);
    DestroyWindow(ref);
}

static void test_progdlg(void) {
    MyProgressDialog *pd = NULL;
    MyOleWindow *ow = NULL;
    HWND dlg = NULL;
    DWORD t0;
    DWORD_PTR res = 0;

    if (CoCreateInstance(&MY_CLSID_ProgressDialog, NULL, CLSCTX_INPROC_SERVER,
            &MY_IID_IProgressDialog, (void **)&pd) != S_OK || !pd) {
        printf("progdlg create_failed\n");
        return;
    }
    /* Case A: PROGDLG_MARQUEEPROGRESS (0x20) */
    pd->lpVtbl->StartProgressDialog(pd, NULL, NULL, 0x20 /*PROGDLG_MARQUEEPROGRESS*/, NULL);
    if (pd->lpVtbl->QueryInterface(pd, &MY_IID_IOleWindow, (void **)&ow) == S_OK && ow) {
        ow->lpVtbl->GetWindow(ow, &dlg);
        ow->lpVtbl->Release(ow);
    }
    t0 = GetTickCount();
    while (dlg && !IsWindowVisible(dlg) && GetTickCount() - t0 < 4000) Sleep(20);
    Sleep(150);
    if (dlg) inspect_progdlg_bar("flag_marquee", dlg);
    pd->lpVtbl->StopProgressDialog(pd);
    pd->lpVtbl->Release(pd);

    /* Case B: PROGDLG_NORMAL (0), then WM_COMMAND IDCANCEL */
    pd = NULL;
    dlg = NULL;
    if (CoCreateInstance(&MY_CLSID_ProgressDialog, NULL, CLSCTX_INPROC_SERVER,
            &MY_IID_IProgressDialog, (void **)&pd) == S_OK && pd) {
        pd->lpVtbl->StartProgressDialog(pd, NULL, NULL, 0, NULL);
        pd->lpVtbl->SetProgress(pd, 2, 4);
        if (pd->lpVtbl->QueryInterface(pd, &MY_IID_IOleWindow, (void **)&ow) == S_OK && ow) {
            ow->lpVtbl->GetWindow(ow, &dlg);
            ow->lpVtbl->Release(ow);
        }
        t0 = GetTickCount();
        while (dlg && !IsWindowVisible(dlg) && GetTickCount() - t0 < 4000) Sleep(20);
        Sleep(150);
        if (dlg) {
            SendMessageTimeoutW(dlg, WM_COMMAND, IDCANCEL, 0, SMTO_ABORTIFHUNG, 2000, &res);
            Sleep(150);
            inspect_progdlg_bar("cancelled", dlg);
        }
        pd->lpVtbl->StopProgressDialog(pd);
        pd->lpVtbl->Release(pd);
    }
}

int main(void) {
    INITCOMMONCONTROLSEX icc = { sizeof icc, ICC_PROGRESS_CLASS };
    WNDCLASSW wc;
    BOOL orig_anim = FALSE, on_anim = TRUE;

    setvbuf(stdout, NULL, _IONBF, 0);
    QueryPerformanceFrequency(&g_qpc_freq);
    timeBeginPeriod(1);
    InitCommonControlsEx(&icc);
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);

    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"Marq2833Host";
    RegisterClassW(&wc);
    g_parent = CreateWindowExW(0, L"Marq2833Host", L"Host",
        WS_POPUP | WS_VISIBLE, 50, 50, 500, 400, NULL, NULL, wc.hInstance, NULL);

    SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &orig_anim, 0);
    print_env();

#ifdef V6
    /* V6 Themed (default client-area animation setting) */
    test_messages_and_timers("v6_themed", 0);
    test_stepping("v6_themed_h", 0, 100, 16, 0, 60);
    test_stepping("v6_themed_h", 0, 160, 16, 0, 65);
    test_stepping("v6_themed_h", 0, 200, 16, 0, 75);
    test_stepping("v6_themed_h", 0, 200, 24, 0, 40);
    test_stepping("v6_themed_h", 0, 355, 15, 0, 40);
    test_stepping("v6_themed_h", 0, 40, 16, 0, 30);
    test_stepping("v6_themed_v", PBS_VERTICAL, 16, 100, 0, 60);
    test_stepping("v6_themed_v", PBS_VERTICAL, 16, 200, 0, 75);
    test_stepping("v6_themed_v", PBS_VERTICAL, 24, 200, 0, 40);
    test_live_pump("v6_themed", 0);

    /* Also check with SPI_SETCLIENTAREAANIMATION = TRUE if runner had it FALSE */
    if (!orig_anim) {
        SystemParametersInfoW(SPI_SETCLIENTAREAANIMATION, 0, (PVOID)(INT_PTR)on_anim, 0);
        test_stepping("v6_themed_anim1_h", 0, 200, 16, 0, 30);
        test_live_pump("v6_themed_anim1", 0);
        SystemParametersInfoW(SPI_SETCLIENTAREAANIMATION, 0, (PVOID)(INT_PTR)orig_anim, 0);
    }

    /* V6 Unthemed (SetWindowTheme(bar, L"", L"")) */
    test_messages_and_timers("v6_unthemed", 1);
    test_stepping("v6_unthemed_h", 0, 100, 16, 1, 30);
    test_stepping("v6_unthemed_h", 0, 200, 16, 1, 40);
    test_stepping("v6_unthemed_h", 0, 200, 24, 1, 30);
    test_stepping("v6_unthemed_h", 0, 40, 16, 1, 20);
    test_stepping("v6_unthemed_smooth_h", PBS_SMOOTH, 200, 16, 1, 30);
    test_stepping("v6_unthemed_v", PBS_VERTICAL, 16, 100, 1, 30);
    test_stepping("v6_unthemed_v", PBS_VERTICAL, 16, 200, 1, 40);
    test_stepping("v6_unthemed_smooth_v", PBS_VERTICAL | PBS_SMOOTH, 16, 200, 1, 30);
    test_live_pump("v6_unthemed", 1);
#else
    /* V5 (comctl32 v5.82) */
    test_messages_and_timers("v5", 0);
    test_stepping("v5_h", 0, 200, 16, 0, 25);
    test_stepping("v5_smooth_h", PBS_SMOOTH, 200, 16, 0, 25);
    test_stepping("v5_v", PBS_VERTICAL, 16, 200, 0, 25);
#endif

    test_progdlg();

    DestroyWindow(g_parent);
    CoUninitialize();
    timeEndPeriod(1);
    printf("done\n");
    return 0;
}
