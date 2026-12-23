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
 *
 * `cell1360.exe REPO\fonts 1407` prints round 1407 alone (round_1407).
 *
 * `cell1360.exe REPO\fonts 1439` prints round 1439 alone (round1439).
 *
 * `cell1360.exe REPO\fonts 1512` prints round 1512 alone (round1512),
 * `... 1512b` round 1512b (round1512b).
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

static int round1388(HDC dc);
static void round1502(HDC dc);
static void round1439(HDC dc);
static void round1512(HDC dc);
static void round1512b(HDC dc);

/* Round 1407 (`cell1360.exe REPO\fonts 1407`): which glyph's overhang
 * widens the background, and on which side, where the DC mirrors or the
 * world transform flips x (#1407), and where the mirrored glyphs' ink
 * lies (#1406). DejaVu Sans upright and oblique, NONANTIALIASED and
 * ANTIALIASED, in comp, adv, wneg1y1, comp+xneg1y1, rtl and adv+rtl,
 * TEXTS_1407 with TA_LEFT, TA_RIGHT and TA_CENTER at x 0 and 1; the lines
 * as above, then per font and mode `abc MODE FONT C: A B C` (logical). */
static void round_1407(HDC dc) {
    static const wchar_t *TEXTS_1407[] = {L"f", L"ff", L"fW", L"Wf", L"f ", L" f", L"jf", L"fj", L"j", L" j", L"j ", L"W"};
    static const FONT FONTS_1407[] = {
        {"dejavuN", L"DejaVu Sans", -16, 0, NONANTIALIASED_QUALITY},
        {"dejavuON", L"DejaVu Sans", -16, 1, NONANTIALIASED_QUALITY},
        {"dejavuA", L"DejaVu Sans", -16, 0, ANTIALIASED_QUALITY},
        {"dejavuOA", L"DejaVu Sans", -16, 1, ANTIALIASED_QUALITY},
    };
    static const char *MODES_1407[] = {"comp", "adv", "wneg1y1", "comp+xneg1y1", "rtl", "adv+rtl"};
    for (int f = 0; f < (int)(sizeof FONTS_1407 / sizeof FONTS_1407[0]); f++) {
        const FONT *font = &FONTS_1407[f];
        for (int mi = 0; mi < (int)(sizeof MODES_1407 / sizeof MODES_1407[0]); mi++) {
            const MODE *mode = NULL;
            for (int m = 0; m < (int)(sizeof MODES / sizeof MODES[0]); m++)
                if (!strcmp(MODES[m].name, MODES_1407[mi]))
                    mode = &MODES[m];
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
            for (const wchar_t *c = L"fjW "; *c; c++) {
                ABC abc = {0};
                GetCharABCWidthsW(dc, *c, *c, &abc);
                printf("abc %s %s %c: %d %u %d\n", mode->name, font->name, *c == ' ' ? '_' : (char)*c, abc.abcA, abc.abcB, abc.abcC);
            }
            for (int s = 0; s < (int)(sizeof TEXTS_1407 / sizeof TEXTS_1407[0]); s++)
                for (int a = 0; a < 3; a++)
                    for (int at = 0; at < 2; at++)
                        one(dc, mode->name, font->name, TEXTS_1407[s], ALIGNS[a].name, ALIGNS[a].align, at, 0, NULL, NULL, 1);
            DeleteObject(SelectObject(dc, old));
            RestoreDC(dc, saved);
            SetLayout(dc, 0);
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
    int round1407 = argc > 2 && !strcmp(argv[2], "1407");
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
    if (argc > 2 && strcmp(argv[2], "1388") == 0)
        return round1388(dc);
    {
        BOOL smoothing = FALSE;
        UINT type = 0;
        SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &smoothing, 0);
        SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, &type, 0);
        printf("smoothing %d type %u\n", smoothing, type);
    }
    if (argc > 2 && !strcmp(argv[2], "1502")) {
        round1502(dc);
        DeleteDC(dc);
        ReleaseDC(NULL, screen);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "1439")) {
        round1439(dc);
        DeleteDC(dc);
        ReleaseDC(NULL, screen);
        return 0;
    }
    if (argc > 2 && (!strcmp(argv[2], "1512") || !strcmp(argv[2], "1512b"))) {
        if (argv[2][4])
            round1512b(dc);
        else
            round1512(dc);
        DeleteDC(dc);
        ReleaseDC(NULL, screen);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "1391")) {
        round1391(dc);
        DeleteDC(dc);
        ReleaseDC(NULL, screen);
        return 0;
    }
    if (round1407) {
        round_1407(dc);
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

/* Round 1388 (`cell1360.exe REPO\fonts 1388`): where TA_UPDATECP leaves
 * the current position after ExtTextOutW of "Hello" with lpDx, with
 * ETO_PDY's pairs, and as ExtTextOutA, in every mode but the turned ones
 * and two more mappings of 3 by 2 (x only, and both ways), DejaVu Sans
 * NONANTIALIASED and MS Sans Serif, from logical x 0, 1 and 7 (y 0):
 *
 *   1388 MODE FONT CASE ALIGN at X: pos X Y
 *
 *   CASE  dx7     lpDx of 7 each
 *         dx35    lpDx of 3, 5, 3, 5, 3
 *         pdy     ETO_PDY of (7, 2) (7, -3) (7, 0) (7, 5) (7, 1)
 *         a       ExtTextOutA, no lpDx
 *         adx35   ExtTextOutA, lpDx of 3, 5, 3, 5, 3
 *   ALIGN U (TA_LEFT), UR (TA_RIGHT), UC (TA_CENTER), each TA_UPDATECP.
 */
static const MODE MORE1388[] = {
    {"comp+x15y1", 0, MM_ANISOTROPIC, 2, 1, 3, 1, {1, 0, 0, 1, 0, 0}},
    {"adv+x15y15", 1, MM_ANISOTROPIC, 2, 2, 3, 3, {1, 0, 0, 1, 0, 0}},
};

static int round1388(HDC dc) {
    static const INT DX7[] = {7, 7, 7, 7, 7}, DX35[] = {3, 5, 3, 5, 3};
    static const INT PDY[] = {7, 2, 7, -3, 7, 0, 7, 5, 7, 1};
    static const int FONTS1388[] = {5, 4};
    static const int AT[] = {0, 1, 7};
    int modes = (int)(sizeof MODES / sizeof MODES[0]);
    for (int f = 0; f < 2; f++) {
        const FONT *font = &FONTS[FONTS1388[f]];
        for (int m = 0; m < modes + 2; m++) {
            const MODE *mode = m < modes ? &MODES[m] : &MORE1388[m - modes];
            if (strstr(mode->name, "turn"))
                continue;
            int saved = SaveDC(dc);
            set_mode(dc, mode);
            LOGFONTW lf = {0};
            lf.lfHeight = font->height;
            lf.lfWeight = 400;
            lf.lfQuality = (BYTE)font->quality;
            lf.lfCharSet = DEFAULT_CHARSET;
            wcscpy(lf.lfFaceName, font->face);
            HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
            SetBkMode(dc, TRANSPARENT);
            for (int c = 0; c < 5; c++)
                for (int a = 4; a < 7; a++)
                    for (int k = 0; k < 3; k++) {
                        static const char *CASES[] = {"dx7", "dx35", "pdy", "a", "adx35"};
                        POINT pos = {0};
                        SetTextAlign(dc, ALIGNS[a].align);
                        MoveToEx(dc, AT[k], 0, NULL);
                        if (c == 0)
                            ExtTextOutW(dc, AT[k], 0, 0, NULL, L"Hello", 5, DX7);
                        else if (c == 1)
                            ExtTextOutW(dc, AT[k], 0, 0, NULL, L"Hello", 5, DX35);
                        else if (c == 2)
                            ExtTextOutW(dc, AT[k], 0, ETO_PDY, NULL, L"Hello", 5, PDY);
                        else if (c == 3)
                            ExtTextOutA(dc, AT[k], 0, 0, NULL, "Hello", 5, NULL);
                        else
                            ExtTextOutA(dc, AT[k], 0, 0, NULL, "Hello", 5, DX35);
                        GetCurrentPositionEx(dc, &pos);
                        printf("1388 %s %s %s %s at %d: pos %ld %ld\n", mode->name, font->name, CASES[c], ALIGNS[a].name, AT[k], pos.x,
                               pos.y);
                    }
            DeleteObject(SelectObject(dc, old));
            RestoreDC(dc, saved);
            SetLayout(dc, 0);
        }
    }
    return 0;
}

/* Round 1502 (`cell1360.exe REPO\fonts 1502`): SetTextCharacterExtra on
 * DCs whose transform flips x or y (and a few that do not), MS Sans
 * Serif and DejaVu Sans NONANTIALIASED:
 *
 *   1502 MODE FONT |TEXT| extra E: ext CX CY exex FIT D1 .. Dn
 *
 * GetTextExtentPoint32W and GetTextExtentExPointW's partial extents with
 * an extra of E; then for "Hi" and "Hello" with extras 3 and 5 the main
 * round's lines ("1502 " before them) with ALIGN eE (TA_LEFT), eER
 * (TA_RIGHT) and eEU (TA_LEFT | TA_UPDATECP). */
static const MODE MODES1502[] = {
    {"comp", 0, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
    {"adv", 1, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
    {"w2y1", 1, MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 1, 0, 0}},
    {"wneg1y1", 1, MM_TEXT, 0, 0, 0, 0, {-1, 0, 0, 1, 0, 0}},
    {"w1yneg1", 1, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, -1, 0, 0}},
    {"wneg2y1", 1, MM_TEXT, 0, 0, 0, 0, {-2, 0, 0, 1, 0, 0}},
    {"w2yneg1", 1, MM_TEXT, 0, 0, 0, 0, {2, 0, 0, -1, 0, 0}},
    {"wneg1yneg1", 1, MM_TEXT, 0, 0, 0, 0, {-1, 0, 0, -1, 0, 0}},
    {"comp+xneg1y1", 0, MM_ANISOTROPIC, 1, 1, -1, 1, {1, 0, 0, 1, 0, 0}},
    {"adv+xneg1y1", 1, MM_ANISOTROPIC, 1, 1, -1, 1, {1, 0, 0, 1, 0, 0}},
    {"comp+xneg2y1", 0, MM_ANISOTROPIC, 1, 1, -2, 1, {1, 0, 0, 1, 0, 0}},
    {"comp+x2y1", 0, MM_ANISOTROPIC, 1, 1, 2, 1, {1, 0, 0, 1, 0, 0}},
    {"comp+x1yneg1", 0, MM_ANISOTROPIC, 1, 1, 1, -1, {1, 0, 0, 1, 0, 0}},
    {"comp+lometric", 0, MM_LOMETRIC, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
    {"rtl", 0, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
    {"adv+rtl", 1, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
};

static void round1502(HDC dc) {
    static const int FONTS1502[] = {4, 5};
    static const wchar_t *TEXTS1502[] = {L"H", L"Hi", L"Hel", L"Hello", L"Hello World"};
    static const int EXTRAS[] = {0, 1, 2, 3, 5, -2};
    for (int f = 0; f < 2; f++) {
        const FONT *font = &FONTS[FONTS1502[f]];
        for (int m = 0; m < (int)(sizeof MODES1502 / sizeof MODES1502[0]); m++) {
            const MODE *mode = &MODES1502[m];
            int saved = SaveDC(dc);
            set_mode(dc, mode);
            LOGFONTW lf = {0};
            lf.lfHeight = font->height;
            lf.lfWeight = 400;
            lf.lfQuality = (BYTE)font->quality;
            lf.lfCharSet = DEFAULT_CHARSET;
            wcscpy(lf.lfFaceName, font->face);
            HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
            {
                TEXTMETRICW tm;
                GetTextMetricsW(dc, &tm);
                printf("1502 font %s %s height %ld pitch %u\n", mode->name, font->name, tm.tmHeight, tm.tmPitchAndFamily);
            }
            for (int e = 0; e < (int)(sizeof EXTRAS / sizeof EXTRAS[0]); e++) {
                SetTextCharacterExtra(dc, EXTRAS[e]);
                for (int t = 0; t < (int)(sizeof TEXTS1502 / sizeof TEXTS1502[0]); t++) {
                    const wchar_t *text = TEXTS1502[t];
                    int n = (int)wcslen(text), fit = 0;
                    INT dx[16] = {0};
                    SIZE ext = {0}, exex = {0};
                    GetTextExtentPoint32W(dc, text, n, &ext);
                    GetTextExtentExPointW(dc, text, n, 10000, &fit, dx, &exex);
                    printf("1502 %s %s |", mode->name, font->name);
                    for (const wchar_t *c = text; *c; c++)
                        putchar(*c == ' ' ? '_' : (char)*c);
                    printf("| extra %d: ext %ld %ld exex %ld %d", EXTRAS[e], ext.cx, ext.cy, exex.cx, fit);
                    for (int k = 0; k < n; k++)
                        printf(" %d", dx[k]);
                    printf("\n");
                }
            }
            static const int DRAWN[] = {3, 5};
            static const wchar_t *DRAWN_TEXTS[] = {L"Hi", L"Hello"};
            for (int e = 0; e < 2; e++)
                for (int t = 0; t < 2; t++) {
                    char name[16];
                    SetTextCharacterExtra(dc, DRAWN[e]);
                    snprintf(name, sizeof name, "e%d", DRAWN[e]);
                    printf("1502 ");
                    one(dc, mode->name, font->name, DRAWN_TEXTS[t], name, TA_LEFT, 0, 0, NULL, NULL, 1);
                    snprintf(name, sizeof name, "e%dR", DRAWN[e]);
                    printf("1502 ");
                    one(dc, mode->name, font->name, DRAWN_TEXTS[t], name, TA_RIGHT, 0, 0, NULL, NULL, 1);
                    snprintf(name, sizeof name, "e%dU", DRAWN[e]);
                    printf("1502 ");
                    one(dc, mode->name, font->name, DRAWN_TEXTS[t], name, TA_LEFT | TA_UPDATECP, 0, 0, NULL, NULL, 1);
                }
            SetTextCharacterExtra(dc, 0);
            DeleteObject(SelectObject(dc, old));
            RestoreDC(dc, saved);
            SetLayout(dc, 0);
        }
    }
}

/* Round 1439 (`cell1360.exe REPO\fonts 1439`): the pixels about the
 * ETO_CLIPPED rectangle (10, 5, 20, 8) of the main round's "clip" line,
 * "Hello" at (0, 0) TA_LEFT, in DejaVu Sans NONANTIALIASED, its oblique,
 * ANTIALIASED and CLEARTYPE, drawn four ways: T (TRANSPARENT, no
 * rectangle), TC (TRANSPARENT, ETO_CLIPPED), O (OPAQUE, no rectangle),
 * OC (OPAQUE, ETO_CLIPPED):
 *
 *   1439 MODE FONT box L T R B          (the rectangle's corners LPtoDP)
 *   1439 MODE FONT DRAW y Y from X: RRGGBB ...
 *
 * each row Y of the box widened by a row above and below and two columns
 * each side, from column X. */
static void round1439(HDC dc) {
    static const char *NAMES[] = {"comp", "moved", "moved3q", "w2y1", "w1.5y1", "w1.25", "wneg1y1", "w1yneg1", "wneg2y1",
                                  "w2yneg1", "adv+x2y1", "comp+x2y1", "wneg1yneg1", "rtl"};
    static const char *DRAWS[] = {"T", "TC", "O", "OC"};
    RECT inner = {10, 5, 20, 8};
    for (int f = 5; f <= 8; f++) {
        const FONT *font = &FONTS[f];
        for (int n = 0; n < (int)(sizeof NAMES / sizeof NAMES[0]); n++) {
            const MODE *mode = NULL;
            for (int m = 0; m < (int)(sizeof MODES / sizeof MODES[0]); m++)
                if (!strcmp(MODES[m].name, NAMES[n]))
                    mode = &MODES[m];
            if (!mode)
                continue;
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
            POINT p[2] = {{10, 5}, {20, 8}};
            LPtoDP(dc, p, 2);
            int l = min(p[0].x, p[1].x), r = max(p[0].x, p[1].x), t = min(p[0].y, p[1].y), b = max(p[0].y, p[1].y);
            printf("1439 %s %s box %d %d %d %d\n", mode->name, font->name, l, t, r, b);
            l = max(l - 2, 0), r = min(r + 2, DW), t = max(t - 1, 0), b = min(b + 1, DH);
            SetTextAlign(dc, TA_LEFT | TA_TOP);
            for (int d = 0; d < 4; d++) {
                clear();
                SetBkMode(dc, d >= 2 ? OPAQUE : TRANSPARENT);
                ExtTextOutW(dc, 0, 0, d & 1 ? ETO_CLIPPED : 0, d & 1 ? &inner : NULL, L"Hello", 5, NULL);
                GdiFlush();
                for (int y = t; y < b; y++) {
                    printf("1439 %s %s %s y %d from %d:", mode->name, font->name, DRAWS[d], y, l);
                    for (int x = l; x < r; x++)
                        printf(" %06lx", (unsigned long)(bits[y * DW + x] & 0xFFFFFF));
                    printf("\n");
                }
            }
            SetBkMode(dc, TRANSPARENT);
            DeleteObject(SelectObject(dc, old));
            RestoreDC(dc, saved);
            SetLayout(dc, 0);
        }
    }
}

/* Round 1512 (`cell1360.exe REPO\fonts 1512`): SetTextCharacterExtra
 * where a logical unit is not a whole number of pixels (world scales of
 * 1.5 by 1 and 1.25, MM_LOMETRIC in both graphics modes, 3 by 2), MS Sans
 * Serif and DejaVu Sans NONANTIALIASED: "Hi", "Hello" and "Hello World"
 * with extras of 1, 2, 3, 5 and -2 as the main round's lines ("1512 "
 * before them), ALIGN eE, eER, eEC, eEU, eEUR, eEUC (TA_LEFT, TA_RIGHT,
 * TA_CENTER, then each with TA_UPDATECP), from logical x 0 and 1. */
static void extra_lines(HDC dc, const char *tag, const MODE *modes, int nmodes, const int *extras, int nextras);

static void round1512(HDC dc) {
    static const MODE MODES1512[] = {
        {"w1.5y1", 1, MM_TEXT, 0, 0, 0, 0, {1.5f, 0, 0, 1, 0, 0}},
        {"w1.25", 1, MM_TEXT, 0, 0, 0, 0, {1.25f, 0, 0, 1.25f, 0, 0}},
        {"comp+lometric", 0, MM_LOMETRIC, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
        {"adv+lometric", 1, MM_LOMETRIC, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
        {"comp+x15y1", 0, MM_ANISOTROPIC, 2, 1, 3, 1, {1, 0, 0, 1, 0, 0}},
    };
    static const int EXTRAS[] = {1, 2, 3, 5, -2};
    extra_lines(dc, "1512", MODES1512, 5, EXTRAS, 5);
}

/* Round 1512b (`cell1360.exe REPO\fonts 1512b`): round 1512's lines
 * ("1512b " before them) with extras that leave characters nothing or
 * less (-1, -2, -3, -6: MS Sans Serif's 'i' and 'l' are 2 pixels, 'e'
 * and 'o' 6), unscaled (comp, adv), at a world scale of 2 by 1, 1.5 by
 * 1 and on MM_LOMETRIC. */
static void round1512b(HDC dc) {
    static const MODE MODES1512B[] = {
        {"comp", 0, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
        {"adv", 1, MM_TEXT, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
        {"w2y1", 1, MM_TEXT, 0, 0, 0, 0, {2, 0, 0, 1, 0, 0}},
        {"w1.5y1", 1, MM_TEXT, 0, 0, 0, 0, {1.5f, 0, 0, 1, 0, 0}},
        {"comp+lometric", 0, MM_LOMETRIC, 0, 0, 0, 0, {1, 0, 0, 1, 0, 0}},
    };
    static const int EXTRAS[] = {-1, -2, -3, -6};
    extra_lines(dc, "1512b", MODES1512B, 5, EXTRAS, 4);
}

static void extra_lines(HDC dc, const char *tag, const MODE *modes, int nmodes, const int *extras, int nextras) {
    static const int FONTS1512[] = {4, 5};
    static const wchar_t *TEXTS1512[] = {L"Hi", L"Hello", L"Hello World"};
    for (int f = 0; f < 2; f++) {
        const FONT *font = &FONTS[FONTS1512[f]];
        for (int m = 0; m < nmodes; m++) {
            const MODE *mode = &modes[m];
            int saved = SaveDC(dc);
            set_mode(dc, mode);
            LOGFONTW lf = {0};
            lf.lfHeight = font->height;
            lf.lfWeight = 400;
            lf.lfQuality = (BYTE)font->quality;
            lf.lfCharSet = DEFAULT_CHARSET;
            wcscpy(lf.lfFaceName, font->face);
            HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
            for (int e = 0; e < nextras; e++)
                for (int t = 0; t < 3; t++)
                    for (int a = 0; a < 7; a++)
                        for (int at = 0; at < 2; at++) {
                            char name[16];
                            if (a == 3)
                                continue;
                            SetTextCharacterExtra(dc, extras[e]);
                            snprintf(name, sizeof name, "e%d%s", extras[e], ALIGNS[a].name);
                            printf("%s ", tag);
                            one(dc, mode->name, font->name, TEXTS1512[t], name, ALIGNS[a].align, at, 0, NULL, NULL, 1);
                        }
            SetTextCharacterExtra(dc, 0);
            DeleteObject(SelectObject(dc, old));
            RestoreDC(dc, saved);
            SetLayout(dc, 0);
        }
    }
}
