/* What a trackbar (msctls_trackbar32, TRACKBAR_CLASS) does (#916), for
 * the parts the MIRROR guest (scripts/guests/mirror.c) did not measure.
 * Nothing is checked: it prints, in lines a unit test can replay.
 *
 *  - "answers": scripts of messages sent to a new control, each with what
 *    it answered and the control's state afterwards (position, range,
 *    page and line sizes, selection, ticks, thumb and channel);
 *  - "geometry": the thumb, the channel and the ticks' places for the
 *    styles, sizes, ranges and positions a program may ask for;
 *  - "keys": what the parent is told (WM_HSCROLL / WM_VSCROLL, WM_NOTIFY)
 *    for each key, by style, in a WS_EX_LAYOUTRTL control too;
 *  - "mouse": presses along and across the control, the thumb dragged, a
 *    press held, the wheel;
 *  - "buddies": where TBM_SETBUDDY puts a window;
 *  - "tooltip": TBS_TOOLTIPS' tip while the thumb is dragged;
 *  - "custom draw": NM_CUSTOMDRAW's stages and rectangles;
 *  - "pictures": the control's pixels as letters, one per system colour.
 *
 * Build: cl /nologo /W3 trackbar916.c user32.lib gdi32.lib comctl32.lib
 *        cl /nologo /W3 /DTRACK_V6 /Fetrackbar916v6.exe trackbar916.c ...
 *        (the second with a manifest asking for comctl32 version 6)
 * Run:   trackbar916.exe > trackbar916.txt */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef TRACK_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#ifndef TBS_REVERSED
#define TBS_REVERSED 0x0200
#endif
#ifndef TBS_DOWNISLEFT
#define TBS_DOWNISLEFT 0x0400
#endif
#ifndef TBS_NOTIFYBEFOREMOVE
#define TBS_NOTIFYBEFOREMOVE 0x0800
#endif
#ifndef TBS_TRANSPARENTBKGND
#define TBS_TRANSPARENTBKGND 0x1000
#endif
#ifndef TRBN_THUMBPOSCHANGING
#define TRBN_THUMBPOSCHANGING (TRBN_FIRST - 1)
typedef struct tagTRBTHUMBPOSCHANGING {
    NMHDR hdr;
    DWORD dwPos;
    int nReason;
} NMTRBTHUMBPOSCHANGING;
#endif

static HWND top, track;
static HINSTANCE inst;
static int logging, draw_log, draw_answer, refuse_move;
static DWORD log_start;
static int log_times;

static void spin(DWORD ms) {
    DWORD start = GetTickCount();
    MSG m;
    for (;;) {
        while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if (GetTickCount() - start >= ms)
            break;
        Sleep(5);
    }
}

static const char *draw_stage(DWORD stage) {
    switch (stage) {
    case CDDS_PREPAINT: return "PREPAINT";
    case CDDS_POSTPAINT: return "POSTPAINT";
    case CDDS_PREERASE: return "PREERASE";
    case CDDS_POSTERASE: return "POSTERASE";
    case CDDS_ITEMPREPAINT: return "ITEMPREPAINT";
    case CDDS_ITEMPOSTPAINT: return "ITEMPOSTPAINT";
    case CDDS_ITEMPREERASE: return "ITEMPREERASE";
    case CDDS_ITEMPOSTERASE: return "ITEMPOSTERASE";
    }
    return "?";
}

static LRESULT CALLBACK top_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_HSCROLL:
    case WM_VSCROLL:
        if (logging) {
            printf("    %s code %d pos %d from %s, TBM_GETPOS %d", msg == WM_HSCROLL ? "WM_HSCROLL" : "WM_VSCROLL", (int)LOWORD(wp), (int)(short)HIWORD(wp), (HWND)lp == track ? "it" : "another",
                   (int)SendMessageW(track, TBM_GETPOS, 0, 0));
            if (log_times)
                printf(" at %lu ms", (unsigned long)(GetTickCount() - log_start));
            printf("\n");
        }
        return 0;
    case WM_NOTIFY: {
        NMHDR *h = (NMHDR *)lp;
        if (h->code == NM_CUSTOMDRAW) {
            NMCUSTOMDRAW *cd = (NMCUSTOMDRAW *)lp;
            if (draw_log)
                printf("    NM_CUSTOMDRAW %s item %d rc %ld %ld %ld %ld state %x\n", draw_stage(cd->dwDrawStage), (int)cd->dwItemSpec, cd->rc.left, cd->rc.top, cd->rc.right, cd->rc.bottom, (unsigned)cd->uItemState);
            if (cd->dwDrawStage == CDDS_PREPAINT)
                return draw_answer;
            return 0;
        }
        if (!logging)
            return 0;
        if (h->code == (UINT)TRBN_THUMBPOSCHANGING) {
            NMTRBTHUMBPOSCHANGING *t = (NMTRBTHUMBPOSCHANGING *)lp;
            printf("    TRBN_THUMBPOSCHANGING pos %d reason %d, TBM_GETPOS %d%s\n", (int)t->dwPos, t->nReason, (int)SendMessageW(track, TBM_GETPOS, 0, 0), refuse_move ? " (refused)" : "");
            return refuse_move;
        }
        if (h->code == (UINT)NM_RELEASEDCAPTURE)
            printf("    NM_RELEASEDCAPTURE\n");
        else if (h->code == (UINT)TTN_GETDISPINFOW || h->code == (UINT)TTN_GETDISPINFOA || h->code == (UINT)TTN_SHOW || h->code == (UINT)TTN_POP)
            printf("    WM_NOTIFY %d (a tooltip's)\n", (int)h->code);
        else
            printf("    WM_NOTIFY %d id %d\n", (int)h->code, (int)h->idFrom);
        return 0;
    }
    }
    return DefWindowProcW(w, msg, wp, lp);
}

static void new_track_ex(DWORD ex, DWORD style, int x, int y, int w, int h) {
    if (track)
        DestroyWindow(track);
    track = CreateWindowExW(ex, TRACKBAR_CLASSW, L"", WS_CHILD | WS_VISIBLE | style, x, y, w, h, top, (HMENU)60, inst, 0);
}

static void new_track(DWORD style, int w, int h) {
    new_track_ex(0, style, 10, 10, w, h);
}

static LRESULT T(UINT msg, WPARAM wp, LPARAM lp) {
    return SendMessageW(track, msg, wp, lp);
}

/* The state: " | pos P range A..B page P line L sel S..E thumb l t r b
 * channel l t r b len N tics N: v@x v@x ... ptics: v v v" (GETTIC and
 * GETTICPOS for each index below GETNUMTICS - 2, and one more to show
 * what the index past them answers; the first 12 at most). */
static void state(void) {
    RECT thumb = {0}, channel = {0};
    int n = (int)T(TBM_GETNUMTICS, 0, 0), i;
    DWORD *p;
    T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    T(TBM_GETCHANNELRECT, 0, (LPARAM)&channel);
    printf(" | pos %d range %d..%d page %d line %d sel %d..%d thumb %ld %ld %ld %ld channel %ld %ld %ld %ld len %d tics %d:", (int)T(TBM_GETPOS, 0, 0), (int)T(TBM_GETRANGEMIN, 0, 0), (int)T(TBM_GETRANGEMAX, 0, 0),
           (int)T(TBM_GETPAGESIZE, 0, 0), (int)T(TBM_GETLINESIZE, 0, 0), (int)T(TBM_GETSELSTART, 0, 0), (int)T(TBM_GETSELEND, 0, 0), thumb.left, thumb.top, thumb.right, thumb.bottom, channel.left, channel.top,
           channel.right, channel.bottom, (int)T(TBM_GETTHUMBLENGTH, 0, 0), n);
    for (i = 0; i < n - 1 && i < 12; i++)
        printf(" %d@%d", (int)T(TBM_GETTIC, i, 0), (int)T(TBM_GETTICPOS, i, 0));
    p = (DWORD *)T(TBM_GETPTICS, 0, 0);
    printf(" ptics:");
    if (!p)
        printf(" none");
    else
        for (i = 0; i < n - 2 && i < 12; i++)
            printf(" %d", (int)p[i]);
    printf("\n");
}

struct step {
    const char *name;
    UINT msg;
    WPARAM wp;
    LPARAM lp;
};

#define M(name, wp, lp) {#name, name, (WPARAM)(wp), (LPARAM)(lp)}
#define WMSG M

static void script(const char *what, DWORD style, int w, int h, const struct step *steps, int count) {
    int i;
    new_track(style, w, h);
    printf("  new style %lx size %d %d: %s\n", (unsigned long)style, w, h, what);
    printf("   window style %lx", (unsigned long)GetWindowLongW(track, GWL_STYLE));
    state();
    for (i = 0; i < count; i++) {
        LRESULT r = T(steps[i].msg, steps[i].wp, steps[i].lp);
        printf("   send %s %ld %ld -> %ld", steps[i].name, (long)steps[i].wp, (long)steps[i].lp, (long)r);
        state();
    }
}

