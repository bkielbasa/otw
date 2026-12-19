/* The trackbar's parts trackbar916.c left open (#982): TBS_TOOLTIPS'
 * tooltip (its tool, what it is sent, the TTN_ notifications and who
 * answers them), which NM_CUSTOMDRAW item stages each change brings, and
 * the wheel with TBS_NOTIFYBEFOREMOVE. Nothing is checked: it prints.
 *
 *  - "tooltip": the tool's TOOLINFO (flags, text pointer), the messages
 *    the tooltip is sent by the trackbar (the tooltip subclassed), the
 *    WM_NOTIFYs the trackbar and its parent get, TTN_GETDISPINFOW's
 *    fields as the parent sees them, and the tip's text when the parent
 *    writes its own;
 *  - "custom draw": after each change, whether it invalidated the
 *    control (GetUpdateRect), then a paint (InvalidateRect, UpdateWindow)
 *    and the NM_CUSTOMDRAW stages of it, the parent answering
 *    CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT;
 *  - "wheel": WM_MOUSEWHEEL with TBS_NOTIFYBEFOREMOVE, the parent
 *    answering 0 and 1.
 *
 * Build: cl /nologo /W3 track982.c user32.lib gdi32.lib comctl32.lib
 *        cl /nologo /W3 /DTRACK_V6 /Fetrack982v6.exe track982.c ...
 * Run:   track982.exe > track982.txt */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef TRACK_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#ifndef TBS_NOTIFYBEFOREMOVE
#define TBS_NOTIFYBEFOREMOVE 0x0800
#endif
#ifndef TRBN_THUMBPOSCHANGING
#define TRBN_THUMBPOSCHANGING (TRBN_FIRST - 1)
typedef struct tagTRBTHUMBPOSCHANGING {
    NMHDR hdr;
    DWORD dwPos;
    int nReason;
} NMTRBTHUMBPOSCHANGING;
#endif

static HWND top, track, tip;
static HINSTANCE inst;
static int logging, draw_log, draw_answer, item_answer, refuse_move, override_text;
static WNDPROC track_old, tip_old;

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

static LRESULT T(UINT msg, WPARAM wp, LPARAM lp) {
    return SendMessageW(track, msg, wp, lp);
}

static const char *who(HWND w) {
    return w == track ? "the trackbar" : w == top ? "the parent" : w == tip ? "the tooltip" : w ? "another" : "0";
}

static const char *draw_stage(DWORD stage) {
    switch (stage) {
    case CDDS_PREPAINT: return "PREPAINT";
    case CDDS_POSTPAINT: return "POSTPAINT";
    case CDDS_PREERASE: return "PREERASE";
    case CDDS_POSTERASE: return "POSTERASE";
    case CDDS_ITEMPREPAINT: return "ITEMPREPAINT";
    case CDDS_ITEMPOSTPAINT: return "ITEMPOSTPAINT";
    }
    return "?";
}

static void dispinfo(const char *where, NMTTDISPINFOW *d) {
    char text[80] = "";
    if (d->lpszText == LPSTR_TEXTCALLBACKW)
        strcpy(text, "LPSTR_TEXTCALLBACK");
    else if (!d->lpszText)
        strcpy(text, "0");
    else if (d->lpszText == d->szText)
        sprintf(text, "szText \"%ls\"", d->szText);
    else if (!IS_INTRESOURCE(d->lpszText))
        sprintf(text, "a string \"%ls\"", d->lpszText);
    else
        sprintf(text, "resource %u", (unsigned)(UINT_PTR)d->lpszText);
    printf("     %s: from %s, id %s, flags %x, lpszText %s, szText \"%ls\", hinst %s, lParam %Id\n", where, who(d->hdr.hwndFrom), (HWND)d->hdr.idFrom == track ? "the trackbar" : d->hdr.idFrom ? "another" : "0", d->uFlags, text,
           d->szText, d->hinst ? "set" : "0", (INT_PTR)d->lParam);
}

