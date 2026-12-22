/* thin1197.c: which pixels thin-pen and null-pen shapes paint, by graphics
   mode and by whether the DC's world transform was ever set (#1197).

   Ellipse(6,7,26,22), Arc, Chord and Pie of that box between the radials
   through (16,40) and (0,14), RoundRect(6,7,26,22,8,6) and
   Rectangle(6,7,26,22) on a fresh 64 x 64 32-bit DIB section each time,
   with a black pen: CreatePen(PS_SOLID, 0) (`cosmetic`), ExtCreatePen's
   geometric solid pen 1 wide with round caps and joins (`geo1`),
   CreatePen(PS_INSIDEFRAME, 1) (`inside1`) and NULL_PEN (`null`); with
   NULL_BRUSH (`hollow`) and a grey solid brush (`filled`, ALTERNATE) for
   the closed shapes. Setups, each on a new DC:

     fresh                GM_COMPATIBLE, nothing set
     adv                  GM_ADVANCED, the transform never set
     adv-id               GM_ADVANCED, SetWorldTransform(identity)
     adv-move             GM_ADVANCED, moved by (3,2)
     adv-scale2           GM_ADVANCED, scaled by 2
     adv-mirror           GM_ADVANCED, x mirrored (eM11 -1, eDx 63)
     adv-mwt-identity     GM_ADVANCED, scaled by 1.5, then
                          ModifyWorldTransform(MWT_IDENTITY)
     back-scaled          the same, then SetGraphicsMode(GM_COMPATIBLE)
     back-moved           GM_ADVANCED, moved by (3,2), set back to the
                          identity, then GM_COMPATIBLE
     back-id              GM_ADVANCED, SetWorldTransform(identity), then
                          GM_COMPATIBLE
     back-adv             GM_ADVANCED, then GM_COMPATIBLE
     back-mirror          GM_ADVANCED, mirrored, the identity again, then
                          GM_COMPATIBLE

   Prints "thin1197 SETUP mode M SHAPE PEN FILL", then "  pen RUNS" (the
   black pixels) and "  brush RUNS" (the grey ones), each as row runs
   `Y0-Y1:X0-X1,...` (rows Y0 to Y1 with the same spans, half open), `-`
   for none. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define CW 64
#define CH 64

static DWORD *bits;

static HDC canvas(void)
{
    BITMAPINFO bi = {0};
    HDC d = CreateCompatibleDC(NULL);
    HBITMAP bm;
    int i;
    bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
    bi.bmiHeader.biWidth = CW;
    bi.bmiHeader.biHeight = -CH;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bm = CreateDIBSection(d, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    SelectObject(d, bm);
    for (i = 0; i < CW * CH; i++)
        bits[i] = 0xFFFFFF;
    return d;
}

static int is(DWORD c, int pen)
{
    c &= 0xFFFFFF;
    return pen ? c == 0 : c != 0 && c != 0xFFFFFF;
}

static void runs(const char *label, int pen)
{
    static char prev[2048], row[2048];
    int x, y, y0 = 0, n = 0;
    GdiFlush();
    printf("  %s", label);
    prev[0] = 0;
    for (y = 0; y <= CH; y++) {
        int len = 0;
        row[0] = 0;
        for (x = 0; y < CH && x < CW; x++) {
            if (is(bits[y * CW + x], pen) && (x == 0 || !is(bits[y * CW + x - 1], pen))) {
                int e = x;
                while (e < CW && is(bits[y * CW + e], pen))
                    e++;
                len += sprintf(row + len, "%s%d-%d", len ? "," : "", x, e);
            }
        }
        if (strcmp(row, prev)) {
            if (prev[0]) {
                printf(" %d-%d:%s", y0, y, prev);
                n++;
            }
            strcpy(prev, row);
            y0 = y;
        }
    }
    if (!n)
        printf(" -");
    printf("\n");
}

static const char *setups[] = {"fresh", "adv", "adv-id", "adv-move", "adv-scale2", "adv-mirror",
    "adv-mwt-identity", "back-scaled", "back-moved", "back-id", "back-adv", "back-mirror"};
static const char *shapes[] = {"ellipse", "arc", "chord", "pie", "roundrect", "rectangle"};
static const char *pens[] = {"cosmetic", "geo1", "inside1", "null"};

static void setup(HDC d, int s)
{
    XFORM id = {1, 0, 0, 1, 0, 0}, move = {1, 0, 0, 1, 3, 2}, two = {2, 0, 0, 2, 0, 0};
    XFORM mirror = {-1, 0, 0, 1, 63, 0}, x15 = {1.5f, 0, 0, 1.5f, 0, 0};
    if (s == 0)
        return;
    SetGraphicsMode(d, GM_ADVANCED);
    switch (s) {
    case 2: case 9: SetWorldTransform(d, &id); break;
    case 3: SetWorldTransform(d, &move); break;
    case 4: SetWorldTransform(d, &two); break;
    case 5: SetWorldTransform(d, &mirror); break;
    case 6: case 7: ModifyWorldTransform(d, &x15, MWT_LEFTMULTIPLY); ModifyWorldTransform(d, NULL, MWT_IDENTITY); break;
    case 8: SetWorldTransform(d, &move); SetWorldTransform(d, &id); break;
    case 11: SetWorldTransform(d, &mirror); SetWorldTransform(d, &id); break;
    }
    if (s >= 7)
        SetGraphicsMode(d, GM_COMPATIBLE);
}

static HPEN make_pen(int p)
{
    LOGBRUSH lb = {BS_SOLID, 0, 0};
    switch (p) {
    case 0: return CreatePen(PS_SOLID, 0, 0);
    case 1: return ExtCreatePen(PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND, 1, &lb, 0, NULL);
    case 2: return CreatePen(PS_INSIDEFRAME, 1, 0);
    }
    return NULL;
}

static void draw(HDC d, int k)
{
    switch (k) {
    case 0: Ellipse(d, 6, 7, 26, 22); break;
    case 1: Arc(d, 6, 7, 26, 22, 16, 40, 0, 14); break;
    case 2: Chord(d, 6, 7, 26, 22, 16, 40, 0, 14); break;
    case 3: Pie(d, 6, 7, 26, 22, 16, 40, 0, 14); break;
    case 4: RoundRect(d, 6, 7, 26, 22, 8, 6); break;
    case 5: Rectangle(d, 6, 7, 26, 22); break;
    }
}

int main(void)
{
    int s, k, p, f;
    HBRUSH grey = CreateSolidBrush(RGB(0x80, 0x80, 0x80));
    for (s = 0; s < 12; s++)
        for (k = 0; k < 6; k++)
            for (p = 0; p < 4; p++)
                for (f = 0; f < 2; f++) {
                    HDC d;
                    HPEN pen;
                    if (f && k == 1)
                        continue;
                    if (!f && p == 3)
                        continue;
                    d = canvas();
                    setup(d, s);
                    pen = make_pen(p);
                    SelectObject(d, pen ? pen : GetStockObject(NULL_PEN));
                    SelectObject(d, f ? (HGDIOBJ)grey : GetStockObject(NULL_BRUSH));
                    printf("thin1197 %s mode %d %s %s %s\n", setups[s], GetGraphicsMode(d), shapes[k], pens[p], f ? "filled" : "hollow");
                    draw(d, k);
                    runs("pen", 1);
                    runs("brush", 0);
                    DeleteDC(d);
                    if (pen)
                        DeleteObject(pen);
                }
    return 0;
}