#define SCRIPT(what, style, w, h, steps) script(what, style, w, h, steps, (int)(sizeof(steps) / sizeof(steps[0])))

static void answers(void) {
    static const struct step range[] = {
        M(TBM_SETRANGE, 1, MAKELONG(0, 10)), M(TBM_SETPOS, 1, 5), M(TBM_SETRANGE, 1, MAKELONG(7, 10)), M(TBM_SETRANGE, 1, MAKELONG(0, 3)), M(TBM_SETRANGE, 1, MAKELONG(10, 0)),
        M(TBM_SETPOS, 1, 5), M(TBM_SETRANGE, 1, MAKELONG(0, 10)), M(TBM_SETRANGEMIN, 1, 3), M(TBM_SETPOS, 1, 4), M(TBM_SETRANGEMAX, 1, 2), M(TBM_SETRANGEMAX, 1, 100),
        M(TBM_SETPOS, 1, -5), M(TBM_SETPOS, 1, 500), M(TBM_SETPOS, 0, 50), M(TBM_SETRANGEMIN, 0, 60), M(TBM_SETRANGEMAX, 0, 40), M(TBM_SETRANGE, 0, MAKELONG(-10, 10)),
        M(TBM_SETPOS, 1, -3), M(TBM_SETRANGE, 1, MAKELONG(0, 0xFFFF)), M(TBM_SETRANGE, 1, MAKELONG(0, 0x7FFF)), M(TBM_SETRANGEMAX, 1, 70000), M(TBM_SETPOS, 1, 65000), M(TBM_SETRANGEMIN, 1, -70000),
        M(TBM_SETPOS, 1, -69999), M(TBM_GETPOS, 0, 0), M(TBM_GETRANGEMIN, 0, 0), M(TBM_GETRANGEMAX, 0, 0),
    };
    static const struct step pages[] = {
        M(TBM_GETPAGESIZE, 0, 0), M(TBM_GETLINESIZE, 0, 0), M(TBM_SETRANGE, 1, MAKELONG(0, 10)), M(TBM_SETRANGE, 1, MAKELONG(0, 1000)), M(TBM_SETPAGESIZE, 0, 3), M(TBM_SETRANGE, 1, MAKELONG(0, 10)),
        M(TBM_SETPAGESIZE, 0, -1), M(TBM_SETPAGESIZE, 0, 0), M(TBM_SETPAGESIZE, 0, 50), M(TBM_SETPAGESIZE, 0, -7), M(TBM_SETLINESIZE, 0, 4), M(TBM_SETLINESIZE, 0, 0), M(TBM_SETLINESIZE, 0, -2),
        M(TBM_SETLINESIZE, 0, 1), M(TBM_SETRANGEMAX, 1, 3), M(TBM_SETPAGESIZE, 0, -1), M(TBM_SETRANGEMAX, 1, 4), M(TBM_SETPAGESIZE, 0, -1), M(TBM_SETRANGEMAX, 1, 9), M(TBM_SETPAGESIZE, 0, -1),
    };
    static const struct step sel[] = {
        M(TBM_SETRANGE, 1, MAKELONG(0, 10)), M(TBM_SETSEL, 1, MAKELONG(2, 5)), M(TBM_SETSELSTART, 1, 3), M(TBM_SETSELEND, 1, 8), M(TBM_SETSEL, 1, MAKELONG(8, 3)), M(TBM_SETSEL, 1, MAKELONG(-4, 30)),
        M(TBM_SETSELSTART, 1, 9), M(TBM_SETSELEND, 1, 4), M(TBM_SETSELSTART, 1, 20), M(TBM_SETSELEND, 1, -3), M(TBM_SETSEL, 0, MAKELONG(1, 2)), M(TBM_SETRANGE, 1, MAKELONG(4, 6)),
        M(TBM_SETSEL, 1, MAKELONG(5, 5)), M(TBM_CLEARSEL, 1, 0), M(TBM_GETSELSTART, 0, 0), M(TBM_GETSELEND, 0, 0),
    };
    static const struct step tics[] = {
        M(TBM_GETNUMTICS, 0, 0),   M(TBM_SETRANGE, 1, MAKELONG(0, 10)), M(TBM_SETTIC, 0, 5),  M(TBM_SETTIC, 0, 5),  M(TBM_SETTIC, 0, 2),  M(TBM_SETTIC, 0, 0),  M(TBM_SETTIC, 0, 10),
        M(TBM_SETTIC, 0, 11),      M(TBM_SETTIC, 0, -1),                M(TBM_GETTIC, 0, 0),  M(TBM_GETTIC, 1, 0),  M(TBM_GETTIC, 2, 0),  M(TBM_GETTIC, 3, 0),  M(TBM_GETTIC, 99, 0),
        M(TBM_GETTIC, -1, 0),      M(TBM_GETTICPOS, 0, 0),              M(TBM_GETTICPOS, 1, 0), M(TBM_GETTICPOS, 3, 0), M(TBM_GETTICPOS, 99, 0), M(TBM_GETTICPOS, -1, 0), M(TBM_SETTICFREQ, 2, 0),
        M(TBM_SETRANGE, 1, MAKELONG(0, 20)), M(TBM_CLEARTICS, 1, 0),    M(TBM_GETNUMTICS, 0, 0), M(TBM_SETTIC, 0, 7), M(TBM_SETRANGE, 1, MAKELONG(0, 5)), M(TBM_SETRANGEMAX, 1, 30), M(TBM_SETRANGEMIN, 1, 9),
    };
    static const struct step autotics[] = {
        M(TBM_GETNUMTICS, 0, 0),             M(TBM_SETRANGE, 1, MAKELONG(0, 10)), M(TBM_SETTICFREQ, 3, 0), M(TBM_SETTICFREQ, 0, 0),  M(TBM_SETTICFREQ, 1, 0),  M(TBM_SETTICFREQ, 20, 0),
        M(TBM_SETRANGE, 1, MAKELONG(0, 100)), M(TBM_SETTICFREQ, 10, 0),           M(TBM_SETTIC, 0, 55),    M(TBM_SETTIC, 0, 3),      M(TBM_GETTIC, 0, 0),      M(TBM_GETTIC, 8, 0),
        M(TBM_GETTIC, 9, 0),                 M(TBM_GETTIC, 10, 0),                M(TBM_GETTIC, 11, 0),    M(TBM_SETRANGEMAX, 1, 50), M(TBM_SETRANGEMIN, 1, 5), M(TBM_SETRANGE, 0, MAKELONG(0, 30)),
        M(TBM_CLEARTICS, 1, 0),              M(TBM_SETTICFREQ, 7, 0),             M(TBM_SETRANGE, 1, MAKELONG(-10, 10)), M(TBM_SETTICFREQ, 4, 0), M(TBM_SETTICFREQ, -3, 0), M(TBM_SETRANGE, 1, MAKELONG(0, 1000)),
        M(TBM_SETTICFREQ, 1, 0),
    };
    static const struct step noticks[] = {
        M(TBM_GETNUMTICS, 0, 0), M(TBM_SETRANGE, 1, MAKELONG(0, 10)), M(TBM_SETTIC, 0, 5), M(TBM_SETTICFREQ, 2, 0), M(TBM_GETTIC, 0, 0), M(TBM_GETTICPOS, 0, 0),
    };
    static const struct step length[] = {
        M(TBM_GETTHUMBLENGTH, 0, 0), M(TBM_SETTHUMBLENGTH, 30, 0), M(TBM_SETTHUMBLENGTH, 5, 0), M(TBM_SETTHUMBLENGTH, 100, 0), M(TBM_SETTHUMBLENGTH, 0, 0), M(TBM_SETTHUMBLENGTH, 16, 0),
        M(TBM_SETTHUMBLENGTH, 17, 0), M(TBM_SETTHUMBLENGTH, 21, 0), M(TBM_SETTHUMBLENGTH, 22, 0),
    };
    static const struct step misc[] = {
        M(TBM_GETUNICODEFORMAT, 0, 0), M(TBM_SETUNICODEFORMAT, 1, 0), M(TBM_SETUNICODEFORMAT, 0, 0), M(TBM_GETUNICODEFORMAT, 0, 0), M(TBM_SETTIPSIDE, TBTS_BOTTOM, 0), M(TBM_SETTIPSIDE, TBTS_LEFT, 0),
        M(TBM_SETTIPSIDE, 9, 0),       M(TBM_SETTIPSIDE, TBTS_TOP, 0), WMSG(WM_GETDLGCODE, 0, 0),    WMSG(WM_GETTEXTLENGTH, 0, 0),  WMSG(WM_GETFONT, 0, 0),          WMSG(WM_NCHITTEST, 0, MAKELONG(120, 120)),
        M(TBM_GETBUDDY, 0, 0),         M(TBM_GETBUDDY, 1, 0),
    };
    static const struct step sized[] = {
        M(TBM_SETRANGE, 1, MAKELONG(0, 10)),
        M(TBM_SETPOS, 1, 5),
    };
    static const struct step channel[] = {
        M(TBM_SETRANGE, 1, MAKELONG(0, 100)), M(TBM_SETPOS, 1, 1), M(TBM_SETPOS, 1, 2), M(TBM_SETPOS, 1, 3), M(TBM_SETPOS, 1, 4), M(TBM_SETPOS, 1, 5), M(TBM_SETPOS, 1, 6), M(TBM_SETPOS, 1, 7), M(TBM_SETPOS, 1, 8), M(TBM_SETPOS, 1, 9),
        M(TBM_SETPOS, 1, 33), M(TBM_SETPOS, 1, 50), M(TBM_SETPOS, 1, 66), M(TBM_SETPOS, 1, 99), M(TBM_SETPOS, 1, 100), M(TBM_SETRANGE, 1, MAKELONG(0, 3)), M(TBM_SETPOS, 1, 1), M(TBM_SETPOS, 1, 2), M(TBM_SETRANGE, 1, MAKELONG(0, 7)),
        M(TBM_SETPOS, 1, 1), M(TBM_SETPOS, 1, 2), M(TBM_SETPOS, 1, 3), M(TBM_SETPOS, 1, 4), M(TBM_SETPOS, 1, 5), M(TBM_SETPOS, 1, 6), M(TBM_SETRANGE, 1, MAKELONG(0, 0)), M(TBM_SETRANGE, 1, MAKELONG(5, 5)), M(TBM_SETRANGE, 1, MAKELONG(0, 1)),
        M(TBM_SETPOS, 1, 1), M(TBM_SETRANGE, 1, MAKELONG(0, 10000)), M(TBM_SETPOS, 1, 3333), M(TBM_SETPOS, 1, 5000), M(TBM_SETPOS, 1, 9999),
    };
    static const struct step sel2[] = {
        M(TBM_SETRANGE, 1, MAKELONG(0, 10)), M(TBM_SETSEL, 1, MAKELONG(20, 30)), M(TBM_SETSEL, 1, MAKELONG(-5, -2)), M(TBM_SETSEL, 1, MAKELONG(12, 4)), M(TBM_SETSEL, 1, MAKELONG(4, 12)), M(TBM_SETSEL, 1, MAKELONG(-3, 4)),
        M(TBM_SETSEL, 1, MAKELONG(2, 6)), M(TBM_SETPOS, 1, 4), M(TBM_SETRANGEMAX, 1, 5), M(TBM_SETRANGEMIN, 1, 3), M(TBM_SETRANGE, 1, MAKELONG(0, 100)), M(TBM_CLEARSEL, 0, 0), M(TBM_SETSELSTART, 0, 30),
        M(TBM_SETSELEND, 0, 60), M(TBM_SETPOS, 1, 45),
    };
    static const struct step tipside[] = {
        M(TBM_SETTIPSIDE, TBTS_TOP, 0), M(TBM_SETTIPSIDE, TBTS_LEFT, 0), M(TBM_SETTIPSIDE, TBTS_BOTTOM, 0), M(TBM_SETTIPSIDE, TBTS_RIGHT, 0), M(TBM_SETTIPSIDE, TBTS_TOP, 0),
    };
    printf("answers\n");
    SCRIPT("the range and the position", 0, 150, 30, range);
    SCRIPT("the page and line sizes", 0, 150, 30, pages);
    SCRIPT("the selection without TBS_ENABLESELRANGE", 0, 150, 30, sel);
    SCRIPT("the selection with TBS_ENABLESELRANGE", TBS_ENABLESELRANGE, 150, 30, sel);
    SCRIPT("more of the selection", TBS_ENABLESELRANGE, 150, 30, sel2);
    SCRIPT("the tip's side, horizontal", TBS_TOOLTIPS, 150, 30, tipside);
    SCRIPT("the tip's side, TBS_TOP", TBS_TOP | TBS_TOOLTIPS, 150, 30, tipside);
    SCRIPT("the tip's side, TBS_BOTH", TBS_BOTH | TBS_TOOLTIPS, 150, 30, tipside);
    SCRIPT("the tip's side, vertical", TBS_VERT | TBS_TOOLTIPS, 30, 150, tipside);
    SCRIPT("the tip's side, TBS_VERT | TBS_LEFT", TBS_VERT | TBS_LEFT | TBS_TOOLTIPS, 30, 150, tipside);
    SCRIPT("the tip's side, without TBS_TOOLTIPS", 0, 150, 30, tipside);
    SCRIPT("ticks set one by one", 0, 150, 30, tics);
    SCRIPT("TBS_AUTOTICKS", TBS_AUTOTICKS, 150, 30, autotics);
    SCRIPT("TBS_NOTICKS", TBS_NOTICKS, 150, 30, noticks);
    SCRIPT("TBS_NOTICKS | TBS_AUTOTICKS", TBS_NOTICKS | TBS_AUTOTICKS, 150, 30, noticks);
    SCRIPT("the thumb's length without TBS_FIXEDLENGTH", 0, 150, 30, length);
    SCRIPT("the thumb's length with TBS_FIXEDLENGTH", TBS_FIXEDLENGTH, 150, 30, length);
    SCRIPT("the thumb's length with TBS_FIXEDLENGTH, vertical", TBS_FIXEDLENGTH | TBS_VERT, 30, 150, length);
    SCRIPT("the thumb's length with TBS_FIXEDLENGTH | TBS_BOTH", TBS_FIXEDLENGTH | TBS_BOTH, 150, 40, length);
    SCRIPT("the thumb's length with TBS_FIXEDLENGTH | TBS_ENABLESELRANGE", TBS_FIXEDLENGTH | TBS_ENABLESELRANGE, 150, 40, length);
    SCRIPT("other answers", 0, 150, 30, misc);
    SCRIPT("other answers, vertical with tooltips", TBS_VERT | TBS_TOOLTIPS, 30, 150, misc);
    SCRIPT("the thumb along the channel", 0, 150, 30, channel);
    SCRIPT("the thumb along the channel, vertical", TBS_VERT, 30, 150, channel);
    SCRIPT("the thumb along the channel, TBS_REVERSED", TBS_REVERSED, 150, 30, channel);
    {
        static const DWORD fixed[] = {TBS_FIXEDLENGTH, TBS_FIXEDLENGTH | TBS_ENABLESELRANGE, TBS_FIXEDLENGTH | TBS_BOTH, TBS_FIXEDLENGTH | TBS_TOP, TBS_FIXEDLENGTH | TBS_BOTH | TBS_ENABLESELRANGE, TBS_FIXEDLENGTH | TBS_NOTICKS};
        int f, len;
        for (f = 0; f < 6; f++) {
            new_track(fixed[f], 150, 60);
            printf("  new style %lx size 150 60: every thumb length\n", (unsigned long)fixed[f]);
            printf("   window style %lx", (unsigned long)GetWindowLongW(track, GWL_STYLE));
            state();
            for (len = 0; len <= 48; len++) {
                LRESULT r = T(TBM_SETTHUMBLENGTH, len, 0);
                printf("   send TBM_SETTHUMBLENGTH %d 0 -> %ld", len, (long)r);
                state();
            }
        }
    }
    /* Resized: what follows the window's size. */
    SCRIPT("resized", TBS_AUTOTICKS, 150, 30, sized);
    {
        static const int sizes[][2] = {{200, 30}, {200, 50}, {200, 15}, {60, 30}, {20, 30}, {150, 30}};
        int i;
        for (i = 0; i < 6; i++) {
            SetWindowPos(track, 0, 0, 0, sizes[i][0], sizes[i][1], SWP_NOMOVE | SWP_NOZORDER);
            printf("   resized %d %d", sizes[i][0], sizes[i][1]);
            state();
        }
        SetWindowLongW(track, GWL_STYLE, GetWindowLongW(track, GWL_STYLE) | TBS_VERT);
        printf("   style TBS_VERT set, window style %lx", (unsigned long)GetWindowLongW(track, GWL_STYLE));
        state();
        SetWindowPos(track, 0, 0, 0, 30, 150, SWP_NOMOVE | SWP_NOZORDER);
        printf("   resized 30 150");
        state();
        SetWindowLongW(track, GWL_STYLE, (GetWindowLongW(track, GWL_STYLE) & ~TBS_VERT) | TBS_BOTH | TBS_ENABLESELRANGE);
        printf("   style TBS_BOTH | TBS_ENABLESELRANGE for TBS_VERT, window style %lx", (unsigned long)GetWindowLongW(track, GWL_STYLE));
        state();
        SetWindowPos(track, 0, 0, 0, 150, 30, SWP_NOMOVE | SWP_NOZORDER);
        printf("   resized 150 30");
        state();
    }
}