static LRESULT CALLBACK top_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_HSCROLL:
    case WM_VSCROLL:
        if (logging)
            printf("    %s code %d pos %d from %s, TBM_GETPOS %d\n", msg == WM_HSCROLL ? "WM_HSCROLL" : "WM_VSCROLL", (int)LOWORD(wp), (int)(short)HIWORD(wp), who((HWND)lp), (int)SendMessageW(track, TBM_GETPOS, 0, 0));
        return 0;
    case WM_NOTIFY: {
        NMHDR *h = (NMHDR *)lp;
        if (h->code == NM_CUSTOMDRAW) {
            NMCUSTOMDRAW *cd = (NMCUSTOMDRAW *)lp;
            if (draw_log)
                printf("    NM_CUSTOMDRAW %s item %d rc %ld %ld %ld %ld state %x\n", draw_stage(cd->dwDrawStage), (int)cd->dwItemSpec, cd->rc.left, cd->rc.top, cd->rc.right, cd->rc.bottom, (unsigned)cd->uItemState);
            if (cd->dwDrawStage == CDDS_PREPAINT)
                return draw_answer;
            if (cd->dwDrawStage == CDDS_ITEMPREPAINT && cd->dwItemSpec == TBCD_THUMB)
                return item_answer;
            return 0;
        }
        if (!logging)
            return 0;
        if (h->code == (UINT)TRBN_THUMBPOSCHANGING) {
            NMTRBTHUMBPOSCHANGING *t = (NMTRBTHUMBPOSCHANGING *)lp;
            printf("    TRBN_THUMBPOSCHANGING pos %d reason %d, TBM_GETPOS %d%s\n", (int)t->dwPos, t->nReason, (int)SendMessageW(track, TBM_GETPOS, 0, 0), refuse_move ? " (refused)" : "");
            return refuse_move;
        }
        if (h->code == (UINT)NM_RELEASEDCAPTURE) {
            printf("    NM_RELEASEDCAPTURE\n");
            return 0;
        }
        printf("    the parent: WM_NOTIFY %d from %s, id %s, wParam %s\n", (int)h->code, who(h->hwndFrom), (HWND)h->idFrom == track ? "the trackbar" : h->idFrom ? "another" : "0", (HWND)wp == track ? "the trackbar" : wp ? "another" : "0");
        if (h->code == (UINT)TTN_GETDISPINFOW) {
            NMTTDISPINFOW *d = (NMTTDISPINFOW *)lp;
            dispinfo("as the parent gets it", d);
            if (override_text) {
                wcscpy(d->szText, L"mine");
                d->lpszText = d->szText;
            }
        }
        return 0;
    }
    }
    return DefWindowProcW(w, msg, wp, lp);
}

/* The trackbar subclassed: the WM_NOTIFYs its tooltip sends it, and what
 * it leaves in TTN_GETDISPINFOW after its own procedure. */
static LRESULT CALLBACK track_sub(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    LRESULT r;
    if (msg == WM_NOTIFY && logging) {
        NMHDR *h = (NMHDR *)lp;
        printf("    the trackbar: WM_NOTIFY %d from %s\n", (int)h->code, who(h->hwndFrom));
        if (h->code == (UINT)TTN_GETDISPINFOW)
            dispinfo("before the trackbar's procedure", (NMTTDISPINFOW *)lp);
        r = CallWindowProcW(track_old, w, msg, wp, lp);
        if (h->code == (UINT)TTN_GETDISPINFOW)
            dispinfo("after it", (NMTTDISPINFOW *)lp);
        printf("    the trackbar answered %Id\n", r);
        return r;
    }
    return CallWindowProcW(track_old, w, msg, wp, lp);
}

