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
 * It saves MIRROR.BMP beside itself: the mirrored memory DC's drawing on
 * top, the window's client area copied below it.
 * Exit code: the number of failed checks; each prints a FAIL line.
 */
#include <windows.h>
#include <usp10.h>
#include <stdio.h>
#include <string.h>

#ifndef LAYOUT_BITMAPORIENTATIONPRESERVED
#define LAYOUT_BITMAPORIENTATIONPRESERVED 0x8
#endif
#ifndef SSA_LAYOUTRTL
#define SSA_LAYOUTRTL 0x20000000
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
    /* Logical [10, 10 + cx) is the device's [W - 10 - cx, W - 10). */
    int moved = same_moved(pa, pb, y, y + size.cy, (W - 10 - size.cx) - 10);
    printf("%ls: mirrored text is the unmirrored picture at the mirrored place: %d\n", face, moved);
    check(moved, "text at the mirrored place, not reflected");
    /* TA_RIGHT at W: its run ends at logical W, the device's left edge. */
    PatBlt(b, 0, 0, W, H, WHITENESS);
    SetTextAlign(b, TA_RIGHT);
    TextOutW(b, W, y, text, 5);
    SetTextAlign(b, TA_LEFT);
    moved = same_moved(pa, pb, y, y + size.cy, -10);
    printf("%ls TA_RIGHT at %d: at the device's left edge: %d\n", face, W, moved);
    check(moved, "TA_RIGHT on a mirrored DC");
    DeleteDC(a);
    DeleteDC(b);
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
    check((r[0] & 0xFFFFFF) == 0xFF0000 && (r[3] & 0xFFFFFF) == 0, "the flag keeps its orientation");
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
    int same = same_moved(pa, pb, 0, 40, 0);
    printf("ScriptStringOut on a mirrored DC draws the unmirrored picture: %d\n", same);
    check(same, "ScriptStringOut on a mirrored DC");
    ScriptStringFree(&sa);
    ScriptStringFree(&sb);
    DeleteDC(a);
    DeleteDC(b);
}

int main(void) {
    printf("pointer size %d\n", (int)sizeof(void *));
    DWORD *bits;
    HDC dc = dib(&bits);
    memory_dc_checks(dc, bits);
    text_checks(L"Arial", font(L"Arial", -16), 4);
    text_checks(L"System", (HFONT)GetStockObject(SYSTEM_FONT), 4);
    window_checks(dc);
    uniscribe_checks();
    GdiFlush();
    char path[MAX_PATH];
    GetModuleFileNameA(0, path, MAX_PATH);
    char *slash = strrchr(path, '\\');
    strcpy(slash ? slash + 1 : path, "MIRROR.BMP");
    save(path, bits);
    printf("%d checks, %d failed\n", checks, failures);
    return failures;
}