static void geometry(void) {
    static const DWORD styles[] = {
        0,
        TBS_AUTOTICKS,
        TBS_TOP | TBS_AUTOTICKS,
        TBS_BOTH | TBS_AUTOTICKS,
        TBS_NOTICKS,
        TBS_BOTH | TBS_NOTICKS,
        TBS_ENABLESELRANGE | TBS_AUTOTICKS,
        TBS_ENABLESELRANGE | TBS_BOTH,
        TBS_ENABLESELRANGE | TBS_NOTICKS,
        TBS_VERT | TBS_AUTOTICKS,
        TBS_VERT | TBS_LEFT | TBS_AUTOTICKS,
        TBS_VERT | TBS_BOTH | TBS_AUTOTICKS,
        TBS_VERT | TBS_NOTICKS,
        TBS_VERT | TBS_ENABLESELRANGE | TBS_AUTOTICKS,
        TBS_VERT | TBS_ENABLESELRANGE | TBS_BOTH,
        WS_BORDER | TBS_AUTOTICKS,
    };
    /* Along, across (swapped for TBS_VERT). */
    static const int sizes[][2] = {{150, 30}, {150, 20}, {150, 45}, {200, 40}, {100, 10}, {300, 26}, {64, 32}, {150, 60}, {150, 5}, {150, 0}};
    static const int ranges[][3] = {{0, 10, 2}, {0, 100, 37}, {-5, 5, 5}, {0, 0, 0}};
    int s, z, r;
    printf("geometry\n");
    for (s = 0; s < (int)(sizeof(styles) / sizeof(styles[0])); s++)
        for (z = 0; z < (int)(sizeof(sizes) / sizeof(sizes[0])); z++) {
            int w = sizes[z][0], h = sizes[z][1];
            if (styles[s] & TBS_VERT)
                w = sizes[z][1], h = sizes[z][0];
            for (r = 0; r < 4; r++) {
                RECT client;
                if (r > 0 && z > 3)
                    continue;
                new_track(styles[s], w, h);
                T(TBM_SETRANGE, TRUE, MAKELONG(ranges[r][0], ranges[r][1]));
                T(TBM_SETPOS, TRUE, ranges[r][2]);
                GetClientRect(track, &client);
                printf("  geom style %lx size %d %d client %ld %ld", (unsigned long)styles[s], w, h, client.right, client.bottom);
                state();
            }
        }
}

