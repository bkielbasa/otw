/* MIRROR.EXE / MIRROR32.EXE: mirrored device contexts (#805).
 *
 * SetLayout(LAYOUT_RTL) on a memory DC (a 32-bit top-down DIB section,
 * its bits read straight): GetLayout, GetMapMode (MM_ANISOTROPIC for
 * MM_TEXT, as Microsoft's "Window layout and mirroring" says), LPtoDP and
 * DPtoLP, a pixel, a line, FillRect, IntersectClipRect and GetClipBox,
 * BitBlt and StretchBlt reflecting the picture unless
 * LAYOUT_BITMAPORIENTATIONPRESERVED, and TextOutW in a TrueType and in
 * the System font drawn left to right where the mirrored run lies (the
 * picture of an unmirrored DC's text at the mirrored x). Then a
 * WS_EX_LAYOUTRTL window: its GetDC is mirrored in its client width, a
 * child inherits WS_EX_LAYOUTRTL, a child of a WS_EX_NOINHERITLAYOUT
 * parent does not. Then Uniscribe: SSA_LAYOUTRTL turns SSA_RTL's meaning
 * round (the paragraph's direction by ScriptStringCPtoX), and
 * ScriptStringOut on a mirrored DC draws the picture an unmirrored one
 * draws, at the mirrored place.
 *
 * Then mirrored windows (#811): a WS_EX_LAYOUTRTL form's button, edit
 * and label are placed from its right edge (GetWindowRect,
 * MapWindowPoints with its left and right swapped, one point mirrored,
 * ClientToScreen and ScreenToClient, ChildWindowFromPoint,
 * WindowFromPoint); it waits for the test's clicks on the button, the
 * edit and the form (WM_LBUTTONDOWN's x from the right edge).
 * SetProcessDefaultLayout mirrors a window with no parent, not an owned
 * one. A DLGTEMPLATEEX with WS_EX_LAYOUTRTL is mirrored with its button
 * where the template says, from its right edge (closed by Escape). A
 * MessageBox with MB_RTLREADING | MB_RIGHT is mirrored, its text SS_RIGHT
 * (closed by Enter).
 *
 * It saves MIRROR.BMP beside itself: the mirrored memory DC's drawing on
 * top, the window's client area copied below it.
 * Exit code: the number of failed checks; each prints a FAIL line.
 *
 * "families" (#845), printed and not checked: the common controls one
 * family at a time in an unmirrored and a WS_EX_LAYOUTRTL window (a tab
 * control's, a tree view's, a list view's, a date picker's and a month
 * calendar's arrow keys; a progress bar, a toolbar's drop-down button, a
 * date picker's button, a month calendar's title, an up-down beside its
 * buddy, a rebar's bands and a dragged gripper, a status bar, a tracking
 * tooltip; MIRROR-FAM*.BMP), and wizards and owned property sheets. What
 * Windows answers is in scripts/windows-oracle/notes/guests-mirror.md; OTW's side is
 * the unit tests of otw-win32-comctl's tabs.rs, treeview.rs,
 * listselect.rs and monthcal.rs that cite run 50470740686 or 50469810356.
 *
 * "leftovers" (#843, #845; "MIRROR.EXE self leftovers" runs it alone),
 * printed and not checked: TextOutA / ExtTextOutA with bytes past ASCII
 * in fonts of other character sets on a mirrored DC, lpDx with
 * TA_UPDATECP, ILC_MIRROR and ILD_MIRROR, owner-draw and custom-draw
 * rectangles, a rebar band's chevron, a status bar's size grip by
 * WM_NCHITTEST and a hover tooltip, in an unmirrored and a mirrored
 * window. OTW's side: the unit tests citing runs 50496433591 and
 * 50497192720.
 *
 * No test runs it under OTW (#893): what it checks is held by unit tests,
 * the DC sections ported as the_mirror_guests_* in the core's
 * gdi/mirror/tests.rs, the windows' in user/rtl/tests.rs, controls.rs,
 * menu.rs and user.rs, Uniscribe's in otw-win32-dwrite's usp10 tests.
 * scripts/windows-oracle/guests.py runs it on Windows.
 */
#include <windows.h>
#include <commctrl.h>
#include <prsht.h>
#include <usp10.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

#ifndef LAYOUT_BITMAPORIENTATIONPRESERVED
#define LAYOUT_BITMAPORIENTATIONPRESERVED 0x8
#endif
#ifndef SSA_LAYOUTRTL
#define SSA_LAYOUTRTL 0x20000000
#endif
#ifndef LAYOUT_RTL
#define LAYOUT_RTL 0x1
#endif

static int checks, failures;

static void check(int ok, const char *what) {
    checks++;
    if (!ok) {
        failures++;
        printf("FAIL: %s\n", what);
    }
}

#define W 200
#define H 160
#define WHITE 0xFFFFFF

static HDC dib(DWORD **bits) {
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -H;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)bits, 0, 0);
    SelectObject(dc, bmp);
    PatBlt(dc, 0, 0, W, H, WHITENESS);
    SetBkMode(dc, TRANSPARENT);
    return dc;
}

static void save(const char *path, const DWORD *bits) {
    BITMAPFILEHEADER fh = {0};
    BITMAPINFOHEADER ih = {0};
    ih.biSize = sizeof ih;
    ih.biWidth = W;
    ih.biHeight = -H;
    ih.biPlanes = 1;
    ih.biBitCount = 32;
    fh.bfType = 0x4D42;
    fh.bfOffBits = sizeof fh + sizeof ih;
    fh.bfSize = fh.bfOffBits + W * H * 4;
    FILE *f = fopen(path, "wb");
    if (!f)
        return;
    fwrite(&fh, sizeof fh, 1, f);
    fwrite(&ih, sizeof ih, 1, f);
    fwrite(bits, 4, W * H, f);
    fclose(f);
}

/* The inked columns of row y (from x0 to x1) as "a-b" ranges. */
static void inked(const DWORD *bits, int y, char *out) {
    int x = 0;
    out[0] = 0;
    while (x < W) {
        if ((bits[y * W + x] & 0xFFFFFF) == WHITE) {
            x++;
            continue;
        }
        int start = x;
        while (x < W && (bits[y * W + x] & 0xFFFFFF) != WHITE)
            x++;
        sprintf(out + strlen(out), "%s%d-%d", out[0] ? "," : "", start, x - 1);
    }
}

/* The leftmost and rightmost inked columns of rows y0..y1. */
static void span(const DWORD *bits, int y0, int y1, int *left, int *right) {
    *left = W;
    *right = -1;
    for (int y = y0; y < y1; y++)
        for (int x = 0; x < W; x++)
            if ((bits[y * W + x] & 0xFFFFFF) != WHITE) {
                if (x < *left)
                    *left = x;
                if (x > *right)
                    *right = x;
            }
}

/* Rows y0..y1 of a, moved by dx, are rows y0..y1 of b. */
static int same_moved(const DWORD *a, const DWORD *b, int y0, int y1, int dx) {
    for (int y = y0; y < y1; y++)
        for (int x = 0; x < W; x++) {
            int from = x - dx;
            DWORD want = from >= 0 && from < W ? a[y * W + from] & 0xFFFFFF : WHITE;
            if ((b[y * W + x] & 0xFFFFFF) != want)
                return 0;
        }
    return 1;
}

/* The shift dx by which rows y0..y1 of a are those of b; 9999 for none. */
static int find_shift(const DWORD *a, const DWORD *b, int y0, int y1) {
    if (same_moved(a, b, y0, y1, 0))
        return 0;
    for (int dx = 1; dx < W; dx++) {
        if (same_moved(a, b, y0, y1, dx))
            return dx;
        if (same_moved(a, b, y0, y1, -dx))
            return -dx;
    }
    return 9999;
}

/* The leftmost and rightmost columns of rows y0..y1 that are `color`. */
static void span_of(const DWORD *bits, int y0, int y1, DWORD color, int *left, int *right) {
    *left = W;
    *right = -1;
    for (int y = y0; y < y1; y++)
        for (int x = 0; x < W; x++)
            if ((bits[y * W + x] & 0xFFFFFF) == color) {
                if (x < *left)
                    *left = x;
                if (x > *right)
                    *right = x;
            }
}

/* Columns x0..x1 of row y, a letter a pixel: R G B, K black, . white,
 * C M Y, ? anything else. */
static const char *letters(const DWORD *bits, int y, int x0, int x1) {
    static char out[W + 1];
    int n = 0;
    for (int x = x0; x < x1; x++) {
        DWORD c = bits[y * W + x] & 0xFFFFFF;
        out[n++] = c == 0xFF0000 ? 'R' : c == 0x00FF00 ? 'G' : c == 0x0000FF ? 'B' : c == 0 ? 'K' : c == WHITE ? '.' : c == 0x00FFFF ? 'C' : c == 0xFF00FF ? 'M' : c == 0xFFFF00 ? 'Y' : '?';
    }
    out[n] = 0;
    return out;
}

/* ---- input the program gives itself (SendInput) ------------------------ */

static int self_drive;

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
        Sleep(10);
    }
}

static void click_at(int x, int y) {
    int cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
    INPUT in[3];
    memset(in, 0, sizeof in);
    in[0].type = INPUT_MOUSE;
    in[0].mi.dx = (x * 65536 + cx - 1) / cx;
    in[0].mi.dy = (y * 65536 + cy - 1) / cy;
    in[0].mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
    SendInput(1, in, sizeof(INPUT));
    spin(100);
    in[1].type = INPUT_MOUSE;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[2].type = INPUT_MOUSE;
    in[2].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(2, in + 1, sizeof(INPUT));
    spin(300);
}

static void press_key(int vk) {
    INPUT in[2];
    memset(in, 0, sizeof in);
    in[0].type = INPUT_KEYBOARD;
    in[0].ki.wVk = (WORD)vk;
    in[1].type = INPUT_KEYBOARD;
    in[1].ki.wVk = (WORD)vk;
    in[1].ki.dwFlags = KEYEVENTF_KEYUP;
    SendInput(2, in, sizeof(INPUT));
}

/* A screen rectangle saved as MIRROR-<name>.BMP beside the program. */
static void shot(const char *name, int x, int y, int w, int h) {
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits;
    HDC screen = GetDC(0), dc = CreateCompatibleDC(0);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    BitBlt(dc, 0, 0, w, h, screen, x, y, SRCCOPY);
    GdiFlush();
    char path[MAX_PATH];
    GetModuleFileNameA(0, path, MAX_PATH);
    char *slash = strrchr(path, '\\');
    sprintf(slash ? slash + 1 : path, "MIRROR-%s.BMP", name);
    BITMAPFILEHEADER fh = {0};
    fh.bfType = 0x4D42;
    fh.bfOffBits = sizeof fh + sizeof bi.bmiHeader;
    fh.bfSize = fh.bfOffBits + w * h * 4;
    FILE *f = fopen(path, "wb");
    if (f) {
        fwrite(&fh, sizeof fh, 1, f);
        fwrite(&bi.bmiHeader, sizeof bi.bmiHeader, 1, f);
        fwrite(bits, 4, w * h, f);
        fclose(f);
    }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    ReleaseDC(0, screen);
}

/* A window's client area as it is on the screen (device order, left to
 * right): the columns of rows y0..y1 that are dark (text), and those that
 * are `mark`. */
static void client_spans(HWND hwnd, int y0, int y1, COLORREF mark, int *dark_l, int *dark_r, int *mark_l, int *mark_r, int *width) {
    RECT rc;
    GetClientRect(hwnd, &rc);
    int w = rc.right, h = rc.bottom;
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits;
    HDC wdc = GetDC(hwnd), dc = CreateCompatibleDC(0);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    SetLayout(wdc, 0);
    BitBlt(dc, 0, 0, w, h, wdc, 0, 0, SRCCOPY);
    GdiFlush();
    DWORD want = (GetRValue(mark) << 16) | (GetGValue(mark) << 8) | GetBValue(mark);
    *dark_l = *mark_l = w;
    *dark_r = *mark_r = -1;
    *width = w;
    if (y1 > h)
        y1 = h;
    for (int y = y0; y < y1; y++)
        for (int x = 0; x < w; x++) {
            DWORD c = bits[y * w + x] & 0xFFFFFF;
            int is_dark = (c >> 16) < 0x60 && ((c >> 8) & 0xFF) < 0x60 && (c & 0xFF) < 0x60;
            if (is_dark && c != want) {
                if (x < *dark_l)
                    *dark_l = x;
                if (x > *dark_r)
                    *dark_r = x;
            }
            if (c == want) {
                if (x < *mark_l)
                    *mark_l = x;
                if (x > *mark_r)
                    *mark_r = x;
            }
        }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    ReleaseDC(hwnd, wdc);
}

static HFONT font(const WCHAR *face, int height) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWeight = FW_NORMAL;
    lf.lfQuality = NONANTIALIASED_QUALITY;
    wcscpy(lf.lfFaceName, face);
    return CreateFontIndirectW(&lf);
}

static void text_checks(const WCHAR *face, HFONT hfont, int y) {
    DWORD *pa, *pb;
    HDC a = dib(&pa), b = dib(&pb);
    SelectObject(a, hfont);
    SelectObject(b, hfont);
    const WCHAR *text = L"Hi Lb";
    SIZE size;
    GetTextExtentPoint32W(a, text, 5, &size);
    TextOutW(a, 10, y, text, 5);
    SetLayout(b, LAYOUT_RTL);
    TextOutW(b, 10, y, text, 5);
    int l, r;
    span(pb, y, y + size.cy, &l, &r);
    int al, ar;
    span(pa, y, y + size.cy, &al, &ar);
    printf("%ls TextOutW at 10, width %ld: unmirrored inked %d-%d, mirrored %d-%d\n", face, size.cx, al, ar, l, r);
    /* The run ends at logical 10's mirrored point, LPtoDP's W - 1 - 10:
     * it is the device's [W - 1 - 10 - cx, W - 1 - 10), one to the left
     * of the mirror image of [10, 10 + cx) (#828). */
    int moved = same_moved(pa, pb, y, y + size.cy, (W - 1 - 10 - size.cx) - 10);
    printf("%ls: mirrored text is the unmirrored picture at the mirrored place: %d\n", face, moved);
    check(moved, "text at the mirrored place, not reflected");
    /* TA_RIGHT at W: its run starts at logical W's mirrored point, -1. */
    PatBlt(b, 0, 0, W, H, WHITENESS);
    SetTextAlign(b, TA_RIGHT);
    TextOutW(b, W, y, text, 5);
    SetTextAlign(b, TA_LEFT);
    moved = same_moved(pa, pb, y, y + size.cy, -11);
    printf("%ls TA_RIGHT at %d: one left of the device's left edge: %d\n", face, W, moved);
    check(moved, "TA_RIGHT on a mirrored DC");
    DeleteDC(a);
    DeleteDC(b);
}

/* ---- #828: where exactly text and blits land on a mirrored DC ---------- */

static const WCHAR *const five = L"Hi Lb";
static LONG update_cp_x;
#define GREY RGB(192, 192, 192)

static void t_left(HDC dc, int y) { TextOutW(dc, 10, y, five, 5); }
static void t_opaque(HDC dc, int y) {
    SetBkMode(dc, OPAQUE);
    SetBkColor(dc, GREY);
    TextOutW(dc, 10, y, five, 5);
}
static void t_right_100(HDC dc, int y) {
    SetTextAlign(dc, TA_RIGHT);
    TextOutW(dc, 100, y, five, 5);
}
static void t_right_w(HDC dc, int y) {
    SetTextAlign(dc, TA_RIGHT);
    TextOutW(dc, W, y, five, 5);
}
static void t_center(HDC dc, int y) {
    SetTextAlign(dc, TA_CENTER);
    TextOutW(dc, 100, y, five, 5);
}
static void t_update_cp(HDC dc, int y) {
    MoveToEx(dc, 10, y, 0);
    SetTextAlign(dc, TA_UPDATECP);
    TextOutW(dc, 0, 0, five, 5);
    POINT at;
    GetCurrentPositionEx(dc, &at);
    update_cp_x = at.x;
}
static void t_eto_opaque(HDC dc, int y) {
    RECT r = {20, y, 80, y + 30};
    SetBkColor(dc, GREY);
    ExtTextOutW(dc, 30, y, ETO_OPAQUE, &r, five, 5, 0);
}
static void t_eto_clipped(HDC dc, int y) {
    RECT r = {20, y, 36, y + 30};
    ExtTextOutW(dc, 10, y, ETO_CLIPPED, &r, five, 5, 0);
}
static void t_eto_dx(HDC dc, int y) {
    INT dx[5] = {12, 12, 12, 12, 12};
    ExtTextOutW(dc, 10, y, 0, 0, five, 5, dx);
}
static void t_tabbed(HDC dc, int y) { TabbedTextOutW(dc, 10, y, five, 5, 0, 0, 0); }
static void draw_text(HDC dc, int y, UINT format) {
    RECT r = {20, y, 120, y + 30};
    SetBkMode(dc, OPAQUE);
    SetBkColor(dc, GREY);
    DrawTextW(dc, five, 5, &r, DT_SINGLELINE | DT_NOPREFIX | format);
}
static void t_draw_left(HDC dc, int y) { draw_text(dc, y, DT_LEFT); }
static void t_draw_left_noclip(HDC dc, int y) { draw_text(dc, y, DT_LEFT | DT_NOCLIP); }
static int parity_n;
static void t_left_n(HDC dc, int y) { TextOutW(dc, 10, y, five, parity_n); }
static void t_center_n(HDC dc, int y) {
    SetTextAlign(dc, TA_CENTER);
    TextOutW(dc, 100, y, five, parity_n);
}
static void t_draw_right(HDC dc, int y) { draw_text(dc, y, DT_RIGHT); }
static void t_draw_center(HDC dc, int y) { draw_text(dc, y, DT_CENTER); }
static void t_draw_prefix(HDC dc, int y) {
    RECT r = {20, y, 120, y + 30};
    DrawTextW(dc, L"&Hi Lb", 6, &r, DT_SINGLELINE | DT_LEFT);
}

/* One drawing on an unmirrored and on a mirrored DC: where its ink (the
 * black pixels) and everything it painted lie, and by how much the
 * unmirrored picture is moved to give the mirrored one (9999: it is not
 * the same picture). */
static int un_ink_l, un_ink_r, un_all_l, un_all_r, mi_ink_l, mi_ink_r, mi_all_l, mi_all_r;

static int text_case(const WCHAR *face, HFONT hfont, const char *what, void (*draw)(HDC, int)) {
    DWORD *pa, *pb;
    HDC a = dib(&pa), b = dib(&pb);
    SelectObject(a, hfont);
    SelectObject(b, hfont);
    SetLayout(b, LAYOUT_RTL);
    draw(a, 4);
    draw(b, 4);
    GdiFlush();
    int il, ir, al, ar, jl, jr, bl, br;
    span_of(pa, 0, 60, 0, &il, &ir);
    span(pa, 0, 60, &al, &ar);
    span_of(pb, 0, 60, 0, &jl, &jr);
    span(pb, 0, 60, &bl, &br);
    int shift = find_shift(pa, pb, 0, 60);
    printf("%ls %s: unmirrored ink %d-%d of %d-%d, mirrored ink %d-%d of %d-%d, moved by %d\n", face, what, il, ir, al, ar, jl, jr, bl, br, shift);
    un_ink_l = il, un_ink_r = ir, un_all_l = al, un_all_r = ar;
    mi_ink_l = jl, mi_ink_r = jr, mi_all_l = bl, mi_all_r = br;
    DeleteDC(a);
    DeleteDC(b);
    return shift;
}

static void text_detail(const WCHAR *face, HFONT hfont) {
    HDC dc = CreateCompatibleDC(0);
    SelectObject(dc, hfont);
    SIZE size;
    GetTextExtentPoint32W(dc, five, 5, &size);
    DeleteDC(dc);
    int cx = size.cx;
    printf("%ls: \"Hi Lb\" is %d wide\n", face, cx);
    /* TextOut at x (#828, as Windows Server 2022 and 2025 draw it): the
     * run of logical [l, l + cx) is the device's [W - 1 - l - cx,
     * W - 1 - l), one to the left of its mirror image: it ends at l's
     * mirrored point (LPtoDP's W - 1 - l), its characters left to right. */
    int left = (W - 1 - 10 - cx) - 10;
    check(text_case(face, hfont, "TextOutW at 10", t_left) == left, "TextOut's run ends at the mirrored point");
    int bearing = un_ink_l - 10;
    /* An opaque background is one wider: it covers the mirrored point
     * too, [W - 1 - l - cx, W - l). */
    text_case(face, hfont, "opaque TextOutW at 10", t_opaque);
    check(mi_ink_l - un_ink_l == left && mi_all_l == W - 1 - 10 - cx && mi_all_r == W - 1 - 10, "an opaque background covers the mirrored point too");
    /* TA_RIGHT at x is the run [x - cx, x): it starts at x's mirrored
     * point. */
    int right = text_case(face, hfont, "TA_RIGHT at 100", t_right_100);
    check(right == (W - 1 - 100) - (100 - cx), "TA_RIGHT's run starts at the mirrored point");
    check(text_case(face, hfont, "TA_RIGHT at 200", t_right_w) == -1 - (W - cx), "TA_RIGHT at the width starts one left of the device");
    /* TA_CENTER: the run starts half its width (rounded down) before the
     * mirrored point. */
    text_case(face, hfont, "TA_CENTER at 100", t_center);
    check(mi_ink_l - bearing == W - 1 - 100 - cx / 2, "TA_CENTER: the run starts half its width before the mirrored point");
    update_cp_x = -1;
    int cp = text_case(face, hfont, "TA_UPDATECP from 10", t_update_cp);
    printf("%ls TA_UPDATECP: the current position after it %ld\n", face, update_cp_x);
    check(cp == left && update_cp_x == 10 + cx, "TA_UPDATECP moves the position by the width");
    /* ExtTextOut's rectangle is the mirror image of its pixels, the text
     * one left of its own. */
    text_case(face, hfont, "ETO_OPAQUE [20, 80) at 30", t_eto_opaque);
    check(mi_all_l == W - 80 && mi_all_r == W - 20 - 1 && mi_ink_l - un_ink_l == (W - 1 - 30 - cx) - 30, "ETO_OPAQUE: the rectangle's mirror image, the text one left of its own");
    text_case(face, hfont, "ETO_CLIPPED [20, 36) at 10", t_eto_clipped);
    check(mi_ink_l >= W - 36 && mi_ink_r < W - 20 && mi_ink_r >= mi_ink_l, "ETO_CLIPPED: clipped to the rectangle's mirror image");
    check(text_case(face, hfont, "ExtTextOutW with 12s at 10", t_eto_dx) == (W - 1 - 10 - 60) - 10, "ExtTextOut's widths: the run they make ends at the mirrored point");
    check(text_case(face, hfont, "TabbedTextOutW at 10", t_tabbed) == left, "TabbedTextOut as TextOut");
    /* DrawText puts its line at the exact mirror image of where an
     * unmirrored DC has it (TextOut one further right), clipped to its
     * rectangle; the background still one wider than the line. */
    check(text_case(face, hfont, "DrawTextW DT_LEFT in [20, 120)", t_draw_left) == W - cx - 2 * 20, "DrawText DT_LEFT: the line's exact mirror image, the background clipped to the rectangle");
    text_case(face, hfont, "DrawTextW DT_RIGHT in [20, 120)", t_draw_right);
    int moved = W - cx - 2 * un_all_l;
    check(mi_ink_l - un_ink_l == moved && mi_all_l == un_all_l + moved && mi_all_r == un_all_r + moved + 1, "DrawText DT_RIGHT: the line's exact mirror image, its background one wider");
    text_case(face, hfont, "DrawTextW DT_CENTER in [20, 120)", t_draw_center);
    moved = W - cx - 2 * un_all_l;
    check(mi_ink_l - un_ink_l == moved && mi_all_l == un_all_l + moved && mi_all_r == un_all_r + moved + 1, "DrawText DT_CENTER: the line's exact mirror image, its background one wider");
    check(text_case(face, hfont, "DrawTextW &Hi Lb in [20, 120)", t_draw_prefix) == W - cx - 2 * 20, "DrawText's underlined prefix moves with its line");
    /* DT_NOCLIP: the background's extra column shows. */
    text_case(face, hfont, "DrawTextW DT_LEFT | DT_NOCLIP in [20, 120)", t_draw_left_noclip);
    check(mi_ink_l - un_ink_l == W - cx - 2 * 20 && mi_all_l == W - 20 - cx && mi_all_r == W - 20, "DrawText DT_NOCLIP: the background one wider");
    /* Where TA_CENTER puts runs of odd and even widths (not checked). */
    HDC measure = CreateCompatibleDC(0);
    SelectObject(measure, hfont);
    for (parity_n = 1; parity_n <= 4; parity_n++) {
        SIZE part;
        GetTextExtentPoint32W(measure, five, parity_n, &part);
        printf("%ls: %d characters are %ld wide\n", face, parity_n, part.cx);
        text_case(face, hfont, "  TextOutW at 10", t_left_n);
        text_case(face, hfont, "  TA_CENTER at 100", t_center_n);
    }
    DeleteDC(measure);
}

static HDC strip(int width, DWORD **bits, BITMAPINFO *bi) {
    memset(bi, 0, sizeof *bi);
    bi->bmiHeader.biSize = sizeof bi->bmiHeader;
    bi->bmiHeader.biWidth = width;
    bi->bmiHeader.biHeight = -1;
    bi->bmiHeader.biPlanes = 1;
    bi->bmiHeader.biBitCount = 32;
    HDC dc = CreateCompatibleDC(0);
    SelectObject(dc, CreateDIBSection(dc, bi, DIB_RGB_COLORS, (void **)bits, 0, 0));
    return dc;
}

static void blit_detail(void) {
    DWORD *bits, *plain_bits, *sbits, *mbits;
    BITMAPINFO bi, mbi;
    HDC dc = dib(&bits), plain = dib(&plain_bits);
    HDC src = strip(4, &sbits, &bi), msrc = strip(8, &mbits, &mbi);
    static const DWORD colors[8] = {0xFF0000, 0x00FF00, 0x0000FF, 0x000000, 0x00FFFF, 0xFF00FF, 0xFFFF00, 0x808080};
    memcpy(sbits, colors, 4 * sizeof(DWORD));
    memcpy(mbits, colors, 8 * sizeof(DWORD));
    GdiFlush();
    int y = 0;
    /* (#828, as Windows Server 2022 and 2025 draw them.) A blit's
     * rectangle is the mirror image of its pixels and its picture is
     * reflected. With LAYOUT_BITMAPORIENTATIONPRESERVED BitBlt and
     * StretchBlt from an unmirrored DC keep the picture as it is, ending
     * at the mirrored point (one left of the mirror image); the flag
     * changes nothing else: not StretchDIBits (reflected), not
     * SetDIBitsToDevice (never reflected), not a blit from a mirrored DC,
     * and nothing as the source's. */
    for (int preserved = 0; preserved < 2; preserved++) {
        const char *p = preserved ? "preserved " : "";
        SetLayout(dc, LAYOUT_RTL | (preserved ? LAYOUT_BITMAPORIENTATIONPRESERVED : 0));
#define ROW(what, plain_row, preserved_row)                                             \
    GdiFlush();                                                                         \
    printf("%s%s: device 176.. %s\n", p, what, letters(bits, y, 176, 200));             \
    want = preserved ? preserved_row : plain_row;                                       \
    if (want)                                                                           \
        check(strcmp(letters(bits, y, 176, 200), want) == 0, what);                     \
    y++
        const char *want;
        BitBlt(dc, 0, y, 4, 1, src, 0, 0, SRCCOPY);
        ROW("BitBlt RGBK to 0", "....................KBGR", "...................RGBK.");
        BitBlt(dc, 10, y, 4, 1, src, 0, 0, SRCCOPY);
        ROW("BitBlt RGBK to 10", "..........KBGR..........", ".........RGBK...........");
        StretchBlt(dc, 10, y, 8, 1, src, 0, 0, 4, 1, SRCCOPY);
        ROW("StretchBlt RGBK to [10, 18)", "......KKBBGGRR..........", ".....RRGGBBKK...........");
        /* (A negative width: not checked, Windows covers [11, 19) with it
         * on an unmirrored DC too.) */
        StretchBlt(dc, 18, y, -8, 1, src, 0, 0, 4, 1, SRCCOPY);
        ROW("StretchBlt RGBK to 18, width -8", (const char *)0, (const char *)0);
        PatBlt(dc, 10, y, 4, 1, BLACKNESS);
        ROW("PatBlt [10, 14)", "..........KKKK..........", "..........KKKK..........");
        SetDIBitsToDevice(dc, 10, y, 4, 1, 0, 0, 0, 1, sbits, &bi, DIB_RGB_COLORS);
        ROW("SetDIBitsToDevice RGBK to 10", "..........RGBK..........", "..........RGBK..........");
        StretchDIBits(dc, 10, y, 4, 1, 0, 0, 4, 1, sbits, &bi, DIB_RGB_COLORS, SRCCOPY);
        ROW("StretchDIBits RGBK to 10", "..........KBGR..........", "..........KBGR..........");
        StretchDIBits(dc, 10, y, 8, 1, 0, 0, 4, 1, sbits, &bi, DIB_RGB_COLORS, SRCCOPY);
        ROW("StretchDIBits RGBK to [10, 18)", "......KKBBGGRR..........", "......KKBBGGRR..........");
        /* From a mirrored source (RGBKCMY?, its logical 0 the grey). */
        SetLayout(msrc, LAYOUT_RTL);
        BitBlt(dc, 10, y, 4, 1, msrc, 0, 0, SRCCOPY);
        ROW("BitBlt a mirrored RGBKCMY?'s [0, 4) to 10", "..........CMY?..........", "..........CMY?..........");
        SetLayout(msrc, LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED);
        BitBlt(dc, 10, y, 4, 1, msrc, 0, 0, SRCCOPY);
        ROW("BitBlt a preserved mirrored RGBKCMY?'s [0, 4) to 10", "..........CMY?..........", "..........CMY?..........");
        SetLayout(msrc, LAYOUT_RTL);
        StretchBlt(dc, 10, y, 8, 1, msrc, 0, 0, 4, 1, SRCCOPY);
        ROW("StretchBlt a mirrored RGBKCMY?'s [0, 4) to [10, 18)", (const char *)0, (const char *)0);
#undef ROW
    }
    StretchBlt(plain, 18, 10, -8, 1, src, 0, 0, 4, 1, SRCCOPY);
    GdiFlush();
    printf("an unmirrored DC's StretchBlt RGBK to 18, width -8: device 8.. %s\n", letters(plain_bits, 10, 8, 22));
    StretchBlt(plain, 10, 11, 8, 1, src, 4, 0, -4, 1, SRCCOPY);
    GdiFlush();
    printf("an unmirrored DC's StretchBlt to [10, 18) of RGBK from 4, width -4: device 8.. %s\n", letters(plain_bits, 11, 8, 22));
    /* A mirrored source read by an unmirrored DC. */
    int py = 0;
    for (int preserved = 0; preserved < 2; preserved++) {
        SetLayout(msrc, LAYOUT_RTL | (preserved ? LAYOUT_BITMAPORIENTATIONPRESERVED : 0));
        BitBlt(plain, 0, py, 4, 1, msrc, 0, 0, SRCCOPY);
        GdiFlush();
        printf("an unmirrored DC's BitBlt of a %smirrored RGBKCMY?'s [0, 4): %s\n", preserved ? "preserved " : "", letters(plain_bits, py, 0, 8));
        check(strcmp(letters(plain_bits, py, 0, 8), "?YMC....") == 0, "a mirrored source's [0, 4) is its last four pixels, reflected");
        py++;
        BitBlt(plain, 0, py, 4, 1, msrc, 1, 0, SRCCOPY);
        GdiFlush();
        printf("an unmirrored DC's BitBlt of a %smirrored RGBKCMY?'s [1, 5): %s\n", preserved ? "preserved " : "", letters(plain_bits, py, 0, 8));
        check(strcmp(letters(plain_bits, py, 0, 8), "YMCK....") == 0, "a mirrored source's [1, 5), reflected");
        py++;
        StretchBlt(plain, 0, py, 8, 1, msrc, 0, 0, 4, 1, SRCCOPY);
        GdiFlush();
        printf("an unmirrored DC's StretchBlt of a %smirrored RGBKCMY?'s [0, 4) to 8: %s\n", preserved ? "preserved " : "", letters(plain_bits, py, 0, 8));
        check(strcmp(letters(plain_bits, py, 0, 8), "??YYMMCC") == 0, "a mirrored source stretched, reflected");
        py++;
    }
    DeleteDC(src);
    DeleteDC(msrc);
    DeleteDC(dc);
    DeleteDC(plain);
}

