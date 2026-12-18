/* What StretchBlt, StretchDIBits and BitBlt do with the pixels (#863):
 * which source pixels fall on each destination pixel when a picture
 * shrinks or grows, in each stretch mode, with extents of either sign;
 * what is painted of a source rectangle that lies partly outside its
 * bitmap; BitBlt with negative extents; on mirrored DCs too.
 *
 * Every source pixel has a colour of its own with one bit clear (bit i
 * of pixel i: BLACKONWHITE's AND of a group clears each member's bit) or
 * one bit set (WHITEONBLACK's OR), so a destination pixel names the
 * source pixels it was made of: "ab" is pixels 0 and 1 together, "."
 * a pixel left alone, "?" something else (its colour follows).
 *
 *   cl /nologo /W3 blt863.c gdi32.lib user32.lib
 *   blt863.exe > blt863.txt
 */
#include <stdio.h>
#include <string.h>
#include <windows.h>

#ifndef LAYOUT_RTL
#define LAYOUT_RTL 1
#endif
#ifndef LAYOUT_BITMAPORIENTATIONPRESERVED
#define LAYOUT_BITMAPORIENTATIONPRESERVED 8
#endif

#define W 64
#define H 48
#define UNTOUCHED 0x555555
#define SN 16 /* the source strips: 16 long */

static DWORD *bits;      /* the destination, W x H, top-down */
static HDC dc;
static DWORD *hbits, *vbits, *sqbits; /* 16 x 1, 1 x 16, 4 x 4 sources */
static HDC hsrc, vsrc, sqsrc;
static BITMAPINFO hbi, vbi;

static HDC section(int w, int h, DWORD **out, BITMAPINFO *info) {
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    HDC mem = CreateCompatibleDC(0);
    SelectObject(mem, CreateDIBSection(mem, &bi, DIB_RGB_COLORS, (void **)out, 0, 0));
    if (info)
        *info = bi;
    return mem;
}

/* The source pixels' colours: for AND (and to tell one pixel) all bits
 * but its own, for OR its own alone. */
static void colours(int or_mode) {
    for (int i = 0; i < SN; i++) {
        DWORD c = or_mode ? (1u << i) : (0xFFFFFF & ~(1u << i));
        hbits[i] = c;
        vbits[i] = c;
        sqbits[i] = c;
    }
    GdiFlush();
}

static void clear(void) {
    GdiFlush();
    for (int i = 0; i < W * H; i++)
        bits[i] = UNTOUCHED;
}

/* One destination pixel as the source pixels it is made of. */
static int token(char *out, DWORD c, int or_mode) {
    c &= 0xFFFFFF;
    if (c == UNTOUCHED)
        return sprintf(out, ".");
    DWORD members = or_mode ? c : (~c & 0xFFFFFF);
    if (members == 0 || members >> SN)
        return sprintf(out, "?%06lx", (unsigned long)c);
    int n = 0;
    for (int i = 0; i < SN; i++)
        if (members >> i & 1)
            out[n++] = (char)('a' + i);
    out[n] = 0;
    return n;
}

/* The painted pixels of row y (or column x): "at L tok tok ..." */
static const char *painted(int vertical, int line, int or_mode) {
    static char out[W * 20];
    int length = vertical ? H : W;
    int lo = length, hi = -1;
    GdiFlush();
    for (int i = 0; i < length; i++) {
        DWORD c = vertical ? bits[i * W + line] : bits[line * W + i];
        if ((c & 0xFFFFFF) != UNTOUCHED) {
            if (i < lo)
                lo = i;
            hi = i;
        }
    }
    if (hi < 0)
        return "nothing";
    int n = sprintf(out, "at %d", lo);
    for (int i = lo; i <= hi; i++) {
        out[n++] = ' ';
        n += token(out + n, vertical ? bits[i * W + line] : bits[line * W + i], or_mode);
    }
    return out;
}

static const char *mode_name(int mode) {
    return mode == 1 ? "BLACKONWHITE" : mode == 2 ? "WHITEONBLACK" : mode == 3 ? "COLORONCOLOR" : "HALFTONE";
}

/* StretchBlt (api 0) or StretchDIBits (api 1) along x or y: destination
 * (d, de), source (s, se). */
