/* The metric mapping modes' extents and arithmetic (#1454): what
 * GetWindowExtEx and GetViewportExtEx answer after SetMapMode for
 * MM_LOMETRIC, MM_HIMETRIC, MM_LOENGLISH, MM_HIENGLISH and MM_TWIPS, and
 * how LPtoDP and DPtoLP round there.
 *
 *     cl /nologo /W3 /MT ext1454.c gdi32.lib user32.lib
 *
 * For three DCs (`screen`: GetDC(NULL); `mem`: CreateCompatibleDC(NULL);
 * `bmp`: that with a 100 x 100 compatible bitmap selected):
 *
 *   caps DC HORZSIZE VERTSIZE HORZRES VERTRES LOGPIXELSX LOGPIXELSY
 *        DESKTOPHORZRES DESKTOPVERTRES ASPECTX ASPECTY ASPECTXY
 *   ext DC MODE: window CX CY viewport CX CY org X Y vorg X Y
 *   lp2dp DC MODE: V>X,Y ...      (LPtoDP of (V, V) for a ladder of V)
 *   dp2lp DC MODE: V>X,Y ...      (DPtoLP of (V, V))
 *   sweep DC MODE lp2dp|dp2lp FROM..TO: X/Y X/Y ...  (each V from FROM to TO)
 *   then: MODE after MODE (SetMapMode back and forth; ISOTROPIC and
 *   ANISOTROPIC after a metric mode, a metric mode after SetWindowExtEx on
 *   an ISOTROPIC one, SetWindowExtEx/SetViewportExtEx in a metric mode).
 */
#include <windows.h>
#include <stdio.h>

static const char *mode_name(int m) {
    switch (m) {
    case MM_TEXT: return "TEXT";
    case MM_LOMETRIC: return "LOMETRIC";
    case MM_HIMETRIC: return "HIMETRIC";
    case MM_LOENGLISH: return "LOENGLISH";
    case MM_HIENGLISH: return "HIENGLISH";
    case MM_TWIPS: return "TWIPS";
    case MM_ISOTROPIC: return "ISOTROPIC";
    case MM_ANISOTROPIC: return "ANISOTROPIC";
    }
    return "?";
}

static void ext(const char *dc, const char *label, HDC hdc) {
    SIZE w, v;
    POINT wo, vo;
    GetWindowExtEx(hdc, &w);
    GetViewportExtEx(hdc, &v);
    GetWindowOrgEx(hdc, &wo);
    GetViewportOrgEx(hdc, &vo);
    printf("ext %s %s: window %ld %ld viewport %ld %ld org %ld %ld vorg %ld %ld mode %s\n", dc, label, w.cx, w.cy,
           v.cx, v.cy, wo.x, wo.y, vo.x, vo.y, mode_name(GetMapMode(hdc)));
}

static const int ladder[] = {1, 2, 3, 5, 10, 13, 100, 127, 254, 255, 1000, 1024, 2540, 2709, 10000, 27093,
                             32767, 65536, 100000, 1000000, -1, -2, -3, -10, -100, -127, -254, -1000, -2540,
                             -10000, -32767, -100000};
#define NLADDER (sizeof ladder / sizeof ladder[0])

static void points(const char *dc, int mode, HDC hdc) {
    int i;
    printf("lp2dp %s %s:", dc, mode_name(mode));
    for (i = 0; i < (int)NLADDER; i++) {
        POINT p = {ladder[i], ladder[i]};
        BOOL ok = LPtoDP(hdc, &p, 1);
        printf(" %d>%ld,%ld%s", ladder[i], p.x, p.y, ok ? "" : "!");
    }
    printf("\n");
    printf("dp2lp %s %s:", dc, mode_name(mode));
    for (i = 0; i < (int)NLADDER; i++) {
        POINT p = {ladder[i], ladder[i]};
        BOOL ok = DPtoLP(hdc, &p, 1);
        printf(" %d>%ld,%ld%s", ladder[i], p.x, p.y, ok ? "" : "!");
    }
    printf("\n");
}

static void sweep(const char *dc, int mode, HDC hdc, int from, int to) {
    int v, dir;
    for (dir = 0; dir < 2; dir++) {
        printf("sweep %s %s %s %d..%d:", dc, mode_name(mode), dir ? "dp2lp" : "lp2dp", from, to);
        for (v = from; v <= to; v++) {
            POINT p = {v, v};
            if (dir) DPtoLP(hdc, &p, 1); else LPtoDP(hdc, &p, 1);
            printf(" %ld/%ld", p.x, p.y);
        }
        printf("\n");
    }
}

static const int metric[] = {MM_LOMETRIC, MM_HIMETRIC, MM_LOENGLISH, MM_HIENGLISH, MM_TWIPS};