static void memory_dc_checks(HDC dc, DWORD *bits) {
    char row[256];
    check(GetLayout(dc) == 0, "GetLayout: 0 at first");
    DWORD old = SetLayout(dc, LAYOUT_RTL);
    printf("SetLayout old %lu, GetLayout %lu, GetMapMode %d\n", old, GetLayout(dc), GetMapMode(dc));
    check(old == 0 && GetLayout(dc) == LAYOUT_RTL, "SetLayout and GetLayout");
    check(GetMapMode(dc) == MM_ANISOTROPIC, "GetMapMode: MM_ANISOTROPIC on a mirrored MM_TEXT DC");
    POINT org;
    GetViewportOrgEx(dc, &org);
    check(org.x == 0 && org.y == 0, "the viewport origin reads back as set");

    POINT p[2] = {{0, 0}, {5, 1}};
    LPtoDP(dc, p, 2);
    printf("LPtoDP (0,0) (5,1): (%ld,%ld) (%ld,%ld)\n", p[0].x, p[0].y, p[1].x, p[1].y);
    check(p[0].x == W - 1 && p[1].x == W - 6 && p[1].y == 1, "LPtoDP: x' = width - 1 - x");
    DPtoLP(dc, p, 2);
    check(p[0].x == 0 && p[1].x == 5, "DPtoLP undoes it");

    /* Row 0: a pixel at logical 0. */
    SetPixel(dc, 0, 0, RGB(255, 0, 0));
    inked(bits, 0, row);
    printf("SetPixel(0, 0): row 0 inked %s\n", row);
    check(strcmp(row, "199-199") == 0, "a pixel at logical 0 is the rightmost");
    check(GetPixel(dc, 0, 0) == RGB(255, 0, 0), "GetPixel reads it back at logical 0");

    /* Rows 2..3: a 2-pixel line from 0 to 20. */
    HPEN pen = CreatePen(PS_SOLID, 1, RGB(0, 0, 255));
    HGDIOBJ oldpen = SelectObject(dc, pen);
    MoveToEx(dc, 0, 2, 0);
    LineTo(dc, 20, 2);
    SelectObject(dc, oldpen);
    inked(bits, 2, row);
    printf("LineTo 0..20: row 2 inked %s\n", row);
    check(strcmp(row, "180-199") == 0, "the line's mirror image");

    /* Rows 4..9: FillRect [10, 40). */
    RECT rc = {10, 4, 40, 10};
    HBRUSH green = CreateSolidBrush(RGB(0, 160, 0));
    FillRect(dc, &rc, green);
    inked(bits, 5, row);
    printf("FillRect [10, 40): row 5 inked %s\n", row);
    check(strcmp(row, "160-189") == 0, "FillRect's mirror image");

    /* Rows 12..19: Rectangle with a black pen and a yellow brush. */
    HBRUSH yellow = CreateSolidBrush(RGB(255, 220, 0));
    HGDIOBJ oldbrush = SelectObject(dc, yellow);
    Rectangle(dc, 50, 12, 90, 20);
    SelectObject(dc, oldbrush);
    inked(bits, 15, row);
    printf("Rectangle [50, 90): row 15 inked %s\n", row);
    check(strcmp(row, "110-149") == 0, "Rectangle's mirror image");

    /* Rows 22..25: a 4-pixel bitmap (red, green, blue, black) BitBlt. */
    DWORD *sbits;
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 4;
    bi.bmiHeader.biHeight = -1;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    HDC src = CreateCompatibleDC(0);
    HBITMAP sbmp = CreateDIBSection(src, &bi, DIB_RGB_COLORS, (void **)&sbits, 0, 0);
    SelectObject(src, sbmp);
    sbits[0] = 0xFF0000;
    sbits[1] = 0x00FF00;
    sbits[2] = 0x0000FF;
    sbits[3] = 0x000000;
    GdiFlush();
    BitBlt(dc, 0, 22, 4, 1, src, 0, 0, SRCCOPY);
    GdiFlush();
    DWORD *r = bits + 22 * W + W - 4;
    printf("BitBlt to logical 0: device %d.. %06lx %06lx %06lx %06lx\n", W - 4, r[0] & 0xFFFFFF, r[1] & 0xFFFFFF, r[2] & 0xFFFFFF, r[3] & 0xFFFFFF);
    check((r[0] & 0xFFFFFF) == 0 && (r[3] & 0xFFFFFF) == 0xFF0000, "BitBlt reflects the picture");
    SetLayout(dc, LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED);
    BitBlt(dc, 0, 23, 4, 1, src, 0, 0, SRCCOPY);
    GdiFlush();
    r = bits + 23 * W + W - 4;
    printf("LAYOUT_BITMAPORIENTATIONPRESERVED: device %d.. %06lx %06lx %06lx %06lx\n", W - 4, r[0] & 0xFFFFFF, r[1] & 0xFFFFFF, r[2] & 0xFFFFFF, r[3] & 0xFFFFFF);
    /* The picture ends at logical 0's mirrored point, W - 1: one to the
     * left of the mirror image of [0, 4), its last column off (#828). */
    check((r[0] & 0xFFFFFF) == 0x00FF00 && (r[2] & 0xFFFFFF) == 0 && (r[3] & 0xFFFFFF) == WHITE, "the flag keeps its orientation, ending at the mirrored point");
    SetLayout(dc, LAYOUT_RTL);
    /* The bitmap stretched big for the picture: rows 26..41. */
    StretchBlt(dc, 100, 26, 40, 16, src, 0, 0, 4, 1, SRCCOPY);
    GdiFlush();
    r = bits + 30 * W + W - 140;
    printf("StretchBlt to logical [100, 140): device %d is %06lx, %d is %06lx\n", W - 140, r[0] & 0xFFFFFF, W - 101, r[39] & 0xFFFFFF);
    check((r[0] & 0xFFFFFF) == 0 && (r[39] & 0xFFFFFF) == 0xFF0000, "StretchBlt reflects the picture");
    DeleteDC(src);

    /* Text for the picture, rows 44..: TrueType and System. */
    HFONT tt = font(L"Arial", -16);
    HGDIOBJ oldfont = SelectObject(dc, tt);
    TextOutW(dc, 10, 44, L"Mirrored: abc 123", 17);
    SelectObject(dc, GetStockObject(SYSTEM_FONT));
    TextOutW(dc, 10, 64, L"System font", 11);
    SelectObject(dc, oldfont);

    /* Clipping: IntersectClipRect [0, 30) and GetClipBox. */
    SaveDC(dc);
    IntersectClipRect(dc, 0, 84, 30, 90);
    RECT box;
    GetClipBox(dc, &box);
    printf("GetClipBox after IntersectClipRect [0, 30): %ld %ld %ld %ld\n", box.left, box.top, box.right, box.bottom);
    check(box.left == 0 && box.right == 30, "the clip box in mirrored logical units");
    RECT all = {0, 84, W, 90};
    FillRect(dc, &all, green);
    RestoreDC(dc, -1);
    inked(bits, 86, row);
    printf("FillRect clipped to [0, 30): row 86 inked %s\n", row);
    check(strcmp(row, "170-199") == 0, "clipped to the mirror image");
    check(GetLayout(dc) == LAYOUT_RTL, "RestoreDC keeps the layout");
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_PAINT) {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(hwnd, &ps);
        printf("WM_PAINT: BeginPaint's DC layout %lu\n", GetLayout(dc));
        EndPaint(hwnd, &ps);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void window_checks(HDC canvas) {
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"MirrorWindow";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    RegisterClassW(&wc);
    HWND hwnd = CreateWindowExW(WS_EX_LAYOUTRTL, L"MirrorWindow", L"Mirrored", WS_POPUP | WS_VISIBLE, 0, 0, W, 40, 0, 0, wc.hInstance, 0);
    HWND child = CreateWindowExW(0, L"STATIC", L"", WS_CHILD | WS_VISIBLE, 0, 0, 10, 10, hwnd, 0, wc.hInstance, 0);
    HWND plain = CreateWindowExW(WS_EX_NOINHERITLAYOUT, L"MirrorWindow", L"Plain", WS_POPUP, 0, 0, 50, 50, 0, 0, wc.hInstance, 0);
    HWND plain_child = CreateWindowExW(0, L"STATIC", L"", WS_CHILD, 0, 0, 10, 10, plain, 0, wc.hInstance, 0);
    UpdateWindow(hwnd);
    printf("child ex style LAYOUTRTL %d, child of a plain parent %d\n", (GetWindowLongW(child, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0,
           (GetWindowLongW(plain_child, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0);
    check((GetWindowLongW(child, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0, "a child inherits WS_EX_LAYOUTRTL");
    check((GetWindowLongW(plain_child, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) == 0, "a plain window's child does not");
    DestroyWindow(child);
    RECT client;
    GetClientRect(hwnd, &client);
    HDC dc = GetDC(hwnd);
    printf("GetDC of a WS_EX_LAYOUTRTL window: layout %lu, client width %ld\n", GetLayout(dc), client.right);
    check(GetLayout(dc) == LAYOUT_RTL, "a WS_EX_LAYOUTRTL window's DC is mirrored");
    RECT rc = {0, 0, 30, 20};
    HBRUSH red = CreateSolidBrush(RGB(200, 0, 0));
    FillRect(dc, &rc, red);
    HFONT tt = font(L"Arial", -16);
    SelectObject(dc, tt);
    SetBkMode(dc, TRANSPARENT);
    TextOutW(dc, 40, 10, L"RTL window", 10);
    SetLayout(dc, 0);
    COLORREF right = GetPixel(dc, client.right - 1, 5), left = GetPixel(dc, 0, 5);
    printf("logical [0, 30) filled: device %ld is %06lx, device 0 is %06lx\n", client.right - 1, right, left);
    check(right == RGB(200, 0, 0) && left != RGB(200, 0, 0), "the window DC is mirrored in its client width");
    /* The client area into the picture, below the memory DC's drawing
     * (the canvas unmirrored for the copy). */
    DWORD layout = SetLayout(canvas, 0);
    BitBlt(canvas, 0, H - 50, W, 40, dc, 0, 0, SRCCOPY);
    SetLayout(canvas, layout);
    ReleaseDC(hwnd, dc);
    DestroyWindow(hwnd);
    DestroyWindow(plain);
}

static void uniscribe_checks(void) {
    DWORD *pa, *pb;
    HDC a = dib(&pa), b = dib(&pb);
    HFONT f = font(L"Segoe UI", -16);
    SelectObject(a, f);
    SelectObject(b, f);
    /* "ab אב": in a right-to-left paragraph "ab" is at the right. */
    const WCHAR *mixed = L"ab \x05d0\x05d1";
    int x0[4];
    DWORD flags[4] = {0, SSA_RTL, SSA_LAYOUTRTL, SSA_LAYOUTRTL | SSA_RTL};
    for (int i = 0; i < 4; i++) {
        SCRIPT_STRING_ANALYSIS ssa;
        HRESULT hr = ScriptStringAnalyse(a, mixed, 5, 5 * 2 + 16, -1, SSA_GLYPHS | SSA_FALLBACK | flags[i], 0, 0, 0, 0, 0, 0, &ssa);
        x0[i] = -1;
        if (hr == S_OK) {
            ScriptStringCPtoX(ssa, 0, FALSE, &x0[i]);
            ScriptStringFree(&ssa);
        }
        printf("flags %08lx: hr %08lx, 'a' leading edge at %d\n", flags[i], hr, x0[i]);
    }
    check(x0[1] > x0[0], "SSA_RTL puts ab at the right");
    check(x0[2] == x0[1], "SSA_LAYOUTRTL: right to left as SSA_RTL");
    check(x0[3] == x0[0], "SSA_LAYOUTRTL | SSA_RTL: left to right");

    /* ScriptStringOut on a mirrored DC: the unmirrored picture at the
     * mirrored place, a selection included. */
    const WCHAR *text = L"Hello world";
    SCRIPT_STRING_ANALYSIS sa, sb;
    ScriptStringAnalyse(a, text, 11, 11 * 2 + 16, -1, SSA_GLYPHS, 0, 0, 0, 0, 0, 0, &sa);
    SetLayout(b, LAYOUT_RTL);
    ScriptStringAnalyse(b, text, 11, 11 * 2 + 16, -1, SSA_GLYPHS | SSA_LAYOUTRTL, 0, 0, 0, 0, 0, 0, &sb);
    ScriptStringOut(sa, 0, 10, 0, 0, 2, 7, FALSE);
    SetTextAlign(b, TA_RIGHT);
    ScriptStringOut(sb, W, 10, 0, 0, 2, 7, FALSE);
    GdiFlush();
    int shift = find_shift(pa, pb, 0, 40);
    int il, ir, al, ar, jl, jr, bl, br;
    span_of(pa, 0, 40, 0, &il, &ir);
    span(pa, 0, 40, &al, &ar);
    span_of(pb, 0, 40, 0, &jl, &jr);
    span(pb, 0, 40, &bl, &br);
    printf("ScriptStringOut with [2, 7) selected: unmirrored at 0 black %d-%d of %d-%d; mirrored (TA_RIGHT at %d) black %d-%d of %d-%d, moved by %d\n", il, ir, al, ar, W, jl, jr, bl, br, shift);
    for (int yy = 12; yy < 26; yy += 6) {
        char ra[256], rb[256];
        inked(pa, yy, ra);
        inked(pb, yy, rb);
        printf("  row %d: unmirrored %s; mirrored %s\n", yy, ra, rb);
    }
    PatBlt(a, 0, 0, W, H, WHITENESS);
    PatBlt(b, 0, 0, W, H, WHITENESS);
    ScriptStringOut(sa, 0, 10, 0, 0, 0, 0, FALSE);
    ScriptStringOut(sb, W, 10, 0, 0, 0, 0, FALSE);
    GdiFlush();
    int plain_shift = find_shift(pa, pb, 0, 40);
    span(pa, 0, 40, &al, &ar);
    span(pb, 0, 40, &bl, &br);
    printf("ScriptStringOut with no selection: unmirrored at 0 inked %d-%d; mirrored (TA_RIGHT at %d) inked %d-%d, moved by %d\n", al, ar, W, bl, br, plain_shift);
    SetTextAlign(b, TA_LEFT);
    PatBlt(b, 0, 0, W, H, WHITENESS);
    ScriptStringOut(sb, 0, 10, 0, 0, 0, 0, FALSE);
    GdiFlush();
    span(pb, 0, 40, &bl, &br);
    printf("ScriptStringOut with no selection, mirrored, TA_LEFT at 0: inked %d-%d, moved by %d\n", bl, br, find_shift(pa, pb, 0, 40));
    PatBlt(b, 0, 0, W, H, WHITENESS);
    ScriptStringOut(sb, 0, 10, 0, 0, 2, 7, FALSE);
    GdiFlush();
    span_of(pb, 0, 40, 0, &jl, &jr);
    span(pb, 0, 40, &bl, &br);
    printf("ScriptStringOut with [2, 7) selected, mirrored, TA_LEFT at 0: black %d-%d of %d-%d\n", jl, jr, bl, br);
    {
        /* The selection's background (COLOR_HIGHLIGHT) in each picture. */
        COLORREF hi = GetSysColor(COLOR_HIGHLIGHT);
        DWORD want = (GetRValue(hi) << 16) | (GetGValue(hi) << 8) | GetBValue(hi);
        int hl, hr, ml, mr, nl, nr;
        PatBlt(a, 0, 0, W, H, WHITENESS);
        ScriptStringOut(sa, 0, 10, 0, 0, 2, 7, FALSE);
        GdiFlush();
        span_of(pa, 0, 40, want, &hl, &hr);
        span_of(pb, 0, 40, want, &ml, &mr);
        PatBlt(b, 0, 0, W, H, WHITENESS);
        SetTextAlign(b, TA_RIGHT);
        ScriptStringOut(sb, W, 10, 0, 0, 2, 7, FALSE);
        GdiFlush();
        span_of(pb, 0, 40, want, &nl, &nr);
        printf("ScriptStringOut's selection background: unmirrored %d-%d; mirrored, TA_LEFT at 0: %d-%d; mirrored, TA_RIGHT at %d: %d-%d\n", hl, hr, ml, mr, W, nl, nr);
        /* (As Windows: the selection's rectangle is where the unmirrored
         * one is from the reference point, mirrored as a rectangle: not
         * over the selected characters, and off the DC from TA_RIGHT's
         * point at its width.) */
        check(hr > hl, "ScriptStringOut highlights the selection on an unmirrored DC");
        check(ml == W - 1 - hr && mr == W - 1 - hl, "on a mirrored DC the selection's rectangle is the mirror image of the unmirrored one's");
        check(nr < nl, "from the point at the DC's width it is off the DC");
    }
    check(plain_shift == -1, "ScriptStringOut on a mirrored DC");
    ScriptStringFree(&sa);
    ScriptStringFree(&sb);
    DeleteDC(a);
    DeleteDC(b);
}

/* ---- #811: mirrored windows ------------------------------------------ */

static HWND form_button, form_edit;
static int button_clicks, form_click_x = -1, form_click_y = -1, edit_focused;
static int box_seen, box_mirrored = -1, box_text_right = -1;

static LRESULT CALLBACK form_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_COMMAND:
        if (LOWORD(wp) == 101 && HIWORD(wp) == BN_CLICKED) {
            button_clicks++;
            printf("form: button clicked\n");
        }
        if (LOWORD(wp) == 102 && HIWORD(wp) == EN_SETFOCUS)
            edit_focused = 1;
        return 0;
    case WM_LBUTTONDOWN:
        form_click_x = (short)LOWORD(lp);
        form_click_y = (short)HIWORD(lp);
        printf("form: WM_LBUTTONDOWN at %d,%d\n", form_click_x, form_click_y);
        return 0;
    case WM_PAINT: {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(hwnd, &ps);
        RECT mark = {0, 0, 8, 8};
        HBRUSH red = CreateSolidBrush(RGB(255, 0, 0));
        FillRect(dc, &mark, red);
        DeleteObject(red);
        EndPaint(hwnd, &ps);
        return 0;
    }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

/* Messages until done() or `ms` pass. */
static void pump(int (*done)(void), DWORD ms) {
    DWORD start = GetTickCount();
    UINT_PTR timer = SetTimer(0, 0, 50, 0);
    MSG m;
    while (!done() && GetTickCount() - start < ms && GetMessageW(&m, 0, 0, 0) > 0) {
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
    KillTimer(0, timer);
}

static int form_done(void) { return button_clicks && form_click_x >= 0 && edit_focused; }

static void form_checks(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = form_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"MirrorForm";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    /* A frameless 300 x 200 form at (100, 100): its client area is its
     * window, the arithmetic plain. */
    HWND form = CreateWindowExW(WS_EX_LAYOUTRTL, L"MirrorForm", L"MirrorForm", WS_POPUP | WS_VISIBLE, 100, 100, 300, 200, 0, 0, inst, 0);
    form_button = CreateWindowExW(0, L"BUTTON", L"OK", WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON, 10, 10, 80, 24, form, (HMENU)101, inst, 0);
    form_edit = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"edit", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 50, 120, 22, form, (HMENU)102, inst, 0);
    CreateWindowExW(0, L"STATIC", L"Label", WS_CHILD | WS_VISIBLE, 10, 90, 100, 20, form, (HMENU)103, inst, 0);
    SetForegroundWindow(form);
    UpdateWindow(form);

    RECT rc;
    GetWindowRect(form_button, &rc);
    printf("button GetWindowRect: %ld %ld %ld %ld\n", rc.left, rc.top, rc.right, rc.bottom);
    check(rc.left == 310 && rc.right == 390 && rc.top == 110, "a mirrored parent's child at x 10 from its right edge");
    int mapped = MapWindowPoints(0, form, (POINT *)&rc, 2);
    printf("MapWindowPoints(NULL, form, rect, 2): %ld %ld %ld %ld, returned %d,%d\n", rc.left, rc.top, rc.right, rc.bottom, (short)LOWORD(mapped), (short)HIWORD(mapped));
    check(rc.left == 10 && rc.top == 10 && rc.right == 90 && rc.bottom == 34, "MapWindowPoints gives the rectangle back, left and right swapped");
    POINT one = {310, 110};
    MapWindowPoints(0, form, &one, 1);
    printf("MapWindowPoints one point (310,110): %ld,%ld\n", one.x, one.y);
    check(one.x == 90 && one.y == 10, "one point mirrored, not swapped");
    POINT origin = {0, 0}, back = {380, 105};
    ClientToScreen(form, &origin);
    ScreenToClient(form, &back);
    printf("ClientToScreen (0,0): %ld,%ld; ScreenToClient (380,105): %ld,%ld\n", origin.x, origin.y, back.x, back.y);
    check(origin.x == 400 && origin.y == 100, "client x 0 is the client area's right edge");
    check(back.x == 20 && back.y == 5, "ScreenToClient: x from the right edge");
    POINT in_button = {15, 15}, in_form = {200, 15}, on_screen = {350, 120};
    HWND at_button = ChildWindowFromPoint(form, in_button), at_form = ChildWindowFromPoint(form, in_form), under = WindowFromPoint(on_screen);
    printf("ChildWindowFromPoint (15,15) button %d, (200,15) form %d; WindowFromPoint (350,120) button %d\n", at_button == form_button, at_form == form, under == form_button);
    check(at_button == form_button && at_form == form, "ChildWindowFromPoint in client coordinates");
    check(under == form_button, "WindowFromPoint finds the child where it is");
    printf("edit ex style LAYOUTRTL %d\n", (GetWindowLongW(form_edit, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0);

    /* The script clicks the button (350, 120), the edit (330, 160) and
     * the form at (120, 280). */
    printf("form: waiting for clicks\n");
    fflush(stdout);
    shot("FORM", 0, 0, 640, 480);
    if (self_drive) {
        click_at(350, 120);
        click_at(330, 160);
        click_at(120, 280);
    }
    pump(form_done, 30000);
    printf("form: button clicks %d, edit focused %d, click at %d,%d\n", button_clicks, edit_focused || GetFocus() == form_edit, form_click_x, form_click_y);
    check(button_clicks == 1, "a click on the button where it shows");
    check(edit_focused || GetFocus() == form_edit, "a click on the edit focuses it");
    check(form_click_x == 280 && form_click_y == 180, "WM_LBUTTONDOWN's x from the right edge");
    DestroyWindow(form);
}

static const DLGTEMPLATE *build_template(DWORD ex_style, DWORD style, int id);
static INT_PTR CALLBACK dialog_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp);
static HWND dialog;

static void process_layout_checks(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    DWORD layout = 99;
    BOOL got = GetProcessDefaultLayout(&layout);
    check(got && layout == 0, "GetProcessDefaultLayout: 0 at first");
    SetLastError(0);
    BOOL bad = SetProcessDefaultLayout(2);
    DWORD error = GetLastError();
    DWORD after_two = 99;
    GetProcessDefaultLayout(&after_two);
    printf("SetProcessDefaultLayout(2): returned %d, last error %lu, the layout then %lu\n", bad, error, after_two);
    check(bad && after_two == 2, "SetProcessDefaultLayout(2) is taken");
    for (DWORD value = 4; value; value = value == 4 ? 8 : value == 8 ? 0x80000000 : 0) {
        SetLastError(0);
        BOOL ok = SetProcessDefaultLayout(value);
        DWORD e = GetLastError(), now = 99;
        GetProcessDefaultLayout(&now);
        printf("SetProcessDefaultLayout(%lx): returned %d, last error %lu, the layout then %lx\n", value, ok, e, now);
        if (value == 4)
            check(ok && now == 4, "SetProcessDefaultLayout(4) is taken");
        else
            check(!ok && e == ERROR_INVALID_PARAMETER && now == 4, "SetProcessDefaultLayout(8 and above): ERROR_INVALID_PARAMETER, the layout kept");
    }
    SetProcessDefaultLayout(0);
    check(SetProcessDefaultLayout(LAYOUT_RTL), "SetProcessDefaultLayout(LAYOUT_RTL)");
    GetProcessDefaultLayout(&layout);
    HWND top = CreateWindowExW(0, L"MirrorForm", L"Default", WS_POPUP, 0, 0, 50, 50, 0, 0, inst, 0);
    HWND owned = CreateWindowExW(0, L"MirrorForm", L"Owned", WS_POPUP, 0, 0, 50, 50, top, 0, inst, 0);
    int top_rtl = (GetWindowLongW(top, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0, owned_rtl = (GetWindowLongW(owned, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0;
    SetProcessDefaultLayout(0);
    HWND after = CreateWindowExW(0, L"MirrorForm", L"After", WS_POPUP, 0, 0, 50, 50, 0, 0, inst, 0);
    int after_rtl = (GetWindowLongW(after, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0;
    printf("SetProcessDefaultLayout: layout %lu, no parent %d, owned %d, after 0 %d\n", layout, top_rtl, owned_rtl, after_rtl);
    /* Dialogs made while the default layout is LAYOUT_RTL. */
    SetProcessDefaultLayout(LAYOUT_RTL);
    HWND d1 = CreateDialogIndirectParamW(inst, build_template(0, WS_POPUP | WS_CAPTION | DS_MODALFRAME, IDCANCEL), 0, dialog_proc, 0);
    HWND overlapped = CreateWindowExW(0, L"MirrorForm", L"Overlapped", WS_OVERLAPPEDWINDOW, 0, 0, 50, 50, 0, 0, inst, 0);
    HWND d2 = CreateDialogIndirectParamW(inst, build_template(0, WS_POPUP | WS_CAPTION | DS_MODALFRAME, IDCANCEL), overlapped, dialog_proc, 0);
    HWND message_only = CreateWindowExW(0, L"MirrorForm", L"MessageOnly", 0, 0, 0, 50, 50, HWND_MESSAGE, 0, inst, 0);
    SetProcessDefaultLayout(0);
#define RTL(h) ((h) ? (GetWindowLongW(h, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0 : -1)
    printf("with the default layout LAYOUT_RTL: a dialog with no owner %d (its button %d), an overlapped window %d, a dialog it owns %d, a message-only window %d\n", RTL(d1),
           RTL(d1 ? GetDlgItem(d1, IDCANCEL) : 0), RTL(overlapped), RTL(d2), RTL(message_only));
#undef RTL
    check(d1 && (GetWindowLongW(d1, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) == 0 && d2 && (GetWindowLongW(d2, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) == 0, "dialogs do not take the default layout");
    check((GetWindowLongW(overlapped, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0, "an overlapped window with no parent takes the default layout");
    if (d1)
        DestroyWindow(d1);
    if (d2)
        DestroyWindow(d2);
    DestroyWindow(overlapped);
    DestroyWindow(message_only);
    dialog = 0;
    check(layout == LAYOUT_RTL && top_rtl && !owned_rtl && !after_rtl, "the default layout mirrors windows with no parent or owner");
    DestroyWindow(owned);
    DestroyWindow(top);
    DestroyWindow(after);
}

/* A DLGTEMPLATEEX with WS_EX_LAYOUTRTL and one button (IDCANCEL at 7, 7,
 * 50 x 14 dialog units). */
static WORD dialog_template[256];

static WORD *put_string(WORD *p, const WCHAR *s) {
    do
        *p++ = *s;
    while (*s++);
    return p;
}

static const DLGTEMPLATE *build_template(DWORD ex_style, DWORD style, int id) {
    WORD *p = dialog_template;
    memset(dialog_template, 0, sizeof dialog_template);
    *p++ = 1;      /* dlgVer */
    *p++ = 0xFFFF; /* signature */
    *(DWORD *)p = 0; p += 2;                 /* helpID */
    *(DWORD *)p = ex_style; p += 2;          /* exStyle */
    *(DWORD *)p = style; p += 2;
    *p++ = 1; /* cDlgItems */
    *p++ = 40; *p++ = 40; *p++ = 160; *p++ = 60;
    *p++ = 0; /* menu */
    *p++ = 0; /* class */
    p = put_string(p, L"MirrorDialog");
    if ((ULONG_PTR)p & 2)
        *p++ = 0;
    *(DWORD *)p = 0; p += 2;                 /* helpID */
    *(DWORD *)p = 0; p += 2;                 /* exStyle */
    *(DWORD *)p = WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON; p += 2;
    *p++ = 7; *p++ = 7; *p++ = 50; *p++ = 14;
    *(DWORD *)p = (DWORD)id; p += 2;
    *p++ = 0xFFFF; *p++ = 0x0080; /* Button */
    p = put_string(p, L"Cancel");
    *p++ = 0; /* extra */
    return (const DLGTEMPLATE *)dialog_template;
}

static const DLGTEMPLATE *mirrored_template(void) {
    return build_template(WS_EX_LAYOUTRTL, WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE | DS_MODALFRAME, IDCANCEL);
}

static HWND dialog;

static INT_PTR CALLBACK dialog_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_INITDIALOG)
        return TRUE;
    if (msg == WM_COMMAND && LOWORD(wp) == IDCANCEL) {
        DestroyWindow(hwnd);
        return TRUE;
    }
    if (msg == WM_DESTROY)
        dialog = 0;
    return FALSE;
}

static int dialog_done(void) { return dialog == 0; }

static void dialog_checks(void) {
    dialog = CreateDialogIndirectParamW(GetModuleHandleW(0), mirrored_template(), 0, dialog_proc, 0);
    HWND cancel = GetDlgItem(dialog, IDCANCEL);
    int rtl = (GetWindowLongW(dialog, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0, child_rtl = (GetWindowLongW(cancel, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0;
    RECT want = {7, 7, 57, 21}, rc;
    MapDialogRect(dialog, &want);
    GetWindowRect(cancel, &rc);
    LONG screen_right = rc.right;
    MapWindowPoints(0, dialog, (POINT *)&rc, 2);
    POINT origin = {0, 0};
    ClientToScreen(dialog, &origin);
    printf("RTL dialog: LAYOUTRTL %d, its button %d; button at %ld %ld %ld %ld (template %ld %ld %ld %ld); its right edge %ld from the client's right\n", rtl, child_rtl, rc.left,
           rc.top, rc.right, rc.bottom, want.left, want.top, want.right, want.bottom, origin.x - screen_right);
    check(rtl && child_rtl, "a DLGTEMPLATEEX's WS_EX_LAYOUTRTL mirrors the dialog and its controls");
    check(rc.left == want.left && rc.right == want.right && rc.top == want.top, "the control where its template puts it, in mirrored coordinates");
    check(origin.x - screen_right == want.left, "the control's x measured from the dialog's right edge");
    printf("dialog: waiting for Escape\n");
    fflush(stdout);
    if (self_drive) {
        SetForegroundWindow(dialog);
        spin(500);
        shot("DIALOG", 0, 0, 640, 480);
        press_key(VK_ESCAPE);
    }
    DWORD start = GetTickCount();
    UINT_PTR timer = SetTimer(0, 0, 50, 0);
    MSG m;
    while (dialog && GetTickCount() - start < 30000 && GetMessageW(&m, 0, 0, 0) > 0) {
        if (!IsDialogMessageW(dialog, &m)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    KillTimer(0, timer);
    check(dialog_done(), "Escape closes the dialog");
    if (dialog)
        DestroyWindow(dialog);
}

static HHOOK cbt;

static LRESULT CALLBACK cbt_proc(int code, WPARAM wp, LPARAM lp) {
    if (code == HCBT_ACTIVATE && box_seen) {
        HWND box = (HWND)wp;
        WCHAR title[32] = {0};
        GetWindowTextW(box, title, 32);
        if (wcsncmp(title, L"MirrorBox ", 10) == 0) {
            HWND text = GetDlgItem(box, 0xFFFF);
            RECT b, r = {0};
            GetWindowRect(box, &b);
            if (text)
                GetWindowRect(text, &r);
            printf("message box %ls: ex style %08lx; its text's style %08lx, ex style %08lx, at %ld..%ld of %ld..%ld\n", title + 10, (DWORD)GetWindowLongW(box, GWL_EXSTYLE),
                   text ? (DWORD)GetWindowLongW(text, GWL_STYLE) : 0, text ? (DWORD)GetWindowLongW(text, GWL_EXSTYLE) : 0, r.left - b.left, r.right - b.left, 0L, b.right - b.left);
        }
    }
    if (code == HCBT_ACTIVATE && !box_seen) {
        HWND box = (HWND)wp;
        WCHAR title[32] = {0};
        GetWindowTextW(box, title, 32);
        if (wcscmp(title, L"MirrorBox") == 0) {
            box_seen = 1;
            box_mirrored = (GetWindowLongW(box, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0;
            HWND text = GetDlgItem(box, 0xFFFF);
            box_text_right = text ? (GetWindowLongW(text, GWL_STYLE) & SS_TYPEMASK) == SS_RIGHT : -1;
            /* Its text (at x 60, beside the icon) toward the right. */
            RECT b, r;
            GetWindowRect(box, &b);
            GetWindowRect(text, &r);
            printf("message box: text control at %ld..%ld of %ld..%ld\n", r.left - b.left, r.right - b.left, 0L, b.right - b.left);
            printf("message box: ex style %08lx; its text's style %08lx, ex style %08lx\n", (DWORD)GetWindowLongW(box, GWL_EXSTYLE), (DWORD)GetWindowLongW(text, GWL_STYLE),
                   (DWORD)GetWindowLongW(text, GWL_EXSTYLE));
            check(r.right - b.left > (b.right - b.left) / 2, "the text toward the right of a mirrored box");
        }
    }
    return CallNextHookEx(cbt, code, wp, lp);
}

static void CALLBACK box_enter(HWND hwnd, UINT msg, UINT_PTR id, DWORD time) {
    (void)hwnd;
    (void)msg;
    (void)time;
    KillTimer(0, id);
    shot("BOX", 0, 0, 640, 480);
    press_key(VK_RETURN);
}

static void message_box_checks(void) {
    cbt = SetWindowsHookExW(WH_CBT, cbt_proc, 0, GetCurrentThreadId());
    if (self_drive)
        SetTimer(0, 0, 1000, box_enter);
    printf("message box: waiting for Enter\n");
    fflush(stdout);
    int result = MessageBoxW(0, L"A mirrored message box", L"MirrorBox", MB_OK | MB_ICONINFORMATION | MB_RTLREADING | MB_RIGHT);
    printf("MB_RTLREADING | MB_RIGHT: seen %d, LAYOUTRTL %d, text SS_RIGHT %d, result %d\n", box_seen, box_mirrored, box_text_right, result);
    check(box_seen && box_mirrored == 1, "MB_RTLREADING mirrors the message box");
    /* (SS_LEFT: in a mirrored box that is its right, #828.) */
    check(box_text_right == 0, "a mirrored box's text stays SS_LEFT with MB_RIGHT");
    check(result == IDOK, "Enter is OK");
    /* What each flag does alone (the test's script presses Enter for
     * each). */
    static const struct {
        const WCHAR *text, *title;
        UINT flags;
    } boxes[] = {{L"A right-justified message box", L"MirrorBox MB_RIGHT", MB_RIGHT}, {L"A right-to-left message box", L"MirrorBox MB_RTLREADING", MB_RTLREADING}, {L"A plain message box", L"MirrorBox plain", 0}};
    for (int i = 0; i < 3; i++) {
        if (self_drive)
            SetTimer(0, 0, 1000, box_enter);
        fflush(stdout);
        MessageBoxW(0, boxes[i].text, boxes[i].title, MB_OK | MB_ICONINFORMATION | boxes[i].flags);
    }
    UnhookWindowsHookEx(cbt);
}

/* ---- #821, #822: controls and messages of a mirrored window ------------ */

static HWND ctl, ctl_edit, ctl_edit2, ctl_list, ctl_bar, ctl_scrolled;
static int last_move_x = -1, last_changed_x = -1, last_changing_x = -1, moves, own_scroll[4], bar_scroll[6], own_scrolls, bar_scrolls;
static int log_moves, menu_seen;
static const char *menu_what = "";
static HHOOK mouse_hook, mouse_ll_hook, getmsg_hook;
static POINT hook_pt = {-1, -1}, ll_pt = {-1, -1}, getmsg_pt = {-1, -1};
static LPARAM getmsg_lparam = -1;
static UINT hook_hit;
static int hook_on_ctl;

static const char *name_of(HWND hwnd) {
    static char name[64];
    int id = GetDlgCtrlID(hwnd);
    if (hwnd == ctl)
        return "the window";
    WCHAR cls[32] = {0};
    GetClassNameW(hwnd, cls, 32);
    sprintf(name, "%ls %d", cls, id);
    return name;
}

static RECT popup_rect;
static int popup_rtl;

static void close_menu(void) {
    typedef BOOL(WINAPI * end_menu_fn)(void);
    end_menu_fn end_menu = (end_menu_fn)(void *)GetProcAddress(GetModuleHandleW(L"user32.dll"), "EndMenu");
    if (end_menu)
        end_menu();
    else
        press_key(VK_ESCAPE);
}

static LRESULT CALLBACK ctl_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_MOVE:
        if (log_moves) {
            printf("  %s: WM_MOVE %d,%d\n", name_of(hwnd), (short)LOWORD(lp), (short)HIWORD(lp));
            if (hwnd != ctl) {
                last_move_x = (short)LOWORD(lp);
                moves++;
            }
        }
        break;
    case WM_WINDOWPOSCHANGING:
        if (log_moves) {
            WINDOWPOS *pos = (WINDOWPOS *)lp;
            printf("  %s: WM_WINDOWPOSCHANGING %d,%d %dx%d flags %04x\n", name_of(hwnd), pos->x, pos->y, pos->cx, pos->cy, pos->flags & 0xFFFF);
            if (hwnd != ctl)
                last_changing_x = pos->x;
        }
        break;
    case WM_WINDOWPOSCHANGED:
        if (log_moves) {
            WINDOWPOS *pos = (WINDOWPOS *)lp;
            printf("  %s: WM_WINDOWPOSCHANGED %d,%d %dx%d flags %04x\n", name_of(hwnd), pos->x, pos->y, pos->cx, pos->cy, pos->flags & 0xFFFF);
            if (hwnd != ctl)
                last_changed_x = pos->x;
        }
        break;
    case WM_HSCROLL:
        printf("  %s: WM_HSCROLL code %d from %s\n", name_of(hwnd), LOWORD(wp), lp ? "the scroll bar control" : "its own scroll bar");
        if (lp && bar_scrolls < 6)
            bar_scroll[bar_scrolls++] = LOWORD(wp);
        if (!lp && own_scrolls < 4)
            own_scroll[own_scrolls++] = LOWORD(wp);
        return 0;
    case WM_LBUTTONDOWN:
        printf("  %s: WM_LBUTTONDOWN at %d,%d\n", name_of(hwnd), (short)LOWORD(lp), (short)HIWORD(lp));
        return 0;
    case WM_NOTIFY: {
        NMHDR *hdr = (NMHDR *)lp;
        if (hdr->code == (UINT)NM_CLICK && hdr->hwndFrom == ctl_list) {
            NMITEMACTIVATE *act = (NMITEMACTIVATE *)lp;
            printf("  list view NM_CLICK: item %d, subitem %d, at %ld,%ld\n", act->iItem, act->iSubItem, act->ptAction.x, act->ptAction.y);
        }
        return 0;
    }
    case WM_ENTERIDLE:
        if (wp == MSGF_MENU && !menu_seen) {
            menu_seen = 1;
            HWND popup = (HWND)lp;
            RECT rc, owner;
            WCHAR cls[32] = {0};
            GetWindowRect(popup, &rc);
            GetWindowRect(hwnd, &owner);
            GetClassNameW(popup, cls, 32);
            popup_rect = rc;
            popup_rtl = (GetWindowLongW(popup, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0;
            printf("  %s: popup %ls at %ld..%ld, top %ld (the owner's window %ld..%ld, top %ld), LAYOUTRTL %d\n", menu_what, cls, rc.left, rc.right, rc.top, owner.left, owner.right,
                   owner.top, (GetWindowLongW(popup, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0);
            fflush(stdout);
            close_menu();
        }
        return 0;
    case WM_TIMER:
        if (wp == 77) {
            KillTimer(hwnd, 77);
            if (!menu_seen) {
                menu_seen = 1;
                printf("  %s: no WM_ENTERIDLE in 3 s\n", menu_what);
                fflush(stdout);
                close_menu();
                press_key(VK_ESCAPE);
            }
        }
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static LRESULT CALLBACK mouse_proc(int code, WPARAM wp, LPARAM lp) {
    if (code == HC_ACTION && wp == WM_LBUTTONDOWN) {
        MOUSEHOOKSTRUCT *m = (MOUSEHOOKSTRUCT *)lp;
        hook_pt = m->pt;
        hook_hit = (UINT)m->wHitTestCode;
        hook_on_ctl = m->hwnd == ctl;
    }
    return CallNextHookEx(mouse_hook, code, wp, lp);
}

static LRESULT CALLBACK mouse_ll_proc(int code, WPARAM wp, LPARAM lp) {
    if (code == HC_ACTION && wp == WM_LBUTTONDOWN)
        ll_pt = ((MSLLHOOKSTRUCT *)lp)->pt;
    return CallNextHookEx(mouse_ll_hook, code, wp, lp);
}

static LRESULT CALLBACK getmsg_proc(int code, WPARAM wp, LPARAM lp) {
    MSG *m = (MSG *)lp;
    if (code == HC_ACTION && wp == PM_REMOVE && m->message == WM_LBUTTONDOWN) {
        getmsg_pt = m->pt;
        getmsg_lparam = m->lParam;
    }
    return CallNextHookEx(getmsg_hook, code, wp, lp);
}

static void print_rect(const char *what, HWND hwnd, UINT msg, WPARAM wp, int code) {
    RECT rc = {code, 0, 0, 0};
    LRESULT ok = SendMessageW(hwnd, msg, wp, (LPARAM)&rc);
    printf("  %s: %ld %ld %ld %ld (returned %d)\n", what, rc.left, rc.top, rc.right, rc.bottom, (int)ok);
}

/* A window's place on the screen relative to the controls window's
 * (frameless: its client area), in device units. */
static void print_place(const char *what, HWND hwnd) {
    RECT rc, base;
    GetWindowRect(hwnd, &rc);
    GetWindowRect(ctl, &base);
    printf("  %s: on the screen %ld..%ld of the window's 0..%ld, top %ld; ex style LAYOUTRTL %d\n", what, rc.left - base.left, rc.right - base.left, base.right - base.left, rc.top - base.top,
           (GetWindowLongW(hwnd, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0);
}

static int span_dark_l, span_dark_r, span_width;

static void print_spans(const char *what, HWND hwnd, int y0, int y1) {
    int dl, dr, ml, mr, width;
    UpdateWindow(hwnd);
    client_spans(hwnd, y0, y1, GetSysColor(COLOR_HIGHLIGHT), &dl, &dr, &ml, &mr, &width);
    printf("  %s: on the screen its dark pixels are columns %d-%d and its highlighted ones %d-%d of its client area's %d\n", what, dl, dr, ml, mr, width);
    span_dark_l = dl, span_dark_r = dr, span_width = width;
}

/* What print_spans saw is all in the right half of the window: a
 * mirrored control's first things are at its right. */
static void check_at_right(const char *what) { check(span_dark_r > span_dark_l && span_dark_l > span_width / 2 - 8, what); }

static void scroll_info(const char *what, HWND hwnd, LONG object) {
    SCROLLBARINFO info = {0};
    info.cbSize = sizeof info;
    BOOL ok = GetScrollBarInfo(hwnd, object, &info);
    RECT base;
    GetWindowRect(ctl, &base);
    printf("  %s: GetScrollBarInfo %d: bar %ld..%ld of the window's 0..%ld, line button %d, thumb %d..%d\n", what, ok, info.rcScrollBar.left - base.left, info.rcScrollBar.right - base.left,
           base.right - base.left, info.dxyLineButton, info.xyThumbTop, info.xyThumbBottom);
}

static void child_place(const char *what, HWND child) {
    RECT rc;
    WINDOWPLACEMENT wp = {0};
    wp.length = sizeof wp;
    GetWindowRect(child, &rc);
    GetWindowPlacement(child, &wp);
    RECT mapped = rc;
    MapWindowPoints(0, ctl, (POINT *)&mapped, 2);
    printf("  %s: GetWindowRect %ld %ld %ld %ld, in the parent %ld %ld %ld %ld, GetWindowPlacement %ld %ld %ld %ld\n", what, rc.left, rc.top, rc.right, rc.bottom, mapped.left, mapped.top,
           mapped.right, mapped.bottom, wp.rcNormalPosition.left, wp.rcNormalPosition.top, wp.rcNormalPosition.right, wp.rcNormalPosition.bottom);
}

static void controls_checks(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES | ICC_TAB_CLASSES | ICC_BAR_CLASSES | ICC_TREEVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = ctl_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"MirrorCtl";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    printf("controls: a frameless WS_EX_LAYOUTRTL window at 100,100, 400 x 300\n");
    ctl = CreateWindowExW(WS_EX_LAYOUTRTL, L"MirrorCtl", L"MirrorCtl", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 400, 300, 0, 0, inst, 0);
    SetForegroundWindow(ctl);

    /* #822: WM_MOVE and WM_WINDOWPOSCHANGED of a mirrored parent's child. */
    printf("a child made at 10,10, 80 x 24:\n");
    log_moves = 1;
    HWND probe = CreateWindowExW(0, L"MirrorCtl", L"", WS_CHILD | WS_VISIBLE | WS_BORDER, 10, 10, 80, 24, ctl, (HMENU)1, inst, 0);
    child_place("child 1", probe);
    /* (#822, as Windows: WM_MOVE and WM_WINDOWPOSCHANGED say where the
     * child is in device units, left to right: 400 - 10 - 80 = 310, the
     * client area one further for the border. WM_WINDOWPOSCHANGING,
     * GetWindowPlacement and MapWindowPoints say the mirrored x.) */
    check(last_move_x == 311, "WM_MOVE at creation: the client area's left edge in device units");
    printf("SetWindowPos to 20,12:\n");
    SetWindowPos(probe, 0, 20, 12, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
    child_place("child 1", probe);
    check(last_changing_x == 20 && last_changed_x == 300 && last_move_x == 301, "SetWindowPos: WM_WINDOWPOSCHANGING's x as given, WM_WINDOWPOSCHANGED's and WM_MOVE's in device units");
    printf("MoveWindow to 10,10, 90 x 24:\n");
    MoveWindow(probe, 10, 10, 90, 24, TRUE);
    child_place("child 1", probe);
    check(last_changed_x == 300 && last_move_x == 301, "MoveWindow: in device units");
    printf("the parent made 420 wide (SWP_NOMOVE):\n");
    moves = 0;
    SetWindowPos(ctl, 0, 0, 0, 420, 300, SWP_NOMOVE | SWP_NOZORDER);
    child_place("child 1", probe);
    RECT kept;
    GetWindowRect(probe, &kept);
    check(moves == 0 && kept.left == 420 && kept.right == 510, "a child keeps its place from the parent's right edge, with no WM_MOVE");
    printf("the parent moved to 90,100, 400 wide:\n");
    SetWindowPos(ctl, 0, 90, 100, 400, 300, SWP_NOZORDER);
    child_place("child 1", probe);
    printf("the parent back at 100,100:\n");
    SetWindowPos(ctl, 0, 100, 100, 400, 300, SWP_NOZORDER);
    child_place("child 1", probe);
    printf("SetWindowPos(SWP_NOMOVE) to 80 x 24:\n");
    moves = 0;
    SetWindowPos(probe, 0, 0, 0, 80, 24, SWP_NOMOVE | SWP_NOZORDER);
    child_place("child 1", probe);
    check(moves == 1 && last_move_x == 311 && last_changed_x == 310, "made narrower with SWP_NOMOVE: its left edge moves, WM_MOVE says so");
    log_moves = 0;
    /* A mirrored child of a plain parent: its own client origin. */
    POINT origin = {0, 0}, inner = {5, 5};
    ClientToScreen(probe, &origin);
    ClientToScreen(probe, &inner);
    RECT pr;
    GetWindowRect(probe, &pr);
    printf("  child 1: ClientToScreen (0,0) %ld,%ld and (5,5) %ld,%ld; its window %ld..%ld\n", origin.x, origin.y, inner.x, inner.y, pr.left, pr.right);

    /* #821: a window's own horizontal scroll bar, and a scroll bar
     * control. */
    ctl_scrolled = CreateWindowExW(0, L"MirrorCtl", L"", WS_CHILD | WS_VISIBLE | WS_HSCROLL, 10, 40, 150, 40, ctl, (HMENU)2, inst, 0);
    SCROLLINFO si = {sizeof si, SIF_RANGE | SIF_PAGE | SIF_POS, 0, 100, 10, 0, 0};
    SetScrollInfo(ctl_scrolled, SB_HORZ, &si, TRUE);
    ctl_bar = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_HORZ, 10, 90, 150, 17, ctl, (HMENU)3, inst, 0);
    SetScrollInfo(ctl_bar, SB_CTL, &si, TRUE);
    printf("scroll bars at position 0 of 0..100, page 10:\n");
    print_place("the scrolled child (logical 10..160)", ctl_scrolled);
    scroll_info("its horizontal bar", ctl_scrolled, OBJID_HSCROLL);
    scroll_info("the scroll bar control", ctl_bar, OBJID_CLIENT);
    si.fMask = SIF_POS;
    si.nPos = 91;
    SetScrollInfo(ctl_scrolled, SB_HORZ, &si, TRUE);
    SetScrollInfo(ctl_bar, SB_CTL, &si, TRUE);
    printf("at position 91:\n");
    scroll_info("its horizontal bar", ctl_scrolled, OBJID_HSCROLL);
    scroll_info("the scroll bar control", ctl_bar, OBJID_CLIENT);
    si.nPos = 50;
    SetScrollInfo(ctl_scrolled, SB_HORZ, &si, TRUE);
    SetScrollInfo(ctl_bar, SB_CTL, &si, TRUE);

    /* Edits: the System font, and Arial with a selection. */
    ctl_edit = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"abcdef", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 120, 150, 24, ctl, (HMENU)4, inst, 0);
    ctl_edit2 = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"abcdef", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL | ES_NOHIDESEL, 10, 150, 150, 24, ctl, (HMENU)5, inst, 0);
    SendMessageW(ctl_edit2, WM_SETFONT, (WPARAM)font(L"Arial", -16), TRUE);
    SendMessageW(ctl_edit2, EM_SETSEL, 1, 3);
    HWND combo = CreateWindowExW(0, L"COMBOBOX", L"", WS_CHILD | WS_VISIBLE | CBS_DROPDOWNLIST, 10, 180, 150, 120, ctl, (HMENU)6, inst, 0);
    SendMessageW(combo, CB_ADDSTRING, 0, (LPARAM)L"first");
    SendMessageW(combo, CB_ADDSTRING, 0, (LPARAM)L"second");
    SendMessageW(combo, CB_SETCURSEL, 0, 0);

    /* comctl32: a report list view, a tab control, a toolbar, a status
     * bar, a tree view. */
    ctl_list = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_REPORT, 170, 120, 220, 90, ctl, (HMENU)7, inst, 0);
    LVCOLUMNW col = {0};
    col.mask = LVCF_TEXT | LVCF_WIDTH;
    col.cx = 60;
    col.pszText = (WCHAR *)L"One";
    SendMessageW(ctl_list, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
    col.cx = 80;
    col.pszText = (WCHAR *)L"Two";
    SendMessageW(ctl_list, LVM_INSERTCOLUMNW, 1, (LPARAM)&col);
    for (int i = 0; i < 2; i++) {
        LVITEMW item = {0};
        item.mask = LVIF_TEXT;
        item.iItem = i;
        item.pszText = (WCHAR *)(i ? L"beta" : L"alpha");
        SendMessageW(ctl_list, LVM_INSERTITEMW, 0, (LPARAM)&item);
        item.iSubItem = 1;
        item.pszText = (WCHAR *)(i ? L"two" : L"one");
        SendMessageW(ctl_list, LVM_SETITEMW, 0, (LPARAM)&item);
    }
    HWND tab = CreateWindowExW(0, WC_TABCONTROLW, L"", WS_CHILD | WS_VISIBLE, 170, 10, 220, 28, ctl, (HMENU)8, inst, 0);
    TCITEMW ti = {0};
    ti.mask = TCIF_TEXT;
    ti.pszText = (WCHAR *)L"First";
    SendMessageW(tab, TCM_INSERTITEMW, 0, (LPARAM)&ti);
    ti.pszText = (WCHAR *)L"Second";
    SendMessageW(tab, TCM_INSERTITEMW, 1, (LPARAM)&ti);
    HWND tool = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NORESIZE | CCS_NOPARENTALIGN | CCS_NODIVIDER | TBSTYLE_LIST, 170, 44, 220, 30, ctl, (HMENU)9, inst, 0);
    SendMessageW(tool, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    TBBUTTON buttons[2];
    memset(buttons, 0, sizeof buttons);
    for (int i = 0; i < 2; i++) {
        buttons[i].iBitmap = I_IMAGENONE;
        buttons[i].idCommand = 300 + i;
        buttons[i].fsState = TBSTATE_ENABLED;
        buttons[i].fsStyle = BTNS_BUTTON | BTNS_SHOWTEXT | BTNS_AUTOSIZE;
        buttons[i].iString = (INT_PTR)(i ? L"Beta" : L"Alpha");
    }
    SendMessageW(tool, TB_ADDBUTTONSW, 2, (LPARAM)buttons);
    HWND status = CreateWindowExW(0, STATUSCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, ctl, (HMENU)10, inst, 0);
    int parts[2] = {100, -1};
    SendMessageW(status, SB_SETPARTS, 2, (LPARAM)parts);
    SendMessageW(status, SB_SETTEXTW, 0, (LPARAM)L"Ready");
    SendMessageW(status, SB_SETTEXTW, 1, (LPARAM)L"Second part");
    HWND tree = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, 170, 215, 220, 50, ctl, (HMENU)11, inst, 0);
    TVINSERTSTRUCTW tv = {0};
    tv.hInsertAfter = TVI_LAST;
    tv.item.mask = TVIF_TEXT;
    tv.item.pszText = (WCHAR *)L"Root";
    HTREEITEM root = (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&tv);
    tv.hParent = root;
    tv.item.pszText = (WCHAR *)L"Leaf";
    SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&tv);
    SendMessageW(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    UpdateWindow(ctl);
    spin(500);

    {
        HWND list_box = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD, 0, 0, 10, 10, ctl, (HMENU)20, inst, 0);
        HWND drop = CreateWindowExW(0, L"COMBOBOX", L"", WS_CHILD | CBS_DROPDOWN, 0, 0, 50, 50, ctl, (HMENU)21, inst, 0);
        HWND right_edit = CreateWindowExW(WS_EX_RIGHT | WS_EX_RTLREADING, L"EDIT", L"", WS_CHILD, 0, 0, 10, 10, ctl, (HMENU)22, inst, 0);
        HWND multi = CreateWindowExW(0, L"EDIT", L"", WS_CHILD | ES_MULTILINE | WS_VSCROLL, 0, 0, 10, 10, ctl, (HMENU)23, inst, 0);
        HWND button = CreateWindowExW(0, L"BUTTON", L"", WS_CHILD, 0, 0, 10, 10, ctl, (HMENU)24, inst, 0);
        HWND es_right = CreateWindowExW(0, L"EDIT", L"", WS_CHILD | ES_RIGHT, 0, 0, 10, 10, ctl, (HMENU)25, inst, 0);
        HWND es_center = CreateWindowExW(0, L"EDIT", L"", WS_CHILD | ES_CENTER, 0, 0, 10, 10, ctl, (HMENU)26, inst, 0);
        HWND top_edit = CreateWindowExW(WS_EX_LAYOUTRTL, L"EDIT", L"", WS_POPUP, 0, 0, 10, 10, 0, 0, inst, 0);
        HWND top_static = CreateWindowExW(WS_EX_LAYOUTRTL, L"STATIC", L"", WS_POPUP, 0, 0, 10, 10, 0, 0, inst, 0);
        printf("edit styles in the mirrored window (style, extended style): WS_EX_RIGHT | WS_EX_RTLREADING %08lx %08lx, ES_RIGHT %08lx %08lx, ES_CENTER %08lx %08lx, multiline %08lx %08lx; "
               "a WS_EX_LAYOUTRTL edit with no parent %08lx %08lx, a static likewise %08lx %08lx\n",
               (DWORD)GetWindowLongW(right_edit, GWL_STYLE), (DWORD)GetWindowLongW(right_edit, GWL_EXSTYLE), (DWORD)GetWindowLongW(es_right, GWL_STYLE), (DWORD)GetWindowLongW(es_right, GWL_EXSTYLE),
               (DWORD)GetWindowLongW(es_center, GWL_STYLE), (DWORD)GetWindowLongW(es_center, GWL_EXSTYLE), (DWORD)GetWindowLongW(multi, GWL_STYLE), (DWORD)GetWindowLongW(multi, GWL_EXSTYLE),
               (DWORD)GetWindowLongW(top_edit, GWL_STYLE), (DWORD)GetWindowLongW(top_edit, GWL_EXSTYLE), (DWORD)GetWindowLongW(top_static, GWL_STYLE), (DWORD)GetWindowLongW(top_static, GWL_EXSTYLE));
        /* (#821, as Windows: an edit is never mirrored; it turns its
         * right-to-left styles round instead.) */
        check(((DWORD)GetWindowLongW(ctl_edit, GWL_EXSTYLE) & 0x407000) == 0x7000 && ((DWORD)GetWindowLongW(ctl_edit, GWL_STYLE) & ES_RIGHT) != 0,
              "an edit in a mirrored window: not WS_EX_LAYOUTRTL but WS_EX_RIGHT | WS_EX_RTLREADING | WS_EX_LEFTSCROLLBAR and ES_RIGHT");
        check(((DWORD)GetWindowLongW(right_edit, GWL_EXSTYLE) & 0x407000) == 0x4000, "a WS_EX_RIGHT | WS_EX_RTLREADING edit there: those turned off");
        check(((DWORD)GetWindowLongW(button, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0 && ((DWORD)GetWindowLongW(list_box, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0, "a button and a list box are mirrored");
        DestroyWindow(es_right);
        DestroyWindow(es_center);
        DestroyWindow(top_edit);
        DestroyWindow(top_static);
        COMBOBOXINFO info = {0};
        info.cbSize = sizeof info;
        GetComboBoxInfo(drop, &info);
#define EXS(h) ((h) ? (DWORD)GetWindowLongW(h, GWL_EXSTYLE) : 0xFFFFFFFF)
        printf("extended styles in the mirrored window: edit 4 %08lx (style %08lx), edit 5 %08lx, a WS_EX_RIGHT | WS_EX_RTLREADING edit %08lx, a multiline edit %08lx, a button %08lx, a list box %08lx, a CBS_DROPDOWN combo box %08lx, "
               "its edit %08lx, its list %08lx, the list view %08lx\n",
               EXS(ctl_edit), (DWORD)GetWindowLongW(ctl_edit, GWL_STYLE), EXS(ctl_edit2), EXS(right_edit), EXS(multi), EXS(button), EXS(list_box), EXS(drop), EXS(info.hwndItem), EXS(info.hwndList),
               EXS(ctl_list));
#undef EXS
        DestroyWindow(list_box);
        DestroyWindow(drop);
        DestroyWindow(right_edit);
        DestroyWindow(multi);
        DestroyWindow(button);
    }
    printf("edits (\"abcdef\"; the second in Arial with [1, 3) selected):\n");
    print_place("edit 4 (logical 10..160)", ctl_edit);
    for (int i = 0; i < 2; i++) {
        HWND e = i ? ctl_edit2 : ctl_edit;
        LRESULT p0 = SendMessageW(e, EM_POSFROMCHAR, 0, 0), p3 = SendMessageW(e, EM_POSFROMCHAR, 3, 0), p5 = SendMessageW(e, EM_POSFROMCHAR, 5, 0);
        RECT rc, fmt;
        GetClientRect(e, &rc);
        SendMessageW(e, EM_GETRECT, 0, (LPARAM)&fmt);
        LRESULT at_near = SendMessageW(e, EM_CHARFROMPOS, 0, MAKELPARAM((short)LOWORD(p3) + 1, 8)), at_far = SendMessageW(e, EM_CHARFROMPOS, 0, MAKELPARAM(rc.right - 4, 8));
        printf("  edit %d: client width %ld, EM_GETRECT %ld..%ld, EM_POSFROMCHAR 0, 3, 5: x %d, %d, %d; EM_CHARFROMPOS just after 3's x: %d, at the client width less 4: %d\n", 4 + i, rc.right,
               fmt.left, fmt.right, (short)LOWORD(p0), (short)LOWORD(p3), (short)LOWORD(p5), (short)LOWORD(at_near), (short)LOWORD(at_far));
        char what[32];
        sprintf(what, "edit %d", 4 + i);
        print_spans(what, e, 0, 24);
        /* Right-aligned, its characters and its client x left to right. */
        check((short)LOWORD(p0) > rc.right / 2 && (short)LOWORD(p3) > (short)LOWORD(p0) && (short)LOWORD(p5) > (short)LOWORD(p3) && (short)LOWORD(p5) < rc.right,
              "an edit in a mirrored window: its text at its right, EM_POSFROMCHAR growing to the right");
        check((short)LOWORD(at_near) == 3, "EM_CHARFROMPOS in its own left-to-right client coordinates");
        {
            int dl, dr, ml, mr, width;
            client_spans(e, 0, 24, GetSysColor(COLOR_HIGHLIGHT), &dl, &dr, &ml, &mr, &width);
            check(dl > width / 2 && dl >= (short)LOWORD(p0) - 1 && dl <= (short)LOWORD(p0) + 3, "its text is drawn where EM_POSFROMCHAR says");
            if (i == 1) {
                LRESULT p1 = SendMessageW(e, EM_POSFROMCHAR, 1, 0);
                check(ml >= (short)LOWORD(p1) - 1 && ml <= (short)LOWORD(p1) + 1 && mr >= (short)LOWORD(p3) - 2 && mr <= (short)LOWORD(p3) + 1, "its selection between its characters' places");
            }
        }
    }
    SetFocus(ctl_edit);
    SendMessageW(ctl_edit, EM_SETSEL, 3, 3);
    spin(100);
    POINT caret = {-1, -1};
    GetCaretPos(&caret);
    printf("  edit 4 focused, the caret before character 3: GetCaretPos %ld,%ld\n", caret.x, caret.y);
    check(caret.x == (short)LOWORD(SendMessageW(ctl_edit, EM_POSFROMCHAR, 3, 0)), "the caret where EM_POSFROMCHAR says");
    SetFocus(ctl);

    printf("combo box (logical 10..160), dropped:\n");
    SendMessageW(combo, CB_SHOWDROPDOWN, TRUE, 0);
    spin(300);
    COMBOBOXINFO cbi = {0};
    cbi.cbSize = sizeof cbi;
    BOOL got = GetComboBoxInfo(combo, &cbi);
    print_place("the combo box", combo);
    if (got && cbi.hwndList)
        print_place("its list", cbi.hwndList);
    printf("  GetComboBoxInfo %d: button %ld..%ld, item %ld..%ld\n", got, cbi.rcButton.left, cbi.rcButton.right, cbi.rcItem.left, cbi.rcItem.right);
    shot("COMBO", 0, 0, 640, 480);
    SendMessageW(combo, CB_SHOWDROPDOWN, FALSE, 0);
    spin(200);
    print_spans("the combo box", combo, 0, 24);

    printf("list view (logical 170..390; columns 60 and 80; alpha/one, beta/two):\n");
    print_place("the list view", ctl_list);
    HWND header = (HWND)SendMessageW(ctl_list, LVM_GETHEADER, 0, 0);
    if (header) {
        print_place("its header", header);
        print_rect("HDM_GETITEMRECT 0", header, HDM_GETITEMRECT, 0, 0);
        print_rect("HDM_GETITEMRECT 1", header, HDM_GETITEMRECT, 1, 0);
    }
    print_rect("LVM_GETITEMRECT 0 bounds", ctl_list, LVM_GETITEMRECT, 0, LVIR_BOUNDS);
    print_rect("LVM_GETITEMRECT 0 label", ctl_list, LVM_GETITEMRECT, 0, LVIR_LABEL);
    RECT sub = {LVIR_BOUNDS, 1, 0, 0};
    SendMessageW(ctl_list, LVM_GETSUBITEMRECT, 0, (LPARAM)&sub);
    printf("  LVM_GETSUBITEMRECT 0,1: %ld %ld %ld %ld\n", sub.left, sub.top, sub.right, sub.bottom);
    RECT bounds = {LVIR_BOUNDS, 0, 0, 0};
    SendMessageW(ctl_list, LVM_GETITEMRECT, 0, (LPARAM)&bounds);
    int row = (bounds.top + bounds.bottom) / 2;
    LVHITTESTINFO hit = {{10, row}, 0, -1, -1};
    SendMessageW(ctl_list, LVM_SUBITEMHITTEST, 0, (LPARAM)&hit);
    printf("  LVM_SUBITEMHITTEST at 10,%d: item %d, subitem %d, flags %x\n", row, hit.iItem, hit.iSubItem, hit.flags);
    hit.pt.x = 100;
    SendMessageW(ctl_list, LVM_SUBITEMHITTEST, 0, (LPARAM)&hit);
    printf("  LVM_SUBITEMHITTEST at 100,%d: item %d, subitem %d, flags %x\n", row, hit.iItem, hit.iSubItem, hit.flags);
    print_spans("the list view's first row", ctl_list, bounds.top, bounds.bottom);
    check_at_right("a mirrored list view's columns start at its right");
    printf("tab control, toolbar, status bar, tree view:\n");
    print_place("the tab control (logical 170..390)", tab);
    print_rect("TCM_GETITEMRECT 0", tab, TCM_GETITEMRECT, 0, 0);
    print_rect("TCM_GETITEMRECT 1", tab, TCM_GETITEMRECT, 1, 0);
    print_spans("the tab control", tab, 0, 28);
    check_at_right("a mirrored tab control's tabs start at its right");
    print_place("the toolbar (logical 170..390)", tool);
    print_rect("TB_GETITEMRECT 0", tool, TB_GETITEMRECT, 0, 0);
    print_rect("TB_GETITEMRECT 1", tool, TB_GETITEMRECT, 1, 0);
    print_spans("the toolbar", tool, 0, 30);
    check_at_right("a mirrored toolbar's buttons start at its right");
    print_place("the status bar", status);
    print_rect("SB_GETRECT 0", status, SB_GETRECT, 0, 0);
    print_rect("SB_GETRECT 1", status, SB_GETRECT, 1, 0);
    print_spans("the status bar", status, 0, 30);
    check_at_right("a mirrored status bar's parts start at its right");
    print_place("the tree view (logical 170..390)", tree);
    RECT item_rc;
    *(HTREEITEM *)&item_rc = root;
    LRESULT tv_ok = SendMessageW(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&item_rc);
    printf("  TVM_GETITEMRECT root's text: %ld %ld %ld %ld (returned %d)\n", item_rc.left, item_rc.top, item_rc.right, item_rc.bottom, (int)tv_ok);
    print_spans("the tree view", tree, 0, 50);
    check_at_right("a mirrored tree view's items start at its right");
    shot("CTL", 0, 0, 640, 480);

    /* Clicks, where the things are on the screen (the window's client
     * area is the screen's 100..500): input the program gives itself. */
    mouse_hook = SetWindowsHookExW(WH_MOUSE, mouse_proc, 0, GetCurrentThreadId());
    mouse_ll_hook = SetWindowsHookExW(WH_MOUSE_LL, mouse_ll_proc, inst, 0);
    getmsg_hook = SetWindowsHookExW(WH_GETMESSAGE, getmsg_proc, 0, GetCurrentThreadId());
    printf("a click on the window at the screen's 150,370:\n");
    fflush(stdout);
    click_at(150, 370);
    POINT cursor;
    GetCursorPos(&cursor);
    printf("  the cursor %ld,%ld; WH_MOUSE's point %ld,%ld (hit test %u, on the window %d), WH_MOUSE_LL's %ld,%ld, WH_GETMESSAGE's MSG point %ld,%ld and lParam %d,%d\n", cursor.x, cursor.y,
           hook_pt.x, hook_pt.y, hook_hit, hook_on_ctl, ll_pt.x, ll_pt.y, getmsg_pt.x, getmsg_pt.y, (short)LOWORD(getmsg_lparam), (short)HIWORD(getmsg_lparam));
    /* (#822, as Windows: the hooks' points are the screen's; the
     * message's lParam is the mirrored client point, 500 - 150.) */
    check(hook_pt.x == 150 && hook_pt.y == 370 && hook_on_ctl && hook_hit == HTCLIENT, "WH_MOUSE's point is a screen point");
    check(ll_pt.x == 150 && ll_pt.y == 370, "WH_MOUSE_LL's point is a screen point");
    check(getmsg_pt.x == 150 && getmsg_pt.y == 370 && (short)LOWORD(getmsg_lparam) == 350 && (short)HIWORD(getmsg_lparam) == 270, "WH_GETMESSAGE: the screen point and the mirrored client lParam");
    UnhookWindowsHookEx(mouse_hook);
    UnhookWindowsHookEx(mouse_ll_hook);
    UnhookWindowsHookEx(getmsg_hook);
    /* The scrolled child is the screen's 340..490 (y 140..180, its bar
     * the last 17 or so rows); the scroll bar control 340..490, y
     * 190..207. */
    RECT sr;
    GetWindowRect(ctl_scrolled, &sr);
    printf("clicks on the arrows of the child's own bar, at the screen's right then left:\n");
    click_at(sr.right - 8, sr.bottom - 8);
    click_at(sr.left + 8, sr.bottom - 8);
    printf("  GetScrollPos now %d\n", GetScrollPos(ctl_scrolled, SB_HORZ));
    /* (#821, as Windows: a mirrored window's horizontal bar runs right to
     * left: the arrow at the screen's right is SB_LINELEFT.) */
    check(own_scrolls == 4 && own_scroll[0] == SB_LINELEFT && own_scroll[1] == SB_ENDSCROLL && own_scroll[2] == SB_LINERIGHT, "a mirrored window's own horizontal scroll bar runs right to left");
    GetWindowRect(ctl_bar, &sr);
    printf("clicks on the arrows of the scroll bar control, at the screen's right then left, then on its shaft 30 from the right:\n");
    click_at(sr.right - 8, (sr.top + sr.bottom) / 2);
    click_at(sr.left + 8, (sr.top + sr.bottom) / 2);
    click_at(sr.right - 30, (sr.top + sr.bottom) / 2);
    check(bar_scrolls == 6 && bar_scroll[0] == SB_LINELEFT && bar_scroll[2] == SB_LINERIGHT && bar_scroll[4] == SB_PAGELEFT, "a scroll bar control in a mirrored window runs right to left");
    RECT er;
    GetWindowRect(ctl_edit, &er);
    printf("clicks on edit 4, 6 from the screen's right edge of it, then 6 from its left:\n");
    click_at(er.right - 6, (er.top + er.bottom) / 2);
    DWORD from = 99, to = 99;
    SendMessageW(ctl_edit, EM_GETSEL, (WPARAM)&from, (LPARAM)&to);
    printf("  the selection %lu..%lu\n", from, to);
    click_at(er.left + 6, (er.top + er.bottom) / 2);
    SendMessageW(ctl_edit, EM_GETSEL, (WPARAM)&from, (LPARAM)&to);
    printf("  the selection %lu..%lu\n", from, to);
    GetWindowRect(ctl_edit2, &er);
    printf("clicks on edit 5 likewise:\n");
    click_at(er.right - 6, (er.top + er.bottom) / 2);
    SendMessageW(ctl_edit2, EM_GETSEL, (WPARAM)&from, (LPARAM)&to);
    printf("  the selection %lu..%lu\n", from, to);
    click_at(er.left + 6, (er.top + er.bottom) / 2);
    SendMessageW(ctl_edit2, EM_GETSEL, (WPARAM)&from, (LPARAM)&to);
    printf("  the selection %lu..%lu\n", from, to);
    RECT lr;
    GetWindowRect(ctl_list, &lr);
    printf("clicks on the list view's first row, 20 from the screen's right edge of it, then 20 from its left:\n");
    click_at(lr.right - 20, lr.top + row + 2);
    click_at(lr.left + 20, lr.top + row + 2);
    printf("then in its second column (100 from the screen's right edge), on the first row and below the rows, and in its first column below the rows:\n");
    click_at(lr.right - 100, lr.top + row + 2);
    click_at(lr.right - 100, lr.bottom - 6);
    click_at(lr.right - 20, lr.bottom - 6);
    shot("CLICKED", 0, 0, 640, 480);

    /* Popup menus: where TrackPopupMenu puts one at the screen's 300,200. */
    HMENU popup = CreatePopupMenu();
    AppendMenuW(popup, MF_STRING, 401, L"First item");
    AppendMenuW(popup, MF_STRING, 402, L"Second item");
    HWND plain = CreateWindowExW(0, L"MirrorCtl", L"MirrorPlain", WS_POPUP | WS_VISIBLE, 520, 100, 100, 100, 0, 0, inst, 0);
    struct {
        const char *what;
        HWND owner;
        UINT flags;
    } cases[] = {{"TrackPopupMenu at 300,200 for an unmirrored owner", plain, TPM_LEFTALIGN},
                 {"for a mirrored owner", ctl, TPM_LEFTALIGN},
                 {"for a mirrored owner with TPM_RIGHTALIGN", ctl, TPM_RIGHTALIGN},
                 {"for an unmirrored owner with TPM_LAYOUTRTL", plain, TPM_LEFTALIGN | 0x8000}};
    printf("popup menus:\n");
    for (int i = 0; i < 4; i++) {
        menu_what = cases[i].what;
        menu_seen = 0;
        SetForegroundWindow(cases[i].owner);
        SetTimer(cases[i].owner, 77, 3000, 0);
        fflush(stdout);
        SetRectEmpty(&popup_rect);
        popup_rtl = -1;
        TrackPopupMenu(popup, cases[i].flags | TPM_TOPALIGN | TPM_RETURNCMD, 300, 200, 0, cases[i].owner, 0);
        KillTimer(cases[i].owner, 77);
        spin(100);
        /* (#821, as Windows: a mirrored owner turns the alignment round,
         * the popup's right edge at the point; its popup is mirrored, as
         * TPM_LAYOUTRTL's is.) */
        if (i == 0)
            check(popup_rect.left == 300 && popup_rect.right > 300 && popup_rtl == 0, "TrackPopupMenu: the popup's left edge at the point");
        if (i == 1)
            check(popup_rect.right == 300 && popup_rect.left < 300 && popup_rtl == 1, "for a mirrored owner its right edge at the point, the popup mirrored");
        if (i == 2)
            check(popup_rect.left == 300 && popup_rtl == 1, "for a mirrored owner with TPM_RIGHTALIGN its left edge at the point");
        if (i == 3)
            check(popup_rect.left == 300 && popup_rtl == 1, "TPM_LAYOUTRTL mirrors the popup, not its place");
    }
    DestroyWindow(plain);
    DestroyWindow(ctl);
    ctl = 0;
}

/* A framed mirrored window with a menu bar: its caption buttons, its
 * menu bar's items, its window menu and a menu bar popup. */
static void frame_checks(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    HMENU bar = CreateMenu(), file = CreatePopupMenu(), edit = CreatePopupMenu();
    AppendMenuW(file, MF_STRING, 501, L"Open");
    AppendMenuW(file, MF_STRING, 502, L"Exit");
    AppendMenuW(edit, MF_STRING, 503, L"Copy");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)file, L"&File");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)edit, L"&Edit");
    printf("a framed WS_EX_LAYOUTRTL window with a menu bar at 120,120, 300 x 200:\n");
    log_moves = 1;
    HWND frame = CreateWindowExW(WS_EX_LAYOUTRTL, L"MirrorCtl", L"MirrorFrame", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 120, 120, 300, 200, 0, bar, inst, 0);
    ctl = frame;
    log_moves = 0;
    SetForegroundWindow(frame);
    UpdateWindow(frame);
    spin(300);
    RECT wr, cr;
    POINT origin = {0, 0};
    GetWindowRect(frame, &wr);
    GetClientRect(frame, &cr);
    ClientToScreen(frame, &origin);
    printf("  its window %ld %ld %ld %ld, client %ld x %ld, ClientToScreen (0,0) %ld,%ld\n", wr.left, wr.top, wr.right, wr.bottom, cr.right, cr.bottom, origin.x, origin.y);
    int cy = GetSystemMetrics(SM_CYFRAME) + GetSystemMetrics(92 /* SM_CXPADDEDBORDER */) + GetSystemMetrics(SM_CYCAPTION) / 2;
    LRESULT at_left = SendMessageW(frame, WM_NCHITTEST, 0, MAKELPARAM(wr.left + 24, wr.top + cy)), at_right = SendMessageW(frame, WM_NCHITTEST, 0, MAKELPARAM(wr.right - 24, wr.top + cy));
    printf("  WM_NCHITTEST 24 from its left on the caption %d, 24 from its right %d (HTSYSMENU 3, HTCLOSE 20)\n", (int)at_left, (int)at_right);
    for (int i = 0; i < 2; i++) {
        RECT ir = {0};
        BOOL ok = GetMenuItemRect(frame, bar, i, &ir);
        printf("  GetMenuItemRect %d: %d, %ld..%ld of the window's 0..%ld\n", i, ok, ir.left - wr.left, ir.right - wr.left, wr.right - wr.left);
    }
    RECT first = {0};
    GetMenuItemRect(frame, bar, 0, &first);
    shot("FRAME", 0, 0, 640, 480);
    menu_what = "the window menu (SC_KEYMENU, space)";
    menu_seen = 0;
    SetTimer(frame, 77, 3000, 0);
    fflush(stdout);
    SetRectEmpty(&popup_rect);
    SendMessageW(frame, WM_SYSCOMMAND, SC_KEYMENU, ' ');
    KillTimer(frame, 77);
    spin(100);
    {
        /* (#822, as Windows: under the icon, which is at the right: the
         * popup ends at the client area's right edge.) */
        POINT origin = {0, 0};
        ClientToScreen(frame, &origin);
        check(popup_rect.right == origin.x && popup_rect.left < origin.x, "a mirrored window's window menu ends at its client area's right edge");
    }
    SetRectEmpty(&popup_rect);
    menu_what = "the menu bar's File (SC_KEYMENU, f)";
    menu_seen = 0;
    SetTimer(frame, 77, 3000, 0);
    fflush(stdout);
    SendMessageW(frame, WM_SYSCOMMAND, SC_KEYMENU, 'f');
    KillTimer(frame, 77);
    spin(100);
    {
        RECT whole, second = {0};
        GetWindowRect(frame, &whole);
        GetMenuItemRect(frame, bar, 1, &second);
        check(first.right > (whole.left + whole.right) / 2 && second.right == first.left, "a mirrored window's menu bar runs from its right");
        check(popup_rect.right == first.right && popup_rect.left < first.left, "its popup ends at its item's right edge");
    }
    printf("  (File's item is %ld..%ld on the screen)\n", first.left, first.right);
    DestroyWindow(frame);
    ctl = 0;
}

static INT_PTR CALLBACK page_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    (void)hwnd;
    (void)wp;
    (void)lp;
    return msg == WM_INITDIALOG;
}

static const DLGTEMPLATE *build_template(DWORD ex_style, DWORD style, int id);

static void sheet_case(const char *what, DWORD sheet_flags, DWORD page_flags, DWORD page_ex_style, DWORD process_layout) {
    PROPSHEETPAGEW page = {0};
    page.dwSize = sizeof page;
    page.dwFlags = PSP_DLGINDIRECT | PSP_USETITLE | page_flags;
    page.hInstance = GetModuleHandleW(0);
    page.pResource = build_template(page_ex_style, WS_CHILD | DS_CONTROL, 200);
    page.pszTitle = L"Page";
    page.pfnDlgProc = page_proc;
    PROPSHEETHEADERW head = {0};
    head.dwSize = sizeof head;
    head.dwFlags = PSH_PROPSHEETPAGE | PSH_MODELESS | PSH_NOAPPLYNOW | sheet_flags;
    head.hInstance = page.hInstance;
    head.pszCaption = L"MirrorSheet";
    head.nPages = 1;
    head.ppsp = &page;
    SetProcessDefaultLayout(process_layout);
    HWND sheet = (HWND)PropertySheetW(&head);
    SetProcessDefaultLayout(0);
    if (!sheet || (INT_PTR)sheet == -1) {
        printf("  %s: no sheet\n", what);
        return;
    }
    spin(300);
    HWND tabs = (HWND)SendMessageW(sheet, PSM_GETTABCONTROL, 0, 0), current = (HWND)SendMessageW(sheet, PSM_GETCURRENTPAGEHWND, 0, 0);
    HWND ok = GetDlgItem(sheet, IDOK), cancel = GetDlgItem(sheet, IDCANCEL), inner = current ? GetDlgItem(current, 200) : 0;
    RECT sr, r_ok = {0}, r_cancel = {0}, r_page = {0}, r_inner = {0};
    GetWindowRect(sheet, &sr);
    if (ok)
        GetWindowRect(ok, &r_ok);
    if (cancel)
        GetWindowRect(cancel, &r_cancel);
    if (current)
        GetWindowRect(current, &r_page);
    if (inner)
        GetWindowRect(inner, &r_inner);
#define EX(h, bit) ((h) ? (GetWindowLongW(h, GWL_EXSTYLE) & (bit)) != 0 : -1)
    printf("  %s: sheet LAYOUTRTL %d RTLREADING %d RIGHT %d, tab control LAYOUTRTL %d RTLREADING %d, page LAYOUTRTL %d RTLREADING %d, OK button LAYOUTRTL %d RTLREADING %d\n", what,
           EX(sheet, WS_EX_LAYOUTRTL), EX(sheet, WS_EX_RTLREADING), EX(sheet, WS_EX_RIGHT), EX(tabs, WS_EX_LAYOUTRTL), EX(tabs, WS_EX_RTLREADING), EX(current, WS_EX_LAYOUTRTL),
           EX(current, WS_EX_RTLREADING), EX(ok, WS_EX_LAYOUTRTL), EX(ok, WS_EX_RTLREADING));
#undef EX
    printf("    of the sheet's 0..%ld: OK %ld..%ld, Cancel %ld..%ld, the page %ld..%ld, the page's button (7 dialog units from its edge) %ld..%ld\n", sr.right - sr.left, r_ok.left - sr.left,
           r_ok.right - sr.left, r_cancel.left - sr.left, r_cancel.right - sr.left, r_page.left - sr.left, r_page.right - sr.left, r_inner.left - sr.left, r_inner.right - sr.left);
    if (sheet_flags & PSH_RTLREADING)
        check((GetWindowLongW(sheet, GWL_EXSTYLE) & (WS_EX_RTLREADING | WS_EX_LAYOUTRTL)) == WS_EX_RTLREADING, "PSH_RTLREADING: the sheet reads right to left, not mirrored");
    else
        check((GetWindowLongW(sheet, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) == 0, "a property sheet takes no default layout");
    if (current)
        check(((GetWindowLongW(current, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0) == (page_ex_style != 0), "a page is mirrored by its own template alone");
    if (inner && current)
        check(page_ex_style ? r_page.right - r_inner.right < r_inner.left - r_page.left : r_inner.left - r_page.left < r_page.right - r_inner.right,
              "a mirrored page's control is placed from its right edge");
    DestroyWindow(sheet);
    spin(100);
}

static void sheet_checks(void) {
    printf("property sheets (modeless, one page):\n");
    fflush(stdout);
    sheet_case("plain", 0, 0, 0, 0);
    sheet_case("PSH_RTLREADING", PSH_RTLREADING, 0, 0, 0);
    sheet_case("PSP_RTLREADING", 0, PSP_RTLREADING, 0, 0);
    sheet_case("the page's template WS_EX_LAYOUTRTL", 0, 0, WS_EX_LAYOUTRTL, 0);
    sheet_case("SetProcessDefaultLayout(LAYOUT_RTL)", 0, 0, 0, LAYOUT_RTL);
    sheet_case("SetProcessDefaultLayout(LAYOUT_RTL) and the page's template WS_EX_LAYOUTRTL", 0, 0, WS_EX_LAYOUTRTL, LAYOUT_RTL);
}

/* ---- #842: StretchBlt and StretchDIBits with negative extents ---------- */

/* Row y's painted columns: "at L <letters>" or "nothing". */
static const char *painted(const DWORD *bits, int y) {
    static char out[W + 32];
    int l = W, r = -1;
    for (int x = 0; x < W; x++)
        if ((bits[y * W + x] & 0xFFFFFF) != WHITE) {
            if (x < l)
                l = x;
            r = x;
        }
    if (r < 0)
        return "nothing";
    char row[W + 1];
    strcpy(row, letters(bits, y, l, r + 1));
    sprintf(out, "at %d %s", l, row);
    return out;
}

/* Column x's painted rows, likewise. */
static const char *painted_column(const DWORD *bits, int x) {
    static char out[H + 32];
    int t = H, b = -1;
    for (int y = 0; y < H; y++)
        if ((bits[y * W + x] & 0xFFFFFF) != WHITE) {
            if (y < t)
                t = y;
            b = y;
        }
    if (b < 0)
        return "nothing";
    int n = sprintf(out, "at %d ", t);
    for (int y = t; y <= b; y++) {
        DWORD c = bits[y * W + x] & 0xFFFFFF;
        out[n++] = c == 0xFF0000 ? 'R' : c == 0x00FF00 ? 'G' : c == 0x0000FF ? 'B' : c == 0 ? 'K' : c == WHITE ? '.' : c == 0x00FFFF ? 'C' : c == 0xFF00FF ? 'M' : c == 0xFFFF00 ? 'Y' : '?';
    }
    out[n] = 0;
    return out;
}

static void blit_more(void) {
    static const DWORD colors[8] = {0xFF0000, 0x00FF00, 0x0000FF, 0x000000, 0x00FFFF, 0xFF00FF, 0xFFFF00, 0x808080};
    /* (destination start, destination extent, source start, source extent) */
    static const int cases[][4] = {{10, 8, 2, 4},  {18, -8, 2, 4}, {10, 8, 6, -4},  {18, -8, 6, -4}, {10, 4, 6, -4}, {14, -4, 2, 4},  {14, -4, 6, -4}, {10, 8, 4, -4},
                                   {10, 4, 4, -4}, {10, 8, 3, -4}, {10, 12, 5, -3}, {10, 2, 2, -1},  {10, 2, 2, 1},  {12, -2, 2, 1},  {10, 16, 0, 8},  {26, -16, 0, 8},
                                   {10, 16, 8, -8}, {10, 16, 7, -8}, {10, 8, -1, 4}, {10, 8, 6, 4},  {10, -1, 2, 1}, {10, 1, 2, -1},  {10, 3, 2, -6},  {13, -3, 2, 6}};
    int count = (int)(sizeof cases / sizeof cases[0]);
    DWORD *bits, *sbits, *vbits;
    BITMAPINFO bi, vbi;
    HDC dc = dib(&bits);
    HDC src = strip(8, &sbits, &bi);
    memcpy(sbits, colors, sizeof colors);
    memset(&vbi, 0, sizeof vbi);
    vbi.bmiHeader.biSize = sizeof vbi.bmiHeader;
    vbi.bmiHeader.biWidth = 1;
    vbi.bmiHeader.biHeight = -8;
    vbi.bmiHeader.biPlanes = 1;
    vbi.bmiHeader.biBitCount = 32;
    HDC vsrc = CreateCompatibleDC(0);
    SelectObject(vsrc, CreateDIBSection(vsrc, &vbi, DIB_RGB_COLORS, (void **)&vbits, 0, 0));
    memcpy(vbits, colors, sizeof colors);
    GdiFlush();
    printf("negative extents (#842): the source is RGBKCMY? (8 pixels); each line: destination start, extent; source start, extent\n");
    for (int layout = 0; layout < 3; layout++) {
        const char *name = layout == 0 ? "unmirrored" : layout == 1 ? "mirrored" : "mirrored, preserved";
        SetLayout(dc, layout == 0 ? 0 : layout == 1 ? LAYOUT_RTL : LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED);
        for (int api = 0; api < 2; api++) {
            for (int i = 0; i < count; i++) {
                const int *c = cases[i];
                PatBlt(dc, 0, 0, W, H, WHITENESS);
                int result = api == 0 ? StretchBlt(dc, c[0], 3, c[1], 1, src, c[2], 0, c[3], 1, SRCCOPY)
                                      : StretchDIBits(dc, c[0], 3, c[1], 1, c[2], 0, c[3], 1, sbits, &bi, DIB_RGB_COLORS, SRCCOPY);
                GdiFlush();
                printf("  %s %s x %d,%d from %d,%d: returned %d, %s\n", name, api == 0 ? "StretchBlt" : "StretchDIBits", c[0], c[1], c[2], c[3], result, painted(bits, 3));
            }
            if (layout == 2)
                continue;
            for (int i = 0; i < count; i++) {
                const int *c = cases[i];
                PatBlt(dc, 0, 0, W, H, WHITENESS);
                int result = api == 0 ? StretchBlt(dc, 50, c[0], 1, c[1], vsrc, 0, c[2], 1, c[3], SRCCOPY)
                                      : StretchDIBits(dc, 50, c[0], 1, c[1], 0, c[2], 1, c[3], vbits, &vbi, DIB_RGB_COLORS, SRCCOPY);
                GdiFlush();
                int column = layout == 0 ? 50 : W - 1 - 50;
                printf("  %s %s y %d,%d from %d,%d: returned %d, %s\n", name, api == 0 ? "StretchBlt" : "StretchDIBits", c[0], c[1], c[2], c[3], result, painted_column(bits, column));
            }
        }
        PatBlt(dc, 0, 0, W, H, WHITENESS);
        PatBlt(dc, 18, 3, -8, 1, BLACKNESS);
        GdiFlush();
        printf("  %s PatBlt x 18,-8: %s\n", name, painted(bits, 3));
        PatBlt(dc, 0, 0, W, H, WHITENESS);
        PatBlt(dc, 50, 18, 1, -8, BLACKNESS);
        GdiFlush();
        printf("  %s PatBlt y 18,-8: %s\n", name, painted_column(bits, layout == 0 ? 50 : W - 1 - 50));
        PatBlt(dc, 0, 0, W, H, WHITENESS);
        int result = BitBlt(dc, 18, 3, -8, 1, src, 0, 0, SRCCOPY);
        GdiFlush();
        printf("  %s BitBlt x 18,-8 from 0: returned %d, %s\n", name, result, painted(bits, 3));
        /* Both at once: a 2 x 2 picture of a 4 x 4 block. */
        PatBlt(dc, 0, 0, W, H, WHITENESS);
        StretchBlt(dc, 18, 13, -8, -4, src, 2, 0, 4, 1, SRCCOPY);
        GdiFlush();
        printf("  %s StretchBlt x 18,-8 y 13,-4 from x 2,4: rows %s", name, painted_column(bits, layout == 0 ? 12 : W - 1 - 12));
        int top = 0;
        while (top < H && (bits[top * W + (layout == 0 ? 12 : W - 1 - 12)] & 0xFFFFFF) == WHITE)
            top++;
        printf("; its first row %s\n", top < H ? painted(bits, top) : "nothing");
    }
    /* A mirrored source too (its logical 0 the grey), the same size and
     * stretched; the same width with another height; a bottom-up DIB. */
    {
        static const int both[][4] = {{10, 4, 0, 4}, {10, 4, 2, 4}, {10, 8, 0, 4}, {14, -4, 4, -4}, {14, -4, 0, 4}, {10, 1, 0, 1}};
        SetLayout(src, LAYOUT_RTL);
        for (int layout = 1; layout < 3; layout++) {
            SetLayout(dc, layout == 1 ? LAYOUT_RTL : LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED);
            for (int i = 0; i < 6; i++) {
                const int *c = both[i];
                PatBlt(dc, 0, 0, W, H, WHITENESS);
                StretchBlt(dc, c[0], 3, c[1], 1, src, c[2], 0, c[3], 1, SRCCOPY);
                GdiFlush();
                printf("  %s StretchBlt x %d,%d from a mirrored source's %d,%d: %s\n", layout == 1 ? "mirrored" : "mirrored, preserved", c[0], c[1], c[2], c[3], painted(bits, 3));
            }
        }
        SetLayout(src, 0);
        SetLayout(dc, 0);
        static const int tall[][6] = {{14, -4, 6, -4, 2, 1}, {10, 4, 2, 4, 2, 1}, {14, -4, 6, -4, -1, 1}, {14, -4, 6, -4, 1, -1}};
        for (int i = 0; i < 4; i++) {
            const int *c = tall[i];
            PatBlt(dc, 0, 0, W, H, WHITENESS);
            StretchBlt(dc, c[0], 3, c[1], c[4], src, c[2], 0, c[3], c[5], SRCCOPY);
            GdiFlush();
            const char *row = painted(bits, 3);
            if (strcmp(row, "nothing") == 0)
                row = painted(bits, 2);
            printf("  unmirrored StretchBlt x %d,%d from %d,%d, heights %d from %d: %s\n", c[0], c[1], c[2], c[3], c[4], c[5], row);
        }
        BITMAPINFO up = vbi;
        up.bmiHeader.biHeight = 8;
        DWORD upbits[8];
        for (int i = 0; i < 8; i++)
            upbits[i] = colors[7 - i];
        static const int ys[][4] = {{10, 8, 2, 4}, {10, 2, 2, 1}, {10, 8, 6, -4}, {10, 2, 2, -1}, {18, -8, 2, 4}, {10, 8, 6, 4}};
        for (int i = 0; i < 6; i++) {
            const int *c = ys[i];
            PatBlt(dc, 0, 0, W, H, WHITENESS);
            int result = StretchDIBits(dc, 50, c[0], 1, c[1], 0, c[2], 1, c[3], upbits, &up, DIB_RGB_COLORS, SRCCOPY);
            GdiFlush();
            printf("  unmirrored StretchDIBits y %d,%d from a bottom-up DIB's %d,%d: returned %d, %s\n", c[0], c[1], c[2], c[3], result, painted_column(bits, 50));
        }
    }
    DeleteDC(src);
    DeleteDC(vsrc);
    DeleteDC(dc);
}

/* ---- #843: where the pieces of a run lie on a mirrored DC -------------- */

/* The black pixels of rows 0..60 column by column, from the first column
 * that has any: its x, then a digit a column (0-9, then a-z). */
static const char *profile(const DWORD *bits) {
    static char out[W + 32];
    int l, r;
    span_of(bits, 0, 60, 0, &l, &r);
    if (r < 0)
        return "nothing";
    int n = sprintf(out, "%d ", l);
    for (int x = l; x <= r; x++) {
        int count = 0;
        for (int y = 0; y < 60; y++)
            count += (bits[y * W + x] & 0xFFFFFF) == 0;
        out[n++] = (char)(count < 10 ? '0' + count : count < 36 ? 'a' + count - 10 : 'z');
    }
    out[n] = 0;
    return out;
}

static void text_more(const WCHAR *face, HFONT hfont) {
    static const WCHAR *const strings[] = {L"Hi",   L"Hi ",  L" Hi",   L"Hi  ",   L"Hi:",    L"Hi!",    L"Hi.",  L":Hi", L"Hi1", L"Hi 1", L"12",  L"12:", L"1 2", L"(Hi)", L"Hi (L)",
                                           L"Hi: Lb", L"Hi Lb:", L"-5", L"5-",   L"5%",     L"a/b",    L"1+2",  L"$5",  L"5$",  L"1,2",  L"1.5", L"#1",  L"L...", L"Hi?",  L"H-i",
                                           L"Hi L", L"H i L"};
    DWORD *bits;
    HDC dc = dib(&bits);
    SelectObject(dc, hfont);
    printf("pieces of a run (#843), %ls: each is the first inked column and a digit a column (its black pixels)\n", face);
    for (int i = 0; i < (int)(sizeof strings / sizeof strings[0]); i++) {
        const WCHAR *s = strings[i];
        int n = (int)wcslen(s);
        SIZE size;
        SetLayout(dc, 0);
        GetTextExtentPoint32W(dc, s, n, &size);
        printf("  %ls \"%ls\" (%ld wide):\n", face, s, size.cx);
        for (int how = 0; how < 9; how++) {
            static const char *const names[] = {"unmirrored TextOutW at 10", "unmirrored TA_RTLREADING at 10", "mirrored TextOutW at 10", "mirrored TA_RTLREADING at 10", "mirrored TA_CENTER at 100",
                                                "mirrored TA_RIGHT at 100",  "mirrored DrawTextW DT_LEFT in [20, 120)", "mirrored DrawTextW DT_RTLREADING in [20, 120)", "unmirrored TA_RTLREADING | TA_RIGHT at 100"};
            PatBlt(dc, 0, 0, W, H, WHITENESS);
            SetLayout(dc, how >= 2 && how <= 7 ? LAYOUT_RTL : 0);
            SetBkMode(dc, TRANSPARENT);
            UINT align = how == 1 || how == 3 ? TA_RTLREADING : how == 4 ? TA_CENTER : how == 5 ? TA_RIGHT : how == 8 ? TA_RTLREADING | TA_RIGHT : TA_LEFT;
            SetTextAlign(dc, align);
            if (how == 6 || how == 7) {
                RECT r = {20, 4, 120, 34};
                DrawTextW(dc, s, n, &r, DT_SINGLELINE | DT_NOPREFIX | DT_LEFT | (how == 7 ? DT_RTLREADING : 0));
            } else
                TextOutW(dc, how == 4 || how == 5 || how == 8 ? 100 : 10, 4, s, n);
            SetTextAlign(dc, TA_LEFT);
            GdiFlush();
            printf("    %s: %s\n", names[how], profile(bits));
        }
    }
    /* Widths given (ExtTextOut's dx) and an opaque background. */
    PatBlt(dc, 0, 0, W, H, WHITENESS);
    SetLayout(dc, LAYOUT_RTL);
    INT dx[3] = {20, 20, 20};
    ExtTextOutW(dc, 10, 4, 0, 0, L"Hi ", 3, dx);
    GdiFlush();
    printf("  %ls mirrored ExtTextOutW \"Hi \" with 20s at 10: %s\n", face, profile(bits));
    PatBlt(dc, 0, 0, W, H, WHITENESS);
    ExtTextOutW(dc, 10, 4, 0, 0, L"Hi:", 3, dx);
    GdiFlush();
    printf("  %ls mirrored ExtTextOutW \"Hi:\" with 20s at 10: %s\n", face, profile(bits));
    PatBlt(dc, 0, 0, W, H, WHITENESS);
    SetBkMode(dc, OPAQUE);
    SetBkColor(dc, GREY);
    TextOutW(dc, 10, 4, L"Hi ", 3);
    GdiFlush();
    int l, r;
    span(bits, 0, 60, &l, &r);
    printf("  %ls mirrored opaque TextOutW \"Hi \" at 10: ink %s, all of it %d-%d\n", face, profile(bits), l, r);
    SetBkMode(dc, TRANSPARENT);
    PatBlt(dc, 0, 0, W, H, WHITENESS);
    MoveToEx(dc, 10, 4, 0);
    SetTextAlign(dc, TA_UPDATECP);
    TextOutW(dc, 0, 0, L"Hi:", 3);
    TextOutW(dc, 0, 0, L"Lb ", 3);
    POINT at;
    GetCurrentPositionEx(dc, &at);
    SetTextAlign(dc, TA_LEFT);
    GdiFlush();
    printf("  %ls mirrored TA_UPDATECP \"Hi:\" then \"Lb \" from 10: %s; the position then %ld\n", face, profile(bits), at.x);
    DeleteDC(dc);
}

/* ---- #844, #843, #845: an unmirrored window's answers ------------------ */

static void edit_sweep(const char *what, HWND e) {
    RECT rc, fmt = {0};
    GetClientRect(e, &rc);
    SendMessageW(e, EM_GETRECT, 0, (LPARAM)&fmt);
    printf("  %s: client %ld x %ld, EM_GETRECT %ld %ld %ld %ld, EM_POSFROMCHAR 0..6:", what, rc.right, rc.bottom, fmt.left, fmt.top, fmt.right, fmt.bottom);
    for (int i = 0; i <= 6; i++) {
        LRESULT p = SendMessageW(e, EM_POSFROMCHAR, i, 0);
        printf(" %d,%d", (short)LOWORD(p), (short)HIWORD(p));
    }
    printf("; EM_CHARFROMPOS from x:");
    int last = -2;
    for (int x = 0; x < rc.right; x++) {
        int c = (short)LOWORD(SendMessageW(e, EM_CHARFROMPOS, 0, MAKELPARAM(x, 8)));
        if (c != last) {
            printf(" %d:%d", x, c);
            last = c;
        }
    }
    printf("\n");
}

static void caret_of(const char *what, HWND e, int at) {
    SetFocus(e);
    SendMessageW(e, EM_SETSEL, at, at);
    spin(50);
    POINT caret = {-1, -1};
    GetCaretPos(&caret);
    RECT fmt = {0}, rc;
    GetClientRect(e, &rc);
    SendMessageW(e, EM_GETRECT, 0, (LPARAM)&fmt);
    printf("  %s: client %ld x %ld, EM_GETRECT %ld %ld %ld %ld, the caret before character %d: %ld,%ld\n", what, rc.right, rc.bottom, fmt.left, fmt.top, fmt.right, fmt.bottom, at, caret.x, caret.y);
}

static void scroll_state(const char *what, HWND hwnd, LONG object) {
    SCROLLBARINFO info = {0};
    info.cbSize = sizeof info;
    SetLastError(0);
    BOOL ok = GetScrollBarInfo(hwnd, object, &info);
    DWORD error = GetLastError();
    RECT base;
    GetWindowRect(ctl, &base);
    printf("  %s: GetScrollBarInfo %d (error %lu): bar %ld %ld %ld %ld, line button %d, thumb %d..%d, states %lx %lx %lx %lx %lx %lx\n", what, ok, error, info.rcScrollBar.left - base.left,
           info.rcScrollBar.top - base.top, info.rcScrollBar.right - base.left, info.rcScrollBar.bottom - base.top, info.dxyLineButton, info.xyThumbTop, info.xyThumbBottom, info.rgstate[0],
           info.rgstate[1], info.rgstate[2], info.rgstate[3], info.rgstate[4], info.rgstate[5]);
}

static void combo_info(const char *what, HWND combo) {
    COMBOBOXINFO info = {0};
    info.cbSize = sizeof info;
    BOOL ok = GetComboBoxInfo(combo, &info);
    WCHAR item[32] = L"none", list[32] = L"none";
    if (info.hwndItem)
        GetClassNameW(info.hwndItem, item, 32);
    if (info.hwndList)
        GetClassNameW(info.hwndList, list, 32);
    RECT cr, lr = {0};
    GetWindowRect(combo, &cr);
    if (info.hwndList)
        GetWindowRect(info.hwndList, &lr);
    printf("  %s: GetComboBoxInfo %d: item %ld %ld %ld %ld, button %ld %ld %ld %ld (state %lx), hwndCombo is it %d, hwndItem %ls (the combo box %d, its child %d), hwndList %ls (its child %d, visible %d, style %08lx, %ld x %ld)\n",
           what, ok, info.rcItem.left, info.rcItem.top, info.rcItem.right, info.rcItem.bottom, info.rcButton.left, info.rcButton.top, info.rcButton.right, info.rcButton.bottom, info.stateButton,
           info.hwndCombo == combo, item, info.hwndItem == combo, info.hwndItem && GetParent(info.hwndItem) == combo, list, info.hwndList && GetParent(info.hwndList) == combo,
           info.hwndList ? IsWindowVisible(info.hwndList) : -1, info.hwndList ? (DWORD)GetWindowLongW(info.hwndList, GWL_STYLE) : 0, lr.right - lr.left, lr.bottom - lr.top);
    (void)cr;
}

/* A menu's steps: the keys pressed one after another while it is up, and
 * after each what is on the screen. */
static const int *menu_keys;
static int menu_key_count, menu_step, menu_idles, menu_running;
static DWORD menu_pressed_at;
static HMENU menu_named[4];
static const char *menu_names[4];
static UINT select_item, select_flags;
static HMENU select_menu;
static HWND menu_owner;

static BOOL CALLBACK popup_lister(HWND hwnd, LPARAM lp) {
    WCHAR cls[32] = {0};
    GetClassNameW(hwnd, cls, 32);
    if (wcscmp(cls, L"#32768") == 0 && IsWindowVisible(hwnd)) {
        RECT rc;
        GetWindowRect(hwnd, &rc);
        printf(" [%ld..%ld, top %ld]", rc.left, rc.right, rc.top);
        ++*(int *)lp;
    }
    return TRUE;
}

static const char *menu_name(HMENU menu) {
    for (int i = 0; i < 4; i++)
        if (menu_named[i] && menu_named[i] == menu)
            return menu_names[i];
    return menu ? "another menu" : "no menu";
}

static void menu_report(const char *when) {
    int count = 0;
    printf("    %s: popups", when);
    EnumWindows(popup_lister, (LPARAM)&count);
    if (!count)
        printf(" none");
    printf("; selected %u of %s (flags %04x)\n", select_item, menu_name(select_menu), select_flags);
}

static void end_menu(void) {
    typedef BOOL(WINAPI * end_menu_fn)(void);
    end_menu_fn fn = (end_menu_fn)(void *)GetProcAddress(GetModuleHandleW(L"user32.dll"), "EndMenu");
    if (fn)
        fn();
    else
        press_key(VK_ESCAPE);
}

static const char *key_name(int vk) {
    return vk == VK_DOWN ? "Down" : vk == VK_UP ? "Up" : vk == VK_LEFT ? "Left" : vk == VK_RIGHT ? "Right" : vk == VK_RETURN ? "Enter" : vk == VK_ESCAPE ? "Escape" : "a key";
}

static void menu_details(HWND popup);

/* Called whenever the menu's loop is idle (WM_ENTERIDLE) and from a timer. */
static void menu_tick(HWND popup) {
    if (!menu_running)
        return;
    /* (On Windows wait for the key to be taken; OTW's loop is idle only
     * once it has been.) */
    if (self_drive && GetTickCount() - menu_pressed_at < 200)
        return;
    if (menu_step == 0) {
        menu_report("opened");
        if (popup)
            menu_details(popup);
    } else {
        char when[32];
        sprintf(when, "after %s", key_name(menu_keys[menu_step - 1]));
        menu_report(when);
    }
    if (menu_step < menu_key_count) {
        menu_pressed_at = GetTickCount();
        press_key(menu_keys[menu_step++]);
        return;
    }
    menu_running = 0;
    printf("    WM_ENTERIDLE came %d times for %d keys\n", menu_idles, menu_step);
    fflush(stdout);
    end_menu();
}

static void family_notify(NMHDR *hdr);
static HWND dropped_picker;

static LRESULT CALLBACK menu_owner_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_ENTERIDLE:
        if (wp == MSGF_MENU) {
            menu_idles++;
            menu_tick((HWND)lp);
        }
        return 0;
    case WM_TIMER:
        if (wp == 78)
            menu_tick(0);
        if (wp == 80) {
            KillTimer(hwnd, 80);
            press_key(VK_ESCAPE);
            SetTimer(hwnd, 81, 1500, 0);
        }
        if (wp == 81) {
            /* Escape did not close the date picker's calendar. */
            KillTimer(hwnd, 81);
            if (dropped_picker && SendMessageW(dropped_picker, DTM_GETMONTHCAL, 0, 0)) {
                RECT wr;
                GetWindowRect(hwnd, &wr);
                printf("    (still down after Escape)\n");
                SendMessageW(dropped_picker, 0x100D /* DTM_CLOSEMONTHCAL */, 0, 0);
                click_at(wr.left + 5, wr.bottom - 30);
            }
        }
        if (wp == 79 && menu_running) {
            menu_running = 0;
            printf("    (out of time)\n");
            end_menu();
            press_key(VK_ESCAPE);
        }
        return 0;
    case WM_MENUSELECT:
        select_item = LOWORD(wp);
        select_flags = HIWORD(wp);
        select_menu = (HMENU)lp;
        return 0;
    case WM_COMMAND:
        printf("    WM_COMMAND %d\n", LOWORD(wp));
        return 0;
    case WM_DRAWITEM: {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        static int said;
        if (!said++)
            printf("  WM_DRAWITEM of the owner-drawn button: its rectangle %ld %ld %ld %ld, the DC's layout %lx\n", d->rcItem.left, d->rcItem.top, d->rcItem.right, d->rcItem.bottom, GetLayout(d->hDC));
        FillRect(d->hDC, &d->rcItem, (HBRUSH)GetStockObject(GRAY_BRUSH));
        return TRUE;
    }
    case WM_HSCROLL:
        if (lp) {
            WCHAR cls[32] = {0};
            GetClassNameW((HWND)lp, cls, 32);
            printf("    WM_HSCROLL code %d, position %d from %ls\n", LOWORD(wp), HIWORD(wp), cls);
        }
        return 0;
    case WM_NOTIFY: {
        NMHDR *hdr = (NMHDR *)lp;
        family_notify(hdr);
        if (hdr->code == (UINT)UDN_DELTAPOS) {
            NMUPDOWN *ud = (NMUPDOWN *)lp;
            printf("    UDN_DELTAPOS: position %d, delta %d\n", ud->iPos, ud->iDelta);
        }
        if (hdr->code == (UINT)HDN_ITEMCHANGEDW || hdr->code == (UINT)HDN_ITEMCHANGEDA) {
            NMHEADERW *nh = (NMHEADERW *)lp;
            if (nh->pitem && (nh->pitem->mask & HDI_WIDTH))
                printf("    HDN_ITEMCHANGED: item %d is %d wide\n", nh->iItem, nh->pitem->cxy);
        }
        return 0;
    }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void print_bar_info(const char *what, HWND hwnd, LONG object, LONG item, HWND relative) {
    MENUBARINFO info = {0};
    info.cbSize = sizeof info;
    SetLastError(0);
    BOOL ok = GetMenuBarInfo(hwnd, object, item, &info);
    DWORD error = GetLastError();
    RECT base;
    GetWindowRect(relative, &base);
    printf("      %s: GetMenuBarInfo %d (error %lu): %ld %ld %ld %ld, menu %s, popup window %d, bar focused %d, focused %d\n", what, ok, error, info.rcBar.left - base.left, info.rcBar.top - base.top,
           info.rcBar.right - base.left, info.rcBar.bottom - base.top, menu_name(info.hMenu), info.hwndMenu != 0, info.fBarFocused, info.fFocused);
}

/* What a popup's window says of its items (relative to it). */
static void menu_details(HWND popup) {
    WCHAR cls[32] = {0};
    GetClassNameW(popup, cls, 32);
    if (wcscmp(cls, L"#32768") != 0)
        return;
    HMENU menu = (HMENU)SendMessageW(popup, 0x01E1 /* MN_GETHMENU */, 0, 0);
    RECT base;
    GetWindowRect(popup, &base);
    printf("      the popup %ld x %ld: MN_GETHMENU %s\n", base.right - base.left, base.bottom - base.top, menu_name(menu));
    for (int i = 0; i < 3 && menu; i++) {
        RECT rc = {0};
        SetLastError(0);
        BOOL ok = GetMenuItemRect(0, menu, i, &rc);
        BOOL with_owner = GetMenuItemRect(menu_owner, menu, i, &rc);
        printf("      GetMenuItemRect %d: %d (with the owner %d): %ld %ld %ld %ld\n", i, ok, with_owner, rc.left - base.left, rc.top - base.top, rc.right - base.left, rc.bottom - base.top);
    }
    print_bar_info("the popup, OBJID_CLIENT, 0", popup, OBJID_CLIENT, 0, popup);
    print_bar_info("the popup, OBJID_CLIENT, 2", popup, OBJID_CLIENT, 2, popup);
    if (GetMenu(menu_owner)) {
        print_bar_info("the owner, OBJID_MENU, 0, meanwhile", menu_owner, OBJID_MENU, 0, menu_owner);
        print_bar_info("the owner, OBJID_MENU, 1, meanwhile", menu_owner, OBJID_MENU, 1, menu_owner);
    }
}

/* Run one menu: `start` puts it up (it returns when the menu is down). */
static void menu_run(const char *what, HWND owner, const int *keys, int count, void (*start)(HWND)) {
    printf("  %s:\n", what);
    fflush(stdout);
    menu_keys = keys;
    menu_key_count = count;
    menu_step = 0;
    menu_idles = 0;
    menu_running = 1;
    menu_pressed_at = 0;
    menu_owner = owner;
    select_item = 0, select_flags = 0, select_menu = 0;
    SetForegroundWindow(owner);
    if (self_drive)
        SetTimer(owner, 78, 60, 0);
    SetTimer(owner, 79, 8000, 0);
    start(owner);
    KillTimer(owner, 78);
    KillTimer(owner, 79);
    menu_running = 0;
    spin(100);
}

static HMENU track_menu;
static void start_track(HWND owner) { TrackPopupMenu(track_menu, TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD, 300, 200, 0, owner, 0); }
static void start_file(HWND owner) { SendMessageW(owner, WM_SYSCOMMAND, SC_KEYMENU, 'f'); }
static void start_bar(HWND owner) { SendMessageW(owner, WM_SYSCOMMAND, SC_KEYMENU, 0); }

static void drag(int x0, int y0, int x1, int y1) {
    int cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_MOUSE;
    in.mi.dx = (x0 * 65536 + cx - 1) / cx;
    in.mi.dy = (y0 * 65536 + cy - 1) / cy;
    in.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
    SendInput(1, &in, sizeof in);
    spin(100);
    in.mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    SendInput(1, &in, sizeof in);
    spin(100);
    for (int i = 1; i <= 4; i++) {
        int x = x0 + (x1 - x0) * i / 4, y = y0 + (y1 - y0) * i / 4;
        in.mi.dx = (x * 65536 + cx - 1) / cx;
        in.mi.dy = (y * 65536 + cy - 1) / cy;
        in.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
        SendInput(1, &in, sizeof in);
        spin(60);
    }
    in.mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(1, &in, sizeof in);
    spin(200);
}

/* The windows of #844, #843 and #845: `mirrored` 0 for a plain one. */
static void more_checks(int mirrored) {
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = menu_owner_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"MirrorMore";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES | ICC_TAB_CLASSES | ICC_BAR_CLASSES | ICC_TREEVIEW_CLASSES | ICC_UPDOWN_CLASS};
    InitCommonControlsEx(&icc);
    const char *kind = mirrored ? "a WS_EX_LAYOUTRTL" : "an unmirrored";
    printf("more (#844, #843, #845): %s frameless window at 100,100, 400 x 300\n", kind);
    HWND top = CreateWindowExW(mirrored ? WS_EX_LAYOUTRTL : 0, L"MirrorMore", L"MirrorMore", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 400, 300, 0, 0, inst, 0);
    ctl = top;
    SetForegroundWindow(top);
    spin(200);

    if (!mirrored) {
        /* The messages of windows as they are made. */
        log_moves = 1;
        printf(" a hidden child made at 10,10, 80 x 24:\n");
        HWND hidden = CreateWindowExW(0, L"MirrorCtl", L"", WS_CHILD, 10, 10, 80, 24, top, (HMENU)31, inst, 0);
        printf(" shown (ShowWindow):\n");
        ShowWindow(hidden, SW_SHOW);
        printf(" hidden again:\n");
        ShowWindow(hidden, SW_HIDE);
        DestroyWindow(hidden);
        printf(" a visible child made at 10,10, 80 x 24:\n");
        HWND child = CreateWindowExW(0, L"MirrorCtl", L"", WS_CHILD | WS_VISIBLE, 10, 10, 80, 24, top, (HMENU)32, inst, 0);
        printf(" SetWindowPos(SWP_NOSIZE | SWP_NOZORDER) to where it is:\n");
        SetWindowPos(child, 0, 10, 10, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
        printf(" SetWindowPos to 12,10, 80 x 24 (moved alone):\n");
        SetWindowPos(child, 0, 12, 10, 80, 24, SWP_NOZORDER);
        printf(" SetWindowPos to 12,10, 90 x 24 (sized alone):\n");
        SetWindowPos(child, 0, 12, 10, 90, 24, SWP_NOZORDER);
        printf(" SetWindowPos(SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER):\n");
        SetWindowPos(child, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        printf(" SetWindowPos(SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED):\n");
        SetWindowPos(child, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
        printf(" SetWindowPos(HWND_TOP, SWP_NOMOVE | SWP_NOSIZE):\n");
        SetWindowPos(child, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        DestroyWindow(child);
        printf(" a visible child with a border made at 10,10, 80 x 24:\n");
        child = CreateWindowExW(0, L"MirrorCtl", L"", WS_CHILD | WS_VISIBLE | WS_BORDER, 10, 10, 80, 24, top, (HMENU)33, inst, 0);
        DestroyWindow(child);
        printf(" a visible frameless top-level window made at 520,100, 100 x 100:\n");
        HWND popup = CreateWindowExW(0, L"MirrorCtl", L"MirrorTop", WS_POPUP | WS_VISIBLE, 520, 100, 100, 100, 0, (HMENU)0, inst, 0);
        DestroyWindow(popup);
        printf(" a hidden framed top-level window made at 520,100, 200 x 100:\n");
        HWND framed = CreateWindowExW(0, L"MirrorCtl", L"MirrorTop", WS_OVERLAPPEDWINDOW, 520, 100, 200, 100, 0, (HMENU)0, inst, 0);
        printf(" shown (ShowWindow):\n");
        ShowWindow(framed, SW_SHOW);
        printf(" MoveWindow to 520,110:\n");
        MoveWindow(framed, 520, 110, 200, 100, TRUE);
        DestroyWindow(framed);
        printf(" a visible framed top-level window made at 520,100, 200 x 100:\n");
        framed = CreateWindowExW(0, L"MirrorCtl", L"MirrorTop", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 520, 100, 200, 100, 0, (HMENU)0, inst, 0);
        DestroyWindow(framed);
        log_moves = 0;
        SetForegroundWindow(top);
        spin(100);

        /* Scroll bars. */
        printf(" scroll bars:\n");
        HWND both = CreateWindowExW(0, L"MirrorCtl", L"", WS_CHILD | WS_VISIBLE | WS_HSCROLL | WS_VSCROLL, 10, 40, 150, 100, top, (HMENU)34, inst, 0);
        SCROLLINFO si = {sizeof si, SIF_RANGE | SIF_PAGE | SIF_POS, 0, 100, 10, 0, 0};
        SetScrollInfo(both, SB_HORZ, &si, TRUE);
        SetScrollInfo(both, SB_VERT, &si, TRUE);
        scroll_state("a child's horizontal bar (150 x 100 at 10,40; 0..100, page 10, at 0)", both, OBJID_HSCROLL);
        scroll_state("its vertical bar", both, OBJID_VSCROLL);
        scroll_state("its OBJID_CLIENT", both, OBJID_CLIENT);
        si.fMask = SIF_POS;
        si.nPos = 45;
        SetScrollInfo(both, SB_HORZ, &si, TRUE);
        SetScrollInfo(both, SB_VERT, &si, TRUE);
        scroll_state("the horizontal bar at 45", both, OBJID_HSCROLL);
        scroll_state("the vertical bar at 45", both, OBJID_VSCROLL);
        si.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
        si.nPage = 0;
        si.nMax = 1000;
        si.nPos = 500;
        SetScrollInfo(both, SB_HORZ, &si, TRUE);
        scroll_state("the horizontal bar 0..1000, no page, at 500", both, OBJID_HSCROLL);
        si.nPage = 600;
        si.nPos = 100;
        SetScrollInfo(both, SB_HORZ, &si, TRUE);
        scroll_state("the horizontal bar 0..1000, page 600, at 100", both, OBJID_HSCROLL);
        EnableScrollBar(both, SB_HORZ, ESB_DISABLE_BOTH);
        scroll_state("the horizontal bar disabled", both, OBJID_HSCROLL);
        ShowScrollBar(both, SB_VERT, FALSE);
        scroll_state("the vertical bar hidden", both, OBJID_VSCROLL);
        scroll_state("the horizontal bar then", both, OBJID_HSCROLL);
        scroll_state("the top window's horizontal bar (it has none)", top, OBJID_HSCROLL);
        HWND vbar = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_VERT, 170, 40, 17, 100, top, (HMENU)35, inst, 0);
        si.nPage = 10;
        si.nMax = 100;
        si.nPos = 45;
        SetScrollInfo(vbar, SB_CTL, &si, TRUE);
        scroll_state("a vertical scroll bar control (17 x 100 at 170,40; 0..100, page 10, at 45)", vbar, OBJID_CLIENT);
        scroll_state("its OBJID_VSCROLL", vbar, OBJID_VSCROLL);
        HWND hbar = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_HORZ, 200, 40, 40, 17, top, (HMENU)36, inst, 0);
        SetScrollInfo(hbar, SB_CTL, &si, TRUE);
        scroll_state("a horizontal scroll bar control 40 wide (at 200,40)", hbar, OBJID_CLIENT);
        HWND tiny = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_HORZ, 200, 60, 30, 17, top, (HMENU)37, inst, 0);
        SetScrollInfo(tiny, SB_CTL, &si, TRUE);
        scroll_state("one 30 wide (at 200,60)", tiny, OBJID_CLIENT);
        DestroyWindow(both);
        DestroyWindow(vbar);
        DestroyWindow(hbar);
        DestroyWindow(tiny);

        /* Combo boxes. */
        printf(" combo boxes (150 x 120 at 10,150):\n");
        static const struct {
            const char *what;
            DWORD style;
        } kinds[] = {{"CBS_DROPDOWN", CBS_DROPDOWN}, {"CBS_DROPDOWNLIST", CBS_DROPDOWNLIST}, {"CBS_SIMPLE", CBS_SIMPLE}};
        for (int i = 0; i < 3; i++) {
            HWND combo = CreateWindowExW(0, L"COMBOBOX", L"", WS_CHILD | WS_VISIBLE | kinds[i].style, 10, 150, 150, 120, top, (HMENU)40, inst, 0);
            SendMessageW(combo, CB_ADDSTRING, 0, (LPARAM)L"first");
            SendMessageW(combo, CB_ADDSTRING, 0, (LPARAM)L"second");
            combo_info(kinds[i].what, combo);
            if (i < 2) {
                SendMessageW(combo, CB_SHOWDROPDOWN, TRUE, 0);
                spin(200);
                combo_info("  dropped", combo);
                SendMessageW(combo, CB_SHOWDROPDOWN, FALSE, 0);
                spin(100);
            }
            DestroyWindow(combo);
        }
    }

    /* Edits. */
    printf(" edits (\"abcdef\", 150 x 24 at 10,10 unless said):\n");
    HWND e1 = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"abcdef", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 10, 150, 24, top, (HMENU)50, inst, 0);
    edit_sweep("WS_EX_CLIENTEDGE, the System font", e1);
    caret_of("WS_EX_CLIENTEDGE, the System font", e1, 3);
    DestroyWindow(e1);
    HWND e2 = CreateWindowExW(WS_EX_CLIENTEDGE | WS_EX_RTLREADING | WS_EX_RIGHT, L"EDIT", L"abcdef", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 10, 150, 24, top, (HMENU)51, inst, 0);
    printf("  with WS_EX_RTLREADING | WS_EX_RIGHT: style %08lx, extended %08lx\n", (DWORD)GetWindowLongW(e2, GWL_STYLE), (DWORD)GetWindowLongW(e2, GWL_EXSTYLE));
    edit_sweep("WS_EX_RTLREADING | WS_EX_RIGHT, the System font", e2);
    SendMessageW(e2, WM_SETFONT, (WPARAM)font(L"Arial", -16), TRUE);
    edit_sweep("WS_EX_RTLREADING | WS_EX_RIGHT, Arial", e2);
    caret_of("WS_EX_RTLREADING | WS_EX_RIGHT, Arial", e2, 3);
    SetWindowTextW(e2, L"ab: cd");
    edit_sweep("the same with \"ab: cd\"", e2);
    SetWindowTextW(e2, L"abcde.");
    edit_sweep("the same with \"abcde.\"", e2);
    DestroyWindow(e2);
    HWND e3 = CreateWindowExW(WS_EX_CLIENTEDGE | WS_EX_RTLREADING, L"EDIT", L"abcdef", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 10, 150, 24, top, (HMENU)52, inst, 0);
    SendMessageW(e3, WM_SETFONT, (WPARAM)font(L"Arial", -16), TRUE);
    printf("  with WS_EX_RTLREADING alone: style %08lx, extended %08lx\n", (DWORD)GetWindowLongW(e3, GWL_STYLE), (DWORD)GetWindowLongW(e3, GWL_EXSTYLE));
    edit_sweep("WS_EX_RTLREADING alone, Arial", e3);
    SetWindowTextW(e3, L"abcde.");
    edit_sweep("the same with \"abcde.\"", e3);
    print_spans("the same", e3, 0, 24);
    DestroyWindow(e3);
    HWND e4 = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"abcdef", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 10, 150, 24, top, (HMENU)53, inst, 0);
    SendMessageW(e4, WM_SETFONT, (WPARAM)font(L"Arial", -16), TRUE);
    edit_sweep("WS_EX_CLIENTEDGE, Arial", e4);
    DestroyWindow(e4);
    if (!mirrored) {
        static const struct {
            const char *what;
            DWORD ex_style, style;
            int height;
        } kinds[] = {{"WS_BORDER, 24 high", 0, WS_BORDER, 24},
                     {"no border, 24 high", 0, 0, 24},
                     {"WS_EX_CLIENTEDGE, 18 high", WS_EX_CLIENTEDGE, 0, 18},
                     {"WS_EX_CLIENTEDGE, 21 high", WS_EX_CLIENTEDGE, 0, 21},
                     {"WS_EX_CLIENTEDGE, 22 high", WS_EX_CLIENTEDGE, 0, 22},
                     {"WS_EX_CLIENTEDGE, 40 high", WS_EX_CLIENTEDGE, 0, 40},
                     {"WS_BORDER, 18 high", 0, WS_BORDER, 18},
                     {"WS_BORDER, 20 high", 0, WS_BORDER, 20},
                     {"WS_EX_CLIENTEDGE and WS_BORDER, 30 high", WS_EX_CLIENTEDGE, WS_BORDER, 30},
                     {"WS_EX_CLIENTEDGE, multiline, 60 high", WS_EX_CLIENTEDGE, ES_MULTILINE, 60},
                     {"WS_BORDER, multiline, 60 high", 0, WS_BORDER | ES_MULTILINE, 60},
                     {"no border, multiline, 60 high", 0, ES_MULTILINE, 60}};
        for (int i = 0; i < (int)(sizeof kinds / sizeof kinds[0]); i++) {
            HWND e = CreateWindowExW(kinds[i].ex_style, L"EDIT", L"abcdef", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL | kinds[i].style, 10, 10, 150, kinds[i].height, top, (HMENU)54, inst, 0);
            caret_of(kinds[i].what, e, 3);
            DestroyWindow(e);
        }
    }
    SetFocus(top);

    /* Menus: a popup with a submenu, by the keys. */
    HMENU popup = CreatePopupMenu(), sub = CreatePopupMenu();
    AppendMenuW(sub, MF_STRING, 611, L"Inner one");
    AppendMenuW(sub, MF_STRING, 612, L"Inner two");
    AppendMenuW(popup, MF_STRING, 601, L"First item");
    AppendMenuW(popup, MF_POPUP, (UINT_PTR)sub, L"More");
    AppendMenuW(popup, MF_STRING, 603, L"Third item");
    menu_named[0] = popup, menu_names[0] = "the popup";
    menu_named[1] = sub, menu_names[1] = "the submenu";
    menu_named[2] = 0, menu_named[3] = 0;
    track_menu = popup;
    printf(" menus of %s window:\n", kind);
    static const int open_right[] = {VK_DOWN, VK_DOWN, VK_RIGHT, VK_LEFT, VK_RETURN, VK_ESCAPE};
    static const int open_left[] = {VK_DOWN, VK_DOWN, VK_LEFT, VK_RIGHT, VK_DOWN};
    menu_run("TrackPopupMenu at 300,200, a submenu at its second item; Down, Down, Right, Left, Enter, Escape", top, open_right, 6, start_track);
    menu_run("the same; Down, Down, Left, Right, Down", top, open_left, 5, start_track);
    DestroyMenu(popup);

    /* The common controls one by one (#845). */
    printf(" common controls of %s window:\n", kind);
    HWND track = CreateWindowExW(0, TRACKBAR_CLASSW, L"", WS_CHILD | WS_VISIBLE | TBS_HORZ, 10, 40, 150, 30, top, (HMENU)60, inst, 0);
    SendMessageW(track, TBM_SETRANGE, TRUE, MAKELPARAM(0, 10));
    SendMessageW(track, TBM_SETPAGESIZE, 0, 3);
    SendMessageW(track, TBM_SETPOS, TRUE, 2);
    RECT thumb = {0}, channel = {0}, sr;
    SendMessageW(track, TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    SendMessageW(track, TBM_GETCHANNELRECT, 0, (LPARAM)&channel);
    print_place("  a trackbar (logical 10..160, 0..10 at 2)", track);
    printf("    TBM_GETTHUMBRECT %ld %ld %ld %ld, TBM_GETCHANNELRECT %ld %ld %ld %ld\n", thumb.left, thumb.top, thumb.right, thumb.bottom, channel.left, channel.top, channel.right, channel.bottom);
    GetWindowRect(track, &sr);
    UpdateWindow(top);
    spin(100);
    click_at(sr.right - 20, sr.top + (thumb.top + thumb.bottom) / 2);
    printf("    after a click 20 from the screen's right end of it: position %d\n", (int)SendMessageW(track, TBM_GETPOS, 0, 0));
    SendMessageW(track, TBM_SETPOS, TRUE, 5);
    click_at(sr.left + 20, sr.top + (thumb.top + thumb.bottom) / 2);
    printf("    from 5, after a click 20 from its left end: position %d\n", (int)SendMessageW(track, TBM_GETPOS, 0, 0));
    SendMessageW(track, TBM_SETPOS, TRUE, 5);
    SendMessageW(track, TBM_GETTHUMBRECT, 0, (LPARAM)&thumb);
    {
        /* Drag the thumb 30 to the screen's right. */
        POINT middle = {(thumb.left + thumb.right) / 2, (thumb.top + thumb.bottom) / 2};
        ClientToScreen(track, &middle);
        drag(middle.x, middle.y, middle.x + 30, middle.y);
        printf("    from 5, the thumb (at the screen's %ld) dragged 30 to the right: position %d\n", middle.x - 100, (int)SendMessageW(track, TBM_GETPOS, 0, 0));
    }
    SetFocus(track);
    SendMessageW(track, TBM_SETPOS, TRUE, 5);
    press_key(VK_RIGHT);
    spin(200);
    printf("    from 5, after the Right key: position %d\n", (int)SendMessageW(track, TBM_GETPOS, 0, 0));
    {
        static const int track_keys[] = {VK_LEFT, VK_UP, VK_DOWN, VK_PRIOR, VK_NEXT, VK_HOME, VK_END};
        static const char *const track_names[] = {"Left", "Up", "Down", "Page Up", "Page Down", "Home", "End"};
        for (int i = 0; i < 7; i++) {
            SendMessageW(track, TBM_SETPOS, TRUE, 5);
            press_key(track_keys[i]);
            spin(200);
            printf("    from 5, after %s: position %d\n", track_names[i], (int)SendMessageW(track, TBM_GETPOS, 0, 0));
        }
        printf("    WM_GETDLGCODE %lx\n", (long)SendMessageW(track, WM_GETDLGCODE, 0, 0));
    }
    DestroyWindow(track);

    HWND updown = CreateWindowExW(0, UPDOWN_CLASSW, L"", WS_CHILD | WS_VISIBLE | UDS_HORZ, 10, 80, 40, 20, top, (HMENU)61, inst, 0);
    SendMessageW(updown, UDM_SETRANGE32, 0, 10);
    SendMessageW(updown, UDM_SETPOS32, 0, 5);
    print_place("  a horizontal up-down (logical 10..50, 0..10 at 5)", updown);
    GetWindowRect(updown, &sr);
    UpdateWindow(top);
    click_at(sr.right - 8, (sr.top + sr.bottom) / 2);
    printf("    after a click on its half at the screen's right: position %d\n", (int)SendMessageW(updown, UDM_GETPOS32, 0, 0));
    SendMessageW(updown, UDM_SETPOS32, 0, 5);
    click_at(sr.left + 8, (sr.top + sr.bottom) / 2);
    printf("    from 5, after a click on its half at the screen's left: position %d\n", (int)SendMessageW(updown, UDM_GETPOS32, 0, 0));
    DestroyWindow(updown);

    HWND head = CreateWindowExW(0, WC_HEADERW, L"", WS_CHILD | WS_VISIBLE | HDS_HORZ, 170, 10, 220, 20, top, (HMENU)62, inst, 0);
    HDITEMW hi = {0};
    hi.mask = HDI_TEXT | HDI_WIDTH;
    hi.cxy = 60;
    hi.pszText = (WCHAR *)L"One";
    SendMessageW(head, HDM_INSERTITEMW, 0, (LPARAM)&hi);
    hi.cxy = 80;
    hi.pszText = (WCHAR *)L"Two";
    SendMessageW(head, HDM_INSERTITEMW, 1, (LPARAM)&hi);
    print_place("  a header (logical 170..390; items 60 and 80)", head);
    printf("    HDM_HITTEST along x (flags, item):");
    {
        UINT last_flags = 0xFFFF;
        int last_item = -9;
        for (int x = 0; x < 220; x++) {
            HDHITTESTINFO ht = {{x, 10}, 0, 0};
            SendMessageW(head, HDM_HITTEST, 0, (LPARAM)&ht);
            if (ht.flags != last_flags || ht.iItem != last_item) {
                printf(" %d:%x,%d", x, ht.flags, ht.iItem);
                last_flags = ht.flags, last_item = ht.iItem;
            }
        }
        printf("\n");
    }
    GetWindowRect(head, &sr);
    UpdateWindow(top);
    {
        /* The divider after the first item: 60 from the header's start. */
        int x = mirrored ? sr.right - 60 : sr.left + 60;
        drag(x, sr.top + 10, x + 12, sr.top + 10);
        HDITEMW got = {0};
        got.mask = HDI_WIDTH;
        SendMessageW(head, HDM_GETITEMW, 0, (LPARAM)&got);
        printf("    the first item's divider dragged 12 to the screen's right: it is %d wide\n", got.cxy);
    }
    DestroyWindow(head);

    HWND tree = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, 170, 40, 220, 50, top, (HMENU)63, inst, 0);
    TVINSERTSTRUCTW tv = {0};
    tv.hInsertAfter = TVI_LAST;
    tv.item.mask = TVIF_TEXT;
    tv.item.pszText = (WCHAR *)L"Root";
    HTREEITEM root = (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&tv);
    tv.hParent = root;
    tv.item.pszText = (WCHAR *)L"Leaf";
    SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&tv);
    print_place("  a tree view (logical 170..390)", tree);
    printf("    TVM_HITTEST along x of its first row (flags):");
    {
        UINT last_flags = 0xFFFF;
        for (int x = 0; x < 216; x++) {
            TVHITTESTINFO ht = {{x, 8}, 0, 0};
            SendMessageW(tree, TVM_HITTEST, 0, (LPARAM)&ht);
            if (ht.flags != last_flags) {
                printf(" %d:%x", x, ht.flags);
                last_flags = ht.flags;
            }
        }
        printf("\n");
    }
    GetWindowRect(tree, &sr);
    UpdateWindow(top);
    {
        /* The button is in the first 19 or so of the row. */
        POINT button = {10, 8};
        ClientToScreen(tree, &button);
        click_at(button.x, button.y);
        printf("    a click at its client 10,8 (the screen's %ld from the window's left): the root is %s\n", button.x - 100,
               (SendMessageW(tree, TVM_GETITEMSTATE, (WPARAM)root, TVIS_EXPANDED) & TVIS_EXPANDED) ? "expanded" : "collapsed");
    }
    DestroyWindow(tree);

    HWND tabs = CreateWindowExW(0, WC_TABCONTROLW, L"", WS_CHILD | WS_VISIBLE, 170, 100, 120, 28, top, (HMENU)64, inst, 0);
    for (int i = 0; i < 6; i++) {
        TCITEMW ti = {0};
        WCHAR text[16];
        wsprintfW(text, L"Tab %d", i);
        ti.mask = TCIF_TEXT;
        ti.pszText = text;
        SendMessageW(tabs, TCM_INSERTITEMW, i, (LPARAM)&ti);
    }
    UpdateWindow(top);
    spin(100);
    print_place("  a tab control with six tabs (logical 170..290)", tabs);
    {
        HWND spinner = FindWindowExW(tabs, 0, L"msctls_updown32", 0);
        RECT tr, ur = {0};
        GetWindowRect(tabs, &tr);
        if (spinner)
            GetWindowRect(spinner, &ur);
        printf("    its scroll buttons: %d, at the screen's %ld..%ld of the tab control's 0..%ld, LAYOUTRTL %d\n", spinner != 0, ur.left - tr.left, ur.right - tr.left, tr.right - tr.left,
               spinner ? (GetWindowLongW(spinner, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0 : -1);
        if (spinner) {
            click_at(ur.right - 5, (ur.top + ur.bottom) / 2);
            RECT first = {0};
            SendMessageW(tabs, TCM_GETITEMRECT, 0, (LPARAM)&first);
            printf("    after a click on the button at the screen's right: tab 0 is at %ld..%ld\n", first.left, first.right);
            click_at(ur.left + 5, (ur.top + ur.bottom) / 2);
            SendMessageW(tabs, TCM_GETITEMRECT, 0, (LPARAM)&first);
            printf("    after one on the button at the screen's left: tab 0 is at %ld..%ld\n", first.left, first.right);
        }
    }
    DestroyWindow(tabs);

    HWND owner_drawn = CreateWindowExW(0, L"BUTTON", L"", WS_CHILD | WS_VISIBLE | BS_OWNERDRAW, 10, 110, 80, 24, top, (HMENU)65, inst, 0);
    UpdateWindow(owner_drawn);
    UpdateWindow(top);
    spin(100);
    DestroyWindow(owner_drawn);
    DestroyWindow(top);
    ctl = 0;
}

/* A framed window's menu bar by the keys (#845), and GetMenuBarInfo. */
static void bar_checks(int mirrored) {
    HINSTANCE inst = GetModuleHandleW(0);
    HMENU bar = CreateMenu(), file = CreatePopupMenu(), edit = CreatePopupMenu(), view = CreatePopupMenu(), sub = CreatePopupMenu();
    AppendMenuW(sub, MF_STRING, 711, L"Inner one");
    AppendMenuW(file, MF_STRING, 701, L"Open");
    AppendMenuW(file, MF_POPUP, (UINT_PTR)sub, L"Recent");
    AppendMenuW(edit, MF_STRING, 703, L"Copy");
    AppendMenuW(view, MF_STRING, 704, L"Zoom");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)file, L"&File");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)edit, L"&Edit");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)view, L"&View");
    menu_named[0] = bar, menu_names[0] = "the menu bar";
    menu_named[1] = file, menu_names[1] = "File";
    menu_named[2] = edit, menu_names[2] = "Edit";
    menu_named[3] = view, menu_names[3] = "View";
    printf("the menu bar of %s framed window at 120,120, 300 x 200 (File, Edit, View; File's second item a submenu):\n", mirrored ? "a WS_EX_LAYOUTRTL" : "an unmirrored");
    HWND frame = CreateWindowExW(mirrored ? WS_EX_LAYOUTRTL : 0, L"MirrorMore", L"MirrorBar", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 120, 120, 300, 200, 0, bar, inst, 0);
    ctl = frame;
    SetForegroundWindow(frame);
    UpdateWindow(frame);
    spin(300);
    RECT wr;
    GetWindowRect(frame, &wr);
    for (int i = 0; i < 3; i++) {
        RECT ir = {0};
        BOOL ok = GetMenuItemRect(frame, bar, i, &ir);
        printf("  GetMenuItemRect %d: %d, %ld..%ld\n", i, ok, ir.left - wr.left, ir.right - wr.left);
    }
    menu_owner = frame;
    printf("  GetMenuBarInfo (relative to the window):\n");
    print_bar_info("OBJID_MENU, 0", frame, OBJID_MENU, 0, frame);
    print_bar_info("OBJID_MENU, 1", frame, OBJID_MENU, 1, frame);
    print_bar_info("OBJID_MENU, 3", frame, OBJID_MENU, 3, frame);
    print_bar_info("OBJID_MENU, 4", frame, OBJID_MENU, 4, frame);
    print_bar_info("OBJID_SYSMENU, 0", frame, OBJID_SYSMENU, 0, frame);
    print_bar_info("OBJID_SYSMENU, 1", frame, OBJID_SYSMENU, 1, frame);
    print_bar_info("OBJID_CLIENT, 0", frame, OBJID_CLIENT, 0, frame);
    static const int along[] = {VK_RIGHT, VK_RIGHT, VK_RIGHT, VK_LEFT};
    static const int into[] = {VK_DOWN, VK_RIGHT, VK_RIGHT, VK_LEFT, VK_LEFT, VK_LEFT};
    static const int bar_only[] = {VK_RIGHT, VK_LEFT, VK_LEFT, VK_DOWN};
    menu_run("File opened (SC_KEYMENU, f); Right, Right, Right, Left", frame, along, 4, start_file);
    menu_run("File opened; Down (to Recent), Right, Right, Left, Left, Left", frame, into, 6, start_file);
    menu_run("the bar alone (SC_KEYMENU, 0); Right, Left, Left, Down", frame, bar_only, 4, start_bar);
    DestroyWindow(frame);
    ctl = 0;
}

/* ── Probes for #859 (scroll bars), #860 (the messages of a window made,
 * shown and destroyed), #862 (an edit's border and margins) and #861 (a
 * combo box's windows): printed, not checked. ── */
static int probe_log;
static HWND probe_top;

static const char *probe_name(HWND hwnd) {
    static char name[64];
    WCHAR title[32] = {0};
    GetWindowTextW(hwnd, title, 32);
    sprintf(name, "%ls", title);
    return name;
}

static LRESULT CALLBACK probe_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    /* (Not the messages GetWindowText itself sends for the name.) */
    if (probe_log && msg != WM_GETTEXT && msg != WM_GETTEXTLENGTH) {
        const char *n = probe_name(hwnd);
        switch (msg) {
        case WM_NCCREATE: {
            /* (The title is not set yet: say it from the CREATESTRUCT.) */
            printf("  %ls: WM_NCCREATE\n", ((CREATESTRUCTW *)lp)->lpszName);
            break;
        }
        case WM_CREATE: printf("  %s: WM_CREATE\n", n); break;
        case WM_SIZE: printf("  %s: WM_SIZE %d %dx%d\n", n, (int)wp, LOWORD(lp), HIWORD(lp)); break;
        case WM_MOVE: printf("  %s: WM_MOVE %d,%d\n", n, (short)LOWORD(lp), (short)HIWORD(lp)); break;
        case WM_SHOWWINDOW: printf("  %s: WM_SHOWWINDOW %d %d\n", n, (int)wp, (int)lp); break;
        case WM_WINDOWPOSCHANGING: {
            WINDOWPOS *pos = (WINDOWPOS *)lp;
            printf("  %s: WM_WINDOWPOSCHANGING %dx%d flags %04x\n", n, pos->cx, pos->cy, pos->flags & 0xFFFF);
            break;
        }
        case WM_WINDOWPOSCHANGED: {
            WINDOWPOS *pos = (WINDOWPOS *)lp;
            printf("  %s: WM_WINDOWPOSCHANGED %dx%d flags %04x\n", n, pos->cx, pos->cy, pos->flags & 0xFFFF);
            break;
        }
        case WM_ACTIVATE: printf("  %s: WM_ACTIVATE %d\n", n, LOWORD(wp)); break;
        case WM_NCACTIVATE: printf("  %s: WM_NCACTIVATE %d\n", n, (int)wp); break;
        case WM_SETFOCUS: printf("  %s: WM_SETFOCUS\n", n); break;
        case WM_KILLFOCUS: printf("  %s: WM_KILLFOCUS\n", n); break;
        case WM_DESTROY: printf("  %s: WM_DESTROY (visible %d)\n", n, IsWindowVisible(hwnd)); break;
        case WM_NCDESTROY: printf("  %s: WM_NCDESTROY\n", n); break;
        case WM_PARENTNOTIFY: printf("  %s: WM_PARENTNOTIFY %d\n", n, LOWORD(wp)); break;
        case WM_COMMAND: printf("  %s: WM_COMMAND id %d code %d\n", n, LOWORD(wp), HIWORD(wp)); break;
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static INT_PTR CALLBACK probe_dialog_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_INITDIALOG: printf("  dialog: WM_INITDIALOG\n"); return TRUE;
    case WM_SIZE: printf("  dialog: WM_SIZE %d\n", (int)wp); break;
    case WM_MOVE: printf("  dialog: WM_MOVE\n"); break;
    case WM_SHOWWINDOW: printf("  dialog: WM_SHOWWINDOW %d\n", (int)wp); break;
    case WM_WINDOWPOSCHANGING: printf("  dialog: WM_WINDOWPOSCHANGING flags %04x\n", ((WINDOWPOS *)lp)->flags & 0xFFFF); break;
    case WM_WINDOWPOSCHANGED: printf("  dialog: WM_WINDOWPOSCHANGED flags %04x\n", ((WINDOWPOS *)lp)->flags & 0xFFFF); break;
    case WM_DESTROY: printf("  dialog: WM_DESTROY\n"); break;
    }
    return FALSE;
}

static HWND probe_window(const WCHAR *title, DWORD style, HWND parent) {
    return CreateWindowExW(0, L"MirrorProbe", title, style, (style & WS_CHILD) ? 10 : 520, (style & WS_CHILD) ? 10 : 100, (style & WS_CHILD) ? 80 : 200, (style & WS_CHILD) ? 24 : 100, parent, 0, GetModuleHandleW(0), 0);
}

static void probe_states(const char *what, HWND hwnd, LONG object) {
    SCROLLBARINFO info = {0};
    info.cbSize = sizeof info;
    BOOL ok = GetScrollBarInfo(hwnd, object, &info);
    printf("  %s: %d, %ld x %ld, line button %d, thumb %d..%d, states %lx %lx %lx %lx %lx %lx\n", what, ok, info.rcScrollBar.right - info.rcScrollBar.left, info.rcScrollBar.bottom - info.rcScrollBar.top,
           info.dxyLineButton, info.xyThumbTop, info.xyThumbBottom, info.rgstate[0], info.rgstate[1], info.rgstate[2], info.rgstate[3], info.rgstate[4], info.rgstate[5]);
}

static void probe_size(const char *what, HWND hwnd) {
    RECT wr, cr, pr = {0};
    GetWindowRect(hwnd, &wr);
    GetClientRect(hwnd, &cr);
    POINT origin = {0, 0};
    ClientToScreen(hwnd, &origin);
    HWND parent = GetAncestor(hwnd, GA_PARENT);
    if (parent && parent != GetDesktopWindow())
        GetWindowRect(parent, &pr);
    printf("  %s: window %ld %ld %ld %ld (of its parent's window), client %ld x %ld at %ld,%ld in it, style %08lx, ex style %08lx\n", what, wr.left - pr.left, wr.top - pr.top, wr.right - pr.left, wr.bottom - pr.top,
           cr.right, cr.bottom, origin.x - wr.left, origin.y - wr.top, (DWORD)GetWindowLongW(hwnd, GWL_STYLE), (DWORD)GetWindowLongW(hwnd, GWL_EXSTYLE));
}

static void probe_scroll_bars(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    HWND top = probe_top;
    printf(" system metrics:");
    static const int metrics[] = {2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 20, 21, 30, 31, 32, 33, 45, 46, 49, 50, 54, 55, 71, 72};
    for (int i = 0; i < (int)(sizeof metrics / sizeof *metrics); i++)
        printf(" %d=%d", metrics[i], GetSystemMetrics(metrics[i]));
    printf("\n scroll bars (#859):\n");
    HWND both = CreateWindowExW(0, L"MirrorProbe", L"scrolled", WS_CHILD | WS_VISIBLE | WS_HSCROLL | WS_VSCROLL, 10, 40, 150, 100, top, 0, inst, 0);
    SCROLLINFO si = {sizeof si, SIF_RANGE | SIF_PAGE | SIF_POS, 0, 100, 10, 45, 0};
    SetScrollInfo(both, SB_HORZ, &si, TRUE);
    SetScrollInfo(both, SB_VERT, &si, TRUE);
    probe_size("a child 150 x 100 with both bars", both);
    probe_states("its horizontal bar", both, OBJID_HSCROLL);
    BOOL r = EnableScrollBar(both, SB_HORZ, ESB_DISABLE_LTUP);
    printf("  EnableScrollBar(SB_HORZ, ESB_DISABLE_LTUP): %d\n", r);
    probe_states("the horizontal bar", both, OBJID_HSCROLL);
    r = EnableScrollBar(both, SB_HORZ, ESB_DISABLE_LTUP);
    printf("  the same again: %d\n", r);
    r = EnableScrollBar(both, SB_HORZ, ESB_DISABLE_RTDN);
    printf("  EnableScrollBar(SB_HORZ, ESB_DISABLE_RTDN): %d\n", r);
    probe_states("the horizontal bar", both, OBJID_HSCROLL);
    r = EnableScrollBar(both, SB_HORZ, ESB_ENABLE_BOTH);
    printf("  EnableScrollBar(SB_HORZ, ESB_ENABLE_BOTH): %d\n", r);
    probe_states("the horizontal bar", both, OBJID_HSCROLL);
    r = EnableScrollBar(both, SB_HORZ, ESB_ENABLE_BOTH);
    printf("  the same again: %d\n", r);
    r = EnableScrollBar(both, SB_BOTH, ESB_DISABLE_BOTH);
    printf("  EnableScrollBar(SB_BOTH, ESB_DISABLE_BOTH): %d\n", r);
    probe_states("the horizontal bar", both, OBJID_HSCROLL);
    probe_states("the vertical bar", both, OBJID_VSCROLL);
    si.nPos = 20;
    SetScrollInfo(both, SB_VERT, &si, TRUE);
    probe_states("the vertical bar after SetScrollInfo (position 20)", both, OBJID_VSCROLL);
    r = EnableScrollBar(both, SB_VERT, ESB_ENABLE_BOTH);
    printf("  EnableScrollBar(SB_VERT, ESB_ENABLE_BOTH): %d\n", r);
    probe_states("the vertical bar", both, OBJID_VSCROLL);
    si.fMask = SIF_RANGE | SIF_PAGE | SIF_DISABLENOSCROLL;
    si.nMax = 5;
    SetScrollInfo(both, SB_VERT, &si, TRUE);
    probe_states("the vertical bar 0..5, page 10, SIF_DISABLENOSCROLL", both, OBJID_VSCROLL);
    probe_size("the child then", both);
    si.nMax = 100;
    SetScrollInfo(both, SB_VERT, &si, TRUE);
    probe_states("the vertical bar 0..100 again", both, OBJID_VSCROLL);
    si.fMask = SIF_RANGE | SIF_PAGE;
    si.nMax = 5;
    SetScrollInfo(both, SB_VERT, &si, TRUE);
    probe_states("the vertical bar 0..5, page 10, no SIF_DISABLENOSCROLL", both, OBJID_VSCROLL);
    probe_size("the child then", both);
    DestroyWindow(both);

    HWND bar = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_VERT, 170, 40, 17, 100, top, 0, inst, 0);
    si.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
    si.nMax = 100;
    si.nPos = 45;
    SetScrollInfo(bar, SB_CTL, &si, TRUE);
    r = EnableScrollBar(bar, SB_CTL, ESB_DISABLE_LTUP);
    printf("  a scroll bar control: EnableScrollBar(SB_CTL, ESB_DISABLE_LTUP): %d, IsWindowEnabled %d\n", r, IsWindowEnabled(bar));
    probe_states("it", bar, OBJID_CLIENT);
    r = EnableScrollBar(bar, SB_CTL, ESB_DISABLE_BOTH);
    printf("  EnableScrollBar(SB_CTL, ESB_DISABLE_BOTH): %d, IsWindowEnabled %d\n", r, IsWindowEnabled(bar));
    probe_states("it", bar, OBJID_CLIENT);
    r = EnableScrollBar(bar, SB_CTL, ESB_ENABLE_BOTH);
    printf("  EnableScrollBar(SB_CTL, ESB_ENABLE_BOTH): %d, IsWindowEnabled %d\n", r, IsWindowEnabled(bar));
    EnableWindow(bar, FALSE);
    probe_states("it after EnableWindow(FALSE)", bar, OBJID_CLIENT);
    DestroyWindow(bar);
    static const struct {
        const char *what;
        DWORD style;
    } bars[] = {{"SBS_VERT | SBS_RIGHTALIGN", SBS_VERT | SBS_RIGHTALIGN}, {"SBS_VERT | SBS_LEFTALIGN", SBS_VERT | SBS_LEFTALIGN}, {"SBS_HORZ | SBS_BOTTOMALIGN", SBS_HORZ | SBS_BOTTOMALIGN},
                {"SBS_SIZEBOX | SBS_SIZEBOXBOTTOMRIGHTALIGN", SBS_SIZEBOX | SBS_SIZEBOXBOTTOMRIGHTALIGN}, {"SBS_SIZEGRIP | SBS_SIZEBOXBOTTOMRIGHTALIGN", SBS_SIZEGRIP | SBS_SIZEBOXBOTTOMRIGHTALIGN},
                {"SBS_SIZEBOX | SBS_SIZEBOXTOPLEFTALIGN", SBS_SIZEBOX | SBS_SIZEBOXTOPLEFTALIGN}};
    for (int i = 0; i < (int)(sizeof bars / sizeof *bars); i++) {
        HWND b = CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | bars[i].style, 200, 40, 100, 100, top, 0, inst, 0);
        char what[96];
        sprintf(what, "a scroll bar control %s made 100 x 100 at 200,40", bars[i].what);
        probe_size(what, b);
        DestroyWindow(b);
    }
    /* Controls with bars. */
    HWND list = CreateWindowExW(WS_EX_CLIENTEDGE, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | WS_VSCROLL | LBS_NOINTEGRALHEIGHT, 10, 150, 150, 100, top, 0, inst, 0);
    for (int i = 0; i < 20; i++)
        SendMessageW(list, LB_ADDSTRING, 0, (LPARAM)L"item");
    probe_size("a list box 150 x 100 (WS_EX_CLIENTEDGE, WS_VSCROLL, LBS_NOINTEGRALHEIGHT) with 20 items", list);
    probe_states("its vertical bar", list, OBJID_VSCROLL);
    RECT ir = {0};
    SendMessageW(list, LB_GETITEMRECT, 0, (LPARAM)&ir);
    printf("  LB_GETITEMRECT 0: %ld %ld %ld %ld, LB_GETITEMHEIGHT %d\n", ir.left, ir.top, ir.right, ir.bottom, (int)SendMessageW(list, LB_GETITEMHEIGHT, 0, 0));
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    SendMessageW(list, LB_ADDSTRING, 0, (LPARAM)L"item");
    probe_size("the same with one item", list);
    DestroyWindow(list);
    list = CreateWindowExW(WS_EX_CLIENTEDGE, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | WS_VSCROLL | LBS_NOINTEGRALHEIGHT | LBS_DISABLENOSCROLL, 10, 150, 150, 100, top, 0, inst, 0);
    SendMessageW(list, LB_ADDSTRING, 0, (LPARAM)L"item");
    probe_size("a LBS_DISABLENOSCROLL list box with one item", list);
    probe_states("its vertical bar", list, OBJID_VSCROLL);
    DestroyWindow(list);
    list = CreateWindowExW(WS_EX_CLIENTEDGE, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | WS_VSCROLL, 10, 150, 150, 100, top, 0, inst, 0);
    probe_size("a list box 150 x 100 without LBS_NOINTEGRALHEIGHT", list);
    DestroyWindow(list);
    HWND edit = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"one\r\ntwo", WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_HSCROLL | ES_MULTILINE, 10, 150, 150, 100, top, 0, inst, 0);
    probe_size("a multiline edit 150 x 100 (WS_EX_CLIENTEDGE, WS_VSCROLL | WS_HSCROLL)", edit);
    RECT fmt = {0};
    SendMessageW(edit, EM_GETRECT, 0, (LPARAM)&fmt);
    printf("  its EM_GETRECT %ld %ld %ld %ld\n", fmt.left, fmt.top, fmt.right, fmt.bottom);
    probe_states("its vertical bar", edit, OBJID_VSCROLL);
    probe_states("its horizontal bar", edit, OBJID_HSCROLL);
    DestroyWindow(edit);
    HWND lv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_REPORT, 10, 150, 150, 100, top, 0, inst, 0);
    LVCOLUMNW col = {LVCF_TEXT | LVCF_WIDTH, 0, 60, (WCHAR *)L"A", 0, 0};
    SendMessageW(lv, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
    for (int i = 0; i < 30; i++) {
        LVITEMW item = {LVIF_TEXT, i, 0, 0, 0, (WCHAR *)L"row", 0, 0, 0, 0};
        SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&item);
    }
    spin(50);
    probe_size("a report list view 150 x 100 (WS_EX_CLIENTEDGE) with 30 rows", lv);
    probe_states("its vertical bar", lv, OBJID_VSCROLL);
    DestroyWindow(lv);
    HWND tv = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE, 10, 150, 150, 100, top, 0, inst, 0);
    for (int i = 0; i < 30; i++) {
        TVINSERTSTRUCTW ins = {0};
        ins.hParent = TVI_ROOT;
        ins.hInsertAfter = TVI_LAST;
        ins.item.mask = TVIF_TEXT;
        ins.item.pszText = (WCHAR *)L"node";
        SendMessageW(tv, TVM_INSERTITEMW, 0, (LPARAM)&ins);
    }
    spin(50);
    probe_size("a tree view 150 x 100 (WS_EX_CLIENTEDGE) with 30 items", tv);
    DestroyWindow(tv);
    HWND ud = CreateWindowExW(0, UPDOWN_CLASSW, L"", WS_CHILD | WS_VISIBLE, 10, 150, 0, 0, top, 0, inst, 0);
    probe_size("an up-down made 0 x 0", ud);
    DestroyWindow(ud);
    HWND buddy = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"", WS_CHILD | WS_VISIBLE, 10, 150, 80, 24, top, 0, inst, 0);
    ud = CreateWindowExW(0, UPDOWN_CLASSW, L"", WS_CHILD | WS_VISIBLE | UDS_ALIGNRIGHT | UDS_AUTOBUDDY | UDS_SETBUDDYINT, 0, 0, 0, 0, top, 0, inst, 0);
    probe_size("an up-down UDS_ALIGNRIGHT | UDS_AUTOBUDDY beside an edit 80 x 24 at 10,150", ud);
    probe_size("the edit then", buddy);
    DestroyWindow(ud);
    DestroyWindow(buddy);
}

static void probe_messages(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    HWND top = probe_top;
    printf(" the messages of windows made, shown and destroyed (#860):\n");
    probe_log = 1;
    printf(" a hidden child made:\n");
    HWND w = probe_window(L"child", WS_CHILD, top);
    printf(" ShowWindow(SW_SHOW):\n");
    ShowWindow(w, SW_SHOW);
    printf(" MoveWindow to 12,10, 90 x 24:\n");
    MoveWindow(w, 12, 10, 90, 24, TRUE);
    printf(" DestroyWindow:\n");
    DestroyWindow(w);
    printf(" a visible child made:\n");
    w = probe_window(L"child", WS_CHILD | WS_VISIBLE, top);
    printf(" ShowWindow(SW_HIDE):\n");
    ShowWindow(w, SW_HIDE);
    printf(" DestroyWindow (hidden):\n");
    DestroyWindow(w);
    static const struct {
        const char *what;
        DWORD style;
        int show;
    } tops[] = {{"WS_POPUP", WS_POPUP, SW_SHOW},
                {"WS_POPUP | WS_CAPTION", WS_POPUP | WS_CAPTION, SW_SHOW},
                {"WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, SW_SHOW},
                {"WS_OVERLAPPED (style 0)", 0, SW_SHOW},
                {"WS_OVERLAPPEDWINDOW, shown with SW_SHOWNA", WS_OVERLAPPEDWINDOW, SW_SHOWNA},
                {"WS_OVERLAPPEDWINDOW, shown with SW_SHOWNORMAL", WS_OVERLAPPEDWINDOW, SW_SHOWNORMAL},
                {"WS_POPUP, shown with SW_SHOWNA", WS_POPUP, SW_SHOWNA}};
    for (int i = 0; i < (int)(sizeof tops / sizeof *tops); i++) {
        printf(" a hidden top-level window made, %s:\n", tops[i].what);
        w = probe_window(L"top", tops[i].style, 0);
        printf(" shown:\n");
        ShowWindow(w, tops[i].show);
        printf(" ShowWindow(SW_HIDE):\n");
        ShowWindow(w, SW_HIDE);
        printf(" ShowWindow(SW_SHOW) again:\n");
        ShowWindow(w, SW_SHOW);
        printf(" DestroyWindow:\n");
        DestroyWindow(w);
        SetForegroundWindow(top);
        spin(50);
    }
    printf(" a visible WS_OVERLAPPEDWINDOW made:\n");
    w = probe_window(L"top", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0);
    printf(" DestroyWindow:\n");
    DestroyWindow(w);
    printf(" a visible WS_POPUP made:\n");
    w = probe_window(L"top", WS_POPUP | WS_VISIBLE, 0);
    printf(" DestroyWindow:\n");
    DestroyWindow(w);
    SetForegroundWindow(top);
    spin(50);
    printf(" a hidden WS_OVERLAPPEDWINDOW made, then MoveWindow to 520,110, 220 x 100:\n");
    w = probe_window(L"top", WS_OVERLAPPEDWINDOW, 0);
    MoveWindow(w, 520, 110, 220, 100, TRUE);
    printf(" ShowWindow(SW_SHOW):\n");
    ShowWindow(w, SW_SHOW);
    printf(" DestroyWindow:\n");
    DestroyWindow(w);
    printf(" a hidden WS_OVERLAPPEDWINDOW made, then SetWindowPos(SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE):\n");
    w = probe_window(L"top", WS_OVERLAPPEDWINDOW, 0);
    SetWindowPos(w, 0, 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    printf(" DestroyWindow:\n");
    DestroyWindow(w);
    printf(" a hidden WS_OVERLAPPEDWINDOW made, then SetWindowPos(SWP_SHOWWINDOW) to 520,110, 220 x 100:\n");
    w = probe_window(L"top", WS_OVERLAPPEDWINDOW, 0);
    SetWindowPos(w, 0, 520, 110, 220, 100, SWP_SHOWWINDOW | SWP_NOZORDER);
    printf(" DestroyWindow:\n");
    DestroyWindow(w);
    SetForegroundWindow(top);
    spin(50);
    printf(" a hidden WS_OVERLAPPEDWINDOW made, then a visible child and a hidden child in it:\n");
    w = probe_window(L"top", WS_OVERLAPPEDWINDOW, 0);
    probe_window(L"child", WS_CHILD | WS_VISIBLE, w);
    probe_window(L"hidden child", WS_CHILD, w);
    printf(" ShowWindow(SW_SHOW) of the top-level window:\n");
    ShowWindow(w, SW_SHOW);
    printf(" DestroyWindow of the top-level window:\n");
    DestroyWindow(w);
    SetForegroundWindow(top);
    spin(50);
    printf(" a visible WS_POPUP owner and a visible WS_POPUP it owns; DestroyWindow of the owner:\n");
    probe_log = 0;
    w = probe_window(L"owner", WS_POPUP | WS_VISIBLE, 0);
    CreateWindowExW(0, L"MirrorProbe", L"owned", WS_POPUP | WS_VISIBLE, 560, 120, 100, 50, w, 0, inst, 0);
    probe_log = 1;
    DestroyWindow(w);
    probe_log = 0;
    SetForegroundWindow(top);
    spin(50);
    printf(" a hidden modeless dialog made (CreateDialogIndirectParam, WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME):\n");
    HWND dlg = CreateDialogIndirectParamW(inst, build_template(0, WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME, IDCANCEL), 0, probe_dialog_proc, 0);
    printf(" ShowWindow(SW_SHOW):\n");
    ShowWindow(dlg, SW_SHOW);
    printf(" DestroyWindow:\n");
    DestroyWindow(dlg);
    SetForegroundWindow(top);
    spin(50);
}

static void probe_edit(const char *what, DWORD ex_style, DWORD style, int width, int height, const WCHAR *face, int size) {
    HWND e = CreateWindowExW(ex_style, L"EDIT", L"abcdef", WS_CHILD | WS_VISIBLE | style, 10, 10, width, height, probe_top, 0, GetModuleHandleW(0), 0);
    HFONT f = 0;
    if (face) {
        f = font(face, size);
        SendMessageW(e, WM_SETFONT, (WPARAM)f, TRUE);
    }
    HDC dc = GetDC(e);
    HFONT old = (HFONT)SelectObject(dc, f ? f : (HFONT)GetStockObject(SYSTEM_FONT));
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    SIZE letters;
    GetTextExtentPoint32W(dc, L"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ", 52, &letters);
    // (gdi32's GetCharWidthInfo: the font's least left and right side
    // bearings, which the edit's margins may come from.)
    struct { INT lsb, rsb, unk; } bearings = {0, 0, 0};
    BOOL (WINAPI *width_info)(HDC, void *) = (BOOL (WINAPI *)(HDC, void *))GetProcAddress(GetModuleHandleW(L"gdi32.dll"), "GetCharWidthInfo");
    BOOL has_bearings = width_info && width_info(dc, &bearings);
    SIZE quoted = {0, 0};
    GetTextExtentPoint32W(dc, L"'**'", 4, &quoted);
    SelectObject(dc, old);
    ReleaseDC(e, dc);
    RECT rc, fmt = {0};
    GetClientRect(e, &rc);
    SendMessageW(e, EM_GETRECT, 0, (LPARAM)&fmt);
    LRESULT margins = SendMessageW(e, EM_GETMARGINS, 0, 0), p0 = SendMessageW(e, EM_POSFROMCHAR, 0, 0), p3 = SendMessageW(e, EM_POSFROMCHAR, 3, 0);
    printf("  %s, %d x %d", what, width, height);
    if (face)
        printf(", %ls %d", face, size);
    printf(": style %08lx, ex style %08lx, client %ld x %ld, EM_GETRECT %ld %ld %ld %ld, EM_GETMARGINS %d %d, characters 0 and 3 at %d,%d and %d,%d; the font %ld high, average %ld, pitch and family %02x, a-zA-Z %ld wide\n",
           (DWORD)GetWindowLongW(e, GWL_STYLE), (DWORD)GetWindowLongW(e, GWL_EXSTYLE), rc.right, rc.bottom, fmt.left, fmt.top, fmt.right, fmt.bottom, LOWORD(margins), HIWORD(margins), (short)LOWORD(p0),
           (short)HIWORD(p0), (short)LOWORD(p3), (short)HIWORD(p3), tm.tmHeight, tm.tmAveCharWidth, tm.tmPitchAndFamily, letters.cx);
    printf("   GetCharWidthInfo %d: %d %d %d; \"'**'\" %ld wide\n", has_bearings, bearings.lsb, bearings.rsb, bearings.unk, quoted.cx);
    DestroyWindow(e);
    if (f)
        DeleteObject(f);
}

static void probe_margins(const char *what, HWND e) {
    RECT fmt = {0};
    SendMessageW(e, EM_GETRECT, 0, (LPARAM)&fmt);
    LRESULT margins = SendMessageW(e, EM_GETMARGINS, 0, 0);
    printf("  %s: EM_GETMARGINS %d %d, EM_GETRECT %ld %ld %ld %ld\n", what, LOWORD(margins), HIWORD(margins), fmt.left, fmt.top, fmt.right, fmt.bottom);
}

static void probe_edits(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    HWND top = probe_top;
    printf(" edits (\"abcdef\", #862):\n");
    probe_edit("no border", 0, ES_AUTOHSCROLL, 150, 24, 0, 0);
    probe_edit("no border", 0, ES_AUTOHSCROLL, 150, 24, L"Arial", -16);
    probe_edit("no border, multiline", 0, ES_MULTILINE, 150, 60, 0, 0);
    probe_edit("WS_BORDER", 0, WS_BORDER | ES_AUTOHSCROLL, 150, 24, 0, 0);
    probe_edit("WS_BORDER", 0, WS_BORDER | ES_AUTOHSCROLL, 150, 20, 0, 0);
    probe_edit("WS_BORDER", 0, WS_BORDER | ES_AUTOHSCROLL, 150, 19, 0, 0);
    probe_edit("WS_BORDER", 0, WS_BORDER | ES_AUTOHSCROLL, 150, 17, 0, 0);
    probe_edit("WS_BORDER", 0, WS_BORDER | ES_AUTOHSCROLL, 150, 24, L"Arial", -16);
    probe_edit("WS_BORDER, multiline", 0, WS_BORDER | ES_MULTILINE, 150, 60, 0, 0);
    probe_edit("WS_BORDER, multiline, WS_VSCROLL", 0, WS_BORDER | ES_MULTILINE | WS_VSCROLL, 150, 60, 0, 0);
    probe_edit("WS_BORDER | WS_EX_CLIENTEDGE", WS_EX_CLIENTEDGE, WS_BORDER | ES_AUTOHSCROLL, 150, 24, 0, 0);
    probe_edit("WS_EX_STATICEDGE", WS_EX_STATICEDGE, ES_AUTOHSCROLL, 150, 24, 0, 0);
    probe_edit("WS_EX_CLIENTEDGE", WS_EX_CLIENTEDGE, ES_AUTOHSCROLL, 150, 24, 0, 0);
    static const struct {
        const WCHAR *face;
        int size;
    } fonts[] = {{L"Arial", -16}, {L"Arial", -12}, {L"Arial", -24}, {L"Arial", -40}, {L"Tahoma", -11}, {L"Tahoma", -13}, {L"Segoe UI", -12}, {L"Courier New", -13}, {L"Times New Roman", -16},
                 {L"MS Sans Serif", -11}, {L"Microsoft Sans Serif", -11}, {L"Microsoft Sans Serif", -16}, {L"Courier New", -24}, {L"Consolas", -13}, {L"Verdana", -11}, {L"Lucida Console", -12},
                 {L"Segoe UI", -40}, {L"Georgia", -16}};
    for (int i = 0; i < (int)(sizeof fonts / sizeof *fonts); i++)
        probe_edit("WS_EX_CLIENTEDGE", WS_EX_CLIENTEDGE, ES_AUTOHSCROLL, 150, 24 + (fonts[i].size < -20 ? 30 : 0), fonts[i].face, fonts[i].size);
    static const int widths[] = {60, 40, 36, 32, 31, 30, 29, 28, 24, 20, 12};
    for (int i = 0; i < (int)(sizeof widths / sizeof *widths); i++)
        probe_edit("WS_EX_CLIENTEDGE", WS_EX_CLIENTEDGE, ES_AUTOHSCROLL, widths[i], 24, L"Arial", -16);
    HWND e = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"abcdef", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 10, 150, 24, top, 0, inst, 0);
    HFONT arial = font(L"Arial", -16), big = font(L"Arial", -24);
    probe_margins("a WS_EX_CLIENTEDGE edit 150 x 24, the System font", e);
    SendMessageW(e, EM_SETMARGINS, EC_LEFTMARGIN, MAKELONG(5, 9));
    probe_margins("EM_SETMARGINS(EC_LEFTMARGIN, 5, 9)", e);
    SendMessageW(e, EM_SETMARGINS, EC_LEFTMARGIN | EC_RIGHTMARGIN, MAKELONG(EC_USEFONTINFO, EC_USEFONTINFO));
    probe_margins("EM_SETMARGINS(EC_LEFTMARGIN | EC_RIGHTMARGIN, EC_USEFONTINFO twice)", e);
    SendMessageW(e, EM_SETMARGINS, EC_LEFTMARGIN | EC_RIGHTMARGIN, MAKELONG(5, 9));
    SendMessageW(e, WM_SETFONT, (WPARAM)arial, TRUE);
    probe_margins("EM_SETMARGINS(both, 5, 9), then WM_SETFONT Arial -16", e);
    SendMessageW(e, EM_SETMARGINS, EC_LEFTMARGIN | EC_RIGHTMARGIN, MAKELONG(5, 9));
    probe_margins("EM_SETMARGINS(both, 5, 9)", e);
    SendMessageW(e, EM_SETMARGINS, EC_USEFONTINFO, 0);
    probe_margins("EM_SETMARGINS(EC_USEFONTINFO, 0)", e);
    SendMessageW(e, EM_SETMARGINS, EC_RIGHTMARGIN, MAKELONG(5, 9));
    probe_margins("EM_SETMARGINS(EC_RIGHTMARGIN, 5, 9)", e);
    SendMessageW(e, EM_SETMARGINS, EC_LEFTMARGIN, MAKELONG(EC_USEFONTINFO, 0));
    probe_margins("EM_SETMARGINS(EC_LEFTMARGIN, EC_USEFONTINFO)", e);
    SendMessageW(e, WM_SETFONT, (WPARAM)big, TRUE);
    probe_margins("WM_SETFONT Arial -24", e);
    SendMessageW(e, WM_SETFONT, 0, TRUE);
    probe_margins("WM_SETFONT 0 (the System font)", e);
    SendMessageW(e, WM_SETFONT, (WPARAM)arial, TRUE);
    MoveWindow(e, 10, 10, 24, 24, TRUE);
    probe_margins("WM_SETFONT Arial -16, then made 24 wide", e);
    SendMessageW(e, WM_SETFONT, (WPARAM)arial, TRUE);
    probe_margins("WM_SETFONT Arial -16 again", e);
    MoveWindow(e, 10, 10, 150, 24, TRUE);
    probe_margins("made 150 wide again", e);
    DestroyWindow(e);
    /* Bidi in an edit that reads right to left. */
    static const WCHAR *const texts[] = {L"a.b.c.", L"(abc)", L"abc 12", L"12 abc", L"ab, cd", L"abc!?", L"-abc-"};
    for (int i = 0; i < (int)(sizeof texts / sizeof *texts); i++) {
        e = CreateWindowExW(WS_EX_CLIENTEDGE | WS_EX_RTLREADING, L"EDIT", texts[i], WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 10, 150, 24, top, 0, inst, 0);
        SendMessageW(e, WM_SETFONT, (WPARAM)arial, TRUE);
        char what[64];
        sprintf(what, "WS_EX_RTLREADING, Arial, \"%ls\"", texts[i]);
        edit_sweep(what, e);
        DestroyWindow(e);
    }
    e = CreateWindowExW(WS_EX_CLIENTEDGE | WS_EX_RTLREADING, L"EDIT", L"abcde.", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 10, 150, 24, top, 0, inst, 0);
    edit_sweep("WS_EX_RTLREADING, the System font, \"abcde.\"", e);
    DestroyWindow(e);
    e = CreateWindowExW(WS_EX_CLIENTEDGE | WS_EX_RTLREADING, L"EDIT", L"ab.\r\ncd!", WS_CHILD | WS_VISIBLE | ES_MULTILINE, 10, 10, 150, 60, top, 0, inst, 0);
    SendMessageW(e, WM_SETFONT, (WPARAM)arial, TRUE);
    edit_sweep("WS_EX_RTLREADING, multiline, Arial, \"ab.\\r\\ncd!\"", e);
    DestroyWindow(e);
    DeleteObject(arial);
    DeleteObject(big);
}

static void probe_child(const char *what, HWND hwnd, HWND combo) {
    if (!hwnd) {
        printf("  %s: none\n", what);
        return;
    }
    RECT wr, cr, br;
    WCHAR cls[32] = {0}, parent[32] = L"none", text[32] = {0};
    GetWindowRect(hwnd, &wr);
    GetClientRect(hwnd, &cr);
    GetWindowRect(combo, &br);
    GetClassNameW(hwnd, cls, 32);
    HWND p = GetParent(hwnd), anc = GetAncestor(hwnd, GA_PARENT);
    if (anc)
        GetClassNameW(anc, parent, 32);
    GetWindowTextW(hwnd, text, 32);
    printf("  %s: class %ls, style %08lx, ex style %08lx, id %d, at %ld %ld %ld %ld of the combo box's window, client %ld x %ld, GetParent is the combo box %d, GA_PARENT %ls (the desktop %d), GW_OWNER is the combo box %d, visible %d, "
           "text \"%ls\", font is the combo box's %d\n",
           what, cls, (DWORD)GetWindowLongW(hwnd, GWL_STYLE), (DWORD)GetWindowLongW(hwnd, GWL_EXSTYLE), GetDlgCtrlID(hwnd), wr.left - br.left, wr.top - br.top, wr.right - br.left, wr.bottom - br.top, cr.right,
           cr.bottom, p == combo, parent, anc == GetDesktopWindow(), GetWindow(hwnd, GW_OWNER) == combo, IsWindowVisible(hwnd), text,
           SendMessageW(hwnd, WM_GETFONT, 0, 0) == SendMessageW(combo, WM_GETFONT, 0, 0));
}

static WNDPROC combo_edit_proc, combo_list_proc;
static int combo_sub_log;

static const char *message_name(UINT msg) {
    static char other[16];
    switch (msg) {
    case WM_SETTEXT: return "WM_SETTEXT";
    case WM_GETTEXT: return "WM_GETTEXT";
    case WM_GETTEXTLENGTH: return "WM_GETTEXTLENGTH";
    case WM_SETFONT: return "WM_SETFONT";
    case WM_SETFOCUS: return "WM_SETFOCUS";
    case WM_KILLFOCUS: return "WM_KILLFOCUS";
    case WM_CHAR: return "WM_CHAR";
    case WM_KEYDOWN: return "WM_KEYDOWN";
    case WM_KEYUP: return "WM_KEYUP";
    case WM_LBUTTONDOWN: return "WM_LBUTTONDOWN";
    case WM_LBUTTONUP: return "WM_LBUTTONUP";
    case WM_SHOWWINDOW: return "WM_SHOWWINDOW";
    case WM_SIZE: return "WM_SIZE";
    case WM_MOVE: return "WM_MOVE";
    case WM_ENABLE: return "WM_ENABLE";
    case WM_CAPTURECHANGED: return "WM_CAPTURECHANGED";
    case EM_SETSEL: return "EM_SETSEL";
    case EM_GETSEL: return "EM_GETSEL";
    case EM_LIMITTEXT: return "EM_LIMITTEXT";
    case EM_REPLACESEL: return "EM_REPLACESEL";
    case LB_ADDSTRING: return "LB_ADDSTRING";
    case LB_INSERTSTRING: return "LB_INSERTSTRING";
    case LB_SETCURSEL: return "LB_SETCURSEL";
    case LB_GETCURSEL: return "LB_GETCURSEL";
    case LB_RESETCONTENT: return "LB_RESETCONTENT";
    case LB_DELETESTRING: return "LB_DELETESTRING";
    case LB_FINDSTRING: return "LB_FINDSTRING";
    case LB_FINDSTRINGEXACT: return "LB_FINDSTRINGEXACT";
    case LB_SELECTSTRING: return "LB_SELECTSTRING";
    case LB_SETTOPINDEX: return "LB_SETTOPINDEX";
    case LB_GETTEXT: return "LB_GETTEXT";
    case LB_GETTEXTLEN: return "LB_GETTEXTLEN";
    case LB_GETCOUNT: return "LB_GETCOUNT";
    case LB_SETITEMDATA: return "LB_SETITEMDATA";
    case LB_GETITEMDATA: return "LB_GETITEMDATA";
    case LB_SETCARETINDEX: return "LB_SETCARETINDEX";
    case LB_GETITEMHEIGHT: return "LB_GETITEMHEIGHT";
    case LB_GETTOPINDEX: return "LB_GETTOPINDEX";
    }
    /* Left out: painting, the pointer, queries that differ by timing. */
    if (msg == WM_PAINT || msg == WM_ERASEBKGND || msg == WM_NCPAINT || msg == WM_NCHITTEST || msg == WM_SETCURSOR || msg == WM_MOUSEMOVE || msg == WM_GETDLGCODE || msg == WM_WINDOWPOSCHANGING ||
        msg == WM_WINDOWPOSCHANGED || msg == WM_NCCALCSIZE || msg == WM_TIMER || msg == WM_CTLCOLOREDIT || msg == WM_IME_SETCONTEXT || msg == WM_IME_NOTIFY || msg == WM_GETOBJECT || msg == WM_MOUSEACTIVATE ||
        msg == WM_NCMOUSEMOVE || msg == WM_MOUSELEAVE || msg == WM_NCMOUSELEAVE || msg == 0x0128 /* WM_UPDATEUISTATE */ || msg == 0x0129 || msg == 0x0127 || msg == WM_PRINTCLIENT || msg == WM_CTLCOLORLISTBOX ||
        msg == WM_SYNCPAINT || msg == WM_STYLECHANGING || msg == WM_STYLECHANGED || msg == WM_MOUSEWHEEL || msg == 0x00AE || msg == 0x0090 || msg == WM_CANCELMODE)
        return 0;
    sprintf(other, "%04x", msg);
    return other;
}

static LRESULT CALLBACK combo_edit_sub(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *name = message_name(msg);
    if (combo_sub_log && name)
        printf("    the edit: %s %lx\n", name, (unsigned long)wp);
    return CallWindowProcW(combo_edit_proc, hwnd, msg, wp, lp);
}

static LRESULT CALLBACK combo_list_sub(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    const char *name = message_name(msg);
    if (combo_sub_log && name)
        printf("    the list: %s %lx\n", name, (unsigned long)wp);
    return CallWindowProcW(combo_list_proc, hwnd, msg, wp, lp);
}

static void probe_combos(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    HWND top = probe_top;
    printf(" combo boxes (150 x 120 at 10,150; #861):\n");
    static const struct {
        const char *what;
        DWORD style;
    } kinds[] = {{"CBS_DROPDOWN", CBS_DROPDOWN}, {"CBS_DROPDOWNLIST", CBS_DROPDOWNLIST}, {"CBS_SIMPLE", CBS_SIMPLE}, {"CBS_DROPDOWN | WS_VSCROLL | CBS_AUTOHSCROLL", CBS_DROPDOWN | WS_VSCROLL | CBS_AUTOHSCROLL},
                 {"CBS_DROPDOWNLIST | WS_VSCROLL | CBS_SORT", CBS_DROPDOWNLIST | WS_VSCROLL | CBS_SORT}};
    for (int i = 0; i < 5; i++) {
        printf(" %s:\n", kinds[i].what);
        HWND combo = CreateWindowExW(0, L"COMBOBOX", L"", WS_CHILD | WS_VISIBLE | kinds[i].style, 10, 150, 150, 120, top, (HMENU)40, inst, 0);
        COMBOBOXINFO info = {0};
        info.cbSize = sizeof info;
        GetComboBoxInfo(combo, &info);
        probe_size("the combo box", combo);
        probe_child("hwndItem", info.hwndItem, combo);
        probe_child("hwndList", info.hwndList, combo);
        combo_edit_proc = info.hwndItem ? (WNDPROC)SetWindowLongPtrW(info.hwndItem, GWLP_WNDPROC, (LONG_PTR)combo_edit_sub) : 0;
        combo_list_proc = info.hwndList ? (WNDPROC)SetWindowLongPtrW(info.hwndList, GWLP_WNDPROC, (LONG_PTR)combo_list_sub) : 0;
        combo_sub_log = 1;
        probe_log = 1;
        printf("   CB_ADDSTRING \"first\", \"second\", \"third\":\n");
        SendMessageW(combo, CB_ADDSTRING, 0, (LPARAM)L"first");
        SendMessageW(combo, CB_ADDSTRING, 0, (LPARAM)L"second");
        SendMessageW(combo, CB_ADDSTRING, 0, (LPARAM)L"third");
        printf("   CB_SETCURSEL 1:\n");
        SendMessageW(combo, CB_SETCURSEL, 1, 0);
        printf("   CB_GETCURSEL:\n");
        int cur = (int)SendMessageW(combo, CB_GETCURSEL, 0, 0);
        printf("   GetWindowText of the combo box:\n");
        WCHAR text[32] = {0}, item_text[32] = {0};
        GetWindowTextW(combo, text, 32);
        combo_sub_log = 0;
        if (info.hwndItem)
            GetWindowTextW(info.hwndItem, item_text, 32);
        printf("   so: CB_GETCURSEL %d, the combo box's text \"%ls\", the edit's \"%ls\", the list's LB_GETCOUNT %d, LB_GETCURSEL %d\n", cur, text, item_text, (int)SendMessageW(info.hwndList, LB_GETCOUNT, 0, 0),
               (int)SendMessageW(info.hwndList, LB_GETCURSEL, 0, 0));
        combo_sub_log = 1;
        if (info.hwndItem) {
            printf("   SetWindowText(the edit, \"typed\"):\n");
            SetWindowTextW(info.hwndItem, L"typed");
            combo_sub_log = 0;
            GetWindowTextW(combo, text, 32);
            printf("   so: the combo box's text \"%ls\", CB_GETCURSEL %d\n", text, (int)SendMessageW(combo, CB_GETCURSEL, 0, 0));
            combo_sub_log = 1;
            printf("   SetWindowText(the combo box, \"third\"):\n");
            SetWindowTextW(combo, L"third");
            combo_sub_log = 0;
            GetWindowTextW(info.hwndItem, item_text, 32);
            printf("   so: the edit's text \"%ls\", CB_GETCURSEL %d\n", item_text, (int)SendMessageW(combo, CB_GETCURSEL, 0, 0));
            combo_sub_log = 1;
            printf("   CB_SETEDITSEL 1..3:\n");
            SendMessageW(combo, CB_SETEDITSEL, 0, MAKELPARAM(1, 3));
            combo_sub_log = 0;
            DWORD from = 0, to = 0;
            SendMessageW(info.hwndItem, EM_GETSEL, (WPARAM)&from, (LPARAM)&to);
            printf("   so: the edit's EM_GETSEL %lu..%lu\n", from, to);
            combo_sub_log = 1;
            printf("   CB_LIMITTEXT 4:\n");
            SendMessageW(combo, CB_LIMITTEXT, 4, 0);
            printf("   SetFocus(the combo box):\n");
            SetFocus(combo);
            combo_sub_log = 0;
            printf("   so: the focus is the edit %d, the combo box %d\n", GetFocus() == info.hwndItem, GetFocus() == combo);
            combo_sub_log = 1;
            printf("   WM_CHAR 'x' sent to the edit:\n");
            SendMessageW(info.hwndItem, WM_CHAR, 'x', 0);
            combo_sub_log = 0;
            GetWindowTextW(combo, text, 32);
            printf("   so: the combo box's text \"%ls\"\n", text);
            combo_sub_log = 1;
        } else {
            printf("   SetFocus(the combo box):\n");
            SetFocus(combo);
        }
        printf("   LB_SETCURSEL 0 sent to the list:\n");
        SendMessageW(info.hwndList, LB_SETCURSEL, 0, 0);
        combo_sub_log = 0;
        GetWindowTextW(combo, text, 32);
        printf("   so: CB_GETCURSEL %d, the combo box's text \"%ls\"\n", (int)SendMessageW(combo, CB_GETCURSEL, 0, 0), text);
        combo_sub_log = 1;
        if (kinds[i].style & WS_VSCROLL) {
            combo_sub_log = 0;
            for (int n = 0; n < 30; n++)
                SendMessageW(combo, CB_ADDSTRING, 0, (LPARAM)L"more");
            combo_sub_log = 1;
        }
        if ((kinds[i].style & 3) != CBS_SIMPLE) {
            printf("   CB_SHOWDROPDOWN TRUE:\n");
            SendMessageW(combo, CB_SHOWDROPDOWN, TRUE, 0);
            spin(200);
            combo_sub_log = 0;
            probe_child("hwndList, dropped", info.hwndList, combo);
            probe_states("its vertical bar", info.hwndList, OBJID_VSCROLL);
            RECT ir = {0};
            SendMessageW(info.hwndList, LB_GETITEMRECT, 0, (LPARAM)&ir);
            printf("   LB_GETITEMRECT 0: %ld %ld %ld %ld; CB_GETDROPPEDSTATE %d; the capture is the list %d, the combo box %d; the focus is the edit %d, the combo box %d, the list %d\n", ir.left, ir.top, ir.right,
                   ir.bottom, (int)SendMessageW(combo, CB_GETDROPPEDSTATE, 0, 0), GetCapture() == info.hwndList, GetCapture() == combo, info.hwndItem && GetFocus() == info.hwndItem, GetFocus() == combo,
                   GetFocus() == info.hwndList);
            combo_sub_log = 1;
            printf("   LB_SETCURSEL 2 sent to the list while dropped:\n");
            SendMessageW(info.hwndList, LB_SETCURSEL, 2, 0);
            printf("   CB_SHOWDROPDOWN FALSE:\n");
            SendMessageW(combo, CB_SHOWDROPDOWN, FALSE, 0);
            spin(100);
            combo_sub_log = 0;
            GetWindowTextW(combo, text, 32);
            printf("   so: CB_GETCURSEL %d, the combo box's text \"%ls\"\n", (int)SendMessageW(combo, CB_GETCURSEL, 0, 0), text);
            combo_sub_log = 1;
        }
        printf("   MoveWindow of the combo box to 10,150, 120 x 100:\n");
        MoveWindow(combo, 10, 150, 120, 100, TRUE);
        combo_sub_log = 0;
        probe_size("the combo box", combo);
        probe_child("hwndItem", info.hwndItem, combo);
        probe_child("hwndList", info.hwndList, combo);
        HFONT arial = font(L"Arial", -20);
        combo_sub_log = 1;
        printf("   WM_SETFONT Arial -20:\n");
        SendMessageW(combo, WM_SETFONT, (WPARAM)arial, TRUE);
        combo_sub_log = 0;
        probe_size("the combo box", combo);
        probe_child("hwndItem", info.hwndItem, combo);
        probe_child("hwndList", info.hwndList, combo);
        combo_sub_log = 1;
        printf("   EnableWindow(the combo box, FALSE):\n");
        EnableWindow(combo, FALSE);
        combo_sub_log = 0;
        printf("   so: the edit enabled %d, the list enabled %d\n", info.hwndItem ? IsWindowEnabled(info.hwndItem) : -1, IsWindowEnabled(info.hwndList));
        combo_sub_log = 1;
        printf("   DestroyWindow of the combo box:\n");
        DestroyWindow(combo);
        combo_sub_log = 0;
        probe_log = 0;
        printf("   so: the edit is a window %d, the list is a window %d\n", info.hwndItem ? IsWindow(info.hwndItem) : -1, IsWindow(info.hwndList));
        DeleteObject(arial);
    }
}

static void probes(void) {
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = probe_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"MirrorProbe";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES | ICC_UPDOWN_CLASS};
    InitCommonControlsEx(&icc);
    printf("probes (#859, #860, #862, #861): an unmirrored frameless window at 100,100, 400 x 300\n");
    probe_top = CreateWindowExW(0, L"MirrorProbe", L"the window", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 400, 300, 0, 0, inst, 0);
    SetForegroundWindow(probe_top);
    spin(200);
    probe_scroll_bars();
    fflush(stdout);
    probe_messages();
    fflush(stdout);
    probe_edits();
    fflush(stdout);
    probe_combos();
    fflush(stdout);
    DestroyWindow(probe_top);
    probe_top = 0;
}

/* ---- #845: the common controls one family at a time -------------------- */

/* A rectangle of a control's client area as it lies on the screen,
 * relative to the control's own left edge there. */
static void on_screen(HWND hwnd, const RECT *client, LONG *left, LONG *right) {
    RECT r = *client, wr;
    MapWindowPoints(hwnd, 0, (POINT *)&r, 2);
    GetWindowRect(hwnd, &wr);
    *left = r.left - wr.left, *right = r.right - wr.left;
}

static void click_client(HWND hwnd, int x, int y) {
    POINT p = {x, y};
    ClientToScreen(hwnd, &p);
    click_at(p.x, p.y);
}

/* Click the screen point `from_left` from the window's left edge on the
 * screen (negative: from its right edge), at client y. */
static void click_screen_x(HWND hwnd, int from_left, int y) {
    RECT wr;
    POINT p = {0, y};
    GetWindowRect(hwnd, &wr);
    ClientToScreen(hwnd, &p);
    click_at(from_left >= 0 ? wr.left + from_left : wr.right + from_left, p.y);
}

static void key(int vk) {
    press_key(vk);
    spin(200);
}

static void family_sheet(const char *what, DWORD sheet_flags, DWORD page_ex_style, int owner_mirrored) {
    HINSTANCE inst = GetModuleHandleW(0);
    HWND owner = 0;
    if (owner_mirrored >= 0)
        owner = CreateWindowExW(owner_mirrored ? WS_EX_LAYOUTRTL : 0, L"MirrorMore", L"MirrorOwner", WS_POPUP | WS_VISIBLE, 60, 60, 200, 100, 0, 0, inst, 0);
    PROPSHEETPAGEW page = {0};
    page.dwSize = sizeof page;
    page.dwFlags = PSP_DLGINDIRECT | PSP_USETITLE | ((sheet_flags & PSH_WIZARD97) ? PSP_HIDEHEADER : 0);
    page.hInstance = inst;
    page.pResource = build_template(page_ex_style, WS_CHILD | DS_CONTROL, 200);
    page.pszTitle = L"Page";
    page.pfnDlgProc = page_proc;
    PROPSHEETHEADERW head = {0};
    head.dwSize = sizeof head;
    head.dwFlags = PSH_PROPSHEETPAGE | PSH_MODELESS | PSH_NOAPPLYNOW | sheet_flags;
    head.hInstance = inst;
    head.hwndParent = owner;
    head.pszCaption = L"MirrorSheet";
    head.nPages = 1;
    head.ppsp = &page;
    HWND sheet = (HWND)PropertySheetW(&head);
    if (!sheet || (INT_PTR)sheet == -1) {
        printf("  %s: no sheet\n", what);
        if (owner)
            DestroyWindow(owner);
        return;
    }
    spin(300);
    if (sheet_flags & (PSH_WIZARD | PSH_WIZARD97))
        SendMessageW(sheet, PSM_SETWIZBUTTONS, 0, PSWIZB_BACK | PSWIZB_NEXT);
    spin(100);
    HWND current = (HWND)SendMessageW(sheet, PSM_GETCURRENTPAGEHWND, 0, 0), inner = current ? GetDlgItem(current, 200) : 0;
    RECT sr, cr;
    GetWindowRect(sheet, &sr);
    GetClientRect(sheet, &cr);
#define EX(h, bit) ((h) ? (GetWindowLongW(h, GWL_EXSTYLE) & (bit)) != 0 : -1)
    printf("  %s: sheet %ld x %ld (client %ld x %ld) LAYOUTRTL %d RTLREADING %d, page LAYOUTRTL %d\n", what, sr.right - sr.left, sr.bottom - sr.top, cr.right, cr.bottom, EX(sheet, WS_EX_LAYOUTRTL),
           EX(sheet, WS_EX_RTLREADING), EX(current, WS_EX_LAYOUTRTL));
    static const struct {
        int id;
        const char *name;
    } parts[] = {{IDOK, "OK"}, {IDCANCEL, "Cancel"}, {0x3023, "Back"}, {0x3024, "Next"}, {0x3025, "Finish"}, {IDHELP, "Help"}, {0x3020, "the tab control"}, {0x3026, "the line"}};
    printf("    on the screen of the sheet's 0..%ld:", sr.right - sr.left);
    for (int i = 0; i < 8; i++) {
        HWND part = GetDlgItem(sheet, parts[i].id);
        if (!part)
            continue;
        RECT r;
        GetWindowRect(part, &r);
        printf(" %s %ld..%ld%s (LAYOUTRTL %d)", parts[i].name, r.left - sr.left, r.right - sr.left, IsWindowVisible(part) ? "" : " hidden", EX(part, WS_EX_LAYOUTRTL));
    }
    if (current) {
        RECT r;
        GetWindowRect(current, &r);
        printf(" the page %ld..%ld", r.left - sr.left, r.right - sr.left);
    }
    if (inner) {
        RECT r;
        GetWindowRect(inner, &r);
        printf(" the page's button %ld..%ld", r.left - sr.left, r.right - sr.left);
    }
    printf("\n");
#undef EX
    DestroyWindow(sheet);
    if (owner)
        DestroyWindow(owner);
    spin(100);
}

static void family_sheets(void) {
    printf("families (#845): property sheets and wizards (modeless, one page)\n");
    family_sheet("a wizard", PSH_WIZARD, 0, -1);
    family_sheet("a wizard, PSH_RTLREADING", PSH_WIZARD | PSH_RTLREADING, 0, -1);
    family_sheet("a wizard, the page's template WS_EX_LAYOUTRTL", PSH_WIZARD, WS_EX_LAYOUTRTL, -1);
    family_sheet("a wizard 97 (PSP_HIDEHEADER)", PSH_WIZARD97, 0, -1);
    family_sheet("a wizard 97 (PSP_HIDEHEADER), PSH_RTLREADING", PSH_WIZARD97 | PSH_RTLREADING, 0, -1);
    family_sheet("a sheet owned by an unmirrored window", 0, 0, 0);
    family_sheet("a sheet owned by a WS_EX_LAYOUTRTL window", 0, 0, 1);
    family_sheet("a wizard owned by a WS_EX_LAYOUTRTL window", PSH_WIZARD, 0, 1);
    family_sheet("a sheet with PSH_HASHELP", PSH_HASHELP, 0, -1);
    family_sheet("a sheet with PSH_HASHELP, PSH_RTLREADING", PSH_HASHELP | PSH_RTLREADING, 0, -1);
}

static int family_log;

static void family_notify(NMHDR *hdr) {
    if (!family_log)
        return;
    if (hdr->code == (UINT)TBN_DROPDOWN)
        printf("    TBN_DROPDOWN of button %d\n", ((NMTOOLBARW *)hdr)->iItem);
    if (hdr->code == (UINT)TCN_SELCHANGE)
        printf("    TCN_SELCHANGE\n");
    if (hdr->code == (UINT)DTN_DROPDOWN) {
        /* (The date picker waits in a loop of its own while its calendar
         * is down: say where it is now, and close it from a timer.) */
        HWND cal = (HWND)SendMessageW(hdr->hwndFrom, DTM_GETMONTHCAL, 0, 0);
        RECT cr = {0}, dr;
        GetWindowRect(hdr->hwndFrom, &dr);
        if (cal)
            GetWindowRect(cal, &cr);
        printf("    DTN_DROPDOWN: month calendar %d, at %ld..%ld of the date picker's 0..%ld on the screen, LAYOUTRTL %d\n", cal != 0, cr.left - dr.left, cr.right - dr.left, dr.right - dr.left,
               cal ? (GetWindowLongW(cal, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0 : -1);
        dropped_picker = hdr->hwndFrom;
        SetTimer(GetParent(hdr->hwndFrom), 80, 300, 0);
    }
    if (hdr->code == (UINT)DTN_CLOSEUP) {
        printf("    DTN_CLOSEUP\n");
        KillTimer(GetParent(hdr->hwndFrom), 81);
        dropped_picker = 0;
    }
}

static void date_of(const char *what, HWND dtp) {
    SYSTEMTIME st = {0};
    SendMessageW(dtp, DTM_GETSYSTEMTIME, 0, (LPARAM)&st);
    printf("    %s: %04d-%02d-%02d\n", what, st.wYear, st.wMonth, st.wDay);
}

static HWND make_dtp(HWND top, DWORD style) {
    HWND dtp = CreateWindowExW(0, DATETIMEPICK_CLASSW, L"", WS_CHILD | WS_VISIBLE | style, 10, 150, 150, 24, top, (HMENU)74, GetModuleHandleW(0), 0);
    SYSTEMTIME st = {0};
    st.wYear = 2020, st.wMonth = 5, st.wDay = 15;
    SendMessageW(dtp, DTM_SETFORMATW, 0, (LPARAM)L"dd'/'MM'/'yyyy");
    SendMessageW(dtp, DTM_SETSYSTEMTIME, GDT_VALID, (LPARAM)&st);
    UpdateWindow(top);
    return dtp;
}

static void tree_state(const char *when, HWND tree, HTREEITEM root) {
    HTREEITEM sel = (HTREEITEM)SendMessageW(tree, TVM_GETNEXTITEM, TVGN_CARET, 0);
    printf("    %s: the root is %s, the selection is %s\n", when, (SendMessageW(tree, TVM_GETITEMSTATE, (WPARAM)root, TVIS_EXPANDED) & TVIS_EXPANDED) ? "expanded" : "collapsed",
           sel == root ? "the root" : sel ? "the leaf" : "none");
}

/* A picture of the families' window (MIRROR-<name>.BMP). Not driving
 * itself, it also names the window "Mirror<name>" for a while, for a
 * script to take its own picture then. */
static void family_shot(HWND top, const char *name) {
    UpdateWindow(top);
    spin(200);
    shot(name, 100, 100, 400, 300);
    if (!self_drive) {
        char title[32];
        sprintf(title, "Mirror%s", name);
        SetWindowTextA(top, title);
        spin(2500);
        SetWindowTextA(top, "MirrorMore");
    }
}

static void family_checks(int mirrored) {
    HINSTANCE inst = GetModuleHandleW(0);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_DATE_CLASSES | ICC_COOL_CLASSES | ICC_PROGRESS_CLASS | ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    const char *kind = mirrored ? "a WS_EX_LAYOUTRTL" : "an unmirrored";
    printf("families (#845): %s frameless window at 100,100, 400 x 300\n", kind);
    HWND top = CreateWindowExW(mirrored ? WS_EX_LAYOUTRTL : 0, L"MirrorMore", L"MirrorMore", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 400, 300, 0, 0, inst, 0);
    ctl = top;
    family_log = 1;
    SetForegroundWindow(top);
    spin(200);
    RECT r;
    LONG a, b;

    /* A tab control's arrow keys and clicks. */
    HWND tabs = CreateWindowExW(0, WC_TABCONTROLW, L"", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 10, 10, 300, 28, top, (HMENU)70, inst, 0);
    for (int i = 0; i < 4; i++) {
        TCITEMW ti = {0};
        WCHAR text[16];
        wsprintfW(text, L"Tab %d", i);
        ti.mask = TCIF_TEXT;
        ti.pszText = text;
        SendMessageW(tabs, TCM_INSERTITEMW, i, (LPARAM)&ti);
    }
    UpdateWindow(top);
    print_place("  a tab control with four tabs (logical 10..310)", tabs);
    for (int i = 0; i < 2; i++) {
        SendMessageW(tabs, TCM_GETITEMRECT, i, (LPARAM)&r);
        on_screen(tabs, &r, &a, &b);
        printf("    tab %d: TCM_GETITEMRECT %ld %ld %ld %ld, on the screen %ld..%ld of the control\n", i, r.left, r.top, r.right, r.bottom, a, b);
    }
    {
        TCHITTESTINFO ht = {{10, 12}, 0};
        int hit = (int)SendMessageW(tabs, TCM_HITTEST, 0, (LPARAM)&ht);
        printf("    TCM_HITTEST at 10,12: tab %d (flags %x)\n", hit, ht.flags);
    }
    SendMessageW(tabs, TCM_SETCURSEL, 1, 0);
    SetFocus(tabs);
    key(VK_RIGHT);
    printf("    from tab 1, after the Right key: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));
    SendMessageW(tabs, TCM_SETCURSEL, 1, 0);
    key(VK_LEFT);
    printf("    from tab 1, after the Left key: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));
    SendMessageW(tabs, TCM_SETCURSEL, 1, 0);
    key(VK_HOME);
    printf("    from tab 1, after Home: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));
    SendMessageW(tabs, TCM_SETCURSEL, 1, 0);
    key(VK_END);
    printf("    from tab 1, after End: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));
    SendMessageW(tabs, TCM_SETCURSEL, 3, 0);
    key(VK_RIGHT);
    printf("    from tab 3 (the last), after the Right key: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));
    SendMessageW(tabs, TCM_SETCURSEL, 3, 0);
    key(VK_LEFT);
    printf("    from tab 3, after the Left key: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));
    SendMessageW(tabs, TCM_SETCURSEL, 0, 0);
    key(VK_LEFT);
    printf("    from tab 0, after the Left key: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));
    SendMessageW(tabs, TCM_SETCURSEL, 0, 0);
    key(VK_RIGHT);
    printf("    from tab 0, after the Right key: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));
    SendMessageW(tabs, TCM_SETCURSEL, 1, 0);
    key(VK_DOWN);
    printf("    from tab 1, after the Down key: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));
    printf("    WM_GETDLGCODE %lx\n", (long)SendMessageW(tabs, WM_GETDLGCODE, 0, 0));
    click_screen_x(tabs, 20, 12);
    printf("    after a click 20 from its left edge on the screen: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));
    click_screen_x(tabs, -20, 12);
    printf("    after a click 20 from its right edge on the screen: tab %d\n", (int)SendMessageW(tabs, TCM_GETCURSEL, 0, 0));

    /* A tree view's arrow keys. */
    HWND tree = CreateWindowExW(WS_EX_CLIENTEDGE, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, 10, 45, 180, 50, top, (HMENU)71, inst, 0);
    TVINSERTSTRUCTW tv = {0};
    tv.hInsertAfter = TVI_LAST;
    tv.item.mask = TVIF_TEXT;
    tv.item.pszText = (WCHAR *)L"Root";
    HTREEITEM root = (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&tv);
    tv.hParent = root;
    tv.item.pszText = (WCHAR *)L"Leaf";
    SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&tv);
    SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)root);
    UpdateWindow(top);
    printf("  a tree view's keys (Root with a Leaf, the root selected):\n");
    SetFocus(tree);
    static const int tree_keys[] = {VK_RIGHT, VK_RIGHT, VK_LEFT, VK_LEFT, VK_LEFT, VK_RIGHT};
    static const char *const tree_names[] = {"after Right", "after Right again", "after Left", "after Left again", "after a third Left", "after Right"};
    tree_state("at first", tree, root);
    for (int i = 0; i < 6; i++) {
        key(tree_keys[i]);
        tree_state(tree_names[i], tree, root);
    }

    /* A list view of icons: where its items lie and its arrow keys. */
    HWND list = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_LIST | LVS_SHOWSELALWAYS, 200, 45, 190, 50, top, (HMENU)72, inst, 0);
    for (int i = 0; i < 6; i++) {
        LVITEMW li = {0};
        WCHAR text[16];
        wsprintfW(text, L"Item %d", i);
        li.mask = LVIF_TEXT;
        li.iItem = i;
        li.pszText = text;
        SendMessageW(list, LVM_INSERTITEMW, 0, (LPARAM)&li);
    }
    SendMessageW(list, LVM_SETCOLUMNWIDTH, 0, 70);
    UpdateWindow(top);
    print_place("  a list view, LVS_LIST, six items, columns 70 wide (logical 200..390)", list);
    printf("    its items (LVM_GETITEMRECT bounds; on the screen of the control):");
    for (int i = 0; i < 6; i++) {
        r.left = LVIR_BOUNDS;
        SendMessageW(list, LVM_GETITEMRECT, i, (LPARAM)&r);
        on_screen(list, &r, &a, &b);
        printf(" %d: %ld,%ld..%ld,%ld (%ld..%ld)", i, r.left, r.top, r.right, r.bottom, a, b);
    }
    printf("\n");
    {
        LVITEMW state = {0};
        state.stateMask = LVIS_FOCUSED | LVIS_SELECTED;
        state.state = LVIS_FOCUSED | LVIS_SELECTED;
        SendMessageW(list, LVM_SETITEMSTATE, 0, (LPARAM)&state);
    }
    SetFocus(list);
    key(VK_RIGHT);
    printf("    from item 0, after the Right key: item %d is focused\n", (int)SendMessageW(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED));
    key(VK_LEFT);
    printf("    then after the Left key: item %d\n", (int)SendMessageW(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED));
    key(VK_LEFT);
    printf("    and after Left again: item %d\n", (int)SendMessageW(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED));
    DestroyWindow(list);
    list = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_ICON | LVS_AUTOARRANGE | LVS_SHOWSELALWAYS, 200, 45, 190, 50, top, (HMENU)72, inst, 0);
    SendMessageW(list, LVM_SETICONSPACING, 0, MAKELPARAM(60, 40));
    for (int i = 0; i < 4; i++) {
        LVITEMW li = {0};
        WCHAR text[16];
        wsprintfW(text, L"It %d", i);
        li.mask = LVIF_TEXT;
        li.iItem = i;
        li.pszText = text;
        SendMessageW(list, LVM_INSERTITEMW, 0, (LPARAM)&li);
    }
    UpdateWindow(top);
    printf("  a list view, LVS_ICON, icon spacing 60 x 40, four items (logical 200..390):\n");
    printf("    its items (LVM_GETITEMRECT bounds; on the screen of the control):");
    for (int i = 0; i < 4; i++) {
        r.left = LVIR_BOUNDS;
        SendMessageW(list, LVM_GETITEMRECT, i, (LPARAM)&r);
        on_screen(list, &r, &a, &b);
        printf(" %d: %ld,%ld..%ld,%ld (%ld..%ld)", i, r.left, r.top, r.right, r.bottom, a, b);
    }
    printf("\n");
    {
        LVITEMW state = {0};
        state.stateMask = LVIS_FOCUSED | LVIS_SELECTED;
        state.state = LVIS_FOCUSED | LVIS_SELECTED;
        SendMessageW(list, LVM_SETITEMSTATE, 1, (LPARAM)&state);
    }
    SetFocus(list);
    key(VK_RIGHT);
    printf("    from item 1, after the Right key: item %d is focused\n", (int)SendMessageW(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED));
    {
        LVITEMW state = {0};
        state.stateMask = LVIS_FOCUSED | LVIS_SELECTED;
        state.state = LVIS_FOCUSED | LVIS_SELECTED;
        SendMessageW(list, LVM_SETITEMSTATE, 1, (LPARAM)&state);
    }
    key(VK_LEFT);
    printf("    from item 1, after the Left key: item %d\n", (int)SendMessageW(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED));
    printf("    LVM_GETNEXTITEM from item 1: LVNI_TORIGHT %d, LVNI_TOLEFT %d\n", (int)SendMessageW(list, LVM_GETNEXTITEM, 1, LVNI_TORIGHT), (int)SendMessageW(list, LVM_GETNEXTITEM, 1, LVNI_TOLEFT));

    /* A progress bar: where its filled part is. */
    for (int smooth = 0; smooth < 2; smooth++) {
        HWND bar = CreateWindowExW(0, PROGRESS_CLASSW, L"", WS_CHILD | WS_VISIBLE | (smooth ? PBS_SMOOTH : 0), 10, 100, 200, 16, top, (HMENU)73, inst, 0);
        SendMessageW(bar, PBM_SETRANGE32, 0, 100);
        SendMessageW(bar, PBM_SETPOS, 30, 0);
        UpdateWindow(top);
        print_place(smooth ? "  a PBS_SMOOTH progress bar at 30 of 100 (logical 10..210)" : "  a progress bar at 30 of 100 (logical 10..210)", bar);
        print_spans("  the progress bar", bar, 6, 10);
        DestroyWindow(bar);
    }

    /* A toolbar's drop-down button: which side its arrow is on. */
    HWND tool = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NORESIZE | CCS_NOPARENTALIGN | CCS_NODIVIDER | TBSTYLE_LIST, 10, 120, 220, 28, top, (HMENU)75, inst, 0);
    SendMessageW(tool, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    SendMessageW(tool, TB_SETEXTENDEDSTYLE, 0, TBSTYLE_EX_DRAWDDARROWS);
    TBBUTTON buttons[2];
    memset(buttons, 0, sizeof buttons);
    for (int i = 0; i < 2; i++) {
        buttons[i].iBitmap = I_IMAGENONE;
        buttons[i].idCommand = 800 + i;
        buttons[i].fsState = TBSTATE_ENABLED;
        buttons[i].fsStyle = (i ? BTNS_BUTTON : BTNS_DROPDOWN) | BTNS_SHOWTEXT | BTNS_AUTOSIZE;
        buttons[i].iString = (INT_PTR)(i ? L"Plain" : L"Drop");
    }
    SendMessageW(tool, TB_ADDBUTTONSW, 2, (LPARAM)buttons);
    UpdateWindow(top);
    print_place("  a toolbar, TBSTYLE_EX_DRAWDDARROWS, a drop-down button and a plain one (logical 10..230)", tool);
    for (int i = 0; i < 2; i++) {
        SendMessageW(tool, TB_GETITEMRECT, i, (LPARAM)&r);
        on_screen(tool, &r, &a, &b);
        printf("    TB_GETITEMRECT %d: %ld %ld %ld %ld, on the screen %ld..%ld of the control\n", i, r.left, r.top, r.right, r.bottom, a, b);
    }
    SendMessageW(tool, TB_GETITEMRECT, 0, (LPARAM)&r);
    printf("    a click 5 inside the drop-down button's first edge (client %ld):\n", r.left + 5);
    click_client(tool, r.left + 5, (r.top + r.bottom) / 2);
    printf("    a click 5 inside its last edge (client %ld):\n", r.right - 5);
    click_client(tool, r.right - 5, (r.top + r.bottom) / 2);
    {
        int hit_first = (int)SendMessageW(tool, TB_HITTEST, 0, (LPARAM)&(POINT){r.left + 5, 10});
        POINT gap = {r.right + 60, 10};
        SendMessageW(tool, TB_GETITEMRECT, 1, (LPARAM)&r);
        gap.x = r.right + 30;
        printf("    TB_HITTEST 5 inside button 0: %d; 30 past button 1: %d\n", hit_first, (int)SendMessageW(tool, TB_HITTEST, 0, (LPARAM)&gap));
    }

    /* A date picker: its text, its fields by the keys, its button. */
    printf("  a date picker, dd/MM/yyyy at 15/05/2020 (logical 10..160):\n");
    HWND dtp = make_dtp(top, 0);
    print_place("  the date picker", dtp);
    print_spans("  the date picker", dtp, 2, 20);
    SetFocus(dtp);
    key(VK_UP);
    date_of("focused, after Up", dtp);
    key(VK_RIGHT);
    key(VK_UP);
    date_of("after Right, Up", dtp);
    key(VK_LEFT);
    key(VK_LEFT);
    key(VK_UP);
    date_of("after Left, Left, Up", dtp);
    DestroyWindow(dtp);
    dtp = make_dtp(top, 0);
    GetClientRect(dtp, &r);
    click_client(dtp, 12, 10);
    key(VK_UP);
    date_of("a new one, clicked at its client 12,10, after Up", dtp);
    DestroyWindow(dtp);
    dtp = make_dtp(top, 0);
    for (int side = 0; side < 2; side++) {
        printf("    a click 8 from its %s edge on the screen:\n", side ? "left" : "right");
        click_screen_x(dtp, side ? 8 : -8, 10);
        spin(2500);
    }
    DestroyWindow(dtp);
    dtp = make_dtp(top, DTS_UPDOWN);
    {
        HWND spinner = FindWindowExW(dtp, 0, L"msctls_updown32", 0);
        RECT ur = {0}, dr;
        GetWindowRect(dtp, &dr);
        if (spinner)
            GetWindowRect(spinner, &ur);
        printf("    with DTS_UPDOWN: an up-down %d, at %ld..%ld of the date picker's 0..%ld on the screen\n", spinner != 0, ur.left - dr.left, ur.right - dr.left, dr.right - dr.left);
        print_spans("  the DTS_UPDOWN date picker", dtp, 2, 20);
    }

    /* A month calendar: its title's buttons. */
    HWND cal = CreateWindowExW(0, MONTHCAL_CLASSW, L"", WS_CHILD | WS_VISIBLE, 170, 150, 10, 10, top, (HMENU)76, inst, 0);
    SendMessageW(cal, MCM_GETMINREQRECT, 0, (LPARAM)&r);
    SetWindowPos(cal, 0, 0, 0, r.right, r.bottom, SWP_NOMOVE | SWP_NOZORDER);
    {
        SYSTEMTIME st = {0};
        st.wYear = 2020, st.wMonth = 5, st.wDay = 15;
        SendMessageW(cal, MCM_SETCURSEL, 0, (LPARAM)&st);
    }
    UpdateWindow(top);
    printf("  a month calendar at 15 May 2020, %ld x %ld (MCM_GETMINREQRECT):\n", r.right, r.bottom);
    print_place("  the month calendar", cal);
    printf("    MCM_HITTEST along x at y 10 (uHit):");
    {
        UINT last = 0xFFFFFFFF;
        for (int x = 0; x < r.right; x++) {
            MCHITTESTINFO ht;
            memset(&ht, 0, sizeof ht);
            ht.cbSize = MCHITTESTINFO_V1_SIZE;
            ht.pt.x = x, ht.pt.y = 10;
            SendMessageW(cal, MCM_HITTEST, 0, (LPARAM)&ht);
            if (ht.uHit != last) {
                printf(" %d:%x", x, ht.uHit);
                last = ht.uHit;
            }
        }
        printf("\n");
    }
    for (int side = 0; side < 2; side++) {
        SYSTEMTIME range[2];
        memset(range, 0, sizeof range);
        click_screen_x(cal, side ? -12 : 12, 10);
        spin(300);
        SendMessageW(cal, MCM_GETMONTHRANGE, GMR_VISIBLE, (LPARAM)range);
        printf("    after a click 12 from its %s edge on the screen, at y 10: it shows %04d-%02d\n", side ? "right" : "left", range[0].wYear, range[0].wMonth);
    }
    {
        static const int cal_keys[] = {VK_RIGHT, VK_LEFT, VK_LEFT, VK_DOWN};
        static const char *const cal_names[] = {"Right", "Left", "Left again", "Down"};
        SYSTEMTIME st = {0};
        st.wYear = 2020, st.wMonth = 5, st.wDay = 15;
        SendMessageW(cal, MCM_SETCURSEL, 0, (LPARAM)&st);
        SetFocus(cal);
        for (int i = 0; i < 4; i++) {
            key(cal_keys[i]);
            SendMessageW(cal, MCM_GETCURSEL, 0, (LPARAM)&st);
            printf("    focused at 15 May 2020, after %s: %04d-%02d-%02d\n", cal_names[i], st.wYear, st.wMonth, st.wDay);
        }
    }
    family_shot(top, mirrored ? "FAM1A" : "FAM0A");
    DestroyWindow(cal);
    DestroyWindow(dtp);
    DestroyWindow(tool);
    DestroyWindow(list);
    DestroyWindow(tree);
    DestroyWindow(tabs);

    /* An up-down beside its buddy. */
    for (int left = 0; left < 2; left++) {
        HWND buddy = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"5", WS_CHILD | WS_VISIBLE, 10, 180, 80, 22, top, (HMENU)77, inst, 0);
        HWND ud = CreateWindowExW(0, UPDOWN_CLASSW, L"", WS_CHILD | WS_VISIBLE | UDS_AUTOBUDDY | UDS_SETBUDDYINT | UDS_ARROWKEYS | (left ? UDS_ALIGNLEFT : UDS_ALIGNRIGHT), 0, 0, 0, 0, top, (HMENU)78, inst, 0);
        SendMessageW(ud, UDM_SETRANGE32, 0, 10);
        UpdateWindow(top);
        printf("  an up-down with %s and its buddy edit (logical 10..90):\n", left ? "UDS_ALIGNLEFT" : "UDS_ALIGNRIGHT");
        print_place("  the buddy", buddy);
        print_place("  the up-down", ud);
        if (!left) {
            DestroyWindow(ud);
            DestroyWindow(buddy);
        }
    }
    {
        /* A progress bar and a horizontal up-down for the picture. */
        HWND bar = CreateWindowExW(0, PROGRESS_CLASSW, L"", WS_CHILD | WS_VISIBLE, 100, 180, 150, 16, top, (HMENU)73, inst, 0);
        SendMessageW(bar, PBM_SETRANGE32, 0, 100);
        SendMessageW(bar, PBM_SETPOS, 30, 0);
        CreateWindowExW(0, UPDOWN_CLASSW, L"", WS_CHILD | WS_VISIBLE | UDS_HORZ, 260, 180, 40, 20, top, (HMENU)82, inst, 0);
    }

    /* A rebar of two bands in a row. */
    HWND rebar = CreateWindowExW(0, REBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE | RBS_BANDBORDERS, 10, 210, 380, 26, top, (HMENU)79, inst, 0);
    HWND kids[2];
    for (int i = 0; i < 2; i++) {
        kids[i] = CreateWindowExW(0, L"BUTTON", i ? L"B" : L"A", WS_CHILD | WS_VISIBLE, 0, 0, 60, 20, rebar, (HMENU)(INT_PTR)(90 + i), inst, 0);
        REBARBANDINFOW band;
        memset(&band, 0, sizeof band);
        band.cbSize = REBARBANDINFOW_V3_SIZE;
        band.fMask = RBBIM_CHILD | RBBIM_CHILDSIZE | RBBIM_SIZE | RBBIM_STYLE | RBBIM_TEXT;
        band.fStyle = RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE;
        band.hwndChild = kids[i];
        band.cxMinChild = 40;
        band.cyMinChild = 20;
        band.cx = 150;
        band.lpText = (WCHAR *)(i ? L"Two" : L"One");
        SendMessageW(rebar, RB_INSERTBANDW, (WPARAM)-1, (LPARAM)&band);
    }
    UpdateWindow(top);
    print_place("  a rebar of two bands, 150 each (logical 10..390)", rebar);
    for (int i = 0; i < 2; i++) {
        RECT borders = {0}, kr;
        SendMessageW(rebar, RB_GETRECT, i, (LPARAM)&r);
        SendMessageW(rebar, RB_GETBANDBORDERS, i, (LPARAM)&borders);
        on_screen(rebar, &r, &a, &b);
        GetWindowRect(kids[i], &kr);
        RECT rr;
        GetWindowRect(rebar, &rr);
        printf("    band %d: RB_GETRECT %ld %ld %ld %ld (on the screen %ld..%ld of the rebar), borders %ld %ld %ld %ld, its child on the screen %ld..%ld\n", i, r.left, r.top, r.right, r.bottom, a, b,
               borders.left, borders.top, borders.right, borders.bottom, kr.left - rr.left, kr.right - rr.left);
    }
    printf("    RB_HITTEST along x at y 12 (flags, band):");
    {
        UINT last_flags = 0xFFFF;
        int last_band = -9;
        for (int x = 0; x < 380; x++) {
            RBHITTESTINFO ht = {{x, 12}, 0, 0};
            SendMessageW(rebar, RB_HITTEST, 0, (LPARAM)&ht);
            if (ht.flags != last_flags || ht.iBand != last_band) {
                printf(" %d:%x,%d", x, ht.flags, ht.iBand);
                last_flags = ht.flags, last_band = ht.iBand;
            }
        }
        printf("\n");
    }
    print_spans("  the rebar", rebar, 4, 22);
    {
        /* The second band's gripper, dragged 30 to the screen's right. */
        SendMessageW(rebar, RB_GETRECT, 1, (LPARAM)&r);
        POINT grip = {r.left + 4, 12};
        ClientToScreen(rebar, &grip);
        drag(grip.x, grip.y, grip.x + 30, grip.y);
        SendMessageW(rebar, RB_GETRECT, 1, (LPARAM)&r);
        printf("    the second band's gripper dragged 30 to the screen's right: RB_GETRECT 1 is %ld %ld %ld %ld\n", r.left, r.top, r.right, r.bottom);
    }

    /* A status bar with a size grip, and a tracking tooltip. */
    HWND status = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE | SBARS_SIZEGRIP, 0, 0, 0, 0, top, (HMENU)81, inst, 0);
    UpdateWindow(top);
    print_place("  a status bar with SBARS_SIZEGRIP", status);
    GetClientRect(status, &r);
    print_spans("  the status bar's text", status, 4, r.bottom - 4);
    {
        /* The grip: the columns that are not the face colour, in the last
         * rows, of each end. */
        int dl, dr, ml, mr, width;
        client_spans(status, r.bottom - 6, r.bottom - 2, GetSysColor(COLOR_BTNSHADOW), &dl, &dr, &ml, &mr, &width);
        printf("    COLOR_BTNSHADOW pixels in its rows %ld..%ld: columns %d-%d of %d on the screen\n", r.bottom - 6, r.bottom - 2, ml, mr, width);
    }
    family_shot(top, mirrored ? "FAM1B" : "FAM0B");
    DestroyWindow(status);
    DestroyWindow(rebar);
    HWND tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, L"", WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP, 0, 0, 0, 0, top, 0, inst, 0);
    {
        TOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V1_SIZE;
        ti.uFlags = TTF_TRACK | TTF_ABSOLUTE;
        ti.hwnd = top;
        ti.uId = 1;
        ti.lpszText = (WCHAR *)L"A tip";
        SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&ti);
        SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(300, 250));
        SendMessageW(tip, TTM_TRACKACTIVATE, TRUE, (LPARAM)&ti);
        spin(200);
        RECT tr;
        GetWindowRect(tip, &tr);
        printf("  a tracking tooltip (TTF_ABSOLUTE) put at the screen's 300,250: at %ld..%ld, top %ld, visible %d, LAYOUTRTL %d\n", tr.left, tr.right, tr.top, IsWindowVisible(tip) != 0,
               (GetWindowLongW(tip, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0);
        SendMessageW(tip, TTM_TRACKACTIVATE, FALSE, (LPARAM)&ti);
        ti.uFlags = TTF_TRACK;
        SendMessageW(tip, TTM_SETTOOLINFOW, 0, (LPARAM)&ti);
        SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(300, 250));
        SendMessageW(tip, TTM_TRACKACTIVATE, TRUE, (LPARAM)&ti);
        spin(200);
        GetWindowRect(tip, &tr);
        printf("  the same without TTF_ABSOLUTE: at %ld..%ld, top %ld\n", tr.left, tr.right, tr.top);
        SendMessageW(tip, TTM_TRACKACTIVATE, FALSE, (LPARAM)&ti);
    }
    DestroyWindow(tip);

    family_log = 0;
    DestroyWindow(top);
    ctl = 0;
}

/* ---- #843, #845: what was left (run as "MIRROR.EXE self leftovers" for
 * this section alone) --------------------------------------------------- */

/* TextOutA and ExtTextOutA with bytes past ASCII on a mirrored DC, in a
 * font of a character set whose code page is not the runner's (1252):
 * is the A text laid out as a right-to-left paragraph as the W text is,
 * a double-byte character kept whole? */
static void leftover_text_a(void) {
    static const struct {
        const WCHAR *face;
        int charset;
        const char *bytes;
    } cases[] = {
        {L"Arial", ANSI_CHARSET, "caf\xE9:"},       {L"Arial", ANSI_CHARSET, "Hi\xA0"},        {L"Arial", ANSI_CHARSET, "Hi \xAB"},
        {L"Arial", GREEK_CHARSET, "\xE1\xE2:"},     {L"Arial", GREEK_CHARSET, "\xE1 \xE2 "},  {L"Arial", GREEK_CHARSET, "Hi\xB7"},
        {L"MS Gothic", SHIFTJIS_CHARSET, "\x82\xA0:"}, {L"MS Gothic", SHIFTJIS_CHARSET, "Hi\x81\x40"}, {L"MS Gothic", SHIFTJIS_CHARSET, "Hi\x81\x5B:"},
        {L"MS Gothic", SHIFTJIS_CHARSET, "\x83\x5B\x83\x5D"}, {L"MS Gothic", SHIFTJIS_CHARSET, "1\x81\x40" "2"}, {L"MS Gothic", SHIFTJIS_CHARSET, "Hi\xB1:"},
    };
    DWORD *bits;
    HDC dc = dib(&bits);
    printf("leftovers (#843): TextOutA / ExtTextOutA with bytes past ASCII on a mirrored DC (profile: first inked column, black pixels a column)\n");
    for (int i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        LOGFONTW lf = {0};
        lf.lfHeight = -16;
        lf.lfWeight = FW_NORMAL;
        lf.lfQuality = NONANTIALIASED_QUALITY;
        lf.lfCharSet = (BYTE)cases[i].charset;
        wcscpy(lf.lfFaceName, cases[i].face);
        HFONT f = CreateFontIndirectW(&lf);
        HGDIOBJ old = SelectObject(dc, f);
        WCHAR face[64] = {0};
        GetTextFaceW(dc, 64, face);
        CHARSETINFO csi = {0};
        int charset = GetTextCharset(dc);
        TranslateCharsetInfo((DWORD *)(INT_PTR)charset, &csi, TCI_SRCCHARSET);
        const char *s = cases[i].bytes;
        int n = (int)strlen(s);
        WCHAR w[16];
        int wn = MultiByteToWideChar(csi.ciACP, 0, s, n, w, 16);
        printf("  %ls (charset %d, code page %u, asked %ls %d) bytes", face, charset, csi.ciACP, cases[i].face, cases[i].charset);
        for (int k = 0; k < n; k++)
            printf(" %02x", (unsigned char)s[k]);
        printf(" = units");
        for (int k = 0; k < wn; k++)
            printf(" %04x", w[k]);
        printf("\n");
        char a_line[W + 32], w_line[W + 32];
        for (int how = 0; how < 6; how++) {
            static const char *const names[] = {"unmirrored TextOutA at 10", "mirrored TextOutA at 10", "mirrored TextOutW of its units at 10", "mirrored ExtTextOutA, a cell of 20 a byte, at 10",
                                                "mirrored ExtTextOutW, a cell of 20 a unit, at 10", "mirrored TA_RTLREADING TextOutA at 10"};
            PatBlt(dc, 0, 0, W, H, WHITENESS);
            SetLayout(dc, how ? LAYOUT_RTL : 0);
            SetBkMode(dc, TRANSPARENT);
            SetTextAlign(dc, how == 5 ? TA_RTLREADING : TA_LEFT);
            INT dx[16];
            for (int k = 0; k < 16; k++)
                dx[k] = 20;
            BOOL ok = how == 0 || how == 1 || how == 5 ? TextOutA(dc, 10, 4, s, n) : how == 2 ? TextOutW(dc, 10, 4, w, wn) : how == 3 ? ExtTextOutA(dc, 10, 4, 0, 0, s, n, dx) : ExtTextOutW(dc, 10, 4, 0, 0, w, wn, dx);
            SetTextAlign(dc, TA_LEFT);
            GdiFlush();
            const char *p = profile(bits);
            if (how == 1)
                strcpy(a_line, p);
            if (how == 2)
                strcpy(w_line, p);
            printf("    %s: %s%s\n", names[how], p, ok ? "" : " (failed)");
        }
        printf("    TextOutA and TextOutW the same: %s\n", strcmp(a_line, w_line) ? "no" : "yes");
        SelectObject(dc, old);
        DeleteObject(f);
    }
    /* lpDx with TA_UPDATECP when the first character on the screen is
     * one placed right to left: where the position ends. */
    printf("leftovers (#843): mirrored ExtTextOutW with cells of 20 and TA_UPDATECP from 10\n");
    static const WCHAR *const texts[] = {L"Hi", L"Hi:", L"Hi ", L"L..."};
    for (int face = 0; face < 2; face++) {
        HFONT f = face ? (HFONT)GetStockObject(SYSTEM_FONT) : font(L"Arial", -16);
        SelectObject(dc, f);
        for (int i = 0; i < 4; i++) {
            for (int align = 0; align < 8; align++) {
                /* (4, 5: the same unmirrored; 6, 7: TA_RIGHT and
                 * TA_CENTER at 100 without TA_UPDATECP, mirrored.) */
                static const UINT aligns[] = {TA_UPDATECP, TA_UPDATECP | TA_RIGHT, TA_UPDATECP | TA_CENTER, 0, TA_UPDATECP | TA_RIGHT, TA_UPDATECP | TA_CENTER, TA_RIGHT, TA_CENTER};
                static const char *const names[] = {"TA_UPDATECP", "TA_UPDATECP | TA_RIGHT", "TA_UPDATECP | TA_CENTER", "", "unmirrored TA_UPDATECP | TA_RIGHT", "unmirrored TA_UPDATECP | TA_CENTER", "TA_RIGHT", "TA_CENTER"};
                if (align == 3)
                    continue;
                INT dx[8] = {20, 20, 20, 20, 20, 20, 20, 20};
                PatBlt(dc, 0, 0, W, H, WHITENESS);
                SetLayout(dc, align == 4 || align == 5 ? 0 : LAYOUT_RTL);
                MoveToEx(dc, align ? 100 : 10, 4, 0);
                SetTextAlign(dc, aligns[align]);
                ExtTextOutW(dc, align >= 6 ? 100 : 0, align >= 6 ? 4 : 0, 0, 0, texts[i], (UINT)wcslen(texts[i]), dx);
                POINT at;
                GetCurrentPositionEx(dc, &at);
                SetTextAlign(dc, TA_LEFT);
                SetLayout(dc, 0);
                GdiFlush();
                printf("  %s \"%ls\" %s %s %d: %s; the position then %ld\n", face ? "System" : "Arial", texts[i], names[align], align >= 6 ? "at" : "from", align ? 100 : 10, profile(bits), at.x);
            }
        }
    }
    DeleteDC(dc);
}

/* ILD_MIRROR and ILC_MIRROR: a 4 x 1 image R G B K drawn at 10,50 of the
 * 200-wide DIB, unmirrored and mirrored. */
static void leftover_image_lists(void) {
    DWORD *bits;
    HDC dc = dib(&bits);
    printf("leftovers (#845): image lists, a 4 x 1 image RGBK drawn at 10,50 of a DC 200 wide (comctl32 %s)\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5");
    for (int made = 0; made < 3; made++) {
        UINT flags = ILC_COLOR32 | (made == 1 ? 0x2000 /* ILC_MIRROR */ : made == 2 ? 0x8000 /* ILC_PERITEMMIRROR */ : 0);
        HIMAGELIST il = ImageList_Create(4, 1, flags, 1, 1);
        BITMAPINFO bi = {0};
        bi.bmiHeader.biSize = sizeof bi.bmiHeader;
        bi.bmiHeader.biWidth = 4;
        bi.bmiHeader.biHeight = -1;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        DWORD *ib;
        HBITMAP image = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&ib, 0, 0);
        ib[0] = 0xFF0000, ib[1] = 0x00FF00, ib[2] = 0x0000FF, ib[3] = 0;
        int added = ImageList_Add(il, image, 0);
        DeleteObject(image);
        for (int mirrored = 0; mirrored < 2; mirrored++)
            for (int draw = 0; draw < 2; draw++) {
                PatBlt(dc, 0, 0, W, H, WHITENESS);
                SetLayout(dc, mirrored ? LAYOUT_RTL : 0);
                BOOL ok = ImageList_Draw(il, 0, dc, 10, 50, ILD_NORMAL | (draw ? 0x2000 /* ILD_MIRROR */ : 0));
                SetLayout(dc, 0);
                GdiFlush();
                int l, r;
                span(bits, 50, 51, &l, &r);
                printf("  made with %s (added %d): %s DC, ImageList_Draw %s: %d, at %d %s\n", made == 1 ? "ILC_MIRROR" : made == 2 ? "ILC_PERITEMMIRROR" : "no mirror flag", added, mirrored ? "a mirrored" : "an unmirrored",
                       draw ? "ILD_MIRROR" : "ILD_NORMAL", ok, l, l >= 0 && l < W ? letters(bits, 50, l, l + 4) : "-");
            }
        ImageList_Destroy(il);
    }
    DeleteDC(dc);
}

static int left_said[16];

static LRESULT CALLBACK leftover_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_MEASUREITEM:
        ((MEASUREITEMSTRUCT *)lp)->itemHeight = 18;
        return TRUE;
    case WM_DRAWITEM: {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        if (d->CtlType == ODT_LISTBOX && d->itemID == 1 && !left_said[0]++)
            printf("    WM_DRAWITEM of the owner-drawn list box's item 1: rcItem %ld %ld %ld %ld, the DC's layout %lx\n", d->rcItem.left, d->rcItem.top, d->rcItem.right, d->rcItem.bottom, GetLayout(d->hDC));
        if (d->CtlType == ODT_BUTTON && !left_said[1]++)
            printf("    WM_DRAWITEM of the owner-drawn button: rcItem %ld %ld %ld %ld, the DC's layout %lx\n", d->rcItem.left, d->rcItem.top, d->rcItem.right, d->rcItem.bottom, GetLayout(d->hDC));
        FillRect(d->hDC, &d->rcItem, (HBRUSH)GetStockObject(GRAY_BRUSH));
        return TRUE;
    }
    case WM_NOTIFY: {
        NMHDR *hdr = (NMHDR *)lp;
        if (hdr->code == (UINT)NM_CUSTOMDRAW) {
            NMCUSTOMDRAW *cd = (NMCUSTOMDRAW *)lp;
            int which = (int)hdr->idFrom - 100; /* 0 list view, 1 tree view, 2 toolbar */
            if (which < 0 || which > 2)
                return 0;
            static const char *const names[] = {"the list view (LVS_LIST)", "the tree view", "the toolbar"};
            if (cd->dwDrawStage == CDDS_PREPAINT) {
                if (!left_said[2 + which]++)
                    printf("    NM_CUSTOMDRAW of %s, CDDS_PREPAINT: rc %ld %ld %ld %ld, the DC's layout %lx\n", names[which], cd->rc.left, cd->rc.top, cd->rc.right, cd->rc.bottom, GetLayout(cd->hdc));
                return CDRF_NOTIFYITEMDRAW;
            }
            if (cd->dwDrawStage == CDDS_ITEMPREPAINT) {
                if (!left_said[5 + which]++)
                    printf("    NM_CUSTOMDRAW of %s, CDDS_ITEMPREPAINT of its first item: rc %ld %ld %ld %ld, the DC's layout %lx\n", names[which], cd->rc.left, cd->rc.top, cd->rc.right, cd->rc.bottom,
                           GetLayout(cd->hdc));
                return CDRF_DODEFAULT;
            }
            return 0;
        }
        if (hdr->code == (UINT)RBN_CHEVRONPUSHED) {
            NMREBARCHEVRON *ch = (NMREBARCHEVRON *)lp;
            printf("    RBN_CHEVRONPUSHED of band %u: rc %ld %ld %ld %ld, lParamNM %ld\n", ch->uBand, ch->rc.left, ch->rc.top, ch->rc.right, ch->rc.bottom, (long)ch->lParamNM);
        }
        return 0;
    }
    case WM_CLOSE:
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void leftover_windows(int mirrored) {
    HINSTANCE inst = GetModuleHandleW(0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = leftover_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"MirrorLeft";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_COOL_CLASSES | ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    memset(left_said, 0, sizeof left_said);
    printf("leftovers (#845): %s WS_OVERLAPPEDWINDOW at 100,100, 420 x 340\n", mirrored ? "a WS_EX_LAYOUTRTL" : "an unmirrored");
    HWND top = CreateWindowExW(mirrored ? WS_EX_LAYOUTRTL : 0, L"MirrorLeft", L"MirrorLeft", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 420, 340, 0, 0, inst, 0);
    SetForegroundWindow(top);
    RECT r, wr;
    GetClientRect(top, &r);
    printf("  its client area %ld x %ld\n", r.right, r.bottom);
    /* Owner-drawn list box and button; custom-drawn list view, tree view
     * and toolbar. */
    HWND lb = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | WS_BORDER | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS, 10, 10, 150, 60, top, (HMENU)90, inst, 0);
    SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"one");
    SendMessageW(lb, LB_ADDSTRING, 0, (LPARAM)L"two");
    CreateWindowExW(0, L"BUTTON", L"", WS_CHILD | WS_VISIBLE | BS_OWNERDRAW, 170, 10, 80, 24, top, (HMENU)91, inst, 0);
    HWND lv = CreateWindowExW(0, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_LIST, 10, 80, 150, 60, top, (HMENU)100, inst, 0);
    LVITEMW item = {0};
    item.mask = LVIF_TEXT;
    item.pszText = (WCHAR *)L"Item";
    SendMessageW(lv, LVM_INSERTITEMW, 0, (LPARAM)&item);
    HWND tv = CreateWindowExW(0, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT, 170, 80, 150, 60, top, (HMENU)101, inst, 0);
    TVINSERTSTRUCTW ins = {0};
    ins.hInsertAfter = TVI_LAST;
    ins.item.mask = TVIF_TEXT;
    ins.item.pszText = (WCHAR *)L"Root";
    SendMessageW(tv, TVM_INSERTITEMW, 0, (LPARAM)&ins);
    HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_LIST, 10, 150, 300, 28, top, (HMENU)102, inst, 0);
    SendMessageW(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(0, 0));
    {
        TBBUTTON buttons[2];
        memset(buttons, 0, sizeof buttons);
        buttons[0].iBitmap = I_IMAGENONE, buttons[0].idCommand = 1, buttons[0].fsState = TBSTATE_ENABLED, buttons[0].fsStyle = BTNS_BUTTON | BTNS_AUTOSIZE, buttons[0].iString = (INT_PTR)L"First";
        buttons[1].iBitmap = I_IMAGENONE, buttons[1].idCommand = 2, buttons[1].fsState = TBSTATE_ENABLED, buttons[1].fsStyle = BTNS_BUTTON | BTNS_AUTOSIZE, buttons[1].iString = (INT_PTR)L"Second";
        SendMessageW(tb, TB_ADDBUTTONSW, 2, (LPARAM)buttons);
    }
    UpdateWindow(top);
    spin(300);
    SendMessageW(tb, TB_GETITEMRECT, 0, (LPARAM)&r);
    printf("    the toolbar's TB_GETITEMRECT 0: %ld %ld %ld %ld\n", r.left, r.top, r.right, r.bottom);
    {
        RECT ir = {LVIR_BOUNDS, 0, 0, 0};
        SendMessageW(lv, LVM_GETITEMRECT, 0, (LPARAM)&ir);
        printf("    the list view's LVM_GETITEMRECT 0: %ld %ld %ld %ld\n", ir.left, ir.top, ir.right, ir.bottom);
    }
    DestroyWindow(lb);
    DestroyWindow(lv);
    DestroyWindow(tv);
    DestroyWindow(tb);

    /* A rebar band with a chevron: the band narrower than its ideal size. */
    HWND rebar = CreateWindowExW(0, REBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE | RBS_BANDBORDERS, 10, 190, 380, 26, top, (HMENU)103, inst, 0);
    for (int i = 0; i < 2; i++) {
        HWND kid = CreateWindowExW(0, L"BUTTON", i ? L"B" : L"A", WS_CHILD | WS_VISIBLE, 0, 0, 60, 20, rebar, (HMENU)(INT_PTR)(110 + i), inst, 0);
        REBARBANDINFOW band;
        memset(&band, 0, sizeof band);
        /* (comctl32 5 takes no band of version 6's size.) */
        band.cbSize = offsetof(REBARBANDINFOW, rcChevronLocation);
        band.fMask = RBBIM_CHILD | RBBIM_CHILDSIZE | RBBIM_SIZE | RBBIM_STYLE | RBBIM_IDEALSIZE | RBBIM_LPARAM;
        band.fStyle = RBBS_GRIPPERALWAYS | RBBS_CHILDEDGE | (i ? 0 : RBBS_USECHEVRON);
        band.hwndChild = kid;
        band.cxMinChild = 40;
        band.cyMinChild = 20;
        band.cx = 150;
        band.cxIdeal = i ? 0 : 300;
        band.lParam = 7 + i;
        SendMessageW(rebar, RB_INSERTBANDW, (WPARAM)-1, (LPARAM)&band);
    }
    UpdateWindow(top);
    spin(200);
    printf("  the rebar has %d bands\n", (int)SendMessageW(rebar, RB_GETBANDCOUNT, 0, 0));
    SendMessageW(rebar, RB_GETRECT, 0, (LPARAM)&r);
    printf("  a rebar (logical 10..390) whose first band, 150 wide, would be 300 (RBBS_USECHEVRON): RB_GETRECT 0 is %ld %ld %ld %ld\n", r.left, r.top, r.right, r.bottom);
    printf("    RB_HITTEST along x at y 12 (flags, band):");
    {
        UINT last_flags = 0xFFFF;
        int last_band = -9;
        for (int x = 0; x < 380; x++) {
            RBHITTESTINFO ht = {{x, 12}, 0, 0};
            SendMessageW(rebar, RB_HITTEST, 0, (LPARAM)&ht);
            if (ht.flags != last_flags || ht.iBand != last_band) {
                printf(" %d:%x,%d", x, ht.flags, ht.iBand);
                last_flags = ht.flags, last_band = ht.iBand;
            }
        }
        printf("\n");
    }
    SendMessageW(rebar, WM_USER + 43 /* RB_PUSHCHEVRON */, 0, 33);
    spin(100);
    {
        /* Its dark pixels on the screen, rows 4..22: where the chevron is drawn. */
        int dl, dr, ml, mr, width;
        UpdateWindow(rebar);
        client_spans(rebar, 4, 22, GetSysColor(COLOR_HIGHLIGHT), &dl, &dr, &ml, &mr, &width);
        printf("    its dark pixels on the screen: columns %d-%d of %d\n", dl, dr, width);
    }
    DestroyWindow(rebar);

    /* A status bar's size grip: WM_NCHITTEST along its last rows. */
    HWND status = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE | SBARS_SIZEGRIP, 0, 0, 0, 0, top, (HMENU)104, inst, 0);
    UpdateWindow(top);
    GetWindowRect(status, &wr);
    printf("  a status bar with SBARS_SIZEGRIP: on the screen %ld..%ld (%ld wide), %ld high\n", wr.left, wr.right, wr.right - wr.left, wr.bottom - wr.top);
    for (int dy = 1; dy <= wr.bottom - wr.top; dy = dy == 1 ? 12 : dy == 12 ? (int)(wr.bottom - wr.top) : 999) {
        printf("    WM_NCHITTEST along its row %ld from the bottom, by screen x from its left (x:code):", (long)dy);
        LRESULT last = -99;
        for (int x = 0; x < wr.right - wr.left; x++) {
            LRESULT hit = SendMessageW(status, WM_NCHITTEST, 0, MAKELPARAM(wr.left + x, wr.bottom - dy));
            if (hit != last) {
                printf(" %d:%d", x, (int)hit);
                last = hit;
            }
        }
        printf("\n");
        printf("    the top window's WM_NCHITTEST there (x:code):");
        last = -99;
        for (int x = 0; x < wr.right - wr.left; x++) {
            LRESULT hit = SendMessageW(top, WM_NCHITTEST, 0, MAKELPARAM(wr.left + x, wr.bottom - dy));
            if (hit != last) {
                printf(" %d:%d", x, (int)hit);
                last = hit;
            }
        }
        printf("\n");
    }
    {
        int dl, dr, ml, mr, width;
        GetClientRect(status, &r);
        client_spans(status, r.bottom - 6, r.bottom - 2, GetSysColor(COLOR_BTNSHADOW), &dl, &dr, &ml, &mr, &width);
        printf("    COLOR_BTNSHADOW pixels in its rows %ld..%ld: columns %d-%d of %d on the screen\n", r.bottom - 6, r.bottom - 2, ml, mr, width);
    }
    DestroyWindow(status);
    {
        /* The same in a frameless (not sizable) window. */
        HWND plain = CreateWindowExW(mirrored ? WS_EX_LAYOUTRTL : 0, L"MirrorLeft", L"MirrorPlain", WS_POPUP | WS_VISIBLE, 150, 150, 300, 200, 0, 0, inst, 0);
        status = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE | SBARS_SIZEGRIP, 0, 0, 0, 0, plain, (HMENU)104, inst, 0);
        UpdateWindow(plain);
        GetWindowRect(status, &wr);
        printf("  a status bar with SBARS_SIZEGRIP in a WS_POPUP window: on the screen %ld..%ld, %ld high; WM_NCHITTEST along its row 1 from the bottom (x:code):", wr.left, wr.right, wr.bottom - wr.top);
        LRESULT last = -99;
        for (int x = 0; x < wr.right - wr.left; x++) {
            LRESULT hit = SendMessageW(status, WM_NCHITTEST, 0, MAKELPARAM(wr.left + x, wr.bottom - 1));
            if (hit != last) {
                printf(" %d:%d", x, (int)hit);
                last = hit;
            }
        }
        printf("\n");
        DestroyWindow(plain);
    }

    /* A hover tooltip beside a tool (a static child at client 200,240,
     * 80 x 20), the pointer moved onto the tool's middle. */
    HWND tool = CreateWindowExW(0, L"STATIC", L"tool", WS_CHILD | WS_VISIBLE | SS_NOTIFY, 200, 240, 80, 20, top, (HMENU)105, inst, 0);
    HWND tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, L"", WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP, 0, 0, 0, 0, top, 0, inst, 0);
    {
        TOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = TTTOOLINFOW_V1_SIZE;
        ti.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
        ti.hwnd = top;
        ti.uId = (UINT_PTR)tool;
        ti.lpszText = (WCHAR *)L"A tip";
        SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&ti);
        UpdateWindow(top);
        GetWindowRect(tool, &wr);
        int cx = GetSystemMetrics(SM_CXSCREEN), cy = GetSystemMetrics(SM_CYSCREEN);
        POINT p = {(wr.left + wr.right) / 2, (wr.top + wr.bottom) / 2};
        if (self_drive) {
            INPUT in;
            memset(&in, 0, sizeof in);
            in.type = INPUT_MOUSE;
            for (int step = 0; step < 3; step++) {
                int x = p.x - 2 + step * 2;
                in.mi.dx = (x * 65536 + cx - 1) / cx;
                in.mi.dy = (p.y * 65536 + cy - 1) / cy;
                in.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
                SendInput(1, &in, sizeof in);
                spin(60);
            }
        }
        spin(2000);
        POINT cur;
        GetCursorPos(&cur);
        RECT tr;
        GetWindowRect(tip, &tr);
        printf("  a hover tooltip: the tool on the screen %ld..%ld, top %ld; the pointer at %ld,%ld; the tip visible %d at %ld..%ld, top %ld (from the pointer: %ld..%ld, %ld), LAYOUTRTL %d\n", wr.left, wr.right, wr.top,
               cur.x, cur.y, IsWindowVisible(tip) != 0, tr.left, tr.right, tr.top, tr.left - cur.x, tr.right - cur.x, tr.top - cur.y, (GetWindowLongW(tip, GWL_EXSTYLE) & WS_EX_LAYOUTRTL) != 0);
    }
    DestroyWindow(tip);
    DestroyWindow(tool);
    DestroyWindow(top);
}

static void leftover_checks(void) {
    leftover_text_a();
    fflush(stdout);
    leftover_image_lists();
    fflush(stdout);
    leftover_windows(0);
    leftover_windows(1);
    fflush(stdout);
}

int main(int argc, char **argv) {
    /* "self": the program clicks and types for itself (on Windows, where
     * no test script does). */
    self_drive = argc > 1 && strcmp(argv[1], "self") == 0;
    setvbuf(stdout, 0, _IONBF, 0);
    printf("pointer size %d\n", (int)sizeof(void *));
    printf("screen %d x %d\n", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    if (argc > 2 && strcmp(argv[2], "leftovers") == 0) {
        leftover_checks();
        printf("done\n");
        return 0;
    }
    DWORD *bits;
    HDC dc = dib(&bits);
    memory_dc_checks(dc, bits);
    text_checks(L"Arial", font(L"Arial", -16), 4);
    text_checks(L"System", (HFONT)GetStockObject(SYSTEM_FONT), 4);
    text_detail(L"Arial", font(L"Arial", -16));
    text_detail(L"System", (HFONT)GetStockObject(SYSTEM_FONT));
    blit_detail();
    blit_more();
    text_more(L"Arial", font(L"Arial", -16));
    text_more(L"System", (HFONT)GetStockObject(SYSTEM_FONT));
    window_checks(dc);
    uniscribe_checks();
    fflush(stdout);
    form_checks();
    process_layout_checks();
    dialog_checks();
    message_box_checks();
    fflush(stdout);
    controls_checks();
    fflush(stdout);
    frame_checks();
    fflush(stdout);
    sheet_checks();
    fflush(stdout);
    more_checks(0);
    more_checks(1);
    fflush(stdout);
    bar_checks(0);
    bar_checks(1);
    fflush(stdout);
    family_sheets();
    family_checks(0);
    family_checks(1);
    fflush(stdout);
    probes();
    leftover_checks();
    GdiFlush();
    char path[MAX_PATH];
    GetModuleFileNameA(0, path, MAX_PATH);
    char *slash = strrchr(path, '\\');
    strcpy(slash ? slash + 1 : path, "MIRROR.BMP");
    save(path, bits);
    printf("%d checks, %d failed\n", checks, failures);
    return failures;
}