/* Every size across, 0 to 40, of the styles that change the layout. */
static void sweep(void) {
    static const DWORD styles[] = {0, TBS_ENABLESELRANGE, TBS_BOTH, TBS_BOTH | TBS_ENABLESELRANGE, TBS_TOP, TBS_TOP | TBS_NOTICKS, TBS_TOP | TBS_ENABLESELRANGE, TBS_BOTH | TBS_NOTICKS, TBS_VERT, TBS_VERT | TBS_ENABLESELRANGE, WS_BORDER};
    /* Styles that leave the layout as it is: one size each. */
    static const DWORD same[] = {TBS_NOTHUMB, TBS_REVERSED, TBS_DOWNISLEFT, TBS_TOOLTIPS, TBS_NOTICKS | TBS_ENABLESELRANGE, TBS_VERT | TBS_REVERSED, TBS_VERT | TBS_DOWNISLEFT, TBS_VERT | TBS_LEFT | TBS_NOTICKS};
    int s, h;
    for (s = 0; s < (int)(sizeof(styles) / sizeof(styles[0])); s++)
        for (h = 0; h <= 40; h++) {
            RECT client;
            int w = 150, hh = h;
            if (styles[s] & TBS_VERT)
                w = h, hh = 150;
            new_track(styles[s], w, hh);
            T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
            T(TBM_SETPOS, TRUE, 2);
            GetClientRect(track, &client);
            printf("  geom style %lx size %d %d client %ld %ld", (unsigned long)styles[s], w, hh, client.right, client.bottom);
            state();
        }
    for (s = 0; s < (int)(sizeof(same) / sizeof(same[0])); s++)
        for (h = 18; h <= 30; h += 12) {
            RECT client;
            int w = 150, hh = h;
            if (same[s] & TBS_VERT)
                w = h, hh = 150;
            new_track(same[s], w, hh);
            T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
            T(TBM_SETPOS, TRUE, 2);
            GetClientRect(track, &client);
            printf("  geom style %lx size %d %d client %ld %ld", (unsigned long)same[s], w, hh, client.right, client.bottom);
            state();
        }
}

static void key(const char *name, int vk) {
    printf("   %s down:\n", name);
    T(WM_KEYDOWN, vk, 0);
    printf("   %s up:\n", name);
    T(WM_KEYUP, vk, 0);
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
}

static void keys_of(const char *what, DWORD ex, DWORD style, int w, int h) {
    static const int vks[] = {VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_PRIOR, VK_NEXT, VK_HOME, VK_END};
    static const char *const names[] = {"Left", "Right", "Up", "Down", "Page Up", "Page Down", "Home", "End"};
    int i;
    new_track_ex(ex, style, 10, 10, w, h);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    T(TBM_SETPAGESIZE, 0, 3);
    printf("  keys style %lx ex %lx size %d %d: %s; window ex style %lx\n", (unsigned long)style, (unsigned long)ex, w, h, what, (unsigned long)GetWindowLongW(track, GWL_EXSTYLE));
    logging = 1;
    for (i = 0; i < 8; i++) {
        T(TBM_SETPOS, TRUE, 5);
        key(names[i], vks[i]);
    }
    logging = 0;
}