static const char *tt_name(UINT msg) {
    switch (msg) {
    case TTM_ACTIVATE: return "TTM_ACTIVATE";
    case TTM_SETDELAYTIME: return "TTM_SETDELAYTIME";
    case TTM_ADDTOOLW: return "TTM_ADDTOOLW";
    case TTM_DELTOOLW: return "TTM_DELTOOLW";
    case TTM_NEWTOOLRECTW: return "TTM_NEWTOOLRECTW";
    case TTM_RELAYEVENT: return "TTM_RELAYEVENT";
    case TTM_GETTOOLINFOW: return "TTM_GETTOOLINFOW";
    case TTM_SETTOOLINFOW: return "TTM_SETTOOLINFOW";
    case TTM_HITTESTW: return "TTM_HITTESTW";
    case TTM_GETTEXTW: return "TTM_GETTEXTW";
    case TTM_UPDATETIPTEXTW: return "TTM_UPDATETIPTEXTW";
    case TTM_TRACKACTIVATE: return "TTM_TRACKACTIVATE";
    case TTM_TRACKPOSITION: return "TTM_TRACKPOSITION";
    case TTM_SETMAXTIPWIDTH: return "TTM_SETMAXTIPWIDTH";
    case TTM_UPDATE: return "TTM_UPDATE";
    case TTM_POP: return "TTM_POP";
    case TTM_SETTIPBKCOLOR: return "TTM_SETTIPBKCOLOR";
    case TTM_SETTIPTEXTCOLOR: return "TTM_SETTIPTEXTCOLOR";
    case TTM_WINDOWFROMPOINT: return "TTM_WINDOWFROMPOINT";
    case TTM_ADJUSTRECT: return "TTM_ADJUSTRECT";
    case TTM_GETBUBBLESIZE: return "TTM_GETBUBBLESIZE";
    case TTM_GETCURRENTTOOLW: return "TTM_GETCURRENTTOOLW";
    case TTM_ENUMTOOLSW: return "TTM_ENUMTOOLSW";
    case TTM_SETTITLEW: return "TTM_SETTITLEW";
    case TTM_SETWINDOWTHEME: return "TTM_SETWINDOWTHEME";
    }
    return 0;
}

/* The tooltip subclassed: the TTM_ messages it is sent while logging. */
static LRESULT CALLBACK tip_sub(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    if (logging && msg >= WM_USER && msg < WM_USER + 0x100) {
        const char *name = tt_name(msg);
        RECT r;
        LRESULT res;
        if (name)
            printf("    the tooltip is sent %s %Id", name, (INT_PTR)wp);
        else
            printf("    the tooltip is sent WM_USER+%u %Id", msg - WM_USER, (INT_PTR)wp);
        if (msg == TTM_TRACKPOSITION)
            printf(" at %d,%d", (int)(short)LOWORD(lp), (int)(short)HIWORD(lp));
        if (msg == TTM_TRACKACTIVATE || msg == TTM_UPDATETIPTEXTW || msg == TTM_SETTOOLINFOW || msg == TTM_GETTOOLINFOW) {
            TOOLINFOW *ti = (TOOLINFOW *)lp;
            if (ti)
                printf(" (flags %x, hwnd %s, id %s, text %s%ls%s)", ti->uFlags, who(ti->hwnd), (HWND)ti->uId == track ? "the trackbar" : "another", ti->lpszText == LPSTR_TEXTCALLBACKW ? "LPSTR_TEXTCALLBACK" : ti->lpszText && !IS_INTRESOURCE(ti->lpszText) ? "\"" : "",
                       ti->lpszText && ti->lpszText != LPSTR_TEXTCALLBACKW && !IS_INTRESOURCE(ti->lpszText) && msg != TTM_GETTOOLINFOW ? ti->lpszText : L"", ti->lpszText && ti->lpszText != LPSTR_TEXTCALLBACKW && !IS_INTRESOURCE(ti->lpszText) ? "\"" : "");
        }
        res = CallWindowProcW(tip_old, w, msg, wp, lp);
        GetWindowRect(w, &r);
        printf(" -> %Id; window %ld,%ld..%ld,%ld %s\n", res, r.left, r.top, r.right, r.bottom, IsWindowVisible(w) ? "shown" : "hidden");
        return res;
    }
    return CallWindowProcW(tip_old, w, msg, wp, lp);
}

