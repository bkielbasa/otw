/* The font GDI makes of a LOGFONT with no height (#1181): for the fonts OTW
 * ships, Windows' own, the raster fonts and names no font has, TEXTMETRIC
 * at lfHeight 0 next to the heights around it (an em: negative; a cell:
 * positive), so the size 0 stands for can be read off; then 0 with a
 * width, 0 in a mapping mode that doubles everything, the stock fonts,
 * the fonts of the system metrics and a new DC's own.
 *
 *     cl /nologo /W3 hfont1181.c gdi32.lib user32.lib
 *     hfont1181.exe REPO\fonts > hfont1181.txt
 *
 * Lines:
 *   file NAME added N
 *   dpi N
 *   font "FACE" weight W: face "GOT"       (the face lfHeight 0 selects)
 *   h HEIGHT tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL AVERAGE MAX PITCH
 *   h0w WIDTH tm ...                       (lfHeight 0, that lfWidth)
 *   h0x2 tm ...                            (lfHeight 0, MM_ANISOTROPIC, two
 *                                           device units a logical one)
 *   stock N lf HEIGHT WIDTH WEIGHT CHARSET "FACE": face "GOT" tm ...
 *   metric NAME lf HEIGHT WIDTH WEIGHT CHARSET "FACE": face "GOT" tm ...
 *   dc lf HEIGHT WIDTH WEIGHT CHARSET "FACE": face "GOT" tm ...
 */
#include <windows.h>
#include <stdio.h>

static const char *FILES[] = {
    "DejaVuSans.ttf", "DejaVuSerif.ttf", "DejaVuSansMono.ttf", "LiberationSans-Regular.ttf", "LiberationSans-Bold.ttf",
    "LiberationSerif-Regular.ttf", "LiberationMono-Regular.ttf", "Carlito-Regular.ttf", "Caladea-Regular.ttf",
    "Gelasio-Regular.ttf", "selawk.ttf", "selawkb.ttf", "Inconsolata-SemiExpanded.ttf",
};

typedef struct {
    const wchar_t *face;
    int weight;
} FACE;
static const FACE FACES[] = {
    {L"DejaVu Sans", 400}, {L"DejaVu Serif", 400}, {L"DejaVu Sans Mono", 400}, {L"Liberation Sans", 400}, {L"Liberation Sans", 700},
    {L"Liberation Serif", 400}, {L"Liberation Mono", 400}, {L"Carlito", 400}, {L"Caladea", 400}, {L"Gelasio", 400},
    {L"Selawik", 400}, {L"Selawik", 700}, {L"Inconsolata SemiExpanded", 400},
    {L"Segoe UI", 400}, {L"Segoe UI", 700}, {L"Segoe UI Semibold", 400}, {L"Arial", 400}, {L"Arial", 700}, {L"Times New Roman", 400},
    {L"Courier New", 400}, {L"Tahoma", 400}, {L"Verdana", 400}, {L"Consolas", 400}, {L"Calibri", 400}, {L"Cambria", 400},
    {L"Microsoft Sans Serif", 400}, {L"Lucida Console", 400}, {L"Georgia", 400}, {L"Symbol", 400}, {L"Marlett", 400},
    {L"MS Shell Dlg", 400}, {L"MS Shell Dlg 2", 400},
    {L"MS Sans Serif", 400}, {L"MS Sans Serif", 700}, {L"MS Serif", 400}, {L"Courier", 400}, {L"System", 400}, {L"Fixedsys", 400},
    {L"Terminal", 400}, {L"Small Fonts", 400}, {L"Helv", 400}, {L"Tms Rmn", 400}, {L"Modern", 400}, {L"Roman", 400}, {L"Script", 400},
    {L"", 400}, {L"", 700}, {L"No Such Font 1181", 400},
};

static void metrics(HDC dc) {
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    printf("tm %ld %ld %ld %ld %ld %ld %ld %d\n", tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading, tm.tmAveCharWidth,
           tm.tmMaxCharWidth, tm.tmPitchAndFamily);
}

static HFONT make(const FACE *face, int height, int width) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWidth = width;
    lf.lfWeight = face->weight;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, face->face);
    return CreateFontIndirectW(&lf);
}

static void measure(HDC dc, const FACE *face, int height) {
    HGDIOBJ old = SelectObject(dc, make(face, height, 0));
    printf("h %d ", height);
    metrics(dc);
    DeleteObject(SelectObject(dc, old));
}

