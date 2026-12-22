/* cell1360.c: the OPAQUE background (the cell) ExtTextOut fills behind
 * its text, by graphics mode and transform (#1360).
 *
 *     cl /nologo /W3 cell1360.c gdi32.lib user32.lib
 *     cell1360.exe REPO\fonts > cell1360.txt
 *
 * On a 900 x 800 32-bit DIB section, the page green, the text blue and
 * the background red, the logical origin at device (400, 400), in each
 * of MODES (GM_COMPATIBLE and GM_ADVANCED, identity, scaled, mirrored,
 * flipped, turned and moved world transforms, scaled and flipped
 * mappings, a mirrored DC: `rtl`, its origin at device x 499) and with
 * each of FONTS (DejaVu Sans and its oblique, loaded from OTW's fonts/,
 * Arial and Arial italic, the raster MS Sans Serif; DejaVu Sans and Arial
 * also NONANTIALIASED, ANTIALIASED and CLEARTYPE: the name's N, A, C),
 * each of TEXTS drawn
 * at logical x 0 and 1 (y 0) with each alignment of ALIGNS:
 *
 *   MODE FONT TEXT ALIGN at X: ext CX CY ink L T R B cell L T R B pos X Y
 *
 *   ext   GetTextExtentPoint32 (logical)
 *   ink   the device box of what TRANSPARENT draws (not green), "-" none
 *   cell  the device box of the red with OPAQUE (red above 0), "-" none
 *   pos   the current position after it (logical; it starts at (X, 0))
 *
 * TEXT is the string between '|'s with spaces as '_' ("|Hello|").
 * Then, for "Hello" at x 0, TA_LEFT, the same line with ALIGN one of
 *   dx       lpDx of 10 each, OPAQUE
 *   dxR      the same, TA_RIGHT
 *   extra3   SetTextCharacterExtra(3), OPAQUE
 *   rect     ETO_OPAQUE of (-3, -2, 50, 20), TRANSPARENT
 *   rectbk   ETO_OPAQUE of (10, 5, 20, 8), OPAQUE
 *   clip     ETO_CLIPPED of (10, 5, 20, 8), OPAQUE
 *   null     ETO_OPAQUE with no rectangle, OPAQUE
 *
 * `cell1360.exe REPO\fonts 1391` prints round1391's lines alone (#1391).
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef struct {
    const char *name;
    int advanced;
    int map;
    int wx, wy, vx, vy;
    float world[6];
} MODE;

static const MODE MODES[] = {
    {"comp", 0, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
    {"adv", 1, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
    {"w2y1", 1, MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 1, 0, 0}},
    {"w2y2", 1, MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 2, 0, 0}},
    {"w1.5y1", 1, MM_TEXT, 0, 0, 0, 0, {1.5f, 0, 0, 1, 0, 0}},
    {"w1.25", 1, MM_TEXT, 0, 0, 0, 0, {1.25f, 0, 0, 1.25f, 0, 0}},
    {"wneg1y1", 1, MM_TEXT, 0, 0, 0, 0, {-1, 0, 0, 1, 0, 0}},
    {"w1yneg1", 1, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, -1, 0, 0}},
    {"wneg2y1", 1, MM_TEXT, 0, 0, 0, 0, {-2, 0, 0, 1, 0, 0}},
    {"w2yneg1", 1, MM_TEXT, 0, 0, 0, 0, {2, 0, 0, -1, 0, 0}},
    {"turn90", 1, MM_TEXT, 0, 0, 0, 0, {0, 1, -1, 0, 0, 0}},
    {"turn30", 1, MM_TEXT, 0, 0, 0, 0, {0.8660254f, 0.5f, -0.5f, 0.8660254f, 0, 0}},
    {"moved", 1, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0.5f, 0.25f}},
    {"moved3q", 1, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0.75f, 0.75f}},
    {"comp+x2y1", 0, MM_ANISOTROPIC, 1, 1, 2, 1, {1, 0, 0, 1, 0, 0}},
    {"adv+x2y1", 1, MM_ANISOTROPIC, 1, 1, 2, 1, {1, 0, 0, 1, 0, 0}},
    {"comp+xneg1y1", 0, MM_ANISOTROPIC, 1, 1, -1, 1, {1, 0, 0, 1, 0, 0}},
    {"comp+lometric", 0, MM_LOMETRIC, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
    {"adv+lometric", 1, MM_LOMETRIC, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
    {"comp+x1yneg1", 0, MM_ANISOTROPIC, 1, 1, 1, -1, {1, 0, 0, 1, 0, 0}},
    {"wneg1yneg1", 1, MM_TEXT, 0, 0, 0, 0, {-1, 0, 0, -1, 0, 0}},
    {"rtl", 0, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
    {"adv+rtl", 1, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
};

typedef struct {
    const char *name;
    const wchar_t *face;
    int height, italic, quality;
} FONT;

static const FONT FONTS[] = {
    {"dejavu", L"DejaVu Sans", -16, 0, DEFAULT_QUALITY},
    {"dejavuO", L"DejaVu Sans", -16, 1, DEFAULT_QUALITY},
    {"arial", L"Arial", -16, 0, DEFAULT_QUALITY},
    {"arialI", L"Arial", -16, 1, DEFAULT_QUALITY},
    {"mssans", L"MS Sans Serif", -11, 0, DEFAULT_QUALITY},
    {"dejavuN", L"DejaVu Sans", -16, 0, NONANTIALIASED_QUALITY},
    {"dejavuON", L"DejaVu Sans", -16, 1, NONANTIALIASED_QUALITY},
    {"dejavuA", L"DejaVu Sans", -16, 0, ANTIALIASED_QUALITY},
    {"dejavuC", L"DejaVu Sans", -16, 0, CLEARTYPE_QUALITY},
    {"arialN", L"Arial", -16, 0, NONANTIALIASED_QUALITY},
    {"arialIN", L"Arial", -16, 1, NONANTIALIASED_QUALITY},
};

static const wchar_t *TEXTS[] = {L"Hello", L"f", L" f", L"f ", L" ", L"", L"Wf"};

typedef struct {
    const char *name;
    UINT align;
} ALIGN;

static const ALIGN ALIGNS[] = {
    {"L", TA_LEFT | TA_TOP},
    {"R", TA_RIGHT | TA_TOP},
    {"C", TA_CENTER | TA_TOP},
    {"B", TA_LEFT | TA_BASELINE},
    {"U", TA_LEFT | TA_TOP | TA_UPDATECP},
    {"UR", TA_RIGHT | TA_TOP | TA_UPDATECP},
    {"UC", TA_CENTER | TA_TOP | TA_UPDATECP},
};

#define DW 900
#define DH 800
#define PAGE 0x0000FF00u
static DWORD *bits;

static void clear(void) {
    GdiFlush();
    for (int k = 0; k < DW * DH; k++)
        bits[k] = PAGE;
}

/* The box of the pixels `red` says are red (else not the page). */
static void box(int red) {
    int l = DW, t = DH, r = -1, b = -1;
    GdiFlush();
    for (int y = 0; y < DH; y++)
        for (int x = 0; x < DW; x++) {
            DWORD p = bits[y * DW + x] & 0xFFFFFF;
            int hit = red ? ((p >> 16) & 0xFF) != 0 : p != PAGE;
            if (hit) {
                if (x < l) l = x;
                if (x > r) r = x;
                if (y < t) t = y;
                if (y > b) b = y;
            }
        }
    if (r < 0)
        printf(" -");
    else
        printf(" %d %d %d %d", l, t, r + 1, b + 1);
}

