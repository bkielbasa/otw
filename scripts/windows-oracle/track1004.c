/* The trackbar's parts track982.c left open (#1004): what the parent is
 * sent while the trackbar paints (with and without TBS_TRANSPARENTBKGND),
 * the background it gets from the parent, the thumb in each state
 * (version 6's theme parts), WM_PRINTCLIENT and WM_PAINT with an HDC
 * into a memory DC, and the tooltip's NM_CUSTOMDRAW (whether the
 * trackbar passes it on to its parent). Nothing is checked: it prints.
 *
 *  - "states": the thumb's pixels (its rectangle and 2 around) normal,
 *    hot (the pointer over it), pressed, with the focus and disabled, for
 *    ticks below, above, both and vertical; and the colours outside the
 *    thumb with their counts;
 *  - "background": the messages the parent gets during a paint (the
 *    parent's class brush COLOR_BTNFACE, or answering WM_CTLCOLORSTATIC
 *    with a brush of its own and painting its WM_ERASEBKGND and
 *    WM_PRINTCLIENT itself: blue left of x 110 of its client area,
 *    yellow right of it, green for WM_ERASEBKGND), and the pixels;
 *  - "print": WM_PRINTCLIENT and WM_PAINT with a memory DC's handle:
 *    the pixels drawn into it against the screen's, the NM_CUSTOMDRAW
 *    hdc, and whether the window is still invalid after;
 *  - "tipdraw": the tooltip's NM_CUSTOMDRAW as the trackbar gets it and
 *    whether (and how) its parent gets it, the parent answering 0 and
 *    CDRF_NOTIFYPOSTPAINT.
 *
 * Build: cl /nologo /W3 track1004.c user32.lib gdi32.lib comctl32.lib
 *        cl /nologo /W3 /DTRACK_V6 /Fetrack1004v6.exe track1004.c ...
 * Run:   track1004.exe > track1004.txt */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef TRACK_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#ifndef TBS_TRANSPARENTBKGND
#define TBS_TRANSPARENTBKGND 0x1000
#endif

static HWND top, track, tip;
static HINSTANCE inst;
static int log_parent, own_background, tip_answer, log_tipdraw;
static HDC given_dc;
static HBRUSH red, blue, yellow, green;
static WNDPROC track_old;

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
    return w == track ? "the trackbar" : w == top ? "the parent" : w == tip && tip ? "the tooltip" : w ? "another" : "0";
}