static void keys(void) {
    printf("keys (range 0..10, page 3, from 5 each)\n");
    keys_of("horizontal", 0, 0, 150, 30);
    keys_of("vertical", 0, TBS_VERT, 30, 150);
    keys_of("TBS_DOWNISLEFT", 0, TBS_DOWNISLEFT, 150, 30);
    keys_of("TBS_VERT | TBS_DOWNISLEFT", 0, TBS_VERT | TBS_DOWNISLEFT, 30, 150);
    keys_of("TBS_REVERSED", 0, TBS_REVERSED, 150, 30);
    keys_of("WS_EX_LAYOUTRTL", WS_EX_LAYOUTRTL, 0, 150, 30);
    keys_of("WS_EX_LAYOUTRTL, vertical", WS_EX_LAYOUTRTL, TBS_VERT, 30, 150);
    keys_of("WS_EX_LAYOUTRTL | TBS_DOWNISLEFT", WS_EX_LAYOUTRTL, TBS_DOWNISLEFT, 150, 30);
    keys_of("WS_EX_RTLREADING", WS_EX_RTLREADING, 0, 150, 30);
    keys_of("WS_EX_RIGHT", WS_EX_RIGHT, 0, 150, 30);
    keys_of("TBS_NOTIFYBEFOREMOVE", 0, TBS_NOTIFYBEFOREMOVE, 150, 30);
    refuse_move = 1;
    keys_of("TBS_NOTIFYBEFOREMOVE, the parent answering 1", 0, TBS_NOTIFYBEFOREMOVE, 150, 30);
    refuse_move = 0;
    /* At the ends, held, other keys, disabled. */
    new_track(0, 150, 30);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    printf("  keys at the ends and held\n");
    logging = 1;
    T(TBM_SETPOS, TRUE, 0);
    key("Left at 0", VK_LEFT);
    key("Home at 0", VK_HOME);
    key("Page Up at 0", VK_PRIOR);
    T(TBM_SETPOS, TRUE, 10);
    key("Right at 10", VK_RIGHT);
    key("End at 10", VK_END);
    T(TBM_SETPOS, TRUE, 9);
    key("Page Down at 9 (page 2)", VK_NEXT);
    T(TBM_SETPOS, TRUE, 5);
    printf("   Right down three times, then up:\n");
    T(WM_KEYDOWN, VK_RIGHT, 0);
    T(WM_KEYDOWN, VK_RIGHT, 0);
    T(WM_KEYDOWN, VK_RIGHT, 0);
    T(WM_KEYUP, VK_RIGHT, 0);
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    key("Tab", VK_TAB);
    key("A", 'A');
    key("Space", VK_SPACE);
    key("Escape", VK_ESCAPE);
    printf("   Right up alone:\n");
    T(WM_KEYUP, VK_RIGHT, 0);
    T(TBM_SETLINESIZE, 0, 4);
    T(TBM_SETPOS, TRUE, 5);
    key("Right, line size 4", VK_RIGHT);
    key("Right again", VK_RIGHT);
    T(TBM_SETLINESIZE, 0, 1);
    EnableWindow(track, FALSE);
    T(TBM_SETPOS, TRUE, 5);
    key("Right, disabled", VK_RIGHT);
    EnableWindow(track, TRUE);
    /* The wheel. */
    T(TBM_SETPOS, TRUE, 5);
    printf("   the wheel one notch away (120):\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, 120), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    printf("   the wheel one notch towards (-120):\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    printf("   the wheel three notches towards (-360):\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, -360), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    printf("   the wheel half a notch (60), twice:\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, 60), MAKELPARAM(200, 200));
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, 60), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    T(TBM_SETLINESIZE, 0, 2);
    T(TBM_SETPOS, TRUE, 5);
    printf("   the wheel one notch towards (-120), line size 2:\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    T(TBM_SETLINESIZE, 0, 1);
    T(TBM_SETPOS, TRUE, 10);
    printf("   the wheel one notch towards (-120) at the end:\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    EnableWindow(track, FALSE);
    T(TBM_SETPOS, TRUE, 5);
    printf("   the wheel one notch towards (-120), disabled:\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    EnableWindow(track, TRUE);
    new_track(TBS_VERT, 30, 150);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    T(TBM_SETPOS, TRUE, 5);
    printf("   vertical, the wheel one notch towards (-120):\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    new_track(TBS_DOWNISLEFT, 150, 30);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    T(TBM_SETPOS, TRUE, 5);
    printf("   TBS_DOWNISLEFT, the wheel one notch towards (-120):\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    new_track_ex(WS_EX_LAYOUTRTL, 0, 10, 10, 150, 30);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    T(TBM_SETPOS, TRUE, 5);
    printf("   WS_EX_LAYOUTRTL, the wheel one notch towards (-120):\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    logging = 0;
    {
        UINT lines = 0;
        SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &lines, 0);
        printf("   SPI_GETWHEELSCROLLLINES %u\n", lines);
    }
}

/* Put the real pointer at (x, y) of the control: what it asks
 * GetCursorPos for then agrees with the message. */
static void cursor_to(int x, int y) {
    POINT p = {x, y};
    ClientToScreen(track, &p);
    SetCursorPos(p.x, p.y);
}

/* A mouse message with the real pointer put there first. */
static LRESULT MC(UINT msg, WPARAM wp, int x, int y) {
    cursor_to(x, y);
    return T(msg, wp, MAKELPARAM(x, y));
}

/* A press at (x, y) and its release there. */
static void press(int x, int y) {
    T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, y));
    T(WM_LBUTTONUP, 0, MAKELPARAM(x, y));
}

static void mouse_of(const char *what, DWORD ex, DWORD style, int w, int h) {
    int vert = (style & TBS_VERT) != 0, along = vert ? h : w, across = vert ? w : h, a, c, last = -99, from = -1;
    RECT thumb;
    new_track_ex(ex, style, 10, 10, w, h);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    T(TBM_SETPAGESIZE, 0, 3);
    T(TBM_SETPOS, TRUE, 5);
    T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    printf("  mouse style %lx ex %lx size %d %d: %s; thumb at 5: %ld %ld %ld %ld\n", (unsigned long)style, (unsigned long)ex, w, h, what, thumb.left, thumb.top, thumb.right, thumb.bottom);
    /* Where a press pages, by the place along the control (from 5; the
     * position afterwards), in runs. */
    for (c = 0; c < 3; c++) {
        int q = c == 0 ? 1 : c == 1 ? across / 2 : across - 2;
        printf("   presses along it at %d across: ", q);
        last = -99;
        for (a = -2; a <= along + 2; a++) {
            int pos;
            T(TBM_SETPOS, TRUE, 5);
            if (vert)
                press(q, a);
            else
                press(a, q);
            pos = (int)T(TBM_GETPOS, 0, 0);
            if (pos != last) {
                if (last != -99)
                    printf("%d..%d:%d ", from, a - 1, last);
                from = a;
                last = pos;
            }
        }
        printf("%d..%d:%d\n", from, along + 2, last);
    }
    for (c = 0; c < 2; c++) {
        int at = c == 0 ? 40 : (vert ? (thumb.top + thumb.bottom) / 2 : (thumb.left + thumb.right) / 2);
        printf("   presses across it at %d along: ", at);
        last = -99;
        for (a = -2; a <= across + 2; a++) {
            int pos;
            T(TBM_SETPOS, TRUE, 5);
            if (vert)
                T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(a, at));
            else
                T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(at, a));
            /* On the thumb nothing moves: tell by the capture. */
            pos = GetCapture() == track ? (int)T(TBM_GETPOS, 0, 0) == 5 ? 55 : (int)T(TBM_GETPOS, 0, 0) : -1;
            if (vert)
                T(WM_LBUTTONUP, 0, MAKELPARAM(a, at));
            else
                T(WM_LBUTTONUP, 0, MAKELPARAM(at, a));
            if (pos != last) {
                if (last != -99)
                    printf("%d..%d:%d ", from, a - 1, last);
                from = a;
                last = pos;
            }
        }
        printf("%d..%d:%d (-1: not taken, 55: taken with no move)\n", from, across + 2, last);
    }
    /* The events of one press each side, and of one on the thumb. */
    logging = 1;
    T(TBM_SETPOS, TRUE, 5);
    printf("   a press past the thumb (at %d along), then its release:\n", along - 20);
    if (vert)
        T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(across / 2, along - 20));
    else
        T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(along - 20, across / 2));
    printf("    (pressed: position %d, capture %s, focus %s)\n", (int)T(TBM_GETPOS, 0, 0), GetCapture() == track ? "it" : GetCapture() ? "another" : "none", GetFocus() == track ? "it" : "another");
    if (vert)
        T(WM_LBUTTONUP, 0, MAKELPARAM(across / 2, along - 20));
    else
        T(WM_LBUTTONUP, 0, MAKELPARAM(along - 20, across / 2));
    printf("    (released: position %d, capture %s)\n", (int)T(TBM_GETPOS, 0, 0), GetCapture() == track ? "it" : GetCapture() ? "another" : "none");
    T(TBM_SETPOS, TRUE, 5);
    printf("   a press before the thumb (at 20 along), then its release:\n");
    if (vert)
        press(across / 2, 20);
    else
        press(20, across / 2);
    printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    T(TBM_SETPOS, TRUE, 5);
    T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    {
        int tx = (thumb.left + thumb.right) / 2, ty = (thumb.top + thumb.bottom) / 2, d;
        printf("   a press on the thumb (%d, %d):\n", tx, ty);
        T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(tx, ty));
        printf("    (capture %s)\n", GetCapture() == track ? "it" : "none");
        for (d = 1; d <= 70; d++) {
            int before = (int)T(TBM_GETPOS, 0, 0), after;
            if (vert)
                T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(tx, ty + d));
            else
                T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(tx + d, ty));
            after = (int)T(TBM_GETPOS, 0, 0);
            if (after != before)
                printf("    (moved %d along: position %d)\n", d, after);
        }
        printf("   moved 300 across:\n");
        if (vert)
            T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(tx + 300, ty + 20));
        else
            T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(tx + 20, ty + 300));
        printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
        printf("   moved 500 before its start:\n");
        if (vert)
            T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(tx, -500));
        else
            T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(-500, ty));
        printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
        printf("   moved back to 3 before where it was pressed, released:\n");
        if (vert) {
            T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(tx, ty - 3));
            T(WM_LBUTTONUP, 0, MAKELPARAM(tx, ty - 3));
        } else {
            T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(tx - 3, ty));
            T(WM_LBUTTONUP, 0, MAKELPARAM(tx - 3, ty));
        }
        printf("    (position %d, capture %s)\n", (int)T(TBM_GETPOS, 0, 0), GetCapture() == track ? "it" : "none");
        /* The thumb pressed off its middle: where it goes with the pointer. */
        T(TBM_SETPOS, TRUE, 5);
        T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
        printf("   a press on the thumb's first pixel along, moved 1 and released:\n");
        if (vert) {
            T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(tx, thumb.top));
            T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(tx, thumb.top + 1));
            T(WM_LBUTTONUP, 0, MAKELPARAM(tx, thumb.top + 1));
        } else {
            T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(thumb.left, ty));
            T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(thumb.left + 1, ty));
            T(WM_LBUTTONUP, 0, MAKELPARAM(thumb.left + 1, ty));
        }
        printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
        T(TBM_SETPOS, TRUE, 5);
        printf("   a press on the thumb and its release with no move:\n");
        press(tx, ty);
        printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    }
    logging = 0;
}