static void new_track(DWORD style, int x, int y, int w, int h) {
    if (track)
        DestroyWindow(track);
    track = CreateWindowExW(0, TRACKBAR_CLASSW, L"", WS_CHILD | WS_VISIBLE | style, x, y, w, h, top, (HMENU)60, inst, 0);
}

static void cursor_to(int x, int y) {
    POINT p = {x, y};
    ClientToScreen(track, &p);
    SetCursorPos(p.x, p.y);
}

static LRESULT MC(UINT msg, WPARAM wp, int x, int y) {
    cursor_to(x, y);
    return T(msg, wp, MAKELPARAM(x, y));
}

static void tip_state(const char *when) {
    WCHAR text[64] = L"";
    RECT r = {0}, thumb = {0};
    TOOLINFOW ti;
    GetWindowTextW(tip, text, 64);
    GetWindowRect(tip, &r);
    T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    MapWindowPoints(track, 0, (POINT *)&thumb, 2);
    printf("   %s: %s, text \"%ls\", window %ld x %ld", when, IsWindowVisible(tip) ? "shown" : "hidden", text, r.right - r.left, r.bottom - r.top);
    if (IsWindowVisible(tip))
        printf(" at the thumb's left top %+ld %+ld", r.left - thumb.left, r.top - thumb.top);
    memset(&ti, 0, sizeof(ti));
    ti.cbSize = TTTOOLINFOW_V1_SIZE;
    if (SendMessageW(tip, TTM_ENUMTOOLSW, 0, (LPARAM)&ti))
        printf("; the tool: flags %x, text %s", ti.uFlags, ti.lpszText == LPSTR_TEXTCALLBACKW ? "LPSTR_TEXTCALLBACK" : ti.lpszText ? "a string" : "0");
    printf("\n");
}

static void tooltip_of(const char *what, DWORD style, int w, int h, int override) {
    RECT thumb;
    int tx, ty, vert = (style & TBS_VERT) != 0;
    new_track(style | TBS_TOOLTIPS, 150, 120, w, h);
    cursor_to(-50, -50);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 100));
    T(TBM_SETPOS, TRUE, 50);
    tip = (HWND)T(TBM_GETTOOLTIPS, 0, 0);
    printf("  tooltip of a trackbar style %lx size %d %d: %s\n", (unsigned long)style, w, h, what);
    if (!tip)
        return;
    track_old = (WNDPROC)SetWindowLongPtrW(track, GWLP_WNDPROC, (LONG_PTR)track_sub);
    tip_old = (WNDPROC)SetWindowLongPtrW(tip, GWLP_WNDPROC, (LONG_PTR)tip_sub);
    {
        TOOLINFOW ti;
        memset(&ti, 0, sizeof(ti));
        ti.cbSize = sizeof(ti);
        if (SendMessageW(tip, TTM_ENUMTOOLSW, 0, (LPARAM)&ti))
            printf("   its tool: flags %x, hwnd %s, id %s, rect %ld %ld %ld %ld, text %s, lParam %Id\n", ti.uFlags, who(ti.hwnd), (HWND)ti.uId == track ? "the trackbar" : "another", ti.rect.left, ti.rect.top, ti.rect.right, ti.rect.bottom,
                   ti.lpszText == LPSTR_TEXTCALLBACKW ? "LPSTR_TEXTCALLBACK" : ti.lpszText ? "a string" : "0", (INT_PTR)ti.lParam);
        printf("   its delays: initial %d, autopop %d, reshow %d; max width %d\n", (int)SendMessageW(tip, TTM_GETDELAYTIME, TTDT_INITIAL, 0), (int)SendMessageW(tip, TTM_GETDELAYTIME, TTDT_AUTOPOP, 0), (int)SendMessageW(tip, TTM_GETDELAYTIME, TTDT_RESHOW, 0),
               (int)SendMessageW(tip, TTM_GETMAXTIPWIDTH, 0, 0));
    }
    T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    tx = (thumb.left + thumb.right) / 2, ty = (thumb.top + thumb.bottom) / 2;
    tip_state("at rest");
    override_text = override;
    logging = 1;
    printf("   the thumb pressed:\n");
    MC(WM_LBUTTONDOWN, MK_LBUTTON, tx, ty);
    spin(50);
    tip_state("then");
    printf("   moved 20 along:\n");
    MC(WM_MOUSEMOVE, MK_LBUTTON, vert ? tx : tx + 20, vert ? ty + 20 : ty);
    spin(50);
    tip_state("then");
    printf("   moved 1 more:\n");
    MC(WM_MOUSEMOVE, MK_LBUTTON, vert ? tx : tx + 21, vert ? ty + 21 : ty);
    spin(50);
    tip_state("then");
    printf("   released:\n");
    MC(WM_LBUTTONUP, 0, vert ? tx : tx + 21, vert ? ty + 21 : ty);
    spin(50);
    tip_state("then");
    printf("   TBM_SETPOS 1 10 while hidden:\n");
    T(TBM_SETPOS, TRUE, 10);
    spin(50);
    printf("   the Right key:\n");
    T(WM_KEYDOWN, VK_RIGHT, 0);
    T(WM_KEYUP, VK_RIGHT, 0);
    spin(50);
    printf("   the channel pressed and released:\n");
    MC(WM_LBUTTONDOWN, MK_LBUTTON, vert ? tx : w - 15, vert ? h - 15 : ty);
    spin(50);
    MC(WM_LBUTTONUP, 0, vert ? tx : w - 15, vert ? h - 15 : ty);
    spin(50);
    tip_state("then");
    logging = 0;
    override_text = 0;
    SetWindowLongPtrW(tip, GWLP_WNDPROC, (LONG_PTR)tip_old);
    SetWindowLongPtrW(track, GWLP_WNDPROC, (LONG_PTR)track_old);
}