static const char *stage_name(DWORD stage) {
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

static const char *msg_name(UINT msg) {
    switch (msg) {
    case WM_CTLCOLORSTATIC: return "WM_CTLCOLORSTATIC";
    case WM_CTLCOLORBTN: return "WM_CTLCOLORBTN";
    case WM_CTLCOLORDLG: return "WM_CTLCOLORDLG";
    case WM_ERASEBKGND: return "WM_ERASEBKGND";
    case WM_PRINTCLIENT: return "WM_PRINTCLIENT";
    case WM_PRINT: return "WM_PRINT";
    case WM_PAINT: return "WM_PAINT";
    case WM_NOTIFY: return "WM_NOTIFY";
    case WM_NCPAINT: return "WM_NCPAINT";
    case WM_GETFONT: return "WM_GETFONT";
    case WM_QUERYUISTATE: return "WM_QUERYUISTATE";
    }
    return 0;
}

/* Fill the client area of the parent, as `dc` has it, as the parent
 * paints its background: blue left of x 110, yellow right of it. */
static void parent_picture(HDC dc) {
    RECT l = {0, 0, 110, 400}, r = {110, 0, 500, 400};
    FillRect(dc, &l, blue);
    FillRect(dc, &r, yellow);
}

static LRESULT CALLBACK top_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    if (log_parent && msg != WM_NOTIFY) {
        const char *name = msg_name(msg);
        POINT org = {0, 0};
        if (name)
            printf("    the parent: %s", name);
        else
            printf("    the parent: message %x", msg);
        if (msg == WM_CTLCOLORSTATIC || msg == WM_CTLCOLORBTN || msg == WM_ERASEBKGND || msg == WM_PRINTCLIENT) {
            GetViewportOrgEx((HDC)wp, &org);
            printf(", wParam %s (viewport origin %ld,%ld)", (HDC)wp == given_dc && given_dc ? "the given DC" : "a DC", org.x, org.y);
        } else
            printf(", wParam %Ix", (UINT_PTR)wp);
        if (msg == WM_PRINTCLIENT || msg == WM_PRINT)
            printf(", lParam %Ix", (UINT_PTR)lp);
        else
            printf(", lParam %s", (HWND)lp == track ? "the trackbar" : lp ? "other" : "0");
        printf("\n");
    }
    switch (msg) {
    case WM_CTLCOLORSTATIC:
    case WM_CTLCOLORBTN:
        if (own_background)
            return (LRESULT)red;
        break;
    case WM_ERASEBKGND:
        if (own_background) {
            RECT r;
            GetClientRect(w, &r);
            FillRect((HDC)wp, &r, green);
            return 1;
        }
        break;
    case WM_PRINTCLIENT:
        if (own_background) {
            parent_picture((HDC)wp);
            return 0;
        }
        break;
    case WM_NOTIFY: {
        NMHDR *h = (NMHDR *)lp;
        if (h->code == NM_CUSTOMDRAW) {
            NMCUSTOMDRAW *cd = (NMCUSTOMDRAW *)lp;
            if (h->hwndFrom == tip && tip) {
                if (log_tipdraw)
                    printf("    the parent: NM_CUSTOMDRAW from the tooltip, wParam %s, id %s, %s rc %ld %ld %ld %ld hdc %s; answered %x\n", (HWND)wp == track ? "the trackbar" : wp ? "another" : "0", (HWND)h->idFrom == track ? "the trackbar" : h->idFrom ? "another" : "0",
                           stage_name(cd->dwDrawStage), cd->rc.left, cd->rc.top, cd->rc.right, cd->rc.bottom, cd->hdc ? "set" : "0", cd->dwDrawStage == CDDS_PREPAINT ? tip_answer : 0);
                return cd->dwDrawStage == CDDS_PREPAINT ? tip_answer : 0;
            }
            if (log_parent)
                printf("    the parent: NM_CUSTOMDRAW %s item %d hdc %s\n", stage_name(cd->dwDrawStage), (int)cd->dwItemSpec, cd->hdc == given_dc && given_dc ? "the given DC" : cd->hdc ? "a DC" : "0");
            return 0;
        }
        if (log_tipdraw)
            printf("    the parent: WM_NOTIFY %d from %s\n", (int)h->code, who(h->hwndFrom));
        return 0;
    }
    }
    return DefWindowProcW(w, msg, wp, lp);
}

static LRESULT CALLBACK track_sub(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY && log_tipdraw) {
        NMHDR *h = (NMHDR *)lp;
        LRESULT r;
        if (h->code == NM_CUSTOMDRAW) {
            NMTTCUSTOMDRAW *cd = (NMTTCUSTOMDRAW *)lp;
            printf("    the trackbar: NM_CUSTOMDRAW from %s, %s rc %ld %ld %ld %ld hdc %s state %x uDrawFlags %x\n", who(h->hwndFrom), stage_name(cd->nmcd.dwDrawStage), cd->nmcd.rc.left, cd->nmcd.rc.top, cd->nmcd.rc.right, cd->nmcd.rc.bottom,
                   cd->nmcd.hdc ? "set" : "0", (unsigned)cd->nmcd.uItemState, cd->uDrawFlags);
        } else
            printf("    the trackbar: WM_NOTIFY %d from %s\n", (int)h->code, who(h->hwndFrom));
        r = CallWindowProcW(track_old, w, msg, wp, lp);
        printf("    the trackbar answered %Id\n", r);
        return r;
    }
    return CallWindowProcW(track_old, w, msg, wp, lp);
}

static void new_track(DWORD style, int x, int y, int w, int h) {
    if (track)
        DestroyWindow(track);
    track = CreateWindowExW(0, TRACKBAR_CLASSW, L"", WS_CHILD | WS_VISIBLE | style, x, y, w, h, top, (HMENU)60, inst, 0);
}

/* Letters for colours: the system colours as trackbar916.c, then A.. */
static const struct {
    int index;
    char letter;
} legend[] = {{COLOR_BTNFACE, '.'}, {COLOR_BTNHIGHLIGHT, 'h'}, {COLOR_3DLIGHT, 'l'}, {COLOR_BTNSHADOW, 's'}, {COLOR_3DDKSHADOW, 'd'}, {COLOR_BTNTEXT, 'k'}, {COLOR_HIGHLIGHT, 'H'}, {COLOR_WINDOW, 'w'}, {COLOR_GRAYTEXT, 'g'}, {COLOR_SCROLLBAR, 'b'}, {COLOR_WINDOWFRAME, 'f'}};
static COLORREF others[20];
static int n_others;