static void stretch(const char *what, int api, int vertical, int mode, int d, int de, int s, int se) {
    int or_mode = mode == 2;
    colours(or_mode);
    clear();
    SetStretchBltMode(dc, mode);
    int result;
    if (!vertical)
        result = api == 0 ? StretchBlt(dc, d, 3, de, 1, hsrc, s, 0, se, 1, SRCCOPY) : StretchDIBits(dc, d, 3, de, 1, s, 0, se, 1, hbits, &hbi, DIB_RGB_COLORS, SRCCOPY);
    else
        result = api == 0 ? StretchBlt(dc, 30, d, 1, de, vsrc, 0, s, 1, se, SRCCOPY) : StretchDIBits(dc, 30, d, 1, de, 0, s, 1, se, vbits, &vbi, DIB_RGB_COLORS, SRCCOPY);
    int layout = GetLayout(dc);
    int line = vertical ? ((layout & LAYOUT_RTL) ? W - 1 - 30 : 30) : 3;
    printf("%s %s %s %c %d,%d from %d,%d: %d, %s\n", what, api == 0 ? "StretchBlt" : "StretchDIBits", mode_name(mode), vertical ? 'y' : 'x', d, de, s, se, result, painted(vertical, line, or_mode));
}

int main(void) {
    OSVERSIONINFOEXW version;
    memset(&version, 0, sizeof version);
    version.dwOSVersionInfoSize = sizeof version;
    typedef LONG(WINAPI * RtlGetVersionFn)(OSVERSIONINFOEXW *);
    RtlGetVersionFn get = (RtlGetVersionFn)GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlGetVersion");
    if (get)
        get(&version);
    printf("blt863: Windows %lu.%lu.%lu, pointer size %d\n", version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber, (int)sizeof(void *));

    dc = section(W, H, &bits, 0);
    hsrc = section(SN, 1, &hbits, &hbi);
    vsrc = section(1, SN, &vbits, &vbi);
    sqsrc = section(4, 4, &sqbits, 0);

    /* 1. Shrinking and growing inside the bitmap: n source pixels (from
     * 2) to m (at 10), each mode. */
    printf("[scale] n source pixels from 2 to m at 10\n");
    for (int mode = 1; mode <= 3; mode++)
        for (int n = 1; n <= 12; n++)
            for (int m = 1; m <= 16; m++) {
                if (mode != 1 && m >= n && !(m == n || m == n + 1 || m == 2 * n))
                    continue; /* growing: one mode says it all */
                stretch("scale", 0, 0, mode, 10, m, 2, n);
            }
    /* Another place: does the grouping depend on where it starts? */
    printf("[scale-at] the same from 3 at 11, and from 0 at 0\n");
    for (int n = 2; n <= 9; n++)
        for (int m = 1; m <= 11; m++) {
            stretch("scale-at", 0, 0, 1, 11, m, 3, n);
            stretch("scale-at", 0, 0, 1, 0, m, 0, n);
        }
    /* Signs. */
    printf("[signs] negative extents\n");
    for (int n = 1; n <= 8; n++)
        for (int m = 1; m <= 10; m++) {
            stretch("signs", 0, 0, 1, 30, -m, 2, n);
            stretch("signs", 0, 0, 1, 10, m, 12, -n);
            stretch("signs", 0, 0, 1, 30, -m, 12, -n);
        }
    /* Along y. */
    printf("[y] along y\n");
    for (int n = 1; n <= 8; n++)
        for (int m = 1; m <= 10; m++) {
            stretch("y", 0, 1, 1, 10, m, 2, n);
            if (m != n)
                stretch("y", 0, 1, 1, 30, -m, 2, n);
        }
    /* HALFTONE: raw colours of a few. */
    printf("[halftone]\n");
    {
        static const DWORD plain[8] = {0xFF0000, 0x00FF00, 0x0000FF, 0x000000, 0x00FFFF, 0xFF00FF, 0xFFFF00, 0x808080};
        static const int cases[][2] = {{2, 1}, {4, 2}, {4, 1}, {3, 2}, {8, 3}, {2, 4}, {3, 5}, {4, 4}};
        for (int i = 0; i < 8; i++) {
            colours(0);
            for (int k = 0; k < SN; k++)
                hbits[k] = plain[k % 8];
            clear();
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, 0);
            int result = StretchBlt(dc, 10, 3, cases[i][1], 1, hsrc, 0, 0, cases[i][0], 1, SRCCOPY);
            GdiFlush();
            printf("halftone %d (RGBKCMY?) to %d: %d,", cases[i][0], cases[i][1], result);
            for (int x = 10; x < 10 + cases[i][1]; x++)
                printf(" %06lx", (unsigned long)(bits[3 * W + x] & 0xFFFFFF));
            printf("\n");
        }
    }
    /* Both axes at once: a 4 x 4 block (pixel (x, y) is letter 4y + x). */
    printf("[2d] a 4 x 4 block (pixel x,y is letter 4y+x)\n");
    {
        static const int sizes[][2] = {{2, 2}, {2, 4}, {4, 2}, {3, 3}, {1, 1}, {2, 3}, {8, 2}, {-2, 2}, {2, -2}};
        for (int mode = 1; mode <= 3; mode++)
            for (int i = 0; i < 9; i++) {
                colours(mode == 2);
                clear();
                SetStretchBltMode(dc, mode);
                int w = sizes[i][0], h = sizes[i][1];
                StretchBlt(dc, w < 0 ? 20 : 10, h < 0 ? 20 : 10, w, h, sqsrc, 0, 0, 4, 4, SRCCOPY);
                printf("2d %s to %d x %d:", mode_name(mode), w, h);
                for (int y = 8; y < 24; y++) {
                    const char *row = painted(0, y, mode == 2);
                    if (strcmp(row, "nothing"))
                        printf(" row %d %s;", y, row);
                }
                printf("\n");
            }
    }
    /* 2. The source rectangle partly (or wholly) outside its bitmap of
     * 16: unmirrored, mirrored, mirrored and orientation-preserved. */
    static const int extents[] = {-12, -8, -6, -4, -3, -1, 1, 3, 4, 6, 8, 12};
    for (int layout = 0; layout < 3; layout++) {
        const char *name = layout == 0 ? "clip" : layout == 1 ? "clip-mirrored" : "clip-preserved";
        SetLayout(dc, layout == 0 ? 0 : layout == 1 ? LAYOUT_RTL : LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED);
        printf("[%s]\n", name);
        for (int e = 0; e < 12; e++) {
            int se = extents[e];
            int n = se < 0 ? -se : se;
            int factors[8], count = 0;
            factors[count++] = se;
            factors[count++] = -se;
            factors[count++] = 2 * se;
            factors[count++] = -2 * se;
            if (n % 2 == 0) {
                factors[count++] = se / 2;
                factors[count++] = -se / 2;
            }
            factors[count++] = 5;
            factors[count++] = -5;
            for (int s = -6; s <= 22; s++) {
                /* (Only those that touch an edge of the bitmap.) */
                int lo = se < 0 ? s + se : s, hi = se < 0 ? s + 1 : s + se;
                if (lo >= 0 && hi <= SN - 1 && !(layout == 0 && s == 4))
                    continue;
                if (layout != 0 && (s % 2) && s != -1 && s != 15 && s != 17)
                    continue;
                for (int f = 0; f < count; f++) {
                    int de = factors[f];
                    int d = de < 0 ? 40 : 10;
                    stretch(name, 0, 0, 3, d, de, s, se);
                    if (layout == 0 && (de == se / 2 || de == -se / 2 || de == 5 || de == -5) && n > 1)
                        stretch(name, 0, 0, 1, d, de, s, se);
                }
            }
        }
        /* Along y, fewer. */
        for (int e = 0; e < 12; e++) {
            int se = extents[e];
            for (int s = -5; s <= 21; s += 2) {
                int lo = se < 0 ? s + se : s, hi = se < 0 ? s + 1 : s + se;
                if (lo >= 0 && hi <= SN - 1)
                    continue;
                stretch(name, 0, 1, 3, 10, se < 0 ? -2 * se : 2 * se, s, se);
                stretch(name, 0, 1, 3, 40, se < 0 ? 2 * se : -2 * se, s, se);
                stretch(name, 0, 1, 3, 10, se, s, se);
            }
        }
        /* StretchDIBits, a few of each. */
        for (int e = 0; e < 12; e++) {
            int se = extents[e];
            for (int s = -5; s <= 21; s += 3) {
                int lo = se < 0 ? s + se : s, hi = se < 0 ? s + 1 : s + se;
                if (lo >= 0 && hi <= SN - 1)
                    continue;
                stretch(name, 1, 0, 3, 10, se < 0 ? -2 * se : 2 * se, s, se);
                stretch(name, 1, 0, 3, 40, se < 0 ? 2 * se : -2 * se, s, se);
                stretch(name, 1, 0, 3, 10, se, s, se);
            }
        }
        /* Shrinking on this layout. */
        for (int n = 2; n <= 8; n++)
            for (int m = 1; m < n; m++) {
                stretch(name, 0, 0, 1, 10, m, 2, n);
                stretch(name, 0, 0, 1, 30, -m, 2, n);
                stretch(name, 0, 0, 1, 10, m, 12, -n);
            }
    }
    SetLayout(dc, 0);
    /* StretchDIBits' modes. */
    printf("[dib] StretchDIBits shrinking and growing\n");
    for (int mode = 1; mode <= 3; mode++)
        for (int n = 1; n <= 8; n++)
            for (int m = 1; m <= 10; m++) {
                if (mode != 1 && m >= n)
                    continue;
                stretch("dib", 1, 0, mode, 10, m, 2, n);
                if (mode == 1 && m != n) {
                    stretch("dib", 1, 0, mode, 30, -m, 2, n);
                    stretch("dib", 1, 0, mode, 10, m, 12, -n);
                }
            }
    /* 3. BitBlt with negative extents. */
    printf("[bitblt] BitBlt(dc, x, y, w, h, src, sx, 0): the row or column painted\n");
    for (int layout = 0; layout < 3; layout++) {
        const char *name = layout == 0 ? "unmirrored" : layout == 1 ? "mirrored" : "mirrored, preserved";
        SetLayout(dc, layout == 0 ? 0 : layout == 1 ? LAYOUT_RTL : LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED);
        static const int cases[][3] = {{18, -8, 0}, {18, -8, 2}, {18, -1, 0}, {18, -2, 0}, {18, -2, 5}, {18, -16, 0}, {18, -20, 0}, {18, 8, 0}, {18, 0, 0}, {0, -4, 0}, {63, -4, 0}, {18, -8, 12}, {18, -8, -2}};
        for (int i = 0; i < 13; i++) {
            const int *c = cases[i];
            colours(0);
            clear();
            int result = BitBlt(dc, c[0], 3, c[1], 1, hsrc, c[2], 0, SRCCOPY);
            printf("bitblt %s x %d,%d from %d: %d, %s\n", name, c[0], c[1], c[2], result, painted(0, 3, 0));
            clear();
            result = BitBlt(dc, 30, c[0], 1, c[1], vsrc, 0, c[2], SRCCOPY);
            printf("bitblt %s y %d,%d from %d: %d, %s\n", name, c[0], c[1], c[2], result, painted(1, layout == 0 ? 30 : W - 1 - 30, 0));
            clear();
            result = BitBlt(dc, c[0], 20, c[1], -2, hsrc, c[2], 0, SRCCOPY);
            printf("bitblt %s x %d,%d from %d, height -2 at 20: %d,", name, c[0], c[1], c[2], result);
            for (int y = 16; y < 24; y++) {
                const char *row = painted(0, y, 0);
                if (strcmp(row, "nothing"))
                    printf(" row %d %s;", y, row);
            }
            printf("\n");
            /* PatBlt beside it. */
            clear();
            PatBlt(dc, c[0], 3, c[1], 1, BLACKNESS);
            GdiFlush();
            int lo = W, hi = -1;
            for (int x = 0; x < W; x++)
                if ((bits[3 * W + x] & 0xFFFFFF) != UNTOUCHED) {
                    if (x < lo)
                        lo = x;
                    hi = x;
                }
            printf("patblt %s x %d,%d: %d..%d\n", name, c[0], c[1], lo, hi + 1);
        }
        /* From a mirrored source. */
        SetLayout(hsrc, LAYOUT_RTL);
        for (int i = 0; i < 13; i++) {
            const int *c = cases[i];
            colours(0);
            clear();
            int result = BitBlt(dc, c[0], 3, c[1], 1, hsrc, c[2], 0, SRCCOPY);
            printf("bitblt %s x %d,%d from a mirrored source's %d: %d, %s\n", name, c[0], c[1], c[2], result, painted(0, 3, 0));
        }
        SetLayout(hsrc, 0);
    }
    SetLayout(dc, 0);
    printf("done\n");
    return 0;
}
