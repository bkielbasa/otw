/* ext1405.c: what the text-extent calls answer for an empty string (#1405).
 *
 *     cl /nologo /W3 /MT ext1405.c gdi32.lib user32.lib usp10.lib
 *     ext1405.exe > ext1405.txt
 *
 * In each of FONTS (Arial -16, MS Sans Serif -13, the stock SYSTEM_FONT and
 * DEFAULT_GUI_FONT) and each of two MODES (MM_TEXT, and MM_ANISOTROPIC with
 * the window 1 by 1 and the viewport 2 by 3), for the text "" (count 0, the
 * string pointer valid: "" , or NULL: "NULL") and, as a reference, "Hi":
 *
 *   FONT MODE CALL TEXT: ret R err E cx CX cy CY [fit F dx D]
 *
 * The SIZE is preset to 7777 by 7777, the last error to 0x1234, fit to 77
 * and the first alpDx to 7777, so "unchanged" shows. A NULL SIZE is tried
 * under __try (a fault prints "fault"). The line "FONT MODE tm H" is
 * the font's TEXTMETRIC height.
 */
#include <windows.h>
#include <usp10.h>
#include <stdio.h>
#include <string.h>

#define SENT 7777
static HDC dc;

static void out(const char *font, const char *mode, const char *call, const char *text, DWORD ret, DWORD err, SIZE *sz, int *fit, int *dx) {
    printf("%s %s %s %s: ret %lu err 0x%lx cx %ld cy %ld", font, mode, call, text, ret, err, sz->cx, sz->cy);
    if (fit) printf(" fit %d dx %d", *fit, *dx);
    printf("\n");
}

static void run(const char *font, const char *mode, const char *label, const void *w, const void *a, int n) {
    SIZE sz;
    int fit, dx[4];
    BOOL r;
    char name[96];
    DWORD err;
#define PRE do { sz.cx = sz.cy = SENT; fit = 77; dx[0] = SENT; SetLastError(0x1234); } while (0)
#define POST(call, ret) do { err = GetLastError(); out(font, mode, call, label, (DWORD)(ret), err, &sz, NULL, NULL); } while (0)
#define POSTX(call, ret) do { err = GetLastError(); out(font, mode, call, label, (DWORD)(ret), err, &sz, &fit, dx); } while (0)
    PRE; r = GetTextExtentPoint32W(dc, w, n, &sz); POST("GetTextExtentPoint32W", r);
    PRE; r = GetTextExtentPoint32A(dc, a, n, &sz); POST("GetTextExtentPoint32A", r);
    PRE; r = GetTextExtentPointW(dc, w, n, &sz); POST("GetTextExtentPointW", r);
    PRE; r = GetTextExtentPointA(dc, a, n, &sz); POST("GetTextExtentPointA", r);
    {
        int maxes[2] = {0, 100}, k;
        for (k = 0; k < 2; k++) {
            sprintf(name, "GetTextExtentExPointW(max %d,fit,dx)", maxes[k]);
            PRE; r = GetTextExtentExPointW(dc, w, n, maxes[k], &fit, dx, &sz); POSTX(name, r);
            sprintf(name, "GetTextExtentExPointW(max %d,nofit,nodx)", maxes[k]);
            PRE; r = GetTextExtentExPointW(dc, w, n, maxes[k], NULL, NULL, &sz); POST(name, r);
            sprintf(name, "GetTextExtentExPointA(max %d,fit,dx)", maxes[k]);
            PRE; r = GetTextExtentExPointA(dc, a, n, maxes[k], &fit, dx, &sz); POSTX(name, r);
            sprintf(name, "GetTextExtentExPointA(max %d,nofit,nodx)", maxes[k]);
            PRE; r = GetTextExtentExPointA(dc, a, n, maxes[k], NULL, NULL, &sz); POST(name, r);
        }
    }
    {
        WORD g[2] = {0, 0};
        PRE; r = GetTextExtentPointI(dc, n ? g : g, 0 * n, &sz); POST("GetTextExtentPointI(0 glyphs)", r);
        PRE; r = GetTextExtentPointI(dc, NULL, 0, &sz); POST("GetTextExtentPointI(NULL,0)", r);
        PRE; r = GetTextExtentExPointI(dc, g, 0, 0, &fit, dx, &sz); POSTX("GetTextExtentExPointI(0 glyphs,max 0,fit,dx)", r);
        PRE; r = GetTextExtentExPointI(dc, g, 0, 100, &fit, dx, &sz); POSTX("GetTextExtentExPointI(0 glyphs,max 100,fit,dx)", r);
        PRE; r = GetTextExtentExPointI(dc, NULL, 0, 100, NULL, NULL, &sz); POST("GetTextExtentExPointI(NULL,max 100,nofit)", r);
    }
    {
        DWORD t;
        SetLastError(0x1234);
        t = GetTabbedTextExtentW(dc, w, n, 0, NULL);
        err = GetLastError();
        printf("%s %s GetTabbedTextExtentW %s: ret 0x%lx err 0x%lx cx %lu cy %lu\n", font, mode, label, t, err, t & 0xffff, t >> 16);
        SetLastError(0x1234);
        t = GetTabbedTextExtentA(dc, a, n, 0, NULL);
        err = GetLastError();
        printf("%s %s GetTabbedTextExtentA %s: ret 0x%lx err 0x%lx cx %lu cy %lu\n", font, mode, label, t, err, t & 0xffff, t >> 16);
    }
    {
        int flags[2] = {0, DT_SINGLELINE}, k, cnt;
        for (k = 0; k < 2; k++) {
            for (cnt = 0; cnt < 2; cnt++) {
                if (cnt && !w) continue;
                RECT rc = {0, 0, 100, 100};
                int h;
                int c = cnt ? -1 : n;
                SetLastError(0x1234);
                h = DrawTextW(dc, w, c, &rc, DT_CALCRECT | flags[k]);
                err = GetLastError();
                printf("%s %s DrawTextW(count %d,%s) %s: ret %d err 0x%lx rect %ld %ld %ld %ld\n", font, mode, c, k ? "SINGLELINE" : "multi", label, h, err, rc.left, rc.top, rc.right, rc.bottom);
            }
        }
        {
            RECT rc = {0, 0, 100, 100};
            int h;
            SetLastError(0x1234);
            h = DrawTextA(dc, a, n, &rc, DT_CALCRECT);
            err = GetLastError();
            printf("%s %s DrawTextA(count %d,multi) %s: ret %d err 0x%lx rect %ld %ld %ld %ld\n", font, mode, n, label, h, err, rc.left, rc.top, rc.right, rc.bottom);
        }
    }
    {
        SCRIPT_STRING_ANALYSIS ssa = NULL;
        HRESULT hr;
        hr = ScriptStringAnalyse(dc, w ? w : L"", n, n * 3 / 2 + 16, -1, SSA_GLYPHS | SSA_FALLBACK, 0, NULL, NULL, NULL, NULL, NULL, &ssa);
        if (hr == 0 && ssa) {
            const SIZE *p = ScriptString_pSize(ssa);
            printf("%s %s ScriptStringAnalyse %s: hr 0x%lx size %ld %ld\n", font, mode, label, (unsigned long)hr, p ? p->cx : -1, p ? p->cy : -1);
            ScriptStringFree(&ssa);
        } else {
            printf("%s %s ScriptStringAnalyse %s: hr 0x%lx\n", font, mode, label, (unsigned long)hr);
        }
    }
}