static void tooltip(void) {
    printf("tooltip\n");
    tooltip_of("horizontal", 0, 150, 30, 0);
    tooltip_of("horizontal, the parent writing its own text", 0, 150, 30, 1);
    tooltip_of("vertical", TBS_VERT, 30, 150, 0);
    DestroyWindow(track);
    track = 0;
    tip = 0;
}

/* After `what` was done: was the control invalidated, and the stages of
 * a paint of all of it. */
static void painted(const char *what) {
    RECT r = {0};
    BOOL dirty = GetUpdateRect(track, &r, FALSE);
    printf("   %s: ", what);
    if (dirty)
        printf("invalid %ld %ld %ld %ld\n", r.left, r.top, r.right, r.bottom);
    else
        printf("valid\n");
    draw_log = 1;
    InvalidateRect(track, 0, TRUE);
    UpdateWindow(track);
    draw_log = 0;
}

static void custom_draw_of(const char *what, DWORD style, int answer) {
    RECT thumb;
    printf("  custom draw of a trackbar style %lx, CDDS_PREPAINT answered %x from its creation: %s\n", (unsigned long)style, answer, what);
    draw_answer = answer;
    draw_log = 1;
    if (track)
        DestroyWindow(track);
    track = CreateWindowExW(0, TRACKBAR_CLASSW, L"", WS_CHILD | style, 10, 10, 150, 30, top, (HMENU)60, inst, 0);
    printf("   created (hidden), then shown:\n");
    ShowWindow(track, SW_SHOWNA);
    UpdateWindow(track);
    draw_log = 0;
    painted("nothing");
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    painted("TBM_SETRANGE 1 0..10");
    T(TBM_SETPOS, TRUE, 0);
    painted("TBM_SETPOS 1 0 (the same)");
    T(TBM_SETPOS, TRUE, 3);
    painted("TBM_SETPOS 1 3");
    T(TBM_SETPOS, FALSE, 5);
    painted("TBM_SETPOS 0 5");
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    painted("TBM_SETRANGE 1 0..10 (the same)");
    T(TBM_SETRANGEMAX, FALSE, 20);
    painted("TBM_SETRANGEMAX 0 20");
    T(TBM_SETTIC, 0, 7);
    painted("TBM_SETTIC 7");
    T(TBM_SETTICFREQ, 2, 0);
    painted("TBM_SETTICFREQ 2");
    T(TBM_CLEARTICS, TRUE, 0);
    painted("TBM_CLEARTICS 1");
    T(TBM_SETSEL, TRUE, MAKELONG(2, 6));
    painted("TBM_SETSEL 1 2..6");
    T(TBM_SETSELEND, FALSE, 8);
    painted("TBM_SETSELEND 0 8");
    T(TBM_SETPAGESIZE, 0, 4);
    painted("TBM_SETPAGESIZE 4");
    T(TBM_SETLINESIZE, 0, 2);
    painted("TBM_SETLINESIZE 2");
    T(TBM_SETTHUMBLENGTH, 15, 0);
    painted("TBM_SETTHUMBLENGTH 15");
    T(TBM_SETTIPSIDE, TBTS_BOTTOM, 0);
    painted("TBM_SETTIPSIDE");
    EnableWindow(track, FALSE);
    painted("disabled");
    EnableWindow(track, TRUE);
    painted("enabled");
    SetFocus(track);
    painted("the focus taken");
    T(WM_UPDATEUISTATE, MAKEWPARAM(UIS_CLEAR, UISF_HIDEFOCUS), 0);
    painted("WM_UPDATEUISTATE UIS_CLEAR UISF_HIDEFOCUS");
    T(WM_KEYDOWN, VK_RIGHT, 0);
    T(WM_KEYUP, VK_RIGHT, 0);
    painted("the Right key");
    T(WM_KEYDOWN, VK_END, 0);
    T(WM_KEYUP, VK_END, 0);
    T(WM_KEYDOWN, VK_RIGHT, 0);
    T(WM_KEYUP, VK_RIGHT, 0);
    painted("End, then Right at the end");
    SetFocus(top);
    painted("the focus lost");
    T(TBM_SETPOS, TRUE, 5);
    T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM((thumb.left + thumb.right) / 2, 12));
    painted("TBM_SETPOS 1 5, the thumb pressed");
    T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM((thumb.left + thumb.right) / 2 + 20, 12));
    painted("moved 20 along");
    T(WM_LBUTTONUP, 0, MAKELPARAM((thumb.left + thumb.right) / 2 + 20, 12));
    painted("released");
    SetFocus(top);
    T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(140, 12));
    painted("the channel pressed");
    T(WM_LBUTTONUP, 0, MAKELPARAM(140, 12));
    painted("released");
    SetFocus(top);
    painted("the focus given back");
    SetWindowPos(track, 0, 0, 0, 150, 30, SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED);
    painted("SetWindowPos the same size, SWP_FRAMECHANGED");
    SetWindowPos(track, 0, 20, 20, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
    painted("moved");
    SetWindowPos(track, 0, 0, 0, 160, 30, SWP_NOMOVE | SWP_NOZORDER);
    painted("resized");
    SetWindowLongW(track, GWL_STYLE, GetWindowLongW(track, GWL_STYLE) | TBS_TOP);
    painted("SetWindowLong TBS_TOP");
    T(WM_SYSCOLORCHANGE, 0, 0);
    painted("WM_SYSCOLORCHANGE");
    T(WM_SETTINGCHANGE, 0, 0);
    painted("WM_SETTINGCHANGE");
    T(WM_THEMECHANGED, 0, 0);
    painted("WM_THEMECHANGED");
    T(WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), 0);
    painted("WM_SETFONT");
    {
        RECT part = {0, 0, 10, 10};
        InvalidateRect(track, &part, TRUE);
        draw_log = 1;
        printf("   a part invalidated (0 0 10 10):\n");
        UpdateWindow(track);
        draw_log = 0;
    }
    T(TBM_SETPOS, TRUE, 2);
    draw_answer = CDRF_SKIPDEFAULT;
    printf("   TBM_SETPOS 1 2, the paint answered CDRF_SKIPDEFAULT:\n");
    draw_log = 1;
    InvalidateRect(track, 0, TRUE);
    UpdateWindow(track);
    draw_log = 0;
    draw_answer = answer;
    painted("the next paint");
    T(TBM_SETPOS, TRUE, 3);
    draw_answer = 0;
    printf("   TBM_SETPOS 1 3, the paint answered 0:\n");
    draw_log = 1;
    InvalidateRect(track, 0, TRUE);
    UpdateWindow(track);
    draw_log = 0;
    draw_answer = answer;
    painted("the next paint");
    T(TBM_SETPOS, TRUE, 4);
    item_answer = CDRF_SKIPDEFAULT;
    painted("TBM_SETPOS 1 4, the thumb's item answered CDRF_SKIPDEFAULT");
    item_answer = 0;
    painted("the next paint");
    {
        HDC dc = GetDC(top);
        printf("   WM_PRINTCLIENT:\n");
        draw_log = 1;
        T(WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
        printf("   WM_PAINT with an HDC:\n");
        T(WM_PAINT, (WPARAM)dc, 0);
        draw_log = 0;
        ReleaseDC(top, dc);
    }
    painted("the next paint");
    draw_answer = 0;
}