static char letter_of(COLORREF c) {
    int i;
    for (i = 0; i < (int)(sizeof(legend) / sizeof(legend[0])); i++)
        if (GetSysColor(legend[i].index) == c)
            return legend[i].letter;
    for (i = 0; i < n_others; i++)
        if (others[i] == c)
            return (char)('A' + i);
    if (n_others < 20) {
        others[n_others++] = c;
        return (char)('A' + n_others - 1);
    }
    return '?';
}

/* The pixels of `dc` in `r` as letters, then the other colours. */
static void print_rect(HDC dc, RECT r) {
    int x, y, i;
    n_others = 0;
    for (y = r.top; y < r.bottom; y++) {
        char line[512];
        for (x = r.left; x < r.right && x - r.left < 500; x++)
            line[x - r.left] = letter_of(GetPixel(dc, x, y));
        line[x - r.left] = 0;
        printf("   |%s|\n", line);
    }
    for (i = 0; i < n_others; i++)
        printf("   %c is %06lx\n", 'A' + i, (unsigned long)others[i]);
}

/* The colours of `dc` in 0,0..w,h outside `skip`, with their counts. */
static void colours_outside(HDC dc, int w, int h, RECT skip) {
    COLORREF seen[32];
    int count[32], n = 0, x, y, i;
    for (y = 0; y < h; y++)
        for (x = 0; x < w; x++) {
            COLORREF c;
            if (x >= skip.left && x < skip.right && y >= skip.top && y < skip.bottom)
                continue;
            c = GetPixel(dc, x, y);
            for (i = 0; i < n; i++)
                if (seen[i] == c)
                    break;
            if (i == n && n < 32)
                seen[n] = c, count[n++] = 0;
            if (i < 32)
                count[i]++;
        }
    printf("   outside the thumb:");
    for (i = 0; i < n; i++)
        printf(" %06lx x%d", (unsigned long)seen[i], count[i]);
    printf("\n");
}

static void repaint(void) {
    InvalidateRect(track, 0, TRUE);
    UpdateWindow(top);
    UpdateWindow(track);
    spin(100);
    GdiFlush();
}

static void state_of(const char *what, DWORD style, int w, int h, int kind) {
    RECT thumb, around;
    HDC dc;
    int mx, my;
    SetFocus(top);
    new_track(style, 10, 10, w, h);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    T(TBM_SETPOS, TRUE, 2);
    T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    mx = (thumb.left + thumb.right) / 2, my = (thumb.top + thumb.bottom) / 2;
    {
        POINT p = {kind == 1 ? mx : -40, kind == 1 ? my : -40};
        ClientToScreen(track, &p);
        SetCursorPos(p.x, p.y);
    }
    spin(50);
    if (kind == 1)
        T(WM_MOUSEMOVE, 0, MAKELPARAM(mx, my));
    if (kind == 2)
        T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(mx, my));
    if (kind == 3) {
        SetFocus(track);
        T(WM_UPDATEUISTATE, MAKEWPARAM(UIS_CLEAR, UISF_HIDEFOCUS), 0);
    }
    if (kind == 4)
        EnableWindow(track, FALSE);
    repaint();
    printf("  state style %lx size %d %d kind %d: %s; thumb %ld %ld %ld %ld\n", (unsigned long)style, w, h, kind, what, thumb.left, thumb.top, thumb.right, thumb.bottom);
    around = thumb;
    InflateRect(&around, 2, 2);
    if (around.left < 0)
        around.left = 0;
    if (around.top < 0)
        around.top = 0;
    if (around.right > w)
        around.right = w;
    if (around.bottom > h)
        around.bottom = h;
    printf("   from %ld %ld:\n", around.left, around.top);
    dc = GetDC(track);
    print_rect(dc, around);
    colours_outside(dc, w, h, thumb);
    ReleaseDC(track, dc);
    if (kind == 2)
        T(WM_LBUTTONUP, 0, MAKELPARAM(mx, my));
    if (kind == 4)
        EnableWindow(track, TRUE);
}