static void one(const char *dc, HDC hdc, int full) {
    int i;
    char label[64];
    printf("caps %s %d %d %d %d %d %d %d %d %d %d %d\n", dc, GetDeviceCaps(hdc, HORZSIZE),
           GetDeviceCaps(hdc, VERTSIZE), GetDeviceCaps(hdc, HORZRES), GetDeviceCaps(hdc, VERTRES),
           GetDeviceCaps(hdc, LOGPIXELSX), GetDeviceCaps(hdc, LOGPIXELSY), GetDeviceCaps(hdc, DESKTOPHORZRES),
           GetDeviceCaps(hdc, DESKTOPVERTRES), GetDeviceCaps(hdc, ASPECTX), GetDeviceCaps(hdc, ASPECTY),
           GetDeviceCaps(hdc, ASPECTXY));
    ext(dc, "TEXT", hdc);
    for (i = 0; i < 5; i++) {
        SetMapMode(hdc, metric[i]);
        ext(dc, mode_name(metric[i]), hdc);
        points(dc, metric[i], hdc);
        if (full) {
            sweep(dc, metric[i], hdc, -40, 400);
        }
    }
    /* Back and forth. */
    SetMapMode(hdc, MM_LOMETRIC);
    SetMapMode(hdc, MM_TEXT);
    ext(dc, "TEXT-after-LOMETRIC", hdc);
    SetMapMode(hdc, MM_LOMETRIC);
    SetMapMode(hdc, MM_ISOTROPIC);
    ext(dc, "ISOTROPIC-after-LOMETRIC", hdc);
    points(dc, MM_ISOTROPIC, hdc);
    SetMapMode(hdc, MM_TWIPS);
    SetMapMode(hdc, MM_ISOTROPIC);
    ext(dc, "ISOTROPIC-after-TWIPS", hdc);
    SetMapMode(hdc, MM_TEXT);
    SetMapMode(hdc, MM_ISOTROPIC);
    ext(dc, "ISOTROPIC-after-TEXT", hdc);
    SetMapMode(hdc, MM_HIENGLISH);
    SetMapMode(hdc, MM_ANISOTROPIC);
    ext(dc, "ANISOTROPIC-after-HIENGLISH", hdc);
    SetMapMode(hdc, MM_TEXT);
    SetMapMode(hdc, MM_ANISOTROPIC);
    ext(dc, "ANISOTROPIC-after-TEXT", hdc);
    SetMapMode(hdc, MM_ISOTROPIC);
    SetWindowExtEx(hdc, 100, 100, NULL);
    SetViewportExtEx(hdc, 50, 30, NULL);
    ext(dc, "ISOTROPIC-100-to-50x30", hdc);
    SetMapMode(hdc, MM_ISOTROPIC);
    ext(dc, "ISOTROPIC-again", hdc);
    SetMapMode(hdc, MM_LOMETRIC);
    ext(dc, "LOMETRIC-after-ISOTROPIC", hdc);
    printf("set %s LOMETRIC: windowext %d viewportext %d\n", dc, SetWindowExtEx(hdc, 10, 10, NULL),
           SetViewportExtEx(hdc, 10, 10, NULL));
    ext(dc, "LOMETRIC-after-set", hdc);
    SetViewportOrgEx(hdc, 7, 9, NULL);
    SetWindowOrgEx(hdc, 3, 5, NULL);
    SetMapMode(hdc, MM_TWIPS);
    ext(dc, "TWIPS-after-orgs", hdc);
    SetMapMode(hdc, MM_TEXT);
    ext(dc, "TEXT-after-orgs", hdc);
    SetViewportOrgEx(hdc, 0, 0, NULL);
    SetWindowOrgEx(hdc, 0, 0, NULL);
    for (i = 0; i < 5; i++) {
        SetMapMode(hdc, metric[i]);
        SetMapMode(hdc, MM_ISOTROPIC);
        sprintf(label, "ISOTROPIC-after-%s", mode_name(metric[i]));
        ext(dc, label, hdc);
    }
    SetMapMode(hdc, MM_TEXT);
}

int main(void) {
    HDC screen = GetDC(NULL);
    HDC mem = CreateCompatibleDC(NULL);
    HDC bmp = CreateCompatibleDC(NULL);
    HBITMAP bitmap = CreateCompatibleBitmap(screen, 100, 100);
    HDC display = CreateDCA("DISPLAY", NULL, NULL, NULL);
    SelectObject(bmp, bitmap);
    one("screen", screen, 1);
    one("mem", mem, 0);
    one("bmp", bmp, 0);
    one("display", display, 0);
    DeleteDC(display);
    DeleteDC(bmp);
    DeleteDC(mem);
    DeleteObject(bitmap);
    ReleaseDC(NULL, screen);
    printf("bits %d\n", (int)(sizeof(void *) * 8));
    return 0;
}