static void mouse(void) {
    printf("mouse (range 0..10, page 3, from 5)\n");
    mouse_of("horizontal", 0, 0, 150, 30);
    mouse_of("vertical", 0, TBS_VERT, 30, 150);
    mouse_of("TBS_BOTH", 0, TBS_BOTH, 150, 40);
    mouse_of("TBS_NOTICKS", 0, TBS_NOTICKS, 150, 30);
    mouse_of("TBS_REVERSED", 0, TBS_REVERSED, 150, 30);
    mouse_of("TBS_DOWNISLEFT", 0, TBS_DOWNISLEFT, 150, 30);
    mouse_of("WS_EX_LAYOUTRTL", WS_EX_LAYOUTRTL, 0, 150, 30);
    mouse_of("TBS_NOTHUMB", 0, TBS_NOTHUMB, 150, 30);
    mouse_of("TBS_NOTIFYBEFOREMOVE", 0, TBS_NOTIFYBEFOREMOVE, 150, 30);
    /* A press held: the page repeats until the thumb is under the pointer. */
    new_track(0, 150, 30);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 100));
    T(TBM_SETPAGESIZE, 0, 10);
    T(TBM_SETPOS, TRUE, 0);
    printf("  a press held at 100 along for 2.5 s (range 0..100, page 10, from 0)\n");
    logging = 1, log_times = 1, log_start = GetTickCount();
    T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(100, 15));
    spin(2500);
    printf("   released:\n");
    T(WM_LBUTTONUP, 0, MAKELPARAM(100, 15));
    printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    T(TBM_SETPOS, TRUE, 0);
    printf("  the same, the pointer moved to 40 along after 100 ms\n");
    log_start = GetTickCount();
    T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(100, 15));
    spin(100);
    T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(40, 15));
    spin(2000);
    printf("   released:\n");
    T(WM_LBUTTONUP, 0, MAKELPARAM(40, 15));
    printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    /* The same with the real pointer there (SetCursorPos), then with a
     * real press (SendInput). */
    T(TBM_SETPOS, TRUE, 0);
    printf("  the same, the real pointer put at 100 along first (SetCursorPos)\n");
    log_start = GetTickCount();
    MC(WM_LBUTTONDOWN, MK_LBUTTON, 100, 15);
    spin(2500);
    printf("   released:\n");
    MC(WM_LBUTTONUP, 0, 100, 15);
    printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    T(TBM_SETPOS, TRUE, 0);
    printf("  the same, the pointer moved off the control after 700 ms (no message sent)\n");
    log_start = GetTickCount();
    MC(WM_LBUTTONDOWN, MK_LBUTTON, 100, 15);
    spin(700);
    cursor_to(100, 200);
    spin(1000);
    printf("   and back at 1700 ms:\n");
    cursor_to(100, 15);
    spin(1000);
    printf("   released:\n");
    MC(WM_LBUTTONUP, 0, 100, 15);
    printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    T(TBM_SETPOS, TRUE, 100);
    printf("  held at 20 along from 100 (pages back)\n");
    log_start = GetTickCount();
    MC(WM_LBUTTONDOWN, MK_LBUTTON, 20, 15);
    spin(2500);
    printf("   released:\n");
    MC(WM_LBUTTONUP, 0, 20, 15);
    printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    T(TBM_SETPOS, TRUE, 0);
    printf("  a real press (SendInput) held at 100 along for 2.5 s\n");
    {
        INPUT in;
        cursor_to(100, 15);
        spin(100);
        memset(&in, 0, sizeof(in));
        in.type = INPUT_MOUSE;
        in.mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
        log_start = GetTickCount();
        SendInput(1, &in, sizeof(in));
        spin(2500);
        printf("   released:\n");
        in.mi.dwFlags = MOUSEEVENTF_LEFTUP;
        SendInput(1, &in, sizeof(in));
        spin(200);
        printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    }
    log_times = 0;
    /* Where the thumb goes with the pointer when it is pressed off its
     * middle (range 0..100). */
    {
        RECT thumb;
        int d, k;
        for (k = 0; k < 3; k++) {
            int px;
            T(TBM_SETPOS, TRUE, 50);
            T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
            px = k == 0 ? thumb.left : k == 1 ? (thumb.left + thumb.right) / 2 : thumb.right - 1;
            printf("  the thumb (%ld..%ld at 50 of 0..100) pressed at %d along and moved pixel by pixel:\n", thumb.left, thumb.right, px);
            T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(px, 12));
            for (d = 1; d <= 12; d++) {
                T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(px + d, 12));
                printf("    (moved %d: position %d)\n", d, (int)T(TBM_GETPOS, 0, 0));
            }
            T(WM_LBUTTONUP, 0, MAKELPARAM(px + 12, 12));
        }
    }
    /* Other buttons, a double click, disabled. */
    T(TBM_SETPOS, TRUE, 50);
    printf("  other presses (from 50)\n   the right button at 120:\n");
    T(WM_RBUTTONDOWN, MK_RBUTTON, MAKELPARAM(120, 15));
    T(WM_RBUTTONUP, 0, MAKELPARAM(120, 15));
    printf("   the middle button at 120:\n");
    T(WM_MBUTTONDOWN, MK_MBUTTON, MAKELPARAM(120, 15));
    T(WM_MBUTTONUP, 0, MAKELPARAM(120, 15));
    printf("   a double click at 120 (WM_LBUTTONDBLCLK, WM_LBUTTONUP):\n");
    T(WM_LBUTTONDBLCLK, MK_LBUTTON, MAKELPARAM(120, 15));
    T(WM_LBUTTONUP, 0, MAKELPARAM(120, 15));
    printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    printf("   WM_CANCELMODE during a drag of the thumb:\n");
    {
        RECT thumb;
        T(TBM_SETPOS, TRUE, 50);
        T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
        T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(thumb.left + 5, 12));
        T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(thumb.left + 25, 12));
        T(WM_CANCELMODE, 0, 0);
        printf("    (position %d, capture %s)\n", (int)T(TBM_GETPOS, 0, 0), GetCapture() == track ? "it" : "none");
        T(WM_LBUTTONUP, 0, MAKELPARAM(thumb.left + 25, 12));
        printf("   the capture taken away (ReleaseCapture) during a drag:\n");
        T(TBM_SETPOS, TRUE, 50);
        T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(thumb.left + 5, 12));
        T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(thumb.left + 25, 12));
        ReleaseCapture();
        printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
        T(WM_LBUTTONUP, 0, MAKELPARAM(thumb.left + 25, 12));
        printf("    (after the release: position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    }
    EnableWindow(track, FALSE);
    T(TBM_SETPOS, TRUE, 50);
    printf("   disabled, a press at 120:\n");
    press(120, 15);
    printf("    (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    EnableWindow(track, TRUE);
    logging = 0;
}

static void place(const char *what, HWND w) {
    RECT r;
    GetWindowRect(w, &r);
    MapWindowPoints(0, top, (POINT *)&r, 2);
    printf("   %s: %ld %ld %ld %ld\n", what, r.left, r.top, r.right, r.bottom);
}

static void buddies_of(const char *what, DWORD ex, DWORD style, int w, int h, int bw, int bh) {
    HWND a = CreateWindowExW(0, L"Static", L"a", WS_CHILD | WS_VISIBLE, 0, 0, bw, bh, top, 0, inst, 0);
    HWND b = CreateWindowExW(0, L"Static", L"b", WS_CHILD | WS_VISIBLE, 0, 0, bw, bh, top, 0, inst, 0);
    HWND old;
    new_track_ex(ex, style, 100, 80, w, h);
    printf("  buddies %d x %d of a trackbar style %lx at 100,80 size %d %d: %s\n", bw, bh, (unsigned long)style, w, h, what);
    old = (HWND)T(TBM_SETBUDDY, TRUE, (LPARAM)a);
    printf("   TBM_SETBUDDY 1 answered %s\n", old ? "a window" : "0");
    place("the buddy before (wParam 1)", a);
    old = (HWND)T(TBM_SETBUDDY, FALSE, (LPARAM)b);
    printf("   TBM_SETBUDDY 0 answered %s\n", old ? "a window" : "0");
    place("the buddy after (wParam 0)", b);
    place("the trackbar", track);
    printf("   TBM_GETBUDDY 1 %s, 0 %s\n", (HWND)T(TBM_GETBUDDY, TRUE, 0) == a ? "the first" : "?", (HWND)T(TBM_GETBUDDY, FALSE, 0) == b ? "the second" : "?");
    SetWindowPos(track, 0, 120, 100, w + 20, h + 10, SWP_NOZORDER);
    place("after the trackbar moved to 120,100 and grew 20 x 10: the buddy before", a);
    place("the buddy after", b);
    old = (HWND)T(TBM_SETBUDDY, TRUE, (LPARAM)b);
    printf("   TBM_SETBUDDY 1 with the second answered %s\n", old == a ? "the first" : old ? "another" : "0");
    place("the first", a);
    place("the second", b);
    old = (HWND)T(TBM_SETBUDDY, TRUE, 0);
    printf("   TBM_SETBUDDY 1 with 0 answered %s; TBM_GETBUDDY 1 %s\n", old == b ? "the second" : old ? "another" : "0", T(TBM_GETBUDDY, TRUE, 0) ? "a window" : "0");
    DestroyWindow(track);
    track = 0;
    printf("   the trackbar destroyed: the buddies %s\n", IsWindow(a) && IsWindow(b) ? "live" : "are destroyed too");
    if (IsWindow(a))
        DestroyWindow(a);
    if (IsWindow(b))
        DestroyWindow(b);
}

static void buddies(void) {
    printf("buddies\n");
    buddies_of("horizontal", 0, 0, 150, 30, 40, 20);
    buddies_of("horizontal, buddies higher than it", 0, 0, 150, 30, 25, 50);
    buddies_of("vertical", 0, TBS_VERT, 30, 150, 40, 20);
    buddies_of("vertical, buddies wider than it", 0, TBS_VERT, 30, 150, 61, 15);
    buddies_of("WS_EX_LAYOUTRTL", WS_EX_LAYOUTRTL, 0, 150, 30, 40, 20);
}

static void tip_state(HWND tip, const char *when) {
    WCHAR text[64] = L"";
    RECT r = {0}, thumb = {0};
    GetWindowTextW(tip, text, 64);
    GetWindowRect(tip, &r);
    T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    MapWindowPoints(track, 0, (POINT *)&thumb, 2);
    printf("   %s: %s, text \"%ls\", %ld x %ld", when, IsWindowVisible(tip) ? "shown" : "hidden", text, r.right - r.left, r.bottom - r.top);
    if (IsWindowVisible(tip))
        printf(", from the thumb's left top %ld %ld, its right bottom %ld %ld", r.left - thumb.left, r.top - thumb.top, r.right - thumb.right, r.bottom - thumb.bottom);
    printf("\n");
}

static void tooltip_of(const char *what, DWORD style, int w, int h, int side) {
    HWND tip;
    RECT thumb;
    int tx, ty, vert = (style & TBS_VERT) != 0;
    new_track_ex(0, style | TBS_TOOLTIPS, 150, 120, w, h);
    cursor_to(-50, -50);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 100));
    T(TBM_SETPOS, TRUE, 50);
    if (side >= 0)
        printf("  TBM_SETTIPSIDE %d answered %d\n", side, (int)T(TBM_SETTIPSIDE, side, 0));
    tip = (HWND)T(TBM_GETTOOLTIPS, 0, 0);
    printf("  tooltip of a trackbar style %lx size %d %d: %s\n", (unsigned long)style, w, h, what);
    if (!tip) {
        printf("   TBM_GETTOOLTIPS 0\n");
        return;
    }
    {
        WCHAR cls[64] = L"";
        TOOLINFOW ti;
        GetClassNameW(tip, cls, 64);
        printf("   TBM_GETTOOLTIPS: a %ls, style %lx, ex style %lx, owner %s, %d tools\n", cls, (unsigned long)GetWindowLongW(tip, GWL_STYLE), (unsigned long)GetWindowLongW(tip, GWL_EXSTYLE),
               GetWindow(tip, GW_OWNER) == track ? "the trackbar" : GetWindow(tip, GW_OWNER) == top ? "its parent" : GetWindow(tip, GW_OWNER) ? "another" : "none", (int)SendMessageW(tip, TTM_GETTOOLCOUNT, 0, 0));
        memset(&ti, 0, sizeof(ti));
        ti.cbSize = TTTOOLINFOW_V1_SIZE;
        if (SendMessageW(tip, TTM_ENUMTOOLSW, 0, (LPARAM)&ti))
            printf("   its tool: flags %x, hwnd %s, id %s, rect %ld %ld %ld %ld\n", ti.uFlags, ti.hwnd == track ? "the trackbar" : ti.hwnd == top ? "its parent" : "another",
                   (HWND)ti.uId == track ? "the trackbar" : ti.uId == 0 ? "0" : "another", ti.rect.left, ti.rect.top, ti.rect.right, ti.rect.bottom);
    }
    T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    tx = (thumb.left + thumb.right) / 2, ty = (thumb.top + thumb.bottom) / 2;
    tip_state(tip, "at rest");
    logging = 1;
    MC(WM_LBUTTONDOWN, MK_LBUTTON, tx, ty);
    spin(50);
    printf("   (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    tip_state(tip, "the thumb pressed");
    if (vert)
        MC(WM_MOUSEMOVE, MK_LBUTTON, tx, ty + 20);
    else
        MC(WM_MOUSEMOVE, MK_LBUTTON, tx + 20, ty);
    spin(50);
    printf("   (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    tip_state(tip, "moved 20 along");
    if (vert)
        MC(WM_LBUTTONUP, 0, tx, ty + 20);
    else
        MC(WM_LBUTTONUP, 0, tx + 20, ty);
    spin(50);
    tip_state(tip, "released");
    logging = 0;
    T(WM_KEYDOWN, VK_RIGHT, 0);
    spin(50);
    tip_state(tip, "the Right key down");
    T(WM_KEYUP, VK_RIGHT, 0);
    spin(50);
    tip_state(tip, "and up");
    MC(WM_LBUTTONDOWN, MK_LBUTTON, vert ? tx : w - 15, vert ? h - 15 : ty);
    spin(50);
    printf("   (position %d)\n", (int)T(TBM_GETPOS, 0, 0));
    tip_state(tip, "the channel pressed");
    MC(WM_LBUTTONUP, 0, vert ? tx : w - 15, vert ? h - 15 : ty);
    spin(50);
    tip_state(tip, "released");
}

static void tooltip(void) {
    HWND mine, old;
    printf("tooltip\n");
    tooltip_of("horizontal", 0, 150, 30, -1);
    tooltip_of("horizontal, TBTS_BOTTOM", 0, 150, 30, TBTS_BOTTOM);
    tooltip_of("horizontal, TBTS_LEFT", 0, 150, 30, TBTS_LEFT);
    tooltip_of("horizontal, TBS_TOP", TBS_TOP, 150, 30, -1);
    tooltip_of("vertical", TBS_VERT, 30, 150, -1);
    tooltip_of("vertical, TBTS_RIGHT", TBS_VERT, 30, 150, TBTS_RIGHT);
    tooltip_of("vertical, TBTS_TOP", TBS_VERT, 30, 150, TBTS_TOP);
    tooltip_of("vertical, TBS_LEFT", TBS_VERT | TBS_LEFT, 30, 150, -1);
    new_track(0, 150, 30);
    printf("  without TBS_TOOLTIPS: TBM_GETTOOLTIPS %s\n", T(TBM_GETTOOLTIPS, 0, 0) ? "a window" : "0");
    mine = CreateWindowExW(0, TOOLTIPS_CLASSW, L"", WS_POPUP, 0, 0, 0, 0, top, 0, inst, 0);
    T(TBM_SETTOOLTIPS, (WPARAM)mine, 0);
    printf("  after TBM_SETTOOLTIPS with one of the program's: TBM_GETTOOLTIPS %s, it has %d tools\n", (HWND)T(TBM_GETTOOLTIPS, 0, 0) == mine ? "it" : T(TBM_GETTOOLTIPS, 0, 0) ? "another" : "0",
           (int)SendMessageW(mine, TTM_GETTOOLCOUNT, 0, 0));
    new_track(TBS_TOOLTIPS, 150, 30);
    old = (HWND)T(TBM_GETTOOLTIPS, 0, 0);
    T(TBM_SETTOOLTIPS, (WPARAM)mine, 0);
    printf("  with TBS_TOOLTIPS after TBM_SETTOOLTIPS: TBM_GETTOOLTIPS %s; its own %s; the program's has %d tools\n", (HWND)T(TBM_GETTOOLTIPS, 0, 0) == mine ? "the program's" : "another", IsWindow(old) ? "lives" : "is destroyed",
           (int)SendMessageW(mine, TTM_GETTOOLCOUNT, 0, 0));
    DestroyWindow(track);
    track = 0;
    printf("  the trackbar destroyed: its own tooltip %s, the program's %s\n", IsWindow(old) ? "lives" : "is destroyed", IsWindow(mine) ? "lives" : "is destroyed");
    if (IsWindow(mine))
        DestroyWindow(mine);
}

static void custom_draw_of(const char *what, DWORD style, int w, int h, int answer) {
    new_track(style, w, h);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    T(TBM_SETPOS, TRUE, 2);
    spin(50);
    printf("  custom draw of a trackbar style %lx size %d %d, CDDS_PREPAINT answered %x: %s\n", (unsigned long)style, w, h, answer, what);
    draw_answer = answer;
    draw_log = 1;
    InvalidateRect(track, 0, TRUE);
    UpdateWindow(track);
    printf("   after TBM_SETPOS 1 3:\n");
    T(TBM_SETPOS, TRUE, 3);
    UpdateWindow(track);
    printf("   after TBM_SETRANGE 1 0..20:\n");
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 20));
    UpdateWindow(track);
    printf("   after it is resized:\n");
    SetWindowPos(track, 0, 0, 0, w + 10, h + 10, SWP_NOMOVE | SWP_NOZORDER);
    UpdateWindow(track);
    printf("   after it takes the focus:\n");
    SetFocus(track);
    UpdateWindow(track);
    SetFocus(top);
    UpdateWindow(track);
    draw_log = 0;
    draw_answer = 0;
}

