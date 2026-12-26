/* ctl2304.h: what the probes of #2304 (tab2304.c) and #2305 (tv2305.c)
   add to ctl2222.h: a control's picture pixel by pixel, each pixel its
   colour class's letter (ctl2222.h's cp_letters: U magenta, the pixel
   was not painted; r g b the image lists' colours; c the custom colour;
   W T H F S D G L k the system colours; x any other), and controls made
   and dropped without using up ctl2222.h's tables of names and watched
   windows. */
#ifndef CTL2304_H
#define CTL2304_H

/* Paint the control into a DIB (WM_ERASEBKGND, WM_PRINTCLIENT, as
   cp_paint) and print the rows y0..y1 of the columns x0..x1, cut at the
   client area. The parent's lines of the paint (custom draw, owner
   draw, WM_CTLCOLOR*, display info) come first. */
static void cg_grid(HWND h, const char *tag, int x0, int y0, int x1, int y1) {
    RECT cr;
    BITMAPINFO bi;
    DWORD *bits = 0;
    HDC dc;
    HBITMAP bm;
    HGDIOBJ old;
    int w, hh, i, x, y;
    char line[700];
    cp_flush();
    GetClientRect(h, &cr);
    w = cr.right;
    hh = cr.bottom;
    if (x0 < 0) x0 = 0;
    if (y0 < 0) y0 = 0;
    if (x1 > w) x1 = w;
    if (y1 > hh) y1 = hh;
    if (x1 - x0 > 690) x1 = x0 + 690;
    printf("  grid %s %s %d %d %d %d:\n", cp_hname(h), tag, x0, y0, x1, y1);
    if (w <= 0 || hh <= 0) return;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -hh;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    dc = CreateCompatibleDC(NULL);
    bm = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    old = SelectObject(dc, bm);
    for (i = 0; i < w * hh; i++) bits[i] = 0x00FF00FF;
    GdiFlush();
    cp_draw_log = 1;
    SendMessageA(h, WM_ERASEBKGND, (WPARAM)dc, 0);
    SendMessageA(h, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    cp_draw_log = 0;
    GdiFlush();
    for (y = y0; y < y1; y++) {
        for (x = x0; x < x1; x++) {
            DWORD p = bits[y * w + x];
            line[x - x0] = cp_letters[cp_class(RGB((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff))];
        }
        line[x1 - x0] = 0;
        printf("    %3d |%s|\n", y, line);
    }
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
}

/* Where the names and the watched windows stood, to drop a section's. */
static int cg_names, cg_watches;

static void cg_mark(void) {
    cg_names = cp_name_count;
    cg_watches = cp_watch_count;
}

/* Destroy a control made since cg_mark and forget its names. */
static void cg_drop(HWND h) {
    DestroyWindow(h);
    cp_flush();
    cp_name_count = cg_names;
    cp_watch_count = cg_watches;
}

/* A control of the parent, named and watched, without cp_create's line. */
static HWND cg_create(const char *name, DWORD ex, const char *cls, DWORD style, int x, int y, int w, int h, int id) {
    HWND c = CreateWindowExA(ex, cls, "", style, x, y, w, h, cp_parent, (HMENU)(INT_PTR)id, GetModuleHandleA(NULL), NULL);
    if (c) cp_watch(c, name);
    return c;
}
#endif