static void nullsize(const char *font, const char *mode) {
    BOOL r = 77;
    DWORD err;
    __try {
        SetLastError(0x1234);
        r = GetTextExtentPoint32W(dc, L"", 0, NULL);
        err = GetLastError();
        printf("%s %s GetTextExtentPoint32W(NULL size) \"\": ret %d err 0x%lx\n", font, mode, r, err);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("%s %s GetTextExtentPoint32W(NULL size) \"\": fault\n", font, mode);
    }
    __try {
        SetLastError(0x1234);
        r = GetTextExtentPoint32W(dc, L"Hi", 2, NULL);
        err = GetLastError();
        printf("%s %s GetTextExtentPoint32W(NULL size) \"Hi\": ret %d err 0x%lx\n", font, mode, r, err);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("%s %s GetTextExtentPoint32W(NULL size) \"Hi\": fault\n", font, mode);
    }
}

/* Round scale1436 (#1436): a raster font's line height on a scaled DC.
 *
 *   scale FONT VXxVY/WXxWY: tm H A D EL X CX CY dt0 R B dtX R B tab0 H tabX H
 *
 * tmHeight, tmAscent, tmDescent, tmExternalLeading, GetTextExtentPoint32W
 * of "X", DrawTextW DT_SINGLELINE|DT_CALCRECT of "" and "X" (the returned
 * height and the rectangle's bottom) and GetTabbedTextExtentW's height of
 * "" and "X", in MM_ANISOTROPIC with the viewport VX by VY and the window
 * WX by WX for six fonts: MS Sans Serif -13,
 * the stock SYSTEM_FONT, the System font as CreateFont(16) and (16, 7),
 * DEFAULT_GUI_FONT and Arial -16.
 */