static void custom_draw(void) {
    printf("custom draw\n");
    custom_draw_of("CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT", TBS_AUTOTICKS | TBS_ENABLESELRANGE, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
    custom_draw_of("CDRF_NOTIFYPOSTPAINT", TBS_AUTOTICKS, CDRF_NOTIFYPOSTPAINT);
    DestroyWindow(track);
    track = 0;
}

static void wheel_of(const char *what, DWORD style, int refuse) {
    static const int deltas[] = {-120, 120, -360, 60, 60};
    int i;
    new_track(style, 10, 10, 150, 30);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    T(TBM_SETPOS, TRUE, 5);
    printf("  the wheel, style %lx: %s\n", (unsigned long)style, what);
    refuse_move = refuse;
    logging = 1;
    for (i = 0; i < (int)(sizeof(deltas) / sizeof(deltas[0])); i++) {
        printf("   WM_MOUSEWHEEL %d:\n", deltas[i]);
        T(WM_MOUSEWHEEL, MAKEWPARAM(0, deltas[i]), MAKELPARAM(200, 200));
        printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    }
    T(TBM_SETPOS, TRUE, 10);
    printf("   WM_MOUSEWHEEL -120 at the end:\n");
    T(WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(200, 200));
    printf("   position %d\n", (int)T(TBM_GETPOS, 0, 0));
    logging = 0;
    refuse_move = 0;
}

static void wheel(void) {
    printf("wheel\n");
    wheel_of("TBS_NOTIFYBEFOREMOVE", TBS_NOTIFYBEFOREMOVE, 0);
    wheel_of("TBS_NOTIFYBEFOREMOVE, the parent answering 1", TBS_NOTIFYBEFOREMOVE, 1);
    wheel_of("TBS_NOTIFYBEFOREMOVE | TBS_VERT", TBS_NOTIFYBEFOREMOVE | TBS_VERT, 0);
    DestroyWindow(track);
    track = 0;
}

int main(int argc, char **argv) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof(icc), ICC_BAR_CLASSES | ICC_WIN95_CLASSES};
    const char *only = argc > 1 ? argv[1] : "";
    setvbuf(stdout, 0, _IONBF, 0);
    InitCommonControlsEx(&icc);
    inst = GetModuleHandleW(0);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"OtwTrack982";
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.hCursor = LoadCursorW(0, (LPCWSTR)IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(WS_EX_TOPMOST, wc.lpszClassName, L"trackbar", WS_POPUP | WS_VISIBLE, 100, 100, 500, 400, 0, 0, inst, 0);
    SetForegroundWindow(top);
    SetFocus(top);
    spin(200);
#ifdef TRACK_V6
    printf("track982: comctl32 version 6\n");
#else
    printf("track982: comctl32 version 5\n");
#endif
    if (!*only || !strcmp(only, "tooltip"))
        tooltip();
    if (!*only || !strcmp(only, "custom"))
        custom_draw();
    if (!*only || !strcmp(only, "wheel"))
        wheel();
    printf("done\n");
    return 0;
}