static void custom_draw(void) {
    printf("custom draw\n");
    custom_draw_of("CDRF_DODEFAULT", TBS_AUTOTICKS, 150, 30, 0);
    custom_draw_of("CDRF_NOTIFYITEMDRAW", TBS_AUTOTICKS, 150, 30, CDRF_NOTIFYITEMDRAW);
    custom_draw_of("CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT", TBS_AUTOTICKS, 150, 30, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
    custom_draw_of("CDRF_NOTIFYPOSTPAINT", TBS_AUTOTICKS, 150, 30, CDRF_NOTIFYPOSTPAINT);
    custom_draw_of("CDRF_SKIPDEFAULT", TBS_AUTOTICKS, 150, 30, CDRF_SKIPDEFAULT);
    custom_draw_of("TBS_NOTICKS", TBS_NOTICKS, 150, 30, CDRF_NOTIFYITEMDRAW);
    custom_draw_of("TBS_NOTHUMB", TBS_NOTHUMB, 150, 30, CDRF_NOTIFYITEMDRAW);
    custom_draw_of("vertical", TBS_VERT | TBS_AUTOTICKS, 30, 150, CDRF_NOTIFYITEMDRAW);
    custom_draw_of("TBS_ENABLESELRANGE | TBS_BOTH", TBS_ENABLESELRANGE | TBS_BOTH | TBS_AUTOTICKS, 150, 45, CDRF_NOTIFYITEMDRAW);
}

/* The control's pixels on the screen as letters: one per system colour
 * (the first of the legend that is the pixel's), '?' for any other. */
static void picture_of(const char *what, DWORD ex, DWORD style, int w, int h, int min, int max, int pos, int kind) {
    static const struct {
        int index;
        char letter;
    } legend[] = {{COLOR_BTNFACE, '.'}, {COLOR_BTNHIGHLIGHT, 'h'}, {COLOR_3DLIGHT, 'l'}, {COLOR_BTNSHADOW, 's'}, {COLOR_3DDKSHADOW, 'd'}, {COLOR_BTNTEXT, 'k'}, {COLOR_HIGHLIGHT, 'H'}, {COLOR_WINDOW, 'w'}, {COLOR_GRAYTEXT, 'g'}, {COLOR_SCROLLBAR, 'b'}, {COLOR_WINDOWFRAME, 'f'}};
    COLORREF others[8];
    int n_others = 0, x, y, i;
    HDC dc;
    new_track_ex(ex, style, 10, 10, w, h);
    T(TBM_SETRANGE, TRUE, MAKELONG(min, max));
    T(TBM_SETPOS, TRUE, pos);
    if (style & TBS_ENABLESELRANGE)
        T(TBM_SETSEL, TRUE, MAKELONG(3, 7));
    if (kind == 1)
        SetFocus(track);
    else
        SetFocus(top);
    if (kind == 1)
        /* The focus rectangle shows once the keyboard has been used. */
        SendMessageW(track, WM_UPDATEUISTATE, MAKEWPARAM(UIS_CLEAR, UISF_HIDEFOCUS), 0);
    if (kind == 2)
        EnableWindow(track, FALSE);
    if (kind == 4)
        T(TBM_SETTHUMBLENGTH, 30, 0);
    if (kind == 3) {
        RECT thumb;
        T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
        T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM((thumb.left + thumb.right) / 2, (thumb.top + thumb.bottom) / 2));
    }
    InvalidateRect(track, 0, TRUE);
    UpdateWindow(top);
    UpdateWindow(track);
    spin(120);
    GdiFlush();
    printf("  picture style %lx ex %lx size %d %d range %d..%d pos %d kind %d: %s\n", (unsigned long)style, (unsigned long)ex, w, h, min, max, pos, kind, what);
    dc = GetDC(track);
    for (y = 0; y < h; y++) {
        char line[512];
        for (x = 0; x < w && x < 500; x++) {
            COLORREF c = GetPixel(dc, x, y);
            char ch = 0;
            for (i = 0; i < (int)(sizeof(legend) / sizeof(legend[0])); i++)
                if (GetSysColor(legend[i].index) == c) {
                    ch = legend[i].letter;
                    break;
                }
            if (!ch) {
                for (i = 0; i < n_others; i++)
                    if (others[i] == c)
                        break;
                if (i == n_others && n_others < 8)
                    others[n_others++] = c;
                ch = i < 8 ? (char)('A' + i) : '?';
            }
            line[x] = ch;
        }
        line[x] = 0;
        printf("   |%s|\n", line);
    }
    ReleaseDC(track, dc);
    for (i = 0; i < n_others; i++)
        printf("   %c is %06lx\n", 'A' + i, (unsigned long)others[i]);
    if (kind == 3) {
        T(WM_LBUTTONUP, 0, 0);
    }
    SetFocus(top);
}