static void scale1436(void) {
    struct { const char *name; HFONT f; } fonts[6];
    static const int views[][2] = {{2,3},{3,2},{3,4},{4,3},{1,2},{2,1},{5,7}};
    int i, v, w;
    fonts[0].name = "mssans13"; fonts[0].f = CreateFontW(-13, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, 0, 0, DEFAULT_QUALITY, 0, L"MS Sans Serif");
    fonts[1].name = "systemstock"; fonts[1].f = GetStockObject(SYSTEM_FONT);
    fonts[2].name = "system16"; fonts[2].f = CreateFontW(16, 0, 0, 0, 700, 0, 0, 0, DEFAULT_CHARSET, 0, 0, DEFAULT_QUALITY, 0, L"System");
    fonts[3].name = "system16w7"; fonts[3].f = CreateFontW(16, 7, 0, 0, 700, 0, 0, 0, DEFAULT_CHARSET, 0, 0, DEFAULT_QUALITY, 0, L"System");
    fonts[4].name = "guifont"; fonts[4].f = GetStockObject(DEFAULT_GUI_FONT);
    fonts[5].name = "arial16"; fonts[5].f = CreateFontW(-16, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, 0, 0, DEFAULT_QUALITY, 0, L"Arial");
    for (i = 0; i < 6; i++) {
        for (w = 1; w <= 3; w++) {
            for (v = 0; v < 7; v++) {
                TEXTMETRICW tm;
                SIZE x;
                RECT r0, r1;
                int d0, d1;
                DWORD t0, t1;
                SelectObject(dc, fonts[i].f);
                SetMapMode(dc, MM_ANISOTROPIC);
                SetWindowExtEx(dc, w, w, NULL);
                SetViewportExtEx(dc, views[v][0], views[v][1], NULL);
                GetTextMetricsW(dc, &tm);
                x.cx = x.cy = 0;
                GetTextExtentPoint32W(dc, L"X", 1, &x);
                SetRect(&r0, 0, 0, 100, 100); d0 = DrawTextW(dc, L"", 0, &r0, DT_SINGLELINE | DT_CALCRECT);
                SetRect(&r1, 0, 0, 100, 100); d1 = DrawTextW(dc, L"X", 1, &r1, DT_SINGLELINE | DT_CALCRECT);
                t0 = GetTabbedTextExtentW(dc, L"", 0, 0, NULL);
                t1 = GetTabbedTextExtentW(dc, L"X", 1, 0, NULL);
                printf("scale %s %dx%d/%dx%d: tm %ld %ld %ld %ld X %ld %ld dt0 %d %ld dtX %d %ld tab0 %lu tabX %lu\n", fonts[i].name, views[v][0], views[v][1], w, w,
                       tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmExternalLeading, x.cx, x.cy, d0, r0.bottom, d1, r1.bottom, (t0 >> 16) & 0xFFFF, (t1 >> 16) & 0xFFFF);
            }
        }
    }
}

int main(void) {
    struct { const char *name; HFONT f; } fonts[4];
    int i, m;
    setvbuf(stdout, NULL, _IONBF, 0);
    dc = CreateCompatibleDC(NULL);
    fonts[0].name = "arial"; fonts[0].f = CreateFontW(-16, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, 0, 0, DEFAULT_QUALITY, 0, L"Arial");
    fonts[1].name = "mssans"; fonts[1].f = CreateFontW(-13, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, 0, 0, DEFAULT_QUALITY, 0, L"MS Sans Serif");
    fonts[2].name = "system"; fonts[2].f = GetStockObject(SYSTEM_FONT);
    fonts[3].name = "guifont"; fonts[3].f = GetStockObject(DEFAULT_GUI_FONT);
    for (i = 0; i < 4; i++) {
        for (m = 0; m < 2; m++) {
            const char *mode = m ? "aniso2x3" : "text";
            TEXTMETRICW tm;
            SelectObject(dc, fonts[i].f);
            SetMapMode(dc, m ? MM_ANISOTROPIC : MM_TEXT);
            if (m) {
                SetWindowExtEx(dc, 1, 1, NULL);
                SetViewportExtEx(dc, 2, 3, NULL);
            }
            GetTextMetricsW(dc, &tm);
            printf("%s %s tm H %ld ascent %ld\n", fonts[i].name, mode, tm.tmHeight, tm.tmAscent);
            run(fonts[i].name, mode, "\"\"", L"", "", 0);
            run(fonts[i].name, mode, "NULL", NULL, NULL, 0);
            run(fonts[i].name, mode, "\"Hi\"", L"Hi", "Hi", 2);
            nullsize(fonts[i].name, mode);
        }
    }
    scale1436();
    return 0;
}