static void states(void) {
    static const struct {
        const char *what;
        DWORD style;
        int w, h;
    } styles[] = {
        {"ticks below", TBS_AUTOTICKS, 150, 30},
        {"ticks above", TBS_AUTOTICKS | TBS_TOP, 150, 30},
        {"ticks both sides", TBS_AUTOTICKS | TBS_BOTH, 150, 40},
        {"no ticks", TBS_NOTICKS, 150, 30},
        {"vertical, ticks right", TBS_VERT | TBS_AUTOTICKS, 30, 100},
        {"vertical, ticks left", TBS_VERT | TBS_LEFT | TBS_AUTOTICKS, 30, 100},
        {"vertical, both", TBS_VERT | TBS_BOTH | TBS_AUTOTICKS, 40, 100},
    };
    static const char *kinds[] = {"normal", "hot", "pressed", "the focus", "disabled"};
    int s, k;
    printf("states\n");
    for (s = 0; s < (int)(sizeof(styles) / sizeof(styles[0])); s++)
        for (k = 0; k < 5; k++) {
            char what[128];
            sprintf(what, "%s, %s", styles[s].what, kinds[k]);
            state_of(what, styles[s].style, styles[s].w, styles[s].h, k);
        }
    SetFocus(top);
}

static void background_of(const char *what, DWORD style, int own) {
    HDC dc;
    RECT all = {0, 0, 150, 30};
    SetFocus(top);
    new_track(style, 10, 10, 150, 30);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    T(TBM_SETPOS, TRUE, 2);
    own_background = own;
    UpdateWindow(top);
    UpdateWindow(track);
    spin(50);
    printf("  background style %lx: %s\n", (unsigned long)style, what);
    printf("   a paint of the trackbar:\n");
    log_parent = 1;
    InvalidateRect(track, 0, TRUE);
    UpdateWindow(track);
    log_parent = 0;
    spin(50);
    GdiFlush();
    dc = GetDC(track);
    print_rect(dc, all);
    ReleaseDC(track, dc);
    own_background = 0;
}

static void background(void) {
    printf("background\n");
    background_of("the parent's class brush", TBS_AUTOTICKS, 0);
    background_of("the parent's own brush and background", TBS_AUTOTICKS, 1);
    background_of("TBS_TRANSPARENTBKGND, the parent's class brush", TBS_AUTOTICKS | TBS_TRANSPARENTBKGND, 0);
    background_of("TBS_TRANSPARENTBKGND, the parent's own brush and background", TBS_AUTOTICKS | TBS_TRANSPARENTBKGND, 1);
    background_of("TBS_TRANSPARENTBKGND | TBS_VERT, the parent's own brush and background", TBS_AUTOTICKS | TBS_TRANSPARENTBKGND | TBS_VERT, 1);
}

static void print_of(const char *what, DWORD style, int own) {
    HDC screen, mem;
    HBITMAP bmp, old;
    RECT all = {0, 0, 150, 30}, r;
    HBRUSH magenta = CreateSolidBrush(RGB(255, 0, 255));
    int x, y, differ;
    BOOL dirty;
    SetFocus(top);
    new_track(style, 10, 10, 150, 30);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 10));
    T(TBM_SETPOS, TRUE, 2);
    own_background = own;
    repaint();
    printf("  print style %lx: %s\n", (unsigned long)style, what);
    screen = GetDC(track);
    mem = CreateCompatibleDC(screen);
    bmp = CreateCompatibleBitmap(screen, 150, 30);
    old = SelectObject(mem, bmp);
    FillRect(mem, &all, magenta);
    given_dc = mem;
    printf("   WM_PRINTCLIENT PRF_CLIENT:\n");
    log_parent = 1;
    printf("    answered %Id\n", T(WM_PRINTCLIENT, (WPARAM)mem, PRF_CLIENT));
    log_parent = 0;
    differ = 0;
    for (y = 0; y < 30; y++)
        for (x = 0; x < 150; x++)
            differ += GetPixel(mem, x, y) != GetPixel(screen, x, y);
    printf("   pixels differing from the screen's: %d\n", differ);
    if (differ)
        print_rect(mem, all);
    FillRect(mem, &all, magenta);
    printf("   WM_PAINT with the DC, the control invalidated first:\n");
    InvalidateRect(track, 0, TRUE);
    log_parent = 1;
    printf("    answered %Id\n", T(WM_PAINT, (WPARAM)mem, 0));
    log_parent = 0;
    dirty = GetUpdateRect(track, &r, FALSE);
    if (dirty)
        printf("   after it: invalid %ld %ld %ld %ld\n", r.left, r.top, r.right, r.bottom);
    else
        printf("   after it: valid\n");
    differ = 0;
    for (y = 0; y < 30; y++)
        for (x = 0; x < 150; x++)
            differ += GetPixel(mem, x, y) != GetPixel(screen, x, y);
    printf("   pixels differing from the screen's: %d\n", differ);
    if (differ)
        print_rect(mem, all);
    given_dc = 0;
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    ReleaseDC(track, screen);
    DeleteObject(magenta);
    own_background = 0;
    UpdateWindow(track);
}