static void pictures(void) {
    static const int indices[] = {COLOR_BTNFACE, COLOR_BTNHIGHLIGHT, COLOR_3DLIGHT, COLOR_BTNSHADOW, COLOR_3DDKSHADOW, COLOR_BTNTEXT, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_GRAYTEXT, COLOR_SCROLLBAR, COLOR_WINDOWFRAME};
    static const char letters[] = ".hlsdkHwgbf";
    int i;
    printf("pictures (COLORREFs, 0xBBGGRR:");
    for (i = 0; i < 11; i++)
        printf(" %c=%06lx", letters[i], (unsigned long)GetSysColor(indices[i]));
    printf(")\n");
    picture_of("ticks below", 0, TBS_AUTOTICKS, 150, 30, 0, 10, 2, 0);
    picture_of("ticks above", 0, TBS_AUTOTICKS | TBS_TOP, 150, 30, 0, 10, 2, 0);
    picture_of("ticks both sides", 0, TBS_AUTOTICKS | TBS_BOTH, 150, 40, 0, 10, 2, 0);
    picture_of("a selection 3..7", 0, TBS_AUTOTICKS | TBS_ENABLESELRANGE, 150, 30, 0, 10, 2, 0);
    picture_of("with the focus", 0, TBS_AUTOTICKS, 150, 30, 0, 10, 2, 1);
    picture_of("vertical, ticks right", 0, TBS_VERT | TBS_AUTOTICKS, 30, 100, 0, 10, 2, 0);
    picture_of("vertical, ticks left", 0, TBS_VERT | TBS_LEFT | TBS_AUTOTICKS, 30, 100, 0, 10, 2, 0);
    picture_of("vertical, both, a selection 3..7", 0, TBS_VERT | TBS_BOTH | TBS_AUTOTICKS | TBS_ENABLESELRANGE, 40, 100, 0, 10, 2, 0);
    picture_of("a range 0..4, at its end", 0, TBS_AUTOTICKS, 150, 30, 0, 4, 4, 0);
    picture_of("in a WS_EX_LAYOUTRTL control", WS_EX_LAYOUTRTL, TBS_AUTOTICKS, 150, 30, 0, 10, 2, 0);
    picture_of("a fixed thumb 30 long", 0, TBS_AUTOTICKS | TBS_FIXEDLENGTH, 150, 40, 0, 10, 2, 4);
}

int main(int argc, char **argv) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof(icc), ICC_BAR_CLASSES | ICC_WIN95_CLASSES};
    const char *only = argc > 1 ? argv[1] : "";
    OSVERSIONINFOW v = {sizeof(v)};
    setvbuf(stdout, 0, _IONBF, 0);
    InitCommonControlsEx(&icc);
    inst = GetModuleHandleW(0);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"OtwTrack916";
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.hCursor = LoadCursorW(0, (LPCWSTR)IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(WS_EX_TOPMOST, wc.lpszClassName, L"trackbar", WS_POPUP | WS_VISIBLE, 100, 100, 500, 400, 0, 0, inst, 0);
    SetForegroundWindow(top);
    SetFocus(top);
    spin(200);
#ifdef TRACK_V6
    printf("trackbar916: comctl32 version 6\n");
#else
    printf("trackbar916: comctl32 version 5\n");
#endif
    printf("SM_CXVSCROLL %d SM_CYHSCROLL %d SM_CXEDGE %d SM_CXBORDER %d\n", GetSystemMetrics(SM_CXVSCROLL), GetSystemMetrics(SM_CYHSCROLL), GetSystemMetrics(SM_CXEDGE), GetSystemMetrics(SM_CXBORDER));
    (void)v;
    if (!*only || !strcmp(only, "answers"))
        answers();
    if (!*only || !strcmp(only, "geometry"))
        geometry();
    if (!*only || !strcmp(only, "geometry"))
        sweep();
    if (!*only || !strcmp(only, "keys"))
        keys();
    if (!*only || !strcmp(only, "mouse"))
        mouse();
    if (!*only || !strcmp(only, "buddies"))
        buddies();
    if (!*only || !strcmp(only, "tooltip"))
        tooltip();
    if (!*only || !strcmp(only, "custom"))
        custom_draw();
    if (!*only || !strcmp(only, "pictures"))
        pictures();
    printf("done\n");
    return 0;
}