static void set_mode(HDC dc, const MODE *m) {
    SetGraphicsMode(dc, m->advanced ? GM_ADVANCED : GM_COMPATIBLE);
    SetMapMode(dc, m->map);
    if (m->map == MM_ANISOTROPIC || m->map == MM_ISOTROPIC) {
        SetWindowExtEx(dc, m->wx, m->wy, NULL);
        SetViewportExtEx(dc, m->vx, m->vy, NULL);
    }
    if (strstr(m->name, "rtl")) {
        SetLayout(dc, LAYOUT_RTL);
        SetViewportOrgEx(dc, DW - 1 - 400, 400, NULL);
    } else
        SetViewportOrgEx(dc, 400, 400, NULL);
    if (m->advanced) {
        XFORM x = {m->world[0], m->world[1], m->world[2], m->world[3], m->world[4], m->world[5]};
        if (!SetWorldTransform(dc, &x))
            printf("%s world refused\n", m->name);
    }
}

static void label(const char *mode, const char *font, const wchar_t *text, const char *align, int at) {
    printf("%s %s |", mode, font);
    for (const wchar_t *c = text; *c; c++)
        putchar(*c == ' ' ? '_' : (char)*c);
    printf("| %s at %d:", align, at);
}

/* One line: ExtTextOut of TEXT at (AT, 0) as OPTIONS, RECT and DX say. */
static void one(HDC dc, const char *mode, const char *font, const wchar_t *text, const char *aname, UINT align, int at, UINT options,
                const RECT *rect, const INT *dx, int bk) {
    int n = (int)wcslen(text);
    SIZE ext = {0};
    POINT pos = {0};
    GetTextExtentPoint32W(dc, text, n, &ext);
    label(mode, font, text, aname, at);
    printf(" ext %ld %ld ink", ext.cx, ext.cy);
    SetTextAlign(dc, align);
    clear();
    SetBkMode(dc, TRANSPARENT);
    MoveToEx(dc, at, 0, NULL);
    ExtTextOutW(dc, at, 0, options & ~ETO_OPAQUE, rect, text, n, dx);
    box(0);
    printf(" cell");
    clear();
    SetBkMode(dc, bk ? OPAQUE : TRANSPARENT);
    MoveToEx(dc, at, 0, NULL);
    ExtTextOutW(dc, at, 0, options, rect, text, n, dx);
    box(1);
    GetCurrentPositionEx(dc, &pos);
    printf(" pos %ld %ld\n", pos.x, pos.y);
    SetBkMode(dc, TRANSPARENT);
}