static void print(void) {
    printf("print\n");
    print_of("plain", TBS_AUTOTICKS, 0);
    print_of("TBS_TRANSPARENTBKGND, the parent's own background", TBS_AUTOTICKS | TBS_TRANSPARENTBKGND, 1);
}

static void tipdraw_of(int answer) {
    RECT thumb;
    int mx, my;
    SetFocus(top);
    new_track(TBS_TOOLTIPS, 150, 120, 150, 30);
    T(TBM_SETRANGE, TRUE, MAKELONG(0, 100));
    T(TBM_SETPOS, TRUE, 50);
    tip = (HWND)T(TBM_GETTOOLTIPS, 0, 0);
    tip_answer = answer;
    printf("  the tooltip's custom draw, the parent answering %x to its CDDS_PREPAINT\n", answer);
    track_old = (WNDPROC)SetWindowLongPtrW(track, GWLP_WNDPROC, (LONG_PTR)track_sub);
    T(TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    mx = (thumb.left + thumb.right) / 2, my = (thumb.top + thumb.bottom) / 2;
    log_tipdraw = 1;
    printf("   the thumb pressed:\n");
    T(WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(mx, my));
    spin(150);
    printf("   moved 20 along:\n");
    T(WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(mx + 20, my));
    spin(150);
    printf("   released:\n");
    T(WM_LBUTTONUP, 0, MAKELPARAM(mx + 20, my));
    spin(150);
    log_tipdraw = 0;
    SetWindowLongPtrW(track, GWLP_WNDPROC, (LONG_PTR)track_old);
    tip_answer = 0;
}

static void tipdraw(void) {
    printf("tipdraw\n");
    tipdraw_of(0);
    tipdraw_of(CDRF_NOTIFYPOSTPAINT);
    tipdraw_of(CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
    DestroyWindow(track);
    track = 0;
    tip = 0;
}

int main(int argc, char **argv) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof(icc), ICC_BAR_CLASSES | ICC_WIN95_CLASSES};
    const char *only = argc > 1 ? argv[1] : "";
    int i;
    static const int indices[] = {COLOR_BTNFACE, COLOR_BTNHIGHLIGHT, COLOR_3DLIGHT, COLOR_BTNSHADOW, COLOR_3DDKSHADOW, COLOR_BTNTEXT, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_GRAYTEXT, COLOR_SCROLLBAR, COLOR_WINDOWFRAME};
    static const char letters[] = ".hlsdkHwgbf";
    setvbuf(stdout, 0, _IONBF, 0);
    InitCommonControlsEx(&icc);
    inst = GetModuleHandleW(0);
    red = CreateSolidBrush(RGB(255, 0, 0));
    blue = CreateSolidBrush(RGB(0, 0, 255));
    yellow = CreateSolidBrush(RGB(255, 255, 0));
    green = CreateSolidBrush(RGB(0, 255, 0));
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"OtwTrack1004";
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.hCursor = LoadCursorW(0, (LPCWSTR)IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(WS_EX_TOPMOST, wc.lpszClassName, L"trackbar", WS_POPUP | WS_VISIBLE, 100, 100, 500, 400, 0, 0, inst, 0);
    SetForegroundWindow(top);
    SetFocus(top);
    spin(200);
#ifdef TRACK_V6
    printf("track1004: comctl32 version 6\n");
#else
    printf("track1004: comctl32 version 5\n");
#endif
    printf("colours (COLORREFs, 0xBBGGRR:");
    for (i = 0; i < 11; i++)
        printf(" %c=%06lx", letters[i], (unsigned long)GetSysColor(indices[i]));
    printf(")\n");
    if (!*only || !strcmp(only, "states"))
        states();
    if (!*only || !strcmp(only, "background"))
        background();
    if (!*only || !strcmp(only, "print"))
        print();
    if (!*only || !strcmp(only, "tipdraw"))
        tipdraw();
    printf("done\n");
    return 0;
}