static void described(HDC dc, const char *what, HFONT font, int owned) {
    LOGFONTW lf = {0};
    wchar_t got[LF_FACESIZE] = L"";
    GetObjectW(font, sizeof lf, &lf);
    HGDIOBJ old = SelectObject(dc, font);
    GetTextFaceW(dc, LF_FACESIZE, got);
    printf("%s lf %ld %ld %ld %d \"%ls\": face \"%ls\" ", what, lf.lfHeight, lf.lfWidth, lf.lfWeight, lf.lfCharSet, lf.lfFaceName, got);
    metrics(dc);
    SelectObject(dc, old);
    if (owned)
        DeleteObject(font);
}

int main(int argc, char **argv) {
    for (int k = 0; k < (int)(sizeof FILES / sizeof FILES[0]) && argc > 1; k++) {
        char path[MAX_PATH];
        snprintf(path, sizeof path, "%s\\%s", argv[1], FILES[k]);
        printf("file %s added %d\n", FILES[k], AddFontResourceExA(path, FR_PRIVATE, 0));
    }
    HDC screen = GetDC(NULL);
    HDC dc = CreateCompatibleDC(screen);
    printf("dpi %d\n", GetDeviceCaps(dc, LOGPIXELSY));

    {
        wchar_t got[LF_FACESIZE] = L"";
        LOGFONTW lf = {0};
        GetObjectW(GetCurrentObject(dc, OBJ_FONT), sizeof lf, &lf);
        GetTextFaceW(dc, LF_FACESIZE, got);
        printf("dc lf %ld %ld %ld %d \"%ls\": face \"%ls\" ", lf.lfHeight, lf.lfWidth, lf.lfWeight, lf.lfCharSet, lf.lfFaceName, got);
        metrics(dc);
    }

    for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++) {
        const FACE *face = &FACES[f];
        wchar_t got[LF_FACESIZE] = L"";
        HGDIOBJ old = SelectObject(dc, make(face, 0, 0));
        GetTextFaceW(dc, LF_FACESIZE, got);
        DeleteObject(SelectObject(dc, old));
        printf("font \"%ls\" weight %d: face \"%ls\"\n", face->face, face->weight, got);
        measure(dc, face, 0);
        for (int h = 8; h <= 24; h++)
            measure(dc, face, -h);
        for (int h = 8; h <= 32; h++)
            measure(dc, face, h);
        for (int w = 4; w <= 16; w += 6) {
            old = SelectObject(dc, make(face, 0, w));
            printf("h0w %d ", w);
            metrics(dc);
            DeleteObject(SelectObject(dc, old));
        }
        int saved = SaveDC(dc);
        SetMapMode(dc, MM_ANISOTROPIC);
        SetWindowExtEx(dc, 1, 1, NULL);
        SetViewportExtEx(dc, 2, 2, NULL);
        SelectObject(dc, make(face, 0, 0));
        printf("h0x2 ");
        metrics(dc);
        HGDIOBJ mine = GetCurrentObject(dc, OBJ_FONT);
        RestoreDC(dc, saved);
        DeleteObject(mine);
    }

    for (int stock = OEM_FIXED_FONT; stock <= DEFAULT_GUI_FONT; stock++) {
        if (stock == DEFAULT_PALETTE)
            continue;
        char what[32];
        snprintf(what, sizeof what, "stock %d", stock);
        described(dc, what, (HFONT)GetStockObject(stock), 0);
    }

    NONCLIENTMETRICSW ncm = {0};
    ncm.cbSize = sizeof ncm;
    if (SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0)) {
        described(dc, "metric caption", CreateFontIndirectW(&ncm.lfCaptionFont), 1);
        described(dc, "metric smcaption", CreateFontIndirectW(&ncm.lfSmCaptionFont), 1);
        described(dc, "metric menu", CreateFontIndirectW(&ncm.lfMenuFont), 1);
        described(dc, "metric status", CreateFontIndirectW(&ncm.lfStatusFont), 1);
        described(dc, "metric message", CreateFontIndirectW(&ncm.lfMessageFont), 1);
    }
    LOGFONTW icon = {0};
    if (SystemParametersInfoW(SPI_GETICONTITLELOGFONT, sizeof icon, &icon, 0))
        described(dc, "metric icontitle", CreateFontIndirectW(&icon), 1);

    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}