/* Round 1391 (`cell1360.exe FONTS 1391`): lpDx on mappings where a
 * logical unit is a fraction of a pixel or more than one but not a whole
 * number. "Hello" with lpDx of {U, U, U, U + K*S, U} (K -1 to 3, "dxK")
 * and {U, U, U, U, 3U} ("dxb"), TA_LEFT and TA_RIGHT (an "R" more), so the
 * last glyph's logical place lands on several fractions of a pixel; the
 * fonts of the kept lines, each at the logical height TH (TrueType) or
 * RH (MS Sans Serif). Lines as the main round's. */
typedef struct {
    const char *name;
    int advanced, map, wx, wy, vx, vy;
    int u, s, th, rh;
} MODE1391;

static const MODE1391 MODES1391[] = {
    {"comp+lometric", 0, MM_LOMETRIC, 0, 0, 0, 0, 10, 1, -16, -11},
    {"adv+lometric", 1, MM_LOMETRIC, 0, 0, 0, 0, 10, 1, -16, -11},
    {"comp+loenglish", 0, MM_LOENGLISH, 0, 0, 0, 0, 4, 1, -17, -11},
    {"comp+twips", 0, MM_TWIPS, 0, 0, 0, 0, 57, 4, -240, -165},
    {"comp+x3/2", 0, MM_ANISOTROPIC, 2, 2, 3, 3, 3, 1, -11, -7},
    {"comp+x2/3", 0, MM_ANISOTROPIC, 3, 3, 2, 2, 5, 1, -24, -16},
    {"comp+x96/254", 0, MM_ANISOTROPIC, 254, 254, 96, 96, 10, 1, -16, -11},
    {"comp+x96/-254", 0, MM_ANISOTROPIC, 254, 254, 96, -96, 10, 1, -16, -11},
    {"comp+x3/-2", 0, MM_ANISOTROPIC, 2, 2, 3, -3, 3, 1, -11, -7},
    {"comp+x2/-3", 0, MM_ANISOTROPIC, 3, 3, 2, -2, 5, 1, -24, -16},
};

static void round1391(HDC dc) {
    static const char *KEPT[] = {"dejavuA", "dejavuN", "dejavuON", "dejavuC", "mssans"};
    for (int f = 0; f < (int)(sizeof FONTS / sizeof FONTS[0]); f++) {
        const FONT *font = &FONTS[f];
        int kept = 0;
        for (int k = 0; k < 5; k++)
            kept |= !strcmp(font->name, KEPT[k]);
        if (!kept)
            continue;
        for (int m = 0; m < (int)(sizeof MODES1391 / sizeof MODES1391[0]); m++) {
            const MODE1391 *mode = &MODES1391[m];
            MODE plain = {mode->name, mode->advanced, mode->map, mode->wx, mode->wy, mode->vx, mode->vy, {1, 0, 0, 1, 0, 0}};
            int saved = SaveDC(dc);
            set_mode(dc, &plain);
            if (!strcmp(font->name, "mssans")) {
                SIZE we, ve;
                GetWindowExtEx(dc, &we);
                GetViewportExtEx(dc, &ve);
                printf("extents %s window %ld %ld viewport %ld %ld\n", mode->name, we.cx, we.cy, ve.cx, ve.cy);
            }
            LOGFONTW lf = {0};
            lf.lfHeight = strcmp(font->name, "mssans") ? mode->th : mode->rh;
            lf.lfWeight = 400;
            lf.lfItalic = (BYTE)font->italic;
            lf.lfQuality = (BYTE)font->quality;
            lf.lfCharSet = DEFAULT_CHARSET;
            wcscpy(lf.lfFaceName, font->face);
            HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
            one(dc, mode->name, font->name, L"Hello", "L", TA_LEFT, 0, 0, NULL, NULL, 1);
            for (int k = -1; k <= 4; k++) {
                int u = mode->u;
                INT dx[5] = {u, u, u, k < 4 ? u + k * mode->s : u, k < 4 ? u : 3 * u};
                char name[16];
                if (k < 4)
                    snprintf(name, sizeof name, "dx%d", k);
                else
                    snprintf(name, sizeof name, "dxb");
                one(dc, mode->name, font->name, L"Hello", name, TA_LEFT, 0, 0, NULL, dx, 1);
                strcat(name, "R");
                one(dc, mode->name, font->name, L"Hello", name, TA_RIGHT, 0, 0, NULL, dx, 1);
            }
            DeleteObject(SelectObject(dc, old));
            RestoreDC(dc, saved);
        }
    }
}

int main(int argc, char **argv) {
    static const char *FILES[] = {"DejaVuSans.ttf", "DejaVuSans-Oblique.ttf"};
    for (int k = 0; k < 2 && argc > 1; k++) {
        char path[MAX_PATH];
        snprintf(path, sizeof path, "%s\\%s", argv[1], FILES[k]);
        printf("file %s added %d\n", FILES[k], AddFontResourceExA(path, FR_PRIVATE, 0));
    }
    HDC screen = GetDC(NULL);
    HDC dc = CreateCompatibleDC(screen);
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = DW;
    bi.bmiHeader.biHeight = -DH;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    HBITMAP dib = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    SelectObject(dc, dib);
    SetTextColor(dc, RGB(0, 0, 255));
    SetBkColor(dc, RGB(255, 0, 0));
    printf("dpi %d %d\n", GetDeviceCaps(dc, LOGPIXELSX), GetDeviceCaps(dc, LOGPIXELSY));
    {
        BOOL smoothing = FALSE;
        UINT type = 0;
        SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &smoothing, 0);
        SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, &type, 0);
        printf("smoothing %d type %u\n", smoothing, type);
    }
    if (argc > 2 && !strcmp(argv[2], "1391")) {
        round1391(dc);
        DeleteDC(dc);
        ReleaseDC(NULL, screen);
        return 0;
    }
    for (int f = 0; f < (int)(sizeof FONTS / sizeof FONTS[0]); f++) {
        const FONT *font = &FONTS[f];
        for (int m = 0; m < (int)(sizeof MODES / sizeof MODES[0]); m++) {
            const MODE *mode = &MODES[m];
            int saved = SaveDC(dc);
            set_mode(dc, mode);
            LOGFONTW lf = {0};
            lf.lfHeight = font->height;
            lf.lfWeight = 400;
            lf.lfItalic = (BYTE)font->italic;
            lf.lfQuality = (BYTE)font->quality;
            lf.lfCharSet = DEFAULT_CHARSET;
            wcscpy(lf.lfFaceName, font->face);
            HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
            if (m == 0) {
                wchar_t got[LF_FACESIZE] = L"";
                TEXTMETRICW tm;
                GetTextFaceW(dc, LF_FACESIZE, got);
                GetTextMetricsW(dc, &tm);
                printf("font %s face \"%ls\" pitch %u height %ld overhang %ld\n", font->name, got, tm.tmPitchAndFamily, tm.tmHeight,
                       tm.tmOverhang);
            }
            for (int s = 0; s < (int)(sizeof TEXTS / sizeof TEXTS[0]); s++)
                for (int a = 0; a < (int)(sizeof ALIGNS / sizeof ALIGNS[0]); a++)
                    for (int at = 0; at < 2; at++)
                        one(dc, mode->name, font->name, TEXTS[s], ALIGNS[a].name, ALIGNS[a].align, at, 0, NULL, NULL, 1);
            static const INT DX[] = {10, 10, 10, 10, 10};
            RECT big = {-3, -2, 50, 20}, inner = {10, 5, 20, 8};
            one(dc, mode->name, font->name, L"Hello", "dx", TA_LEFT, 0, 0, NULL, DX, 1);
            one(dc, mode->name, font->name, L"Hello", "dxR", TA_RIGHT, 0, 0, NULL, DX, 1);
            SetTextCharacterExtra(dc, 3);
            one(dc, mode->name, font->name, L"Hello", "extra3", TA_LEFT, 0, 0, NULL, NULL, 1);
            SetTextCharacterExtra(dc, 0);
            one(dc, mode->name, font->name, L"Hello", "rect", TA_LEFT, 0, ETO_OPAQUE, &big, NULL, 0);
            one(dc, mode->name, font->name, L"Hello", "rectbk", TA_LEFT, 0, ETO_OPAQUE, &inner, NULL, 1);
            one(dc, mode->name, font->name, L"Hello", "clip", TA_LEFT, 0, ETO_CLIPPED, &inner, NULL, 1);
            one(dc, mode->name, font->name, L"Hello", "null", TA_LEFT, 0, ETO_OPAQUE, NULL, NULL, 1);
            DeleteObject(SelectObject(dc, old));
            RestoreDC(dc, saved);
            SetLayout(dc, 0);
        }
    }
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}
